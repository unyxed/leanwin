//! Shared set-up for the engine's own tests: a throw-away catalog, a test root standing in for the
//! user's profile, and a `Runtime` whose Guard may act only inside that root (S16).

#![allow(clippy::unwrap_used)]

use std::collections::HashSet;

use lw_catalog::{Catalog, Tokens};
use lw_exec::QuarantineRoots;
use lw_safety::{Confinement, GuardContext, Limits, canonicalize};
use lw_testkit::TestRoot;

use crate::clean::{Plan, Runtime, Selection, build_plan};
use crate::env::Environment;
use crate::now_filetime;

pub(crate) fn rule(id: &str, tier: &str, extra: &str) -> String {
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

pub(crate) fn catalog() -> Catalog {
    let text = [
        rule("safe.one", "safe", ""),
        rule("safe.two", "safe", ""),
        rule("mod.keep", "moderate", ""),
        rule(
            "app.cache",
            "safe",
            "apps_closed = [\"leanwin-test-app.exe\"]",
        ),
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

pub(crate) fn setup() -> (TestRoot, Catalog, Environment) {
    let root = TestRoot::new().unwrap();
    let mut env = Environment::detect().unwrap();
    env.tokens = Tokens::new().with("LOCALAPPDATA", root.path().to_str().unwrap());
    // Never the real settings file of whoever runs the tests.
    env.settings = lw_config::Settings::defaults();
    (root, catalog(), env)
}

pub(crate) fn pick(ids: &[&str]) -> Selection {
    Selection {
        rules: ids.iter().map(|s| (*s).to_string()).collect(),
        ..Selection::default()
    }
}

pub(crate) fn runtime_for(root: &TestRoot, env: &Environment, session: &str) -> Runtime {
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

pub(crate) fn plan_for(env: &Environment, catalog: &Catalog, sel: &Selection) -> Plan {
    build_plan(catalog, env, sel, now_filetime()).unwrap()
}
