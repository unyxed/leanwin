//! History, the undo store, restore and purge.
//!
//! Why it exists: "everything LeanWin did, with undo" (PRODUCT section 4.10) is built from the
//! session journals and the quarantine manifests, never from memory. Reading them changes
//! nothing. Restore and purge go through the Executor like every other change, so the Guard checks
//! them too: a restore can never put an item somewhere that has become protected, and a purge
//! can only remove things from inside the undo store.

use std::fs;
use std::io;
use std::path::Path;

use lw_catalog::Catalog;
use lw_core::RuleId;
use lw_exec::journal;
use lw_exec::quarantine::{pending, read_manifest};
use lw_exec::{Done, Executor, Outcome, QuarantineRoots};
use lw_features::{Claim, TICKS_PER_HOUR};
use lw_safety::Requester;
use serde::Serialize;

use crate::clean::{Runtime, meta_for};
use crate::env::Environment;

/// How long items wait in the undo store unless the settings say otherwise (SAFETY section 4).
pub const DEFAULT_RETENTION_DAYS: u32 = lw_config::DEFAULT_QUARANTINE_DAYS;

/// The drives that have an undo store.
#[must_use]
pub fn discover_drives() -> Vec<char> {
    ('A'..='Z')
        .filter(|drive| QuarantineRoots::standard_root(*drive).is_dir())
        .collect()
}

/// What one past session did, counted from its journal.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct SessionSummary {
    /// The session id (it starts with the date and time).
    pub id: String,
    /// Rules that asked for something in this session.
    pub rules: Vec<String>,
    /// Items deleted for good.
    pub deleted: u64,
    /// Items moved into the undo store.
    pub quarantined: u64,
    /// Items brought back from the undo store.
    pub restored: u64,
    /// Items removed from the undo store for good.
    pub purged: u64,
    /// Items left alone for a harmless reason.
    pub skipped: u64,
    /// Items the Guard refused.
    pub refused: u64,
    /// Items Windows reported an error for.
    pub failed: u64,
    /// Windows cleanups (component store, drivers, restore points, hibernation) that finished.
    pub windows_changes: u64,
    /// Restore points LeanWin made before a Windows cleanup.
    pub restore_points: u64,
    /// Actions that were started but have no recorded result (a crash or power cut).
    pub unfinished: u64,
    /// Size of the items deleted for good, in bytes (as scanned).
    pub bytes_deleted: u64,
    /// Set when the journal could not be read.
    pub problem: Option<String>,
}

fn summarize(path: &Path, id: &str) -> SessionSummary {
    let mut summary = SessionSummary {
        id: id.to_string(),
        ..SessionSummary::default()
    };
    let records = match journal::read(path) {
        Ok(records) => records,
        Err(e) => {
            summary.problem = Some(e.to_string());
            return summary;
        }
    };
    summary.unfinished = journal::unfinished(&records).len() as u64;
    for record in records.iter().filter(|r| r["t"] == "result") {
        let seq = record["seq"].as_u64();
        let size = records
            .iter()
            .find(|r| r["t"] == "intent" && r["seq"].as_u64() == seq)
            .and_then(|r| r["d"]["scan"]["size"].as_u64())
            .unwrap_or(0);
        match (record["status"].as_str(), record["code"].as_str()) {
            (Some("ok"), Some("deleted" | "link_removed")) => {
                summary.deleted += 1;
                summary.bytes_deleted = summary.bytes_deleted.saturating_add(size);
            }
            (Some("ok"), Some("quarantined")) => summary.quarantined += 1,
            (Some("ok"), Some("restored")) => summary.restored += 1,
            (Some("ok"), Some("purged")) => summary.purged += 1,
            (Some("ok"), Some("tool_ran" | "tool_ran_reboot_needed")) => {
                summary.windows_changes += 1;
            }
            (Some("ok"), Some("restore_point_made")) => summary.restore_points += 1,
            (Some("skipped"), _) => summary.skipped += 1,
            (Some("refused"), _) => summary.refused += 1,
            (Some("failed"), _) => summary.failed += 1,
            _ => {}
        }
    }
    for record in records.iter().filter(|r| r["t"] == "intent") {
        if let Some(rule) = record["d"]["requester"].as_str()
            && !summary.rules.iter().any(|r| r == rule)
        {
            summary.rules.push(rule.to_string());
        }
    }
    summary
}

/// Every session that has a journal in `journal_dir`, newest first. A missing folder means no
/// history yet.
pub fn history(journal_dir: &Path) -> io::Result<Vec<SessionSummary>> {
    let entries = match fs::read_dir(journal_dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut sessions = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "jsonl") {
            continue;
        }
        if let Some(id) = path.file_stem().and_then(|s| s.to_str()) {
            sessions.push(summarize(&path, id));
        }
    }
    sessions.sort_by(|a, b| b.id.cmp(&a.id));
    Ok(sessions)
}

/// One item waiting in the undo store.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct WaitingItem {
    /// The session that put it there.
    pub session: String,
    /// Its number within that session.
    pub n: u64,
    /// Where it came from.
    pub original: String,
    /// Size in bytes.
    pub size: u64,
    /// Which rule moved it.
    pub rule: String,
    /// When it was moved (Windows `FILETIME`).
    pub at: i64,
}

/// Everything waiting in the undo store, oldest session first.
pub fn waiting_items(roots: &QuarantineRoots) -> io::Result<Vec<WaitingItem>> {
    let mut items = Vec::new();
    for root in roots.all() {
        let Ok(sessions) = fs::read_dir(&root) else {
            continue;
        };
        for session in sessions.flatten() {
            if !session.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let name = session.file_name().to_string_lossy().into_owned();
            let Ok(entries) = read_manifest(&root, &name) else {
                continue;
            };
            for entry in pending(&entries) {
                items.push(WaitingItem {
                    session: name.clone(),
                    n: entry["n"].as_u64().unwrap_or(0),
                    original: entry["original"].as_str().unwrap_or("").to_string(),
                    size: entry["size"].as_u64().unwrap_or(0),
                    rule: entry["requester"].as_str().unwrap_or("").to_string(),
                    at: entry["at"].as_i64().unwrap_or(0),
                });
            }
        }
    }
    items.sort_by(|a, b| (&a.session, a.n).cmp(&(&b.session, b.n)));
    Ok(items)
}

/// What became of one item a restore was asked for.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RestoredItem {
    /// Number within the session.
    pub n: u64,
    /// Where it came from.
    pub original: String,
    /// `ok`, `skipped` or `refused`.
    pub status: String,
    /// Stable code, for example `restored` or `already_restored`.
    pub code: String,
    /// Where it is now, when it was restored.
    pub destination: Option<String>,
}

/// Why a restore was refused before it started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreError {
    /// Nothing in the undo store belongs to that session.
    NoSuchSession(String),
}

impl std::fmt::Display for RestoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RestoreError::NoSuchSession(id) => {
                write!(
                    f,
                    "Nothing from session `{id}` is waiting in the undo store."
                )
            }
        }
    }
}

impl std::error::Error for RestoreError {}

/// Why a restore could not finish.
#[derive(Debug)]
pub enum RestoreFailure {
    /// The request was wrong.
    Request(RestoreError),
    /// The journal could not be written, so nothing more was done.
    Journal(io::Error),
}

/// Brings items of `session` back to where they came from. `only` limits it to those numbers;
/// empty means everything of that session that is still waiting.
pub fn restore(
    catalog: &Catalog,
    env: &Environment,
    runtime: &Runtime,
    session: &str,
    only: &[u64],
) -> Result<Vec<RestoredItem>, RestoreFailure> {
    let waiting = waiting_items(&runtime.quarantine).map_err(RestoreFailure::Journal)?;
    let chosen: Vec<&WaitingItem> = waiting
        .iter()
        .filter(|w| w.session == session && (only.is_empty() || only.contains(&w.n)))
        .collect();
    if chosen.is_empty() {
        return Err(RestoreFailure::Request(RestoreError::NoSuchSession(
            session.to_string(),
        )));
    }
    let mut executor = Executor::new(
        &runtime.ctx,
        &runtime.journal_dir,
        runtime.quarantine.clone(),
        &runtime.session,
    )
    .map_err(RestoreFailure::Journal)?;
    let mut done = Vec::new();
    for item in chosen {
        let outcome =
            restore_one(&mut executor, catalog, env, item).map_err(RestoreFailure::Journal)?;
        let destination = match &outcome {
            Outcome::Done(Done::Restored { destination }) => {
                Some(destination.display().to_string())
            }
            _ => None,
        };
        done.push(RestoredItem {
            n: item.n,
            original: item.original.clone(),
            status: outcome.status().to_string(),
            code: outcome.code(),
            destination,
        });
    }
    Ok(done)
}

fn restore_one(
    executor: &mut Executor<'_>,
    catalog: &Catalog,
    env: &Environment,
    item: &WaitingItem,
) -> io::Result<Outcome> {
    if item.rule == "user-review" {
        return executor.restore(&item.session, item.n, Requester::UserReview);
    }
    // The destination is checked for the rule that moved the item, so the rule must still exist
    // and still be usable on this PC; otherwise the item stays where it is (S7).
    let Some(rule) = catalog.get(&RuleId::new(item.rule.as_str())) else {
        return Ok(Outcome::Skipped("rule_unknown"));
    };
    let Ok(claim) = Claim::of(rule, &env.tokens) else {
        return Ok(Outcome::Skipped("rule_unusable"));
    };
    // A restore does not depend on the rule's mode (the Guard checks the destination instead).
    let meta = meta_for(rule, &claim, env.settings.effective(rule).mode);
    executor.restore(&item.session, item.n, Requester::Rule(&meta))
}

/// Which items a purge removes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PurgeScope {
    /// Only items that waited at least this many days.
    Expired(u32),
    /// Everything in the undo store.
    All,
}

/// What a purge did.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct PurgeReport {
    /// Items removed for good.
    pub purged: u64,
    /// Items that could not be removed, with the reason code.
    pub left: u64,
}

/// Removes expired (or all) items from the undo store. This is the only way anything leaves it.
pub fn purge(runtime: &Runtime, scope: PurgeScope) -> io::Result<PurgeReport> {
    let retention = match scope {
        PurgeScope::All => 0,
        PurgeScope::Expired(days) => i64::from(days)
            .saturating_mul(24)
            .saturating_mul(TICKS_PER_HOUR),
    };
    // Nothing to remove: do nothing, and leave no empty session in the history. This runs on
    // every start-up, so a quiet run must be quiet.
    if matches!(scope, PurgeScope::Expired(_))
        && !waiting_items(&runtime.quarantine)?
            .iter()
            .any(|w| runtime.ctx.now.saturating_sub(w.at) >= retention)
    {
        return Ok(PurgeReport::default());
    }
    let mut executor = Executor::new(
        &runtime.ctx,
        &runtime.journal_dir,
        runtime.quarantine.clone(),
        &runtime.session,
    )?;
    let mut report = PurgeReport::default();
    for outcome in executor.purge_expired(retention)? {
        match outcome {
            Outcome::Done(Done::Purged) => report.purged += 1,
            _ => report.left += 1,
        }
    }
    Ok(report)
}

/// Removes exactly the chosen items (session id, item number) from the undo store for good,
/// whatever their age. Items that are not there any more are counted as left, not as errors.
pub fn purge_items(runtime: &Runtime, items: &[(String, u64)]) -> io::Result<PurgeReport> {
    let mut executor = Executor::new(
        &runtime.ctx,
        &runtime.journal_dir,
        runtime.quarantine.clone(),
        &runtime.session,
    )?;
    let mut by_session: Vec<(&str, Vec<u64>)> = Vec::new();
    for (session, n) in items {
        match by_session.iter_mut().find(|(s, _)| s == session) {
            Some((_, numbers)) => numbers.push(*n),
            None => by_session.push((session, vec![*n])),
        }
    }
    let mut report = PurgeReport::default();
    for (session, numbers) in by_session {
        for outcome in executor.purge_items(session, &numbers)? {
            match outcome {
                Outcome::Done(Done::Purged) => report.purged += 1,
                _ => report.left += 1,
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
#[path = "undo_tests.rs"]
mod tests;
