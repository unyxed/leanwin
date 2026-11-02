//! Tests of the catalog that is compiled into the program.

use lw_core::{Mode, RuleId, Tier};
use lw_safety::{ExtraProtected, ProtectedList, SystemLayout, canonicalize};

use crate::{Catalog, Tokens, embedded};

fn load() -> Catalog {
    match embedded() {
        Ok(catalog) => catalog,
        Err(problems) => {
            let lines: Vec<String> = problems.iter().map(ToString::to_string).collect();
            panic!("catalog problems:\n{}", lines.join("\n"));
        }
    }
}

fn protected() -> ProtectedList {
    let at = |text: &str| canonicalize(text).unwrap();
    let system = SystemLayout {
        system_root: at("C:\\Windows"),
        program_files: vec![at("C:\\Program Files"), at("C:\\Program Files (x86)")],
        program_data: at("C:\\ProgramData"),
        users_root: at("C:\\Users"),
    };
    let extra = ExtraProtected {
        user_data_folders: vec![
            at("C:\\Users\\testuser\\Documents"),
            at("C:\\Users\\testuser\\Desktop"),
            at("C:\\Users\\testuser\\Downloads"),
        ],
        ..ExtraProtected::default()
    };
    ProtectedList::new(&system, &extra).unwrap()
}

fn tokens() -> Tokens {
    Tokens::new()
        .with("LOCALAPPDATA", "C:\\Users\\testuser\\AppData\\Local")
        .with("APPDATA", "C:\\Users\\testuser\\AppData\\Roaming")
        .with("USERPROFILE", "C:\\Users\\testuser")
        .with("PROGRAMDATA", "C:\\ProgramData")
        .with("SYSTEMROOT", "C:\\Windows")
        .with("SYSTEMDRIVE", "C:")
        .with("TEMP", "C:\\Users\\testuser\\AppData\\Local\\Temp")
}

#[test]
fn the_embedded_catalog_is_valid() {
    load();
}

#[test]
fn s2_no_root_of_the_embedded_catalog_is_in_a_protected_place() {
    let problems = load().check_roots(&tokens(), &protected());
    assert_eq!(problems, vec![], "{problems:?}");
}

#[test]
fn s9_only_safe_rules_may_default_to_auto() {
    for rule in load().rules() {
        if rule.default_mode == Mode::Auto || rule.max_mode == Mode::Auto {
            assert_eq!(rule.tier, Tier::Safe, "{}", rule.id);
        }
    }
}

#[test]
fn rules_that_cannot_be_verified_ship_disabled() {
    let catalog = load();
    for id in ["shader.amd", "shader.intel"] {
        let rule = catalog.get(&RuleId::new(id)).unwrap();
        assert!(!rule.enabled && !rule.verified, "{id}");
        assert_eq!(rule.starting_mode(), Mode::Off);
    }
    for id in ["user.temp", "shader.directx", "shader.nvidia", "crash.user"] {
        let rule = catalog.get(&RuleId::new(id)).unwrap();
        assert!(rule.enabled && rule.verified, "{id}");
    }
}

#[test]
fn s13_no_root_of_a_rule_is_a_user_data_folder() {
    for rule in load().rules() {
        for root in &rule.roots {
            let lower = root.to_lowercase();
            for banned in [
                "\\documents",
                "\\desktop",
                "\\downloads",
                "\\pictures",
                "\\onedrive",
            ] {
                assert!(!lower.contains(banned), "{}: {root}", rule.id);
            }
        }
    }
}

// ---- roots whose folder is protected but whose claimed files are carved out ----

#[test]
fn probe_names_come_only_from_simple_file_patterns() {
    use crate::validate::probe_name;
    assert_eq!(
        probe_name("CbsPersist_*.cab").as_deref(),
        Some("CbsPersist_probe.cab")
    );
    assert_eq!(probe_name("**/*.dmp").as_deref(), Some("probe.dmp"));
    assert_eq!(probe_name("a?c.log").as_deref(), Some("axc.log"));
    for hard in [
        "",
        "**/",
        "sub/*.dmp",
        "{a,b}.dmp",
        "[ab].dmp",
        "a,b",
        r"..\x",
    ] {
        assert_eq!(probe_name(hard), None, "{hard:?}");
    }
}

#[test]
fn a_protected_folder_is_acceptable_only_for_files_the_named_rule_may_touch() {
    use crate::validate::claimed_children_allowed;
    let list = protected();
    let cbs = r"C:\Windows\Logs\CBS";
    let logs = [
        "CbsPersist_*.cab".to_string(),
        "CbsPersist_*.log".to_string(),
    ];
    let owner = RuleId::new("windows.cbs-old-logs");
    assert!(claimed_children_allowed(cbs, &logs, &list, &owner));
    // The same claim by another rule is not allowed.
    assert!(!claimed_children_allowed(
        cbs,
        &logs,
        &list,
        &RuleId::new("user.temp")
    ));
    // A broader claim in the same folder is not allowed.
    for broad in [vec!["**/*".to_string()], vec!["*.log".to_string()], vec![]] {
        assert!(
            !claimed_children_allowed(cbs, &broad, &list, &owner),
            "{broad:?}"
        );
    }
    // A folder that really is protected stays refused whatever the pattern.
    assert!(!claimed_children_allowed(
        r"C:\Windows\System32",
        &["*.dll".to_string()],
        &list,
        &owner
    ));
    assert!(!claimed_children_allowed(
        r"C:\Windows\System32\drivers",
        &["CbsPersist_*.cab".to_string()],
        &list,
        &owner
    ));
}

#[test]
fn every_system_area_has_exactly_one_rule_and_every_system_rule_has_an_area() {
    use lw_core::SystemArea;
    let catalog = load();
    for area in SystemArea::ALL {
        let rules: Vec<_> = catalog
            .rules()
            .iter()
            .filter(|r| r.kind == crate::Kind::System(area))
            .collect();
        assert_eq!(rules.len(), 1, "{area:?} needs exactly one rule");
        assert_eq!(rules[0].id.as_str(), area.rule_id());
        assert_eq!(
            rules[0].max_mode == Mode::Off,
            area.report_only(),
            "{area:?}: report-only areas are exactly those capped at off"
        );
    }
}

#[test]
fn every_system_rule_in_the_catalog_ships_off_and_unverified_until_proven() {
    // Decision D22: nothing here becomes active without the owner deliberately switching it on.
    for rule in load().rules() {
        if matches!(rule.kind, crate::Kind::System(_)) {
            assert!(!rule.enabled, "{}", rule.id);
            assert!(!rule.verified, "{}", rule.id);
            assert_eq!(rule.default_mode, Mode::Off, "{}", rule.id);
            assert_eq!(rule.tier, Tier::System, "{}", rule.id);
            assert!(rule.admin, "{}", rule.id);
        }
    }
}

#[test]
fn the_windows_file_rules_ship_disabled_and_say_why() {
    for id in [
        "windows.temp",
        "windows.cbs-old-logs",
        "crash.minidump",
        "crash.livekernel",
        "crash.kernel",
    ] {
        let catalog = load();
        let rule = catalog.get(&RuleId::new(id)).unwrap();
        assert!(!rule.enabled, "{id}");
        assert!(rule.admin, "{id}");
        assert!(rule.note.len() > 20, "{id} must say why it is off");
    }
}
