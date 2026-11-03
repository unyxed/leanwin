//! Planning and running the Windows system cleanups (component store, old drivers, old restore
//! points, hibernation file).
//!
//! Why it exists: the Guard and the Executor decide whether *one* change may run; this module
//! decides *which* changes make up a run, in what order, and what happens when one fails. The
//! order matters for safety (S12):
//!
//! 1. Restore-point deletions come first, at most one per drive. If our own new restore point
//!    existed already, "two restore points exist" would be true by our doing and the rule that
//!    the newest one is always kept would mean nothing.
//! 2. Then one restore point, but only if some remaining change needs one.
//! 3. Then the other changes, in plan order.
//!
//! The plan is pure: it only reads a [`SystemReport`]. Before each driver removal or restore point
//! deletion the run asks Windows again (never one cached listing), and anything unreadable or
//! changed means "skip", never "go ahead". If the restore point step fails, nothing after it
//! runs. A journal error stops the whole run at once; a single change that fails (a driver that is
//! in use, say) does not stop the others.
//!
//! The run loop is generic over a small [`Doer`] so every branch is tested; the real one,
//! [`ExecutorDoer`], only forwards to the Executor, whose Guard doors refuse everything in a
//! development build.

use std::io;
use std::path::PathBuf;

use lw_catalog::Catalog;
use lw_config::Settings;
use lw_exec::{Done, Executor, Outcome, QuarantineRoots, RestorePointMaker, Spawner, run_query};
use lw_features::system::drivers::{DriverPackage, parse_driver_list, recheck_driver};
use lw_features::system::shadows::count_shadow_copies;
use lw_safety::{
    DriveLetter, DriverName, DriverTarget, ExtraProtected, GuardContext, Limits, Patterns,
    ProtectedList, QueryOp, RuleMeta, SystemLayout, ToolOp,
};

use crate::EngineError;
use crate::clean::{Plan, RuleResult, build_confinement, run_planned_rule, session_id};
use crate::env::EnvError;
use crate::handoff::Verified;
use crate::system::{Section, SystemReport};

/// What the owner can ask for on the component store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StoreChoice {
    /// Leave it alone.
    #[default]
    Leave,
    /// The normal cleanup.
    Clean,
    /// The stronger cleanup that also makes installed updates permanent.
    ResetBase,
}

/// What the owner can ask for on the hibernation file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HibernationChoice {
    /// Leave it alone.
    #[default]
    Leave,
    /// Make it smaller (keeps Fast Startup).
    Reduced,
    /// Switch hibernation off (also ends Fast Startup).
    Off,
}

/// The cleanups the owner chose on the System screen.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Selection {
    /// The component store.
    pub store: StoreChoice,
    /// Every older copy of a driver that a newer version replaces.
    pub older_drivers: bool,
    /// The oldest restore point on each drive that has two or more.
    pub old_restore_points: bool,
    /// The hibernation file.
    pub hibernation: HibernationChoice,
    /// The Delivery Optimization cache. Planned blind, like the component store: its command is
    /// fixed and the administrator window runs it after the restore point.
    pub delivery_optimization: bool,
    /// Administrator file rules (Windows temp, crash dumps, ...), by catalog id. They are planned
    /// blind: a normal copy cannot read those folders, so the administrator window scans them and
    /// shows what it found before it asks.
    pub file_rules: Vec<String>,
}

/// One step of a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Make a Windows restore point (S12).
    MakeRestorePoint,
    /// Run one change through its official tool.
    Tool(ToolOp),
    /// Run an administrator file rule, by catalog id. What it removes is scanned by the
    /// administrator copy itself, never taken from the hand-off file.
    Files(String),
}

/// Something that was asked for and is not in the plan, with the reason in plain words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftOut {
    /// What it was.
    pub what: String,
    /// Why it was left alone.
    pub why: String,
}

/// The ordered steps of a run and what was left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemPlan {
    /// What to do, in this order.
    pub steps: Vec<Step>,
    /// What was asked for but is not planned.
    pub left_out: Vec<LeftOut>,
}

/// The description Windows shows for the restore point LeanWin makes.
pub const RESTORE_POINT_DESCRIPTION: &str = "LeanWin: before a system cleanup";

fn leave_out(list: &mut Vec<LeftOut>, what: &str, why: &str) {
    list.push(LeftOut {
        what: what.to_string(),
        why: why.to_string(),
    });
}

/// Explains a section that could not be used.
fn why_not_ready<T>(section: &Section<T>) -> &'static str {
    match section {
        Section::NeedsAdmin => "it needs administrator rights, and LeanWin does not have them.",
        Section::Unreadable(_) => "LeanWin could not read what Windows has there.",
        Section::Ready(_) => "there is nothing to do.",
    }
}

fn target_of(package: &DriverPackage) -> Option<DriverTarget> {
    DriverTarget::new(
        DriverName::parse(&package.published)?,
        &package.original,
        &package.provider,
        &package.class_guid,
        &package.version,
        package.date.map(|d| (d.year, d.month, d.day)),
    )
}

/// Orders the chosen cleanups into steps. Pure: it reads the report and changes nothing.
#[must_use]
pub fn plan_system(report: &SystemReport, selection: &Selection) -> SystemPlan {
    let mut ops: Vec<ToolOp> = Vec::new();
    let mut left_out = Vec::new();

    match selection.store {
        StoreChoice::Leave => {}
        choice => match &report.store {
            // The command is fixed and carries nothing seen at scan time, so a normal copy that
            // cannot read the report may still plan it; the administrator copy shows the real
            // figures before it asks.
            Section::Ready(_) | Section::NeedsAdmin => {
                ops.push(if choice == StoreChoice::ResetBase {
                    ToolOp::ResetBaseComponentStore
                } else {
                    ToolOp::CleanComponentStore
                });
            }
            other @ Section::Unreadable(_) => {
                leave_out(&mut left_out, "The component store", why_not_ready(other));
            }
        },
    }

    if selection.delivery_optimization {
        ops.push(ToolOp::ClearDeliveryOptimizationCache);
    }

    if selection.older_drivers {
        match &report.drivers {
            Section::Ready(summary) => {
                for package in &summary.older {
                    match target_of(package) {
                        Some(target) => ops.push(ToolOp::DeleteDriver(target)),
                        None => leave_out(
                            &mut left_out,
                            &format!("Driver {}", package.published),
                            "Windows did not describe it completely, so it is left alone.",
                        ),
                    }
                }
            }
            other => leave_out(&mut left_out, "Old driver packages", why_not_ready(other)),
        }
    }

    if selection.old_restore_points {
        match &report.restore {
            Section::Ready(summary) => {
                let mut seen = Vec::new();
                for drive in &summary.deletable_drives {
                    let Some(letter) = DriveLetter::parse(*drive) else {
                        continue;
                    };
                    if !seen.contains(&letter.get()) {
                        seen.push(letter.get());
                        ops.push(ToolOp::DeleteOldestRestorePoint(letter));
                    }
                }
            }
            // Without administrator rights the list cannot be read: plan the system drive
            // only. The fresh re-check (two or more recognised points) stays the gate.
            Section::NeedsAdmin => match DriveLetter::parse(report.system_drive) {
                Some(letter) => ops.push(ToolOp::DeleteOldestRestorePoint(letter)),
                None => leave_out(
                    &mut left_out,
                    "Old restore points",
                    "Windows did not say which drive it is on.",
                ),
            },
            other @ Section::Unreadable(_) => {
                leave_out(&mut left_out, "Old restore points", why_not_ready(other));
            }
        }
    }

    match selection.hibernation {
        HibernationChoice::Leave => {}
        choice => match &report.hibernation {
            Section::Ready(Some(_)) => ops.push(if choice == HibernationChoice::Off {
                ToolOp::HibernateOff
            } else {
                ToolOp::HibernateReduced
            }),
            Section::Ready(None) => leave_out(
                &mut left_out,
                "The hibernation file",
                "there is no hibernation file.",
            ),
            other => leave_out(&mut left_out, "The hibernation file", why_not_ready(other)),
        },
    }

    SystemPlan {
        steps: order_steps_with_rules(&ops, &selection.file_rules),
        left_out,
    }
}

/// Puts changes in the order a run must follow. The planner uses it, and so does the
/// administrator copy on what it read from the hand-off file, so the two cannot disagree and the
/// file's own order is never trusted:
///
/// 1. restore-point deletions first (an operation names only its drive, so repeats are exact
///    duplicates and there is at most one per drive);
/// 2. one restore point, only if some other change needs one;
/// 3. the rest, in the order given.
///
/// Exact duplicates are dropped, and making the updates permanent absorbs the plain cleanup,
/// which it does anyway.
#[must_use]
pub fn order_steps_with_rules(ops: &[ToolOp], rules: &[String]) -> Vec<Step> {
    let mut steps = order_steps(ops);
    // File rules come last. They need no restore point, but a run that stops because the restore
    // point could not be made stops entirely (see `drive`), file rules included.
    for rule in rules {
        let step = Step::Files(rule.clone());
        if !steps.contains(&step) {
            steps.push(step);
        }
    }
    steps
}

/// The tool steps in their safe order; see [`order_steps_with_rules`] for file rules too.
#[must_use]
pub fn order_steps(ops: &[ToolOp]) -> Vec<Step> {
    let mut unique: Vec<&ToolOp> = Vec::new();
    for op in ops {
        if !unique.contains(&op) {
            unique.push(op);
        }
    }
    let reset_base = unique.contains(&&ToolOp::ResetBaseComponentStore);
    unique.retain(|op| !(reset_base && **op == ToolOp::CleanComponentStore));
    let (deletions, changes): (Vec<&ToolOp>, Vec<&ToolOp>) =
        unique.into_iter().partition(|op| !op.needs_restore_point());
    let mut steps: Vec<Step> = deletions.into_iter().cloned().map(Step::Tool).collect();
    if !changes.is_empty() {
        steps.push(Step::MakeRestorePoint);
    }
    steps.extend(changes.into_iter().cloned().map(Step::Tool));
    steps
}

fn listing(spawner: &dyn Spawner, query: QueryOp) -> Result<String, &'static str> {
    run_query(spawner, query)
        .map(|r| r.text)
        .map_err(|_| "recheck_unreadable")
}

/// Asks Windows again, right before a change, whether it still matches what the plan was made
/// from. `Err` carries a stable code and means "skip it". Anything that cannot be read counts as
/// a mismatch.
pub fn recheck(spawner: &dyn Spawner, op: &ToolOp) -> Result<(), &'static str> {
    match op {
        ToolOp::DeleteDriver(target) => {
            let text = listing(spawner, QueryOp::DriverList)?;
            let current = parse_driver_list(&text).map_err(|_| "recheck_unreadable")?;
            recheck_driver(&current, target)
        }
        ToolOp::DeleteOldestRestorePoint(drive) => {
            let text = listing(spawner, QueryOp::ShadowCopies)?;
            let copies = count_shadow_copies(&text).map_err(|_| "recheck_unreadable")?;
            if copies.may_delete_oldest(drive.get()) {
                Ok(())
            } else {
                Err("restore_point_not_deletable")
            }
        }
        _ => Ok(()),
    }
}

/// The catalog rule behind a change, with the mode the user's settings give it. A rule that is
/// switched off (every system rule is, until the owner turns it on) stays `Off` and the Guard
/// refuses it. `None` when the catalog has no such rule.
#[must_use]
pub fn system_rule_meta(catalog: &Catalog, settings: &Settings, op: &ToolOp) -> Option<RuleMeta> {
    let rule = catalog
        .rules()
        .iter()
        .find(|r| r.id.as_str() == op.rule_id())?;
    Some(RuleMeta {
        id: rule.id.clone(),
        tier: rule.tier,
        mode: settings.effective(rule).mode,
        max_mode: rule.max_mode,
        roots: Vec::new(),
        include: Patterns::none(),
        exclude: Patterns::none(),
        needs_admin: rule.admin,
        min_age_ticks: None,
        quarantine_optout: false,
        allow_link_target: false,
    })
}

/// The exact command line of a change, with the tool's full path, as it will be started. For
/// showing to the user; the Executor builds the real one from the same operation.
#[must_use]
pub fn command_line(op: &ToolOp) -> String {
    let command = op.command();
    let folder = lw_win::known::known_folder(lw_win::known::KnownFolder::System).ok();
    let program = match folder {
        Some(dir) => format!(
            "{}\\{}",
            dir.trim_end_matches('\\'),
            command.tool().relative_path()
        ),
        None => command.tool().relative_path().to_string(),
    };
    std::iter::once(program)
        .chain(command.args().iter().cloned())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The command line the component store cleanup will run, for showing.
#[must_use]
pub fn store_command_line(reset_base: bool) -> String {
    command_line(&if reset_base {
        ToolOp::ResetBaseComponentStore
    } else {
        ToolOp::CleanComponentStore
    })
}

/// The command line for removing one older driver package, for showing. `None` when the package
/// cannot be described completely (such a package is never removed).
#[must_use]
pub fn driver_command_line(package: &DriverPackage) -> Option<String> {
    target_of(package).map(|t| command_line(&ToolOp::DeleteDriver(t)))
}

/// The command line for deleting the oldest restore point on `drive`, for showing.
#[must_use]
pub fn restore_point_command_line(drive: char) -> Option<String> {
    DriveLetter::parse(drive).map(|d| command_line(&ToolOp::DeleteOldestRestorePoint(d)))
}

/// The command line for emptying the Delivery Optimization cache, for showing.
#[must_use]
pub fn delivery_optimization_command_line() -> String {
    command_line(&ToolOp::ClearDeliveryOptimizationCache)
}

/// The command line for the hibernation file (`off`, or make it smaller), for showing.
#[must_use]
pub fn hibernation_command_line(off: bool) -> String {
    command_line(&if off {
        ToolOp::HibernateOff
    } else {
        ToolOp::HibernateReduced
    })
}

/// What became of one step.
#[derive(Debug)]
pub enum StepResult {
    /// The step was tried; this is what the Executor reported.
    Ran(Outcome),
    /// A file rule ran; this is what happened to its items.
    Files(RuleResult),
    /// The step was never started, with a stable code.
    NotRun(&'static str),
}

/// The result of a whole run.
#[derive(Debug)]
pub struct RunReport {
    /// Each step with its result, in order.
    pub results: Vec<(Step, StepResult)>,
    /// The run stopped before the end (the restore point step failed).
    pub stopped_early: bool,
    /// The journal file this run wrote to, when it used one.
    pub journal: Option<std::path::PathBuf>,
}

/// Whatever actually performs the steps. The real one is [`ExecutorDoer`].
pub trait Doer {
    /// Makes the restore point.
    fn make_restore_point(&mut self) -> io::Result<Outcome>;
    /// Runs one change.
    fn run_tool(&mut self, op: &ToolOp) -> io::Result<Outcome>;
    /// Runs one administrator file rule over what was scanned for it.
    fn run_rule(&mut self, rule: &str) -> io::Result<RuleResult>;
}

fn restore_point_is_in_place(outcome: &Outcome) -> bool {
    matches!(
        outcome,
        Outcome::Done(Done::RestorePointMade) | Outcome::Skipped("restore_point_already_made")
    )
}

/// Walks the steps. If the restore point step does not end with a restore point in place, nothing
/// after it runs. A journal error (`Err`) ends the run at once; the steps already done were
/// journaled before they ran.
pub fn drive(steps: &[Step], doer: &mut dyn Doer) -> io::Result<RunReport> {
    let mut results = Vec::with_capacity(steps.len());
    let mut stopped_early = false;
    for step in steps {
        if stopped_early {
            results.push((step.clone(), StepResult::NotRun("stopped_before_this_step")));
            continue;
        }
        let outcome = match step {
            Step::MakeRestorePoint => doer.make_restore_point()?,
            Step::Tool(op) => doer.run_tool(op)?,
            Step::Files(rule) => {
                results.push((step.clone(), StepResult::Files(doer.run_rule(rule)?)));
                continue;
            }
        };
        if *step == Step::MakeRestorePoint && !restore_point_is_in_place(&outcome) {
            stopped_early = true;
        }
        results.push((step.clone(), StepResult::Ran(outcome)));
    }
    Ok(RunReport {
        results,
        stopped_early,
        journal: None,
    })
}

/// The "not now?" question asked before each file rule: `Err` carries the reason.
pub type Gate<'g> = dyn Fn(&str) -> Result<(), String> + 'g;

/// Performs steps through the Executor, which asks the Guard before each one.
pub struct ExecutorDoer<'e, 'a> {
    executor: &'e mut Executor<'a>,
    rules: &'e dyn Fn(&ToolOp) -> Option<RuleMeta>,
    spawner: &'e dyn Spawner,
    maker: &'e dyn RestorePointMaker,
    plan: Option<&'e Plan>,
    gate: Option<&'e Gate<'e>>,
}

impl<'e, 'a> ExecutorDoer<'e, 'a> {
    /// `rules` finds the rule behind a change; `spawner` and `maker` are the real ones in a
    /// release build and fakes in tests.
    pub fn new(
        executor: &'e mut Executor<'a>,
        rules: &'e dyn Fn(&ToolOp) -> Option<RuleMeta>,
        spawner: &'e dyn Spawner,
        maker: &'e dyn RestorePointMaker,
    ) -> ExecutorDoer<'e, 'a> {
        ExecutorDoer {
            executor,
            rules,
            spawner,
            maker,
            plan: None,
            gate: None,
        }
    }

    /// A last question asked right before each file rule runs: `Err` means "not now" and the
    /// rule is left alone. It is asked again here, not only when the plan was made, because the
    /// user may take minutes to answer.
    #[must_use]
    pub fn with_gate(
        mut self,
        gate: &'e dyn Fn(&str) -> Result<(), String>,
    ) -> ExecutorDoer<'e, 'a> {
        self.gate = Some(gate);
        self
    }

    /// The file rules this run may carry out, already scanned by the administrator copy. A file
    /// step for a rule that is not in the plan does nothing.
    #[must_use]
    pub fn with_plan(mut self, plan: &'e Plan) -> ExecutorDoer<'e, 'a> {
        self.plan = Some(plan);
        self
    }
}

impl Doer for ExecutorDoer<'_, '_> {
    fn make_restore_point(&mut self) -> io::Result<Outcome> {
        self.executor
            .ensure_restore_point(self.maker, RESTORE_POINT_DESCRIPTION)
    }

    fn run_tool(&mut self, op: &ToolOp) -> io::Result<Outcome> {
        let Some(meta) = (self.rules)(op) else {
            return Ok(Outcome::Skipped("no_rule_for_this_change"));
        };
        let spawner = self.spawner;
        self.executor
            .run_tool(&meta, op, spawner, &|asked| recheck(spawner, asked))
    }

    fn run_rule(&mut self, rule: &str) -> io::Result<RuleResult> {
        let planned = self
            .plan
            .and_then(|plan| plan.rules.iter().find(|r| r.id == rule));
        match planned {
            Some(planned) if self.gate.is_some_and(|gate| gate(rule).is_err()) => {
                let mut result = RuleResult {
                    id: rule.to_string(),
                    name: planned.name.clone(),
                    ..RuleResult::default()
                };
                result
                    .skipped
                    .insert("not_now".to_string(), planned.files + planned.folders);
                Ok(result)
            }
            Some(planned) => run_planned_rule(self.executor, planned),
            None => Ok(RuleResult {
                id: rule.to_string(),
                name: rule.to_string(),
                ..RuleResult::default()
            }),
        }
    }
}

/// What the Guard knows for a system change: this build's confinement, the system folders, and
/// whether this process is an administrator (as the caller learned from Windows).
pub fn system_context(now: i64, elevated: bool) -> Result<GuardContext, EngineError> {
    let layout = SystemLayout::detect().map_err(|e| EngineError::Environment(e.into()))?;
    let protected = ProtectedList::new(&layout, &ExtraProtected::default())
        .map_err(|e| EngineError::Environment(e.into()))?;
    Ok(GuardContext {
        protected,
        confinement: build_confinement(),
        elevated,
        now,
        limits: Limits::standard(),
        large_run_confirmed: std::collections::HashSet::new(),
    })
}

/// Everything the administrator copy of LeanWin needs to run a system plan for another user.
///
/// It is built from a hand-off that already passed `handoff::parse_and_verify`. Two things are
/// deliberately *not* taken from the file or from the process's own folders: whether this process
/// is an administrator (asked of Windows), and where the journal goes (the target user's LeanWin
/// folder, so their History and start-up recovery see the run; `Executor::new_for_profile`
/// refuses anything that is not really inside that profile).
#[derive(Debug)]
pub struct ElevatedSession {
    ctx: GuardContext,
    profile: PathBuf,
    journal_dir: PathBuf,
    id: String,
}

impl ElevatedSession {
    /// Builds the session. `now` is the current time in `FILETIME` ticks.
    pub fn new(verified: &Verified, now: i64) -> Result<ElevatedSession, EngineError> {
        // Asked of Windows; if it cannot say, the answer is "no" and every change is refused
        // with "needs administrator rights".
        let elevated = lw_win::process::is_elevated().unwrap_or(false);
        ElevatedSession::with_elevation(verified, now, elevated)
    }

    /// The same, with the answer to "is this process an administrator?" supplied by the caller,
    /// who got it from Windows (tests supply it).
    pub fn with_elevation(
        verified: &Verified,
        now: i64,
        elevated: bool,
    ) -> Result<ElevatedSession, EngineError> {
        let local = verified.target.local_app_data().ok_or_else(|| {
            EngineError::Environment(EnvError::Windows(lw_win::WinError {
                api: "hand-off",
                // ERROR_INVALID_PARAMETER: the file did not say where the journal goes.
                hresult: 0x8007_0057_u32.cast_signed(),
            }))
        })?;
        Ok(ElevatedSession {
            ctx: system_context(now, elevated)?,
            profile: PathBuf::from(&verified.target.profile),
            journal_dir: PathBuf::from(local).join("LeanWin").join("journal"),
            id: session_id(now, std::process::id()),
        })
    }

    /// The same, with the Guard's context built by the caller: the administrator copy builds it
    /// from the verified hand-off and the machine (file rules need the user's protected folders).
    pub fn with_context(
        verified: &Verified,
        ctx: GuardContext,
    ) -> Result<ElevatedSession, EngineError> {
        let mut session = ElevatedSession::with_elevation(verified, 0, false)?;
        session.id = session_id(ctx.now, std::process::id());
        session.ctx = ctx;
        Ok(session)
    }

    /// What the Guard knows about this session.
    #[must_use]
    pub fn context(&self) -> &GuardContext {
        &self.ctx
    }

    /// Opens the Executor, with its journal in the target user's LeanWin folder.
    pub fn executor(&self) -> io::Result<Executor<'_>> {
        Executor::new_for_profile(
            &self.ctx,
            &self.profile,
            &self.journal_dir,
            QuarantineRoots::new(),
            &self.id,
        )
    }
}

#[cfg(test)]
#[path = "system_run_tests.rs"]
mod tests;
