use super::*;
use crate::test_support::{runtime_for, setup};
use crate::undo::{restore, waiting_items};

/// `safe.one` is an enabled catalog rule, so its folder belongs to the catalog; `Free` is nobody's.
fn tree(root: &lw_testkit::TestRoot) {
    root.write("safe.one/Cache/owned.bin", &[1u8; 4000])
        .unwrap();
    root.write("Free/Cache/a.bin", &[2u8; 5000]).unwrap();
    root.write("Free/Cache/sub/b.bin", &[3u8; 100]).unwrap();
    root.write("Free/settings.json", b"{}").unwrap();
    root.write("Other/ShaderCache/c.bin", &[4u8; 100]).unwrap();
}

#[test]
fn folders_no_rule_covers_are_found_and_the_catalogs_own_are_left_to_the_catalog() {
    let (root, catalog, env) = setup();
    tree(&root);
    let report = found_report(&catalog, &env, 0);
    let apps: Vec<&str> = report.folders.iter().map(|f| f.app.as_str()).collect();
    assert_eq!(
        apps,
        ["Free", "Other"],
        "biggest first, catalog-owned left out"
    );
    assert_eq!(report.folders[0].files, 2);
    assert!(report.total_bytes >= 5100);
}

#[test]
fn a_disabled_rules_folder_is_still_offered_as_unverified() {
    let (root, catalog, env) = setup();
    root.write("safe.off/Cache/x.bin", &[1u8; 100]).unwrap();
    let report = found_report(&catalog, &env, 0);
    assert!(report.folders.iter().any(|f| f.app == "safe.off"));
}

#[test]
fn the_size_limit_hides_small_folders() {
    let (root, catalog, env) = setup();
    tree(&root);
    let report = found_report(&catalog, &env, 1024 * 1024);
    assert_eq!(report.folders.len(), 0);
}

#[test]
fn choosing_nothing_or_a_folder_that_was_not_found_is_an_error() {
    let (root, catalog, env) = setup();
    tree(&root);
    assert_eq!(
        plan_found(&catalog, &env, &[]).unwrap_err(),
        FoundError::NothingChosen
    );
    let err = plan_found(&catalog, &env, &["C:\\Windows\\System32".to_string()]).unwrap_err();
    assert_eq!(err, FoundError::NotFound("C:\\Windows\\System32".into()));
    assert!(err.to_string().contains("System32"));
    // A folder inside a catalog rule's area is not a found folder either.
    let owned = root.join("safe.one/Cache").unwrap().display().to_string();
    assert!(matches!(
        plan_found(&catalog, &env, &[owned]),
        Err(FoundError::NotFound(_))
    ));
    // A real file path is not a folder to clean.
    let file = root
        .join("Free/settings.json")
        .unwrap()
        .display()
        .to_string();
    assert!(plan_found(&catalog, &env, &[file]).is_err());
}

#[test]
fn a_chosen_folder_is_matched_whatever_its_spelling() {
    let (root, catalog, env) = setup();
    tree(&root);
    let path = root.join("Free/Cache").unwrap().display().to_string();
    for spelled in [
        path.to_uppercase(),
        format!("{path}\\"),
        path.replace('\\', "/"),
    ] {
        let plan = plan_found(&catalog, &env, std::slice::from_ref(&spelled)).unwrap();
        assert_eq!(plan.folders.len(), 1, "{spelled}");
    }
}

#[test]
fn a_plan_changes_nothing() {
    let (root, catalog, env) = setup();
    tree(&root);
    let path = root.join("Free/Cache").unwrap().display().to_string();
    let plan = plan_found(&catalog, &env, &[path]).unwrap();
    assert_eq!(plan.folders[0].folder.files, 2);
    assert!(root.path().join("Free/Cache/a.bin").exists());
}

#[test]
fn running_moves_the_files_into_the_undo_store_and_can_be_undone() {
    let (root, catalog, env) = setup();
    tree(&root);
    let path = root.join("Free/Cache").unwrap().display().to_string();
    let plan = plan_found(&catalog, &env, &[path]).unwrap();
    let runtime = runtime_for(&root, &env, "f1");
    let report = run_found(&plan, &runtime).unwrap();
    assert_eq!(report.rules[0].quarantined, 2);
    assert_eq!(
        report.rules[0].deleted, 0,
        "a found folder is never deleted outright"
    );
    assert_eq!(report.freed_bytes, 0);
    assert!(report.quarantined_bytes >= 5100);
    assert!(!root.path().join("Free/Cache/a.bin").exists());
    // Unrelated things in the same app folder and other found folders are untouched.
    assert!(root.path().join("Free/settings.json").exists());
    assert!(root.path().join("Other/ShaderCache/c.bin").exists());
    assert!(root.path().join("safe.one/Cache/owned.bin").exists());

    let waiting = waiting_items(&runtime.quarantine).unwrap();
    assert_eq!(waiting.len(), 2);
    assert!(waiting.iter().all(|w| w.rule == "user-review"));
    let restored = restore(&catalog, &env, &runtime_for(&root, &env, "f2"), "f1", &[]).unwrap();
    assert!(
        restored.iter().all(|r| r.code == "restored"),
        "{restored:?}"
    );
    assert_eq!(
        std::fs::read(root.path().join("Free/Cache/a.bin")).unwrap(),
        vec![2u8; 5000]
    );
}

#[test]
fn outside_the_confinement_nothing_is_moved() {
    let (root, catalog, env) = setup();
    tree(&root);
    let path = root.join("Free/Cache").unwrap().display().to_string();
    let plan = plan_found(&catalog, &env, &[path]).unwrap();
    let mut runtime = runtime_for(&root, &env, "f3");
    runtime.ctx.confinement = lw_safety::Confinement::for_this_build(false);
    let report = run_found(&plan, &runtime).unwrap();
    assert_eq!(report.rules[0].refused.get("outside_confinement"), Some(&2));
    assert!(root.path().join("Free/Cache/a.bin").exists());
}

#[test]
fn a_file_that_changed_after_the_search_is_left_alone() {
    let (root, catalog, env) = setup();
    tree(&root);
    let path = root.join("Free/Cache").unwrap().display().to_string();
    let plan = plan_found(&catalog, &env, &[path]).unwrap();
    root.write("Free/Cache/a.bin", b"changed and different size")
        .unwrap();
    let report = run_found(&plan, &runtime_for(&root, &env, "f4")).unwrap();
    assert_eq!(report.rules[0].quarantined, 1);
    assert_eq!(report.rules[0].refused.get("changed_since_scan"), Some(&1));
    assert!(root.path().join("Free/Cache/a.bin").exists());
}

#[test]
fn the_real_pc_search_runs_read_only_and_serializes() {
    let catalog = lw_catalog::embedded().unwrap();
    let env = Environment::detect().unwrap();
    let report = found_report(&catalog, &env, 1024 * 1024);
    let json = serde_json::to_value(&report).unwrap();
    assert!(json["folders"].is_array());
    assert!(json["total_bytes"].is_u64());
}
