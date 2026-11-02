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
    AuthorizedTool, GuardContext, QueryOp, Refusal, RestorePointStatus, RuleMeta, SystemTool,
    ToolCommand, ToolOp, authorize_tool,
};
use lw_win::WinError;
use lw_win::known::{KnownFolder, known_folder};
use lw_win::text::decode_console;
use serde_json::json;

use crate::executor::{Done, Executor, Outcome};

/// Most characters of a tool's output kept in the journal.
pub const OUTPUT_LIMIT: usize = 2000;

/// `CREATE_NO_WINDOW`: do not flash a console window.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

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
    system_dir.join(tool.exe_name())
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
            .creation_flags(CREATE_NO_WINDOW)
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
    /// Runs one change through an official tool. `recheck` compares what is true now with what was
    /// true at scan time and returns a skip code if it no longer matches.
    pub fn run_tool(
        &mut self,
        rule: &RuleMeta,
        op: &ToolOp,
        restore_point: RestorePointStatus,
        spawner: &dyn Spawner,
        recheck: &dyn Fn(&ToolOp) -> Result<(), &'static str>,
    ) -> io::Result<Outcome> {
        let ctx: &GuardContext = self.ctx;
        self.run_tool_with(rule, op, spawner, recheck, |op| {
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
        authorize: impl Fn(&ToolOp) -> Result<AuthorizedTool, Refusal>,
    ) -> io::Result<Outcome> {
        let command = op.command();
        let seq = self.journal.intent(&json!({
            "action": "run_tool",
            "requester": rule.id.to_string(),
            "op": format!("{op:?}"),
            "tool": command.tool().exe_name(),
            "args": command.args(),
        }))?;

        // Cheap, pure refusals first, so a refused change never even runs the re-check.
        if let Err(refusal) = authorize(op) {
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
        let approved = match authorize(op) {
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
