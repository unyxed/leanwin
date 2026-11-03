use super::*;
use crate::clean::run;
use crate::test_support::{catalog, pick, plan_for, runtime_for, setup};
use lw_catalog::Catalog;
use lw_testkit::TestRoot;

/// Quarantines two files of `mod.keep` in session `s1` and deletes one of `safe.one` in `s0`.
fn after_a_clean() -> (TestRoot, Catalog, Environment) {
    let (root, catalog, env) = setup();
    root.write("mod.keep/a.bin", b"aaaa").unwrap();
    root.write("mod.keep/sub/b.bin", b"bb").unwrap();
    root.write("safe.one/x.tmp", b"x").unwrap();
    let first = plan_for(&env, &catalog, &pick(&["safe.one"]));
    run(&first, &runtime_for(&root, &env, "s0")).unwrap();
    let second = plan_for(&env, &catalog, &pick(&["mod.keep"]));
    run(&second, &runtime_for(&root, &env, "s1")).unwrap();
    (root, catalog, env)
}

#[test]
fn history_counts_each_session_from_its_journal_newest_first() {
    let (root, _catalog, _env) = after_a_clean();
    let sessions = history(&root.path().join("journal")).unwrap();
    let ids: Vec<&str> = sessions.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["s1", "s0"]);
    assert_eq!(sessions[0].quarantined, 2);
    assert_eq!(sessions[0].rules, ["mod.keep"]);
    assert_eq!((sessions[1].deleted, sessions[1].bytes_deleted), (1, 1));
    assert_eq!(sessions[1].unfinished, 0);
    assert!(sessions[1].problem.is_none());
}

#[test]
fn no_journal_folder_means_no_history() {
    let (root, _catalog, _env) = setup();
    let none = history(&root.path().join("nothing-here")).unwrap();
    assert_eq!(none, Vec::<SessionSummary>::new());
}

#[test]
fn a_corrupt_journal_is_reported_and_does_not_hide_the_others() {
    let (root, _catalog, _env) = after_a_clean();
    root.write("journal/bad.jsonl", b"{\"seq\":1}\nnot json\n{\"seq\":3}\n")
        .unwrap();
    root.write("journal/notes.txt", b"ignored").unwrap();
    let sessions = history(&root.path().join("journal")).unwrap();
    assert_eq!(sessions.len(), 3);
    let bad = sessions.iter().find(|s| s.id == "bad").unwrap();
    assert!(bad.problem.is_some());
}

#[test]
fn an_action_without_a_result_shows_as_unfinished() {
    let (root, _c, _e) = setup();
    root.mkdir("journal").unwrap();
    root.write(
        "journal/crashed.jsonl",
        b"{\"v\":1,\"seq\":1,\"t\":\"intent\",\"d\":{\"requester\":\"r.x\"}}\n",
    )
    .unwrap();
    let sessions = history(&root.path().join("journal")).unwrap();
    assert_eq!(sessions[0].unfinished, 1);
    assert_eq!(sessions[0].rules, ["r.x"]);
}

#[test]
fn the_undo_store_lists_what_is_waiting() {
    let (root, _catalog, env) = after_a_clean();
    let runtime = runtime_for(&root, &env, "view");
    let waiting = waiting_items(&runtime.quarantine).unwrap();
    assert_eq!(waiting.len(), 2);
    assert!(
        waiting
            .iter()
            .all(|w| w.session == "s1" && w.rule == "mod.keep")
    );
    let a = waiting
        .iter()
        .find(|w| w.original.to_lowercase().ends_with("a.bin"))
        .unwrap();
    assert_eq!(a.size, 4);
    let numbers: Vec<u64> = waiting.iter().map(|w| w.n).collect();
    assert_eq!(numbers, [1, 2]);
}

#[test]
fn restore_puts_items_back_and_a_second_try_is_a_harmless_skip() {
    let (root, catalog, env) = after_a_clean();
    let a = root.path().join("mod.keep/a.bin");
    assert!(!a.exists());
    let runtime = runtime_for(&root, &env, "r1");
    let done = restore(&catalog, &env, &runtime, "s1", &[]).unwrap();
    assert_eq!(done.len(), 2);
    assert!(done.iter().all(|d| d.code == "restored"), "{done:?}");
    assert!(a.exists() && root.path().join("mod.keep/sub/b.bin").exists());
    assert_eq!(
        waiting_items(&runtime.quarantine).unwrap(),
        Vec::<WaitingItem>::new()
    );
    let again = restore(&catalog, &env, &runtime_for(&root, &env, "r2"), "s1", &[]);
    assert!(matches!(
        again,
        Err(RestoreFailure::Request(RestoreError::NoSuchSession(_)))
    ));
    let summary = history(&root.path().join("journal")).unwrap();
    assert_eq!(summary.iter().find(|s| s.id == "r1").unwrap().restored, 2);
}

#[test]
fn restore_can_be_limited_to_chosen_items() {
    let (root, catalog, env) = after_a_clean();
    let runtime = runtime_for(&root, &env, "r1");
    let waiting = waiting_items(&runtime.quarantine).unwrap();
    let first = waiting[0].n;
    let done = restore(&catalog, &env, &runtime, "s1", &[first]).unwrap();
    assert_eq!(done.len(), 1);
    assert_eq!(waiting_items(&runtime.quarantine).unwrap().len(), 1);
}

#[test]
fn restore_never_overwrites_something_that_is_there_now() {
    let (root, catalog, env) = after_a_clean();
    root.write("mod.keep/a.bin", b"new file").unwrap();
    let runtime = runtime_for(&root, &env, "r1");
    let done = restore(&catalog, &env, &runtime, "s1", &[]).unwrap();
    let a = done.iter().find(|d| d.original.ends_with("a.bin")).unwrap();
    assert!(a.destination.as_ref().unwrap().contains("(restored)"));
    assert_eq!(
        std::fs::read(root.path().join("mod.keep/a.bin")).unwrap(),
        b"new file"
    );
}

#[test]
fn restore_of_an_unknown_session_is_a_plain_error() {
    let (root, catalog, env) = after_a_clean();
    let runtime = runtime_for(&root, &env, "r1");
    let Err(RestoreFailure::Request(error)) = restore(&catalog, &env, &runtime, "nope", &[]) else {
        panic!("expected a request error");
    };
    assert!(error.to_string().contains("nope"));
}

#[test]
fn restore_leaves_an_item_in_the_store_when_its_rule_is_gone() {
    let (root, _catalog, env) = after_a_clean();
    let other =
        Catalog::parse(&[("x.toml", &crate::test_support::rule("safe.two", "safe", ""))]).unwrap();
    let runtime = runtime_for(&root, &env, "r1");
    let done = restore(&other, &env, &runtime, "s1", &[]).unwrap();
    assert!(done.iter().all(|d| d.code == "rule_unknown"));
    assert_eq!(waiting_items(&runtime.quarantine).unwrap().len(), 2);
    let _ = catalog();
}

#[test]
fn purging_expired_items_keeps_fresh_ones() {
    let (root, _catalog, env) = after_a_clean();
    let runtime = runtime_for(&root, &env, "p1");
    let report = purge(&runtime, PurgeScope::Expired(DEFAULT_RETENTION_DAYS)).unwrap();
    assert_eq!(report, PurgeReport { purged: 0, left: 0 });
    assert_eq!(waiting_items(&runtime.quarantine).unwrap().len(), 2);
}

#[test]
fn purging_everything_empties_the_store_for_good() {
    let (root, _catalog, env) = after_a_clean();
    let runtime = runtime_for(&root, &env, "p1");
    let report = purge(&runtime, PurgeScope::All).unwrap();
    assert_eq!(report.purged, 2);
    assert_eq!(
        waiting_items(&runtime.quarantine).unwrap(),
        Vec::<WaitingItem>::new()
    );
    let summary = history(&root.path().join("journal")).unwrap();
    assert_eq!(summary.iter().find(|s| s.id == "p1").unwrap().purged, 2);
    assert!(!root.path().join("mod.keep/a.bin").exists());
}

#[test]
fn freeing_chosen_items_leaves_the_others_waiting() {
    let (root, _catalog, env) = after_a_clean();
    let runtime = runtime_for(&root, &env, "p1");
    let waiting = waiting_items(&runtime.quarantine).unwrap();
    assert_eq!(waiting.len(), 2);
    let chosen = vec![(waiting[0].session.clone(), waiting[0].n)];
    let report = purge_items(&runtime, &chosen).unwrap();
    assert_eq!((report.purged, report.left), (1, 0));
    let left = waiting_items(&runtime.quarantine).unwrap();
    assert_eq!(left.len(), 1);
    assert_ne!((left[0].session.clone(), left[0].n), chosen[0]);
    // Asking again for the same item is counted, not an error.
    let second = runtime_for(&root, &env, "p2");
    let again = purge_items(&second, &chosen).unwrap();
    assert_eq!((again.purged, again.left), (0, 1));
}

#[test]
fn an_expiry_purge_with_nothing_expired_does_nothing_and_writes_no_session() {
    let (root, _catalog, env) = after_a_clean();
    let runtime = runtime_for(&root, &env, "p-quiet");
    let before = history(&root.path().join("journal")).unwrap().len();
    let report = purge(&runtime, PurgeScope::Expired(DEFAULT_RETENTION_DAYS)).unwrap();
    assert_eq!((report.purged, report.left), (0, 0));
    assert_eq!(history(&root.path().join("journal")).unwrap().len(), before);
    assert_eq!(waiting_items(&runtime.quarantine).unwrap().len(), 2);
}

#[test]
fn old_items_expire_after_the_retention_days() {
    let (root, _catalog, env) = after_a_clean();
    let mut runtime = runtime_for(&root, &env, "p1");
    runtime.ctx.now += i64::from(DEFAULT_RETENTION_DAYS + 1) * 24 * TICKS_PER_HOUR;
    let report = purge(&runtime, PurgeScope::Expired(DEFAULT_RETENTION_DAYS)).unwrap();
    assert_eq!(report.purged, 2);
}

#[test]
fn the_search_for_undo_stores_finds_only_real_folders() {
    // Read-only: looks at X:\.leanwin\quarantine for each drive letter.
    for drive in discover_drives() {
        assert!(QuarantineRoots::standard_root(drive).is_dir());
    }
}

#[test]
fn a_system_cleanup_journal_reads_as_a_session_with_one_that_may_not_have_finished() {
    // What the administrator copy leaves in the user's journal folder when its window is closed
    // part-way through: a finished change, a failed one, and one that never got a result.
    let (root, _c, _e) = setup();
    root.mkdir("journal").unwrap();
    let lines = [
        r#"{"v":1,"seq":1,"t":"intent","d":{"action":"restore_point","description":"x"}}"#,
        r#"{"v":1,"seq":1,"t":"result","status":"ok","code":"restore_point_made"}"#,
        r#"{"v":1,"seq":2,"t":"intent","d":{"action":"run_tool","requester":"system.driver-store","tool":"a.exe","args":["x"]}}"#,
        r#"{"v":1,"seq":2,"t":"result","status":"failed","code":"tool_failed:5"}"#,
        r#"{"v":1,"seq":4,"t":"intent","d":{"action":"run_tool","requester":"system.hibernation","tool":"c.exe","args":[]}}"#,
        r#"{"v":1,"seq":4,"t":"result","status":"ok","code":"tool_ran_reboot_needed"}"#,
        r#"{"v":1,"seq":3,"t":"intent","d":{"action":"run_tool","requester":"system.component-store","tool":"b.exe","args":[]}}"#,
    ];
    root.write(
        "journal/20261102T101500Z-77.jsonl",
        lines.join("\n").as_bytes(),
    )
    .unwrap();
    let sessions = history(&root.path().join("journal")).unwrap();
    assert_eq!(sessions.len(), 1);
    let s = &sessions[0];
    assert_eq!((s.unfinished, s.failed), (1, 1));
    // A finished Windows change and the restore point do not make the session look empty.
    assert_eq!((s.windows_changes, s.restore_points), (1, 1));
    assert!(s.problem.is_none());
    assert_eq!(
        s.rules,
        [
            "system.driver-store",
            "system.hibernation",
            "system.component-store"
        ]
    );
}
