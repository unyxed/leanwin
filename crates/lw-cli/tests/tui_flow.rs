//! The screens against the real engine: scan, review, clean, undo, all inside a confined test
//! folder. No made-up backend here: this is the whole path a keypress takes, ending at the
//! Executor, and it proves the pieces agree with each other.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashSet;
use std::sync::atomic::{AtomicU32, Ordering};

use lw_engine::{
    Catalog, DeletePlan, EngineError, Environment, FoundPlan, Plan, Runtime, Settings, Tokens,
    now_filetime,
};
use lw_exec::QuarantineRoots;
use lw_safety::{Confinement, GuardContext, Limits, canonicalize};
use lw_testkit::TestRoot;
use lw_tui::real::RuntimeSource;
use lw_tui::{App, Driver, Msg, RealBackend, Screen, Theme};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

const RULES: &str = r#"
[[rule]]
id = "flow.safe"
name = "Flow cache"
group = "Tests"
tier = "safe"
default_mode = "ask"
max_mode = "ask"
kind = "paths"
roots = ['%LOCALAPPDATA%\flow.safe']
include = ["**/*"]
evidence = "test"
verified = true
[rule.explain]
what = "Test data."
effect = "None."
returns = "Never."

[[rule]]
id = "flow.keep"
name = "Flow dumps"
group = "Tests"
tier = "moderate"
default_mode = "ask"
max_mode = "ask"
kind = "paths"
roots = ['%LOCALAPPDATA%\flow.keep']
include = ["**/*"]
evidence = "test"
verified = true
[rule.explain]
what = "Test data."
effect = "None."
returns = "Never."
"#;

/// Journal and undo store inside the test root, and a Guard that may act only there (S16).
struct InRoot {
    root: std::path::PathBuf,
    runs: AtomicU32,
}

impl InRoot {
    #[allow(clippy::unnecessary_wraps)]
    fn runtime(&self, env: &Environment) -> Result<Runtime, EngineError> {
        let canon = canonicalize(self.root.to_str().unwrap()).unwrap();
        let drive = canon.drive();
        let n = self.runs.fetch_add(1, Ordering::SeqCst);
        Ok(Runtime {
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
            journal_dir: self.root.join("journal"),
            quarantine: QuarantineRoots::new().with_root(drive, self.root.join("undo")),
            session: format!("20261030T12000{n}Z-{n}"),
        })
    }
}

impl RuntimeSource for InRoot {
    fn for_plan(&self, env: &Environment, _plan: &Plan) -> Result<Runtime, EngineError> {
        self.runtime(env)
    }
    fn for_found(&self, env: &Environment, _plan: &FoundPlan) -> Result<Runtime, EngineError> {
        self.runtime(env)
    }
    fn for_delete(&self, env: &Environment, _plan: &DeletePlan) -> Result<Runtime, EngineError> {
        self.runtime(env)
    }
    fn for_undo(&self, env: &Environment) -> Result<Runtime, EngineError> {
        self.runtime(env)
    }
}

fn press(c: char) -> Msg {
    Msg::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
}

fn enter() -> Msg {
    Msg::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
}

fn backend_in(root: &TestRoot) -> RealBackend {
    let catalog = Catalog::parse(&[("flow.toml", RULES)]).unwrap();
    let mut env = Environment::detect().unwrap();
    env.tokens = Tokens::new().with("LOCALAPPDATA", root.path().to_str().unwrap());
    // Never the real settings file of whoever runs the tests.
    env.settings = Settings::defaults();
    env.config_path = root.path().join("cfg").join("config.toml");
    root.mkdir("journal").unwrap();
    root.mkdir("undo").unwrap();
    let source = InRoot {
        root: root.path().to_path_buf(),
        runs: AtomicU32::new(0),
    };
    RealBackend::with_parts(catalog, env, Box::new(source))
}

fn app() -> App {
    App::new(Theme::detect(), now_filetime(), (120, 40))
}

#[test]
fn scan_review_clean_undo_through_the_screens() {
    let root = TestRoot::new().unwrap();
    let cache = root.write("flow.safe/a.tmp", b"cache data").unwrap();
    let dump = root.write("flow.keep/b.dmp", b"dump data").unwrap();
    let backend = backend_in(&root);

    let mut d = Driver::start(app(), &backend);
    assert_eq!(d.app.screen, Screen::Home);
    d.send(press('2')); // Clean
    assert_eq!(d.app.screen, Screen::Clean);
    d.send(press('a')); // tick everything that has something to clean
    assert_eq!(d.app.clean.selected.len(), 2);
    d.send(press('c')); // plan
    assert_eq!(d.app.screen, Screen::Plan);
    assert!(cache.exists() && dump.exists(), "planning changes nothing");

    d.send(enter()); // run
    assert_eq!(d.app.screen, Screen::Results);
    assert!(!cache.exists(), "the safe cache is deleted");
    assert!(!dump.exists(), "the moderate file left its place");
    let report = &d.app.results.as_ref().unwrap().report;
    assert_eq!(report.rules.iter().map(|r| r.deleted).sum::<u64>(), 1);
    assert_eq!(report.rules.iter().map(|r| r.quarantined).sum::<u64>(), 1);

    // History knows about it, and the undo store holds the moderate file.
    d.send(press('3'));
    let library = d.app.library.ready().unwrap();
    assert_eq!(library.sessions.len(), 1);
    assert_eq!(library.waiting.len(), 1);
    assert_eq!(library.sessions[0].unfinished, 0);

    // Undo it from the Results screen's session, via History.
    d.send(press('u'));
    assert!(d.app.overlay.is_some(), "undo asks first");
    d.send(press('y'));
    assert!(dump.exists(), "the moderate file is back where it was");
    assert!(!cache.exists(), "a deleted cache is not brought back");
    assert_eq!(d.app.library.ready().unwrap().waiting.len(), 0);
}

#[test]
fn a_development_build_refuses_to_save_settings_and_says_so() {
    let root = TestRoot::new().unwrap();
    root.write("flow.safe/a.tmp", b"x").unwrap();
    let backend = backend_in(&root);
    let mut d = Driver::start(app(), &backend);
    d.send(press('2'));
    d.send(press('m')); // try to change the mode of the first rule
    let toast = d.app.toast.clone().unwrap_or_default();
    assert!(toast.contains("development build"), "{toast}");
    assert!(
        !root.path().join("cfg").join("config.toml").exists(),
        "nothing was written"
    );
    // The mode on screen did not change either.
    let mode = d.app.overview.ready().unwrap().rules[0].mode;
    assert_eq!(mode, lw_core::Mode::Ask);
}

#[test]
fn unchecking_an_item_keeps_that_file() {
    let root = TestRoot::new().unwrap();
    let keep = root.write("flow.safe/keep.tmp", b"keep me").unwrap();
    let go = root.write("flow.safe/go.tmp", b"remove me").unwrap();
    let backend = backend_in(&root);
    let mut d = Driver::start(app(), &backend);
    d.send(press('2'));
    d.send(press('a'));
    d.send(press('c'));
    d.send(Msg::Key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE)));
    // Items are listed in scan order; uncheck whichever one is `keep.tmp`.
    let plan = d.app.plan.as_ref().unwrap();
    let at = plan
        .entries
        .iter()
        .position(|e| e.path.to_lowercase().ends_with("keep.tmp"))
        .unwrap();
    for _ in 0..at {
        d.send(press('j'));
    }
    d.send(press(' '));
    d.send(Msg::Key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE)));
    d.send(enter());
    assert_eq!(d.app.screen, Screen::Results);
    assert!(keep.exists(), "the unchecked file stays");
    assert!(!go.exists(), "the checked file goes");
}

#[test]
fn freeing_one_undo_item_deletes_only_that_item() {
    let root = TestRoot::new().unwrap();
    let one = root.write("flow.keep/one.dmp", b"first dump").unwrap();
    let two = root.write("flow.keep/two.dmp", b"second dump").unwrap();
    let backend = backend_in(&root);
    let mut d = Driver::start(app(), &backend);
    d.send(press('2'));
    d.send(press('a'));
    d.send(press('c'));
    d.send(enter());
    assert_eq!(d.app.screen, Screen::Results);
    assert!(
        !one.exists() && !two.exists(),
        "both moved to the undo store"
    );

    d.send(press('3'));
    d.send(press('t'));
    assert_eq!(d.app.library.ready().unwrap().waiting.len(), 2);
    let victim = d.app.library.ready().unwrap().waiting[0].original.clone();
    d.send(press('x')); // free the one under the cursor
    d.send(press('y'));

    let waiting = &d.app.library.ready().unwrap().waiting;
    assert_eq!(waiting.len(), 1, "one item left in the undo store");
    assert_ne!(waiting[0].original, victim);
    // The remaining one still comes back; the freed one is gone for good.
    d.send(press('t')); // Sessions tab
    let at = d
        .app
        .library
        .ready()
        .unwrap()
        .sessions
        .iter()
        .position(|s| s.quarantined > 0)
        .unwrap();
    for _ in 0..at {
        d.send(press('j'));
    }
    d.send(press('u'));
    d.send(press('y'));
    let back = [&one, &two].iter().filter(|p| p.exists()).count();
    assert_eq!(back, 1, "only the item that was not freed is restored");
}

/// Scans the test root through the Analyzer screen (a real scan), then picks `name` in the list.
fn analyze_and_pick(d: &mut Driver<'_>, root: &TestRoot, name: &str) {
    d.send(press('5'));
    d.send(press('/'));
    for c in root.path().to_string_lossy().chars() {
        d.send(press(c));
    }
    d.send(enter());
    let analysis = d
        .app
        .analyzer
        .state
        .ready()
        .expect("the scan finished")
        .clone();
    let at = d
        .app
        .analyzer
        .folder_rows
        .iter()
        .position(|id| analysis.index.name(*id) == name)
        .expect("the folder is listed");
    d.app.analyzer.cursor = at;
}

#[test]
fn analyzer_pick_moves_files_to_the_undo_store_and_can_be_undone() {
    let root = TestRoot::new().unwrap();
    let big = root.write("stuff/big.bin", &vec![7u8; 20_000]).unwrap();
    let small = root.write("stuff/deep/small.txt", b"hello").unwrap();
    let other = root.write("untouched/file.txt", b"stay").unwrap();
    let backend = backend_in(&root);
    let mut d = Driver::start(app(), &backend);

    analyze_and_pick(&mut d, &root, "stuff");
    assert!(big.exists() && small.exists(), "scanning changes nothing");
    d.send(press('d'));
    assert!(d.app.overlay.is_some(), "it asks first");
    assert!(big.exists() && small.exists(), "asking changes nothing");
    d.send(press('y'));
    assert_eq!(d.app.screen, Screen::Results);
    assert!(
        !big.exists() && !small.exists(),
        "both files left their place"
    );
    assert!(other.exists(), "a neighbouring folder is untouched");
    let report = &d.app.results.as_ref().unwrap().report;
    assert_eq!(report.rules[0].quarantined, 2);
    assert_eq!(report.rules[0].deleted, 0, "nothing is deleted outright");

    // Back on the Analyzer the numbers are marked out of date.
    d.send(press('5'));
    assert!(d.app.analyzer.stale);

    // The undo store holds exactly those two files; undo brings them back.
    d.send(press('3'));
    assert_eq!(d.app.library.ready().unwrap().waiting.len(), 2);
    d.send(press('u'));
    d.send(press('y'));
    assert!(big.exists() && small.exists(), "undo puts them back");
}

#[test]
fn analyzer_refuses_a_virtual_disk_with_a_reason_and_changes_nothing() {
    let root = TestRoot::new().unwrap();
    let disk = root.write("vm/disk.vhdx", &[1u8; 4096]).unwrap();
    let backend = backend_in(&root);
    let mut d = Driver::start(app(), &backend);
    analyze_and_pick(&mut d, &root, "vm");
    d.send(enter()); // into the vm folder
    d.app.analyzer.cursor = 0;
    d.send(press('d'));
    assert!(
        d.app.overlay.is_none(),
        "no question for something protected"
    );
    let toast = d.app.toast.clone().unwrap_or_default();
    assert!(
        toast.starts_with("Protected: ") && toast.contains("virtual disk"),
        "{toast}"
    );
    assert!(disk.exists());
}
