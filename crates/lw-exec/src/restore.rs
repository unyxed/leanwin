//! Restore and expiry purge: the two ways an item leaves the undo store.
//!
//! Why it exists: "undo" has to be a promise the program keeps. Restore puts an item back exactly
//! where it came from, with its timestamps and attributes (a rename keeps them), and never
//! overwrites: if something is there now, the item comes back next to it as `name (restored)`.
//! Purge is the only operation that removes things from the undo store: expired ones, or the
//! exact items the user chose to free.
//! Both read the manifest, both go through the Guard (the undo store is protected from being a
//! target, so these are narrow doors with their own checks), and both are journaled.

use std::io;
use std::path::PathBuf;

use lw_safety::{CanonicalPath, Requester, authorize_purge, authorize_restore, canonicalize};
use lw_win::fs::open_query;
use lw_win::mutate::{delete, open_for_action, rename};
use serde_json::{Value, json};

use crate::executor::{Done, Executor, Outcome, move_failure, open_failure, requester_name};
use crate::quarantine::{append_manifest, fate, pending, read_manifest};

/// How many "(restored N)" names are tried before giving up.
const MAX_RESTORED_NAMES: u32 = 50;

impl Executor<'_> {
    /// Moves item `n` of `session` back to where it came from. `who` must be the same requester
    /// that quarantined it, because the destination is re-checked against the protected list for
    /// that requester: a restore can never put an item into a place that has become protected.
    pub fn restore(&mut self, session: &str, n: u64, who: Requester<'_>) -> io::Result<Outcome> {
        let details = json!({
            "action": "restore", "session": session, "n": n,
            "requester": requester_name(who),
        });
        self.journaled(&details, |exec| exec.restore_item(session, n, who))
    }

    /// Removes every item that has waited in the undo store for at least `retention_ticks`
    /// (Windows `FILETIME` ticks, measured against the Guard context's clock). Returns one
    /// outcome per expired item.
    pub fn purge_expired(&mut self, retention_ticks: i64) -> io::Result<Vec<Outcome>> {
        let mut outcomes = Vec::new();
        for root in self.quarantine.all() {
            let Ok(sessions) = std::fs::read_dir(&root) else {
                continue;
            };
            for session in sessions.flatten() {
                let Ok(kind) = session.file_type() else {
                    continue;
                };
                if !kind.is_dir() {
                    continue;
                }
                let name = session.file_name().to_string_lossy().into_owned();
                let Ok(entries) = read_manifest(&root, &name) else {
                    continue;
                };
                for entry in pending(&entries) {
                    let expired = entry["at"]
                        .as_i64()
                        .is_some_and(|at| self.ctx.now.saturating_sub(at) >= retention_ticks);
                    if !expired {
                        continue;
                    }
                    let details = json!({
                        "action": "purge", "session": name, "n": entry["n"],
                        "path": entry["stored"],
                    });
                    let root = root.clone();
                    let entry = entry.clone();
                    let session_name = name.clone();
                    outcomes.push(self.journaled(&details, |exec| {
                        exec.purge_item(&root, &session_name, &entry)
                    })?);
                }
            }
        }
        Ok(outcomes)
    }

    /// Removes the chosen items of `session` from the undo store for good, whatever their age.
    /// One outcome per number, in order: an item that is not there, or already restored or
    /// purged, is a harmless skip with a reason. Each removal goes through the same Guard check
    /// and journal entries as an expiry purge, so a tampered manifest cannot reach outside the
    /// undo store.
    pub fn purge_items(&mut self, session: &str, numbers: &[u64]) -> io::Result<Vec<Outcome>> {
        let mut outcomes = Vec::new();
        for &n in numbers {
            let (root, entry) = match self.find_pending(session, n) {
                Ok(found) => found,
                Err(code) => {
                    outcomes.push(Outcome::Skipped(code));
                    continue;
                }
            };
            let details = json!({
                "action": "purge", "session": session, "n": n,
                "path": entry["stored"],
            });
            outcomes
                .push(self.journaled(&details, |exec| exec.purge_item(&root, session, &entry))?);
        }
        Ok(outcomes)
    }

    /// Writes the intent, runs `work`, writes the result.
    fn journaled(
        &mut self,
        details: &Value,
        work: impl FnOnce(&mut Self) -> Outcome,
    ) -> io::Result<Outcome> {
        let seq = self.journal.intent(details)?;
        let outcome = work(self);
        self.finish(seq, &outcome)?;
        Ok(outcome)
    }

    fn restore_item(&mut self, session: &str, n: u64, who: Requester<'_>) -> Outcome {
        let (root, entry) = match self.find_pending(session, n) {
            Ok(found) => found,
            Err(code) => return Outcome::Skipped(code),
        };
        if entry["requester"].as_str() != Some(requester_name(who).as_str()) {
            return Outcome::Skipped("requester_mismatch");
        }
        let (Some(original), Some(stored)) = (entry["original"].as_str(), entry["stored"].as_str())
        else {
            return Outcome::Skipped("manifest_entry_invalid");
        };
        let (Ok(root_c), Ok(stored_c), Ok(original_c)) = (
            canonicalize(&root.display().to_string()),
            canonicalize(stored),
            canonicalize(original),
        ) else {
            return Outcome::Skipped("path_unusable");
        };

        let handle = match open_for_action(stored) {
            Ok(handle) => handle,
            Err(e) if e.is_not_found() => return Outcome::Skipped("quarantined_item_missing"),
            Err(e) => return open_failure(e),
        };
        let facts = match handle.facts() {
            Ok(facts) => facts,
            Err(e) => return Outcome::Failed(e),
        };
        if facts.is_dir || facts.is_reparse_point() {
            return Outcome::Skipped("quarantine_item_unexpected");
        }
        // The manifest has no content hash yet, so size and last-write time stand in for it.
        if Some(facts.size) != entry["size"].as_u64()
            || Some(facts.last_write) != entry["last_write"].as_i64()
        {
            return Outcome::Skipped("quarantine_item_changed");
        }

        if let Err(refusal) = authorize_restore(self.ctx, &root_c, &stored_c, &original_c, who) {
            return Outcome::Refused(refusal);
        }
        let target = match self.free_name(&root_c, &stored_c, &original_c, who) {
            Ok(target) => target,
            Err(outcome) => return outcome,
        };
        let target_text = target.to_string();
        if let Some(parent) = target.parent()
            && open_query(&parent.to_string()).is_err()
            && std::fs::create_dir_all(parent.to_string()).is_err()
        {
            return Outcome::Skipped("destination_unwritable");
        }
        match rename(&handle, &target_text) {
            Ok(()) => {
                // The journal is the record of truth; a failure here only means the manifest
                // still lists the item, and a later purge will find it gone and skip it.
                let _ = append_manifest(
                    &root,
                    session,
                    &json!({"n": n, "event": "restored", "to": target_text}),
                );
                Outcome::Done(Done::Restored {
                    destination: PathBuf::from(target_text),
                })
            }
            Err(e) => move_failure(e),
        }
    }

    /// The original place if it is free, otherwise `name (restored).ext`, `name (restored 2).ext`
    /// and so on. Every candidate goes through the Guard.
    fn free_name(
        &self,
        root: &CanonicalPath,
        stored: &CanonicalPath,
        original: &CanonicalPath,
        who: Requester<'_>,
    ) -> Result<CanonicalPath, Outcome> {
        let Some(name) = original.file_name() else {
            return Err(Outcome::Skipped("manifest_entry_invalid"));
        };
        let Some(parent) = original.parent() else {
            return Err(Outcome::Skipped("manifest_entry_invalid"));
        };
        let (stem, extension) = match name.rfind('.') {
            Some(dot) if dot > 0 => (&name[..dot], &name[dot..]),
            _ => (name, ""),
        };
        for attempt in 0..=MAX_RESTORED_NAMES {
            let candidate_name = match attempt {
                0 => name.to_string(),
                1 => format!("{stem} (restored){extension}"),
                k => format!("{stem} (restored {k}){extension}"),
            };
            let Ok(candidate) = canonicalize(&format!("{parent}\\{candidate_name}")) else {
                return Err(Outcome::Skipped("destination_unusable"));
            };
            if open_query(&candidate.to_string()).is_ok() {
                continue;
            }
            return match authorize_restore(self.ctx, root, stored, &candidate, who) {
                Ok(()) => Ok(candidate),
                Err(refusal) => Err(Outcome::Refused(refusal)),
            };
        }
        Err(Outcome::Skipped("no_free_name"))
    }

    fn find_pending(&self, session: &str, n: u64) -> Result<(PathBuf, Value), &'static str> {
        for root in self.quarantine.all() {
            let Ok(entries) = read_manifest(&root, session) else {
                continue;
            };
            let Some(entry) = entries
                .iter()
                .find(|e| e["n"].as_u64() == Some(n) && e.get("original").is_some())
            else {
                continue;
            };
            return match fate(&entries, n) {
                None => Ok((root, entry.clone())),
                Some("restored") => Err("already_restored"),
                Some(_) => Err("already_purged"),
            };
        }
        Err("not_in_manifest")
    }

    fn purge_item(&mut self, root: &std::path::Path, session: &str, entry: &Value) -> Outcome {
        let n = entry["n"].as_u64().unwrap_or(0);
        let Some(stored) = entry["stored"].as_str() else {
            return Outcome::Skipped("manifest_entry_invalid");
        };
        let (Ok(root_c), Ok(stored_c)) = (
            canonicalize(&root.display().to_string()),
            canonicalize(stored),
        ) else {
            return Outcome::Skipped("path_unusable");
        };
        if let Err(refusal) = authorize_purge(self.ctx, &root_c, &stored_c) {
            return Outcome::Refused(refusal);
        }
        let handle = match open_for_action(stored) {
            Ok(handle) => handle,
            Err(e) if e.is_not_found() => {
                let _ = append_manifest(root, session, &json!({"n": n, "event": "purged"}));
                return Outcome::Skipped("gone");
            }
            Err(e) => return open_failure(e),
        };
        if let Err(e) = delete(&handle) {
            return Outcome::Failed(e);
        }
        drop(handle);
        // Remove the now-empty numbered folder. Not emptied by force: if something else is in it,
        // it stays.
        if let Some(folder) = stored_c.parent()
            && authorize_purge(self.ctx, &root_c, &folder).is_ok()
            && let Ok(folder_handle) = open_for_action(&folder.to_string())
        {
            let _ = delete(&folder_handle);
        }
        let _ = append_manifest(root, session, &json!({"n": n, "event": "purged"}));
        Outcome::Done(Done::Purged)
    }
}
