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
