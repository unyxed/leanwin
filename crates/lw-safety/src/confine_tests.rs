use super::*;
use crate::canonical::canonicalize;
use crate::path::LexicalPath;

fn path(text: &str) -> CanonicalPath {
    CanonicalPath::from_lexical(&LexicalPath::parse(text).unwrap()).unwrap()
}

#[test]
fn s16_debug_builds_are_always_confined() {
    // Tests are debug builds, so this holds here whatever the flag says.
    assert_eq!(
        Confinement::for_this_build(false),
        Confinement::TestRoots(vec![])
    );
    assert_eq!(
        Confinement::for_this_build(true),
        Confinement::TestRoots(vec![])
    );
    assert_eq!(Confinement::unconfined(false), None);
    assert_eq!(Confinement::unconfined(true), None);
}

#[test]
fn s16_a_confined_setting_with_no_roots_refuses_everything() {
    let c = Confinement::for_this_build(false);
    assert!(!c.permits(&path("C:\\Windows\\Temp\\x")));
    assert!(!c.permits(&path("C:\\")));
}

#[test]
fn s16_only_the_sandbox_account_gets_sandbox_mode() {
    assert_eq!(
        Confinement::sandbox("WDAGUtilityAccount"),
        Some(Confinement::Sandbox)
    );
    assert_eq!(
        Confinement::sandbox("wdagutilityaccount"),
        Some(Confinement::Sandbox)
    );
    assert_eq!(Confinement::sandbox("alice"), None);
    assert_eq!(Confinement::sandbox(""), None);
    assert!(Confinement::Sandbox.permits(&path("C:\\anything")));
}

#[test]
fn s16_off_permits_everything() {
    assert!(Confinement::Off.permits(&path("C:\\anything")));
}

#[test]
fn s16_roots_need_a_marker_file_on_disk() {
    // The Windows folder certainly has no marker.
    let windows = canonicalize("C:\\Windows").unwrap();
    assert_eq!(
        Confinement::for_this_build(false).with_test_root(windows),
        Err(ConfineError::MissingMarker)
    );
}

#[test]
fn s16_roots_cannot_be_added_to_an_unconfined_setting() {
    let windows = canonicalize("C:\\Windows").unwrap();
    assert_eq!(
        Confinement::Off.with_test_root(windows.clone()),
        Err(ConfineError::NotConfined)
    );
    assert_eq!(
        Confinement::Sandbox.with_test_root(windows),
        Err(ConfineError::NotConfined)
    );
}

#[test]
fn s16_a_registered_root_permits_only_its_own_subtree() {
    // Build the confinement directly: marker handling is covered by the integration test in
    // `tests/confinement.rs`, which creates a real marker file.
    let c = Confinement::TestRoots(vec![path("C:\\t\\leanwin-it-1")]);
    assert!(c.permits(&path("C:\\t\\leanwin-it-1")));
    assert!(c.permits(&path("c:\\T\\LEANWIN-IT-1\\a\\b")));
    assert!(!c.permits(&path("C:\\t\\leanwin-it-10\\a")));
    assert!(!c.permits(&path("C:\\t")));
    assert!(!c.permits(&path("D:\\t\\leanwin-it-1")));
}

#[test]
fn s16_unconfined_exists_only_for_a_release_build_without_the_dev_flag() {
    assert_eq!(
        Confinement::unconfined_for(false, false),
        Some(Confinement::Off)
    );
    assert_eq!(Confinement::unconfined_for(false, true), None);
    assert_eq!(Confinement::unconfined_for(true, false), None);
    assert_eq!(Confinement::unconfined_for(true, true), None);
}

#[test]
fn s16_only_a_release_build_without_the_dev_flag_is_unconfined() {
    assert_eq!(Confinement::for_build(false, false), Confinement::Off);
    assert_eq!(
        Confinement::for_build(false, true),
        Confinement::TestRoots(vec![])
    );
    assert_eq!(
        Confinement::for_build(true, false),
        Confinement::TestRoots(vec![])
    );
    assert_eq!(
        Confinement::for_build(true, true),
        Confinement::TestRoots(vec![])
    );
}
