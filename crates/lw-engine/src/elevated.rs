//! The administrator copy of LeanWin: from a hand-off file to a plan that may be shown and run.
//!
//! Why it exists: the normal copy writes a hand-off file and relaunches itself as administrator
//! (SAFETY section 6). The file sits where the ordinary user can write, so everything in it is
//! untrusted. This module does the whole untrusting for the elevated side, in one place:
//!
//! 1. Windows must really say this process is an administrator (checked first; the file is kept
//!    if not, so it can be tried again).
//! 2. The file is read once and removed, then checked completely (`handoff::parse_and_verify`).
//! 3. The user's settings are read from *their* profile (never the administrator's), without
//!    following any link the user may have planted.
//! 4. Every change in the file must belong to a rule the user switched on. One that is off stops
//!    the whole plan: nothing runs.
//! 5. The steps are rebuilt from the changes with `order_steps`, so the file's own order and
//!    anything it says about restore points is never trusted.
//!
//! Showing the plan and asking for confirmation belongs to the caller (the command line); the
//! Guard still approves each change when it runs (S3).

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use lw_catalog::Catalog;
use lw_config::Settings;
use lw_core::Mode;
use lw_exec::{RestorePointMaker, Spawner, read_file_in_profile};
use lw_safety::{Confinement, RuleMeta, ToolOp};
use lw_win::WinError;

use crate::clean::build_confinement;
use crate::handoff::{HandoffError, TargetUser, Verified, parse_and_verify};
use crate::now_filetime;
use crate::system::{RestoreSummary, Section, StoreReport, restore_section, store_section};
use crate::system_run::{
    ElevatedSession, ExecutorDoer, RunReport, Step, drive, order_steps, system_rule_meta,
};

/// The most a settings file may hold; a real one is a few hundred bytes.
const MAX_CONFIG_BYTES: u64 = 256 * 1024;

/// Why the administrator copy did not get as far as a plan. Each one means "nothing was done".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ElevatedError {
    /// Windows says this process does not have administrator rights.
    NotAdministrator,
    /// The hand-off file could not be read.
    File(String),
    /// The hand-off file did not pass the checks.
    Handoff(HandoffError),
    /// The user's settings could not be read safely.
    Settings(String),
    /// A change in the file belongs to a rule the user has not switched on; carries the rule's name.
    RuleNotOn(String),
    /// Something else about this PC could not be set up.
    Setup(String),
}

impl fmt::Display for ElevatedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAdministrator => f.write_str(
                "This needs administrator rights. Start it from LeanWin, or from a terminal opened as administrator.",
            ),
            Self::File(why) => write!(f, "The hand-off file could not be read: {why}"),
            Self::Handoff(e) => write!(f, "{e}"),
            Self::Settings(why) => write!(
                f,
                "The user's settings could not be read safely, so nothing was done: {why}"
            ),
            Self::RuleNotOn(name) => write!(
                f,
                "\"{name}\" is not switched on in the user's settings, so nothing was done."
            ),
            Self::Setup(why) => write!(f, "This PC could not be set up for the cleanup: {why}"),
        }
    }
}

impl std::error::Error for ElevatedError {}

/// One line of the plan to show, taken from the catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepInfo {
    /// The step.
    pub step: Step,
    /// The rule's name; `None` for the restore point.
    pub rule_name: Option<String>,
    /// What the rule's change does, in plain words.
    pub effect: Option<String>,
    /// True while the rule has not been verified on a real PC (decision D22).
    pub unverified: bool,
}

/// Read-only figures for the changes that a normal copy plans without them (it cannot read
/// these two areas), shown in the administrator window before the question.
#[derive(Debug, Clone, PartialEq)]
pub struct Preview {
    /// The component store report, when the plan cleans it.
    pub store: Option<Section<StoreReport>>,
    /// The restore points, when the plan deletes one.
    pub restore: Option<Section<RestoreSummary>>,
}

/// A hand-off that passed every check, ready to be shown and then run.
#[derive(Debug)]
pub struct Prepared {
    session: ElevatedSession,
    target: TargetUser,
    settings: Settings,
    catalog: Catalog,
    steps: Vec<Step>,
}

/// Opens the hand-off file at `path` on this PC: real clock, real profile list, real
/// administrator check, and the build's own confinement.
pub fn open_this_pc(path: &Path) -> Result<Prepared, ElevatedError> {
    let elevated = lw_win::process::is_elevated().unwrap_or(false);
    open_with(
        path,
        now_filetime(),
        &|sid| lw_win::profile::profile_image_path(sid),
        elevated,
        &build_confinement(),
    )
}

/// Opens the hand-off file with everything Windows would say supplied by the caller.
pub fn open_with(
    path: &Path,
    now: i64,
    profile_of: &dyn Fn(&str) -> Result<Option<String>, WinError>,
    elevated: bool,
    confinement: &Confinement,
) -> Result<Prepared, ElevatedError> {
    if !elevated {
        return Err(ElevatedError::NotAdministrator);
    }
    let text = lw_exec::handoff_store::consume_handoff(path, confinement)
        .map_err(|e| ElevatedError::File(e.to_string()))?;
    let verified = parse_and_verify(&text, now, profile_of).map_err(ElevatedError::Handoff)?;
    prepare(&verified, now, elevated)
}

fn prepare(verified: &Verified, now: i64, elevated: bool) -> Result<Prepared, ElevatedError> {
    let setup = |e: crate::EngineError| ElevatedError::Setup(e.to_string());
    let session = ElevatedSession::with_elevation(verified, now, elevated).map_err(setup)?;
    let catalog =
        lw_catalog::embedded().map_err(|problems| setup(crate::EngineError::Catalog(problems)))?;
    let settings = read_settings(&verified.target)?;

    for op in &verified.ops {
        match system_rule_meta(&catalog, &settings, op) {
            Some(meta) if meta.mode != Mode::Off => {}
            Some(_) => return Err(ElevatedError::RuleNotOn(rule_name(&catalog, op))),
            None => return Err(ElevatedError::Setup("a rule is missing".to_string())),
        }
    }
    Ok(Prepared {
        steps: order_steps(&verified.ops),
        session,
        target: verified.target.clone(),
        settings,
        catalog,
    })
}

fn rule_name(catalog: &Catalog, op: &ToolOp) -> String {
    catalog
        .rules()
        .iter()
        .find(|r| r.id.as_str() == op.rule_id())
        .map_or_else(|| op.rule_id().to_string(), |r| r.name.clone())
}

/// The user's settings, read from their profile with no link followed. No file means defaults
/// (every system rule is then off); a file that cannot be read safely fails closed.
fn read_settings(target: &TargetUser) -> Result<Settings, ElevatedError> {
    let fail = |why: &str| ElevatedError::Settings(why.to_string());
    let path = target
        .config_path()
        .ok_or_else(|| fail("the hand-off does not say where they are."))?;
    let text = read_file_in_profile(
        Path::new(&target.profile),
        &PathBuf::from(&path),
        MAX_CONFIG_BYTES,
    )
    .map_err(|e| ElevatedError::Settings(e.to_string()))?;
    let settings = text.map_or_else(Settings::defaults, |t| Settings::parse(&t));
    match settings.file_problem() {
        Some(problem) => Err(ElevatedError::Settings(problem.to_string())),
        None => Ok(settings),
    }
}

impl Prepared {
    /// Whose profile this is for.
    #[must_use]
    pub fn target(&self) -> &TargetUser {
        &self.target
    }

    /// What will run, in this order. Rebuilt here; never the file's own order.
    #[must_use]
    pub fn steps(&self) -> &[Step] {
        &self.steps
    }

    /// The steps with the rule names and plain-language effects, for showing before anything runs.
    #[must_use]
    pub fn describe(&self) -> Vec<StepInfo> {
        self.steps
            .iter()
            .map(|step| match step {
                Step::MakeRestorePoint => StepInfo {
                    step: step.clone(),
                    rule_name: None,
                    effect: None,
                    unverified: false,
                },
                Step::Tool(op) => {
                    let rule = self
                        .catalog
                        .rules()
                        .iter()
                        .find(|r| r.id.as_str() == op.rule_id());
                    StepInfo {
                        step: step.clone(),
                        rule_name: rule.map(|r| r.name.clone()),
                        effect: rule.map(|r| r.explain.effect.clone()),
                        unverified: rule.is_none_or(|r| !r.verified),
                    }
                }
            })
            .collect()
    }

    /// Asks Windows (read-only) for the figures behind the changes in this plan, so the user
    /// sees them before the question. Only the areas the plan changes are read.
    #[must_use]
    pub fn preview(&self, spawner: &dyn Spawner) -> Preview {
        let changes = |wanted: fn(&ToolOp) -> bool| {
            self.steps
                .iter()
                .any(|s| matches!(s, Step::Tool(op) if wanted(op)))
        };
        let store = changes(|op| {
            matches!(
                op,
                ToolOp::CleanComponentStore | ToolOp::ResetBaseComponentStore
            )
        })
        .then(|| store_section(spawner));
        let restore = changes(|op| matches!(op, ToolOp::DeleteOldestRestorePoint(_)))
            .then(|| restore_section(spawner));
        Preview { store, restore }
    }

    /// The same, with Windows' real tools (read-only questions only).
    #[must_use]
    pub fn preview_on_this_pc(&self) -> Preview {
        match lw_exec::SystemSpawner::new() {
            Ok(spawner) => self.preview(&spawner),
            Err(e) => {
                let why = format!("Windows' system folder is unknown ({e}).");
                Preview {
                    store: Some(Section::Unreadable(why.clone())),
                    restore: Some(Section::Unreadable(why)),
                }
            }
        }
    }

    /// The rule behind a change, with the mode the user's settings give it.
    #[must_use]
    pub fn rule_for(&self, op: &ToolOp) -> Option<RuleMeta> {
        system_rule_meta(&self.catalog, &self.settings, op)
    }

    /// Runs the plan. Each change is approved by the Guard, journaled in the user's own journal
    /// folder, and checked again against Windows right before it starts. `spawner` and `maker`
    /// are the real ones in the elevated program and fakes in tests.
    pub fn run(
        &self,
        spawner: &dyn Spawner,
        maker: &dyn RestorePointMaker,
    ) -> io::Result<RunReport> {
        let mut executor = self.session.executor()?;
        let rules = |op: &ToolOp| self.rule_for(op);
        let journal = executor.journal_path().to_path_buf();
        let mut report = {
            let mut doer = ExecutorDoer::new(&mut executor, &rules, spawner, maker);
            drive(&self.steps, &mut doer)?
        };
        report.journal = Some(journal);
        Ok(report)
    }

    /// Runs the plan with Windows' real tools. This is the only place that builds the real
    /// launcher and the real restore point maker; no test calls it (they would change this PC).
    pub fn run_on_this_pc(&self) -> io::Result<RunReport> {
        let spawner = lw_exec::SystemSpawner::new()
            .map_err(|e| io::Error::other(format!("Windows' system folder is unknown: {e}")))?;
        self.run(&spawner, &lw_exec::SystemRestorePointMaker)
    }
}

/// Gets this process ready to make restore points: COM and its security, once. The administrator
/// copy calls this as its very first act, before any other Windows call, because Windows accepts
/// the security set-up only before other COM use. It makes no restore point, and a failure is
/// remembered and reported by the restore point step, not here.
pub fn prepare_for_restore_points() -> Result<(), String> {
    lw_exec::prepare_system_restore()
}

#[cfg(test)]
#[path = "elevated_tests.rs"]
mod tests;
