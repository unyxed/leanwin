use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;

use lw_core::{Mode, RuleId, Tier};
use lw_safety::{
    AuthorizedTool, Confinement, DriveLetter, DriverName, DriverTarget, ExtraProtected,
    GuardContext, Limits, Patterns, ProtectedList, Refusal, RestorePointStatus, RuleMeta,
    SystemLayout, SystemTool, ToolCommand, ToolOp, canonicalize,
};

use super::*;
use crate::journal;
use crate::quarantine::QuarantineRoots;

fn driver(name: &str) -> DriverTarget {
    DriverTarget::new(
        DriverName::parse(name).unwrap(),
        "example.inf",
        "Acme",
        "{4d36e97d-e325-11ce-bfc1-08002be10318}",
        "1.0.0.0",
        Some((2020, 1, 2)),
    )
    .unwrap()
}

fn canon(text: &str) -> lw_safety::CanonicalPath {
    canonicalize(text).unwrap()
}

fn context() -> GuardContext {
    let system = SystemLayout {
        system_root: canon("C:\\Windows"),
        program_files: vec![canon("C:\\Program Files")],
        program_data: canon("C:\\ProgramData"),
        users_root: canon("C:\\Users"),
    };
    GuardContext {
        protected: ProtectedList::new(&system, &ExtraProtected::default()).unwrap(),
        // A debug build: confined, with no test roots. The real door refuses every tool here.
        confinement: Confinement::for_this_build(false),
        elevated: true,
        now: 0,
        limits: Limits::standard(),
        large_run_confirmed: HashSet::new(),
    }
}

fn rule(op: &ToolOp) -> RuleMeta {
    RuleMeta {
        id: RuleId::new(op.rule_id()),
        tier: Tier::System,
        mode: Mode::Ask,
        max_mode: Mode::Ask,
        roots: Vec::new(),
        include: Patterns::none(),
        exclude: Patterns::none(),
        needs_admin: true,
        min_age_ticks: None,
        quarantine_optout: false,
        allow_link_target: false,
    }
}

/// A fake that records every command, checks the journal already held the intent at that moment,
/// and answers with a canned result. The real spawner is never built in any test.
struct Fake {
    journal: PathBuf,
    calls: RefCell<Vec<ToolCommand>>,
    answer: Result<RawRun, std::io::ErrorKind>,
}

impl Fake {
    fn new(journal: PathBuf, exit: i32, output: &[u8]) -> Fake {
        Fake {
            journal,
            calls: RefCell::new(Vec::new()),
            answer: Ok(RawRun {
                exit_code: Some(exit),
                output: output.to_vec(),
            }),
        }
    }
}

impl Spawner for Fake {
    fn run(&self, launch: &Launch) -> std::io::Result<RawRun> {
        let command = launch.command();
        let records = journal::read(&self.journal).unwrap();
        let intent = records
            .iter()
            .find(|r| r["t"] == "intent" && r["d"]["action"] == "run_tool")
            .expect("the intent must be on disk before the tool starts");
        let args: Vec<String> = serde_json::from_value(intent["d"]["args"].clone()).unwrap();
        assert_eq!(
            args,
            command.args(),
            "the journal holds the exact arguments"
        );
        assert!(
            !records.iter().any(|r| r["t"] == "result"),
            "no result can exist before the tool ran"
        );
        self.calls.borrow_mut().push(command.clone());
        self.answer
            .as_ref()
            .map(|r| RawRun {
                exit_code: r.exit_code,
                output: r.output.clone(),
            })
            .map_err(|k| std::io::Error::from(*k))
    }
}

fn executor<'a>(ctx: &'a GuardContext, dir: &tempfile::TempDir) -> Executor<'a> {
    Executor::new(ctx, dir.path(), QuarantineRoots::new(), "s1").unwrap()
}

// Stands in for the real approval, which has the same shape.
#[allow(clippy::unnecessary_wraps)]
fn allow(op: &ToolOp, _: RestorePointStatus) -> Result<AuthorizedTool, Refusal> {
    Ok(AuthorizedTool::for_test(op.clone()))
}

// Stands in for the real re-check, which has the same shape.
#[allow(clippy::unnecessary_wraps)]
fn fine(_: &ToolOp) -> Result<(), &'static str> {
    Ok(())
}

fn last_result(path: &std::path::Path) -> serde_json::Value {
    journal::read(path)
        .unwrap()
        .into_iter()
        .rev()
        .find(|r| r["t"] == "result")
        .expect("a result record")
}

#[test]
fn an_approved_tool_runs_once_with_the_exact_command_and_is_journaled() {
    let ctx = context();
    let dir = tempfile::tempdir().unwrap();
    let mut ex = executor(&ctx, &dir);
    let op = ToolOp::DeleteDriver(driver("oem12.inf"));
    let fake = Fake::new(
        ex.journal_path().to_path_buf(),
        0,
        b"Driver package deleted successfully.\r\n",
    );
    let outcome = ex
        .run_tool_with(&rule(&op), &op, &fake, &fine, allow)
        .unwrap();
    assert!(matches!(
        outcome,
        Outcome::Done(Done::ToolRan {
            reboot_needed: false,
            ..
        })
    ));
    let calls = fake.calls.borrow();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].tool(), SystemTool::Pnputil);
    assert_eq!(calls[0].args(), ["/delete-driver", "oem12.inf"]);
    let result = last_result(ex.journal_path());
    assert_eq!(result["status"], "ok");
    assert_eq!(result["code"], "tool_ran");
    assert!(
        result["detail"]
            .as_str()
            .unwrap()
            .contains("deleted successfully")
    );
}

#[test]
fn a_reboot_request_is_success_with_a_flag() {
    let ctx = context();
    let dir = tempfile::tempdir().unwrap();
    let mut ex = executor(&ctx, &dir);
    let op = ToolOp::CleanComponentStore;
    let fake = Fake::new(ex.journal_path().to_path_buf(), 3010, b"");
    let outcome = ex
        .run_tool_with(&rule(&op), &op, &fake, &fine, allow)
        .unwrap();
    assert!(matches!(
        outcome,
        Outcome::Done(Done::ToolRan {
            reboot_needed: true,
            exit_code: 3010,
            ..
        })
    ));
    assert_eq!(
        last_result(ex.journal_path())["code"],
        "tool_ran_reboot_needed"
    );
}

#[test]
fn any_other_exit_code_is_a_failure_and_nothing_is_assumed() {
    for code in [1, 2, 5, 87, -1, 740, 0x7FFF_FFFF] {
        let ctx = context();
        let dir = tempfile::tempdir().unwrap();
        let mut ex = executor(&ctx, &dir);
        let op = ToolOp::HibernateOff;
        let fake = Fake::new(ex.journal_path().to_path_buf(), code, b"Error");
        let outcome = ex
            .run_tool_with(&rule(&op), &op, &fake, &fine, allow)
            .unwrap();
        assert!(
            matches!(outcome, Outcome::ToolFailed { exit_code: Some(c), .. } if c == code),
            "{code}"
        );
        assert_eq!(outcome.status(), "failed");
        assert_eq!(
            last_result(ex.journal_path())["code"],
            format!("tool_failed:{code}")
        );
    }
}

#[test]
fn a_tool_that_cannot_be_started_is_a_failure_with_no_exit_code() {
    let ctx = context();
    let dir = tempfile::tempdir().unwrap();
    let mut ex = executor(&ctx, &dir);
    let op = ToolOp::HibernateOn;
    let mut fake = Fake::new(ex.journal_path().to_path_buf(), 0, b"");
    fake.answer = Err(std::io::ErrorKind::NotFound);
    let outcome = ex
        .run_tool_with(&rule(&op), &op, &fake, &fine, allow)
        .unwrap();
    assert!(matches!(
        outcome,
        Outcome::ToolFailed {
            exit_code: None,
            ..
        }
    ));
    assert_eq!(last_result(ex.journal_path())["code"], "tool_not_started");
}

#[test]
fn a_refusal_by_the_guard_starts_nothing_and_is_journaled() {
    let ctx = context();
    let dir = tempfile::tempdir().unwrap();
    let mut ex = executor(&ctx, &dir);
    let op = ToolOp::CleanComponentStore;
    let fake = Fake::new(ex.journal_path().to_path_buf(), 0, b"");
    let outcome = ex
        .run_tool_with(&rule(&op), &op, &fake, &fine, |_, _| {
            Err(Refusal::NoRestorePoint)
        })
        .unwrap();
    assert!(matches!(outcome, Outcome::Refused(Refusal::NoRestorePoint)));
    assert!(fake.calls.borrow().is_empty());
    assert_eq!(last_result(ex.journal_path())["code"], "no_restore_point");
}

#[test]
fn a_failed_recheck_starts_nothing_and_says_why() {
    let ctx = context();
    let dir = tempfile::tempdir().unwrap();
    let mut ex = executor(&ctx, &dir);
    let op = ToolOp::DeleteDriver(driver("oem7.inf"));
    let fake = Fake::new(ex.journal_path().to_path_buf(), 0, b"");
    let changed = |_: &ToolOp| Err("changed_since_scan");
    let outcome = ex
        .run_tool_with(&rule(&op), &op, &fake, &changed, allow)
        .unwrap();
    assert!(matches!(outcome, Outcome::Skipped("changed_since_scan")));
    assert!(fake.calls.borrow().is_empty());
    assert_eq!(last_result(ex.journal_path())["code"], "changed_since_scan");
}

#[test]
fn the_recheck_is_not_run_when_the_guard_already_said_no() {
    let ctx = context();
    let dir = tempfile::tempdir().unwrap();
    let mut ex = executor(&ctx, &dir);
    let op = ToolOp::CleanComponentStore;
    let fake = Fake::new(ex.journal_path().to_path_buf(), 0, b"");
    let asked = RefCell::new(0);
    let counting = |_: &ToolOp| {
        *asked.borrow_mut() += 1;
        Ok(())
    };
    ex.run_tool_with(&rule(&op), &op, &fake, &counting, |_, _| {
        Err(Refusal::NeedsAdmin)
    })
    .unwrap();
    assert_eq!(*asked.borrow(), 0);
}

#[test]
fn the_guard_is_asked_again_right_before_the_tool_starts() {
    let ctx = context();
    let dir = tempfile::tempdir().unwrap();
    let mut ex = executor(&ctx, &dir);
    let op = ToolOp::CleanComponentStore;
    let fake = Fake::new(ex.journal_path().to_path_buf(), 0, b"");
    let asked = RefCell::new(0);
    let counting = |op: &ToolOp, status: RestorePointStatus| {
        *asked.borrow_mut() += 1;
        allow(op, status)
    };
    ex.run_tool_with(&rule(&op), &op, &fake, &fine, counting)
        .unwrap();
    assert_eq!(
        *asked.borrow(),
        2,
        "once before the recheck, once right before starting"
    );
}

#[test]
fn the_real_door_refuses_every_tool_in_a_development_build() {
    let ctx = context();
    let dir = tempfile::tempdir().unwrap();
    let mut ex = executor(&ctx, &dir);
    let ops = [
        ToolOp::CleanComponentStore,
        ToolOp::ResetBaseComponentStore,
        ToolOp::DeleteDriver(driver("oem1.inf")),
        ToolOp::DeleteOldestRestorePoint(DriveLetter::parse('C').unwrap()),
        ToolOp::HibernateOff,
        ToolOp::DisableReservedStorage,
    ];
    for op in ops {
        let fake = Fake::new(ex.journal_path().to_path_buf(), 0, b"");
        let outcome = ex.run_tool(&rule(&op), &op, &fake, &fine).unwrap();
        assert!(
            matches!(outcome, Outcome::Refused(Refusal::ToolsConfined)),
            "{op:?}: {outcome:?}"
        );
        assert!(fake.calls.borrow().is_empty());
    }
}

#[test]
fn long_output_is_cut_for_the_journal_and_never_splits_a_character() {
    let text = "é".repeat(OUTPUT_LIMIT * 2);
    let cut = bounded(&text);
    assert!(cut.chars().count() <= OUTPUT_LIMIT + 1);
    assert!(cut.ends_with('…'));
    assert_eq!(bounded("short"), "short");
}

#[test]
fn exit_codes_are_classified_conservatively() {
    assert_eq!(
        classify_exit(Some(0)),
        ExitClass::Done {
            reboot_needed: false
        }
    );
    assert_eq!(
        classify_exit(Some(3010)),
        ExitClass::Done {
            reboot_needed: true
        }
    );
    for code in [Some(1), Some(-1), Some(5), Some(1641), None] {
        assert_eq!(classify_exit(code), ExitClass::Failed, "{code:?}");
    }
}

#[test]
fn queries_have_fixed_read_only_command_lines() {
    let s = |v: &[&str]| v.iter().map(ToString::to_string).collect::<Vec<_>>();
    let cmd = QueryOp::ComponentStore.command();
    assert_eq!(cmd.tool(), SystemTool::Dism);
    assert_eq!(
        cmd.args(),
        s(&[
            "/Online",
            "/English",
            "/Cleanup-Image",
            "/AnalyzeComponentStore",
        ])
    );
    let cmd = QueryOp::DriverList.command();
    assert_eq!(cmd.tool(), SystemTool::Pnputil);
    assert_eq!(cmd.args(), s(&["/enum-drivers"]));
    let cmd = QueryOp::ShadowStorage.command();
    assert_eq!(cmd.tool(), SystemTool::Vssadmin);
    assert_eq!(cmd.args(), s(&["list", "shadowstorage"]));
    let cmd = QueryOp::ShadowCopies.command();
    assert_eq!(cmd.tool(), SystemTool::Vssadmin);
    assert_eq!(cmd.args(), s(&["list", "shadows"]));
}

struct Canned(Vec<u8>);

impl Spawner for Canned {
    fn run(&self, _: &Launch) -> std::io::Result<RawRun> {
        Ok(RawRun {
            exit_code: Some(0),
            output: self.0.clone(),
        })
    }
}

#[test]
fn a_query_returns_the_decoded_text_and_the_exit_code() {
    let result = run_query(
        &Canned(b"Microsoft PnP Utility\r\n".to_vec()),
        QueryOp::DriverList,
    )
    .unwrap();
    assert_eq!(result.exit_code, Some(0));
    assert_eq!(result.text, "Microsoft PnP Utility\r\n");
}

#[test]
fn tools_are_started_by_full_path_from_the_system_folder_never_by_name() {
    // A pure function: no launcher is built and nothing is started.
    let dir = std::path::Path::new("C:\\Windows\\System32");
    for (tool, file) in [
        (SystemTool::Dism, "dism.exe"),
        (SystemTool::Pnputil, "pnputil.exe"),
        (SystemTool::Vssadmin, "vssadmin.exe"),
        (SystemTool::Powercfg, "powercfg.exe"),
        (
            SystemTool::PowerShell,
            r"WindowsPowerShell\v1.0\powershell.exe",
        ),
    ] {
        let path = program_path_in(dir, tool);
        assert!(path.is_absolute());
        assert_eq!(path, dir.join(file));
    }
}

// ---- restore points (S12) ----

struct FakeMaker {
    journal: PathBuf,
    calls: RefCell<u32>,
    answer: Result<(), String>,
}

impl FakeMaker {
    fn new(journal: PathBuf, answer: Result<(), String>) -> FakeMaker {
        FakeMaker {
            journal,
            calls: RefCell::new(0),
            answer,
        }
    }
}

impl RestorePointMaker for FakeMaker {
    fn create(
        &self,
        _approval: &lw_safety::AuthorizedRestorePoint,
        _description: &str,
    ) -> Result<(), String> {
        let records = journal::read(&self.journal).unwrap();
        assert!(
            records
                .iter()
                .any(|r| r["t"] == "intent" && r["d"]["action"] == "restore_point"),
            "the intent must be on disk before the restore point is made"
        );
        *self.calls.borrow_mut() += 1;
        self.answer.clone()
    }
}

// Stands in for the real approval, which has the same shape.
#[allow(clippy::unnecessary_wraps)]
fn approve() -> Result<lw_safety::AuthorizedRestorePoint, Refusal> {
    Ok(lw_safety::AuthorizedRestorePoint::for_test())
}

#[test]
fn a_new_run_has_no_restore_point() {
    let ctx = context();
    let dir = tempfile::tempdir().unwrap();
    let ex = executor(&ctx, &dir);
    assert_eq!(ex.restore_status(), RestorePointStatus::NotDone);
}

#[test]
fn a_restore_point_is_made_once_and_remembered() {
    let ctx = context();
    let dir = tempfile::tempdir().unwrap();
    let mut ex = executor(&ctx, &dir);
    let maker = FakeMaker::new(ex.journal_path().to_path_buf(), Ok(()));
    let first = ex
        .ensure_restore_point_with(&maker, "LeanWin", approve)
        .unwrap();
    assert!(matches!(first, Outcome::Done(Done::RestorePointMade)));
    assert_eq!(ex.restore_status(), RestorePointStatus::Created);
    assert_eq!(last_result(ex.journal_path())["code"], "restore_point_made");
    let second = ex
        .ensure_restore_point_with(&maker, "LeanWin", approve)
        .unwrap();
    assert!(matches!(
        second,
        Outcome::Skipped("restore_point_already_made")
    ));
    assert_eq!(
        *maker.calls.borrow(),
        1,
        "never a second one in the same run"
    );
}

#[test]
fn a_refused_restore_point_is_not_made_and_nothing_is_remembered() {
    let ctx = context();
    let dir = tempfile::tempdir().unwrap();
    let mut ex = executor(&ctx, &dir);
    let maker = FakeMaker::new(ex.journal_path().to_path_buf(), Ok(()));
    let outcome = ex
        .ensure_restore_point_with(&maker, "LeanWin", || Err(Refusal::NeedsAdmin))
        .unwrap();
    assert!(matches!(outcome, Outcome::Refused(Refusal::NeedsAdmin)));
    assert_eq!(*maker.calls.borrow(), 0);
    assert_eq!(ex.restore_status(), RestorePointStatus::NotDone);
}

#[test]
fn the_real_door_refuses_a_restore_point_in_a_development_build() {
    let ctx = context();
    let dir = tempfile::tempdir().unwrap();
    let mut ex = executor(&ctx, &dir);
    let maker = FakeMaker::new(ex.journal_path().to_path_buf(), Ok(()));
    let outcome = ex.ensure_restore_point(&maker, "LeanWin").unwrap();
    assert!(matches!(outcome, Outcome::Refused(Refusal::ToolsConfined)));
    assert_eq!(*maker.calls.borrow(), 0);
    assert_eq!(ex.restore_status(), RestorePointStatus::NotDone);
}

#[test]
fn a_failed_restore_point_is_reported_and_does_not_count() {
    let ctx = context();
    let dir = tempfile::tempdir().unwrap();
    let mut ex = executor(&ctx, &dir);
    let maker = FakeMaker::new(
        ex.journal_path().to_path_buf(),
        Err("System Restore is turned off".to_string()),
    );
    let outcome = ex
        .ensure_restore_point_with(&maker, "LeanWin", approve)
        .unwrap();
    assert!(matches!(
        outcome,
        Outcome::ToolFailed {
            exit_code: None,
            ..
        }
    ));
    assert_eq!(ex.restore_status(), RestorePointStatus::NotDone);
    let result = last_result(ex.journal_path());
    assert_eq!(result["status"], "failed");
    assert!(result["detail"].as_str().unwrap().contains("turned off"));
}

#[test]
fn going_on_without_a_restore_point_is_an_explicit_journaled_choice() {
    let ctx = context();
    let dir = tempfile::tempdir().unwrap();
    let mut ex = executor(&ctx, &dir);
    ex.proceed_without_restore_point(&NoRestoreConfirmation::from_plan_confirmation())
        .unwrap();
    assert_eq!(
        ex.restore_status(),
        RestorePointStatus::UserChoseToGoWithoutOne
    );
    let records = journal::read(ex.journal_path()).unwrap();
    assert!(
        records
            .iter()
            .any(|r| r["t"] == "intent" && r["d"]["action"] == "restore_point_declined")
    );
    assert_eq!(
        last_result(ex.journal_path())["code"],
        "restore_point_declined"
    );
}

#[test]
fn declining_never_downgrades_a_restore_point_that_was_made() {
    let ctx = context();
    let dir = tempfile::tempdir().unwrap();
    let mut ex = executor(&ctx, &dir);
    let maker = FakeMaker::new(ex.journal_path().to_path_buf(), Ok(()));
    ex.ensure_restore_point_with(&maker, "LeanWin", approve)
        .unwrap();
    ex.proceed_without_restore_point(&NoRestoreConfirmation::from_plan_confirmation())
        .unwrap();
    assert_eq!(ex.restore_status(), RestorePointStatus::Created);
}

#[test]
fn the_guard_sees_the_executors_own_restore_state_and_nothing_a_caller_says() {
    let ctx = context();
    let dir = tempfile::tempdir().unwrap();
    let mut ex = executor(&ctx, &dir);
    let op = ToolOp::CleanComponentStore;
    let seen = RefCell::new(Vec::new());
    let record = |op: &ToolOp, status: RestorePointStatus| {
        seen.borrow_mut().push(status);
        allow(op, status)
    };
    let fake = Canned(Vec::new());
    ex.run_tool_with(&rule(&op), &op, &fake, &fine, record)
        .unwrap();
    ex.proceed_without_restore_point(&NoRestoreConfirmation::from_plan_confirmation())
        .unwrap();
    let fake = Canned(Vec::new());
    ex.run_tool_with(&rule(&op), &op, &fake, &fine, record)
        .unwrap();
    let maker = FakeMaker::new(ex.journal_path().to_path_buf(), Ok(()));
    ex.ensure_restore_point_with(&maker, "LeanWin", approve)
        .unwrap();
    let fake = Canned(Vec::new());
    ex.run_tool_with(&rule(&op), &op, &fake, &fine, record)
        .unwrap();
    let seen = seen.borrow();
    // Two asks per run (before the re-check and right before starting).
    assert_eq!(
        *seen,
        [
            RestorePointStatus::NotDone,
            RestorePointStatus::NotDone,
            RestorePointStatus::UserChoseToGoWithoutOne,
            RestorePointStatus::UserChoseToGoWithoutOne,
            RestorePointStatus::Created,
            RestorePointStatus::Created,
        ]
    );
}

#[test]
fn an_executor_for_another_users_profile_journals_inside_that_profile() {
    let dir = tempfile::Builder::new()
        .prefix("leanwin-it-")
        .tempdir()
        .unwrap();
    let profile = dir.path().join("user");
    std::fs::create_dir(&profile).unwrap();
    let journals = profile
        .join("AppData")
        .join("Local")
        .join("LeanWin")
        .join("journal");
    let ctx = context();
    let mut ex =
        Executor::new_for_profile(&ctx, &profile, &journals, QuarantineRoots::new(), "s1").unwrap();
    // It journals like any other executor (the confined door refuses the tool).
    let op = ToolOp::CleanComponentStore;
    let out = ex
        .run_tool_with(
            &rule(&op),
            &op,
            &Fake::new(journals.join("s1.jsonl"), 0, b""),
            &fine,
            allow,
        )
        .unwrap();
    assert!(matches!(out, Outcome::Done(_)) || matches!(out, Outcome::ToolFailed { .. }));
    assert!(ex.journal_path().starts_with(&journals));
    assert_ne!(journal::read(ex.journal_path()).unwrap().len(), 0);
}

#[test]
fn an_executor_for_another_users_profile_refuses_a_folder_outside_it() {
    let dir = tempfile::Builder::new()
        .prefix("leanwin-it-")
        .tempdir()
        .unwrap();
    let profile = dir.path().join("user");
    std::fs::create_dir(&profile).unwrap();
    let elsewhere = dir.path().join("admin").join("journal");
    let ctx = context();
    assert!(
        Executor::new_for_profile(&ctx, &profile, &elsewhere, QuarantineRoots::new(), "s1")
            .is_err()
    );
    assert!(!elsewhere.exists());
}

#[test]
fn tools_get_their_own_hidden_console_so_a_closed_window_does_not_cut_them_off() {
    // CREATE_NO_WINDOW is 0x08000000. Not DETACHED_PROCESS (0x8) and not a shared console.
    assert_eq!(tool_creation_flags(), 0x0800_0000);
}

#[test]
fn the_cache_cleanup_is_one_fixed_powershell_launch_and_a_failure_is_reported_with_its_code() {
    for (exit, ran) in [(0, true), (1, false)] {
        let ctx = context();
        let dir = tempfile::tempdir().unwrap();
        let mut ex = executor(&ctx, &dir);
        let op = ToolOp::ClearDeliveryOptimizationCache;
        let fake = Fake::new(ex.journal_path().to_path_buf(), exit, b"");
        let outcome = ex
            .run_tool_with(&rule(&op), &op, &fake, &fine, allow)
            .unwrap();
        assert_eq!(matches!(outcome, Outcome::Done(Done::ToolRan { .. })), ran);
        if !ran {
            assert!(matches!(
                outcome,
                Outcome::ToolFailed {
                    exit_code: Some(1),
                    ..
                }
            ));
        }
        let calls = fake.calls.borrow();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].tool(), SystemTool::PowerShell);
        assert_eq!(calls[0].args().len(), 6);
        assert_eq!(calls[0].args()[3], "-Command");
        assert!(!calls[0].args().iter().any(|a| a.contains("Pinned")));
    }
}
