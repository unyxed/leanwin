//! `leanwin history`, `restore` and `quarantine purge`: look at what was done, and undo it.
//!
//! Why it exists: every change LeanWin makes must be visible afterwards and, where it was
//! moved rather than deleted, reversible. `history` only reads. `restore` puts items back
//! where they came from and never overwrites. `quarantine purge` is the only way anything
//! leaves the undo store, and `--all` needs `--yes`. The work is the engine's; this file turns
//! answers into plain words or JSON.

use std::fmt::Write as _;

use lw_core::ByteSize;
use lw_engine::{
    Environment, PurgeScope, RestoreFailure, Runtime, SessionSummary, WaitingItem,
    embedded_catalog, history, now_filetime, purge, restore, waiting_items,
};

use crate::clean_cmd::Output;
use crate::strings;

fn journal_dir(env: &Environment) -> std::path::PathBuf {
    std::path::Path::new(&env.local_app_data)
        .join("LeanWin")
        .join("journal")
}

fn environment() -> Result<Environment, String> {
    Environment::detect().map_err(|e| e.to_string())
}

fn as_json(value: &serde_json::Value) -> Result<String, String> {
    serde_json::to_string_pretty(value).map_err(|e| e.to_string())
}

/// `leanwin history`.
pub fn history_command(json: bool) -> Result<Output, String> {
    let env = environment()?;
    let sessions = history(&journal_dir(&env)).map_err(|e| e.to_string())?;
    let runtime = Runtime::for_undo(&env, now_filetime()).map_err(|e| e.to_string())?;
    let waiting = waiting_items(&runtime.quarantine).map_err(|e| e.to_string())?;
    let text = if json {
        as_json(&serde_json::json!({
            "schema": 1,
            "sessions": sessions,
            "waiting_in_undo_store": waiting,
        }))?
    } else {
        render_history(&sessions, &waiting)
    };
    Ok(Output { text, code: 0 })
}

fn session_line(s: &SessionSummary) -> String {
    if let Some(problem) = &s.problem {
        return format!("{}  damaged record ({problem})", s.id);
    }
    let mut parts = Vec::new();
    if s.deleted > 0 {
        parts.push(format!(
            "{} removed ({})",
            s.deleted,
            ByteSize(s.bytes_deleted)
        ));
    }
    if s.quarantined > 0 {
        parts.push(format!("{} moved to the undo store", s.quarantined));
    }
    if s.restored > 0 {
        parts.push(format!("{} restored", s.restored));
    }
    if s.windows_changes > 0 {
        parts.push(format!("{} Windows cleanup(s) done", s.windows_changes));
    }
    if s.restore_points > 0 {
        parts.push(format!("{} restore point(s) made", s.restore_points));
    }
    if s.purged > 0 {
        parts.push(format!("{} emptied from the undo store", s.purged));
    }
    if s.skipped + s.refused + s.failed > 0 {
        parts.push(format!(
            "{} left alone or failed",
            s.skipped + s.refused + s.failed
        ));
    }
    if s.unfinished > 0 {
        parts.push(format!("{} interrupted", s.unfinished));
    }
    if parts.is_empty() {
        parts.push(strings::NOTHING_HAPPENED.to_string());
    }
    format!("{}  {}", s.id, parts.join(", "))
}

/// The plain-language history.
#[must_use]
pub fn render_history(sessions: &[SessionSummary], waiting: &[WaitingItem]) -> String {
    let mut out = String::new();
    if sessions.is_empty() {
        let _ = writeln!(out, "{}", strings::NO_HISTORY);
    } else {
        let _ = writeln!(out, "{}\n", strings::HISTORY_HEADER);
        for session in sessions {
            let _ = writeln!(out, "  {}", session_line(session));
        }
    }
    if !waiting.is_empty() {
        let bytes: u64 = waiting.iter().map(|w| w.size).sum();
        let _ = writeln!(
            out,
            "\n{}: {} items, {}",
            strings::HELD_LABEL,
            waiting.len(),
            ByteSize(bytes)
        );
        let mut sessions: Vec<&str> = waiting.iter().map(|w| w.session.as_str()).collect();
        sessions.dedup();
        for session in sessions {
            let _ = writeln!(out, "  {} {session}", strings::UNDO_HINT);
        }
    }
    out
}

/// `leanwin restore SESSION [ITEM]...`.
pub fn restore_command(session: &str, items: &[u64], json: bool) -> Result<Output, String> {
    let env = environment()?;
    let catalog = embedded_catalog()
        .map_err(|p| format!("The built-in rule list is invalid ({} problems).", p.len()))?;
    let runtime = Runtime::for_undo(&env, now_filetime()).map_err(|e| e.to_string())?;
    let done = match restore(&catalog, &env, &runtime, session, items) {
        Ok(done) => done,
        Err(RestoreFailure::Request(e)) => return Err(e.to_string()),
        Err(RestoreFailure::Journal(e)) => {
            return Err(format!("{}: {e}", strings::JOURNAL_FAILED));
        }
    };
    let restored = done.iter().filter(|d| d.code == "restored").count();
    let text = if json {
        as_json(&serde_json::json!({ "schema": 1, "session": session, "items": done }))?
    } else {
        let mut out = String::new();
        for item in &done {
            let what = match (&item.destination, item.code.as_str()) {
                (Some(to), _) => format!("restored to {to}"),
                (None, code) => format!("not restored ({})", crate::clean_cmd::reason_words(code)),
            };
            let _ = writeln!(out, "  {}: {what}", item.original);
        }
        let _ = writeln!(out, "\n{restored} of {} restored.", done.len());
        out
    };
    let code = if restored == done.len() { 0 } else { 3 };
    Ok(Output { text, code })
}

/// The options of `quarantine purge`.
// The four flags mirror the command line one to one; grouping them would only hide that.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, Default)]
pub struct PurgeOptions {
    /// Only items older than the retention time.
    pub expired: bool,
    /// Everything in the undo store.
    pub all: bool,
    /// Really do it (needed for `--all`).
    pub yes: bool,
    /// JSON output.
    pub json: bool,
}

/// `leanwin quarantine purge`.
pub fn purge_command(options: PurgeOptions) -> Result<Output, String> {
    if options.expired == options.all {
        return Err(strings::PURGE_CHOOSE.to_string());
    }
    let env = environment()?;
    let scope = if options.all {
        PurgeScope::All
    } else {
        PurgeScope::Expired(env.settings.quarantine_days())
    };
    let runtime = Runtime::for_undo(&env, now_filetime()).map_err(|e| e.to_string())?;
    if scope == PurgeScope::All && !options.yes {
        let waiting = waiting_items(&runtime.quarantine).map_err(|e| e.to_string())?;
        let bytes: u64 = waiting.iter().map(|w| w.size).sum();
        let text = if options.json {
            as_json(&serde_json::json!({
                "schema": 1, "dry_run": true, "items": waiting.len(), "bytes": bytes,
            }))?
        } else {
            format!(
                "{}\n\n{} items, {} would be removed for good.\n{}",
                strings::DRY_RUN_HEADER,
                waiting.len(),
                ByteSize(bytes),
                strings::DRY_RUN_FOOTER
            )
        };
        return Ok(Output {
            text,
            code: if waiting.is_empty() { 2 } else { 0 },
        });
    }
    let report = purge(&runtime, scope).map_err(|e| format!("{}: {e}", strings::JOURNAL_FAILED))?;
    let text = if options.json {
        as_json(&serde_json::json!({ "schema": 1, "dry_run": false, "report": report }))?
    } else {
        format!(
            "{} items removed from the undo store for good; {} could not be removed.",
            report.purged, report.left
        )
    };
    let code = if report.left > 0 {
        3
    } else if report.purged == 0 {
        2
    } else {
        0
    };
    Ok(Output { text, code })
}

#[cfg(test)]
#[path = "undo_cmd_tests.rs"]
mod tests;
