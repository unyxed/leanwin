//! `leanwin discover` and `leanwin clean --found`: cache-like folders no rule covers.
//!
//! Why it exists: a new program shows up here the day it is installed, without anyone having
//! written a rule for it. `discover` only looks. Cleaning one is a separate, explicit step: you pass
//! the folder back with `--found`, and without `--yes` it is a dry run. Whatever you approve is
//! moved into the undo store, never deleted, because LeanWin has not verified these folders.

use std::fmt::Write as _;

use lw_core::ByteSize;
use lw_engine::{
    DEFAULT_MIN_BYTES, DEFAULT_RETENTION_DAYS, Environment, FoundError, FoundPlan, FoundReport,
    Runtime, embedded_catalog, found_report, now_filetime, plan_found, run_found,
};

use crate::clean_cmd::{Output, render_report};
use crate::strings;

const TICKS_PER_DAY: i64 = 864_000_000_000;

fn environment() -> Result<Environment, String> {
    Environment::detect().map_err(|e| e.to_string())
}

fn catalog() -> Result<lw_engine::Catalog, String> {
    embedded_catalog()
        .map_err(|p| format!("The built-in rule list is invalid ({} problems).", p.len()))
}

/// `leanwin discover`.
pub fn discover_command(min_size_mb: Option<u64>, json: bool) -> Result<Output, String> {
    let env = environment()?;
    let min_bytes = min_size_mb.map_or(DEFAULT_MIN_BYTES, |mb| mb.saturating_mul(1024 * 1024));
    let report = found_report(&catalog()?, &env, min_bytes);
    let text = if json {
        serde_json::to_string_pretty(&serde_json::json!({ "schema": 1, "found": report }))
            .map_err(|e| e.to_string())?
    } else {
        render_found(&report, now_filetime())
    };
    let code = if report.folders.is_empty() { 2 } else { 0 };
    Ok(Output { text, code })
}

fn age_words(newest: i64, now: i64) -> String {
    let days = now.saturating_sub(newest) / TICKS_PER_DAY;
    match days {
        i64::MIN..=0 => "changed today".to_string(),
        1 => "changed 1 day ago".to_string(),
        n => format!("changed {n} days ago"),
    }
}

/// The plain-language list, grouped by program, biggest first.
#[must_use]
pub fn render_found(report: &FoundReport, now: i64) -> String {
    let mut out = String::new();
    if report.folders.is_empty() {
        let _ = writeln!(out, "{}", strings::FOUND_NOTHING);
        return out;
    }
    let _ = writeln!(out, "{}\n", strings::FOUND_HEADER);
    let mut apps: Vec<(&str, Vec<&lw_engine::FoundFolder>)> = Vec::new();
    for folder in &report.folders {
        match apps.iter_mut().find(|(app, _)| *app == folder.app) {
            Some((_, list)) => list.push(folder),
            None => apps.push((folder.app.as_str(), vec![folder])),
        }
    }
    for (app, folders) in &apps {
        let bytes: u64 = folders.iter().map(|f| f.bytes).sum();
        let _ = writeln!(out, "  {app}  ({})", ByteSize(bytes));
        for folder in folders {
            let _ = writeln!(
                out,
                "    {}\n      {}, {} files, {}",
                folder.path,
                ByteSize(folder.bytes),
                folder.files,
                age_words(folder.newest, now)
            );
        }
    }
    let _ = writeln!(
        out,
        "\n{}: {}\n\n{}",
        strings::FOUND_TOTAL,
        ByteSize(report.total_bytes),
        strings::FOUND_HOW_TO
    );
    out
}

/// The dry-run text for `clean --found`.
#[must_use]
pub fn render_found_plan(plan: &FoundPlan) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{}\n", strings::DRY_RUN_HEADER);
    for folder in &plan.folders {
        let _ = writeln!(
            out,
            "  {}\n    {}, {} files",
            folder.folder.path,
            ByteSize(folder.folder.bytes),
            folder.folder.files
        );
    }
    let _ = writeln!(
        out,
        "\n{}: {}\n{} {DEFAULT_RETENTION_DAYS} days.\n{}",
        strings::TOTAL_LABEL,
        ByteSize(plan.total_bytes()),
        strings::FOUND_UNDO_NOTE,
        strings::DRY_RUN_FOOTER
    );
    out
}

/// `leanwin clean --found PATH...`.
pub fn clean_found_command(paths: &[String], yes: bool, json: bool) -> Result<Output, String> {
    let env = environment()?;
    let plan = plan_found(&catalog()?, &env, paths).map_err(|e: FoundError| e.to_string())?;
    if !yes {
        let text = if json {
            serde_json::to_string_pretty(&serde_json::json!({
                "schema": 1, "dry_run": true, "plan": plan, "total_bytes": plan.total_bytes(),
            }))
            .map_err(|e| e.to_string())?
        } else {
            render_found_plan(&plan)
        };
        return Ok(Output { text, code: 0 });
    }
    let runtime = Runtime::for_found(&env, &plan, now_filetime()).map_err(|e| e.to_string())?;
    let report =
        run_found(&plan, &runtime).map_err(|e| format!("{}: {e}", strings::JOURNAL_FAILED))?;
    let text = if json {
        serde_json::to_string_pretty(&serde_json::json!({
            "schema": 1, "dry_run": false, "report": report,
        }))
        .map_err(|e| e.to_string())?
    } else {
        render_report(&report)
    };
    Ok(Output {
        text,
        code: report.exit_code().number(),
    })
}

#[cfg(test)]
#[path = "discover_cmd_tests.rs"]
mod tests;
