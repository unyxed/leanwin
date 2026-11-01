//! Progress, cancel, unchecked items and the large-run confirmation of a clean run.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::clean::{run_observed, run_with};
use crate::test_support::{pick, plan_for, runtime_for, setup};
use crate::undo::history;

#[allow(clippy::unnecessary_wraps)]
fn nobody_running() -> Option<Vec<String>> {
    Some(Vec::new())
}

#[test]
fn progress_is_reported_after_every_batch() {
    let (root, catalog, env) = setup();
    for n in 0..450 {
        root.write(&format!("safe.one/f{n}.tmp"), b"x").unwrap();
    }
    let plan = plan_for(&env, &catalog, &pick(&["safe.one"]));
    let runtime = runtime_for(&root, &env, "progress");
    let mut seen = Vec::new();
    let report = run_observed(
        &plan,
        &runtime,
        &nobody_running,
        &mut |p| seen.push((p.done, p.total, p.rules_total)),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(!report.cancelled);
    let files = plan.rules[0].files + plan.rules[0].folders;
    assert_eq!(seen.first().map(|s| s.0), Some(200));
    assert_eq!(seen.last().map(|s| s.0), Some(files));
    assert!(seen.len() >= 3, "{seen:?}");
}

#[test]
fn cancel_stops_between_batches_and_leaves_a_clean_journal() {
    let (root, catalog, env) = setup();
    for n in 0..450 {
        root.write(&format!("safe.one/f{n}.tmp"), b"x").unwrap();
    }
    let plan = plan_for(&env, &catalog, &pick(&["safe.one"]));
    let runtime = runtime_for(&root, &env, "cancelled");
    let cancel = AtomicBool::new(false);
    let report = run_observed(
        &plan,
        &runtime,
        &nobody_running,
        &mut |_| cancel.store(true, Ordering::SeqCst),
        &cancel,
    )
    .unwrap();

    assert!(report.cancelled);
    assert_eq!(report.rules[0].deleted, 200, "exactly the first batch ran");
    let left = std::fs::read_dir(root.join("safe.one").unwrap())
        .unwrap()
        .count();
    assert_eq!(left, 250, "the rest was never touched");

    let sessions = history(&runtime.journal_dir).unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].deleted, 200);
    assert_eq!(sessions[0].unfinished, 0, "no action was left half done");
    assert_eq!(sessions[0].problem, None);
}

#[test]
fn cancelling_before_the_start_does_nothing() {
    let (root, catalog, env) = setup();
    let file = root.write("safe.one/a.tmp", b"x").unwrap();
    let plan = plan_for(&env, &catalog, &pick(&["safe.one"]));
    let runtime = runtime_for(&root, &env, "never");
    let report = run_observed(
        &plan,
        &runtime,
        &nobody_running,
        &mut |_| {},
        &AtomicBool::new(true),
    )
    .unwrap();
    assert!(report.cancelled);
    assert_eq!(report.rules.len(), 0);
    assert!(file.exists());
}

#[test]
fn an_unchecked_item_never_reaches_the_executor() {
    let (root, catalog, env) = setup();
    for name in ["a.tmp", "b.tmp", "c.tmp"] {
        root.write(&format!("safe.one/{name}"), b"data").unwrap();
    }
    let plan = plan_for(&env, &catalog, &pick(&["safe.one"]));
    assert_eq!(plan.rules[0].files, 3);
    let kept_path = plan.rules[0].entries()[1].path.clone();

    let excluded = HashSet::from([("safe.one".to_string(), 1usize)]);
    let smaller = plan.without_items(&excluded);
    assert_eq!(smaller.rules[0].files, 2);
    assert_eq!(smaller.rules[0].entries().len(), 2);
    assert!(smaller.rules[0].bytes < plan.rules[0].bytes);
    assert!(
        smaller.rules[0]
            .entries()
            .iter()
            .all(|e| e.path != kept_path)
    );

    let runtime = runtime_for(&root, &env, "unchecked");
    let report = run_with(&smaller, &runtime, &nobody_running).unwrap();
    assert_eq!(report.rules[0].deleted, 2);
    assert!(std::path::Path::new(&kept_path).exists());
}

#[test]
fn a_rule_over_the_quota_needs_an_explicit_confirmation() {
    let (root, catalog, env) = setup();
    root.write("safe.one/a.tmp", b"x").unwrap();
    let mut plan = plan_for(&env, &catalog, &pick(&["safe.one"]));
    assert_eq!(plan.large_rules().len(), 0);
    plan.rules[0].files = 100_001;
    assert_eq!(plan.large_rules(), vec!["safe.one".to_string()]);

    let mut runtime = runtime_for(&root, &env, "large");
    assert!(!runtime.ctx.large_run_confirmed.contains("safe.one"));
    runtime.confirm_large(&plan.large_rules());
    assert!(runtime.ctx.large_run_confirmed.contains("safe.one"));
    assert!(!runtime.ctx.large_run_confirmed.contains("safe.two"));
}
