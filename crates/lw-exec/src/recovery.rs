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
    /// `not_started`, `completed` or `needs_attention`.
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

    #[test]
    fn unknown_actions_and_missing_paths_are_never_guessed() {
        assert_eq!(classify("run_tool", &json!({})), "needs_attention");
        assert_eq!(classify("delete", &json!({})), "needs_attention");
    }
}
