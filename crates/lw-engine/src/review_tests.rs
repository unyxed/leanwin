use lw_testkit::{Traps, set_attrib};

use super::*;
use crate::test_support::{runtime_for, setup};
use crate::undo::{restore, waiting_items};

#[test]
fn a_picked_folder_moves_into_the_undo_store_and_can_be_undone() {
    let (root, catalog, env) = setup();
    root.write("Big/a.bin", &[1u8; 5000]).unwrap();
    root.write("Big/sub/b.bin", &[2u8; 100]).unwrap();
    root.write("Keep/c.bin", &[3u8; 100]).unwrap();
    let path = root.join("Big").unwrap().display().to_string();
    let plan = plan_delete(&env, &path).unwrap();
    assert_eq!((plan.files, plan.is_dir), (2, true));
    assert!(plan.bytes >= 5100);

    let runtime = runtime_for(&root, &env, "d1");
    let report = run_delete(&plan, &runtime).unwrap();
    assert_eq!(report.rules[0].quarantined, 2);
    assert_eq!(report.rules[0].deleted, 0, "never deleted outright");
    assert!(!root.path().join("Big/a.bin").exists());
    assert!(root.path().join("Keep/c.bin").exists());

    let waiting = waiting_items(&runtime.quarantine).unwrap();
    assert_eq!(waiting.len(), 2);
    assert!(waiting.iter().all(|w| w.rule == "user-review"));
    let back = restore(&catalog, &env, &runtime_for(&root, &env, "d2"), "d1", &[]).unwrap();
    assert!(back.iter().all(|r| r.code == "restored"), "{back:?}");
    assert!(root.path().join("Big/a.bin").exists());
    assert!(root.path().join("Big/sub/b.bin").exists());
}

#[test]
fn a_single_picked_file_is_moved_alone() {
    let (root, _catalog, env) = setup();
    let file = root.write("one.dat", &[9u8; 3000]).unwrap();
    root.write("two.dat", &[9u8; 3000]).unwrap();
    let plan = plan_delete(&env, &file.display().to_string()).unwrap();
    assert_eq!((plan.files, plan.is_dir), (1, false));
    let report = run_delete(&plan, &runtime_for(&root, &env, "d3")).unwrap();
    assert_eq!(report.rules[0].quarantined, 1);
    assert!(!root.path().join("one.dat").exists() && root.path().join("two.dat").exists());
}

#[test]
fn protected_places_are_refused_with_a_reason() {
    let (_root, _catalog, env) = setup();
    for path in [
        "C:\\Windows\\System32",
        "C:\\Windows",
        "C:\\Program Files",
        "C:\\",
        "C:\\pagefile.sys",
    ] {
        let err = plan_delete(&env, path).unwrap_err();
        assert!(
            matches!(err, DeleteError::Protected(_)) || matches!(err, DeleteError::Path(_)),
            "{path}: {err:?}"
        );
    }
    let Err(DeleteError::Protected(why)) = plan_delete(&env, "C:\\Windows\\System32") else {
        panic!("System32 must be protected");
    };
    assert!(why.contains("Windows"), "{why}");
}

#[test]
fn a_virtual_disk_and_a_password_vault_are_never_in_a_plan() {
    let (root, _catalog, env) = setup();
    let disk = root.write("vm/disk.vhdx", &[1u8; 4096]).unwrap();
    root.write("vm/notes.txt", b"n").unwrap();
    root.write("vm/keys.kdbx", &[2u8; 100]).unwrap();
    // Picked directly: refused with a reason.
    let err = plan_delete(&env, &disk.display().to_string()).unwrap_err();
    assert!(matches!(&err, DeleteError::Protected(w) if w.contains("virtual disk")));
    // Picked as part of a folder: left out of the plan and counted.
    let plan = plan_delete(&env, &root.join("vm").unwrap().display().to_string()).unwrap();
    assert_eq!(plan.files, 1, "only notes.txt");
    assert_eq!(plan.protected, 2);
    run_delete(&plan, &runtime_for(&root, &env, "d4")).unwrap();
    assert!(root.path().join("vm/disk.vhdx").exists());
    assert!(root.path().join("vm/keys.kdbx").exists());
}

#[test]
fn links_and_system_files_are_left_alone() {
    let (root, _catalog, env) = setup();
    let traps = Traps::new().unwrap();
    root.write("d/plain.txt", b"p").unwrap();
    let sys = root.write("d/sys.dat", b"s").unwrap();
    set_attrib("+s", &sys).unwrap();
    traps.plant(&root, "d/trap").unwrap();
    let plan = plan_delete(&env, &root.join("d").unwrap().display().to_string()).unwrap();
    assert_eq!((plan.links, plan.system), (1, 1));
    run_delete(&plan, &runtime_for(&root, &env, "d5")).unwrap();
    assert!(
        traps.changes().unwrap().is_empty(),
        "the junction target is untouched"
    );
}

#[test]
fn a_folder_with_nothing_movable_says_so() {
    let (root, _catalog, env) = setup();
    root.mkdir("empty").unwrap();
    let err = plan_delete(&env, &root.join("empty").unwrap().display().to_string()).unwrap_err();
    assert_eq!(err, DeleteError::NothingToMove);
}

#[test]
fn a_missing_path_is_an_error() {
    let (root, _catalog, env) = setup();
    let gone = root.join("nope.txt").unwrap().display().to_string();
    assert!(plan_delete(&env, &gone).is_err());
}

#[test]
fn outside_a_test_root_a_development_build_refuses_everything() {
    let (root, _catalog, env) = setup();
    root.write("x/a.bin", &[1u8; 100]).unwrap();
    let plan = plan_delete(&env, &root.join("x").unwrap().display().to_string()).unwrap();
    let mut runtime = runtime_for(&root, &env, "d6");
    runtime.ctx.confinement = lw_safety::Confinement::for_this_build(false);
    let report = run_delete(&plan, &runtime).unwrap();
    assert_eq!(report.rules[0].refused.get("outside_confinement"), Some(&1));
    assert!(root.path().join("x/a.bin").exists());
}

#[test]
fn a_file_that_changed_after_planning_is_left_alone() {
    let (root, _catalog, env) = setup();
    let file = root.write("f.bin", &[1u8; 100]).unwrap();
    let plan = plan_delete(&env, &file.display().to_string()).unwrap();
    root.write("f.bin", b"changed and longer than before!!")
        .unwrap();
    let report = run_delete(&plan, &runtime_for(&root, &env, "d7")).unwrap();
    assert_eq!(report.rules[0].refused.get("changed_since_scan"), Some(&1));
    assert!(root.path().join("f.bin").exists());
}

#[test]
fn every_protection_id_has_its_own_words() {
    let general = protection_words("not-a-real-id");
    for id in [
        "volume-root",
        "system-root",
        "program-files",
        "program-data",
        "program-data-microsoft",
        "package-cache",
        "winre-agent",
        "system-volume-information",
        "recycle-bin",
        "users-folder",
        "profile-root",
        "all-users",
        "default-profile",
        "public-profile",
        "registry-hive",
        "profile-usrclass",
        "profile-credentials-local",
        "profile-credentials-roaming",
        "profile-crypto",
        "profile-dpapi",
        "profile-vault",
        "secret-folder",
        "password-vault",
        "docker-config",
        "profile-packages",
        "profile-start-menu",
        "profile-windowsapps",
        "virtual-disk",
        "leanwin-own-folder",
        "user-exclusion",
        "boot",
        "bootmgr",
        "bootnxt",
        "efi",
        "recovery",
        "sysreset",
        "pagefile",
        "swapfile",
        "hiberfil",
    ] {
        assert_ne!(
            protection_words(id),
            general,
            "{id} has no words of its own"
        );
    }
}
