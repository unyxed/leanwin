//! Crash recovery: what to make of intents that never got a result.
//!
//! Why it exists: if the program dies between "I am about to do X" and "X is done", the journal
//! holds an intent with no result. Recovery looks at the disk and records what it found. It never
//! runs the action again: a second attempt could act on a different file than the first would
//! have (S5). It only writes down the truth, so history and restore stay accurate.

use std::io;
use std::path::Path;

use lw_win::fs::open_query;
use serde_json::Value;

use crate::journal::{self, Journal, unfinished};

/// What recovery concluded about one unfinished action.
#[derive(Debug, PartialEq, Eq)]
pub struct Recovered {
    /// The intent's sequence number.
    pub seq: u64,
    /// The action that was in flight.
    pub action: String,
    /// `not_started`, `completed` or `needs_attention`, or `tool_may_not_have_finished` for a
    /// tool run or restore point (reported only; nothing is written for it).
    pub verdict: &'static str,
}

/// Classifies every unfinished intent in `journal_path` from the state of the disk, and appends a
/// `recovered` result record for each. Returns what it found.
pub fn recover(journal_path: &Path) -> io::Result<Vec<Recovered>> {
    let records = journal::read(journal_path)?;
    let open = unfinished(&records);
    if open.is_empty() {
        return Ok(Vec::new());
    }
    // A tool run or a restore point may belong to an administrator copy that is still working
    // (a long cleanup, a closed window). It owns that journal, so nothing is written to it, and
    // nothing is done about what it started: the verdict is only reported.
    let is_tool = |action: &str| matches!(action, "run_tool" | "restore_point");
    let action_of = |seq: u64| {
        records
            .iter()
            .find(|r| r["t"] == "intent" && r["seq"].as_u64() == Some(seq))
            .and_then(|r| r["d"]["action"].as_str())
            .unwrap_or("unknown")
            .to_string()
    };
    if open.iter().any(|seq| is_tool(&action_of(*seq))) {
        return Ok(open
            .into_iter()
            .map(|seq| {
                let action = action_of(seq);
                let verdict = if is_tool(&action) {
                    "tool_may_not_have_finished"
                } else {
                    "needs_attention"
                };
                Recovered {
                    seq,
                    action,
                    verdict,
                }
            })
            .collect());
    }
    let mut journal = Journal::reopen(journal_path)?;
    let mut found = Vec::new();
    for seq in open {
        let Some(intent) = records
            .iter()
            .find(|r| r["t"] == "intent" && r["seq"].as_u64() == Some(seq))
        else {
            continue;
        };
        let action = intent["d"]["action"]
            .as_str()
            .unwrap_or("unknown")
            .to_string();
        let verdict = classify(&action, &intent["d"]);
        journal.result(seq, "recovered", verdict, None)?;
        found.push(Recovered {
            seq,
            action,
            verdict,
        });
    }
    Ok(found)
}

/// `Some(true)` if the path exists, `Some(false)` if it is certainly gone, `None` if Windows
/// could not say (then nothing is assumed).
fn exists(path: &str) -> Option<bool> {
    match open_query(path) {
        Ok(_) => Some(true),
        Err(e) if e.is_not_found() => Some(false),
        Err(_) => None,
    }
}

fn classify(action: &str, details: &Value) -> &'static str {
    let path = details["path"].as_str();
    let destination = details["destination"].as_str();
    let here = path.and_then(exists);
    let there = destination.and_then(exists);
    match (action, here, there) {
        // Delete and purge remove one item: still there means nothing happened yet. Quarantine
        // and restore move an item, so both ends tell the story: it is at the old place and not
        // the new one (not started), or the other way round (completed).
        ("delete" | "purge", Some(true), _)
        | ("quarantine" | "restore", Some(true), Some(false)) => "not_started",
        ("delete" | "purge", Some(false), _)
        | ("quarantine" | "restore", Some(false), Some(true)) => "completed",
        _ => "needs_attention",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_missing_target_after_a_delete_intent_means_it_completed() {
        let gone = json!({"path": "C:\\no\\such\\leanwin-it-file-1234"});
        assert_eq!(classify("delete", &gone), "completed");
        assert_eq!(classify("purge", &gone), "completed");
    }

    #[test]
    fn an_existing_target_after_a_delete_intent_means_it_never_started() {
        let here = json!({"path": "C:\\Windows"});
        assert_eq!(classify("delete", &here), "not_started");
    }

    #[test]
    fn moves_are_judged_by_both_ends_and_odd_states_need_attention() {
        let neither =
            json!({"path": "C:\\no\\a-leanwin-it", "destination": "C:\\no\\b-leanwin-it"});
        assert_eq!(classify("quarantine", &neither), "needs_attention");
        let both = json!({"path": "C:\\Windows", "destination": "C:\\Windows"});
        assert_eq!(classify("restore", &both), "needs_attention");
        let started = json!({"path": "C:\\Windows", "destination": "C:\\no\\b-leanwin-it"});
        assert_eq!(classify("quarantine", &started), "not_started");
        let done = json!({"path": "C:\\no\\a-leanwin-it", "destination": "C:\\Windows"});
        assert_eq!(classify("restore", &done), "completed");
    }

    /// A journal with one unfinished intent of the given action, made the way the Executor does.
    fn journal_with_open(action: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::Builder::new()
            .prefix("leanwin-it-")
            .tempdir()
            .unwrap();
        let mut j = Journal::create(dir.path(), "s1").unwrap();
        j.intent(&json!({"action": action, "requester": "system.component-store"}))
            .unwrap();
        let path = j.path().to_path_buf();
        (dir, path)
    }

    #[test]
    fn an_unfinished_tool_or_restore_point_is_reported_but_never_written_to() {
        // The administrator copy may still be running (a long cleanup, a closed window), and it
        // owns that journal: recovery must not append to it, act on it, or fail because of it.
        for action in ["run_tool", "restore_point"] {
            let (_dir, path) = journal_with_open(action);
            let before = std::fs::read(&path).unwrap();
            let found = recover(&path).unwrap();
            assert_eq!(found.len(), 1, "{action}");
            assert_eq!(found[0].verdict, "tool_may_not_have_finished");
            assert_eq!(found[0].action, action);
            assert_eq!(std::fs::read(&path).unwrap(), before, "{action}");
            // And every time it is asked, the same.
            assert_eq!(recover(&path).unwrap().len(), 1);
        }
    }

    #[test]
    fn a_finished_tool_journal_needs_no_recovery() {
        let (_dir, path) = journal_with_open("run_tool");
        let mut j = Journal::reopen(&path).unwrap();
        j.result(1, "ok", "tool_ran", None).unwrap();
        assert_eq!(recover(&path).unwrap(), Vec::new());
    }

    #[test]
    fn unknown_actions_and_missing_paths_are_never_guessed() {
        assert_eq!(classify("run_tool", &json!({})), "needs_attention");
        assert_eq!(classify("delete", &json!({})), "needs_attention");
    }
}
