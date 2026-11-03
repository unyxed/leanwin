use std::cell::RefCell;
use std::collections::HashSet;
use std::io;

use lw_core::{Mode, Tier};
use lw_exec::{
    Done, Executor, Launch, Outcome, QuarantineRoots, RawRun, RestorePointMaker, Spawner,
};
use lw_safety::{
    AuthorizedRestorePoint, Confinement, DriveLetter, ExtraProtected, GuardContext, Limits,
    ProtectedList, QueryOp, Refusal, SystemLayout, ToolOp, canonicalize,
};

use super::*;
use crate::system::{DriverSummary, RestoreSummary, Section};
use lw_features::system::drivers::{DriverPackage, parse_driver_list};
use lw_features::system::shadows::{count_shadow_copies, parse_shadow_storage};
use lw_features::system::store::parse_store_report;

const STORE: &str = include_str!("../../../tests/fixtures/tools/dism-analyze-store.en.txt");
const DRIVERS: &str = include_str!("../../../tests/fixtures/tools/pnputil-enum-drivers.en.txt");
const STORAGE: &str = include_str!("../../../tests/fixtures/tools/vss-shadowstorage.en.txt");
const NO_COPIES: &str = include_str!("../../../tests/fixtures/tools/vss-empty-shadows.en.txt");
const SHADOWS: &str = include_str!("../../../tests/fixtures/tools/vss-shadows.en.txt");

/// The copy listing with a second restore point on the same drive.
fn two_copies() -> String {
    let body = &SHADOWS[SHADOWS.find("Contents of").unwrap()..];
    format!("{SHADOWS}\n{}", body.replace("00000002", "00000012"))
}

fn older_drivers() -> Vec<DriverPackage> {
    let all = parse_driver_list(DRIVERS).unwrap();
    lw_features::system::drivers::older_versions(&all)
        .into_iter()
        .cloned()
        .collect()
}

fn report() -> SystemReport {
    let copies = count_shadow_copies(&two_copies()).unwrap();
    SystemReport {
        store: Section::Ready(parse_store_report(STORE).unwrap()),
        drivers: Section::Ready(DriverSummary {
            total: 90,
            older: older_drivers(),
        }),
        restore: Section::Ready(RestoreSummary {
            storage: parse_shadow_storage(STORAGE).unwrap(),
            deletable_drives: vec!['C'],
            copies,
        }),
        hibernation: Section::Ready(Some(6_000_000_000)),
        pagefile: Section::Unreadable("not needed".to_string()),
        upgrade_leftovers: Section::Ready(Vec::new()),
        package_cache: Section::Ready(None),
        system_drive: 'C',
    }
}

fn everything() -> Selection {
    Selection {
        store: StoreChoice::Clean,
        older_drivers: true,
        old_restore_points: true,
        hibernation: HibernationChoice::Reduced,
        file_rules: Vec::new(),
        delivery_optimization: false,
    }
}

fn tools(plan: &SystemPlan) -> Vec<&ToolOp> {
    plan.steps
        .iter()
        .filter_map(|s| match s {
            Step::Tool(op) => Some(op),
            Step::MakeRestorePoint | Step::Files(_) => None,
        })
        .collect()
}

// ---- the plan ----

#[test]
fn restore_point_deletions_come_before_the_new_restore_point() {
    let plan = plan_system(&report(), &everything());
    assert_eq!(
        plan.steps[0],
        Step::Tool(ToolOp::DeleteOldestRestorePoint(
            DriveLetter::parse('C').unwrap()
        ))
    );
    assert_eq!(plan.steps[1], Step::MakeRestorePoint);
    // Everything after the restore point is a change that needs one.
    for step in &plan.steps[2..] {
        let Step::Tool(op) = step else {
            panic!("a second restore point: {step:?}")
        };
        assert!(op.needs_restore_point(), "{op:?}");
    }
    assert_eq!(
        plan.steps
            .iter()
            .filter(|s| **s == Step::MakeRestorePoint)
            .count(),
        1
    );
}

#[test]
fn a_plan_of_only_restore_point_deletions_never_makes_one() {
    let wanted = Selection {
        old_restore_points: true,
        ..Selection::default()
    };
    let plan = plan_system(&report(), &wanted);
    assert_eq!(
        plan.steps,
        vec![Step::Tool(ToolOp::DeleteOldestRestorePoint(
            DriveLetter::parse('C').unwrap()
        ))]
    );
}

#[test]
fn nothing_selected_means_nothing_planned() {
    let plan = plan_system(&report(), &Selection::default());
    assert_eq!(plan.steps, vec![]);
    assert_eq!(plan.left_out, vec![]);
}

#[test]
fn only_older_driver_copies_are_planned_each_with_its_full_identity() {
    let wanted = Selection {
        older_drivers: true,
        ..Selection::default()
    };
    let plan = plan_system(&report(), &wanted);
    let ops = tools(&plan);
    assert_eq!(ops.len(), older_drivers().len());
    for (op, package) in ops.iter().zip(older_drivers()) {
        let ToolOp::DeleteDriver(target) = op else {
            panic!("{op:?}")
        };
        assert_eq!(target.name().as_str(), package.published);
        assert_eq!(target.provider(), package.provider);
        assert_eq!(target.version(), package.version);
    }
    // A restore point comes first, because removing a driver can break a device.
    assert_eq!(plan.steps[0], Step::MakeRestorePoint);
}

#[test]
fn a_driver_that_cannot_be_described_completely_is_left_out_with_a_reason() {
    let mut r = report();
    let Section::Ready(summary) = &mut r.drivers else {
        panic!()
    };
    summary.older[0].provider = "  ".to_string();
    let left_alone = summary.older[0].published.clone();
    let wanted = Selection {
        older_drivers: true,
        ..Selection::default()
    };
    let plan = plan_system(&r, &wanted);
    assert_eq!(tools(&plan).len(), older_drivers().len() - 1);
    assert_eq!(plan.left_out.len(), 1);
    assert!(plan.left_out[0].what.contains(&left_alone));
    assert_ne!(plan.left_out[0].why, "");
}

#[test]
fn reset_base_replaces_the_plain_cleanup() {
    let wanted = Selection {
        store: StoreChoice::ResetBase,
        ..Selection::default()
    };
    let plan = plan_system(&report(), &wanted);
    assert_eq!(
        plan.steps,
        vec![
            Step::MakeRestorePoint,
            Step::Tool(ToolOp::ResetBaseComponentStore)
        ]
    );
}

#[test]
fn a_section_that_could_not_be_read_plans_nothing_and_says_why() {
    let mut r = report();
    r.store = Section::Unreadable("x".to_string());
    r.drivers = Section::Unreadable("x".to_string());
    r.restore = Section::Unreadable("x".to_string());
    r.hibernation = Section::Ready(None);
    let plan = plan_system(&r, &everything());
    assert_eq!(plan.steps, vec![]);
    assert_eq!(plan.left_out.len(), 4);
    assert!(plan.left_out.iter().all(|l| !l.why.is_empty()));
}

#[test]
fn without_administrator_rights_the_fixed_cleanups_are_still_planned() {
    // From a normal LeanWin the component store and the restore points cannot be read, but their
    // commands are fixed and carry no scan-time identity, so they can be planned. The
    // administrator copy shows the figures first and re-checks before each change.
    let mut r = report();
    r.store = Section::NeedsAdmin;
    r.restore = Section::NeedsAdmin;
    r.drivers = Section::Ready(DriverSummary {
        total: 0,
        older: Vec::new(),
    });
    r.hibernation = Section::Ready(None);
    let wanted = Selection {
        store: StoreChoice::Clean,
        old_restore_points: true,
        ..everything()
    };
    let plan = plan_system(&r, &wanted);
    assert_eq!(
        plan.steps,
        vec![
            Step::Tool(ToolOp::DeleteOldestRestorePoint(
                DriveLetter::parse('C').unwrap()
            )),
            Step::MakeRestorePoint,
            Step::Tool(ToolOp::CleanComponentStore),
        ]
    );
    // Only what has no scan-time identity: the hibernation file is readable, and it is absent.
    assert_eq!(plan.left_out.len(), 1);
}

#[test]
fn an_unreadable_drive_letter_never_plans_a_restore_point_deletion() {
    let mut r = report();
    r.restore = Section::NeedsAdmin;
    r.system_drive = '1';
    let wanted = Selection {
        old_restore_points: true,
        ..Selection::default()
    };
    let plan = plan_system(&r, &wanted);
    assert_eq!(plan.steps, vec![]);
    assert_eq!(plan.left_out.len(), 1);
}

#[test]
fn hibernation_is_planned_only_when_the_file_exists() {
    for choice in [HibernationChoice::Reduced, HibernationChoice::Off] {
        let wanted = Selection {
            hibernation: choice,
            ..Selection::default()
        };
        let expected = match choice {
            HibernationChoice::Reduced => ToolOp::HibernateReduced,
            _ => ToolOp::HibernateOff,
        };
        assert_eq!(
            plan_system(&report(), &wanted).steps,
            vec![Step::MakeRestorePoint, Step::Tool(expected)]
        );
        let mut none = report();
        none.hibernation = Section::Ready(None);
        assert_eq!(plan_system(&none, &wanted).steps, vec![]);
    }
}

#[test]
fn a_planned_drive_is_never_deleted_twice() {
    let mut r = report();
    let Section::Ready(restore) = &mut r.restore else {
        panic!()
    };
    restore.deletable_drives = vec!['C', 'C', 'D'];
    let wanted = Selection {
        old_restore_points: true,
        ..Selection::default()
    };
    assert_eq!(plan_system(&r, &wanted).steps.len(), 2);
}

// ---- the re-checks ----

/// Answers the questions with canned text and remembers each one asked.
struct Fake {
    drivers: io::Result<String>,
    copies: io::Result<String>,
    asked: RefCell<Vec<QueryOp>>,
}

impl Fake {
    fn new(drivers: &str, copies: &str) -> Fake {
        Fake {
            drivers: Ok(drivers.to_string()),
            copies: Ok(copies.to_string()),
            asked: RefCell::new(Vec::new()),
        }
    }
}

impl Spawner for Fake {
    fn run(&self, launch: &Launch) -> io::Result<RawRun> {
        let query = [QueryOp::DriverList, QueryOp::ShadowCopies]
            .into_iter()
            .find(|q| q.command() == *launch.command())
            .expect("a re-check asks only the listing questions");
        self.asked.borrow_mut().push(query);
        let answer = match query {
            QueryOp::DriverList => &self.drivers,
            _ => &self.copies,
        };
        match answer {
            Ok(text) => Ok(RawRun {
                exit_code: Some(1),
                output: text.as_bytes().to_vec(),
            }),
            Err(e) => Err(io::Error::new(e.kind(), "x")),
        }
    }
}

fn first_target() -> ToolOp {
    let wanted = Selection {
        older_drivers: true,
        ..Selection::default()
    };
    tools(&plan_system(&report(), &wanted))[0].clone()
}

#[test]
fn a_driver_is_rechecked_against_a_fresh_listing_each_time() {
    let fake = Fake::new(DRIVERS, "");
    let op = first_target();
    assert_eq!(recheck(&fake, &op), Ok(()));
    assert_eq!(recheck(&fake, &op), Ok(()));
    assert_eq!(
        *fake.asked.borrow(),
        [QueryOp::DriverList, QueryOp::DriverList]
    );
}

#[test]
fn a_driver_that_is_gone_or_unreadable_is_skipped_not_removed() {
    let op = first_target();
    let ToolOp::DeleteDriver(t) = &op else {
        panic!()
    };
    let gone = DRIVERS.replace(t.name().as_str(), "oem9999.inf");
    assert_eq!(recheck(&Fake::new(&gone, ""), &op), Err("driver_gone"));
    assert_eq!(
        recheck(&Fake::new("nonsense", ""), &op),
        Err("recheck_unreadable")
    );
    let mut broken = Fake::new(DRIVERS, "");
    broken.drivers = Err(io::ErrorKind::NotFound.into());
    assert_eq!(recheck(&broken, &op), Err("recheck_unreadable"));
}

#[test]
fn a_restore_point_is_deleted_only_while_two_remain_on_that_drive() {
    let op = ToolOp::DeleteOldestRestorePoint(DriveLetter::parse('C').unwrap());
    assert_eq!(recheck(&Fake::new("", &two_copies()), &op), Ok(()));
    // Another restore point went away since the scan: only one is left, so it stays.
    assert_eq!(
        recheck(&Fake::new("", SHADOWS), &op),
        Err("restore_point_not_deletable")
    );
    // No restore points at all, and an answer that cannot be read: never deleted.
    assert_eq!(
        recheck(&Fake::new("", NO_COPIES), &op),
        Err("restore_point_not_deletable")
    );
    assert_eq!(recheck(&Fake::new("", ""), &op), Err("recheck_unreadable"));
    assert_eq!(
        recheck(&Fake::new("", "garbage"), &op),
        Err("recheck_unreadable")
    );
    let mut broken = Fake::new("", SHADOWS);
    broken.copies = Err(io::ErrorKind::NotFound.into());
    assert_eq!(recheck(&broken, &op), Err("recheck_unreadable"));
    // A drive with no copies is a different drive.
    let other = ToolOp::DeleteOldestRestorePoint(DriveLetter::parse('D').unwrap());
    assert_eq!(
        recheck(&Fake::new("", &two_copies()), &other),
        Err("restore_point_not_deletable")
    );
}

#[test]
fn changes_with_nothing_to_compare_need_no_recheck() {
    let fake = Fake::new("", "");
    for op in [
        ToolOp::CleanComponentStore,
        ToolOp::ResetBaseComponentStore,
        ToolOp::HibernateReduced,
        ToolOp::HibernateOff,
    ] {
        assert_eq!(recheck(&fake, &op), Ok(()));
    }
    assert!(fake.asked.borrow().is_empty());
}

// ---- the run loop ----

struct Script {
    restore: Vec<io::Result<Outcome>>,
    tool: Vec<io::Result<Outcome>>,
    calls: Vec<String>,
}

impl Script {
    fn new(restore: Vec<io::Result<Outcome>>, tool: Vec<io::Result<Outcome>>) -> Script {
        Script {
            restore,
            tool,
            calls: Vec::new(),
        }
    }
}

impl Doer for Script {
    fn make_restore_point(&mut self) -> io::Result<Outcome> {
        self.calls.push("restore".to_string());
        self.restore.remove(0)
    }
    fn run_tool(&mut self, op: &ToolOp) -> io::Result<Outcome> {
        self.calls.push(format!("{op:?}"));
        self.tool.remove(0)
    }
    fn run_rule(&mut self, rule: &str) -> io::Result<RuleResult> {
        self.calls.push(format!("files:{rule}"));
        Ok(RuleResult::default())
    }
}

#[allow(clippy::unnecessary_wraps)]
fn ran() -> io::Result<Outcome> {
    Ok(Outcome::Done(Done::ToolRan {
        exit_code: 0,
        reboot_needed: false,
        output: String::new(),
    }))
}

#[allow(clippy::unnecessary_wraps)]
fn made() -> io::Result<Outcome> {
    Ok(Outcome::Done(Done::RestorePointMade))
}

fn steps3() -> Vec<Step> {
    vec![
        Step::MakeRestorePoint,
        Step::Tool(ToolOp::CleanComponentStore),
        Step::Tool(ToolOp::HibernateReduced),
    ]
}

#[test]
fn a_clean_run_does_every_step_in_order() {
    let mut doer = Script::new(vec![made()], vec![ran(), ran()]);
    let run = drive(&steps3(), &mut doer).unwrap();
    assert_eq!(doer.calls.len(), 3);
    assert_eq!(doer.calls[0], "restore");
    assert!(!run.stopped_early);
    assert!(
        run.results
            .iter()
            .all(|(_, r)| matches!(r, StepResult::Ran(_)))
    );
}

#[test]
fn a_restore_point_that_was_already_made_this_run_is_fine() {
    let mut doer = Script::new(
        vec![Ok(Outcome::Skipped("restore_point_already_made"))],
        vec![ran(), ran()],
    );
    assert!(!drive(&steps3(), &mut doer).unwrap().stopped_early);
}

#[test]
fn if_the_restore_point_fails_nothing_after_it_runs() {
    for bad in [
        Ok(Outcome::Refused(Refusal::NeedsAdmin)),
        Ok(Outcome::ToolFailed {
            exit_code: None,
            output: "System Restore is off".to_string(),
        }),
        Ok(Outcome::Skipped("something_else")),
    ] {
        let mut doer = Script::new(vec![bad], vec![]);
        let run = drive(&steps3(), &mut doer).unwrap();
        assert!(run.stopped_early);
        assert_eq!(doer.calls, ["restore"]);
        assert!(matches!(run.results[0].1, StepResult::Ran(_)));
        assert!(matches!(run.results[1].1, StepResult::NotRun(_)));
        assert!(matches!(run.results[2].1, StepResult::NotRun(_)));
    }
}

#[test]
fn one_failed_change_does_not_stop_the_others() {
    let failed = Ok(Outcome::ToolFailed {
        exit_code: Some(5),
        output: "in use".to_string(),
    });
    let mut doer = Script::new(vec![made()], vec![failed, ran()]);
    let run = drive(&steps3(), &mut doer).unwrap();
    assert!(!run.stopped_early);
    assert_eq!(doer.calls.len(), 3);
}

#[test]
fn a_journal_error_stops_everything_at_once() {
    let mut doer = Script::new(
        vec![made()],
        vec![Err(io::Error::other("disk full")), ran()],
    );
    assert!(drive(&steps3(), &mut doer).is_err());
    assert_eq!(doer.calls.len(), 2, "the third step must not start");

    let mut doer = Script::new(vec![Err(io::Error::other("disk full"))], vec![]);
    assert!(drive(&steps3(), &mut doer).is_err());
    assert_eq!(doer.calls, ["restore"]);
}

#[test]
fn deletions_before_a_failed_restore_point_stay_reported() {
    let steps = vec![
        Step::Tool(ToolOp::DeleteOldestRestorePoint(
            DriveLetter::parse('C').unwrap(),
        )),
        Step::MakeRestorePoint,
        Step::Tool(ToolOp::CleanComponentStore),
    ];
    let mut doer = Script::new(vec![Ok(Outcome::Refused(Refusal::NeedsAdmin))], vec![ran()]);
    let run = drive(&steps, &mut doer).unwrap();
    assert!(run.stopped_early);
    assert!(matches!(run.results[0].1, StepResult::Ran(_)));
}

// ---- the real doer, in a development build ----

fn canon(text: &str) -> lw_safety::CanonicalPath {
    canonicalize(text).unwrap()
}

fn confined_context() -> GuardContext {
    let system = SystemLayout {
        system_root: canon("C:\\Windows"),
        program_files: vec![canon("C:\\Program Files")],
        program_data: canon("C:\\ProgramData"),
        users_root: canon("C:\\Users"),
    };
    GuardContext {
        protected: ProtectedList::new(&system, &ExtraProtected::default()).unwrap(),
        // A development build: the real doors refuse every tool, so the host is never touched.
        confinement: Confinement::for_this_build(false),
        elevated: true,
        now: 0,
        limits: Limits::standard(),
        large_run_confirmed: HashSet::new(),
    }
}

/// Fails the test if anything at all is launched or made.
struct Forbidden;

impl Spawner for Forbidden {
    fn run(&self, _launch: &Launch) -> io::Result<RawRun> {
        panic!("a development build must not start any tool");
    }
}

impl RestorePointMaker for Forbidden {
    fn create(&self, _approval: &AuthorizedRestorePoint, _description: &str) -> Result<(), String> {
        panic!("a development build must not make a restore point");
    }
}

#[allow(clippy::unnecessary_wraps)]
fn rule_for(op: &ToolOp) -> Option<lw_safety::RuleMeta> {
    Some(lw_safety::RuleMeta {
        id: lw_core::RuleId::new(op.rule_id()),
        tier: Tier::System,
        mode: Mode::Ask,
        max_mode: Mode::Ask,
        roots: Vec::new(),
        include: lw_safety::Patterns::none(),
        exclude: lw_safety::Patterns::none(),
        needs_admin: true,
        min_age_ticks: None,
        quarantine_optout: false,
        allow_link_target: false,
    })
}

#[test]
fn in_a_development_build_the_real_run_launches_and_makes_nothing() {
    let dir = lw_testkit::TestRoot::new().unwrap();
    let ctx = confined_context();
    let mut executor = Executor::new(&ctx, dir.path(), QuarantineRoots::new(), "run-1").unwrap();
    let plan = plan_system(&report(), &everything());
    let mut doer = ExecutorDoer::new(&mut executor, &rule_for, &Forbidden, &Forbidden);
    let run = drive(&plan.steps, &mut doer).unwrap();
    // Every step was refused (and journaled), the restore point failed, so the run stopped.
    assert!(run.stopped_early);
    for (step, result) in &run.results {
        match result {
            StepResult::Ran(Outcome::Refused(Refusal::ToolsConfined)) | StepResult::NotRun(_) => {}
            StepResult::Ran(other) => panic!("{step:?}: {other:?}"),
            StepResult::Files(other) => panic!("{step:?}: {other:?}"),
        }
    }
    let journal = std::fs::read_to_string(executor.journal_path()).unwrap();
    assert!(journal.contains("tools_confined"), "{journal}");
}

#[test]
fn a_change_with_no_rule_is_skipped_and_never_run() {
    let dir = lw_testkit::TestRoot::new().unwrap();
    let ctx = confined_context();
    let mut executor = Executor::new(&ctx, dir.path(), QuarantineRoots::new(), "run-2").unwrap();
    let none = |_: &ToolOp| None;
    let mut doer = ExecutorDoer::new(&mut executor, &none, &Forbidden, &Forbidden);
    let outcome = doer.run_tool(&ToolOp::CleanComponentStore).unwrap();
    assert!(matches!(
        outcome,
        Outcome::Skipped("no_rule_for_this_change")
    ));
}

// ---- the rule behind each change ----

#[test]
fn every_change_has_a_system_rule_in_the_catalog_that_is_off_for_now() {
    let catalog = lw_catalog::embedded().unwrap();
    let settings = lw_config::Settings::defaults();
    let ToolOp::DeleteDriver(target) = first_target() else {
        panic!()
    };
    for op in [
        ToolOp::CleanComponentStore,
        ToolOp::ResetBaseComponentStore,
        ToolOp::DeleteDriver(target),
        ToolOp::DeleteOldestRestorePoint(DriveLetter::parse('C').unwrap()),
        ToolOp::HibernateReduced,
        ToolOp::HibernateOff,
        ToolOp::HibernateOn,
        ToolOp::DisableReservedStorage,
        ToolOp::EnableReservedStorage,
    ] {
        let meta = system_rule_meta(&catalog, &settings, &op)
            .unwrap_or_else(|| panic!("no rule for {op:?}"));
        assert_eq!(meta.id.as_str(), op.rule_id());
        assert_eq!(meta.tier, Tier::System);
        assert!(meta.needs_admin);
        // Shipped switched off: nothing runs until the owner turns it on on purpose (D22).
        assert_eq!(meta.mode, Mode::Off, "{op:?}");
    }
}

// ---- the administrator copy's session ----

fn verified_for(profile: &std::path::Path) -> Verified {
    let mut folders = std::collections::BTreeMap::new();
    folders.insert("Profile".to_string(), profile.display().to_string());
    folders.insert(
        "LocalAppData".to_string(),
        profile.join("AppData").join("Local").display().to_string(),
    );
    folders.insert(
        "RoamingAppData".to_string(),
        profile
            .join("AppData")
            .join("Roaming")
            .display()
            .to_string(),
    );
    Verified {
        target: crate::handoff::TargetUser {
            sid: "S-1-5-21-1-2-3-1001".to_string(),
            profile: profile.display().to_string(),
            folders,
        },
        ops: vec![ToolOp::CleanComponentStore],
        rules: Vec::new(),
    }
}

#[test]
fn the_elevated_session_journals_into_the_target_users_folder() {
    let root = lw_testkit::TestRoot::new().unwrap();
    let profile = root.mkdir("user").unwrap();
    let session = ElevatedSession::new(&verified_for(&profile), 0).unwrap();
    // Whether this process is an administrator is asked of Windows, never taken from the file.
    assert_eq!(
        session.context().elevated,
        lw_win::process::is_elevated().unwrap_or(false)
    );
    let executor = session.executor().unwrap();
    let expected = profile
        .join("AppData")
        .join("Local")
        .join("LeanWin")
        .join("journal");
    assert!(executor.journal_path().starts_with(&expected));
    assert!(executor.journal_path().exists());
}

#[test]
fn the_elevated_session_refuses_a_target_whose_folders_are_not_in_the_profile() {
    let root = lw_testkit::TestRoot::new().unwrap();
    let profile = root.mkdir("user").unwrap();
    let mut v = verified_for(&profile);
    v.target.folders.insert(
        "LocalAppData".to_string(),
        root.path().join("admin").display().to_string(),
    );
    let session = ElevatedSession::new(&v, 0).unwrap();
    assert!(session.executor().is_err());
    assert!(!root.path().join("admin").exists());
}

#[test]
fn the_elevated_session_refuses_a_target_without_a_local_app_data_folder() {
    let root = lw_testkit::TestRoot::new().unwrap();
    let profile = root.mkdir("user").unwrap();
    let mut v = verified_for(&profile);
    v.target.folders.remove("LocalAppData");
    assert!(ElevatedSession::new(&v, 0).is_err());
}

// ---- one ordering function for both sides ----

fn ops_of(plan: &SystemPlan) -> Vec<ToolOp> {
    tools(plan).into_iter().cloned().collect()
}

#[test]
fn ordering_a_plans_own_changes_gives_back_the_plan() {
    for selection in [
        everything(),
        Selection {
            older_drivers: true,
            ..Selection::default()
        },
        Selection {
            old_restore_points: true,
            ..Selection::default()
        },
        Selection {
            store: StoreChoice::ResetBase,
            hibernation: HibernationChoice::Off,
            ..Selection::default()
        },
    ] {
        let plan = plan_system(&report(), &selection);
        assert_eq!(order_steps(&ops_of(&plan)), plan.steps);
    }
}

#[test]
fn a_shuffled_file_is_put_in_the_safe_order() {
    let wanted = plan_system(&report(), &everything());
    let mut shuffled = ops_of(&wanted);
    shuffled.reverse();
    let steps = order_steps(&shuffled);
    assert_eq!(
        steps[0],
        Step::Tool(ToolOp::DeleteOldestRestorePoint(
            DriveLetter::parse('C').unwrap()
        ))
    );
    assert_eq!(steps[1], Step::MakeRestorePoint);
    assert_eq!(steps.len(), wanted.steps.len());
}

#[test]
fn duplicates_are_dropped() {
    let c = ToolOp::DeleteOldestRestorePoint(DriveLetter::parse('C').unwrap());
    let d = ToolOp::DeleteOldestRestorePoint(DriveLetter::parse('d').unwrap());
    let ops = vec![
        c.clone(),
        c.clone(),
        d.clone(),
        ToolOp::HibernateOff,
        ToolOp::HibernateOff,
    ];
    let steps = order_steps(&ops);
    assert_eq!(
        steps,
        vec![
            Step::Tool(c),
            Step::Tool(d),
            Step::MakeRestorePoint,
            Step::Tool(ToolOp::HibernateOff)
        ]
    );
    // An operation names only its drive, so a second deletion on a drive is an exact repeat:
    // at most one per drive, whatever the file says.
    let c = ToolOp::DeleteOldestRestorePoint(DriveLetter::parse('C').unwrap());
    assert_eq!(
        order_steps(&[c.clone(), c.clone(), c.clone()]),
        vec![Step::Tool(c)]
    );
}

#[test]
fn reset_base_absorbs_the_plain_cleanup() {
    let steps = order_steps(&[ToolOp::CleanComponentStore, ToolOp::ResetBaseComponentStore]);
    assert_eq!(
        steps,
        vec![
            Step::MakeRestorePoint,
            Step::Tool(ToolOp::ResetBaseComponentStore)
        ]
    );
}

#[test]
fn a_restore_point_is_only_planned_when_something_needs_one() {
    let steps = order_steps(&[ToolOp::EnableReservedStorage]);
    assert_eq!(steps[0], Step::MakeRestorePoint);
    assert_eq!(order_steps(&[]), vec![]);
}

#[test]
fn file_rules_alone_need_no_restore_point_and_come_after_the_tool_steps() {
    let files = Selection {
        file_rules: vec!["windows.temp".to_string(), "crash.minidump".to_string()],
        ..Selection::default()
    };
    let plan = plan_system(&report(), &files);
    assert_eq!(
        plan.steps,
        [
            Step::Files("windows.temp".to_string()),
            Step::Files("crash.minidump".to_string())
        ],
        "no tool change, so no restore point"
    );
    let mixed = Selection {
        store: StoreChoice::Clean,
        ..files
    };
    let steps = plan_system(&report(), &mixed).steps;
    assert_eq!(steps[0], Step::MakeRestorePoint);
    assert_eq!(steps[1], Step::Tool(ToolOp::CleanComponentStore));
    assert_eq!(steps[2], Step::Files("windows.temp".to_string()));
    assert_eq!(steps.len(), 4);
}
