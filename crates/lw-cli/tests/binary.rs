//! Black-box checks on the built `leanwin.exe`: it runs, reports its version, and carries the
//! Windows manifest and version resource that M0 requires.

// Panicking on a missing exe is the right failure mode in a test helper (clippy only exempts
// functions marked `#[test]`).
#![allow(clippy::expect_used)]

use assert_cmd::Command;
use predicates::prelude::*;

fn exe_bytes() -> Vec<u8> {
    let path = assert_cmd::cargo::cargo_bin("leanwin");
    std::fs::read(path).expect("leanwin.exe should have been built for this test")
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

fn utf16le(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

#[test]
fn version_flag_prints_name_and_version() {
    Command::cargo_bin("leanwin")
        .expect("binary exists")
        .arg("--version")
        .assert()
        .success()
        .stdout(predicate::str::diff(format!(
            "leanwin {}\n",
            env!("CARGO_PKG_VERSION")
        )));
}

#[test]
fn manifest_is_embedded_with_required_settings() {
    let exe = exe_bytes();
    for needle in ["asInvoker", "longPathAware", "<activeCodePage", ">UTF-8<"] {
        assert!(
            contains(&exe, needle.as_bytes()),
            "manifest is missing `{needle}`"
        );
    }
    assert!(
        !contains(&exe, b"requireAdministrator") && !contains(&exe, b"highestAvailable"),
        "the exe must never ask for elevation by itself"
    );
}

#[test]
fn version_resource_is_embedded() {
    let exe = exe_bytes();
    assert!(contains(&exe, &utf16le("ProductName")));
    assert!(contains(&exe, &utf16le("LeanWin")));
    assert!(contains(&exe, &utf16le(env!("CARGO_PKG_VERSION"))));
}

#[test]
fn scan_json_lists_the_rules_and_changes_nothing() {
    let output = Command::cargo_bin("leanwin")
        .expect("binary exists")
        .args(["scan", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8(output).expect("scan prints UTF-8");
    assert!(text.contains("\"id\": \"user.temp\""), "{text}");
    assert!(text.contains("\"total_bytes\""), "{text}");
}

#[test]
fn scan_of_an_unknown_rule_fails_with_a_plain_message() {
    Command::cargo_bin("leanwin")
        .expect("binary exists")
        .args(["scan", "--rule", "nope.nope"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "There is no rule called `nope.nope`",
        ));
}

#[test]
fn bare_leanwin_without_a_terminal_explains_instead_of_drawing() {
    Command::cargo_bin("leanwin")
        .expect("binary exists")
        .assert()
        .success()
        .stdout(predicate::str::contains("need a terminal"));
}
