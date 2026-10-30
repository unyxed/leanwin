use super::*;

fn session(id: &str) -> SessionSummary {
    SessionSummary {
        id: id.into(),
        ..SessionSummary::default()
    }
}

fn waiting(session: &str, n: u64, size: u64) -> WaitingItem {
    WaitingItem {
        session: session.into(),
        n,
        original: "C:\\Users\\testuser\\x.bin".into(),
        size,
        rule: "r.x".into(),
        at: 0,
    }
}

#[test]
fn an_empty_history_says_so() {
    assert!(render_history(&[], &[]).contains(strings::NO_HISTORY));
}

#[test]
fn each_session_is_one_plain_line() {
    let busy = SessionSummary {
        deleted: 3,
        bytes_deleted: 5 * 1024 * 1024,
        quarantined: 2,
        restored: 1,
        purged: 4,
        skipped: 1,
        refused: 1,
        failed: 1,
        unfinished: 1,
        ..session("20261030T153012Z-9")
    };
    let text = render_history(&[busy, session("quiet")], &[]);
    assert!(text.starts_with(strings::HISTORY_HEADER));
    assert!(text.contains("20261030T153012Z-9  3 removed (5.0 MiB), 2 moved to the undo store"));
    assert!(text.contains("1 restored, 4 emptied from the undo store"));
    assert!(text.contains("3 left alone or failed, 1 interrupted"));
    assert!(text.contains(&format!("quiet  {}", strings::NOTHING_HAPPENED)));
}

#[test]
fn a_damaged_record_is_flagged_instead_of_hidden() {
    let bad = SessionSummary {
        problem: Some("line 2 is corrupt".into()),
        ..session("bad")
    };
    assert!(render_history(&[bad], &[]).contains("damaged record (line 2 is corrupt)"));
}

#[test]
fn the_undo_store_is_summed_and_each_session_gets_an_undo_hint() {
    let items = [
        waiting("s1", 1, 1024),
        waiting("s1", 2, 1024),
        waiting("s2", 1, 0),
    ];
    let text = render_history(&[], &items);
    assert!(text.contains(&format!("{}: 3 items, 2.0 KiB", strings::HELD_LABEL)));
    assert!(text.contains(&format!("{} s1", strings::UNDO_HINT)));
    assert!(text.contains(&format!("{} s2", strings::UNDO_HINT)));
}

#[test]
fn history_on_this_pc_is_read_only_and_valid_json() {
    let output = history_command(true).unwrap();
    let value: serde_json::Value = serde_json::from_str(&output.text).unwrap();
    assert!(value["sessions"].is_array());
    assert!(value["waiting_in_undo_store"].is_array());
    assert!(history_command(false).is_ok());
}

#[test]
fn restoring_a_session_that_does_not_exist_is_a_plain_error() {
    let err = restore_command("no-such-session-0000", &[], false).unwrap_err();
    assert!(err.contains("no-such-session-0000"), "{err}");
}

#[test]
fn purge_needs_a_choice_and_never_assumes_one() {
    for options in [
        PurgeOptions::default(),
        PurgeOptions {
            expired: true,
            all: true,
            ..PurgeOptions::default()
        },
    ] {
        assert_eq!(purge_command(options).unwrap_err(), strings::PURGE_CHOOSE);
    }
}

#[test]
fn purging_everything_without_yes_is_a_dry_run() {
    let options = PurgeOptions {
        all: true,
        json: true,
        ..PurgeOptions::default()
    };
    let output = purge_command(options).unwrap();
    let value: serde_json::Value = serde_json::from_str(&output.text).unwrap();
    assert_eq!(value["dry_run"], true);
    let text = purge_command(PurgeOptions {
        json: false,
        ..options
    })
    .unwrap()
    .text;
    assert!(text.starts_with(strings::DRY_RUN_HEADER), "{text}");
}
