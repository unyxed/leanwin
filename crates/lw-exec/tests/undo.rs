//! Restore, expiry purge and crash recovery, against real NTFS inside throwaway test roots.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::assert_is_empty
)]

mod common;

use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime};

use common::{env_for, env_with_exclusions, fixture, identity, records, refusal_code, set_attrib};
use lw_exec::journal::{self, unfinished};
use lw_exec::recovery::{self, Recovered};
use lw_exec::{Done, Outcome};
use lw_safety::{Action, Requester};
use serde_json::{Value, json};

const HIDDEN: u32 = 0x2;
const READONLY: u32 = 0x1;

fn attributes(path: &Path) -> u32 {
    fs::metadata(path).unwrap().file_attributes()
}

fn manifest(f: &common::Fixture, session: &str) -> Vec<Value> {
    lw_exec::quarantine::read_manifest(&f.quarantine_dir, session).unwrap()
}

fn restored_to(outcome: &Outcome) -> PathBuf {
    match outcome {
        Outcome::Done(Done::Restored { destination }) => destination.clone(),
        other => panic!("expected a restore, got {other:?}"),
    }
}

fn quarantine(f: &common::Fixture, exec: &mut lw_exec::Executor<'_>, file: &Path) -> PathBuf {
    let outcome = exec
        .run(
            &Action::Quarantine(identity(file)),
            Requester::Rule(&f.meta),
        )
        .unwrap();
    match outcome {
        Outcome::Done(Done::Quarantined { destination }) => destination,
        other => panic!("expected a quarantine, got {other:?}"),
    }
}

#[test]
fn items_quarantined_in_one_batch_get_their_own_numbers_in_the_manifest() {
    let f = fixture();
    let first = f.root.write("cache\\a.txt", b"first").unwrap();
    let second = f.root.write("cache\\b.txt", b"second").unwrap();
    let third = f.root.write("cache\\c.txt", b"third").unwrap();
    let actions: Vec<Action> = [&first, &second, &third]
        .iter()
        .map(|path| Action::Quarantine(identity(path)))
        .collect();
    let batch: Vec<_> = actions
        .iter()
        .map(|action| (action, Requester::Rule(&f.meta)))
        .collect();
    let mut exec = f.executor("batch-numbers");
    for outcome in exec.run_batch(&batch).unwrap() {
        assert!(matches!(outcome, Outcome::Done(Done::Quarantined { .. })));
    }

    // Each manifest number must name the folder the item really sits in, so a restore by number
    // brings back that item and no other.
    let entries = manifest(&f, "batch-numbers");
    let numbers: Vec<u64> = entries.iter().filter_map(|e| e["n"].as_u64()).collect();
    assert_eq!(numbers, [1, 2, 3]);
    for entry in &entries {
        let n = entry["n"].as_u64().unwrap();
        let stored = entry["stored"].as_str().unwrap();
        assert!(
            stored.contains(&format!("\\batch-numbers\\{n}\\")),
            "item {n} is stored at {stored}"
        );
    }
    let outcome = exec
        .restore("batch-numbers", 2, Requester::Rule(&f.meta))
        .unwrap();
    assert_eq!(restored_to(&outcome), second);
    assert_eq!(fs::read(&second).unwrap(), b"second");
    assert!(!first.exists() && !third.exists());
}

#[test]
fn a_restored_file_is_identical_down_to_contents_times_and_attributes() {
    let f = fixture();
    let file = f.root.write("cache\\report.txt", b"the contents").unwrap();
    let old = SystemTime::UNIX_EPOCH + Duration::new(1_500_000_000, 0);
    fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(old)
        .unwrap();
    set_attrib("+h", &file);
    set_attrib("+r", &file);
    let before = attributes(&file);
    assert_ne!(before & (HIDDEN | READONLY), 0);

    let mut exec = f.executor("s-roundtrip");
    let stored = quarantine(&f, &mut exec, &file);
    assert!(!file.exists() && stored.exists());

    let outcome = exec
        .restore("s-roundtrip", 1, Requester::Rule(&f.meta))
        .unwrap();
    assert_eq!(restored_to(&outcome), file);
    assert!(!stored.exists());
    assert_eq!(fs::read(&file).unwrap(), b"the contents");
    assert_eq!(fs::metadata(&file).unwrap().modified().unwrap(), old);
    assert_eq!(attributes(&file), before);

    let log = records(&exec);
    let last = log.last().unwrap();
    assert_eq!(last["status"], "ok");
    assert_eq!(last["code"], "restored");
    assert_eq!(
        manifest(&f, "s-roundtrip").last().unwrap()["event"],
        "restored"
    );
}

#[test]
fn a_restore_never_overwrites_and_comes_back_next_to_what_is_there() {
    let f = fixture();
    let original = f.root.write("cache\\a.tmp", b"one").unwrap();
    let mut exec = f.executor("s-conflict");
    quarantine(&f, &mut exec, &original);
    f.root.write("cache\\a.tmp", b"two").unwrap();
    quarantine(&f, &mut exec, &original);
    f.root.write("cache\\a.tmp", b"three").unwrap();

    let first = restored_to(
        &exec
            .restore("s-conflict", 1, Requester::Rule(&f.meta))
            .unwrap(),
    );
    let second = restored_to(
        &exec
            .restore("s-conflict", 2, Requester::Rule(&f.meta))
            .unwrap(),
    );
    assert!(first.ends_with("a (restored).tmp"), "{}", first.display());
    assert!(
        second.ends_with("a (restored 2).tmp"),
        "{}",
        second.display()
    );
    assert_eq!(fs::read(&first).unwrap(), b"one");
    assert_eq!(fs::read(&second).unwrap(), b"two");
    assert_eq!(
        fs::read(&original).unwrap(),
        b"three",
        "what was there must not change"
    );
}

#[test]
fn missing_parent_folders_are_recreated_inside_the_test_root() {
    let f = fixture();
    let file = f.root.write("cache\\sub\\deep\\a.tmp", b"x").unwrap();
    let mut exec = f.executor("s-parents");
    quarantine(&f, &mut exec, &file);
    fs::remove_dir(file.parent().unwrap()).unwrap();
    fs::remove_dir(file.parent().unwrap().parent().unwrap()).unwrap();

    let outcome = exec
        .restore("s-parents", 1, Requester::Rule(&f.meta))
        .unwrap();
    assert_eq!(restored_to(&outcome), file);
    assert_eq!(fs::read(&file).unwrap(), b"x");
}

#[test]
fn s2_a_restore_into_a_place_that_has_become_protected_is_refused() {
    let f = fixture();
    let file = f.root.write("cache\\keep\\a.tmp", b"x").unwrap();
    let mut exec = f.executor("s-protected");
    let stored = quarantine(&f, &mut exec, &file);
    drop(exec);

    // Later the user adds `cache\keep` to their exclusions. A second session must not put the
    // item back there.
    let later = env_with_exclusions(f.root.path(), &[f.cache.join("keep")]);
    let mut exec = later.executor("s-protected-2");
    let outcome = exec
        .restore("s-protected", 1, Requester::Rule(&later.meta))
        .unwrap();
    assert_eq!(refusal_code(&outcome), "protected");
    assert!(stored.exists(), "the item must stay in the undo store");
}

#[test]
fn only_the_requester_that_quarantined_an_item_can_restore_it() {
    let f = fixture();
    let file = f.root.write("cache\\a.tmp", b"x").unwrap();
    let mut exec = f.executor("s-who");
    let stored = quarantine(&f, &mut exec, &file);
    let outcome = exec.restore("s-who", 1, Requester::UserReview).unwrap();
    assert!(
        matches!(outcome, Outcome::Skipped("requester_mismatch")),
        "{outcome:?}"
    );
    assert!(stored.exists());
}

#[test]
fn an_item_changed_while_in_the_undo_store_is_not_restored() {
    let f = fixture();
    let file = f.root.write("cache\\a.tmp", b"original").unwrap();
    let mut exec = f.executor("s-tamper");
    let stored = quarantine(&f, &mut exec, &file);
    fs::write(&stored, b"something else entirely").unwrap();
    let outcome = exec
        .restore("s-tamper", 1, Requester::Rule(&f.meta))
        .unwrap();
    assert!(
        matches!(outcome, Outcome::Skipped("quarantine_item_changed")),
        "{outcome:?}"
    );
    assert!(!file.exists());
}

#[test]
fn unknown_repeated_and_vanished_restores_are_skipped_with_a_reason() {
    let f = fixture();
    let file = f.root.write("cache\\a.tmp", b"x").unwrap();
    let mut exec = f.executor("s-skips");
    let stored = quarantine(&f, &mut exec, &file);

    let unknown = exec
        .restore("s-skips", 99, Requester::Rule(&f.meta))
        .unwrap();
    assert!(
        matches!(unknown, Outcome::Skipped("not_in_manifest")),
        "{unknown:?}"
    );
    let no_session = exec
        .restore("no-such-session", 1, Requester::Rule(&f.meta))
        .unwrap();
    assert!(
        matches!(no_session, Outcome::Skipped("not_in_manifest")),
        "{no_session:?}"
    );

    fs::remove_file(&stored).unwrap();
    let vanished = exec
        .restore("s-skips", 1, Requester::Rule(&f.meta))
        .unwrap();
    assert!(
        matches!(vanished, Outcome::Skipped("quarantined_item_missing")),
        "{vanished:?}"
    );
}

#[test]
fn a_second_restore_of_the_same_item_is_skipped() {
    let f = fixture();
    let file = f.root.write("cache\\a.tmp", b"x").unwrap();
    let mut exec = f.executor("s-twice");
    quarantine(&f, &mut exec, &file);
    exec.restore("s-twice", 1, Requester::Rule(&f.meta))
        .unwrap();
    let again = exec
        .restore("s-twice", 1, Requester::Rule(&f.meta))
        .unwrap();
    assert!(
        matches!(again, Outcome::Skipped("already_restored")),
        "{again:?}"
    );
}

#[test]
fn s2_a_tampered_manifest_cannot_make_restore_or_purge_reach_outside_the_undo_store() {
    let f = fixture();
    let victim = f
        .root
        .write("cache\\victim.txt", b"not quarantined")
        .unwrap();
    let id = identity(&victim);

    // A manifest line that claims `victim.txt` is a quarantined item stored where it really is.
    let session = f.quarantine_dir.join("s-forged");
    fs::create_dir_all(&session).unwrap();
    let forged = json!({
        "n": 1, "original": f.cache.join("elsewhere.txt").display().to_string(),
        "stored": victim.display().to_string(), "size": id.size, "last_write": id.last_write,
        "requester": "test.cache", "at": 0,
    });
    fs::write(session.join("manifest.jsonl"), format!("{forged}\n")).unwrap();

    let mut exec = f.executor("s-forged-run");
    let restore = exec
        .restore("s-forged", 1, Requester::Rule(&f.meta))
        .unwrap();
    assert_eq!(refusal_code(&restore), "not_in_quarantine");
    assert_eq!(fs::read(&victim).unwrap(), b"not quarantined");

    let purged = exec.purge_expired(0).unwrap();
    assert_eq!(purged.len(), 1);
    assert_eq!(refusal_code(&purged[0]), "not_in_quarantine");
    assert_eq!(fs::read(&victim).unwrap(), b"not quarantined");
}

#[test]
fn expired_items_are_purged_and_fresh_ones_stay() {
    let f = fixture();
    let old = f.root.write("cache\\old.tmp", b"old").unwrap();
    let mut exec = f.executor("s-purge");
    let stored = quarantine(&f, &mut exec, &old);
    let item_folder = stored.parent().unwrap().to_path_buf();
    drop(exec);

    // Everything was quarantined at time 0. Ask again at time 100.
    let mut later = env_for(f.root.path());
    later.ctx.now = 100;
    let mut exec = later.executor("s-purge-run");

    let early = exec.purge_expired(500).unwrap();
    assert!(early.is_empty(), "nothing is old enough yet");
    assert!(stored.exists());

    let done = exec.purge_expired(100).unwrap();
    assert_eq!(done.len(), 1);
    assert!(
        matches!(done[0], Outcome::Done(Done::Purged)),
        "{:?}",
        done[0]
    );
    assert!(!stored.exists());
    assert!(!item_folder.exists(), "the empty numbered folder goes too");
    assert_eq!(
        lw_exec::quarantine::fate(&manifest(&f, "s-purge"), 1),
        Some("purged")
    );

    // Purging again finds nothing, and the item can no longer be restored.
    assert!(exec.purge_expired(100).unwrap().is_empty());
    let restore = exec
        .restore("s-purge", 1, Requester::Rule(&later.meta))
        .unwrap();
    assert!(
        matches!(restore, Outcome::Skipped("already_purged")),
        "{restore:?}"
    );

    let log = records(&exec);
    assert!(
        log.iter()
            .any(|r| r["t"] == "intent" && r["d"]["action"] == "purge")
    );
    assert_eq!(unfinished(&log), Vec::<u64>::new());
}

// --- scale ----------------------------------------------------------------------------------

#[test]
fn a_batch_writes_every_intent_before_the_first_action_and_keeps_the_order_of_outcomes() {
    let f = fixture();
    let good = f.root.write("cache\\good.tmp", b"x").unwrap();
    let unclaimed = f.root.write("other\\mine.txt", b"keep").unwrap();
    let gone = f.root.write("cache\\gone.tmp", b"x").unwrap();
    let actions = [
        Action::Delete(identity(&good)),
        Action::Delete(identity(&unclaimed)),
        Action::Delete(identity(&gone)),
    ];
    fs::remove_file(&gone).unwrap();
    let items: Vec<(&Action, Requester<'_>)> = actions
        .iter()
        .map(|action| (action, Requester::Rule(&f.meta)))
        .collect();

    let mut exec = f.executor("s-batch");
    let outcomes = exec.run_batch(&items).unwrap();
    assert!(
        matches!(outcomes[0], Outcome::Done(Done::Deleted)),
        "{:?}",
        outcomes[0]
    );
    assert_eq!(refusal_code(&outcomes[1]), "not_claimed");
    assert!(
        matches!(outcomes[2], Outcome::Skipped("gone")),
        "{:?}",
        outcomes[2]
    );
    assert_eq!(fs::read(&unclaimed).unwrap(), b"keep");

    let log = records(&exec);
    assert_eq!(log.len(), 6);
    let kinds: Vec<&str> = log.iter().map(|r| r["t"].as_str().unwrap()).collect();
    assert_eq!(
        kinds,
        ["intent", "intent", "intent", "result", "result", "result"],
        "all intents must precede the first result"
    );
    assert_eq!(unfinished(&log), Vec::<u64>::new());
    // Running nothing is fine too.
    assert_eq!(exec.run_batch(&[]).unwrap().len(), 0);
}

#[test]
fn fifty_thousand_files_are_all_deleted_and_every_action_is_journaled() {
    let f = fixture();
    let base = f.root.fill("cache\\big", 50_000, 100).unwrap();
    let mut files = Vec::new();
    for folder in fs::read_dir(&base).unwrap() {
        for file in fs::read_dir(folder.unwrap().path()).unwrap() {
            files.push(file.unwrap().path());
        }
    }
    assert_eq!(files.len(), 50_000);

    let actions: Vec<Action> = files
        .iter()
        .map(|file| Action::Delete(identity(file)))
        .collect();
    let items: Vec<(&Action, Requester<'_>)> = actions
        .iter()
        .map(|action| (action, Requester::Rule(&f.meta)))
        .collect();

    let mut exec = f.executor("s-50k");
    let started = Instant::now();
    let outcomes = exec.run_batch(&items).unwrap();
    eprintln!("50,000 deletes took {:.1?}", started.elapsed());
    assert_eq!(outcomes.len(), 50_000);
    assert!(
        outcomes
            .iter()
            .all(|o| matches!(o, Outcome::Done(Done::Deleted)))
    );

    let log = records(&exec);
    assert_eq!(log.len(), 100_000);
    assert_eq!(unfinished(&log), Vec::<u64>::new());
    assert!(files.iter().all(|file| !file.exists()));
    // Only the (now empty) folders remain, and they are pruned the same way.
    for folder in fs::read_dir(&base).unwrap() {
        let folder = folder.unwrap().path();
        let outcome = exec
            .run(&Action::Delete(identity(&folder)), Requester::Rule(&f.meta))
            .unwrap();
        assert!(
            matches!(outcome, Outcome::Done(Done::Deleted)),
            "{outcome:?}"
        );
    }
}

// --- crash recovery -------------------------------------------------------------------------

/// Runs only when the parent test starts it as a child with `LW_CRASH_ROOT` set; otherwise it is
/// an empty test. The child performs one action and the environment tells the Executor to die
/// like a power cut at a chosen moment.
#[test]
fn crash_child_process() {
    let Some(root) = std::env::var_os("LW_CRASH_ROOT") else {
        return;
    };
    let env = env_for(Path::new(&root));
    let file = PathBuf::from(std::env::var_os("LW_CRASH_FILE").unwrap());
    let session = std::env::var("LW_CRASH_SESSION").unwrap();
    let action = match std::env::var("LW_CRASH_ACTION").unwrap().as_str() {
        "quarantine" => Action::Quarantine(identity(&file)),
        _ => Action::Delete(identity(&file)),
    };
    let mut exec = env.executor(&session);
    let _ = exec.run(&action, Requester::Rule(&env.meta));
}

/// Starts the child, waits for it to die, and returns whether it died abnormally.
fn crash_child(root: &Path, file: &Path, session: &str, action: &str, when: &str) -> bool {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "crash_child_process",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("LW_CRASH_ROOT", root)
        .env("LW_CRASH_FILE", file)
        .env("LW_CRASH_SESSION", session)
        .env("LW_CRASH_ACTION", action)
        .env(when, "1")
        .spawn()
        .unwrap();
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return !status.success();
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the child hung"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_crash_right_after_the_intent_is_recovered_as_not_started() {
    let f = fixture();
    let file = f.root.write("cache\\a.tmp", b"x").unwrap();
    let died = crash_child(
        f.root.path(),
        &file,
        "s-crash-1",
        "delete",
        "LEANWIN_TEST_ABORT_AFTER_INTENT",
    );
    assert!(died, "the child must die abnormally");
    assert!(file.exists(), "nothing had happened yet");

    let journal_file = f.journal_dir.join("s-crash-1.jsonl");
    assert_eq!(unfinished(&journal::read(&journal_file).unwrap()), vec![1]);
    let found = recovery::recover(&journal_file).unwrap();
    assert_eq!(
        found,
        vec![Recovered {
            seq: 1,
            action: "delete".to_string(),
            verdict: "not_started"
        }]
    );
    assert!(file.exists(), "recovery must never run the action again");

    let after = journal::read(&journal_file).unwrap();
    assert_eq!(unfinished(&after), Vec::<u64>::new());
    assert_eq!(after.last().unwrap()["status"], "recovered");
    assert!(
        recovery::recover(&journal_file).unwrap().is_empty(),
        "recovery is idempotent"
    );
}

#[test]
fn a_crash_after_the_delete_but_before_the_result_is_recovered_as_completed() {
    let f = fixture();
    let file = f.root.write("cache\\a.tmp", b"x").unwrap();
    assert!(crash_child(
        f.root.path(),
        &file,
        "s-crash-2",
        "delete",
        "LEANWIN_TEST_ABORT_AFTER_ACT"
    ));
    assert!(!file.exists(), "the delete had already happened");
    let found = recovery::recover(&f.journal_dir.join("s-crash-2.jsonl")).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].verdict, "completed");
}

#[test]
fn a_crash_during_a_quarantine_is_judged_by_both_ends() {
    let f = fixture();
    let early = f.root.write("cache\\early.tmp", b"x").unwrap();
    assert!(crash_child(
        f.root.path(),
        &early,
        "s-crash-3",
        "quarantine",
        "LEANWIN_TEST_ABORT_AFTER_INTENT"
    ));
    let found = recovery::recover(&f.journal_dir.join("s-crash-3.jsonl")).unwrap();
    assert_eq!(found[0].verdict, "not_started");
    assert!(early.exists());

    let late = f.root.write("cache\\late.tmp", b"y").unwrap();
    assert!(crash_child(
        f.root.path(),
        &late,
        "s-crash-4",
        "quarantine",
        "LEANWIN_TEST_ABORT_AFTER_ACT"
    ));
    assert!(!late.exists());
    let found = recovery::recover(&f.journal_dir.join("s-crash-4.jsonl")).unwrap();
    assert_eq!(found[0].verdict, "completed");
    let stored = f
        .quarantine_dir
        .join("s-crash-4")
        .join("1")
        .join("late.tmp");
    assert_eq!(
        fs::read(stored).unwrap(),
        b"y",
        "the item is safe in the undo store"
    );
}

#[test]
fn recovering_a_clean_journal_changes_nothing() {
    let f = fixture();
    let file = f.root.write("cache\\a.tmp", b"x").unwrap();
    let mut exec = f.executor("s-clean");
    exec.run(&Action::Delete(identity(&file)), Requester::Rule(&f.meta))
        .unwrap();
    let before = fs::read(exec.journal_path()).unwrap();
    assert!(recovery::recover(exec.journal_path()).unwrap().is_empty());
    assert_eq!(fs::read(exec.journal_path()).unwrap(), before);
}

#[test]
fn chosen_items_are_purged_alone_and_the_rest_stay_restorable() {
    let f = fixture();
    let a = f.root.write("cache\\a.tmp", b"a").unwrap();
    let b = f.root.write("cache\\b.tmp", b"b").unwrap();
    let c = f.root.write("cache\\c.tmp", b"c").unwrap();
    let mut exec = f.executor("s-pick");
    let stored_a = quarantine(&f, &mut exec, &a);
    let stored_b = quarantine(&f, &mut exec, &b);
    let stored_c = quarantine(&f, &mut exec, &c);

    // Item 2 is freed for good; 1 and 3 are untouched.
    let done = exec.purge_items("s-pick", &[2]).unwrap();
    assert_eq!(done.len(), 1);
    assert!(
        matches!(done[0], Outcome::Done(Done::Purged)),
        "{:?}",
        done[0]
    );
    assert!(!stored_b.exists());
    assert!(stored_a.exists() && stored_c.exists());
    let entries = manifest(&f, "s-pick");
    assert_eq!(lw_exec::quarantine::fate(&entries, 2), Some("purged"));
    assert_eq!(lw_exec::quarantine::fate(&entries, 1), None);

    // Asking again, or for something that is not there, is a harmless skip.
    let again = exec.purge_items("s-pick", &[2, 9]).unwrap();
    assert!(
        matches!(again[0], Outcome::Skipped("already_purged")),
        "{:?}",
        again[0]
    );
    assert!(
        matches!(again[1], Outcome::Skipped("not_in_manifest")),
        "{:?}",
        again[1]
    );
    let unknown = exec.purge_items("s-nope", &[1]).unwrap();
    assert!(matches!(unknown[0], Outcome::Skipped("not_in_manifest")));

    // The others can still be brought back.
    let back = exec.restore("s-pick", 1, Requester::Rule(&f.meta)).unwrap();
    assert!(matches!(back, Outcome::Done(_)), "{back:?}");
    assert!(a.exists());
    assert_eq!(unfinished(&records(&exec)), Vec::<u64>::new());
}

#[test]
fn s2_choosing_items_cannot_reach_outside_the_undo_store() {
    let f = fixture();
    let victim = f
        .root
        .write("cache\\victim.txt", b"not quarantined")
        .unwrap();
    let id = identity(&victim);
    let session = f.quarantine_dir.join("s-forged2");
    fs::create_dir_all(&session).unwrap();
    let forged = json!({
        "n": 1, "original": f.cache.join("elsewhere.txt").display().to_string(),
        "stored": victim.display().to_string(), "size": id.size, "last_write": id.last_write,
        "requester": "test.cache", "at": 0,
    });
    fs::write(session.join("manifest.jsonl"), format!("{forged}\n")).unwrap();
    let mut exec = f.executor("s-forged2-run");
    let out = exec.purge_items("s-forged2", &[1]).unwrap();
    assert_eq!(refusal_code(&out[0]), "not_in_quarantine");
    assert_eq!(fs::read(&victim).unwrap(), b"not quarantined");
}
