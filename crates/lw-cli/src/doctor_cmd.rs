//! `leanwin doctor`: print the engine's self-check in plain words or JSON.

use std::fmt::Write as _;

use lw_engine::{DoctorReport, Level, doctor};

use crate::clean_cmd::Output;
use crate::strings;

/// Runs the self-check. Exit code 0 when healthy, 1 when something is wrong.
pub fn run_command(json: bool) -> Result<Output, String> {
    let report = doctor();
    let text = if json {
        serde_json::to_string_pretty(&serde_json::json!({ "schema": 1, "report": report }))
            .map_err(|e| e.to_string())?
    } else {
        render(&report)
    };
    Ok(Output {
        text,
        code: u8::from(!report.healthy()),
    })
}

/// The plain-language report.
#[must_use]
pub fn render(report: &DoctorReport) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "LeanWin {} {}\n",
        report.version,
        strings::DOCTOR_HEADER
    );
    for check in &report.checks {
        let mark = match check.level {
            Level::Ok => "ok     ",
            Level::Note => "note   ",
            Level::Problem => "PROBLEM",
        };
        let _ = writeln!(out, "  {mark}  {}", check.detail);
    }
    let _ = writeln!(
        out,
        "\n{}",
        if report.healthy() {
            strings::DOCTOR_HEALTHY
        } else {
            strings::DOCTOR_PROBLEMS
        }
    );
    out
}

#[cfg(test)]
#[path = "doctor_cmd_tests.rs"]
mod tests;
