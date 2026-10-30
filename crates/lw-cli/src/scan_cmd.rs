//! `leanwin scan`: the read-only look at what could be cleaned.
//!
//! Why it exists: it is how the owner (and the sandbox tests) see real numbers before any
//! cleaning exists. It prints either a plain table or JSON, and changes nothing.

use std::fmt::Write as _;

use lw_core::ByteSize;
use lw_engine::{RuleReport, ScanReport, ScanRequest, Status, scan_this_pc};

use crate::strings;

/// Runs the scan on this PC and returns the text to print.
pub fn run(json: bool, rule: Option<String>) -> Result<String, String> {
    let report = scan_this_pc(&ScanRequest { rule }).map_err(|e| e.to_string())?;
    if json {
        serde_json::to_string_pretty(&report).map_err(|e| e.to_string())
    } else {
        Ok(render(&report))
    }
}

fn describe(line: &RuleReport) -> String {
    match &line.status {
        Status::Scanned {
            files,
            folders,
            bytes,
            skipped,
        } => {
            if *files == 0 && *folders == 0 {
                if skipped.roots_missing > 0 && skipped.too_new == 0 {
                    strings::NOT_ON_THIS_PC.to_string()
                } else {
                    strings::NOTHING_TO_CLEAN.to_string()
                }
            } else {
                format!("{:>10}  {files} files", ByteSize(*bytes).to_string())
            }
        }
        Status::Disabled { .. } | Status::Unavailable { .. } => String::new(),
    }
}

/// The plain-language table.
#[must_use]
pub fn render(report: &ScanReport) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{}\n", strings::SCAN_HEADER);
    let width = report
        .rules
        .iter()
        .map(|r| r.name.chars().count())
        .max()
        .unwrap_or(0);
    for line in report
        .rules
        .iter()
        .filter(|r| matches!(r.status, Status::Scanned { .. }))
    {
        let _ = writeln!(
            out,
            "  {:<width$}  {:<8}  {}",
            line.name,
            line.tier,
            describe(line)
        );
    }
    section(&mut out, strings::SWITCHED_OFF, report, |s| match s {
        Status::Disabled { note } => Some(note.as_str()),
        _ => None,
    });
    section(&mut out, strings::COULD_NOT_CHECK, report, |s| match s {
        Status::Unavailable { reason } => Some(reason.as_str()),
        _ => None,
    });
    let _ = writeln!(
        out,
        "\n{}: {}",
        strings::TOTAL_LABEL,
        ByteSize(report.total_bytes)
    );
    out
}

fn section<'a>(
    out: &mut String,
    heading: &str,
    report: &'a ScanReport,
    pick: impl Fn(&'a Status) -> Option<&'a str>,
) {
    let rows: Vec<(&str, &str)> = report
        .rules
        .iter()
        .filter_map(|r| pick(&r.status).map(|why| (r.name.as_str(), why)))
        .collect();
    if rows.is_empty() {
        return;
    }
    let _ = writeln!(out, "\n{heading}:");
    for (name, why) in rows {
        let _ = writeln!(out, "  {name}: {why}");
    }
}

#[cfg(test)]
#[path = "scan_cmd_tests.rs"]
mod tests;
