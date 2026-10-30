//! `leanwin clean`: show the plan, and only with `--yes` carry it out.
//!
//! Why it exists: it is the first command that changes anything, so it is built around one rule:
//! without `--yes` it is a dry run that prints exactly what would happen and exits. Choosing
//! nothing is an error, never "everything". The work itself is the engine's; this file only
//! turns the answer into plain words or JSON and picks the exit code.

use std::fmt::Write as _;

use lw_core::{ByteSize, Tier};
use lw_engine::{
    ExitCode, Plan, Removal, RuleResult, RunReport, Runtime, Selection, now_filetime, plan_this_pc,
    run,
};

use crate::strings;

/// What the command wants printed and the code to exit with.
#[derive(Debug, PartialEq, Eq)]
pub struct Output {
    /// Text for standard output.
    pub text: String,
    /// Process exit code (PRODUCT section 5).
    pub code: u8,
}

/// The options of the command, already parsed.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Rules named with `--rule`.
    pub rules: Vec<String>,
    /// `--all-rules`.
    pub all_rules: bool,
    /// `--tier`.
    pub tier: Option<Tier>,
    /// `--yes`: actually do it.
    pub yes: bool,
    /// `--json`.
    pub json: bool,
}

/// Plans (and with `--yes` runs) a clean on this PC.
pub fn run_command(options: &Options) -> Result<Output, String> {
    let selection = Selection {
        rules: options.rules.clone(),
        all_rules: options.all_rules,
        tier: options.tier,
    };
    let (plan, env) = plan_this_pc(&selection).map_err(|e| e.to_string())?;
    if !options.yes {
        let text = if options.json {
            json_plan(&plan)?
        } else {
            render_plan(&plan)
        };
        let code = if plan.is_empty() {
            ExitCode::NothingToDo
        } else {
            ExitCode::Ok
        };
        return Ok(Output {
            text,
            code: code.number(),
        });
    }
    let runtime = Runtime::this_pc(&env, &plan, now_filetime()).map_err(|e| e.to_string())?;
    let report = run(&plan, &runtime).map_err(|e| format!("{}: {e}", strings::JOURNAL_FAILED))?;
    let text = if options.json {
        json_report(&report)?
    } else {
        render_report(&report)
    };
    Ok(Output {
        text,
        code: report.exit_code().number(),
    })
}

fn json_plan(plan: &Plan) -> Result<String, String> {
    serde_json::to_string_pretty(&serde_json::json!({
        "schema": 1,
        "dry_run": true,
        "plan": plan,
        "total_bytes": plan.total_bytes(),
    }))
    .map_err(|e| e.to_string())
}

fn json_report(report: &RunReport) -> Result<String, String> {
    serde_json::to_string_pretty(&serde_json::json!({
        "schema": 1,
        "dry_run": false,
        "report": report,
    }))
    .map_err(|e| e.to_string())
}

/// What happens to the files of a rule, in words.
fn removal_words(removal: Removal) -> &'static str {
    match removal {
        Removal::Delete => strings::REMOVAL_DELETE,
        Removal::Quarantine => strings::REMOVAL_QUARANTINE,
    }
}

/// Why an item was not removed, in words (unknown codes are shown as they are).
#[must_use]
pub fn reason_words(code: &str) -> String {
    match code {
        "in_use" => strings::REASON_IN_USE.to_string(),
        "app_running" => strings::REASON_APP_OPEN.to_string(),
        "gone" => strings::REASON_GONE.to_string(),
        "not_empty" => strings::REASON_NOT_EMPTY.to_string(),
        "changed_since_scan" => strings::REASON_CHANGED.to_string(),
        "too_new" => strings::REASON_TOO_NEW.to_string(),
        "outside_confinement" => strings::REASON_CONFINED.to_string(),
        other => other.to_string(),
    }
}

/// The dry-run text.
#[must_use]
pub fn render_plan(plan: &Plan) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{}\n", strings::DRY_RUN_HEADER);
    let width = plan
        .rules
        .iter()
        .map(|r| r.name.chars().count())
        .max()
        .unwrap_or(0);
    for rule in &plan.rules {
        let what = if rule.files == 0 && rule.folders == 0 {
            strings::NOTHING_TO_CLEAN.to_string()
        } else {
            format!(
                "{:>10}  {} files  ({})",
                ByteSize(rule.bytes).to_string(),
                rule.files,
                removal_words(rule.removal)
            )
        };
        let _ = writeln!(out, "  {:<width$}  {what}", rule.name);
    }
    if !plan.left_out.is_empty() {
        let _ = writeln!(out, "\n{}:", strings::LEFT_OUT);
        for item in &plan.left_out {
            let _ = writeln!(out, "  {}: {}", item.name, item.reason);
        }
    }
    let _ = writeln!(
        out,
        "\n{}: {}",
        strings::TOTAL_LABEL,
        ByteSize(plan.total_bytes())
    );
    if !plan.is_empty() {
        let _ = writeln!(out, "{}", strings::DRY_RUN_FOOTER);
    }
    out
}

fn result_line(result: &RuleResult) -> String {
    let mut parts = Vec::new();
    if result.deleted > 0 {
        parts.push(format!("{} removed", result.deleted));
    }
    if result.quarantined > 0 {
        parts.push(format!("{} moved to the undo store", result.quarantined));
    }
    for (code, n) in &result.skipped {
        parts.push(format!("{n} left alone ({})", reason_words(code)));
    }
    for (code, n) in &result.refused {
        parts.push(format!("{n} kept safe by LeanWin ({})", reason_words(code)));
    }
    for (code, n) in &result.failed {
        parts.push(format!("{n} failed ({code})"));
    }
    if parts.is_empty() {
        strings::NOTHING_TO_CLEAN.to_string()
    } else {
        parts.join(", ")
    }
}

/// The text after a real run.
#[must_use]
pub fn render_report(report: &RunReport) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{}\n", strings::RUN_HEADER);
    let width = report
        .rules
        .iter()
        .map(|r| r.name.chars().count())
        .max()
        .unwrap_or(0);
    for result in &report.rules {
        let _ = writeln!(out, "  {:<width$}  {}", result.name, result_line(result));
    }
    let _ = writeln!(
        out,
        "\n{}: {}",
        strings::FREED_LABEL,
        ByteSize(report.freed_bytes)
    );
    if report.quarantined_bytes > 0 {
        let _ = writeln!(
            out,
            "{}: {}  ({} {})",
            strings::HELD_LABEL,
            ByteSize(report.quarantined_bytes),
            strings::UNDO_HINT,
            report.session
        );
    }
    out
}

#[cfg(test)]
#[path = "clean_cmd_tests.rs"]
mod tests;
