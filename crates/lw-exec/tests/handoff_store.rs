//! The hand-off file store: narrow (one kind of file name, a size limit), confined like every other
//! change (S16), never overwrites, and a file can be read only once.

mod common;

use std::fs;

use common::fixture;
use lw_exec::handoff_store::{
    HandoffStoreError, MAX_HANDOFF_BYTES, consume_handoff, discard_handoff, write_handoff,
};
use lw_safety::Confinement;

#[test]
fn writes_a_named_file_and_reads_it_back_once() {
    let f = fixture();
    let dir = f.root_path.join("handoff");
    let path = write_handoff(&dir, "20261102T120000Z-42", "{\"a\":1}", &f.ctx.confinement).unwrap();
    assert_eq!(
        path.file_name().unwrap().to_str().unwrap(),
        "handoff-20261102T120000Z-42.json"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "{\"a\":1}");
    let text = consume_handoff(&path, &f.ctx.confinement).unwrap();
    assert_eq!(text, "{\"a\":1}");
    assert!(!path.exists(), "the file is gone after it was read");
    assert!(
        consume_handoff(&path, &f.ctx.confinement).is_err(),
        "no second read"
    );
}

#[test]
fn never_overwrites_an_existing_hand_off() {
    let f = fixture();
    let dir = f.root_path.join("handoff");
    let path = write_handoff(&dir, "one", "first", &f.ctx.confinement).unwrap();
    let again = write_handoff(&dir, "one", "second", &f.ctx.confinement);
    assert!(matches!(again, Err(HandoffStoreError::Io(_))), "{again:?}");
    assert_eq!(fs::read_to_string(&path).unwrap(), "first");
}

#[test]
fn only_plain_ids_are_accepted() {
    let f = fixture();
    let dir = f.root_path.join("handoff");
    for bad in [
        "",
        "..",
        "a/b",
        "a\\b",
        "a b",
        "a.json",
        "../x",
        "a:b",
        "é",
        &"x".repeat(65),
    ] {
        let result = write_handoff(&dir, bad, "x", &f.ctx.confinement);
        assert!(
            matches!(result, Err(HandoffStoreError::BadId)),
            "{bad:?}: {result:?}"
        );
    }
}

#[test]
fn refuses_text_that_is_too_large() {
    let f = fixture();
    let dir = f.root_path.join("handoff");
    let big = "x".repeat(MAX_HANDOFF_BYTES + 1);
    assert!(matches!(
        write_handoff(&dir, "big", &big, &f.ctx.confinement),
        Err(HandoffStoreError::TooBig)
    ));
}

#[test]
fn only_hand_off_files_can_be_consumed() {
    let f = fixture();
    let other = f.root.write("handoff/notes.json", b"{}").unwrap();
    assert!(matches!(
        consume_handoff(&other, &f.ctx.confinement),
        Err(HandoffStoreError::NotAHandoffFile)
    ));
    assert!(other.exists(), "an unrelated file is never removed");
    let wrong_ext = f.root.write("handoff/handoff-a.txt", b"{}").unwrap();
    assert!(matches!(
        consume_handoff(&wrong_ext, &f.ctx.confinement),
        Err(HandoffStoreError::NotAHandoffFile)
    ));
    assert!(wrong_ext.exists());
}

#[test]
fn a_file_that_is_too_large_is_not_read_and_stays_put() {
    let f = fixture();
    let path = f
        .root
        .write(
            "handoff/handoff-big.json",
            "x".repeat(MAX_HANDOFF_BYTES + 1).as_bytes(),
        )
        .unwrap();
    assert!(matches!(
        consume_handoff(&path, &f.ctx.confinement),
        Err(HandoffStoreError::TooBig)
    ));
}

#[test]
fn s16_refuses_outside_the_test_roots_both_ways() {
    let f = fixture();
    let elsewhere = tempfile::tempdir().unwrap();
    let result = write_handoff(elsewhere.path(), "x", "{}", &f.ctx.confinement);
    assert!(
        matches!(result, Err(HandoffStoreError::Refused(_))),
        "{result:?}"
    );
    assert!(fs::read_dir(elsewhere.path()).unwrap().next().is_none());

    let planted = elsewhere.path().join("handoff-planted.json");
    fs::write(&planted, "{}").unwrap();
    let result = consume_handoff(&planted, &f.ctx.confinement);
    assert!(
        matches!(result, Err(HandoffStoreError::Refused(_))),
        "{result:?}"
    );
    assert!(
        planted.exists(),
        "a file outside the test roots is never touched"
    );
}

#[test]
fn s16_a_build_with_no_test_roots_writes_nothing() {
    let nowhere = Confinement::for_this_build(true);
    let f = fixture();
    let dir = f.root_path.join("handoff");
    assert!(matches!(
        write_handoff(&dir, "x", "{}", &nowhere),
        Err(HandoffStoreError::Refused(_))
    ));
    assert!(!dir.exists());
}

#[test]
fn an_unused_hand_off_can_be_discarded_and_nothing_else_can() {
    let f = fixture();
    let dir = f.root_path.join("handoff");
    let path = write_handoff(&dir, "unused-1", "x", &f.ctx.confinement).unwrap();
    discard_handoff(&path, &f.ctx.confinement).unwrap();
    assert!(!path.exists());
    // Already gone is fine; a file that is not a hand-off is never touched.
    discard_handoff(&path, &f.ctx.confinement).unwrap();
    let other = dir.join("notes.json");
    fs::write(&other, "keep").unwrap();
    assert!(matches!(
        discard_handoff(&other, &f.ctx.confinement),
        Err(HandoffStoreError::NotAHandoffFile)
    ));
    assert!(other.exists());
    // And not outside the places this build may touch (S16).
    let elsewhere = write_handoff(&dir, "unused-2", "x", &f.ctx.confinement).unwrap();
    assert!(discard_handoff(&elsewhere, &Confinement::for_this_build(false)).is_err());
    assert!(elsewhere.exists());
}
