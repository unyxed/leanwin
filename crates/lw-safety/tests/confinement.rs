//! Confinement against a real marker file (S16). Runs inside a throwaway `leanwin-it-*` folder
//! under the temp directory, so it never touches anything that is not its own.

#![allow(clippy::expect_used)]

use lw_safety::{ConfineError, Confinement, TEST_ROOT_MARKER, canonicalize};

fn test_root() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("leanwin-it-")
        .tempdir()
        .expect("temp dir")
}

fn canonical_of(dir: &tempfile::TempDir) -> lw_safety::CanonicalPath {
    canonicalize(dir.path().to_str().expect("utf-8 temp path")).expect("root path")
}

#[test]
fn s16_a_folder_with_the_marker_becomes_a_test_root_and_permits_only_its_subtree() {
    let dir = test_root();
    std::fs::write(dir.path().join(TEST_ROOT_MARKER), b"").expect("marker");
    let root = canonical_of(&dir);

    let confined = Confinement::for_this_build(false)
        .with_test_root(root.clone())
        .expect("marker present");
    let inside = canonicalize(&format!("{root}\\junk\\a.tmp")).expect("inside");
    assert!(confined.permits(&inside));

    let outside = canonicalize("C:\\Windows\\Temp\\x").expect("outside");
    assert!(!confined.permits(&outside));
}

#[test]
fn s16_a_marker_that_is_a_folder_does_not_count() {
    let dir = test_root();
    std::fs::create_dir(dir.path().join(TEST_ROOT_MARKER)).expect("marker dir");
    assert_eq!(
        Confinement::for_this_build(false).with_test_root(canonical_of(&dir)),
        Err(ConfineError::MissingMarker)
    );
}

#[test]
fn s16_a_folder_without_the_marker_is_refused() {
    let dir = test_root();
    assert_eq!(
        Confinement::for_this_build(false).with_test_root(canonical_of(&dir)),
        Err(ConfineError::MissingMarker)
    );
}
