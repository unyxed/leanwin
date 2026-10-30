//! Planning and running a clean: from "which rules?" to "what was done?".
//!
//! Why it exists: `leanwin clean` and the Clean screen must do exactly the same thing. A clean
//! has two steps that never blur together. **Planning** scans the chosen rules and changes
//! nothing; it is also what a dry run prints. **Running** hands every planned item to the
//! Executor, which re-checks each one with the Guard right before touching it (S1-S16), so a plan
//! is only a list of requests, never a permission.

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::path::PathBuf;

use lw_catalog::{Catalog, Kind, Rule};
use lw_core::{Mode, Tier};
use lw_exec::{Done, Executor, Outcome, QuarantineRoots};
use lw_features::{Claim, Item, TICKS_PER_HOUR, now_filetime, paths};
use lw_safety::{
    Action, CanonicalPath, Confinement, GuardContext, Limits, Requester, RuleMeta, canonicalize,
};
use serde::Serialize;

use crate::EngineError;
use crate::env::Environment;
use crate::scan::SkipReport;

/// Which rules a clean covers. Choosing nothing is an error, never "everything".
#[derive(Debug, Clone, Default)]
pub struct Selection {
    /// Rules named one by one.
    pub rules: Vec<String>,
    /// Every rule (narrowed by `tier` when that is set).
    pub all_rules: bool,
    /// Only rules of this tier.
    pub tier: Option<Tier>,
}

/// Why a clean could not even be planned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CleanRequestError {
    /// No rule, `--all-rules` or `--tier` was given.
    NothingChosen,
    /// A named rule is not in the catalog.
    UnknownRule(String),
}

impl fmt::Display for CleanRequestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CleanRequestError::NothingChosen => f.write_str(
                "Choose what to clean: --rule ID (repeat it for more), --tier safe, or --all-rules.",
            ),
            CleanRequestError::UnknownRule(id) => write!(f, "There is no rule called `{id}`."),
        }
    }
}

impl std::error::Error for CleanRequestError {}

/// How a rule's files leave the disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Removal {
    /// Deleted for good (the safe tier regenerates its data).
    Delete,
    /// Moved into the undo store first.
    Quarantine,
}

/// One rule's share of a plan.
#[derive(Debug, Clone, Serialize)]
pub struct PlannedRule {
    /// Rule id.
    pub id: String,
    /// Name shown to the user.
    pub name: String,
    /// Risk tier.
    pub tier: &'static str,
    /// What happens to the files.
    pub removal: Removal,
    /// Files that would go.
    pub files: u64,
    /// Folders that would go once empty.
    pub folders: u64,
    /// Space those files take on disk.
    pub bytes: u64,
    /// What the scan left out.
    pub skipped: SkipReport,
    #[serde(skip)]
    items: Vec<Item>,
    #[serde(skip)]
    meta: RuleMeta,
    /// Programs that must be closed while the rule runs; checked again right before it does.
    #[serde(skip)]
    apps_closed: Vec<String>,
}

/// A rule that was asked for but is not part of the plan, and why.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct LeftOut {
    /// Rule id.
    pub id: String,
    /// Name shown to the user.
    pub name: String,
    /// Plain-language reason.
    pub reason: String,
}

/// What a clean would do. Building one changes nothing.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Plan {
    /// Rules that have something to do.
    pub rules: Vec<PlannedRule>,
    /// Rules that were asked for but cannot be cleaned.
    pub left_out: Vec<LeftOut>,
}

impl Plan {
    /// Space the planned files take on disk.
    #[must_use]
    pub fn total_bytes(&self) -> u64 {
        self.rules.iter().map(|r| r.bytes).sum()
    }

    /// True when no rule has anything to remove.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rules.iter().all(|r| r.files == 0 && r.folders == 0)
    }
}

fn selected<'a>(
    catalog: &'a Catalog,
    selection: &Selection,
) -> Result<Vec<&'a Rule>, CleanRequestError> {
    if selection.rules.is_empty() && !selection.all_rules && selection.tier.is_none() {
        return Err(CleanRequestError::NothingChosen);
    }
    for id in &selection.rules {
        if !catalog.rules().iter().any(|r| r.id.as_str() == id) {
            return Err(CleanRequestError::UnknownRule(id.clone()));
        }
    }
    let everything = selection.all_rules || selection.tier.is_some();
    Ok(catalog
        .rules()
        .iter()
        .filter(|rule| {
            let named = selection.rules.iter().any(|id| id == rule.id.as_str());
            let by_tier = selection.tier.is_none_or(|tier| rule.tier == tier);
            named || (everything && by_tier)
        })
        .collect())
}

fn left_out(rule: &Rule, reason: impl Into<String>) -> LeftOut {
    LeftOut {
        id: rule.id.to_string(),
        name: rule.name.clone(),
        reason: reason.into(),
    }
}

fn removal_for(rule: &Rule) -> Option<Removal> {
    match rule.tier {
        Tier::Safe => Some(Removal::Delete),
        Tier::Moderate if rule.quarantine_optout_reason.is_some() && !rule.quarantine => {
            Some(Removal::Delete)
        }
        Tier::Moderate => Some(Removal::Quarantine),
        // System rules go through official tools and review items are approved one by one;
        // neither belongs to this command.
        Tier::System | Tier::Review => None,
    }
}

pub(crate) fn meta_for(rule: &Rule, claim: &Claim, mode: Mode) -> RuleMeta {
    RuleMeta {
        id: rule.id.clone(),
        tier: rule.tier,
        mode,
        max_mode: rule.max_mode,
        roots: claim.roots.clone(),
        include: claim.include.clone(),
        exclude: claim.exclude.clone(),
        needs_admin: rule.admin,
        min_age_ticks: (rule.min_age_hours > 0)
            .then(|| i64::from(rule.min_age_hours).saturating_mul(TICKS_PER_HOUR)),
        quarantine_optout: rule.quarantine_optout_reason.is_some(),
        allow_link_target: false,
    }
}

/// The programs running right now, or `None` when Windows would not say (the safe answer is then
/// "assume they are running").
fn running_now() -> Option<Vec<String>> {
    lw_win::process::running_process_names().ok()
}

/// Why a rule must wait because of the programs it needs closed, if it must.
fn blocked_by(apps_closed: &[String], running: Option<&[String]>) -> Option<String> {
    if apps_closed.is_empty() {
        return None;
    }
    let Some(running) = running else {
        return Some(format!(
            "Windows would not say whether {} is open, so it was left alone.",
            apps_closed.join(", ")
        ));
    };
    let open: Vec<&str> = apps_closed
        .iter()
        .filter(|app| running.iter().any(|name| name.eq_ignore_ascii_case(app)))
        .map(String::as_str)
        .collect();
    (!open.is_empty()).then(|| format!("Close {} first, then try again.", open.join(", ")))
}

/// Scans the chosen rules and returns what a clean would do. Nothing is changed.
pub fn build_plan(
    catalog: &Catalog,
    env: &Environment,
    selection: &Selection,
    now: i64,
) -> Result<Plan, CleanRequestError> {
    build_plan_with(catalog, env, selection, now, running_now().as_deref())
}

/// Like [`build_plan`], with the list of running programs supplied (`None` = unknown).
pub fn build_plan_with(
    catalog: &Catalog,
    env: &Environment,
    selection: &Selection,
    now: i64,
    running: Option<&[String]>,
) -> Result<Plan, CleanRequestError> {
    let rules = selected(catalog, selection)?;
    let mut bad_roots: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for problem in catalog.check_roots(&env.tokens, &env.protected) {
        if let Some(rule) = problem.rule {
            bad_roots.entry(rule).or_default().push(problem.message);
        }
    }
    let mut plan = Plan::default();
    for rule in rules {
        if !rule.enabled {
            plan.left_out.push(left_out(rule, rule.note.clone()));
        } else if env.settings.effective(rule).mode == Mode::Off {
            let why = env
                .settings
                .effective(rule)
                .problem
                .unwrap_or_else(|| "Turned off in your settings.".to_string());
            plan.left_out.push(left_out(rule, why));
        } else if let Some(reasons) = bad_roots.get(rule.id.as_str()) {
            plan.left_out.push(left_out(rule, reasons.join("; ")));
        } else if let Some(why) = blocked_by(&rule.apps_closed, running) {
            plan.left_out.push(left_out(rule, why));
        } else if !matches!(rule.kind, Kind::Paths) {
            plan.left_out.push(left_out(
                rule,
                "rules that run a tool cannot be cleaned yet",
            ));
        } else if let Some(removal) = removal_for(rule) {
            match Claim::of(rule, &env.tokens) {
                Ok(claim) => {
                    let mode = env.settings.effective(rule).mode;
                    plan.rules.push(plan_rule(rule, &claim, removal, mode, now));
                }
                Err(e) => plan.left_out.push(left_out(rule, e.to_string())),
            }
        } else {
            plan.left_out.push(left_out(
                rule,
                "this kind of rule is not cleaned by this command",
            ));
        }
    }
    Ok(plan)
}

fn plan_rule(rule: &Rule, claim: &Claim, removal: Removal, mode: Mode, now: i64) -> PlannedRule {
    let finding = paths::scan(rule, claim, now);
    // A folder is only removed when it is empty (the Executor's rule), and a folder is never
    // moved into the undo store, so quarantine plans carry files only.
    let items: Vec<Item> = finding
        .items
        .into_iter()
        .filter(|item| removal == Removal::Delete || !item.identity.is_dir)
        .collect();
    let folders = items.iter().filter(|i| i.identity.is_dir).count() as u64;
    let s = &finding.skips;
    PlannedRule {
        id: rule.id.to_string(),
        name: rule.name.clone(),
        tier: rule.tier.as_str(),
        removal,
        files: items.len() as u64 - folders,
        folders,
        bytes: items.iter().map(|i| i.allocated).sum(),
        skipped: SkipReport {
            links: s.links,
            cloud: s.cloud,
            system: s.system,
            too_new: s.too_new,
            unreadable: s.unreadable,
            roots_missing: s.roots_missing,
        },
        items,
        meta: meta_for(rule, claim, mode),
        apps_closed: rule.apps_closed.clone(),
    }
}

/// Everything a run needs from the machine. Tests build their own with a test root.
#[derive(Debug)]
pub struct Runtime {
    /// What the Guard knows about this session.
    pub ctx: GuardContext,
    /// Where the journal of this session is written.
    pub journal_dir: PathBuf,
    /// The undo store of each drive.
    pub quarantine: QuarantineRoots,
    /// This session's id.
    pub session: String,
}

impl Runtime {
    /// The real setup for this PC: LeanWin's own folders are added to the protected list, the
    /// confinement follows the build (S16), and the undo store sits on every drive the plan
    /// touches.
    pub fn this_pc(env: &Environment, plan: &Plan, now: i64) -> Result<Runtime, EngineError> {
        let drives = plan
            .rules
            .iter()
            .flat_map(|r| r.items.iter().map(|i| i.identity.path.drive()))
            .collect();
        Runtime::for_drives(env, drives, now)
    }

    /// The same setup for history, restore and purge: the undo store of every drive that has one.
    pub fn for_undo(env: &Environment, now: i64) -> Result<Runtime, EngineError> {
        Runtime::for_drives(env, crate::undo::discover_drives(), now)
    }

    pub(crate) fn for_drives(
        env: &Environment,
        mut drives: Vec<char>,
        now: i64,
    ) -> Result<Runtime, EngineError> {
        let journal_dir = PathBuf::from(&env.local_app_data)
            .join("LeanWin")
            .join("journal");
        drives.sort_unstable();
        drives.dedup();
        let mut quarantine = QuarantineRoots::new();
        let mut leanwin_roots = vec![canonical(
            &PathBuf::from(&env.local_app_data).join("LeanWin"),
        )?];
        for drive in drives {
            let root = QuarantineRoots::standard_root(drive);
            leanwin_roots.push(canonical(root.parent().unwrap_or(&root))?);
            quarantine = quarantine.with_root(drive, root);
        }
        // The exclusions are rebuilt into the list the Guard checks at run time, not only at plan
        // time, so a folder excluded after a plan was made still stops that plan.
        let protected = crate::env::build_protected(
            &env.layout,
            &env.user_data_folders,
            leanwin_roots,
            &env.exclusions,
        )
        .map_err(EngineError::Environment)?;
        Ok(Runtime {
            ctx: GuardContext {
                protected,
                confinement: build_confinement(),
                elevated: false,
                now,
                limits: Limits::standard(),
                large_run_confirmed: std::collections::HashSet::new(),
            },
            journal_dir,
            quarantine,
            session: session_id(now, std::process::id()),
        })
    }
}

/// Where this build may change things: only Windows Sandbox or test roots in a development
/// build (S16), anywhere in a release build. One answer for the Executor and the settings file.
pub(crate) fn build_confinement() -> Confinement {
    let dev = std::env::var("LEANWIN_DEV").is_ok_and(|v| v == "1");
    Confinement::detect_sandbox()
        .or_else(|| Confinement::unconfined(dev))
        .unwrap_or_else(|| Confinement::for_this_build(dev))
}

fn canonical(path: &std::path::Path) -> Result<CanonicalPath, EngineError> {
    canonicalize(&path.display().to_string()).map_err(|e| EngineError::Environment(e.into()))
}

/// What happened to one rule's items.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct RuleResult {
    /// Rule id.
    pub id: String,
    /// Name shown to the user.
    pub name: String,
    /// Items deleted for good.
    pub deleted: u64,
    /// Items moved into the undo store.
    pub quarantined: u64,
    /// Space given back to the disk.
    pub bytes_freed: u64,
    /// Space now held by the undo store.
    pub bytes_quarantined: u64,
    /// Items left alone for a harmless reason (in use, already gone...), by code.
    pub skipped: BTreeMap<String, u64>,
    /// Items the Guard refused, by code.
    pub refused: BTreeMap<String, u64>,
    /// Items Windows reported an error for, by code.
    pub failed: BTreeMap<String, u64>,
}

/// What a run did.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RunReport {
    /// This session's id; history and restore use it.
    pub session: String,
    /// One entry per planned rule.
    pub rules: Vec<RuleResult>,
    /// Space given back to the disk, summed.
    pub freed_bytes: u64,
    /// Space now held by the undo store, summed.
    pub quarantined_bytes: u64,
}

/// The documented exit codes of the command line (PRODUCT section 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitCode {
    /// Everything went as planned.
    Ok,
    /// There was nothing to do.
    NothingToDo,
    /// Some items were skipped or failed.
    Partial,
    /// The safety checks refused something.
    Refused,
}

impl ExitCode {
    /// The number the process exits with.
    #[must_use]
    pub fn number(self) -> u8 {
        match self {
            ExitCode::Ok => 0,
            ExitCode::NothingToDo => 2,
            ExitCode::Partial => 3,
            ExitCode::Refused => 10,
        }
    }
}

impl RunReport {
    /// The exit code that describes this run.
    #[must_use]
    pub fn exit_code(&self) -> ExitCode {
        let any = |f: fn(&RuleResult) -> bool| self.rules.iter().any(f);
        if any(|r| !r.refused.is_empty()) {
            ExitCode::Refused
        } else if any(|r| !r.skipped.is_empty() || !r.failed.is_empty()) {
            ExitCode::Partial
        } else if any(|r| r.deleted + r.quarantined > 0) {
            ExitCode::Ok
        } else {
            ExitCode::NothingToDo
        }
    }
}

/// Runs a plan. Every item goes through the Executor, so each is checked by the Guard right
/// before it is touched; an `Err` means the journal could not be written, and nothing more is
/// done after that point.
pub fn run(plan: &Plan, runtime: &Runtime) -> io::Result<RunReport> {
    run_with(plan, runtime, &running_now)
}

/// Like [`run`], with the check for running programs supplied. It is called again for every rule
/// right before that rule starts, because a program may have been opened since the plan was made.
pub fn run_with(
    plan: &Plan,
    runtime: &Runtime,
    running: &dyn Fn() -> Option<Vec<String>>,
) -> io::Result<RunReport> {
    let mut executor = Executor::new(
        &runtime.ctx,
        &runtime.journal_dir,
        runtime.quarantine.clone(),
        &runtime.session,
    )?;
    let mut report = RunReport {
        session: runtime.session.clone(),
        rules: Vec::new(),
        freed_bytes: 0,
        quarantined_bytes: 0,
    };
    for planned in &plan.rules {
        if blocked_by(&planned.apps_closed, running().as_deref()).is_some() {
            let mut result = RuleResult {
                id: planned.id.clone(),
                name: planned.name.clone(),
                ..RuleResult::default()
            };
            result
                .skipped
                .insert("app_running".to_string(), planned.items.len() as u64);
            report.rules.push(result);
            continue;
        }
        let actions: Vec<Action> = planned
            .items
            .iter()
            .map(|item| match planned.removal {
                Removal::Delete => Action::Delete(item.identity.clone()),
                Removal::Quarantine => Action::Quarantine(item.identity.clone()),
            })
            .collect();
        let who = Requester::Rule(&planned.meta);
        let batch: Vec<(&Action, Requester<'_>)> = actions.iter().map(|a| (a, who)).collect();
        let outcomes = executor.run_batch(&batch)?;
        let mut result = RuleResult {
            id: planned.id.clone(),
            name: planned.name.clone(),
            ..RuleResult::default()
        };
        for (item, outcome) in planned.items.iter().zip(&outcomes) {
            tally(&mut result, item, outcome);
        }
        report.freed_bytes = report.freed_bytes.saturating_add(result.bytes_freed);
        report.quarantined_bytes = report
            .quarantined_bytes
            .saturating_add(result.bytes_quarantined);
        report.rules.push(result);
    }
    Ok(report)
}

pub(crate) fn tally(result: &mut RuleResult, item: &Item, outcome: &Outcome) {
    match outcome {
        Outcome::Done(Done::Quarantined { .. }) => {
            result.quarantined += 1;
            result.bytes_quarantined = result.bytes_quarantined.saturating_add(item.allocated);
        }
        Outcome::Done(_) => {
            result.deleted += 1;
            result.bytes_freed = result.bytes_freed.saturating_add(item.allocated);
        }
        Outcome::Skipped(_) => *result.skipped.entry(outcome.code()).or_insert(0) += 1,
        Outcome::Refused(_) => *result.refused.entry(outcome.code()).or_insert(0) += 1,
        Outcome::Failed(_) => *result.failed.entry(outcome.code()).or_insert(0) += 1,
    }
}

/// A readable, file-name-safe id for a session: `20261030T153012Z-<pid>`.
#[must_use]
pub fn session_id(filetime: i64, pid: u32) -> String {
    let secs = filetime.div_euclid(10_000_000) - 11_644_473_600;
    let days = secs.div_euclid(86_400);
    let time = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z-{pid}",
        time / 3600,
        time % 3600 / 60,
        time % 60
    )
}

/// Days since 1970-01-01 to a calendar date (Howard Hinnant's `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// Plans a clean on this PC.
pub fn plan_this_pc(selection: &Selection) -> Result<(Plan, Environment), EngineError> {
    let catalog = lw_catalog::embedded().map_err(EngineError::Catalog)?;
    let env = Environment::detect().map_err(EngineError::Environment)?;
    let plan = build_plan(&catalog, &env, selection, now_filetime()).map_err(EngineError::Clean)?;
    Ok((plan, env))
}

#[cfg(test)]
#[path = "clean_tests.rs"]
mod tests;
