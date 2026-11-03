use super::*;
use crate::check::MAX_EXPLAIN_CHARS;
use crate::rule::Kind;
use lw_core::{Mode, Tier, ToolId};
use lw_safety::{ExtraProtected, SystemLayout};

/// A complete, valid rule. Tests break one line of it at a time.
const GOOD: &str = r#"
[[rule]]
id = "shader.example"
name = "Example shader cache"
group = "Shader caches"
tier = "safe"
default_mode = "ask"
max_mode = "auto"
kind = "paths"
roots = ["%LOCALAPPDATA%\\Example\\Cache"]
auto_threshold_mb = 500
evidence = "observed on 25H2"
verified = true
[rule.explain]
what = "Saved shaders."
effect = "Games stutter once."
returns = "Rebuilt as you play."
"#;

fn parse_one(text: &str) -> Result<Catalog, Vec<Problem>> {
    Catalog::parse(&[("test.toml", text)])
}

fn messages(text: &str) -> Vec<String> {
    match parse_one(text) {
        Ok(_) => Vec::new(),
        Err(problems) => problems.into_iter().map(|p| p.message).collect(),
    }
}

/// Replaces `from` with `to` in the good rule; panics if the line is not there, so a typo in a
/// test cannot make it pass vacuously.
fn broken(from: &str, to: &str) -> String {
    assert!(
        GOOD.contains(from),
        "test bug: `{from}` not in the base rule"
    );
    GOOD.replacen(from, to, 1)
}

fn assert_refused(text: &str, needle: &str) {
    let all = messages(text);
    assert!(
        all.iter().any(|m| m.contains(needle)),
        "expected a problem containing `{needle}`, got {all:?}"
    );
}

#[test]
fn a_complete_rule_is_accepted_with_its_defaults() {
    let catalog = parse_one(GOOD).unwrap();
    let rule = &catalog.rules()[0];
    assert_eq!(rule.id.as_str(), "shader.example");
    assert_eq!(rule.tier, Tier::Safe);
    assert_eq!(rule.include, vec!["**/*".to_string()]);
    assert!(rule.quarantine && rule.enabled && rule.verified);
    assert_eq!(rule.kind, Kind::Paths);
    assert_eq!(rule.starting_mode(), Mode::Ask);
    assert!(catalog.get(&RuleId::new("shader.example")).is_some());
    assert!(catalog.get(&RuleId::new("nope.nope")).is_none());
}

#[test]
fn an_empty_catalog_is_valid() {
    assert_eq!(parse_one("").unwrap().rules(), &[] as &[Rule]);
}

#[test]
fn bad_toml_and_unknown_keys_are_problems_not_silence() {
    assert_refused("[[rule]\nid = ", "not a valid catalog file");
    assert_refused(
        &broken("verified = true", "verified = true\nsecurity = 1"),
        "unknown field",
    );
    assert_refused("[[rulez]]", "not a valid catalog file");
}

#[test]
fn ids_must_be_dotted_lower_case_and_unique() {
    for bad in [
        "shader",
        "Shader.example",
        "shader..x",
        ".x.y",
        "a.b-",
        "a.-b",
        "a.b c",
        "a.b_c",
    ] {
        assert_refused(&broken("shader.example", bad), "not a valid id");
    }
    let twice = format!("{GOOD}{GOOD}");
    assert_refused(&twice, "used twice");
}

#[test]
fn ids_are_unique_across_files() {
    let result = Catalog::parse(&[("a.toml", GOOD), ("b.toml", GOOD)]);
    let problems = result.unwrap_err();
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].source, "b.toml");
    assert!(problems[0].to_string().contains("b.toml [shader.example]"));
}

#[test]
fn tier_and_modes_must_be_known() {
    assert_refused(
        &broken("tier = \"safe\"", "tier = \"scary\""),
        "unknown tier",
    );
    assert_refused(
        &broken("default_mode = \"ask\"", "default_mode = \"yes\""),
        "unknown default_mode",
    );
    assert_refused(
        &broken("max_mode = \"auto\"", "max_mode = \"max\""),
        "unknown max_mode",
    );
}

#[test]
fn s9_auto_is_only_for_safe_rules() {
    for tier in ["moderate", "system", "review"] {
        let text = broken("tier = \"safe\"", &format!("tier = \"{tier}\""));
        assert_refused(&text, "(S9)");
    }
}

#[test]
fn the_default_mode_cannot_exceed_the_maximum() {
    let text = broken("max_mode = \"auto\"", "max_mode = \"ask\"")
        .replace("auto_threshold_mb = 500\n", "")
        .replace("default_mode = \"ask\"", "default_mode = \"auto\"");
    assert_refused(&text, "stronger than max_mode");
    let ok = broken("default_mode = \"ask\"", "default_mode = \"off\"");
    assert!(parse_one(&ok).is_ok());
}

#[test]
fn an_auto_threshold_needs_auto_to_be_possible() {
    let text = broken("max_mode = \"auto\"", "max_mode = \"ask\"");
    assert_refused(&text, "auto_threshold_mb");
}

#[test]
fn every_explain_sentence_is_required_and_short() {
    for field in ["what", "effect", "returns"] {
        let line = GOOD.lines().find(|l| l.starts_with(field)).unwrap();
        assert_refused(
            &GOOD.replace(line, ""),
            &format!("explain.{field} is missing"),
        );
        assert_refused(
            &GOOD.replace(line, &format!("{field} = \"   \"")),
            &format!("explain.{field} is missing"),
        );
        let long = format!("{field} = \"{}\"", "x".repeat(MAX_EXPLAIN_CHARS + 1));
        assert_refused(&GOOD.replace(line, &long), "longer than");
        let exact = format!("{field} = \"{}\"", "x".repeat(MAX_EXPLAIN_CHARS));
        assert!(parse_one(&GOOD.replace(line, &exact)).is_ok());
    }
    let no_explain = GOOD.split("[rule.explain]").next().unwrap();
    assert_refused(no_explain, "explain.what is missing");
}

#[test]
fn blank_names_and_groups_are_refused() {
    assert_refused(
        &broken("name = \"Example shader cache\"", "name = \" \""),
        "name is empty",
    );
    assert_refused(
        &broken("group = \"Shader caches\"", "group = \"\""),
        "group is empty",
    );
}

#[test]
fn kinds_are_paths_or_tool_and_nothing_else_yet() {
    assert_refused(
        &broken("kind = \"paths\"", "kind = \"projects\""),
        "not supported yet",
    );
    assert_refused(
        &broken(
            "kind = \"paths\"",
            "kind = \"paths\"\ntool = \"npm-cache-clean\"",
        ),
        "cannot name a tool",
    );
    assert_refused(
        &broken(
            "roots = [\"%LOCALAPPDATA%\\\\Example\\\\Cache\"]",
            "roots = []",
        ),
        "at least one root",
    );
}

#[test]
fn s6_a_tool_rule_names_a_tool_from_the_fixed_list() {
    let base = broken(
        "kind = \"paths\"",
        "kind = \"tool\"\ntool = \"npm-cache-clean\"",
    );
    let catalog = parse_one(&base).unwrap();
    assert_eq!(catalog.rules()[0].kind, Kind::Tool(ToolId::NpmCacheClean));
    assert_refused(
        &base.replace("npm-cache-clean", "powershell"),
        "not on the fixed list",
    );
    assert_refused(
        &broken("kind = \"paths\"", "kind = \"tool\""),
        "must say which tool",
    );
    // A tool rule with no fallback roots is fine (pnpm: never delete the store directly).
    let no_roots = base.replace("roots = [\"%LOCALAPPDATA%\\\\Example\\\\Cache\"]", "");
    assert!(parse_one(&no_roots).is_ok());
}

#[test]
fn roots_start_with_a_known_token_and_stay_plain() {
    let root = "roots = [\"%LOCALAPPDATA%\\\\Example\\\\Cache\"]";
    for (bad, why) in [
        ("C:\\\\Users\\\\x", "token"),
        ("\\\\\\\\server\\\\share", "token"),
        ("%PATH%\\\\x", "unknown token"),
        ("%LOCALAPPDATA%\\\\..\\\\Microsoft", "contains .."),
        ("%LOCALAPPDATA%\\\\Cache\\\\*", "wildcard"),
        ("%LOCALAPPDATA%\\\\a:stream", "colon"),
        ("%LOCALAPPDATA%/Cache", "backslash"),
        ("%LOCALAPPDATA%Cache", "backslash"),
        ("%LOCALAPPDATA%\\\\a%APPDATA%", "%"),
    ] {
        assert_refused(&broken(root, &format!("roots = [\"{bad}\"]")), why);
    }
    assert!(
        parse_one(&broken(
            root,
            "roots = [\"%SYSTEMDRIVE%\\\\NVIDIA\\\\DisplayDriver\", \"%TEMP%\"]"
        ))
        .is_ok()
    );
}

#[test]
fn include_and_exclude_patterns_are_relative_and_confined() {
    let line = "auto_threshold_mb = 500";
    let with =
        |field: &str, pattern: &str| broken(line, &format!("{line}\n{field} = [\"{pattern}\"]"));
    for field in ["include", "exclude"] {
        for (bad, why) in [
            ("../x", "contains .."),
            ("a/../b", "contains .."),
            ("/abs", "absolute"),
            ("C:/x", "colon"),
            ("a\\\\b", "backslash"),
            ("%TEMP%/x", "%"),
            ("", "is empty"),
            ("x:stream", "colon"),
        ] {
            assert_refused(&with(field, bad), why);
        }
        assert!(parse_one(&with(field, "thumbcache_*.db")).is_ok());
        assert!(parse_one(&with(field, "**/*.tmp")).is_ok());
    }
    assert_refused(
        &broken(line, &format!("{line}\ninclude = []")),
        "include is empty",
    );
}

#[test]
fn apps_closed_are_lower_case_program_names() {
    let line = "auto_threshold_mb = 500";
    for bad in [
        "chrome",
        "Chrome.exe",
        "C:\\\\x\\\\chrome.exe",
        "a/b.exe",
        ".exe",
    ] {
        assert_refused(
            &broken(line, &format!("{line}\napps_closed = [\"{bad}\"]")),
            "apps_closed",
        );
    }
    assert!(
        parse_one(&broken(
            line,
            &format!("{line}\napps_closed = [\"chrome.exe\"]")
        ))
        .is_ok()
    );
}

fn moderate(extra: &str) -> String {
    broken("tier = \"safe\"", "tier = \"moderate\"")
        .replace("max_mode = \"auto\"", "max_mode = \"ask\"")
        .replace("auto_threshold_mb = 500\n", extra)
}

#[test]
fn s10_a_moderate_rule_deletes_directly_only_with_a_documented_reason() {
    assert!(parse_one(&moderate("")).is_ok());
    assert_refused(&moderate("quarantine = false\n"), "(S10)");
    assert_refused(
        &moderate("quarantine = false\nquarantine_optout_reason = \"  \"\n"),
        "is empty",
    );
    let ok = parse_one(&moderate("quarantine = false\nquarantine_optout_reason = \"dumps only help diagnose a past crash\"\n")).unwrap();
    let rule = &ok.rules()[0];
    assert!(!rule.quarantine);
    assert_eq!(
        rule.quarantine_optout_reason.as_deref(),
        Some("dumps only help diagnose a past crash")
    );
}

#[test]
fn an_optout_reason_without_an_optout_is_refused() {
    assert_refused(
        &moderate("quarantine_optout_reason = \"because\"\n"),
        "only belongs",
    );
    let safe = broken(
        "auto_threshold_mb = 500",
        "quarantine_optout_reason = \"because\"",
    );
    assert_refused(&safe, "only belongs");
}

#[test]
fn s10_a_review_rule_cannot_opt_out_of_quarantine() {
    let text = broken("tier = \"safe\"", "tier = \"review\"")
        .replace("max_mode = \"auto\"", "max_mode = \"ask\"")
        .replace("auto_threshold_mb = 500", "quarantine = false");
    assert_refused(&text, "a review rule must quarantine");
}

#[test]
fn a_system_rule_needs_admin() {
    let text = broken("tier = \"safe\"", "tier = \"system\"")
        .replace("max_mode = \"auto\"", "max_mode = \"ask\"")
        .replace("auto_threshold_mb = 500", "admin = false");
    assert_refused(&text, "needs admin = true");
}

/// A complete `system` rule, for the tests below.
fn system_rule(extra: &str) -> String {
    format!(
        r#"
[[rule]]
id = "system.component-store"
name = "Component store"
group = "Windows system storage"
tier = "system"
default_mode = "off"
max_mode = "ask"
admin = true
kind = "system"
system = "system.component-store"
enabled = false
verified = false
note = "off until proven"
{extra}
[rule.explain]
what = "Old Windows components."
effect = "They are removed."
returns = "Windows keeps what it needs."
"#
    )
}

#[test]
fn a_complete_system_rule_is_accepted() {
    let catalog = parse_one(&system_rule("")).unwrap();
    let rule = &catalog.rules()[0];
    assert_eq!(rule.kind, Kind::System(lw_core::SystemArea::ComponentStore));
    assert_eq!(rule.roots.len(), 0);
}

#[test]
fn a_file_or_tool_rule_cannot_have_the_system_tier() {
    // The Guard refuses file actions at that tier (S6), so such a rule could never run.
    let text = broken("tier = \"safe\"", "tier = \"system\"")
        .replace("max_mode = \"auto\"", "max_mode = \"ask\"")
        .replace("auto_threshold_mb = 500", "admin = true");
    assert_refused(&text, "only for `system` rules");
}

#[test]
fn a_system_rule_names_a_known_area_that_matches_its_id() {
    assert_refused(
        &system_rule("").replace(
            "system = \"system.component-store\"",
            "system = \"system.bogus\"",
        ),
        "not on the fixed list",
    );
    assert_refused(
        &system_rule("").replace(
            "id = \"system.component-store\"",
            "id = \"system.hibernation\"",
        ),
        "must be its area",
    );
    assert_refused(
        &system_rule("").replace(
            "kind = \"system\"\n",
            "kind = \"system\"\nroots = ['%SYSTEMROOT%']\n",
        ),
        "names no roots or tool",
    );
    assert_refused(
        &system_rule("").replace("system = \"system.component-store\"\n", ""),
        "must say which area",
    );
}

#[test]
fn a_system_rule_must_have_the_system_tier_and_the_right_ceiling() {
    assert_refused(
        &system_rule("").replace("tier = \"system\"", "tier = \"moderate\""),
        "must have tier \"system\"",
    );
    // A report-only area can never be set above off.
    let report = system_rule("").replace("system.component-store", "system.pagefile-report");
    assert_refused(&report, "max_mode = \"off\"");
    assert!(parse_one(&report.replace("max_mode = \"ask\"", "max_mode = \"off\"")).is_ok());
    // An acting area is capped at ask, never auto.
    assert_refused(
        &system_rule("").replace("max_mode = \"ask\"", "max_mode = \"off\""),
        "max_mode = \"ask\"",
    );
}

#[test]
fn an_unverified_system_rule_must_default_to_off() {
    assert_refused(
        &system_rule("").replace("default_mode = \"off\"", "default_mode = \"ask\""),
        "must default to \"off\"",
    );
}

#[test]
fn an_enabled_rule_must_be_verified_with_evidence_or_ship_disabled_with_a_reason() {
    assert_refused(
        &broken("verified = true", "verified = false"),
        "must be verified",
    );
    assert_refused(
        &broken("evidence = \"observed on 25H2\"", "evidence = \" \""),
        "record its evidence",
    );
    let off = broken("verified = true", "verified = false\nenabled = false");
    assert_refused(&off, "must say why");
    let off_with_note = broken(
        "verified = true",
        "verified = false\nenabled = false\nnote = \"path unconfirmed\"",
    );
    let catalog = parse_one(&off_with_note).unwrap();
    assert_eq!(catalog.rules()[0].starting_mode(), Mode::Off);
}

#[test]
fn every_problem_in_a_rule_is_reported_together() {
    let text = broken("tier = \"safe\"", "tier = \"scary\"")
        .replace("verified = true", "verified = false")
        .replace("kind = \"paths\"", "kind = \"zip\"");
    let all = messages(&text);
    assert!(all.len() >= 3, "{all:?}");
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
        user_data_folders: vec![at("C:\\Users\\testuser\\Documents")],
        ..ExtraProtected::default()
    };
    ProtectedList::new(&system, &extra).unwrap()
}

fn tokens() -> Tokens {
    Tokens::new()
        .with("LOCALAPPDATA", "C:\\Users\\testuser\\AppData\\Local")
        .with("USERPROFILE", "C:\\Users\\testuser")
        .with("SYSTEMROOT", "C:\\Windows")
}

#[test]
fn s2_a_root_in_a_normal_cache_folder_passes_the_protected_check() {
    let catalog = parse_one(GOOD).unwrap();
    assert_eq!(
        catalog.check_roots(&tokens(), &protected()),
        Vec::<Problem>::new()
    );
}

#[test]
fn s2_a_root_inside_a_protected_place_is_a_problem() {
    for root in [
        "%SYSTEMROOT%\\\\System32",
        "%USERPROFILE%\\\\Documents",
        "%LOCALAPPDATA%\\\\Packages",
        "%USERPROFILE%\\\\.ssh",
    ] {
        let text = broken("%LOCALAPPDATA%\\\\Example\\\\Cache", root);
        let catalog = parse_one(&text).unwrap();
        let problems = catalog.check_roots(&tokens(), &protected());
        assert_eq!(problems.len(), 1, "{root}: {problems:?}");
        assert!(
            problems[0].message.contains("protected place"),
            "{problems:?}"
        );
    }
}

#[test]
fn a_carve_out_is_open_only_to_the_rule_it_names() {
    let text = broken("shader.example", "windows.temp")
        .replace("%LOCALAPPDATA%\\\\Example\\\\Cache", "%SYSTEMROOT%\\\\Temp");
    let catalog = parse_one(&text).unwrap();
    assert_eq!(
        catalog.check_roots(&tokens(), &protected()),
        Vec::<Problem>::new()
    );
    let other = broken("%LOCALAPPDATA%\\\\Example\\\\Cache", "%SYSTEMROOT%\\\\Temp");
    let catalog = parse_one(&other).unwrap();
    assert_eq!(catalog.check_roots(&tokens(), &protected()).len(), 1);
}

#[test]
fn a_token_with_no_folder_is_a_problem_not_a_skip() {
    let catalog = parse_one(GOOD).unwrap();
    let problems = catalog.check_roots(&Tokens::new(), &protected());
    assert_eq!(problems.len(), 1);
    assert!(problems[0].message.contains("no folder was supplied"));
}

#[test]
fn a_root_that_cannot_be_resolved_is_a_problem() {
    let catalog = parse_one(GOOD).unwrap();
    let odd = Tokens::new().with("LOCALAPPDATA", "not a path");
    let problems = catalog.check_roots(&odd, &protected());
    assert_eq!(problems.len(), 1);
    assert!(problems[0].message.contains("cannot be resolved"));
}

#[test]
fn problems_read_as_one_line() {
    let p = Problem {
        source: "a.toml".into(),
        rule: None,
        message: "bad".into(),
    };
    assert_eq!(p.to_string(), "a.toml: bad");
}
