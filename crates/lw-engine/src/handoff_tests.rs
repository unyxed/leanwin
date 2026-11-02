use std::collections::BTreeMap;

use lw_safety::{DriveLetter, DriverName, DriverTarget, ToolOp};
use lw_win::WinError;

use super::*;

const NOW: i64 = 140_000_000_000_000_000;
const MINUTE: i64 = 600_000_000;
const SID: &str = "S-1-5-21-1004336348-1177238915-682003330-1001";
const PROFILE: &str = "C:\\Users\\testuser";

fn target() -> TargetUser {
    let mut folders = BTreeMap::new();
    folders.insert(
        "LocalAppData".to_string(),
        format!("{PROFILE}\\AppData\\Local"),
    );
    folders.insert(
        "RoamingAppData".to_string(),
        format!("{PROFILE}\\AppData\\Roaming"),
    );
    folders.insert("Profile".to_string(), PROFILE.to_string());
    TargetUser {
        sid: SID.to_string(),
        profile: PROFILE.to_string(),
        folders,
    }
}

fn driver_op() -> ToolOp {
    ToolOp::DeleteDriver(
        DriverTarget::new(
            DriverName::parse("oem12.inf").unwrap(),
            "example.inf",
            "Acme",
            "{4d36e97d-e325-11ce-bfc1-08002be10318}",
            "1.0.0.0",
            Some((2020, 1, 2)),
        )
        .unwrap(),
    )
}

fn every_op() -> Vec<ToolOp> {
    vec![
        ToolOp::CleanComponentStore,
        ToolOp::ResetBaseComponentStore,
        driver_op(),
        ToolOp::DeleteOldestRestorePoint(DriveLetter::parse('C').unwrap()),
        ToolOp::HibernateReduced,
        ToolOp::HibernateOff,
        ToolOp::HibernateOn,
        ToolOp::DisableReservedStorage,
        ToolOp::EnableReservedStorage,
        ToolOp::ClearDeliveryOptimizationCache,
    ]
}

fn lists(
    sid: &'static str,
    path: &'static str,
) -> impl Fn(&str) -> Result<Option<String>, WinError> {
    move |asked| Ok((asked == sid).then(|| path.to_string()))
}

fn good_json() -> String {
    Handoff::new(NOW, target(), &[ToolOp::CleanComponentStore])
        .to_json()
        .unwrap()
}

fn verify(text: &str, now: i64) -> Result<Verified, HandoffError> {
    parse_and_verify(text, now, &lists(SID, PROFILE))
}

#[test]
fn a_good_handoff_round_trips_every_operation() {
    let text = Handoff::new(NOW, target(), &every_op()).to_json().unwrap();
    let verified = verify(&text, NOW + MINUTE).unwrap();
    assert_eq!(verified.ops, every_op());
    assert_eq!(verified.target.sid, SID);
    assert_eq!(verified.target.profile, PROFILE);
}

#[test]
fn the_target_user_comes_from_the_file_not_from_this_process() {
    // The elevated process may be a different admin. Nothing here reads its own environment.
    let verified = verify(&good_json(), NOW).unwrap();
    assert_eq!(verified.target.folders["Profile"], PROFILE);
}

#[test]
fn a_stale_handoff_is_refused() {
    assert_eq!(
        verify(&good_json(), NOW + 11 * MINUTE).unwrap_err(),
        HandoffError::Stale
    );
    assert!(verify(&good_json(), NOW + 9 * MINUTE).is_ok());
}

#[test]
fn a_handoff_from_the_future_is_refused() {
    assert_eq!(
        verify(&good_json(), NOW - 5 * MINUTE).unwrap_err(),
        HandoffError::FromTheFuture
    );
    // A little clock skew is fine.
    assert!(verify(&good_json(), NOW - MINUTE / 2).is_ok());
}

#[test]
fn a_sid_that_is_not_shaped_like_one_is_refused_before_any_lookup() {
    for bad in ["", "admin", "S-1-5-21-1\\..\\x", "S-1-", "s-1-5-18"] {
        let mut t = target();
        t.sid = bad.to_string();
        let text = Handoff::new(NOW, t, &[ToolOp::CleanComponentStore])
            .to_json()
            .unwrap();
        let asked = std::cell::Cell::new(false);
        let lookup = |_: &str| {
            asked.set(true);
            Ok(Some(PROFILE.to_string()))
        };
        assert_eq!(
            parse_and_verify(&text, NOW, &lookup).unwrap_err(),
            HandoffError::BadSid,
            "{bad:?}"
        );
        assert!(!asked.get(), "looked up {bad:?}");
    }
}

#[test]
fn a_sid_with_no_profile_on_this_pc_is_refused() {
    let none = |_: &str| Ok(None);
    assert_eq!(
        parse_and_verify(&good_json(), NOW, &none).unwrap_err(),
        HandoffError::NoSuchProfile
    );
}

#[test]
fn a_profile_that_does_not_match_the_one_windows_lists_is_refused() {
    // Someone claims their SID owns another user's folders.
    let other = lists(SID, "C:\\Users\\someone-else");
    assert_eq!(
        parse_and_verify(&good_json(), NOW, &other).unwrap_err(),
        HandoffError::ProfileMismatch
    );
}

#[test]
fn profile_comparison_ignores_case_and_a_trailing_backslash() {
    let listed = lists(SID, "c:\\USERS\\TestUser\\");
    assert!(parse_and_verify(&good_json(), NOW, &listed).is_ok());
}

#[test]
fn a_failed_lookup_is_refused_not_guessed() {
    let broken = |_: &str| {
        Err(WinError {
            api: "RegGetValueW",
            hresult: 5,
        })
    };
    assert_eq!(
        parse_and_verify(&good_json(), NOW, &broken).unwrap_err(),
        HandoffError::LookupFailed
    );
}

#[test]
fn the_two_folders_must_be_inside_the_profile() {
    for (name, path) in [
        ("LocalAppData", r"D:\Local"),
        ("LocalAppData", r"C:\Users\testuser\..\other\AppData"),
        ("LocalAppData", r"C:\Users\testuser2\AppData"),
        ("LocalAppData", r"C:\Windows"),
        ("LocalAppData", r"AppData\Local"),
        ("LocalAppData", ""),
        ("LocalAppData", r"C:\Users\testuserX"),
        ("Profile", r"C:\Users\testuser\.."),
        ("RoamingAppData", r"D:\Roaming"),
        ("RoamingAppData", r"C:\Users\testuser2\AppData\Roaming"),
    ] {
        let mut t = target();
        t.folders.insert(name.to_string(), path.to_string());
        let text = Handoff::new(NOW, t, &[ToolOp::CleanComponentStore])
            .to_json()
            .unwrap();
        assert_eq!(
            verify(&text, NOW).unwrap_err(),
            HandoffError::FolderOutsideProfile(name.to_string()),
            "{path:?}"
        );
    }
}

#[test]
fn only_the_three_named_folders_are_accepted() {
    // A user whose Documents live on another drive must still be able to clean, and an unknown
    // name is never trusted: the elevated copy needs exactly these three.
    for extra in ["Documents", "Downloads", "Sneaky", "profile", ""] {
        let mut t = target();
        t.folders
            .insert(extra.to_string(), r"C:\Users\testuser\x".to_string());
        let text = Handoff::new(NOW, t, &[ToolOp::CleanComponentStore])
            .to_json()
            .unwrap();
        assert_eq!(
            verify(&text, NOW).unwrap_err(),
            HandoffError::UnexpectedFolder(extra.to_string()),
            "{extra:?}"
        );
    }
}

#[test]
fn a_missing_required_folder_is_refused() {
    for missing in ["Profile", "LocalAppData", "RoamingAppData"] {
        let mut t = target();
        t.folders.remove(missing);
        let text = Handoff::new(NOW, t, &[ToolOp::CleanComponentStore])
            .to_json()
            .unwrap();
        assert_eq!(
            verify(&text, NOW).unwrap_err(),
            HandoffError::MissingFolder(missing),
        );
    }
}

#[test]
fn the_verified_target_names_the_folders_for_the_journal_and_the_settings() {
    let verified = verify(&good_json(), NOW).unwrap();
    assert_eq!(
        verified.target.local_app_data(),
        Some(r"C:\Users\testuser\AppData\Local")
    );
    assert_eq!(
        verified.target.config_path().as_deref(),
        Some(r"C:\Users\testuser\AppData\Roaming\LeanWin\config.toml")
    );
}

#[test]
fn forward_slashes_and_a_trailing_backslash_are_fine() {
    let mut t = target();
    t.folders.insert(
        "LocalAppData".to_string(),
        r"C:/Users/testuser/AppData/Local\".to_string(),
    );
    let text = Handoff::new(NOW, t, &[ToolOp::CleanComponentStore])
        .to_json()
        .unwrap();
    assert!(verify(&text, NOW).is_ok());
}

#[test]
fn a_handoff_with_nothing_to_do_or_too_much_is_refused() {
    let none = Handoff::new(NOW, target(), &[]).to_json().unwrap();
    assert_eq!(verify(&none, NOW).unwrap_err(), HandoffError::NoOps);
    let many = vec![ToolOp::HibernateOn; MAX_OPS + 1];
    let text = Handoff::new(NOW, target(), &many).to_json().unwrap();
    assert_eq!(verify(&text, NOW).unwrap_err(), HandoffError::TooManyOps);
}

#[test]
fn an_unknown_operation_or_extra_field_is_refused() {
    let unknown = good_json().replace("clean_component_store", "format_the_disk");
    assert_eq!(verify(&unknown, NOW).unwrap_err(), HandoffError::Malformed);
    let extra = good_json().replacen('{', "{\"run\":\"calc\",", 1);
    assert_eq!(verify(&extra, NOW).unwrap_err(), HandoffError::Malformed);
}

#[test]
fn an_operation_with_an_invalid_value_is_refused() {
    let mut planned = PlannedOp::from_tool_op(&driver_op());
    if let PlannedOp::DeleteDriver { published, .. } = &mut planned {
        *published = "oem12.inf /force".to_string();
    }
    let handoff = Handoff {
        version: VERSION,
        created: NOW,
        target: target(),
        ops: vec![planned],
        rules: Vec::new(),
    };
    assert_eq!(
        verify(&handoff.to_json().unwrap(), NOW).unwrap_err(),
        HandoffError::BadOp(0)
    );
    let bad_drive = good_json().replace(
        "clean_component_store",
        "delete_oldest_restore_point\",\"drive\":\"1",
    );
    assert!(verify(&bad_drive, NOW).is_err());
}

#[test]
fn the_wrong_version_is_refused() {
    let text = good_json().replacen("\"version\":1", "\"version\":2", 1);
    assert_eq!(verify(&text, NOW).unwrap_err(), HandoffError::WrongVersion);
}

#[test]
fn garbage_and_oversized_files_are_refused() {
    for text in ["", "null", "[]", "{", "not json", "\u{0}"] {
        assert_eq!(
            verify(text, NOW).unwrap_err(),
            HandoffError::Malformed,
            "{text:?}"
        );
    }
    let big = " ".repeat(MAX_BYTES + 1);
    assert_eq!(verify(&big, NOW).unwrap_err(), HandoffError::TooBig);
}

#[test]
fn every_error_has_a_plain_message() {
    for e in [
        HandoffError::TooBig,
        HandoffError::Malformed,
        HandoffError::WrongVersion,
        HandoffError::Stale,
        HandoffError::FromTheFuture,
        HandoffError::BadSid,
        HandoffError::NoSuchProfile,
        HandoffError::ProfileMismatch,
        HandoffError::LookupFailed,
        HandoffError::FolderOutsideProfile("Documents".to_string()),
        HandoffError::UnexpectedFolder("Documents".to_string()),
        HandoffError::MissingFolder("Profile"),
        HandoffError::NoOps,
        HandoffError::TooManyOps,
        HandoffError::BadOp(3),
    ] {
        assert!(e.to_string().len() > 10, "{e:?}");
    }
}

// ---- file rules (D23): the file carries rule ids only, never paths ----

fn json_with_rules(rules: &[&str]) -> String {
    Handoff::new(NOW, target(), &[])
        .with_rules(rules.iter().map(|r| (*r).to_string()).collect())
        .to_json()
        .unwrap()
}

#[test]
fn a_file_with_only_rule_ids_is_a_valid_handoff() {
    let text = json_with_rules(&["windows.temp", "crash.minidump"]);
    let verified = verify(&text, NOW + MINUTE).unwrap();
    assert_eq!(verified.ops.len(), 0);
    assert_eq!(verified.rules, ["windows.temp", "crash.minidump"]);
}

#[test]
fn an_older_file_without_rule_ids_still_reads_and_carries_none() {
    let verified = verify(&good_json(), NOW).unwrap();
    assert_eq!(verified.rules.len(), 0);
    assert!(
        !good_json().contains("rules"),
        "an empty list is not written"
    );
}

#[test]
fn a_file_with_neither_operations_nor_rules_is_refused() {
    assert_eq!(verify(&json_with_rules(&[]), NOW), Err(HandoffError::NoOps));
}

#[test]
fn a_rule_id_that_is_not_shaped_like_one_is_refused() {
    for bad in [
        "",
        r"..\..\Windows",
        r"C:\Windows\Temp",
        "Windows.Temp",
        "windows temp",
        "windows.temp/",
        &"a".repeat(65),
    ] {
        assert_eq!(
            verify(&json_with_rules(&["windows.temp", bad]), NOW),
            Err(HandoffError::BadRule(1)),
            "{bad:?}"
        );
    }
}

#[test]
fn too_many_rules_or_a_repeated_rule_is_refused() {
    let many: Vec<String> = (0..=MAX_RULES).map(|n| format!("rule.n{n}")).collect();
    let refs: Vec<&str> = many.iter().map(String::as_str).collect();
    assert_eq!(
        verify(&json_with_rules(&refs), NOW),
        Err(HandoffError::TooManyOps)
    );
    assert_eq!(
        verify(&json_with_rules(&["windows.temp", "windows.temp"]), NOW),
        Err(HandoffError::BadRule(1))
    );
}
