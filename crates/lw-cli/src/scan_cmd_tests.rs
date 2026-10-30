use super::*;
use lw_engine::SkipReport;

fn line(id: &str, name: &str, status: Status) -> RuleReport {
    RuleReport {
        id: id.into(),
        name: name.into(),
        tier: "safe",
        mode: "ask",
        admin: false,
        status,
    }
}

fn scanned(files: u64, bytes: u64, skipped: SkipReport) -> Status {
    Status::Scanned {
        files,
        folders: 0,
        bytes,
        skipped,
    }
}

fn sample() -> ScanReport {
    ScanReport {
        rules: vec![
            line(
                "a.one",
                "Temp files",
                scanned(3, 5 * 1024 * 1024, SkipReport::default()),
            ),
            line(
                "b.two",
                "AMD cache",
                scanned(
                    0,
                    0,
                    SkipReport {
                        roots_missing: 4,
                        ..SkipReport::default()
                    },
                ),
            ),
            line(
                "c.three",
                "Empty cache",
                scanned(0, 0, SkipReport::default()),
            ),
            line(
                "d.four",
                "Switched off rule",
                Status::Disabled {
                    note: "unverified".into(),
                },
            ),
            line(
                "e.five",
                "Broken rule",
                Status::Unavailable {
                    reason: "no folder".into(),
                },
            ),
        ],
        total_bytes: 5 * 1024 * 1024,
    }
}

#[test]
fn the_table_says_nothing_was_changed_and_shows_sizes() {
    let text = render(&sample());
    assert!(text.starts_with(strings::SCAN_HEADER), "{text}");
    assert!(text.contains("Temp files"));
    assert!(text.contains("5.0 MiB"));
    assert!(text.contains("3 files"));
    assert!(text.contains(&format!("{}: 5.0 MiB", strings::TOTAL_LABEL)));
}

#[test]
fn rules_with_nothing_to_show_say_why_in_plain_words() {
    let text = render(&sample());
    assert!(text.contains(strings::NOT_ON_THIS_PC));
    assert!(text.contains(strings::NOTHING_TO_CLEAN));
}

#[test]
fn switched_off_and_unavailable_rules_get_their_own_sections() {
    let text = render(&sample());
    assert!(text.contains("Switched off:\n  Switched off rule: unverified"));
    assert!(text.contains("Could not be checked:\n  Broken rule: no folder"));
}

#[test]
fn sections_are_left_out_when_empty() {
    let report = ScanReport {
        rules: vec![line(
            "a.one",
            "Temp files",
            scanned(1, 10, SkipReport::default()),
        )],
        total_bytes: 10,
    };
    let text = render(&report);
    assert!(!text.contains(strings::SWITCHED_OFF));
    assert!(!text.contains(strings::COULD_NOT_CHECK));
}

#[test]
fn an_unknown_rule_is_an_error_message_not_a_crash() {
    let err = run(false, Some("nope.nope".into())).unwrap_err();
    assert!(err.contains("nope.nope"), "{err}");
}

#[test]
fn json_output_parses_and_lists_every_rule() {
    let text = run(true, None).unwrap();
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert!(value["rules"].as_array().unwrap().len() >= 7);
    assert!(value["total_bytes"].is_u64());
}
