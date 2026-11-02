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
