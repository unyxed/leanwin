use std::io;

use lw_engine::system::{FsProbe, SystemPaths, gather};
use lw_exec::{Launch, RawRun, Spawner};
use lw_safety::QueryOp;

use super::*;

const STORE: &str = include_str!("../../../tests/fixtures/tools/dism-analyze-store.en.txt");
const DRIVERS: &str = include_str!("../../../tests/fixtures/tools/pnputil-enum-drivers.en.txt");
const STORAGE: &str = include_str!("../../../tests/fixtures/tools/vss-shadowstorage.en.txt");
const SHADOWS: &str = include_str!("../../../tests/fixtures/tools/vss-shadows.en.txt");

/// Answers the four fixed questions with the real captured outputs.
struct Captured;

impl Spawner for Captured {
    fn run(&self, launch: &Launch) -> io::Result<RawRun> {
        let text = [
            (QueryOp::ComponentStore, STORE),
            (QueryOp::DriverList, DRIVERS),
            (QueryOp::ShadowStorage, STORAGE),
            (QueryOp::ShadowCopies, SHADOWS),
        ]
        .into_iter()
        .find(|(q, _)| q.command() == *launch.command())
        .map(|(_, t)| t)
        .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        Ok(RawRun {
            exit_code: Some(0),
            output: text.as_bytes().to_vec(),
        })
    }
}

struct Sizes;

impl FsProbe for Sizes {
    fn size_of(&self, path: &str) -> Result<Option<u64>, String> {
        Ok(match path {
            r"C:\hiberfil.sys" => Some(6 * 1024 * 1024 * 1024),
            r"C:\pagefile.sys" => Some(2 * 1024 * 1024 * 1024),
            r"C:\Windows.old" => Some(12 * 1024 * 1024 * 1024),
            _ => None,
        })
    }
}

fn paths() -> SystemPaths {
    SystemPaths {
        system_drive: 'C',
        program_data: r"C:\ProgramData".to_string(),
    }
}

fn full() -> SystemReport {
    gather(&Captured, &Sizes, &paths(), true)
}

fn not_elevated() -> SystemReport {
    gather(&Captured, &Sizes, &paths(), false)
}

#[test]
fn the_report_says_it_only_looked() {
    let text = render(&full());
    assert!(text.starts_with(strings::SYSTEM_HEADER));
    assert!(text.contains("Nothing on your PC was changed"));
}

#[test]
fn the_component_store_is_explained_in_plain_numbers() {
    let text = render(&full());
    assert!(
        text.contains("Explorer shows 22.7 GiB, but the real size is 21.3 GiB."),
        "{text}"
    );
    assert!(text.contains("3 packages could be cleaned up. Windows recommends a cleanup."));
}

#[test]
fn restore_points_use_the_right_grammar_and_the_newest_is_promised() {
    let text = render(&full());
    assert!(
        text.contains("Drive C: 1 restore point uses 2.0 GiB."),
        "{text}"
    );
    // One restore point is never offered for removal.
    assert!(!text.contains("could be removed"));
}

#[test]
fn drivers_hibernation_and_leftovers_are_reported_with_their_warnings() {
    let text = render(&full());
    assert!(text.contains("driver packages installed"));
    assert!(text.contains("The hibernation file takes 6.0 GiB."));
    assert!(text.contains("Paging file: 2.0 GiB"));
    assert!(text.contains("Swap file: none"));
    assert!(text.contains("Windows.old: 12.0 GiB"));
    assert!(text.contains(strings::SYSTEM_UPGRADE_NOTE));
    assert!(
        text.contains(strings::SYSTEM_PACKAGE_NOTE)
            || text.contains("Installer package cache\n  none")
    );
}

#[test]
fn without_administrator_rights_it_says_what_is_missing_instead_of_inventing_numbers() {
    let text = render(&not_elevated());
    assert_eq!(text.matches(strings::SYSTEM_NEEDS_ADMIN).count(), 2);
    assert!(!text.contains("Explorer shows"));
    // What needs no rights is still shown.
    assert!(text.contains("driver packages installed"));
}

#[test]
fn json_has_a_schema_and_one_status_per_section() {
    let value = json_of(&full());
    assert_eq!(value["schema"], 1);
    for key in [
        "component_store",
        "drivers",
        "restore_points",
        "hibernation_file",
        "paging_files",
        "upgrade_leftovers",
        "package_cache",
    ] {
        assert_eq!(value[key]["status"], "ready", "{key}");
    }
    assert_eq!(value["hibernation_file"]["data"]["size"], 6_442_450_944_u64);
    assert_eq!(value["component_store"]["data"]["reclaimable_packages"], 3);
    assert_eq!(value["restore_points"]["data"]["drives"][0]["drive"], "C");
    assert_eq!(value["restore_points"]["data"]["drives"][0]["copies"], 1);
}

#[test]
fn json_marks_missing_rights_and_unreadable_answers_apart() {
    let value = json_of(&not_elevated());
    assert_eq!(value["component_store"]["status"], "needs_admin");
    assert!(value["component_store"].get("data").is_none());
    let broken = gather(&Garbage, &Sizes, &paths(), true);
    let value = json_of(&broken);
    assert_eq!(value["component_store"]["status"], "unreadable");
    assert!(value["component_store"]["reason"].as_str().unwrap().len() > 5);
    assert!(render(&broken).contains(strings::SYSTEM_UNREADABLE));
}

struct Garbage;

impl Spawner for Garbage {
    fn run(&self, _: &Launch) -> io::Result<RawRun> {
        Ok(RawRun {
            exit_code: Some(0),
            output: b"Fehler: unbekannt".to_vec(),
        })
    }
}

#[test]
fn this_pc_gives_valid_json_without_changing_anything() {
    // Runs Windows' own read-only questions on this PC.
    let output = run_command(true).unwrap();
    let value: serde_json::Value = serde_json::from_str(&output.text).unwrap();
    assert_eq!(value["schema"], 1);
    assert_eq!(output.code, 0);
    assert!(
        run_command(false)
            .unwrap()
            .text
            .contains("Windows system storage")
    );
}
