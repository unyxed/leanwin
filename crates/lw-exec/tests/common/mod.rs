//! Shared set-up for the Executor's integration tests.
//!
//! Every test builds its confinement the legitimate way: a folder with the marker file, registered
//! through `Confinement::with_test_root`, so none of them can act outside it.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashSet;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::process::Command;

use lw_core::{Mode, RuleId, Tier};
use lw_exec::journal;
use lw_exec::{Executor, Outcome, QuarantineRoots};
use lw_safety::{
    CanonicalPath, Confinement, ExtraProtected, GuardContext, ItemIdentity, Limits, Patterns,
    ProtectedList, RuleMeta, SystemLayout, canonicalize,
};
use lw_testkit::TestRoot;
use serde_json::Value;

/// Everything about a test root except the thing that deletes it: the child process of the
/// crash test must be able to use a root it does not own.
pub struct Env {
    pub ctx: GuardContext,
    pub meta: RuleMeta,
    pub root_path: PathBuf,
    pub cache: PathBuf,
    pub journal_dir: PathBuf,
    pub quarantine_dir: PathBuf,
    pub drive: char,
}

/// A test root plus the set-up around it. Dropping it removes the root.
pub struct Fixture {
    pub root: TestRoot,
    env: Env,
}

impl Deref for Fixture {
    type Target = Env;

    fn deref(&self) -> &Env {
        &self.env
    }
}

pub fn canon(path: &Path) -> CanonicalPath {
    canonicalize(path.to_str().expect("utf-8 path")).expect("canonical path")
}

pub fn fixture() -> Fixture {
    let root = TestRoot::new().unwrap();
    root.mkdir("cache").unwrap();
    root.mkdir("journal").unwrap();
    root.mkdir("quarantine").unwrap();
    let env = env_for(root.path());
    Fixture { root, env }
}

/// Builds the Guard context for an existing test root (folders `cache`, `journal` and
/// `quarantine` inside it, and the marker file).
pub fn env_for(root_path: &Path) -> Env {
    env_with_exclusions(root_path, &[])
}

/// Like [`env_for`], with extra folders the user has marked as "never touch" (Settings,
/// Exclusions), which become part of the protected list.
pub fn env_with_exclusions(root_path: &Path, exclusions: &[PathBuf]) -> Env {
    let cache = root_path.join("cache");
    let journal_dir = root_path.join("journal");
    let quarantine_dir = root_path.join("quarantine");
    let system = SystemLayout {
        system_root: canon(Path::new("C:\\Windows")),
        program_files: vec![canon(Path::new("C:\\Program Files"))],
        program_data: canon(Path::new("C:\\ProgramData")),
        users_root: canon(Path::new("C:\\Users")),
    };
    let extra = ExtraProtected {
        leanwin_roots: vec![canon(&journal_dir), canon(&quarantine_dir)],
        exclusions: exclusions.iter().map(|p| canon(p)).collect(),
        ..ExtraProtected::default()
    };
    let ctx = GuardContext {
        protected: ProtectedList::new(&system, &extra).unwrap(),
        confinement: Confinement::for_this_build(false)
            .with_test_root(canon(root_path))
            .unwrap(),
        elevated: false,
        now: 0,
        limits: Limits::standard(),
        large_run_confirmed: HashSet::new(),
    };
    let meta = RuleMeta {
        id: RuleId::new("test.cache"),
        tier: Tier::Safe,
        mode: Mode::Ask,
        max_mode: Mode::Auto,
        roots: vec![canon(&cache)],
        include: Patterns::new(&["**/*"]).unwrap(),
        exclude: Patterns::none(),
        needs_admin: false,
        min_age_ticks: None,
        quarantine_optout: false,
        allow_link_target: false,
    };
    let drive = canon(root_path).drive();
    Env {
        ctx,
        meta,
        root_path: root_path.to_path_buf(),
        cache,
        journal_dir,
        quarantine_dir,
        drive,
    }
}

impl Env {
    pub fn roots(&self) -> QuarantineRoots {
        QuarantineRoots::new().with_root(self.drive, self.quarantine_dir.clone())
    }

    pub fn executor(&self, session: &str) -> Executor<'_> {
        Executor::new(&self.ctx, &self.journal_dir, self.roots(), session).unwrap()
    }
}

/// What the scanner would have recorded for `path` (links are looked at, not followed).
pub fn identity(path: &Path) -> ItemIdentity {
    let handle = lw_win::fs::open_query(path.to_str().unwrap()).unwrap();
    let facts = handle.facts().unwrap();
    let canonical = CanonicalPath::from_final_path(&handle.final_path().unwrap()).unwrap();
    ItemIdentity::from_facts(canonical, &facts)
}

pub fn records(exec: &Executor<'_>) -> Vec<Value> {
    journal::read(exec.journal_path()).unwrap()
}

pub fn set_attrib(flag: &str, path: &Path) {
    let status = Command::new("attrib").arg(flag).arg(path).status().unwrap();
    assert!(status.success());
}

pub fn make_junction(link: &Path, target: &Path) {
    let status = Command::new("cmd.exe")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .status()
        .unwrap();
    assert!(status.success());
}

pub fn refusal_code(outcome: &Outcome) -> &'static str {
    match outcome {
        Outcome::Refused(r) => r.code(),
        other => panic!("expected a refusal, got {other:?}"),
    }
}
