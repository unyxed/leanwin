use lw_core::Mode;
use lw_safety::{Confinement, DriveLetter, ToolOp, canonicalize};
use lw_testkit::TestRoot;
use lw_win::WinError;

use super::*;
use crate::handoff::{Handoff, TargetUser};
use crate::system::Section;

const NOW: i64 = 140_000_000_000_000_000;
const SID: &str = "S-1-5-21-1004336348-1177238915-682003330-1001";

struct Fixture {
    root: TestRoot,
    profile: std::path::PathBuf,
    confinement: Confinement,
}

fn fixture() -> Fixture {
    let root = TestRoot::new().unwrap();
    let profile = root.mkdir("user").unwrap();
    let confinement = Confinement::for_this_build(false)
        .with_test_root(canonicalize(root.path().to_str().unwrap()).unwrap())
        .unwrap();
    Fixture {
        root,
        profile,
        confinement,
    }
}

impl Fixture {
    fn target(&self) -> TargetUser {
        let mut folders = std::collections::BTreeMap::new();
        let p = &self.profile;
        folders.insert("Profile".to_string(), p.display().to_string());
        folders.insert(
            "LocalAppData".to_string(),
            p.join("AppData").join("Local").display().to_string(),
        );
        folders.insert(
            "RoamingAppData".to_string(),
            p.join("AppData").join("Roaming").display().to_string(),
        );
        TargetUser {
            sid: SID.to_string(),
            profile: p.display().to_string(),
            folders,
        }
    }

    /// Writes a hand-off for `ops` and returns its path.
    fn handoff(&self, ops: &[ToolOp], created: i64) -> std::path::PathBuf {
        let text = Handoff::new(created, self.target(), ops).to_json().unwrap();
        self.root
            .write("handoff-test1.json", text.as_bytes())
            .unwrap()
    }

    fn opt_in(&self, rule_ids: &[&str]) {
        let mut settings = lw_config::Settings::defaults();
        let catalog = lw_catalog::embedded().unwrap();
        for id in rule_ids {
            let rule = catalog
                .rules()
                .iter()
                .find(|r| r.id.as_str() == *id)
                .unwrap();
            settings = settings.with_unverified_optin(rule, true).unwrap();
        }
        self.root
            .write(
                "user/AppData/Roaming/LeanWin/config.toml",
                settings.to_toml().unwrap().as_bytes(),
            )
            .unwrap();
    }

    fn lookup(&self) -> impl Fn(&str) -> Result<Option<String>, WinError> + use<> {
        let path = self.profile.display().to_string();
        move |asked| Ok((asked == SID).then(|| path.clone()))
    }

    fn open(&self, file: &std::path::Path, elevated: bool) -> Result<Prepared, ElevatedError> {
        open_with(file, NOW, &self.lookup(), elevated, &self.confinement)
    }
}

#[test]
fn a_good_handoff_becomes_the_safe_order_and_is_used_up() {
    let f = fixture();
    f.opt_in(&["system.component-store", "system.restore-points"]);
    let c = ToolOp::DeleteOldestRestorePoint(DriveLetter::parse('C').unwrap());
    // Written in the wrong order on purpose: the file's order is never trusted.
    let file = f.handoff(&[ToolOp::CleanComponentStore, c.clone()], NOW);
    let prepared = f.open(&file, true).unwrap();
    assert_eq!(
        prepared.steps(),
        [
            Step::Tool(c),
            Step::MakeRestorePoint,
            Step::Tool(ToolOp::CleanComponentStore)
        ]
    );
    assert!(!file.exists(), "a hand-off is read once");
    assert_eq!(prepared.target().sid, SID);
}

#[test]
fn without_administrator_rights_it_refuses_at_once_and_keeps_the_file() {
    let f = fixture();
    f.opt_in(&["system.component-store"]);
    let file = f.handoff(&[ToolOp::CleanComponentStore], NOW);
    assert!(matches!(
        f.open(&file, false),
        Err(ElevatedError::NotAdministrator)
    ));
    assert!(file.exists());
}

#[test]
fn a_bad_handoff_is_refused_and_still_used_up() {
    let f = fixture();
    f.opt_in(&["system.component-store"]);
    let old = f.handoff(&[ToolOp::CleanComponentStore], NOW - 3_600 * 10_000_000);
    assert!(matches!(
        f.open(&old, true),
        Err(ElevatedError::Handoff(crate::handoff::HandoffError::Stale))
    ));
    assert!(!old.exists());
    // Not a hand-off file at all.
    let other = f.root.write("notes.json", b"{}").unwrap();
    assert!(matches!(f.open(&other, true), Err(ElevatedError::File(_))));
}

#[test]
fn a_change_whose_rule_is_not_switched_on_stops_the_whole_plan() {
    let f = fixture();
    // Only the component store is on; the plan also asks for driver removal.
    f.opt_in(&["system.component-store"]);
    let driver = lw_safety::DriverTarget::new(
        lw_safety::DriverName::parse("oem3.inf").unwrap(),
        "a.inf",
        "Acme",
        "{4d36e97d-e325-11ce-bfc1-08002be10318}",
        "1.0.0.0",
        None,
    )
    .unwrap();
    let file = f.handoff(
        &[ToolOp::CleanComponentStore, ToolOp::DeleteDriver(driver)],
        NOW,
    );
    match f.open(&file, true) {
        Err(ElevatedError::RuleNotOn(name)) => assert!(name.contains("driver"), "{name}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn with_no_settings_file_every_rule_is_off_and_nothing_runs() {
    let f = fixture();
    let file = f.handoff(&[ToolOp::CleanComponentStore], NOW);
    assert!(matches!(
        f.open(&file, true),
        Err(ElevatedError::RuleNotOn(_))
    ));
}

#[test]
fn a_report_only_area_can_never_be_switched_on_by_a_file() {
    let f = fixture();
    f.opt_in(&["system.component-store"]);
    let file = f.handoff(&[ToolOp::DisableReservedStorage], NOW);
    assert!(matches!(
        f.open(&file, true),
        Err(ElevatedError::RuleNotOn(_))
    ));
}

#[test]
fn a_damaged_or_linked_settings_file_fails_closed() {
    let f = fixture();
    f.root
        .write(
            "user/AppData/Roaming/LeanWin/config.toml",
            b"this is not toml [",
        )
        .unwrap();
    let file = f.handoff(&[ToolOp::CleanComponentStore], NOW);
    assert!(matches!(
        f.open(&file, true),
        Err(ElevatedError::Settings(_))
    ));

    // A junction where the settings folder should be: nothing behind it is read.
    let g = fixture();
    let secret = g.root.mkdir("secret").unwrap();
    let mut settings = lw_config::Settings::defaults();
    let catalog = lw_catalog::embedded().unwrap();
    let rule = catalog
        .rules()
        .iter()
        .find(|r| r.id.as_str() == "system.component-store")
        .unwrap();
    settings = settings.with_unverified_optin(rule, true).unwrap();
    g.root
        .write(
            "secret/LeanWin/config.toml",
            settings.to_toml().unwrap().as_bytes(),
        )
        .unwrap();
    g.root.mkdir("user/AppData").unwrap();
    lw_testkit::junction(&g.profile.join("AppData").join("Roaming"), &secret).unwrap();
    let file = g.handoff(&[ToolOp::CleanComponentStore], NOW);
    assert!(matches!(
        g.open(&file, true),
        Err(ElevatedError::Settings(_))
    ));
}

#[test]
fn the_plan_is_described_with_rule_names_and_the_unverified_note() {
    let f = fixture();
    f.opt_in(&["system.component-store"]);
    let file = f.handoff(&[ToolOp::CleanComponentStore], NOW);
    let prepared = f.open(&file, true).unwrap();
    let lines = prepared.describe();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].step, Step::MakeRestorePoint);
    assert_eq!(lines[0].rule_name, None);
    assert!(lines[1].rule_name.as_deref().unwrap().contains("component"));
    assert_ne!(lines[1].effect.as_deref(), Some(""));
    assert!(
        lines[1].unverified,
        "shipped unverified until a real PC has run it"
    );
}

#[test]
fn a_prepared_run_launches_nothing_in_a_development_build() {
    use lw_exec::{Launch, RawRun, RestorePointMaker, Spawner};
    struct Forbidden;
    impl Spawner for Forbidden {
        fn run(&self, _l: &Launch) -> std::io::Result<RawRun> {
            panic!("a development build must not start a tool");
        }
    }
    impl RestorePointMaker for Forbidden {
        fn create(&self, _a: &lw_safety::AuthorizedRestorePoint, _d: &str) -> Result<(), String> {
            panic!("a development build must not make a restore point");
        }
    }
    let f = fixture();
    f.opt_in(&["system.component-store"]);
    let file = f.handoff(&[ToolOp::CleanComponentStore], NOW);
    let prepared = f.open(&file, true).unwrap();
    let report = prepared.run(&Forbidden, &Forbidden).unwrap();
    assert!(report.stopped_early);
    // The journal went to the target user's folder and says the build refused.
    let journal_dir = f
        .profile
        .join("AppData")
        .join("Local")
        .join("LeanWin")
        .join("journal");
    let entries: Vec<_> = std::fs::read_dir(&journal_dir).unwrap().flatten().collect();
    assert_eq!(entries.len(), 1);
    let text = std::fs::read_to_string(entries[0].path()).unwrap();
    assert!(text.contains("tools_confined"), "{text}");
    let _ = Mode::Ask;
}

#[test]
fn every_error_has_a_plain_message() {
    for e in [
        ElevatedError::NotAdministrator,
        ElevatedError::File("x".to_string()),
        ElevatedError::Handoff(crate::handoff::HandoffError::Stale),
        ElevatedError::Settings("x".to_string()),
        ElevatedError::RuleNotOn("Old driver packages".to_string()),
        ElevatedError::Setup("x".to_string()),
    ] {
        assert!(e.to_string().len() > 10, "{e:?}");
    }
}

// ---- the figures shown before the question ----

/// Answers the two admin-only questions with the real captured outputs and remembers them.
struct Captured(std::cell::RefCell<Vec<lw_safety::QueryOp>>);

impl lw_exec::Spawner for Captured {
    fn run(&self, launch: &lw_exec::Launch) -> std::io::Result<lw_exec::RawRun> {
        let (query, text) = [
            (
                lw_safety::QueryOp::ComponentStore,
                include_str!("../../../tests/fixtures/tools/dism-analyze-store.en.txt"),
            ),
            (
                lw_safety::QueryOp::ShadowStorage,
                include_str!("../../../tests/fixtures/tools/vss-shadowstorage.en.txt"),
            ),
            (
                lw_safety::QueryOp::ShadowCopies,
                include_str!("../../../tests/fixtures/tools/vss-shadows.en.txt"),
            ),
        ]
        .into_iter()
        .find(|(q, _)| q.command() == *launch.command())
        .expect("the preview asks only the read-only report questions");
        self.0.borrow_mut().push(query);
        Ok(lw_exec::RawRun {
            exit_code: Some(0),
            output: text.as_bytes().to_vec(),
        })
    }
}

#[test]
fn the_preview_reads_only_what_the_plan_changes() {
    let f = fixture();
    f.opt_in(&["system.component-store", "system.restore-points"]);
    let c = ToolOp::DeleteOldestRestorePoint(DriveLetter::parse('C').unwrap());

    let only_store = f.handoff(&[ToolOp::CleanComponentStore], NOW);
    let spawner = Captured(std::cell::RefCell::new(Vec::new()));
    let preview = f.open(&only_store, true).unwrap().preview(&spawner);
    assert!(matches!(preview.store, Some(Section::Ready(_))));
    assert!(preview.restore.is_none());
    assert_eq!(*spawner.0.borrow(), [lw_safety::QueryOp::ComponentStore]);

    let both = f.handoff(&[ToolOp::CleanComponentStore, c], NOW);
    let spawner = Captured(std::cell::RefCell::new(Vec::new()));
    let preview = f.open(&both, true).unwrap().preview(&spawner);
    assert!(matches!(preview.store, Some(Section::Ready(_))));
    assert!(matches!(preview.restore, Some(Section::Ready(_))));
}

// ---- administrator file rules (decision D23) ----

use crate::machine::Machine;
use crate::system_run::StepResult;

/// A spawner and restore point maker that must never be used: file rules start no tool.
struct NoTools;

impl lw_exec::Spawner for NoTools {
    fn run(&self, _l: &lw_exec::Launch) -> std::io::Result<lw_exec::RawRun> {
        panic!("a file rule must not start a tool");
    }
}

impl lw_exec::RestorePointMaker for NoTools {
    fn create(&self, _a: &lw_safety::AuthorizedRestorePoint, _d: &str) -> Result<(), String> {
        panic!("a file rule must not make a restore point");
    }
}

impl Fixture {
    /// A machine whose Windows folder is `Windows` inside the test root.
    fn machine(&self) -> Machine {
        let windows = self.root.mkdir("Windows").unwrap();
        let files = self.root.mkdir("Program Files").unwrap();
        let data = self.root.mkdir("ProgramData").unwrap();
        let users = self.root.mkdir("Users").unwrap();
        Machine::from_folders(
            windows.to_str().unwrap(),
            files.to_str().unwrap(),
            data.to_str().unwrap(),
            users.to_str().unwrap(),
        )
        .unwrap()
    }

    fn handoff_with_rules(&self, ops: &[ToolOp], rules: &[&str]) -> std::path::PathBuf {
        let text = Handoff::new(NOW, self.target(), ops)
            .with_rules(rules.iter().map(|r| (*r).to_string()).collect())
            .to_json()
            .unwrap();
        self.root
            .write("handoff-test1.json", text.as_bytes())
            .unwrap()
    }

    fn open_files(&self, file: &std::path::Path) -> Result<Prepared, ElevatedError> {
        open_with_machine(
            file,
            NOW,
            &self.lookup(),
            true,
            &self.confinement,
            &self.machine(),
        )
    }
}

#[test]
fn an_administrator_file_rule_deletes_old_files_directly_and_journals_for_the_user() {
    let f = fixture();
    f.opt_in(&["windows.temp"]);
    f.root.write("Windows/Temp/old.tmp", b"old").unwrap();
    f.root.write("Windows/Temp/sub/deep.tmp", b"old").unwrap();
    f.root
        .write("Windows/System32/keep.dll", b"system")
        .unwrap();
    let file = f.handoff_with_rules(&[], &["windows.temp"]);
    let prepared = f.open_files(&file).unwrap();
    assert_eq!(prepared.steps(), [Step::Files("windows.temp".to_string())]);

    // The plan can be described before anything runs, with what the scan found.
    let lines = prepared.describe();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].rule_name.as_deref(), Some("Windows temp folder"));
    assert!(lines[0].unverified);
    let found = lines[0].found.as_ref().expect("the scan result is shown");
    assert_eq!(found.files, 2);
    assert!(found.no_undo, "admin file rules keep no undo copy (D23)");
    assert!(
        f.root.path().join("Windows/Temp/old.tmp").exists(),
        "scanning removes nothing"
    );

    let report = prepared.run(&NoTools, &NoTools).unwrap();
    assert!(!report.stopped_early);
    let StepResult::Files(result) = &report.results[0].1 else {
        panic!("{:?}", report.results[0]);
    };
    assert!(result.deleted >= 2, "{result:?}");
    assert_eq!(result.quarantined, 0);
    assert!(
        result.refused.is_empty() && result.failed.is_empty(),
        "{result:?}"
    );
    assert!(!f.root.path().join("Windows/Temp/old.tmp").exists());
    assert!(!f.root.path().join("Windows/Temp/sub/deep.tmp").exists());
    assert!(f.root.path().join("Windows/System32/keep.dll").exists());

    // One journal, in the target user's folder, and it names the rule.
    let journal_dir = f
        .profile
        .join("AppData")
        .join("Local")
        .join("LeanWin")
        .join("journal");
    let entries: Vec<_> = std::fs::read_dir(&journal_dir).unwrap().flatten().collect();
    assert_eq!(entries.len(), 1);
    let text = std::fs::read_to_string(entries[0].path()).unwrap();
    assert!(text.contains("windows.temp"), "{text}");
    assert!(
        !f.profile
            .join("AppData")
            .join("Local")
            .join("LeanWin")
            .join("undo")
            .exists()
    );
}

#[test]
fn a_file_rule_that_is_not_switched_on_stops_the_whole_plan() {
    let f = fixture();
    f.root.write("Windows/Temp/old.tmp", b"old").unwrap();
    let file = f.handoff_with_rules(&[], &["windows.temp"]);
    assert!(matches!(
        f.open_files(&file),
        Err(ElevatedError::RuleNotOn(_))
    ));
    assert!(f.root.path().join("Windows/Temp/old.tmp").exists());
}

#[test]
fn only_administrator_file_rules_may_be_named_never_a_user_rule_or_an_unknown_one() {
    let f = fixture();
    f.opt_in(&["windows.temp"]);
    for id in ["user.temp", "no.such.rule", "system.component-store"] {
        let file = f.handoff_with_rules(&[], &["windows.temp", id]);
        let refused = f.open_files(&file).unwrap_err();
        assert!(
            matches!(
                refused,
                ElevatedError::RuleNotAllowed(_) | ElevatedError::Setup(_)
            ),
            "{id}: {refused:?}"
        );
    }
}

#[test]
fn when_the_restore_point_fails_the_file_rules_do_not_run_either() {
    let f = fixture();
    f.opt_in(&["system.component-store", "windows.temp"]);
    f.root.write("Windows/Temp/old.tmp", b"old").unwrap();
    let file = f.handoff_with_rules(&[ToolOp::CleanComponentStore], &["windows.temp"]);
    let prepared = f.open_files(&file).unwrap();
    // File rules come last, after the restore point and the tool.
    assert_eq!(
        prepared.steps(),
        [
            Step::MakeRestorePoint,
            Step::Tool(ToolOp::CleanComponentStore),
            Step::Files("windows.temp".to_string())
        ]
    );
    // In a development build the restore point is refused, so the whole run stops.
    let report = prepared.run(&NoTools, &NoTools).unwrap();
    assert!(report.stopped_early);
    assert!(matches!(report.results[2].1, StepResult::NotRun(_)));
    assert!(f.root.path().join("Windows/Temp/old.tmp").exists());
}

#[test]
fn a_file_rule_with_a_protected_or_missing_folder_plans_nothing() {
    let f = fixture();
    f.opt_in(&["windows.temp"]);
    // No Windows\Temp folder at all: nothing to do, and no error.
    let file = f.handoff_with_rules(&[], &["windows.temp"]);
    let prepared = f.open_files(&file).unwrap();
    let report = prepared.run(&NoTools, &NoTools).unwrap();
    let StepResult::Files(result) = &report.results[0].1 else {
        panic!("{:?}", report.results[0]);
    };
    assert_eq!(result.deleted, 0);
}

#[test]
fn the_machine_wide_error_report_folders_are_cleaned_and_nothing_else_in_programdata() {
    let f = fixture();
    f.opt_in(&["windows.wer-machine"]);
    f.root
        .write(
            "ProgramData/Microsoft/Windows/WER/ReportArchive/AppCrash_x/Report.wer",
            b"r",
        )
        .unwrap();
    f.root
        .write("ProgramData/Microsoft/Windows/WER/Temp/t.tmp", b"r")
        .unwrap();
    f.root
        .write("ProgramData/Microsoft/Windows/WER/Other/keep.txt", b"r")
        .unwrap();
    f.root
        .write("ProgramData/Microsoft/Windows/Start Menu/keep.lnk", b"r")
        .unwrap();
    let file = f.handoff_with_rules(&[], &["windows.wer-machine"]);
    let prepared = f.open_files(&file).unwrap();
    let report = prepared.run(&NoTools, &NoTools).unwrap();
    let StepResult::Files(result) = &report.results[0].1 else {
        panic!("{:?}", report.results[0]);
    };
    assert!(result.deleted >= 2, "{result:?}");
    assert!(result.refused.is_empty(), "{result:?}");
    let root = f.root.path();
    assert!(
        !root
            .join("ProgramData/Microsoft/Windows/WER/ReportArchive/AppCrash_x/Report.wer")
            .exists()
    );
    assert!(
        !root
            .join("ProgramData/Microsoft/Windows/WER/Temp/t.tmp")
            .exists()
    );
    assert!(
        root.join("ProgramData/Microsoft/Windows/WER/Other/keep.txt")
            .exists()
    );
    assert!(
        root.join("ProgramData/Microsoft/Windows/Start Menu/keep.lnk")
            .exists()
    );
}

// ---- downloaded update files: only while Windows is quiet (D23) ----

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::system_state::SystemState;

/// A PC whose answers the test can change at any moment.
#[derive(Debug, Default)]
struct Switch {
    restart: AtomicBool,
    busy: AtomicBool,
    unreadable: AtomicBool,
}

impl SystemState for Switch {
    fn restart_pending(&self) -> Result<bool, String> {
        if self.unreadable.load(Ordering::SeqCst) {
            return Err("access denied".to_string());
        }
        Ok(self.restart.load(Ordering::SeqCst))
    }
    fn updates_busy(&self) -> Result<bool, String> {
        Ok(self.busy.load(Ordering::SeqCst))
    }
}

impl Fixture {
    fn update_files(&self) {
        self.root
            .write(
                "Windows/SoftwareDistribution/Download/abc/update.cab",
                b"cab",
            )
            .unwrap();
        self.root
            .write("Windows/SoftwareDistribution/DataStore/keep.edb", b"db")
            .unwrap();
    }

    fn open_with_state(&self, state: &Arc<Switch>) -> Result<Prepared, ElevatedError> {
        let file = self.handoff_with_rules(&[], &["windows.update-download"]);
        let machine = self.machine().with_state(state.clone());
        open_with_machine(
            &file,
            NOW,
            &self.lookup(),
            true,
            &self.confinement,
            &machine,
        )
    }
}

#[test]
fn downloaded_update_files_go_when_windows_is_quiet_and_nothing_else_in_softwaredistribution() {
    let f = fixture();
    f.opt_in(&["windows.update-download"]);
    f.update_files();
    let state = Arc::new(Switch::default());
    let prepared = f.open_with_state(&state).unwrap();
    let report = prepared.run(&NoTools, &NoTools).unwrap();
    let StepResult::Files(result) = &report.results[0].1 else {
        panic!("{:?}", report.results[0]);
    };
    assert!(result.deleted >= 1, "{result:?}");
    let root = f.root.path();
    assert!(
        !root
            .join("Windows/SoftwareDistribution/Download/abc/update.cab")
            .exists()
    );
    assert!(
        root.join("Windows/SoftwareDistribution/DataStore/keep.edb")
            .exists()
    );
}

#[test]
fn with_a_restart_pending_or_updates_installing_or_an_unreadable_answer_nothing_is_planned() {
    for which in ["restart", "busy", "unreadable"] {
        let f = fixture();
        f.opt_in(&["windows.update-download"]);
        f.update_files();
        let state = Arc::new(Switch::default());
        match which {
            "restart" => state.restart.store(true, Ordering::SeqCst),
            "busy" => state.busy.store(true, Ordering::SeqCst),
            _ => state.unreadable.store(true, Ordering::SeqCst),
        }
        let prepared = f.open_with_state(&state).unwrap();
        let line = &prepared.describe()[0];
        let found = line.found.as_ref().unwrap();
        assert_eq!((found.files, found.folders), (0, 0), "{which}");
        assert!(found.left_out.is_some(), "{which}: the reason is shown");
        let report = prepared.run(&NoTools, &NoTools).unwrap();
        let StepResult::Files(result) = &report.results[0].1 else {
            panic!("{which}");
        };
        assert_eq!(result.deleted, 0, "{which}");
        assert!(
            f.root
                .path()
                .join("Windows/SoftwareDistribution/Download/abc/update.cab")
                .exists(),
            "{which}"
        );
    }
}

#[test]
fn a_restart_that_becomes_pending_while_the_user_reads_the_plan_stops_the_rule() {
    let f = fixture();
    f.opt_in(&["windows.update-download"]);
    f.update_files();
    let state = Arc::new(Switch::default());
    let prepared = f.open_with_state(&state).unwrap();
    assert_eq!(prepared.describe()[0].found.as_ref().unwrap().files, 1);
    // Windows starts waiting for a restart after the plan was shown and before it runs.
    state.restart.store(true, Ordering::SeqCst);
    let report = prepared.run(&NoTools, &NoTools).unwrap();
    let StepResult::Files(result) = &report.results[0].1 else {
        panic!("{:?}", report.results[0]);
    };
    assert_eq!(result.deleted, 0);
    assert!(result.skipped.contains_key("not_now"), "{result:?}");
    assert!(
        f.root
            .path()
            .join("Windows/SoftwareDistribution/Download/abc/update.cab")
            .exists()
    );
}
