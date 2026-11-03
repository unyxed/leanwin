//! Running Windows' own tools: read-only queries, and approved changes (S6).
//!
//! Why it exists: the component store, driver store, restore points, hibernation file and reserved
//! storage can only be changed safely by the tool Windows provides for each. This module is the
//! one place that starts such a tool, and it does so under these rules:
//!
//! * A change needs an [`AuthorizedTool`] from the Guard. Queries are a separate type
//!   ([`Query`]) with their own fixed command lines, so a query can never turn into a change.
//! * The tool is started by full path from the Windows system folder, never by searching, with no
//!   shell, no console window and no input. The arguments are the ones the Guard approved.
//! * The intent, with the exact arguments, is on disk before the tool starts (S11); the exit code
//!   and the start of its output are written after.
//! * The Guard is asked again right before starting, and a caller-supplied re-check runs between
//!   the two (does the thing still look like it did at scan time?).
//! * A tool is never stopped half way. It may take ten minutes; killing it could leave Windows
//!   half-serviced.
//! * Only exit code 0, and 3010 ("done, restart needed"), count as success. Anything else is a
//!   failure that is reported as it is; no code is guessed to mean "skipped".
//!
//! The real launcher is [`SystemSpawner`]; tests use a recording fake behind the [`Spawner`] trait
//! and never build the real one.

use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use lw_safety::{
    AuthorizedRestorePoint, AuthorizedTool, GuardContext, QueryOp, Refusal, RestorePointStatus,
    RuleMeta, SystemTool, ToolCommand, ToolOp, authorize_restore_point, authorize_tool,
};
use lw_win::WinError;
use lw_win::known::{KnownFolder, known_folder};
use lw_win::text::decode_console;
use serde_json::json;

use crate::executor::{Done, Executor, Outcome};

/// Most characters of a tool's output kept in the journal.
pub const OUTPUT_LIMIT: usize = 2000;

/// `CREATE_NO_WINDOW`: do not flash a console window. The tool is a console program and still
/// gets a console of its own, so closing LeanWin's window (or Ctrl+C there) is not sent to it:
/// a half-finished component store cleanup must not be cut off by a closed window.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The process creation flags every tool is started with.
pub(crate) fn tool_creation_flags() -> u32 {
    CREATE_NO_WINDOW
}

/// What a finished tool left behind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawRun {
    /// The exit code, if Windows reported one.
    pub exit_code: Option<i32>,
    /// Everything it printed (standard output, then standard error), as raw bytes.
    pub output: Vec<u8>,
}

/// One thing to start: a command line that came either from a Guard approval or from a fixed
/// read-only question. Only this crate can make one, so the launcher cannot be handed a command
/// line that did not pass through here (and so was not approved and journaled).
///
/// ```compile_fail
/// // Nothing outside lw-exec can build a launch, so nothing can bypass the Guard.
/// fn forge(command: lw_safety::ToolCommand) -> lw_exec::Launch {
///     lw_exec::Launch { command }
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    command: ToolCommand,
}

impl Launch {
    /// A change the Guard approved.
    pub(crate) fn approved(approved: &AuthorizedTool) -> Launch {
        Launch {
            command: approved.command(),
        }
    }

    /// A fixed read-only question.
    pub(crate) fn query(query: QueryOp) -> Launch {
        Launch {
            command: query.command(),
        }
    }

    /// What will be started.
    #[must_use]
    pub fn command(&self) -> &ToolCommand {
        &self.command
    }
}

/// Starts a tool and waits for it to finish.
pub trait Spawner {
    /// Runs `launch` to the end. An `Err` means the tool could not be started.
    fn run(&self, launch: &Launch) -> io::Result<RawRun>;
}

/// The full path of a tool inside the system folder.
#[must_use]
pub fn program_path_in(system_dir: &Path, tool: SystemTool) -> PathBuf {
    system_dir.join(tool.relative_path())
}

/// The real launcher. Starts tools by absolute path from the Windows system folder.
#[derive(Debug)]
pub struct SystemSpawner {
    dir: PathBuf,
}

impl SystemSpawner {
    /// Asks Windows where its system folder is (never an environment variable).
    pub fn new() -> Result<SystemSpawner, WinError> {
        Ok(SystemSpawner {
            dir: PathBuf::from(known_folder(KnownFolder::System)?),
        })
    }
}

impl Spawner for SystemSpawner {
    fn run(&self, launch: &Launch) -> io::Result<RawRun> {
        let command = launch.command();
        let program = program_path_in(&self.dir, command.tool());
        let output = Command::new(&program)
            .args(command.args())
            .current_dir(&self.dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(tool_creation_flags())
            .output()?;
        let mut bytes = output.stdout;
        bytes.extend_from_slice(&output.stderr);
        Ok(RawRun {
            exit_code: output.status.code(),
            output: bytes,
        })
    }
}

/// What a query printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryResult {
    /// The exit code, if Windows reported one. Parsers decide what to make of the text.
    pub exit_code: Option<i32>,
    /// The output, decoded the way a console shows it.
    pub text: String,
}

/// Runs a read-only query. It changes nothing, so it needs no approval.
pub fn run_query(spawner: &dyn Spawner, query: QueryOp) -> io::Result<QueryResult> {
    let run = spawner.run(&Launch::query(query))?;
    Ok(QueryResult {
        exit_code: run.exit_code,
        text: decode_console(&run.output),
    })
}

/// Makes a Windows restore point. The real one is added with the restore-point step; tests use a
/// recording fake. It can only be called with the Guard's approval.
pub trait RestorePointMaker {
    /// Makes one. An `Err` carries a short reason, which is journaled and shown.
    fn create(&self, approval: &AuthorizedRestorePoint, description: &str) -> Result<(), String>;
}

/// The real restore point maker: System Restore through its documented API. Windows reuses a
/// restore point made in the last 24 hours and still reports success, so "made" here means "one
/// exists from the last day". Never built in tests: it would make a real restore point.
#[derive(Debug, Default)]
pub struct SystemRestorePointMaker;

impl RestorePointMaker for SystemRestorePointMaker {
    fn create(&self, _approval: &AuthorizedRestorePoint, description: &str) -> Result<(), String> {
        lw_win::mutate::restore_point::create_restore_point(description)
            .map(|_sequence_number| ())
            .map_err(|e| e.to_string())
    }
}

/// Prepares the process for making restore points: COM and its security, once. The administrator
/// copy calls this as the first thing it does, before any other Windows call, because Windows
/// allows the security set-up only before other COM use. It makes no restore point. The answer is
/// remembered, so the restore point step reports a failure here instead of repeating it.
pub fn prepare_system_restore() -> Result<(), String> {
    lw_win::mutate::restore_point::prepare_com().map_err(|e| e.to_string())
}

/// The user's explicit choice, on the plan screen, to go on without a restore point (S12).
/// Only that screen should make one; using it is journaled.
#[derive(Debug)]
pub struct NoRestoreConfirmation(());

impl NoRestoreConfirmation {
    /// Call this only from the plan confirmation, after the user said "continue without a
    /// restore point".
    #[must_use]
    pub fn from_plan_confirmation() -> NoRestoreConfirmation {
        NoRestoreConfirmation(())
    }
}

/// How an exit code is understood.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitClass {
    /// The tool finished its work.
    Done {
        /// Windows asked for a restart (3010).
        reboot_needed: bool,
    },
    /// Anything else, including "no exit code".
    Failed,
}

/// Only 0 and 3010 (`ERROR_SUCCESS_REBOOT_REQUIRED`) mean success. Per-tool meanings of other
/// codes are not guessed; they are reported as failures with the number.
#[must_use]
pub fn classify_exit(code: Option<i32>) -> ExitClass {
    match code {
        Some(0) => ExitClass::Done {
            reboot_needed: false,
        },
        Some(3010) => ExitClass::Done {
            reboot_needed: true,
        },
        _ => ExitClass::Failed,
    }
}

/// The start of `text`, cut on a character boundary, for the journal.
pub(crate) fn bounded(text: &str) -> String {
    if text.chars().count() <= OUTPUT_LIMIT {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(OUTPUT_LIMIT).collect();
    cut.push('…');
    cut
}

impl Executor<'_> {
    /// Where the restore point stands for this run.
    #[must_use]
    pub fn restore_status(&self) -> RestorePointStatus {
        self.restore
    }

    /// Makes a restore point before system changes (S12), once per run. The Guard must approve
    /// it, and the attempt is journaled first. If one was already made this run, nothing happens.
    pub fn ensure_restore_point(
        &mut self,
        maker: &dyn RestorePointMaker,
        description: &str,
    ) -> io::Result<Outcome> {
        let ctx: &GuardContext = self.ctx;
        self.ensure_restore_point_with(maker, description, || authorize_restore_point(ctx))
    }

    /// The same, with the approval step supplied so tests can reach the code after it.
    pub(crate) fn ensure_restore_point_with(
        &mut self,
        maker: &dyn RestorePointMaker,
        description: &str,
        authorize: impl Fn() -> Result<AuthorizedRestorePoint, Refusal>,
    ) -> io::Result<Outcome> {
        let seq = self.journal.intent(&json!({
            "action": "restore_point",
            "description": description,
        }))?;
        let outcome = if self.restore == RestorePointStatus::Created {
            Outcome::Skipped("restore_point_already_made")
        } else {
            match authorize() {
                Err(refusal) => Outcome::Refused(refusal),
                Ok(approval) => match maker.create(&approval, description) {
                    Ok(()) => {
                        self.restore = RestorePointStatus::Created;
                        Outcome::Done(Done::RestorePointMade)
                    }
                    Err(reason) => Outcome::ToolFailed {
                        exit_code: None,
                        output: bounded(&reason),
                    },
                },
            }
        };
        self.finish(seq, &outcome)?;
        Ok(outcome)
    }

    /// Records the user's explicit choice to go on without a restore point. Does not downgrade a
    /// restore point that was already made.
    pub fn proceed_without_restore_point(
        &mut self,
        _confirmation: &NoRestoreConfirmation,
    ) -> io::Result<()> {
        let seq = self
            .journal
            .intent(&json!({ "action": "restore_point_declined" }))?;
        if self.restore == RestorePointStatus::NotDone {
            self.restore = RestorePointStatus::UserChoseToGoWithoutOne;
        }
        self.journal
            .result(seq, "ok", "restore_point_declined", None)
    }

    /// Runs one change through an official tool. `recheck` compares what is true now with what was
    /// true at scan time and returns a skip code if it no longer matches. The restore point state
    /// is the Executor's own; callers cannot state it.
    pub fn run_tool(
        &mut self,
        rule: &RuleMeta,
        op: &ToolOp,
        spawner: &dyn Spawner,
        recheck: &dyn Fn(&ToolOp) -> Result<(), &'static str>,
    ) -> io::Result<Outcome> {
        let ctx: &GuardContext = self.ctx;
        self.run_tool_with(rule, op, spawner, recheck, |op, restore_point| {
            authorize_tool(ctx, rule, op, restore_point)
        })
    }

    /// The same, with the approval step supplied so tests can reach the code after it.
    pub(crate) fn run_tool_with(
        &mut self,
        rule: &RuleMeta,
        op: &ToolOp,
        spawner: &dyn Spawner,
        recheck: &dyn Fn(&ToolOp) -> Result<(), &'static str>,
        authorize: impl Fn(&ToolOp, RestorePointStatus) -> Result<AuthorizedTool, Refusal>,
    ) -> io::Result<Outcome> {
        let restore_point = self.restore;
        let command = op.command();
        let seq = self.journal.intent(&json!({
            "action": "run_tool",
            "requester": rule.id.to_string(),
            "op": format!("{op:?}"),
            "tool": command.tool().exe_name(),
            "args": command.args(),
        }))?;

        // Cheap, pure refusals first, so a refused change never even runs the re-check.
        if let Err(refusal) = authorize(op, restore_point) {
            let outcome = Outcome::Refused(refusal);
            self.finish(seq, &outcome)?;
            return Ok(outcome);
        }
        if let Err(code) = recheck(op) {
            let outcome = Outcome::Skipped(code);
            self.finish(seq, &outcome)?;
            return Ok(outcome);
        }
        // Ask again right before starting: the re-check may have taken a while.
        let approved = match authorize(op, restore_point) {
            Ok(approved) => approved,
            Err(refusal) => {
                let outcome = Outcome::Refused(refusal);
                self.finish(seq, &outcome)?;
                return Ok(outcome);
            }
        };

        let outcome = match spawner.run(&Launch::approved(&approved)) {
            Ok(run) => {
                let output = bounded(&decode_console(&run.output));
                match (classify_exit(run.exit_code), run.exit_code) {
                    (ExitClass::Done { reboot_needed }, Some(exit_code)) => {
                        Outcome::Done(Done::ToolRan {
                            exit_code,
                            reboot_needed,
                            output,
                        })
                    }
                    _ => Outcome::ToolFailed {
                        exit_code: run.exit_code,
                        output,
                    },
                }
            }
            Err(e) => Outcome::ToolFailed {
                exit_code: None,
                output: e.to_string(),
            },
        };
        self.finish(seq, &outcome)?;
        Ok(outcome)
    }
}

#[cfg(test)]
#[path = "tools_tests.rs"]
mod tests;
