//! The session journal (invariant S11): an append-only JSON Lines file.
//!
//! Why it exists: everything LeanWin does is written down *before* it happens (an `intent`
//! record, flushed to disk) and *after* (a `result` record). History, restore and crash recovery
//! are built from this file, never from memory. If the journal cannot be written, the Executor
//! does not act: acting without a record is worse than not acting.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// The parts of `path` below `base`, comparing names the way Windows does (case-insensitively).
/// `None` when `path` is not inside `base`, or has a `.` or `..` part.
fn below(base: &Path, path: &Path) -> Option<Vec<std::ffi::OsString>> {
    use std::path::Component;
    let fold = |c: &Component<'_>| c.as_os_str().to_string_lossy().to_lowercase();
    let base_parts: Vec<Component<'_>> = base.components().collect();
    let path_parts: Vec<Component<'_>> = path.components().collect();
    if path_parts.len() < base_parts.len() {
        return None;
    }
    if !base_parts
        .iter()
        .zip(&path_parts)
        .all(|(a, b)| fold(a) == fold(b))
    {
        return None;
    }
    let rest = &path_parts[base_parts.len()..];
    rest.iter()
        .map(|c| match c {
            Component::Normal(name) => Some((*name).to_os_string()),
            _ => None,
        })
        .collect()
}

/// True for a symbolic link, a junction or any other reparse point.
fn is_link(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const REPARSE_POINT: u32 = 0x400;
    meta.file_type().is_symlink() || meta.file_attributes() & REPARSE_POINT != 0
}

/// Bumped whenever the shape of a record changes, so old journals stay readable.
pub const SCHEMA_VERSION: u32 = 1;

/// An open journal for one session.
#[derive(Debug)]
pub struct Journal {
    file: File,
    path: PathBuf,
    next_seq: u64,
}

impl Journal {
    /// Creates `<dir>\<session>.jsonl`. The session id may only contain letters, digits, `-`
    /// and `_`, so it can never name a file outside `dir`. An existing journal is never reopened
    /// for writing.
    pub fn create(dir: &Path, session: &str) -> io::Result<Journal> {
        let valid = !session.is_empty()
            && session
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !valid {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a session id may only contain letters, digits, '-' and '_'",
            ));
        }
        fs::create_dir_all(dir)?;
        let path = dir.join(format!("{session}.jsonl"));
        let file = OpenOptions::new()
            .create_new(true)
            .append(true)
            .open(&path)?;
        Ok(Journal {
            file,
            path,
            next_seq: 1,
        })
    }

    /// Creates the journal of a run that works for another user's profile (the administrator
    /// copy of LeanWin, which must write where the user's own History and start-up recovery will
    /// look, not into the administrator's profile).
    ///
    /// That tree is writable by the ordinary user, so the administrator must not follow anything
    /// the user planted: `dir` must lie inside `profile`, every folder on the way is created one
    /// at a time and must be a real folder (a link or a file there is refused), and the final
    /// location is checked once more after the file exists. Anything odd is an error and nothing
    /// is left behind.
    pub fn create_in_profile(profile: &Path, dir: &Path, session: &str) -> io::Result<Journal> {
        let bad = |why: &str| io::Error::new(io::ErrorKind::InvalidInput, why.to_string());
        let rest = below(profile, dir)
            .ok_or_else(|| bad("the journal folder is not inside the user's profile"))?;
        if rest.is_empty() {
            return Err(bad("the journal folder must be below the profile"));
        }
        let mut current = profile.to_path_buf();
        for part in rest {
            current.push(part);
            match fs::symlink_metadata(&current) {
                Ok(meta) if meta.is_dir() && !is_link(&meta) => {}
                Ok(_) => return Err(bad("a link or file is where a journal folder should be")),
                Err(e) if e.kind() == io::ErrorKind::NotFound => fs::create_dir(&current)?,
                Err(e) => return Err(e),
            }
        }
        let journal = Journal::create(&current, session)?;
        let inside = fs::canonicalize(profile)
            .and_then(|root| fs::canonicalize(&current).map(|real| (root, real)))
            .is_ok_and(|(root, real)| below(&root, &real).is_some());
        if !inside {
            drop(journal);
            let _ = fs::remove_file(current.join(format!("{session}.jsonl")));
            return Err(bad("the journal folder leads out of the user's profile"));
        }
        Ok(journal)
    }

    /// Reopens an existing journal **only** to record how a crash was recovered. It continues the
    /// sequence numbers and never rewrites what is already there.
    pub fn reopen(path: &Path) -> io::Result<Journal> {
        let records = read(path)?;
        let last = records
            .iter()
            .filter_map(|r| r["seq"].as_u64())
            .max()
            .unwrap_or(0);
        let file = OpenOptions::new().append(true).open(path)?;
        Ok(Journal {
            file,
            path: path.to_path_buf(),
            next_seq: last + 1,
        })
    }

    /// Where this journal lives.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Writes an `intent` record and flushes it to disk. Returns its sequence number.
    pub fn intent(&mut self, details: &Value) -> io::Result<u64> {
        let seq = self.intent_unflushed(details)?;
        self.flush()?;
        Ok(seq)
    }

    /// Writes the `result` record for intent `seq` and flushes it to disk.
    pub fn result(
        &mut self,
        seq: u64,
        status: &str,
        code: &str,
        detail: Option<&str>,
    ) -> io::Result<()> {
        self.result_unflushed(seq, status, code, detail)?;
        self.flush()
    }

    /// Like [`Journal::intent`] but leaves flushing to a later [`Journal::flush`]. Used to write a
    /// whole batch of intents and make them durable with one flush before any of them runs.
    pub fn intent_unflushed(&mut self, details: &Value) -> io::Result<u64> {
        let seq = self.next_seq;
        self.next_seq += 1;
        self.write(&json!({
            "v": SCHEMA_VERSION, "seq": seq, "t": "intent", "d": details,
        }))?;
        Ok(seq)
    }

    /// Like [`Journal::result`] but leaves flushing to a later [`Journal::flush`]. If the program
    /// dies before the flush, recovery classifies the action from the disk.
    pub fn result_unflushed(
        &mut self,
        seq: u64,
        status: &str,
        code: &str,
        detail: Option<&str>,
    ) -> io::Result<()> {
        self.write(&json!({
            "v": SCHEMA_VERSION, "seq": seq, "t": "result",
            "status": status, "code": code, "detail": detail,
        }))
    }

    /// Forces everything written so far onto the disk.
    pub fn flush(&mut self) -> io::Result<()> {
        self.file.sync_all()
    }

    fn write(&mut self, record: &Value) -> io::Result<()> {
        let mut line = serde_json::to_string(record).map_err(io::Error::other)?;
        line.push('\n');
        self.file.write_all(line.as_bytes())
    }
}

/// Reads a journal. A last line that was cut off by a crash is ignored; any other line that is
/// not valid JSON is an error, because a corrupt journal must not be trusted quietly.
pub fn read(path: &Path) -> io::Result<Vec<Value>> {
    let text = fs::read_to_string(path)?;
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let mut records = Vec::with_capacity(lines.len());
    for (i, line) in lines.iter().enumerate() {
        match serde_json::from_str::<Value>(line) {
            Ok(v) => records.push(v),
            Err(_) if i + 1 == lines.len() && !text.ends_with('\n') => {}
            Err(e) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("journal line {} is corrupt: {e}", i + 1),
                ));
            }
        }
    }
    Ok(records)
}

/// Sequence numbers of intents that never got a result: the action may or may not have run.
#[must_use]
pub fn unfinished(records: &[Value]) -> Vec<u64> {
    let finished: Vec<u64> = records
        .iter()
        .filter(|r| r["t"] == "result")
        .filter_map(|r| r["seq"].as_u64())
        .collect();
    records
        .iter()
        .filter(|r| r["t"] == "intent")
        .filter_map(|r| r["seq"].as_u64())
        .filter(|seq| !finished.contains(seq))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> tempfile::TempDir {
        tempfile::Builder::new()
            .prefix("leanwin-it-")
            .tempdir()
            .unwrap()
    }

    #[test]
    fn records_are_written_in_order_with_their_schema_version() {
        let d = dir();
        let mut j = Journal::create(d.path(), "s1").unwrap();
        let a = j.intent(&json!({"action": "delete"})).unwrap();
        j.result(a, "ok", "deleted", None).unwrap();
        let b = j.intent(&json!({"action": "quarantine"})).unwrap();
        j.result(b, "skipped", "in_use", Some("locked")).unwrap();
        assert_eq!((a, b), (1, 2));

        let records = read(j.path()).unwrap();
        assert_eq!(records.len(), 4);
        assert_eq!(records[0]["t"], "intent");
        assert_eq!(records[0]["v"], SCHEMA_VERSION);
        assert_eq!(records[0]["d"]["action"], "delete");
        assert_eq!(records[1]["status"], "ok");
        assert_eq!(records[3]["detail"], "locked");
        assert_eq!(unfinished(&records), Vec::<u64>::new());
    }

    #[test]
    fn an_intent_without_a_result_is_reported_as_unfinished() {
        let d = dir();
        let mut j = Journal::create(d.path(), "s2").unwrap();
        let a = j.intent(&json!({})).unwrap();
        let _b = j.intent(&json!({})).unwrap();
        j.result(a, "ok", "deleted", None).unwrap();
        assert_eq!(unfinished(&read(j.path()).unwrap()), vec![2]);
    }

    fn profile(d: &tempfile::TempDir) -> PathBuf {
        let p = d.path().join("profile");
        fs::create_dir(&p).unwrap();
        p
    }

    #[test]
    fn a_journal_for_another_user_is_made_inside_that_users_profile() {
        let d = dir();
        let p = profile(&d);
        let target = p
            .join("AppData")
            .join("Local")
            .join("LeanWin")
            .join("journal");
        let mut j = Journal::create_in_profile(&p, &target, "s1").unwrap();
        j.intent(&json!({"action": "x"})).unwrap();
        assert!(j.path().starts_with(&target));
        assert!(target.is_dir());
        // The profile's name may be written in any case.
        let shouted = PathBuf::from(p.to_string_lossy().to_uppercase()).join("AppData");
        assert!(Journal::create_in_profile(&p, &shouted.join("Local"), "s2").is_ok());
    }

    #[test]
    fn a_journal_folder_outside_the_profile_is_refused() {
        let d = dir();
        let p = profile(&d);
        let sibling = d.path().join("profile2").join("journal");
        let longer = d.path().join("profileX");
        let parent = p.join("..").join("other");
        for bad in [sibling, longer, parent, d.path().to_path_buf(), p.clone()] {
            assert!(
                Journal::create_in_profile(&p, &bad, "s1").is_err(),
                "{bad:?}"
            );
        }
        assert!(!d.path().join("profile2").exists());
        assert!(!d.path().join("profileX").exists());
        assert!(!d.path().join("other").exists());
    }

    #[test]
    fn a_link_on_the_way_is_refused_and_nothing_is_written_through_it() {
        let d = dir();
        let p = profile(&d);
        let elsewhere = d.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        // A junction where the LeanWin folder should be: the elevated copy would otherwise
        // write wherever the user pointed it.
        lw_testkit::junction(&p.join("LeanWin"), &elsewhere).unwrap();
        let target = p.join("LeanWin").join("journal");
        assert!(Journal::create_in_profile(&p, &target, "s1").is_err());
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
    }

    #[test]
    fn a_file_where_a_folder_should_be_is_refused() {
        let d = dir();
        let p = profile(&d);
        fs::write(p.join("LeanWin"), b"not a folder").unwrap();
        assert!(Journal::create_in_profile(&p, &p.join("LeanWin").join("journal"), "s1").is_err());
    }

    #[test]
    fn a_session_id_cannot_escape_the_journal_folder() {
        let d = dir();
        for bad in ["", "a\\b", "..", "a/b", "a b", "x:y", "a.jsonl"] {
            assert!(Journal::create(d.path(), bad).is_err(), "{bad:?}");
        }
        assert!(Journal::create(d.path(), "ok-1_2").is_ok());
    }

    #[test]
    fn a_journal_is_never_reopened_for_writing() {
        let d = dir();
        Journal::create(d.path(), "same").unwrap();
        assert!(Journal::create(d.path(), "same").is_err());
    }

    #[test]
    fn a_torn_last_line_is_ignored_but_a_corrupt_middle_line_is_an_error() {
        let d = dir();
        let torn = d.path().join("torn.jsonl");
        fs::write(
            &torn,
            "{\"seq\":1,\"t\":\"intent\"}\n{\"seq\":2,\"t\":\"inte",
        )
        .unwrap();
        assert_eq!(read(&torn).unwrap().len(), 1);

        let bad = d.path().join("bad.jsonl");
        fs::write(&bad, "{\"seq\":1}\nnot json\n{\"seq\":3}\n").unwrap();
        assert!(read(&bad).is_err());

        // A complete (newline-terminated) bad last line is corruption, not a torn write.
        let bad_end = d.path().join("bad-end.jsonl");
        fs::write(&bad_end, "{\"seq\":1}\nnot json\n").unwrap();
        assert!(read(&bad_end).is_err());
    }
}
