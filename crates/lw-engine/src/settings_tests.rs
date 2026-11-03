use super::*;
use crate::clean::{Runtime, run_with};
use crate::now_filetime;
use crate::test_support::{pick, plan_for, setup};
use lw_safety::{Confinement, canonicalize};
use lw_testkit::TestRoot;

/// A confinement that lets the settings file be written inside the test root and nowhere else.
fn confined_to(root: &TestRoot) -> Confinement {
    let canon = canonicalize(root.path().to_str().unwrap()).unwrap();
    Confinement::for_this_build(false)
        .with_test_root(canon)
        .unwrap()
}

#[test]
fn a_saved_mode_is_read_back_and_changes_the_next_plan() {
    let (root, catalog, mut env) = setup();
    env.config_path = root.path().join("cfg").join("config.toml");
    root.write("safe.one/a.tmp", b"aaaa").unwrap();
    assert_eq!(
        plan_for(&env, &catalog, &pick(&["safe.one"])).rules.len(),
        1
    );

    let off = set_mode(&catalog, &env, "safe.one", Mode::Off).unwrap();
    let env = save_with(&env, off, &confined_to(&root)).unwrap();

    assert_eq!(Settings::load(&env.config_path), env.settings);
    let plan = plan_for(&env, &catalog, &pick(&["safe.one"]));
    assert!(plan.rules.is_empty(), "a rule saved as Off is not planned");
    assert_eq!(plan.left_out.len(), 1);
}

#[test]
fn s9_the_engine_refuses_auto_for_a_rule_that_cannot_be_auto() {
    let (_root, catalog, env) = setup();
    let refused = set_mode(&catalog, &env, "safe.one", Mode::Auto);
    assert!(matches!(
        refused,
        Err(SettingsError::Change(ChangeError::ModeNotAllowed { .. }))
    ));
    assert!(matches!(
        set_mode(&catalog, &env, "no.such.rule", Mode::Off),
        Err(SettingsError::UnknownRule(_))
    ));
}

#[test]
fn s16_a_development_build_never_saves_to_the_real_settings_path() {
    let (_root, catalog, env) = setup();
    let before = std::fs::read(&env.config_path).ok();
    let off = set_mode(&catalog, &env, "safe.one", Mode::Off).unwrap();
    let refused = save(&env, off);
    assert!(
        matches!(refused, Err(SettingsError::Save(_))),
        "{refused:?}"
    );
    assert_eq!(std::fs::read(&env.config_path).ok(), before);
}

#[test]
fn s7_a_damaged_settings_file_is_not_replaced_by_a_save() {
    let (root, _catalog, mut env) = setup();
    let path = root
        .write("cfg/config.toml", b"this is not toml [")
        .unwrap();
    env.config_path = path.clone();
    env.settings = Settings::load(&path);
    assert!(env.settings.file_problem().is_some());

    let result = save_with(&env, env.settings.clone(), &confined_to(&root));
    assert!(matches!(
        result,
        Err(SettingsError::Change(ChangeError::Blocked(_)))
    ));
    assert_eq!(std::fs::read(&path).unwrap(), b"this is not toml [");
}

#[test]
fn a_failed_save_leaves_the_environment_and_the_file_alone() {
    let (root, catalog, mut env) = setup();
    let folder = root.mkdir("cfg/config.toml").unwrap();
    env.config_path = folder.clone();
    let off = set_mode(&catalog, &env, "safe.one", Mode::Off).unwrap();
    assert!(save_with(&env, off, &confined_to(&root)).is_err());
    assert!(folder.is_dir());
    assert_eq!(env.exclusions.len(), 0);
}

#[test]
fn an_exclusion_is_resolved_and_protects_the_folder_in_the_plan() {
    let (root, catalog, mut env) = setup();
    env.config_path = root.path().join("cfg").join("config.toml");
    root.write("safe.one/a.tmp", b"aaaa").unwrap();
    root.write("safe.two/b.tmp", b"bbbb").unwrap();
    let guarded = root.join("safe.one").unwrap();

    let with = add_exclusion(&env, guarded.to_str().unwrap()).unwrap();
    let env = save_with(&env, with, &confined_to(&root)).unwrap();

    assert_eq!(env.exclusions.len(), 1);
    assert_eq!(env.settings.exclusions().len(), 1);
    // The text stored is the resolved form, not what was typed.
    assert_eq!(env.settings.exclusions()[0], env.exclusions[0].to_string());
    let plan = plan_for(&env, &catalog, &pick(&["safe.one", "safe.two"]));
    assert!(
        plan.rules.iter().all(|r| r.id != "safe.one"),
        "a rule whose folder is excluded is not planned"
    );
    let left_out = plan.left_out.iter().find(|l| l.id == "safe.one").unwrap();
    assert_ne!(left_out.reason, "");
    let two = plan.rules.iter().find(|r| r.id == "safe.two").unwrap();
    assert_eq!(two.files, 1);
}

#[test]
fn s2_an_exclusion_added_after_the_plan_still_stops_the_run() {
    let (root, catalog, mut env) = setup();
    env.config_path = root.path().join("cfg").join("config.toml");
    let file = root.write("safe.one/a.tmp", b"aaaa").unwrap();
    // The plan is made BEFORE the exclusion exists and holds the file.
    let plan = plan_for(&env, &catalog, &pick(&["safe.one"]));
    assert_eq!(plan.rules[0].files, 1);

    let guarded = root.join("safe.one").unwrap();
    let with = add_exclusion(&env, guarded.to_str().unwrap()).unwrap();
    let env = save_with(&env, with, &confined_to(&root)).unwrap();

    // The runtime is built the way the real one is, from the environment that now has the
    // exclusion; only the confinement, journal and undo store are pointed at the test root.
    let drive = canonicalize(root.path().to_str().unwrap()).unwrap().drive();
    let mut runtime = Runtime::for_drives(&env, vec![drive], now_filetime()).unwrap();
    runtime.ctx.confinement = confined_to(&root);
    runtime.journal_dir = root.mkdir("journal").unwrap();
    let report = run_with(&plan, &runtime, &|| Some(Vec::new())).unwrap();

    assert!(file.exists(), "the excluded file must survive");
    let result = &report.rules[0];
    assert_eq!(result.deleted, 0);
    assert_eq!(result.refused.values().sum::<u64>(), 1, "{result:?}");
}

#[test]
fn a_bad_exclusion_is_refused_before_anything_is_stored() {
    let (_root, _catalog, env) = setup();
    for path in ["", "relative\\folder", "\\\\server\\share", "D:\\a*"] {
        assert!(add_exclusion(&env, path).is_err(), "{path:?}");
    }
}

#[test]
fn the_keep_time_can_be_changed_and_saved() {
    let (root, _catalog, mut env) = setup();
    env.config_path = root.path().join("config.toml");
    let longer = set_quarantine_days(&env, 30).unwrap();
    let env = save_with(&env, longer, &confined_to(&root)).unwrap();
    assert_eq!(Settings::load(&env.config_path).quarantine_days(), 30);
    assert!(set_quarantine_days(&env, 0).is_err());
}

// ---- remembered found folders ------------------------------------------------------------

#[test]
fn only_a_folder_the_search_lists_can_be_remembered() {
    let (root, catalog, env) = setup();
    root.write("Free/Cache/a.bin", &[1u8; 100]).unwrap();
    root.write("Free/Documents/keep.txt", b"mine").unwrap();
    let listed = root.join("Free/Cache").unwrap();
    assert!(remember_found(&catalog, &env, listed.to_str().unwrap()).is_ok());
    for not_listed in [
        root.join("Free/Documents").unwrap(),
        root.join("Free").unwrap(),
        root.join("safe.one").unwrap(),
    ] {
        let refused = remember_found(&catalog, &env, not_listed.to_str().unwrap());
        assert!(
            matches!(refused, Err(SettingsError::Folder(_))),
            "{not_listed:?}: {refused:?}"
        );
    }
    assert!(remember_found(&catalog, &env, r"C:\Windows\System32").is_err());
}

#[test]
fn a_remembered_folder_is_listed_even_when_small_and_is_cleaned_like_any_found_folder() {
    let (root, catalog, mut env) = setup();
    env.config_path = root.path().join("cfg").join("config.toml");
    root.write("Free/Cache/a.bin", &[1u8; 100]).unwrap();
    let limit = 1024 * 1024;
    assert_eq!(crate::found_report(&catalog, &env, limit).folders.len(), 0);

    let listed = root.join("Free/Cache").unwrap();
    let with = remember_found(&catalog, &env, listed.to_str().unwrap()).unwrap();
    let env = save_with(&env, with, &confined_to(&root)).unwrap();
    assert_eq!(Settings::load(&env.config_path), env.settings);

    let report = crate::found_report(&catalog, &env, limit);
    assert_eq!(report.folders.len(), 1);
    assert!(report.folders[0].remembered);

    let forgotten = forget_found(&env, &report.folders[0].path).unwrap();
    let env = save_with(&env, forgotten, &confined_to(&root)).unwrap();
    assert_eq!(crate::found_report(&catalog, &env, limit).folders.len(), 0);
}

#[test]
fn the_engine_opts_in_only_to_cleanups_that_may_act() {
    let (_root, _catalog, env) = setup();
    let catalog = lw_catalog::embedded().unwrap();
    // Every system cleanup that may act can be switched on; every report-only area cannot.
    let mut opted = 0;
    for rule in catalog.rules() {
        let result = set_unverified_optin(&catalog, &env, rule.id.as_str(), true);
        if lw_config::can_opt_in_unverified(rule) {
            opted += 1;
            let settings = result.unwrap();
            assert_eq!(settings.effective(rule).mode, Mode::Ask, "{}", rule.id);
            assert!(settings.is_opted_in(rule));
        } else {
            assert!(
                matches!(
                    result,
                    Err(SettingsError::Change(ChangeError::OptInNotAvailable(_)))
                ),
                "{}",
                rule.id
            );
        }
    }
    assert_eq!(
        opted, 13,
        "the six Windows storage cleanups (with Delivery Optimization) and the seven administrator file rules"
    );
    assert!(matches!(
        set_unverified_optin(&catalog, &env, "no.such.rule", true),
        Err(SettingsError::UnknownRule(_))
    ));
}

#[test]
fn an_opt_in_is_saved_and_read_back() {
    let (root, _catalog, mut env) = setup();
    env.config_path = root.path().join("cfg").join("config.toml");
    let catalog = lw_catalog::embedded().unwrap();
    let on = set_unverified_optin(&catalog, &env, "system.component-store", true).unwrap();
    let env = save_with(&env, on, &confined_to(&root)).unwrap();
    assert_eq!(Settings::load(&env.config_path), env.settings);
    let rule = catalog
        .rules()
        .iter()
        .find(|r| r.id.as_str() == "system.component-store")
        .unwrap();
    assert!(env.settings.is_opted_in(rule));
}
