//! The mutating calls against real NTFS, inside throwaway `leanwin-it-*` folders in the temp
//! directory. Nothing here touches anything that is not created by the test itself.
//!
//! These are integration tests, which the forbidden-API scan does not read (decision T8): they
//! run in confined temp folders, and scanning them would force exceptions.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use lw_win::WinError;
use lw_win::fs::open_query;
use lw_win::mutate::{delete, open_for_action, rename};

fn tmp() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("leanwin-it-")
        .tempdir()
        .expect("temp dir")
}

fn text(p: &Path) -> String {
    p.to_str().expect("utf-8 path").to_string()
}

fn code(e: WinError) -> i32 {
    e.hresult
}

#[test]
fn a_plain_file_is_deleted_through_its_handle() {
    let dir = tmp();
    let file = dir.path().join("a.tmp");
    fs::write(&file, b"junk").unwrap();
    let handle = open_for_action(&text(&file)).unwrap();
    delete(&handle).unwrap();
    drop(handle);
    assert!(!file.exists());
}

#[test]
fn the_action_handle_can_still_report_facts_and_its_real_path() {
    let dir = tmp();
    let file = dir.path().join("Facts.TMP");
    fs::write(&file, b"12345").unwrap();
    let handle = open_for_action(&text(&file)).unwrap();
    let facts = handle.facts().unwrap();
    assert_eq!(facts.size, 5);
    assert!(!facts.is_dir && !facts.is_reparse_point());
    let real = handle.final_path().unwrap();
    assert!(real.as_str().ends_with("Facts.TMP"), "{}", real.as_str());
}

#[test]
fn read_only_and_hidden_files_are_deleted() {
    let dir = tmp();
    let readonly = dir.path().join("ro.tmp");
    fs::write(&readonly, b"x").unwrap();
    let mut perms = fs::metadata(&readonly).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&readonly, perms).unwrap();
    delete(&open_for_action(&text(&readonly)).unwrap()).unwrap();
    assert!(!readonly.exists());

    let hidden = dir.path().join("hidden.tmp");
    fs::write(&hidden, b"x").unwrap();
    let status = Command::new("attrib")
        .arg("+h")
        .arg(&hidden)
        .status()
        .unwrap();
    assert!(status.success());
    delete(&open_for_action(&text(&hidden)).unwrap()).unwrap();
    assert!(!hidden.exists());
}

#[test]
fn a_folder_is_removed_only_when_empty() {
    let dir = tmp();
    let folder = dir.path().join("cache");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("keep.txt"), b"mine").unwrap();

    let handle = open_for_action(&text(&folder)).unwrap();
    let err = delete(&handle).unwrap_err();
    assert_eq!(code(err), WinError::DIR_NOT_EMPTY, "{err}");
    assert!(folder.join("keep.txt").exists());
    drop(handle);

    fs::remove_file(folder.join("keep.txt")).unwrap();
    delete(&open_for_action(&text(&folder)).unwrap()).unwrap();
    assert!(!folder.exists());
}

#[test]
fn deleting_a_junction_removes_the_link_and_nothing_it_points_to() {
    let dir = tmp();
    let sentinel = dir.path().join("sentinel");
    fs::create_dir(&sentinel).unwrap();
    fs::write(sentinel.join("precious.txt"), b"keep me").unwrap();
    let link = dir.path().join("link");
    let status = Command::new("cmd.exe")
        .args(["/C", "mklink", "/J"])
        .arg(&link)
        .arg(&sentinel)
        .status()
        .unwrap();
    assert!(status.success());

    let handle = open_for_action(&text(&link)).unwrap();
    assert!(handle.facts().unwrap().is_reparse_point());
    delete(&handle).unwrap();
    drop(handle);

    assert!(!link.exists());
    assert_eq!(fs::read(sentinel.join("precious.txt")).unwrap(), b"keep me");
}

#[test]
fn posix_delete_removes_the_name_even_while_someone_has_the_file_open() {
    let dir = tmp();
    let file = dir.path().join("busy.tmp");
    fs::write(&file, b"data").unwrap();
    let still_open = fs::File::open(&file).unwrap();
    delete(&open_for_action(&text(&file)).unwrap()).unwrap();
    assert!(!file.exists(), "the name must disappear at once");
    drop(still_open);
}

#[test]
fn a_file_locked_exclusively_cannot_be_opened_for_action() {
    let dir = tmp();
    let file = dir.path().join("locked.tmp");
    fs::write(&file, b"data").unwrap();
    let _lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&file)
        .unwrap();
    let err = open_for_action(&text(&file)).unwrap_err();
    assert_eq!(code(err), WinError::SHARING_VIOLATION, "{err}");
    assert!(file.exists());
}

#[test]
fn a_missing_item_is_reported_as_not_found() {
    let dir = tmp();
    let err = open_for_action(&text(&dir.path().join("nope.tmp"))).unwrap_err();
    assert!(err.is_not_found(), "{err}");
}

#[test]
fn rename_moves_a_file_and_keeps_its_contents_and_times() {
    let dir = tmp();
    let from = dir.path().join("from.dat");
    fs::write(&from, b"payload").unwrap();
    let modified = fs::metadata(&from).unwrap().modified().unwrap();
    fs::create_dir(dir.path().join("dest")).unwrap();
    let to = dir.path().join("dest").join("to.dat");

    let handle = open_for_action(&text(&from)).unwrap();
    rename(&handle, &text(&to)).unwrap();
    drop(handle);

    assert!(!from.exists());
    assert_eq!(fs::read(&to).unwrap(), b"payload");
    assert_eq!(fs::metadata(&to).unwrap().modified().unwrap(), modified);
}

#[test]
fn rename_never_overwrites_an_existing_item() {
    let dir = tmp();
    let from = dir.path().join("from.dat");
    let to = dir.path().join("to.dat");
    fs::write(&from, b"new").unwrap();
    fs::write(&to, b"old").unwrap();

    let handle = open_for_action(&text(&from)).unwrap();
    assert!(rename(&handle, &text(&to)).is_err());
    drop(handle);

    assert_eq!(fs::read(&from).unwrap(), b"new");
    assert_eq!(fs::read(&to).unwrap(), b"old");
}

#[test]
fn rename_handles_long_unicode_names() {
    let dir = tmp();
    let from = dir.path().join("plain.dat");
    fs::write(&from, b"x").unwrap();
    let name = format!("{}\u{1F600}\u{65E5}\u{672C}.dat", "\u{e9}".repeat(100));
    let to = dir.path().join(&name);

    let handle = open_for_action(&text(&from)).unwrap();
    rename(&handle, &text(&to)).unwrap();
    drop(handle);

    assert!(to.exists());
    let names: Vec<String> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(names.contains(&name), "{names:?}");
}

#[test]
fn rename_works_on_paths_longer_than_260_characters() {
    let dir = tmp();
    let mut deep = PathBuf::from(format!("\\\\?\\{}", text(dir.path())));
    for _ in 0..7 {
        deep.push("d".repeat(50));
    }
    fs::create_dir_all(&deep).unwrap();
    assert!(deep.to_string_lossy().len() > 260);

    let from = deep.join("a.dat");
    fs::write(&from, b"long").unwrap();
    let to = deep.join("b.dat");
    let handle = open_for_action(&text(&from)).unwrap();
    rename(&handle, &text(&to)).unwrap();
    drop(handle);
    assert_eq!(fs::read(&to).unwrap(), b"long");
    assert!(!from.exists());
}

#[test]
fn rename_cannot_cross_volumes() {
    // Cargo puts integration-test scratch space under the target folder, which is normally on a
    // different drive than %TEMP% on this machine. If both are on one drive there is nothing to
    // test, so say so loudly instead of passing silently.
    // Inside Windows Sandbox the build folder does not exist (and there is one drive only).
    if !Path::new(env!("CARGO_TARGET_TMPDIR")).is_dir() {
        eprintln!("SKIPPED: the build folder does not exist here, no second volume to test");
        return;
    }
    let a = tmp();
    let b = tempfile::Builder::new()
        .prefix("leanwin-it-")
        .tempdir_in(env!("CARGO_TARGET_TMPDIR"))
        .unwrap();
    let drive = |p: &Path| text(p).chars().next().map(|c| c.to_ascii_uppercase());
    if drive(a.path()) == drive(b.path()) {
        eprintln!("SKIPPED: temp and target are on the same drive, no second volume to test");
        return;
    }
    let from = a.path().join("x.dat");
    fs::write(&from, b"x").unwrap();
    let handle = open_for_action(&text(&from)).unwrap();
    let err = rename(&handle, &text(&b.path().join("x.dat"))).unwrap_err();
    assert_eq!(code(err), WinError::NOT_SAME_DEVICE, "{err}");
    assert!(from.exists());
}

#[test]
fn query_handles_cannot_delete() {
    // `open_query` asks for attributes only, so a delete through it must fail.
    let dir = tmp();
    let file = dir.path().join("safe.tmp");
    fs::write(&file, b"x").unwrap();
    let handle = open_query(&text(&file)).unwrap();
    assert!(delete(&handle).is_err());
    assert!(file.exists());
}
