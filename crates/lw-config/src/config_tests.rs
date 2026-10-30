use super::*;
use lw_catalog::Catalog;
use lw_core::RuleId;

const RULES: &str = r#"
[[rule]]
id = "t.safe"
name = "Safe auto"
group = "T"
tier = "safe"
default_mode = "ask"
max_mode = "auto"
kind = "paths"
roots = ['%LOCALAPPDATA%\a']
auto_threshold_mb = 500
evidence = "test"
verified = true
[rule.explain]
what = "x"
effect = "x"
returns = "x"

[[rule]]
id = "t.ask"
name = "Moderate"
group = "T"
tier = "moderate"
default_mode = "ask"
max_mode = "ask"
kind = "paths"
roots = ['%LOCALAPPDATA%\b']
evidence = "test"
verified = true
[rule.explain]
what = "x"
effect = "x"
returns = "x"

[[rule]]
id = "t.off"
name = "Disabled"
group = "T"
tier = "safe"
default_mode = "ask"
max_mode = "ask"
kind = "paths"
roots = ['%LOCALAPPDATA%\c']
enabled = false
note = "not checked"
[rule.explain]
what = "x"
effect = "x"
returns = "x"
"#;

fn catalog() -> Catalog {
    Catalog::parse(&[("t.toml", RULES)]).unwrap()
}

fn rule<'a>(catalog: &'a Catalog, id: &str) -> &'a lw_catalog::Rule {
    catalog.get(&RuleId::new(id)).unwrap()
}

#[test]
fn without_a_file_the_catalog_defaults_apply() {
    let settings = Settings::defaults();
    let catalog = catalog();
    assert_eq!(settings.quarantine_days(), DEFAULT_QUARANTINE_DAYS);
    let safe = settings.effective(rule(&catalog, "t.safe"));
    assert_eq!((safe.mode, safe.problem), (Mode::Ask, None));
    assert_eq!(settings.effective(rule(&catalog, "t.off")).mode, Mode::Off);
    assert_eq!(settings.problems(&catalog), Vec::<String>::new());
    assert_eq!(
        settings.auto_threshold_mb(rule(&catalog, "t.safe")),
        Some(500)
    );
}

#[test]
fn a_missing_file_means_defaults_and_an_empty_file_does_too() {
    let root = lw_testkit::TestRoot::new().unwrap();
    assert_eq!(
        Settings::load(&root.join("nope.toml").unwrap()),
        Settings::defaults()
    );
    let empty = root.write("empty.toml", b"").unwrap();
    assert_eq!(Settings::load(&empty), Settings::defaults());
}

#[test]
fn a_file_sets_modes_thresholds_and_the_keep_time() {
    let catalog = catalog();
    let settings = Settings::parse(
        r#"
version = 1
quarantine_days = 30

[rules."t.safe"]
mode = "auto"
auto_threshold_mb = 100

[rules."t.ask"]
mode = "off"
"#,
    );
    assert_eq!(settings.quarantine_days(), 30);
    assert_eq!(
        settings.effective(rule(&catalog, "t.safe")).mode,
        Mode::Auto
    );
    assert_eq!(
        settings.auto_threshold_mb(rule(&catalog, "t.safe")),
        Some(100)
    );
    assert_eq!(settings.effective(rule(&catalog, "t.ask")).mode, Mode::Off);
    assert_eq!(settings.problems(&catalog), Vec::<String>::new());
}

#[test]
fn s9_auto_is_refused_for_a_rule_that_cannot_be_auto() {
    let catalog = catalog();
    let settings = Settings::parse("version = 1\n[rules.\"t.ask\"]\nmode = \"auto\"\n");
    let effective = settings.effective(rule(&catalog, "t.ask"));
    assert_eq!(
        effective.mode,
        Mode::Off,
        "an impossible choice fails closed"
    );
    assert!(effective.problem.unwrap().contains("at most"));
    assert_eq!(settings.problems(&catalog).len(), 1);
}

#[test]
fn a_disabled_rule_stays_off_whatever_the_file_says() {
    let catalog = catalog();
    let settings = Settings::parse("version = 1\n[rules.\"t.off\"]\nmode = \"ask\"\n");
    assert_eq!(settings.effective(rule(&catalog, "t.off")).mode, Mode::Off);
}

#[test]
fn an_unknown_rule_or_a_bad_mode_is_a_problem_and_never_silently_ignored() {
    let catalog = catalog();
    let settings = Settings::parse(
        "version = 1\n[rules.\"t.nope\"]\nmode = \"ask\"\n[rules.\"t.safe\"]\nmode = \"Yes\"\n",
    );
    let problems = settings.problems(&catalog);
    assert!(
        problems.iter().any(|p| p.contains("t.nope")),
        "{problems:?}"
    );
    assert!(problems.iter().any(|p| p.contains("`Yes`")), "{problems:?}");
    assert_eq!(settings.effective(rule(&catalog, "t.safe")).mode, Mode::Off);
}

#[test]
fn a_keep_time_outside_1_to_90_days_is_a_problem_and_the_default_is_used() {
    let catalog = catalog();
    for text in [
        "version = 1\nquarantine_days = 0\n",
        "version = 1\nquarantine_days = 91\n",
    ] {
        let settings = Settings::parse(text);
        assert_eq!(settings.quarantine_days(), DEFAULT_QUARANTINE_DAYS);
        assert_eq!(settings.problems(&catalog).len(), 1, "{text}");
    }
    assert_eq!(
        Settings::parse("version = 1\nquarantine_days = 90\n").quarantine_days(),
        90
    );
    assert_eq!(
        Settings::parse("version = 1\nquarantine_days = 1\n").quarantine_days(),
        1
    );
}

#[test]
fn s7_a_broken_file_turns_every_rule_off_until_it_is_fixed() {
    let catalog = catalog();
    for text in [
        "this is not toml [",
        "version = 2\n",
        "quarantine_days = 7\n",
        "version = 1\nsurprise = true\n",
        "version = 1\n[rules.\"t.safe\"]\nmoed = \"ask\"\n",
    ] {
        let settings = Settings::parse(text);
        assert!(settings.file_problem().is_some(), "{text}");
        let effective = settings.effective(rule(&catalog, "t.safe"));
        assert_eq!(effective.mode, Mode::Off, "{text}");
        assert!(effective.problem.is_some());
        assert_ne!(settings.problems(&catalog), Vec::<String>::new());
    }
}

#[test]
fn an_unreadable_file_also_fails_closed() {
    let root = lw_testkit::TestRoot::new().unwrap();
    // A folder where the file should be cannot be read as text.
    let folder = root.mkdir("config.toml").unwrap();
    let settings = Settings::load(&folder);
    assert!(settings.file_problem().is_some());
}

#[test]
fn a_zero_threshold_is_accepted_and_means_always() {
    let catalog = catalog();
    let settings = Settings::parse("version = 1\n[rules.\"t.safe\"]\nauto_threshold_mb = 0\n");
    assert_eq!(
        settings.auto_threshold_mb(rule(&catalog, "t.safe")),
        Some(0)
    );
    assert_eq!(settings.effective(rule(&catalog, "t.safe")).mode, Mode::Ask);
}
