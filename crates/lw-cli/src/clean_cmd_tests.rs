use super::*;

fn run_result(deleted: u64) -> RuleResult {
    RuleResult {
        id: "a.one".into(),
        name: "Temp files".into(),
        deleted,
        ..RuleResult::default()
    }
}

#[test]
fn choosing_nothing_is_an_error_with_a_helpful_message() {
    let err = run_command(&Options::default()).unwrap_err();
    assert!(err.contains("--rule"), "{err}");
}

#[test]
fn an_unknown_rule_is_a_plain_error() {
    let options = Options {
        rules: vec!["nope.nope".into()],
        ..Options::default()
    };
    assert!(run_command(&options).unwrap_err().contains("nope.nope"));
}

#[test]
fn a_dry_run_on_this_pc_says_nothing_was_changed_and_is_valid_json() {
    let options = Options {
        rules: vec!["user.temp".into()],
        json: true,
        ..Options::default()
    };
    let output = run_command(&options).unwrap();
    let value: serde_json::Value = serde_json::from_str(&output.text).unwrap();
    assert_eq!(value["schema"], 1);
    assert_eq!(value["dry_run"], true);
    assert!(value["plan"]["rules"].is_array());
    assert!(output.code == 0 || output.code == 2);

    let text = run_command(&Options {
        json: false,
        ..options
    })
    .unwrap()
    .text;
    assert!(text.starts_with(strings::DRY_RUN_HEADER), "{text}");
}

#[test]
fn the_dry_run_table_lists_rules_left_out_and_the_total() {
    let selection = Selection {
        rules: vec!["shader.amd".into()],
        ..Selection::default()
    };
    let (plan, _env) = plan_this_pc(&selection).unwrap();
    let text = render_plan(&plan);
    assert!(text.contains(strings::LEFT_OUT), "{text}");
    assert!(text.contains(strings::TOTAL_LABEL));
    assert!(
        !text.contains(strings::DRY_RUN_FOOTER),
        "nothing to do, no footer"
    );
}

#[test]
fn the_report_uses_plain_words_for_every_kind_of_leftover() {
    let mut result = run_result(5);
    result.skipped.insert("in_use".into(), 2);
    result.refused.insert("changed_since_scan".into(), 1);
    result.failed.insert("DeleteFile:0x00000005".into(), 1);
    result.quarantined = 3;
    let report = RunReport {
        session: "20261030T153012Z-9".into(),
        rules: vec![result],
        freed_bytes: 5 * 1024 * 1024,
        quarantined_bytes: 1024 * 1024,
        cancelled: false,
    };
    let text = render_report(&report);
    assert!(text.starts_with(strings::RUN_HEADER));
    assert!(text.contains("5 removed"));
    assert!(text.contains("3 moved to the undo store"));
    assert!(text.contains("2 left alone (in use by a program)"));
    assert!(text.contains("1 kept safe by LeanWin (changed since the scan)"));
    assert!(text.contains("1 failed (DeleteFile:0x00000005)"));
    assert!(text.contains("Space freed: 5.0 MiB"));
    assert!(
        text.contains("20261030T153012Z-9"),
        "the undo hint names the session"
    );
}

#[test]
fn a_report_with_nothing_held_leaves_out_the_undo_line() {
    let report = RunReport {
        session: "s".into(),
        rules: vec![run_result(0)],
        freed_bytes: 0,
        quarantined_bytes: 0,
        cancelled: false,
    };
    let text = render_report(&report);
    assert!(text.contains(strings::NOTHING_TO_CLEAN));
    assert!(!text.contains(strings::HELD_LABEL));
}

#[test]
fn every_reason_code_has_words_and_unknown_codes_pass_through() {
    for code in [
        "in_use",
        "app_running",
        "gone",
        "not_empty",
        "changed_since_scan",
        "too_new",
        "outside_confinement",
    ] {
        assert_ne!(reason_words(code), code);
    }
    assert_eq!(reason_words("something_else"), "something_else");
}
