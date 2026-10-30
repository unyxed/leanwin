use super::*;
use crate::clean::run;
use crate::test_support::{pick, plan_for, runtime_for, setup};

#[test]
fn a_debug_build_says_it_is_confined_to_test_folders() {
    let check = build_check();
    assert_eq!(check.id, "build");
    if cfg!(debug_assertions) && Confinement::detect_sandbox().is_none() {
        assert_eq!(check.level, Level::Note);
        assert!(check.detail.contains("Test build"));
    }
}

#[test]
fn the_admin_check_answers_either_way_without_failing() {
    let check = admin_check();
    assert_ne!(check.level, Level::Problem, "{}", check.detail);
}

#[test]
fn the_rule_check_is_ok_for_a_normal_catalog_and_a_problem_for_a_protected_root() {
    let (_root, catalog, env) = setup();
    assert_eq!(catalog_check(&catalog, &env).level, Level::Ok);

    let aims_at_windows = crate::test_support::rule("sys.bad", "safe", "")
        .replace("%LOCALAPPDATA%\\sys.bad", "%SYSTEMROOT%\\System32");
    let bad = Catalog::parse(&[("x.toml", &aims_at_windows)]).unwrap();
    let mut env = env;
    env.tokens = env.tokens.clone().with("SYSTEMROOT", "C:\\Windows");
    assert_eq!(catalog_check(&bad, &env).level, Level::Problem);
}

#[test]
fn the_settings_check_is_ok_for_defaults_and_a_problem_for_a_damaged_file() {
    let (_root, catalog, mut env) = setup();
    let ok = settings_check(&catalog, &env);
    assert_eq!(ok.level, Level::Ok);
    assert!(ok.detail.contains("7 days"));
    env.settings = lw_config::Settings::parse("version = 1\nquarantine_days = 30\n");
    assert!(settings_check(&catalog, &env).detail.contains("30 days"));
    env.settings = lw_config::Settings::parse("not toml [");
    assert_eq!(settings_check(&catalog, &env).level, Level::Problem);
    env.settings =
        lw_config::Settings::parse("version = 1\n[rules.\"mod.keep\"]\nmode = \"auto\"\n");
    let bad = settings_check(&catalog, &env);
    assert_eq!(bad.level, Level::Problem);
    assert!(bad.detail.contains("at most"));
}

#[test]
fn the_history_check_counts_sessions_and_flags_damage_and_interruptions() {
    let (root, catalog, env) = setup();
    let dir = root.path().join("journal");
    assert_eq!(history_check(&dir).level, Level::Ok, "no history is fine");

    root.write("safe.one/a.tmp", b"a").unwrap();
    let plan = plan_for(&env, &catalog, &pick(&["safe.one"]));
    run(&plan, &runtime_for(&root, &env, "s1")).unwrap();
    let ok = history_check(&dir);
    assert_eq!(ok.level, Level::Ok);
    assert!(ok.detail.starts_with("1 past session"));

    root.write(
        "journal/crashed.jsonl",
        b"{\"v\":1,\"seq\":1,\"t\":\"intent\",\"d\":{}}\n",
    )
    .unwrap();
    assert_eq!(history_check(&dir).level, Level::Note);

    root.write("journal/bad.jsonl", b"{\"seq\":1}\nnot json\n{\"seq\":3}\n")
        .unwrap();
    assert_eq!(history_check(&dir).level, Level::Problem);
}

#[test]
fn the_undo_check_reports_what_is_waiting() {
    let (root, catalog, env) = setup();
    let runtime = runtime_for(&root, &env, "s1");
    assert_eq!(undo_check(&runtime.quarantine).level, Level::Ok);
    root.write("mod.keep/a.bin", b"aaaa").unwrap();
    let plan = plan_for(&env, &catalog, &pick(&["mod.keep"]));
    run(&plan, &runtime).unwrap();
    let waiting = undo_check(&runtime.quarantine);
    assert_eq!(waiting.level, Level::Note);
    assert!(waiting.detail.contains("1 item(s)"), "{}", waiting.detail);
}

#[test]
fn the_full_report_on_this_pc_has_every_section_and_serializes() {
    let report = doctor();
    let ids: Vec<&str> = report.checks.iter().map(|c| c.id).collect();
    for wanted in [
        "build",
        "admin",
        "rules",
        "settings",
        "history",
        "undo_store",
    ] {
        assert!(ids.contains(&wanted), "missing {wanted}: {ids:?}");
    }
    assert!(report.healthy(), "{report:?}");
    let json = serde_json::to_value(&report).unwrap();
    assert!(json["checks"].is_array());
}
