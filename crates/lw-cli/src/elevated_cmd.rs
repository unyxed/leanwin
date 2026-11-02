//! `leanwin elevated <file>`: the administrator copy that runs a system cleanup.
//!
//! Why it exists: the normal copy writes a hand-off file and relaunches itself as administrator
//! (SAFETY section 6); this is the command that copy starts. It is not for people to type. It
//! reads the hand-off, rebuilds the plan, shows it in plain words, and runs it only after the user
//! types `yes` in this window. There is no `--yes` on purpose: a valid file alone never runs
//! anything. When it ends it waits for Enter so the window does not vanish before the result can
//! be read (it also returns when there is no input, so a piped run never hangs).

use std::fmt::Write as _;
use std::io::{self, BufRead, Write};
use std::path::Path;

use lw_engine::elevated::{ElevatedError, Prepared, Preview, StepInfo, open_this_pc};
use lw_engine::system_run::{RunReport, Step, StepResult};
use lw_engine::{Done, Outcome};

use crate::strings;

/// Process exit codes of this command. The relaunching copy cannot see them (the journal is the
/// record), but the sandbox test and scripts can.
const OK: u8 = 0;
const PROBLEM: u8 = 1;
const DECLINED: u8 = 2;
/// How often the window says it is still working.
const STILL_WORKING_EVERY: std::time::Duration = std::time::Duration::from_secs(20);

/// Runs the command on this PC. `com_problem` is what `prepare_for_restore_points` said, if it
/// failed: it was run first thing in the process and is only reported here.
pub fn run_command(file: &Path, com_problem: Option<&str>) -> u8 {
    let stdin = io::stdin();
    // Not a held lock: the ticker prints from another thread while the cleanup runs.
    let mut stdout = io::stdout();
    session(
        open_this_pc(file),
        com_problem,
        &mut stdin.lock(),
        &mut stdout,
        &Prepared::preview_on_this_pc,
        &|prepared| {
            crate::ticker::while_working(
                STILL_WORKING_EVERY,
                &|time| println!("{} {time}", strings::ELEVATED_STILL_WORKING),
                || prepared.run_on_this_pc(),
            )
        },
    )
}

/// The whole conversation: show the plan, ask, run, report, wait. Returns the exit code.
pub fn session<R: BufRead, W: Write>(
    opened: Result<Prepared, ElevatedError>,
    com_problem: Option<&str>,
    input: &mut R,
    out: &mut W,
    preview: &dyn Fn(&Prepared) -> Preview,
    run: &dyn Fn(&Prepared) -> io::Result<RunReport>,
) -> u8 {
    let code = conversation(opened, com_problem, input, out, preview, run);
    // Whatever happened, keep the window open until the user has read it.
    let _ = writeln!(out, "\n{}", strings::ELEVATED_PRESS_ENTER);
    let _ = out.flush();
    let mut ignored = String::new();
    let _ = input.read_line(&mut ignored);
    code
}

fn conversation<R: BufRead, W: Write>(
    opened: Result<Prepared, ElevatedError>,
    com_problem: Option<&str>,
    input: &mut R,
    out: &mut W,
    preview: &dyn Fn(&Prepared) -> Preview,
    run: &dyn Fn(&Prepared) -> io::Result<RunReport>,
) -> u8 {
    let prepared = match opened {
        Ok(prepared) => prepared,
        Err(e) => {
            let _ = writeln!(out, "{}\n{e}", strings::ELEVATED_TITLE);
            return PROBLEM;
        }
    };
    let _ = write!(
        out,
        "{}",
        render_plan(
            &prepared.target().profile,
            &prepared.describe(),
            com_problem
        )
    );
    let _ = write!(out, "{}", render_preview(&preview(&prepared)));
    let _ = write!(out, "{}", render_question());
    let _ = out.flush();
    let answer = read_answer(input);
    if !answer.eq_ignore_ascii_case("yes") {
        let _ = writeln!(
            out,
            "\n{} ({} {answer:?})",
            strings::ELEVATED_DECLINED,
            strings::ELEVATED_READ
        );
        return DECLINED;
    }
    let _ = writeln!(out, "\n{}", strings::ELEVATED_RUNNING);
    let _ = out.flush();
    match run(&prepared) {
        Ok(report) => {
            let _ = write!(out, "{}", render_result(&report));
            if report_is_clean(&report) {
                OK
            } else {
                PROBLEM
            }
        }
        Err(e) => {
            let _ = writeln!(out, "{} {e}", strings::ELEVATED_JOURNAL_FAILED);
            PROBLEM
        }
    }
}

/// One typed line, cleaned of what a pipe may add: a byte-order mark, NUL bytes (text sent as
/// UTF-16), the line end and spaces. Anything unreadable ends up as something that is not "yes".
fn read_answer<R: BufRead>(input: &mut R) -> String {
    let mut bytes = Vec::new();
    if input.read_until(b'\n', &mut bytes).is_err() {
        return String::new();
    }
    let bytes: Vec<u8> = bytes.into_iter().filter(|b| *b != 0).collect();
    String::from_utf8_lossy(&bytes)
        .trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
        .to_string()
}

/// The plan as the user sees it before anything runs.
pub fn render_plan(profile: &str, lines: &[StepInfo], com_problem: Option<&str>) -> String {
    let mut text = format!(
        "{}\n\n{} {profile}\n{}\n\n",
        strings::ELEVATED_TITLE,
        strings::ELEVATED_FOR_USER,
        strings::ELEVATED_ORDER
    );
    for (n, line) in lines.iter().enumerate() {
        let what = match &line.step {
            Step::MakeRestorePoint => strings::ELEVATED_RESTORE_POINT.to_string(),
            Step::Tool(_) | Step::Files(_) => format!(
                "{}: {}",
                line.rule_name.as_deref().unwrap_or("A Windows cleanup"),
                line.effect.as_deref().unwrap_or("")
            ),
        };
        let _ = writeln!(text, "  {}. {what}", n + 1);
        if let Some(found) = &line.found {
            match (&found.left_out, found.files + found.folders) {
                (Some(why), _) => {
                    let _ = writeln!(text, "     {} {why}", strings::ELEVATED_FILES_NONE);
                }
                (None, 0) => {
                    let _ = writeln!(text, "     {}", strings::ELEVATED_FILES_NONE);
                }
                (None, _) => {
                    let _ = writeln!(
                        text,
                        "     {} {} files, {} folders, {}.",
                        strings::ELEVATED_FILES_FOUND,
                        found.files,
                        found.folders,
                        crate::system_cmd::size(found.bytes)
                    );
                    if found.no_undo {
                        let _ = writeln!(text, "     {}", strings::ELEVATED_NO_UNDO);
                    }
                }
            }
        }
        if line.unverified {
            let _ = writeln!(text, "     {}", strings::ELEVATED_UNVERIFIED);
        }
    }
    if let Some(problem) = com_problem {
        let _ = writeln!(text, "\n{} {problem}", strings::ELEVATED_COM_PROBLEM);
    }
    text
}

/// The figures Windows reports right now for the areas the plan changes (read-only). Empty when
/// the plan changes none of them.
pub fn render_preview(preview: &Preview) -> String {
    let mut text = String::new();
    if preview.store.is_none() && preview.restore.is_none() {
        return text;
    }
    let _ = writeln!(text, "\n{}\n", strings::ELEVATED_FIGURES);
    if let Some(store) = &preview.store {
        crate::system_cmd::render_store(&mut text, store);
    }
    if let Some(restore) = &preview.restore {
        crate::system_cmd::render_restore(&mut text, restore);
    }
    text
}

/// The warning and the question.
pub fn render_question() -> String {
    format!(
        "\n{}\n{}\n> ",
        strings::ELEVATED_DONT_CLOSE,
        strings::ELEVATED_ASK
    )
}

fn describe_outcome(outcome: &Outcome) -> String {
    match outcome {
        Outcome::Done(Done::RestorePointMade) => strings::ELEVATED_RESTORE_OK.to_string(),
        Outcome::Done(Done::ToolRan {
            reboot_needed: true,
            ..
        }) => strings::ELEVATED_DONE_RESTART.to_string(),
        Outcome::Done(_) => strings::ELEVATED_DONE.to_string(),
        Outcome::Skipped(code) => format!("{} ({})", strings::ELEVATED_SKIPPED, skip_reason(code)),
        Outcome::Refused(refusal) => format!("{} {refusal}", strings::ELEVATED_REFUSED),
        Outcome::ToolFailed {
            exit_code: Some(code),
            ..
        } => format!("{} {code}.", strings::ELEVATED_TOOL_FAILED),
        Outcome::ToolFailed {
            exit_code: None,
            output,
        } => format!("{} {output}", strings::ELEVATED_NOT_STARTED),
        Outcome::Failed(error) => format!("{} {error}", strings::ELEVATED_WINDOWS_ERROR),
    }
}

fn skip_reason(code: &str) -> &'static str {
    match code {
        "restore_point_already_made" => strings::SKIP_RESTORE_ALREADY,
        "driver_gone" => strings::SKIP_DRIVER_GONE,
        "driver_changed" => strings::SKIP_DRIVER_CHANGED,
        "driver_not_older" => strings::SKIP_DRIVER_NOT_OLDER,
        "restore_point_not_deletable" => strings::SKIP_RESTORE_NOT_DELETABLE,
        "recheck_unreadable" => strings::SKIP_RECHECK_UNREADABLE,
        _ => strings::SKIP_OTHER,
    }
}

/// True when every step finished its work (or was skipped for a harmless reason).
fn report_is_clean(report: &RunReport) -> bool {
    !report.stopped_early
        && report.results.iter().all(|(_, result)| match result {
            StepResult::Ran(Outcome::Done(_) | Outcome::Skipped(_)) => true,
            StepResult::Files(r) => r.refused.is_empty() && r.failed.is_empty(),
            StepResult::Ran(_) | StepResult::NotRun(_) => false,
        })
}

/// "; 3 left alone" for a map of counts by code, or nothing when it is empty.
fn count_note(counts: &std::collections::BTreeMap<String, u64>, what: &str) -> String {
    let total: u64 = counts.values().sum();
    if total == 0 {
        String::new()
    } else {
        format!("; {total} {what}")
    }
}

/// What happened, one line per step, then what to do next.
pub fn render_result(report: &RunReport) -> String {
    let mut text = format!("{}\n\n", strings::ELEVATED_RESULT);
    let mut restart = false;
    for (n, (step, result)) in report.results.iter().enumerate() {
        let name = match step {
            Step::MakeRestorePoint => strings::ELEVATED_RESTORE_POINT_SHORT.to_string(),
            Step::Tool(op) => op.rule_id().to_string(),
            Step::Files(id) => id.clone(),
        };
        let what = match result {
            StepResult::Ran(outcome) => {
                restart |= matches!(
                    outcome,
                    Outcome::Done(Done::ToolRan {
                        reboot_needed: true,
                        ..
                    })
                );
                describe_outcome(outcome)
            }
            StepResult::Files(r) => format!(
                "{} {} items, {} given back{}{}",
                strings::ELEVATED_FILES_DONE,
                r.deleted,
                crate::system_cmd::size(r.bytes_freed),
                count_note(&r.skipped, "left alone"),
                count_note(&r.refused, "not allowed") + &count_note(&r.failed, "failed"),
            ),
            StepResult::NotRun(_) => strings::ELEVATED_NOT_RUN.to_string(),
        };
        let _ = writeln!(text, "  {}. {name}: {what}", n + 1);
    }
    if report.stopped_early {
        let _ = writeln!(text, "\n{}", strings::ELEVATED_STOPPED);
    }
    if restart {
        let _ = writeln!(text, "\n{}", strings::ELEVATED_RESTART);
    }
    if let Some(journal) = &report.journal {
        let _ = writeln!(
            text,
            "\n{} {}",
            strings::ELEVATED_JOURNAL,
            journal.display()
        );
    }
    text
}

#[cfg(test)]
#[path = "elevated_cmd_tests.rs"]
mod tests;
