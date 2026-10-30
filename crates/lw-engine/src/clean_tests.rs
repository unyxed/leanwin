use std::collections::HashSet;

use super::*;
use lw_catalog::Tokens;
use lw_safety::{Confinement, Limits, canonicalize};
use lw_testkit::TestRoot;

fn rule(id: &str, tier: &str, extra: &str) -> String {
    format!(
        r#"
[[rule]]
id = "{id}"
name = "Rule {id}"
group = "Tests"
tier = "{tier}"
default_mode = "ask"
max_mode = "ask"
kind = "paths"
roots = ['%LOCALAPPDATA%\{id}']
include = ["**/*"]
evidence = "test"
verified = true
{extra}
[rule.explain]
what = "Test data."
effect = "None."
returns = "Never."
"#
    )
}

fn catalog() -> Catalog {
    let text = [
        rule("safe.one", "safe", ""),
        rule("safe.two", "safe", ""),
        rule("mod.keep", "moderate", ""),
        rule(
            "mod.delete",
            "moderate",
            "quarantine = false\nquarantine_optout_reason = \"only diagnostics\"",
        ),
        rule(
            "safe.off",
            "safe",
            "enabled = false\nnote = \"not checked yet\"",
        ),
    ]
    .concat();
    let tool_rule = r#"
[[rule]]
id = "safe.tool"
name = "Tool rule"
group = "Tests"
tier = "safe"
default_mode = "ask"
max_mode = "ask"
kind = "tool"
tool = "npm-cache-clean"
evidence = "test"
verified = true
[rule.explain]
what = "Test data."
effect = "None."
returns = "Never."
"#;
    Catalog::parse(&[("a.toml", &text), ("b.toml", tool_rule)]).unwrap()
}

fn setup() -> (TestRoot, Catalog, Environment) {
    let root = TestRoot::new().unwrap();
    let mut env = Environment::detect().unwrap();
    env.tokens = Tokens::new().with("LOCALAPPDATA", root.path().to_str().unwrap());
    (root, catalog(), env)
}

fn pick(ids: &[&str]) -> Selection {
    Selection {
        rules: ids.iter().map(|s| (*s).to_string()).collect(),
        ..Selection::default()
    }
}

fn runtime_for(root: &TestRoot, env: &Environment, session: &str) -> Runtime {
    let canon = canonicalize(root.path().to_str().unwrap()).unwrap();
    root.mkdir("journal").unwrap();
    root.mkdir("undo").unwrap();
    let drive = canon.drive();
    Runtime {
        ctx: GuardContext {
            protected: env.protected.clone(),
            confinement: Confinement::for_this_build(false)
                .with_test_root(canon)
                .unwrap(),
            elevated: false,
            now: now_filetime(),
            limits: Limits::standard(),
            large_run_confirmed: HashSet::new(),
        },
        journal_dir: root.path().join("journal"),
        quarantine: QuarantineRoots::new().with_root(drive, root.path().join("undo")),
        session: session.to_string(),
    }
}

fn plan_for(root: &TestRoot, env: &Environment, catalog: &Catalog, sel: &Selection) -> Plan {
    let _ = root;
    build_plan(catalog, env, sel, now_filetime()).unwrap()
}

#[test]
fn choosing_nothing_is_an_error_and_never_means_everything() {
    let (_root, catalog, env) = setup();
    let err = build_plan(&catalog, &env, &Selection::default(), now_filetime()).unwrap_err();
    assert_eq!(err, CleanRequestError::NothingChosen);
    assert_ne!(err.to_string(), "");
}

#[test]
fn an_unknown_rule_is_an_error() {
    let (_root, catalog, env) = setup();
    let err = build_plan(&catalog, &env, &pick(&["nope.nope"]), now_filetime()).unwrap_err();
    assert_eq!(err, CleanRequestError::UnknownRule("nope.nope".into()));
    assert!(err.to_string().contains("nope.nope"));
}

#[test]
fn a_safe_rule_plans_direct_deletion_with_counts() {
    let (root, catalog, env) = setup();
    root.write("safe.one/a.tmp", b"aaaa").unwrap();
    root.write("safe.one/sub/b.tmp", b"bb").unwrap();
    let plan = plan_for(&root, &env, &catalog, &pick(&["safe.one"]));
    assert_eq!(plan.rules.len(), 1);
    let one = &plan.rules[0];
    assert_eq!(one.removal, Removal::Delete);
    assert_eq!((one.files, one.folders), (2, 1));
    assert!(one.bytes > 0);
}

#[test]
fn a_moderate_rule_quarantines_files_and_leaves_folders_out() {
    let (root, catalog, env) = setup();
    root.write("mod.keep/a.bin", b"aaaa").unwrap();
    root.write("mod.keep/sub/b.bin", b"bb").unwrap();
    let plan = plan_for(&root, &env, &catalog, &pick(&["mod.keep"]));
    let keep = &plan.rules[0];
    assert_eq!(keep.removal, Removal::Quarantine);
    assert_eq!((keep.files, keep.folders), (2, 0));
}

#[test]
fn a_moderate_rule_with_a_documented_opt_out_deletes() {
    let (root, catalog, env) = setup();
    root.write("mod.delete/a.bin", b"aaaa").unwrap();
    let plan = plan_for(&root, &env, &catalog, &pick(&["mod.delete"]));
    assert_eq!(plan.rules[0].removal, Removal::Delete);
}

#[test]
fn switched_off_and_tool_rules_are_left_out_with_a_reason() {
    let (_root, catalog, env) = setup();
    let plan = build_plan(
        &catalog,
        &env,
        &pick(&["safe.off", "safe.tool"]),
        now_filetime(),
    )
    .unwrap();
    assert!(plan.rules.is_empty());
    assert_eq!(plan.left_out.len(), 2);
    assert!(plan.left_out[0].reason.contains("not checked yet"));
}

#[test]
fn all_rules_and_a_tier_pick_by_tier() {
    let (root, catalog, env) = setup();
    root.write("safe.one/a.tmp", b"a").unwrap();
    root.write("mod.keep/a.bin", b"a").unwrap();
    let sel = Selection {
        all_rules: true,
        tier: Some(Tier::Safe),
        ..Selection::default()
    };
    let plan = build_plan(&catalog, &env, &sel, now_filetime()).unwrap();
    let ids: Vec<&str> = plan.rules.iter().map(|r| r.id.as_str()).collect();
    assert!(ids.contains(&"safe.one"));
    assert!(!ids.contains(&"mod.keep"));
}

#[test]
fn a_dry_run_changes_nothing() {
    let (root, catalog, env) = setup();
    let file = root.write("safe.one/a.tmp", b"aaaa").unwrap();
    let plan = plan_for(&root, &env, &catalog, &pick(&["safe.one"]));
    assert_eq!(plan.rules[0].files, 1);
    assert!(file.exists());
}

#[test]
fn running_a_safe_plan_deletes_only_what_the_rule_claims() {
    let (root, catalog, env) = setup();
    let a = root.write("safe.one/a.tmp", b"aaaa").unwrap();
    let b = root.write("safe.one/sub/b.tmp", b"bb").unwrap();
    let other = root.write("safe.two/keep.tmp", b"zz").unwrap();
    let outside = root.write("elsewhere/keep.txt", b"zz").unwrap();
    let plan = plan_for(&root, &env, &catalog, &pick(&["safe.one"]));
    let report = run(&plan, &runtime_for(&root, &env, "s1")).unwrap();
    assert!(!a.exists() && !b.exists());
    assert!(
        !root.path().join("safe.one/sub").exists(),
        "empty folder goes too"
    );
    assert!(
        root.path().join("safe.one").exists(),
        "the root itself stays"
    );
    assert!(other.exists() && outside.exists());
    let line = &report.rules[0];
    assert_eq!((line.deleted, line.quarantined), (3, 0));
    assert!(line.bytes_freed > 0);
    assert_eq!(report.session, "s1");
    assert!(root.path().join("journal/s1.jsonl").exists());
}

#[test]
fn running_a_moderate_plan_moves_files_into_the_undo_store() {
    let (root, catalog, env) = setup();
    let a = root.write("mod.keep/a.bin", b"aaaa").unwrap();
    let plan = plan_for(&root, &env, &catalog, &pick(&["mod.keep"]));
    let report = run(&plan, &runtime_for(&root, &env, "s2")).unwrap();
    assert!(!a.exists());
    assert_eq!(report.rules[0].quarantined, 1);
    assert!(report.rules[0].bytes_quarantined > 0);
    assert!(root.path().join("undo/s2/manifest.jsonl").exists());
    assert_eq!(
        report.freed_bytes, 0,
        "nothing is freed until the undo store is emptied"
    );
}

#[test]
fn a_file_that_changed_after_the_scan_is_left_alone() {
    let (root, catalog, env) = setup();
    let a = root.write("safe.one/a.tmp", b"aaaa").unwrap();
    let plan = plan_for(&root, &env, &catalog, &pick(&["safe.one"]));
    root.write("safe.one/a.tmp", b"changed and longer").unwrap();
    let report = run(&plan, &runtime_for(&root, &env, "s3")).unwrap();
    assert!(a.exists());
    assert_eq!(report.rules[0].deleted, 0);
    assert_eq!(report.rules[0].refused.get("changed_since_scan"), Some(&1));
}

#[test]
fn outside_the_confinement_nothing_happens() {
    let (root, catalog, env) = setup();
    let a = root.write("safe.one/a.tmp", b"aaaa").unwrap();
    let plan = plan_for(&root, &env, &catalog, &pick(&["safe.one"]));
    let mut runtime = runtime_for(&root, &env, "s4");
    runtime.ctx.confinement = Confinement::for_this_build(false);
    let report = run(&plan, &runtime).unwrap();
    assert!(a.exists());
    assert_eq!(report.rules[0].refused.get("outside_confinement"), Some(&1));
}

#[test]
fn the_report_counts_everything_that_was_not_done() {
    let (root, catalog, env) = setup();
    root.write("safe.one/a.tmp", b"aaaa").unwrap();
    let plan = plan_for(&root, &env, &catalog, &pick(&["safe.one"]));
    root.remove("safe.one/a.tmp").unwrap();
    let report = run(&plan, &runtime_for(&root, &env, "s5")).unwrap();
    assert_eq!(report.rules[0].skipped.get("gone"), Some(&1));
    assert_eq!(report.exit_code(), ExitCode::Partial);
}

#[test]
fn exit_codes_follow_the_documented_meaning() {
    let line = |deleted, skipped: u64, refused: u64| {
        let mut result = RuleResult {
            id: "x".into(),
            name: "x".into(),
            deleted,
            ..RuleResult::default()
        };
        if skipped > 0 {
            result.skipped.insert("in_use".into(), skipped);
        }
        if refused > 0 {
            result.refused.insert("not_claimed".into(), refused);
        }
        result
    };
    let report = |l| RunReport {
        session: "s".into(),
        rules: vec![l],
        freed_bytes: 0,
        quarantined_bytes: 0,
    };
    assert_eq!(report(line(3, 0, 0)).exit_code(), ExitCode::Ok);
    assert_eq!(report(line(0, 0, 0)).exit_code(), ExitCode::NothingToDo);
    assert_eq!(report(line(3, 1, 0)).exit_code(), ExitCode::Partial);
    assert_eq!(report(line(3, 1, 1)).exit_code(), ExitCode::Refused);
    assert_eq!(ExitCode::Refused.number(), 10);
    assert_eq!(ExitCode::NothingToDo.number(), 2);
}

#[test]
fn session_ids_are_readable_dates_and_safe_file_names() {
    // 2026-10-30 15:30:12 UTC
    let ticks = (1_793_374_212 + 11_644_473_600) * 10_000_000;
    assert_eq!(session_id(ticks, 77), "20261030T153012Z-77");
    assert!(
        session_id(ticks, 1)
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
    );
    // 1970-01-01 and a leap day
    assert_eq!(
        session_id(11_644_473_600 * 10_000_000, 0),
        "19700101T000000Z-0"
    );
    let leap = (951_782_400 + 11_644_473_600) * 10_000_000; // 2000-02-29
    assert_eq!(session_id(leap, 0), "20000229T000000Z-0");
}

#[test]
fn the_real_pc_setup_protects_leanwins_own_folders() {
    let env = Environment::detect().unwrap();
    let plan = Plan::default();
    let runtime = Runtime::this_pc(&env, &plan, now_filetime()).unwrap();
    let journal = canonicalize(runtime.journal_dir.to_str().unwrap()).unwrap();
    let hit = runtime
        .ctx
        .protected
        .check(&journal, lw_safety::Origin::UserReview);
    assert!(hit.is_err(), "the journal folder must be protected");
    if cfg!(debug_assertions) {
        // A debug build is confined to test folders (S16): nothing real is permitted.
        let temp = canonicalize(&env.tokens.expand("%LOCALAPPDATA%\\Temp").unwrap()).unwrap();
        assert!(!runtime.ctx.confinement.permits(&temp));
    }
    assert!(
        runtime
            .session
            .ends_with(&format!("-{}", std::process::id()))
    );
}
