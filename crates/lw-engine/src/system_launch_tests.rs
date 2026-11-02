use std::cell::RefCell;

use lw_catalog::Tokens;
use lw_safety::{Confinement, DriveLetter, ToolOp, canonicalize};
use lw_testkit::TestRoot;
use lw_win::WinError;

use super::*;
use crate::handoff::{HandoffError, parse_and_verify};
use crate::system_run::order_steps;

const SID: &str = "S-1-5-21-1004336348-1177238915-682003330-1001";
const NOW: i64 = 140_000_000_000_000_000;

struct Fixture {
    root: TestRoot,
    env: Environment,
    catalog: lw_catalog::Catalog,
    confinement: Confinement,
    profile: String,
}

/// A throw-away user profile in a test root, with the named rules switched on.
fn fixture(on: &[&str]) -> Fixture {
    let root = TestRoot::new().unwrap();
    let profile = root.mkdir("user").unwrap().display().to_string();
    let local = root
        .mkdir("user/AppData/Local")
        .unwrap()
        .display()
        .to_string();
    let roaming = root
        .mkdir("user/AppData/Roaming")
        .unwrap()
        .display()
        .to_string();
    let catalog = lw_catalog::embedded().unwrap();
    let mut settings = lw_config::Settings::defaults();
    for id in on {
        let rule = catalog
            .rules()
            .iter()
            .find(|r| r.id.as_str() == *id)
            .unwrap();
        settings = settings.with_unverified_optin(rule, true).unwrap();
    }
    let mut env = Environment::detect().unwrap();
    env.tokens = Tokens::new()
        .with("USERPROFILE", &profile)
        .with("LOCALAPPDATA", &local)
        .with("APPDATA", &roaming);
    env.local_app_data = local;
    env.settings = settings;
    let confinement = Confinement::for_this_build(false)
        .with_test_root(canonicalize(root.path().to_str().unwrap()).unwrap())
        .unwrap();
    Fixture {
        root,
        env,
        catalog,
        confinement,
        profile,
    }
}

impl Fixture {
    fn launch(
        &self,
        steps: &[Step],
        start: &dyn Fn(&std::path::Path) -> Result<(), String>,
    ) -> Result<Launched, LaunchError> {
        let profile = self.profile.clone();
        launch_with(
            steps,
            &self.env,
            &self.catalog,
            NOW,
            SID,
            &move |sid: &str| -> Result<Option<String>, WinError> {
                Ok((sid == SID).then(|| profile.clone()))
            },
            &self.confinement,
            start,
        )
    }

    fn handoff_files(&self) -> usize {
        std::fs::read_dir(self.root.path().join("user/AppData/Local/LeanWin/handoff"))
            .map_or(0, |d| d.flatten().count())
    }
}

fn clean_steps() -> Vec<Step> {
    order_steps(&[ToolOp::CleanComponentStore])
}

#[test]
fn a_switched_on_plan_writes_a_hand_off_that_verifies_and_starts_the_copy_once() {
    let f = fixture(&["system.component-store", "system.restore-points"]);
    let c = ToolOp::DeleteOldestRestorePoint(DriveLetter::parse('C').unwrap());
    let steps = order_steps(&[ToolOp::CleanComponentStore, c.clone()]);
    let started = RefCell::new(Vec::new());
    let launched = f
        .launch(&steps, &|path| {
            started.borrow_mut().push(path.to_path_buf());
            Ok(())
        })
        .unwrap();
    assert_eq!(*started.borrow(), vec![launched.handoff.clone()]);
    let text = std::fs::read_to_string(&launched.handoff).unwrap();
    // Exactly what the administrator copy will read: it passes the real checks.
    let profile = f.profile.clone();
    let verified = parse_and_verify(&text, NOW, &move |_| Ok(Some(profile.clone()))).unwrap();
    assert_eq!(verified.ops.len(), 2);
    assert!(verified.ops.contains(&c));
    assert_eq!(verified.target.sid, SID);
    assert_eq!(order_steps(&verified.ops), steps);
}

#[test]
fn a_plan_with_a_rule_that_is_off_never_writes_or_starts_anything() {
    let f = fixture(&["system.component-store"]);
    let steps = order_steps(&[
        ToolOp::CleanComponentStore,
        ToolOp::DeleteOldestRestorePoint(DriveLetter::parse('C').unwrap()),
    ]);
    let started = RefCell::new(0);
    let result = f.launch(&steps, &|_| {
        *started.borrow_mut() += 1;
        Ok(())
    });
    match result {
        Err(LaunchError::RuleNotOn(name)) => assert!(name.contains("restore"), "{name}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(*started.borrow(), 0);
    assert_eq!(f.handoff_files(), 0);
}

#[test]
fn a_plan_with_no_changes_has_nothing_to_hand_over() {
    let f = fixture(&["system.component-store"]);
    for steps in [vec![], vec![Step::MakeRestorePoint]] {
        assert!(matches!(
            f.launch(&steps, &|_| Ok(())),
            Err(LaunchError::NothingToDo)
        ));
    }
    assert_eq!(f.handoff_files(), 0);
}

#[test]
fn a_redirected_roaming_folder_is_reported_here_not_after_the_consent_prompt() {
    let mut f = fixture(&["system.component-store"]);
    f.env.tokens = Tokens::new()
        .with("USERPROFILE", &f.profile)
        .with("LOCALAPPDATA", &f.env.local_app_data)
        .with("APPDATA", r"D:\Roaming");
    let started = RefCell::new(0);
    let result = f.launch(&clean_steps(), &|_| {
        *started.borrow_mut() += 1;
        Ok(())
    });
    assert!(
        matches!(
            result,
            Err(LaunchError::Handoff(HandoffError::FolderOutsideProfile(ref n))) if n == "RoamingAppData"
        ),
        "{result:?}"
    );
    assert_eq!(*started.borrow(), 0);
    assert_eq!(f.handoff_files(), 0);
}

#[test]
fn a_declined_prompt_leaves_no_hand_off_behind() {
    let f = fixture(&["system.component-store"]);
    let result = f.launch(&clean_steps(), &|_| Err("The user said no.".to_string()));
    assert!(matches!(result, Err(LaunchError::Start(ref why)) if why.contains("said no")));
    assert_eq!(f.handoff_files(), 0, "the unused file was removed");
}

#[test]
fn the_real_start_refuses_in_a_development_build_and_leaves_nothing() {
    let f = fixture(&["system.component-store"]);
    let result = f.launch(&clean_steps(), &real_start(NOW, false));
    assert!(matches!(result, Err(LaunchError::Start(_))), "{result:?}");
    assert_eq!(f.handoff_files(), 0);
    let result = f.launch(&clean_steps(), &real_start(NOW, true));
    assert!(matches!(result, Err(LaunchError::Start(_))), "{result:?}");
    assert_eq!(f.handoff_files(), 0);
}

#[test]
fn every_error_has_a_plain_message() {
    for e in [
        LaunchError::NothingToDo,
        LaunchError::Setup("x".to_string()),
        LaunchError::Handoff(HandoffError::Stale),
        LaunchError::RuleNotOn("Old driver packages".to_string()),
        LaunchError::Write("x".to_string()),
        LaunchError::Start("x".to_string()),
    ] {
        assert!(e.to_string().len() > 10, "{e:?}");
    }
}
