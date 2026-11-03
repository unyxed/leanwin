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

// ---- changing and writing settings (M3) ----

#[test]
fn a_changed_mode_round_trips_through_the_file_text() {
    let catalog = catalog();
    let settings = Settings::defaults()
        .with_mode(rule(&catalog, "t.safe"), Mode::Auto)
        .unwrap()
        .with_mode(rule(&catalog, "t.ask"), Mode::Off)
        .unwrap()
        .with_quarantine_days(21)
        .unwrap();
    let text = settings.to_toml().unwrap();
    assert_eq!(Settings::parse(&text), settings, "{text}");
    assert_eq!(
        Settings::parse(&text)
            .effective(rule(&catalog, "t.safe"))
            .mode,
        Mode::Auto
    );
    assert_eq!(Settings::parse(&text).quarantine_days(), 21);
}

#[test]
fn s9_the_writer_refuses_auto_for_a_rule_that_cannot_be_auto() {
    let catalog = catalog();
    let refused = Settings::defaults().with_mode(rule(&catalog, "t.ask"), Mode::Auto);
    assert!(matches!(refused, Err(ChangeError::ModeNotAllowed { .. })));
    // Nothing about the refused change can reach a file.
    assert!(!Settings::defaults().to_toml().unwrap().contains("auto"));
}

#[test]
fn a_disabled_rule_cannot_be_switched_on() {
    let catalog = catalog();
    let refused = Settings::defaults().with_mode(rule(&catalog, "t.off"), Mode::Ask);
    assert!(matches!(refused, Err(ChangeError::RuleDisabled(_))));
}

#[test]
fn allowed_modes_follow_the_catalog_limits() {
    let catalog = catalog();
    assert_eq!(
        allowed_modes(rule(&catalog, "t.safe")),
        vec![Mode::Off, Mode::Ask, Mode::Auto]
    );
    assert_eq!(
        allowed_modes(rule(&catalog, "t.ask")),
        vec![Mode::Off, Mode::Ask]
    );
    assert_eq!(allowed_modes(rule(&catalog, "t.off")), vec![Mode::Off]);
}

#[test]
fn the_keep_time_is_checked_when_it_is_set() {
    for days in [0, 91, 1000] {
        assert!(matches!(
            Settings::defaults().with_quarantine_days(days),
            Err(ChangeError::DaysOutOfRange)
        ));
    }
    assert_eq!(
        Settings::defaults()
            .with_quarantine_days(90)
            .unwrap()
            .quarantine_days(),
        90
    );
}

#[test]
fn s7_a_damaged_file_is_never_overwritten_by_a_change() {
    let catalog = catalog();
    for text in [
        "this is not toml [",
        "version = 2\n",
        "version = 1\nsurprise = 1\n",
    ] {
        let broken = Settings::parse(text);
        assert!(matches!(
            broken.with_mode(rule(&catalog, "t.safe"), Mode::Ask),
            Err(ChangeError::Blocked(_))
        ));
        assert!(matches!(broken.to_toml(), Err(ChangeError::Blocked(_))));
        assert!(matches!(
            broken.with_quarantine_days(7),
            Err(ChangeError::Blocked(_))
        ));
        assert!(matches!(
            broken.with_exclusion(r"D:\Games"),
            Err(ChangeError::Blocked(_))
        ));
    }
}

#[test]
fn s7_a_rule_with_an_unreadable_mode_blocks_saving_instead_of_being_dropped() {
    // Dropping `mode = "Yes"` on save would put the rule back to its default, which may be
    // stronger than "off", so the writer refuses until the owner fixes the file.
    let settings = Settings::parse("version = 1\n[rules.\"t.safe\"]\nmode = \"Yes\"\n");
    assert!(settings.save_blocker().is_some());
    assert!(matches!(settings.to_toml(), Err(ChangeError::Blocked(_))));
}

#[test]
fn exclusions_round_trip_and_duplicates_are_ignored() {
    let settings = Settings::defaults()
        .with_exclusion(r"D:\Games")
        .unwrap()
        .with_exclusion(r"d:\games")
        .unwrap()
        .with_exclusion(r"E:\Work\it's here")
        .unwrap();
    assert_eq!(settings.exclusions(), [r"D:\Games", r"E:\Work\it's here"]);
    let text = settings.to_toml().unwrap();
    assert_eq!(Settings::parse(&text).exclusions(), settings.exclusions());
}

#[test]
fn bad_exclusions_are_refused() {
    for path in [
        "",
        "   ",
        "Games",
        r"\\server\share",
        "D:Games",
        r"D:\a:stream",
        r"D:\a*",
        "D:\\a\u{0}b",
        r"\\?\GLOBALROOT\x",
    ] {
        assert!(
            matches!(
                Settings::defaults().with_exclusion(path),
                Err(ChangeError::BadExclusion(_))
            ),
            "{path:?}"
        );
    }
}

#[test]
fn a_file_with_a_threshold_but_no_mode_keeps_the_threshold_on_save() {
    let catalog = catalog();
    let settings = Settings::parse("version = 1\n[rules.\"t.safe\"]\nauto_threshold_mb = 100\n");
    let text = settings.to_toml().unwrap();
    assert_eq!(
        Settings::parse(&text).auto_threshold_mb(rule(&catalog, "t.safe")),
        Some(100)
    );
}

#[test]
fn a_remembered_folder_round_trips_and_a_repeat_is_ignored() {
    let settings = Settings::defaults()
        .with_remembered(r"C:\Users\testuser\AppData\Local\App\Cache")
        .unwrap()
        .with_remembered(r"c:\users\testuser\appdata\local\app\cache")
        .unwrap();
    assert_eq!(settings.remembered().len(), 1);
    let text = settings.to_toml().unwrap();
    assert_eq!(Settings::parse(&text), settings, "{text}");
    let forgotten = settings
        .without_remembered(r"C:\USERS\TESTUSER\APPDATA\LOCAL\APP\CACHE")
        .unwrap();
    assert_eq!(forgotten.remembered().len(), 0);
}

#[test]
fn remembering_follows_the_same_safety_rules_as_other_changes() {
    assert!(matches!(
        Settings::defaults().with_remembered("Cache"),
        Err(ChangeError::BadExclusion(_))
    ));
    let broken = Settings::parse("not toml [");
    assert!(matches!(
        broken.with_remembered(r"D:\Cache"),
        Err(ChangeError::Blocked(_))
    ));
    assert!(matches!(
        broken.without_remembered(r"D:\Cache"),
        Err(ChangeError::Blocked(_))
    ));
}

// ---- the opt-in for cleanups that are not yet verified on a real PC (decision D22) ----

const SYSTEM_RULES: &str = r#"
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
evidence = "test"
note = "not run on a real PC yet"
[rule.explain]
what = "x"
effect = "x"
returns = "x"

[[rule]]
id = "system.windows-old"
name = "Windows.old"
group = "Windows system storage"
tier = "system"
default_mode = "off"
max_mode = "off"
admin = true
kind = "system"
system = "system.windows-old"
enabled = false
verified = false
evidence = "test"
note = "report only"
[rule.explain]
what = "x"
effect = "x"
returns = "x"
"#;

fn with_system() -> Catalog {
    Catalog::parse(&[("t.toml", RULES), ("s.toml", SYSTEM_RULES)]).unwrap()
}

#[test]
fn an_unverified_system_cleanup_is_off_until_the_owner_opts_in() {
    let catalog = with_system();
    let store = rule(&catalog, "system.component-store");
    assert_eq!(Settings::defaults().effective(store).mode, Mode::Off);
    assert!(!Settings::defaults().is_opted_in(store));

    let on = Settings::defaults()
        .with_unverified_optin(store, true)
        .unwrap();
    assert!(on.is_opted_in(store));
    assert_eq!(on.effective(store).mode, Mode::Ask);
    assert_eq!(on.effective(store).problem, None);

    // It survives the file: written, read back, still on, and still only "ask".
    let text = on.to_toml().unwrap();
    assert!(text.contains("accept_unverified = true"), "{text}");
    let back = Settings::parse(&text);
    assert_eq!(back, on);
    assert_eq!(back.effective(store).mode, Mode::Ask);
}

#[test]
fn opting_out_turns_it_off_again_and_leaves_no_flag() {
    let catalog = with_system();
    let store = rule(&catalog, "system.component-store");
    let on = Settings::defaults()
        .with_unverified_optin(store, true)
        .unwrap();
    let off = on.with_unverified_optin(store, false).unwrap();
    assert!(!off.is_opted_in(store));
    assert_eq!(off.effective(store).mode, Mode::Off);
    assert!(!off.to_toml().unwrap().contains("accept_unverified"));
}

#[test]
fn the_flag_alone_is_needed_a_mode_in_the_file_is_not_enough() {
    let catalog = with_system();
    let store = rule(&catalog, "system.component-store");
    let text = "version = 1\n[rules.\"system.component-store\"]\nmode = \"ask\"\n";
    assert_eq!(Settings::parse(text).effective(store).mode, Mode::Off);
}

#[test]
fn only_unverified_system_cleanups_that_may_act_can_be_opted_in() {
    let catalog = with_system();
    for id in ["t.off", "t.safe", "t.ask", "system.windows-old"] {
        let refused = Settings::defaults().with_unverified_optin(rule(&catalog, id), true);
        assert!(
            matches!(refused, Err(ChangeError::OptInNotAvailable(_))),
            "{id}: {refused:?}"
        );
    }
    // The same flag written by hand into the file changes nothing, and `doctor` says so.
    for id in ["t.off", "t.safe", "system.windows-old"] {
        let text =
            format!("version = 1\n[rules.\"{id}\"]\naccept_unverified = true\nmode = \"ask\"\n");
        let settings = Settings::parse(&text);
        assert!(!settings.is_opted_in(rule(&catalog, id)), "{id}");
        if id != "t.safe" {
            assert_eq!(
                settings.effective(rule(&catalog, id)).mode,
                Mode::Off,
                "{id}"
            );
        }
        assert!(
            settings
                .problems(&catalog)
                .iter()
                .any(|p| p.contains(&rule(&catalog, id).name) && p.contains("ignored")),
            "{id}: {:?}",
            settings.problems(&catalog)
        );
    }
}

#[test]
fn a_damaged_file_blocks_the_opt_in() {
    let catalog = with_system();
    let store = rule(&catalog, "system.component-store");
    let broken = Settings::parse("this is not toml [");
    assert!(matches!(
        broken.with_unverified_optin(store, true),
        Err(ChangeError::Blocked(_))
    ));
    assert_eq!(broken.effective(store).mode, Mode::Off);
}

#[test]
fn the_opt_in_never_allows_auto_and_a_hand_edited_auto_stays_off() {
    let catalog = with_system();
    let store = rule(&catalog, "system.component-store");
    let text = "version = 1\n[rules.\"system.component-store\"]\naccept_unverified = true\nmode = \"auto\"\n";
    let settings = Settings::parse(text);
    assert_eq!(settings.effective(store).mode, Mode::Off);
    assert!(settings.effective(store).problem.is_some());
}

#[test]
fn a_bad_flag_value_fails_the_whole_file_closed() {
    let text = "version = 1\n[rules.\"system.component-store\"]\naccept_unverified = \"yes\"\n";
    assert!(Settings::parse(text).file_problem().is_some());
}

#[test]
fn the_refusal_has_a_plain_message() {
    let e = ChangeError::OptInNotAvailable("Windows.old".to_string());
    assert!(e.to_string().contains("Windows.old"));
}

// ---- the same opt-in for administrator file rules (M5 completion, decision D23) ----

const ADMIN_FILE_RULES: &str = r#"
[[rule]]
id = "windows.temp-test"
name = "Windows temp"
group = "Temporary files"
tier = "safe"
default_mode = "ask"
max_mode = "auto"
admin = true
kind = "paths"
roots = ['%SYSTEMROOT%\Temp']
include = ["**/*"]
enabled = false
verified = false
evidence = "test"
note = "not run on a real PC yet"
[rule.explain]
what = "x"
effect = "x"
returns = "x"

[[rule]]
id = "windows.report-only-test"
name = "Report only files"
group = "Temporary files"
tier = "safe"
default_mode = "off"
max_mode = "off"
admin = true
kind = "paths"
roots = ['%SYSTEMROOT%\Temp']
include = ["**/*"]
enabled = false
verified = false
evidence = "test"
note = "report only"
[rule.explain]
what = "x"
effect = "x"
returns = "x"
"#;

#[test]
fn an_unverified_administrator_file_rule_can_be_opted_in_and_then_only_asks() {
    let catalog = Catalog::parse(&[("a.toml", ADMIN_FILE_RULES), ("t.toml", RULES)]).unwrap();
    let temp = rule(&catalog, "windows.temp-test");
    assert_eq!(Settings::defaults().effective(temp).mode, Mode::Off);
    let on = Settings::defaults()
        .with_unverified_optin(temp, true)
        .unwrap();
    assert!(on.is_opted_in(temp));
    // Never Auto, even though the rule's own maximum allows it (S9, and it is unverified).
    assert_eq!(on.effective(temp).mode, Mode::Ask);
    // A file rule that may not act at all, or one that is not for administrators, cannot.
    let report_only = rule(&catalog, "windows.report-only-test");
    assert!(matches!(
        Settings::defaults().with_unverified_optin(report_only, true),
        Err(ChangeError::OptInNotAvailable(_))
    ));
    assert!(matches!(
        Settings::defaults().with_unverified_optin(rule(&catalog, "t.off"), true),
        Err(ChangeError::OptInNotAvailable(_))
    ));
}
