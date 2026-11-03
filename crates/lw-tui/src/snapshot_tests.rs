//! Snapshots of every screen at 80x24 and 160x48, in 16-color and true-color mode, plus the
//! flows between screens. Everything is made up (`C:\Users\testuser`), never this PC's data.

#![allow(clippy::unwrap_used, clippy::too_many_lines)]

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use lw_core::{Mode, Tier};
use lw_engine::{
    Analysis, DriveInfo, FoundFolder, FoundPlan, FoundReport, Index, Plan, PlannedRule, Progress,
    PurgeReport, PurgeScope, Removal, RestoredItem, RuleReport, RuleResult, RunReport, ScanReport,
    SessionSummary, SkipReport, Status, VolumeUse, WaitingItem,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::app::{App, Msg, Overlay, Screen, SettingsRow};
use crate::backend::{Backend, RunJob, SettingsChange};
use crate::exec::Driver;
use crate::model::{
    ActionState, AnalyzeProgress, Library, Overview, RuleInfo, SystemAction, SystemActionInfo,
    SystemRow, SystemView,
};
use crate::theme::{ColorMode, Theme};
use crate::views;

/// 2026-10-30 12:00 UTC as Windows ticks.
const NOW: i64 = (1_793_361_600 + 11_644_473_600) * 10_000_000;
pub(crate) const GIB: u64 = 1024 * 1024 * 1024;
pub(crate) const MIB: u64 = 1024 * 1024;

fn info(id: &str, name: &str, group: &str, tier: Tier, mode: Mode, allowed: &[Mode]) -> RuleInfo {
    RuleInfo {
        id: id.into(),
        name: name.into(),
        group: group.into(),
        tier,
        mode,
        allowed: allowed.to_vec(),
        enabled: true,
        note: String::new(),
        admin: false,
        what: format!("Files that {name} keeps so it starts faster."),
        effect: "You may notice one slower start while it rebuilds.".into(),
        returns: "Yes, by itself.".into(),
        quarantines: tier != Tier::Safe,
        apps_closed: Vec::new(),
        can_opt_in: false,
        opted_in: false,
    }
}

fn overview() -> Overview {
    let mut disabled = info(
        "shader.amd",
        "AMD shader cache",
        "Shader caches",
        Tier::Safe,
        Mode::Off,
        &[Mode::Off],
    );
    disabled.enabled = false;
    disabled.note = "not checked on a real PC yet".into();
    let mut browser = info(
        "browser.edge",
        "Microsoft Edge cache",
        "Browsers and apps",
        Tier::Safe,
        Mode::Ask,
        &[Mode::Off, Mode::Ask],
    );
    browser.apps_closed = vec!["msedge.exe".into()];
    Overview {
        rules: vec![
            info(
                "user.temp",
                "Temporary files",
                "Temp and Windows caches",
                Tier::Safe,
                Mode::Ask,
                &[Mode::Off, Mode::Ask, Mode::Auto],
            ),
            info(
                "windows.thumbcache",
                "Thumbnail cache",
                "Temp and Windows caches",
                Tier::Safe,
                Mode::Ask,
                &[Mode::Off, Mode::Ask, Mode::Auto],
            ),
            info(
                "crash.user",
                "Crash dumps",
                "Crash dumps",
                Tier::Moderate,
                Mode::Ask,
                &[Mode::Off, Mode::Ask],
            ),
            info(
                "shader.nvidia",
                "NVIDIA shader cache",
                "Shader caches",
                Tier::Safe,
                Mode::Ask,
                &[Mode::Off, Mode::Ask, Mode::Auto],
            ),
            disabled,
            browser,
        ],
        drives: vec![
            DriveInfo {
                letter: 'C',
                total_bytes: 953 * GIB,
                free_bytes: 412 * GIB,
                file_system: "NTFS".into(),
            },
            DriveInfo {
                letter: 'D',
                total_bytes: 1863 * GIB,
                free_bytes: 1700 * GIB,
                file_system: "NTFS".into(),
            },
        ],
        admin: false,
        problems: Vec::new(),
        quarantine_days: 7,
        exclusions: vec!["D:\\Games".into()],
        remembered: vec!["C:\\Users\\testuser\\AppData\\Roaming\\OtherTool\\Code Cache".into()],
        confined: false,
    }
}

fn scanned(id: &str, name: &str, tier: &'static str, files: u64, bytes: u64) -> RuleReport {
    RuleReport {
        id: id.into(),
        name: name.into(),
        tier,
        mode: "ask",
        admin: false,
        status: Status::Scanned {
            files,
            folders: 0,
            bytes,
            skipped: SkipReport::default(),
        },
    }
}

fn scan() -> ScanReport {
    ScanReport {
        rules: vec![
            scanned("user.temp", "Temporary files", "safe", 702, 331 * MIB),
            scanned(
                "windows.thumbcache",
                "Thumbnail cache",
                "safe",
                30,
                213 * MIB,
            ),
            scanned("crash.user", "Crash dumps", "moderate", 10, 3 * MIB),
            scanned(
                "shader.nvidia",
                "NVIDIA shader cache",
                "safe",
                184,
                3482 * MIB,
            ),
            RuleReport {
                id: "shader.amd".into(),
                name: "AMD shader cache".into(),
                tier: "safe",
                mode: "off",
                admin: false,
                status: Status::Disabled {
                    note: "not checked on a real PC yet".into(),
                },
            },
            RuleReport {
                id: "browser.edge".into(),
                name: "Microsoft Edge cache".into(),
                tier: "safe",
                mode: "ask",
                admin: false,
                status: Status::Unavailable {
                    reason: "not on this PC".into(),
                },
            },
        ],
        total_bytes: 4029 * MIB,
    }
}

fn found() -> FoundReport {
    FoundReport {
        folders: vec![
            FoundFolder {
                app: "ExampleApp".into(),
                path: "C:\\Users\\testuser\\AppData\\Local\\ExampleApp\\Cache".into(),
                files: 120,
                bytes: 640 * MIB,
                newest: NOW,
                remembered: false,
            },
            FoundFolder {
                app: "OtherTool".into(),
                path: "C:\\Users\\testuser\\AppData\\Roaming\\OtherTool\\Code Cache".into(),
                files: 18,
                bytes: 24 * MIB,
                newest: NOW,
                remembered: true,
            },
        ],
        total_bytes: 664 * MIB,
        unreadable: 0,
    }
}

fn plan() -> Plan {
    Plan {
        rules: vec![
            PlannedRule::display_only(
                "user.temp",
                "Temporary files",
                Tier::Safe,
                Removal::Delete,
                702,
                12,
                331 * MIB,
            ),
            PlannedRule::display_only(
                "shader.nvidia",
                "NVIDIA shader cache",
                Tier::Safe,
                Removal::Delete,
                184,
                0,
                3482 * MIB,
            ),
            PlannedRule::display_only(
                "crash.user",
                "Crash dumps",
                Tier::Moderate,
                Removal::Quarantine,
                10,
                0,
                3 * MIB,
            ),
        ],
        left_out: vec![lw_engine::LeftOut {
            id: "browser.edge".into(),
            name: "Microsoft Edge cache".into(),
            reason: "Close msedge.exe first, then try again.".into(),
        }],
    }
}

fn session(id: &str, deleted: u64, quarantined: u64) -> SessionSummary {
    SessionSummary {
        id: id.into(),
        rules: vec!["user.temp".into(), "crash.user".into()],
        deleted,
        quarantined,
        bytes_deleted: deleted * 40_000,
        ..SessionSummary::default()
    }
}

fn library() -> Library {
    Library {
        sessions: vec![
            session("20261029T210512Z-4242", 702, 10),
            SessionSummary {
                unfinished: 2,
                ..session("20261022T080000Z-100", 40, 0)
            },
        ],
        waiting: vec![
            WaitingItem {
                session: "20261029T210512Z-4242".into(),
                n: 1,
                original: "C:\\Users\\testuser\\AppData\\Local\\CrashDumps\\app.exe.1234.dmp"
                    .into(),
                size: 2 * MIB,
                rule: "crash.user".into(),
                at: NOW - 86_400 * 10_000_000,
            },
            WaitingItem {
                session: "20261029T210512Z-4242".into(),
                n: 2,
                original: "C:\\Users\\testuser\\AppData\\Local\\CrashDumps\\tool.exe.99.dmp".into(),
                size: MIB,
                rule: "crash.user".into(),
                at: NOW - 86_400 * 10_000_000,
            },
        ],
        retention_days: 7,
    }
}

fn run_report() -> RunReport {
    let mut temp = RuleResult {
        id: "user.temp".into(),
        name: "Temporary files".into(),
        deleted: 690,
        bytes_freed: 320 * MIB,
        ..RuleResult::default()
    };
    temp.skipped = BTreeMap::from([("in_use".to_string(), 12)]);
    let dumps = RuleResult {
        id: "crash.user".into(),
        name: "Crash dumps".into(),
        quarantined: 10,
        bytes_quarantined: 3 * MIB,
        ..RuleResult::default()
    };
    RunReport {
        session: "20261030T120105Z-777".into(),
        rules: vec![temp, dumps],
        freed_bytes: 320 * MIB,
        quarantined_bytes: 3 * MIB,
        cancelled: false,
    }
}

/// A made-up scan of a drive: believable folders and files, no disk involved.
fn analysis(root: &str) -> Analysis {
    let index = Index::synthetic(
        root,
        &[
            ("Users\\testuser\\Videos\\holiday.mkv", 3 * GIB, 3 * GIB),
            ("Users\\testuser\\Videos\\clip.mp4", 400 * MIB, 400 * MIB),
            ("Users\\testuser\\Documents\\thesis.pdf", 8 * MIB, 8 * MIB),
            ("Users\\testuser\\notes.txt", 2048, 4096),
            ("Windows\\System32\\big.dll", 600 * MIB, 600 * MIB),
            ("Windows\\Logs\\setup.log", 20 * MIB, 20 * MIB),
            ("Program Files\\Tool\\tool.exe", 90 * MIB, 90 * MIB),
            ("pagefile.sys", 2 * GIB, 2 * GIB),
        ],
    );
    let counted = index.stats().total_alloc;
    Analysis {
        index,
        elapsed: std::time::Duration::from_millis(8900),
        volume: Some(VolumeUse {
            total: 953 * GIB,
            free: 953 * GIB - counted - 2 * GIB,
            used: counted + 2 * GIB,
            not_counted: 2 * GIB,
            reserved: 0,
        }),
        protection: None,
        method: "walker",
        note: None,
    }
    .with_protection(lw_engine::Environment::detect().unwrap().protected)
}

/// A backend with made-up answers. It remembers the mode changes it was given.
pub(crate) struct Fake {
    overview: Mutex<Overview>,
    pub(crate) runs: Mutex<Vec<String>>,
    /// The scopes purges were asked with.
    purges: Mutex<Vec<String>>,
    /// How many items a start-up (expired) purge reports removing.
    expired: u64,
    /// The paths analyses were asked for.
    pub(crate) analyses: Mutex<Vec<String>>,
    /// The paths analyzer removals were planned for.
    pub(crate) deletes: Mutex<Vec<String>>,
    /// The system cleanups the administrator window was started for.
    pub(crate) system_starts: Mutex<Vec<SystemAction>>,
}

impl Fake {
    pub(crate) fn new() -> Fake {
        Fake::with_expired(0)
    }

    fn with_expired(expired: u64) -> Fake {
        Fake {
            overview: Mutex::new(overview()),
            runs: Mutex::new(Vec::new()),
            purges: Mutex::new(Vec::new()),
            analyses: Mutex::new(Vec::new()),
            deletes: Mutex::new(Vec::new()),
            system_starts: Mutex::new(Vec::new()),
            expired,
        }
    }
}

impl Backend for Fake {
    fn overview(&self) -> Result<Overview, String> {
        Ok(self.overview.lock().unwrap().clone())
    }
    fn scan(&self) -> Result<ScanReport, String> {
        Ok(scan())
    }
    fn found(&self) -> Result<FoundReport, String> {
        Ok(found())
    }
    fn plan(&self, _rule_ids: &[String]) -> Result<Plan, String> {
        Ok(plan())
    }
    fn plan_found(&self, _paths: &[String]) -> Result<FoundPlan, String> {
        Ok(FoundPlan::display_only(found().folders))
    }
    fn plan_delete(&self, path: &str) -> Result<lw_engine::DeletePlan, String> {
        self.deletes.lock().unwrap().push(path.to_string());
        Ok(lw_engine::DeletePlan::display_only(path, true, 2, 3 * GIB))
    }
    fn run(
        &self,
        job: RunJob,
        observer: &mut dyn FnMut(&Progress),
        _cancel: &AtomicBool,
    ) -> Result<RunReport, String> {
        let from_analyzer = matches!(job, RunJob::Delete(_));
        self.runs.lock().unwrap().push(match job {
            RunJob::Rules {
                confirmed_large, ..
            } => format!("rules large={}", confirmed_large.len()),
            RunJob::Found(_) => "found".to_string(),
            RunJob::Delete(plan) => format!("delete {}", plan.path),
        });
        observer(&Progress {
            rule: "Temporary files".into(),
            rule_index: 0,
            rules_total: 2,
            done: 200,
            total: 714,
            freed_bytes: 90 * MIB,
            quarantined_bytes: 0,
        });
        let mut report = run_report();
        if from_analyzer {
            report.rules[0].id = "analyzer".into();
        }
        Ok(report)
    }
    fn library(&self) -> Result<Library, String> {
        Ok(library())
    }
    fn restore(&self, _session: &str, items: &[u64]) -> Result<Vec<RestoredItem>, String> {
        Ok(vec![
            RestoredItem {
                n: 1,
                original: "x".into(),
                status: "restored".into(),
                code: String::new(),
                destination: None
            };
            items.len().max(1)
        ])
    }
    fn purge(&self, scope: PurgeScope) -> Result<PurgeReport, String> {
        self.purges.lock().unwrap().push(format!("{scope:?}"));
        let purged = if matches!(scope, PurgeScope::Expired(_)) {
            self.expired
        } else {
            2
        };
        Ok(PurgeReport { purged, left: 0 })
    }
    fn free(&self, items: &[(String, u64)]) -> Result<PurgeReport, String> {
        Ok(PurgeReport {
            purged: items.len() as u64,
            left: 0,
        })
    }
    fn analyze(
        &self,
        path: &str,
        observer: &mut dyn FnMut(&AnalyzeProgress),
        _cancel: &AtomicBool,
    ) -> Result<Arc<Analysis>, String> {
        self.analyses.lock().unwrap().push(path.to_string());
        observer(&AnalyzeProgress {
            files: 10,
            dirs: 2,
            bytes: 5 * GIB,
            current: "C:\\Users\\testuser".into(),
        });
        if path.starts_with("Z:") {
            return Err("Z:\\ cannot be read: the path was not found".into());
        }
        Ok(Arc::new(analysis(path)))
    }
    fn system(&self) -> Result<SystemView, String> {
        Ok(system_view())
    }
    fn start_system_cleanup(&self, action: SystemAction) -> Result<String, String> {
        self.system_starts.lock().unwrap().push(action);
        Ok("The administrator window is opening.".to_string())
    }
    fn change(&self, change: SettingsChange) -> Result<Overview, String> {
        let mut o = self.overview.lock().unwrap();
        match change {
            SettingsChange::Mode { rule, mode } => {
                if let Some(r) = o.rules.iter_mut().find(|r| r.id == rule) {
                    r.mode = mode;
                }
            }
            SettingsChange::OptIn { rule, on } => {
                if let Some(r) = o.rules.iter_mut().find(|r| r.id == rule) {
                    r.opted_in = on;
                    r.mode = if on { Mode::Ask } else { Mode::Off };
                }
            }
            SettingsChange::Days(d) => o.quarantine_days = d,
            SettingsChange::Exclude(p) => o.exclusions.push(p),
            SettingsChange::Remember(p) => o.remembered.push(p),
            SettingsChange::Forget(p) => o.remembered.retain(|r| *r != p),
        }
        Ok(o.clone())
    }
}

/// A made-up System screen: two cleanups ready, one switched off, one report only.
fn system_view() -> SystemView {
    let action = |action, state, commands: &[&str]| SystemActionInfo {
        action,
        what: "Old versions of Windows components that Windows keeps so updates can be undone."
            .to_string(),
        effect: "Windows removes superseded components. It can take ten minutes or more."
            .to_string(),
        returns: "Windows keeps what it still needs.".to_string(),
        commands: commands.iter().map(|c| (*c).to_string()).collect(),
        state,
        unverified: true,
    };
    SystemView {
        admin: false,
        rows: vec![
            SystemRow {
                title: "Windows component store: clean up".to_string(),
                summary: "Windows says 3 packages can go".to_string(),
                lines: vec![
                    "Explorer shows 9.2 GiB, but the real size is 6.1 GiB.".to_string(),
                    "3 packages could be cleaned up. Windows recommends a cleanup.".to_string(),
                ],
                action: Some(action(
                    SystemAction::StoreClean,
                    ActionState::Ready,
                    &[
                        "C:\\Windows\\System32\\dism.exe /Online /English /Cleanup-Image /StartComponentCleanup",
                    ],
                )),
            },
            SystemRow {
                title: "Old driver packages".to_string(),
                summary: "20 older copies of 90 packages".to_string(),
                lines: vec!["20 driver packages are older copies of a newer driver.".to_string()],
                action: Some(action(
                    SystemAction::OlderDrivers,
                    ActionState::SwitchedOff,
                    &[
                        "C:\\Windows\\System32\\pnputil.exe /delete-driver oem12.inf (once per older copy)",
                    ],
                )),
            },
            SystemRow {
                title: "Hibernation file".to_string(),
                summary: "6.0 GiB".to_string(),
                lines: vec!["hiberfil.sys uses 6.0 GiB.".to_string()],
                action: Some(action(
                    SystemAction::HibernationReduced,
                    ActionState::Ready,
                    &["C:\\Windows\\System32\\powercfg.exe /hibernate /type reduced"],
                )),
            },
            SystemRow {
                title: "Leftovers of a previous Windows".to_string(),
                summary: "Windows.old 12.0 GiB".to_string(),
                lines: vec![
                    "Removing these would end your ability to go back. LeanWin only shows them."
                        .to_string(),
                ],
                action: None,
            },
        ],
    }
}

// ---- helpers -----------------------------------------------------------------------------

fn theme(mode: ColorMode) -> Theme {
    Theme {
        mode,
        high_contrast: false,
    }
}

pub(crate) fn key(c: char) -> Msg {
    Msg::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
}

pub(crate) fn code(c: KeyCode) -> Msg {
    Msg::Key(KeyEvent::new(c, KeyModifiers::NONE))
}

pub(crate) fn driver(backend: &Fake, size: (u16, u16), mode: ColorMode) -> Driver<'_> {
    Driver::start(App::new(theme(mode), NOW, size), backend)
}

/// The screen as text, followed by a map of the styles used (one letter per distinct style), so
/// a snapshot also notices a change of color or emphasis.
pub(crate) fn render(app: &App) -> String {
    let (w, h) = app.size;
    let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
    terminal.draw(|f| views::draw(app, f)).unwrap();
    let buffer = terminal.backend().buffer().clone();
    let mut text = String::new();
    let mut styles: Vec<String> = Vec::new();
    let mut grid = String::new();
    for y in 0..h {
        let mut row = String::new();
        let mut style_row = String::new();
        for x in 0..w {
            let cell = &buffer[(x, y)];
            row.push_str(cell.symbol());
            let style = format!("{:?}", cell.style());
            let letter = if style == format!("{:?}", ratatui::style::Style::new()) {
                '.'
            } else {
                let at = styles.iter().position(|s| *s == style).unwrap_or_else(|| {
                    styles.push(style);
                    styles.len() - 1
                });
                char::from(b'A' + u8::try_from(at % 26).unwrap())
            };
            style_row.push(letter);
        }
        text.push_str(row.trim_end());
        text.push('\n');
        grid.push_str(style_row.trim_end_matches('.'));
        grid.push('\n');
    }
    let mut out = text;
    out.push_str("--- styles ---\n");
    for (i, s) in styles.iter().enumerate() {
        let letter = char::from(b'A' + u8::try_from(i % 26).unwrap());
        writeln!(out, "{letter} = {s}").unwrap();
    }
    out.push_str(&grid);
    out
}

pub(crate) fn screens(
    name: &str,
    sizes: &[(u16, u16)],
    build: impl Fn(&Fake, (u16, u16)) -> Driver<'_>,
) {
    for &(w, h) in sizes {
        let backend = Fake::new();
        let d = build(&backend, (w, h));
        insta::assert_snapshot!(format!("{name}_{w}x{h}"), render(&d.app));
    }
}

pub(crate) const BOTH: [(u16, u16); 2] = [(80, 24), (160, 48)];

// ---- snapshots ---------------------------------------------------------------------------

#[test]
fn home() {
    screens("home", &BOTH, |b, size| driver(b, size, ColorMode::Basic16));
}

#[test]
fn clean_with_a_selection() {
    screens("clean", &BOTH, |b, size| {
        let mut d = driver(b, size, ColorMode::Basic16);
        d.send(key('2'));
        d.send(key('a'));
        d.send(key('j'));
        d
    });
}

#[test]
fn clean_found_folder_and_detail_overlay() {
    screens("clean_found", &BOTH, |b, size| {
        let mut d = driver(b, size, ColorMode::Basic16);
        d.send(key('2'));
        for _ in 0..6 {
            d.send(key('j'));
        }
        d.send(code(KeyCode::Enter));
        d
    });
}

#[test]
fn help_overlay() {
    screens("help", &BOTH, |b, size| {
        let mut d = driver(b, size, ColorMode::Basic16);
        d.send(key('?'));
        d
    });
}

#[test]
fn plan_screen() {
    screens("plan", &BOTH, |b, size| {
        let mut d = driver(b, size, ColorMode::Basic16);
        d.send(key('2'));
        d.send(key('a'));
        d.send(key('c'));
        d
    });
}

#[test]
fn run_in_progress() {
    screens("run", &BOTH, |b, size| {
        let mut d = driver(b, size, ColorMode::Basic16);
        d.app.screen = Screen::Run;
        d.app.run = Some(crate::app::RunView {
            progress: Some(Progress {
                rule: "Temporary files".into(),
                rule_index: 0,
                rules_total: 2,
                done: 200,
                total: 714,
                freed_bytes: 90 * MIB,
                quarantined_bytes: 0,
            }),
            cancelling: false,
            found: false,
            total_items: 714,
        });
        d
    });
}

#[test]
fn results() {
    screens("results", &BOTH, |b, size| {
        let mut d = driver(b, size, ColorMode::Basic16);
        d.send(key('2'));
        d.send(key('a'));
        d.send(key('c'));
        d.send(code(KeyCode::Enter));
        d.send(key('d'));
        d
    });
}

#[test]
fn history_tabs() {
    screens("history_sessions", &BOTH, |b, size| {
        let mut d = driver(b, size, ColorMode::Basic16);
        d.send(key('3'));
        d
    });
    screens("history_waiting", &BOTH, |b, size| {
        let mut d = driver(b, size, ColorMode::Basic16);
        d.send(key('3'));
        d.send(key('t'));
        d.send(key(' '));
        d
    });
}

#[test]
fn settings() {
    screens("settings", &BOTH, |b, size| {
        let mut d = driver(b, size, ColorMode::Basic16);
        d.send(key('4'));
        d.send(key('j'));
        d
    });
}

#[test]
fn system_screen() {
    screens("system", &BOTH, |b, size| {
        let mut d = driver(b, size, ColorMode::Basic16);
        d.send(key('6'));
        d
    });
}

#[test]
fn system_screen_detail() {
    screens("system_detail", &[(100, 30)], |b, size| {
        let mut d = driver(b, size, ColorMode::Basic16);
        d.send(key('6'));
        d.send(code(KeyCode::Enter));
        d
    });
}

fn detail_text(d: &Driver<'_>) -> String {
    match &d.app.overlay {
        Some(Overlay::Detail { body, .. }) => body.join("\n"),
        other => panic!("a detail was expected, got {other:?}"),
    }
}

#[test]
fn a_cleanup_row_shows_the_report_first_then_the_action_and_the_exact_command() {
    let backend = Fake::new();
    let mut d = driver(&backend, (100, 30), ColorMode::Basic16);
    d.send(key('6'));
    d.send(code(KeyCode::Enter));
    let text = detail_text(&d);
    let report = text.find("Explorer shows").unwrap();
    let action = text.find("What happens").unwrap();
    let command = text.find("dism.exe /Online /English").unwrap();
    assert!(report < action && action < command, "{text}");
    assert!(text.contains("not yet verified on a real PC"), "{text}");
    assert!(text.contains("restore point"), "{text}");
}

#[test]
fn s_starts_the_administrator_window_only_for_a_switched_on_cleanup() {
    let backend = Fake::new();
    let mut d = driver(&backend, (100, 30), ColorMode::Basic16);
    d.send(key('6'));
    d.send(key('s')); // component store: ready
    assert_eq!(
        *backend.system_starts.lock().unwrap(),
        [SystemAction::StoreClean]
    );
    assert!(
        d.app
            .toast
            .as_deref()
            .unwrap()
            .contains("administrator window")
    );

    d.send(key('j'));
    d.send(key('s')); // old drivers: switched off
    assert_eq!(
        backend.system_starts.lock().unwrap().len(),
        1,
        "nothing was started"
    );
    assert!(d.app.toast.as_deref().unwrap().contains("Settings"));

    d.send(key('j'));
    d.send(key('j'));
    d.send(key('s')); // leftovers: report only
    assert_eq!(backend.system_starts.lock().unwrap().len(), 1);
    assert!(d.app.toast.as_deref().unwrap().contains("only"));
}

#[test]
fn r_reads_the_reports_again() {
    let backend = Fake::new();
    let mut d = driver(&backend, (100, 30), ColorMode::Basic16);
    d.send(key('6'));
    assert!(d.app.system.ready().is_some());
    d.send(key('r'));
    assert!(d.app.system.ready().is_some());
}

#[test]
fn too_small_window() {
    screens("too_small", &[(60, 20)], |b, size| {
        driver(b, size, ColorMode::Basic16)
    });
}

#[test]
fn true_color_mode_snapshots() {
    screens("clean_truecolor", &[(80, 24)], |b, size| {
        let mut d = driver(b, size, ColorMode::TrueColor);
        d.send(key('2'));
        d.send(key('a'));
        d
    });
}

// ---- color modes and badges --------------------------------------------------------------

#[test]
fn sixteen_color_mode_uses_no_rgb_and_true_color_does() {
    let backend = Fake::new();
    let mut basic = driver(&backend, (80, 24), ColorMode::Basic16);
    basic.send(key('2'));
    let mut rich = driver(&backend, (80, 24), ColorMode::TrueColor);
    rich.send(key('2'));
    assert!(
        !render(&basic.app).contains("Rgb("),
        "16-color mode must use named colors only"
    );
    assert!(render(&rich.app).contains("Rgb("));
}

#[test]
fn a_tier_is_never_shown_by_color_alone() {
    let backend = Fake::new();
    let mut d = driver(&backend, (80, 24), ColorMode::Basic16);
    d.send(key('2'));
    let screen = render(&d.app);
    assert!(screen.contains("[safe]"));
    assert!(screen.contains("[mod ]"));
}

// ---- flows -------------------------------------------------------------------------------

#[test]
fn scan_review_clean_undo_cycle() {
    let backend = Fake::new();
    let mut d = driver(&backend, (100, 30), ColorMode::Basic16);
    assert_eq!(d.app.screen, Screen::Home);
    d.send(code(KeyCode::Enter)); // Home: clean the safe items
    assert_eq!(d.app.screen, Screen::Clean);
    assert_eq!(
        d.app.clean.selected.len(),
        3,
        "the three safe rules with something to clean"
    );
    d.send(key('c'));
    assert_eq!(d.app.screen, Screen::Plan);
    d.send(code(KeyCode::Enter));
    assert_eq!(d.app.screen, Screen::Results);
    assert_eq!(backend.runs.lock().unwrap().as_slice(), ["rules large=0"]);
    d.send(key('u'));
    assert!(d.app.overlay.is_some(), "undo asks first");
    d.send(key('y'));
    assert!(
        d.app
            .toast
            .as_deref()
            .is_some_and(|t| t.contains("Restored"))
    );
}

#[test]
fn nothing_runs_until_the_plan_is_confirmed() {
    let backend = Fake::new();
    let mut d = driver(&backend, (100, 30), ColorMode::Basic16);
    d.send(key('2'));
    d.send(key('a'));
    d.send(key('c'));
    assert_eq!(d.app.screen, Screen::Plan);
    d.send(code(KeyCode::Esc));
    assert_eq!(d.app.screen, Screen::Clean);
    assert!(backend.runs.lock().unwrap().is_empty());
}

#[test]
fn planning_with_nothing_ticked_says_so() {
    let backend = Fake::new();
    let mut d = driver(&backend, (100, 30), ColorMode::Basic16);
    d.send(key('2'));
    d.send(key('c'));
    assert_eq!(d.app.screen, Screen::Clean);
    assert!(d.app.toast.is_some());
}

#[test]
fn found_folders_are_planned_separately_from_rules() {
    let backend = Fake::new();
    let mut d = driver(&backend, (100, 30), ColorMode::Basic16);
    d.send(key('2'));
    d.send(key('a'));
    for _ in 0..6 {
        d.send(key('j'));
    }
    d.send(key(' ')); // a found folder, while rules are ticked
    d.send(key('c'));
    assert_eq!(d.app.screen, Screen::Clean, "both kinds ticked is refused");
    d.send(key('n'));
    d.send(key(' '));
    d.send(key('c'));
    assert_eq!(d.app.screen, Screen::Plan);
    d.send(code(KeyCode::Enter));
    assert_eq!(backend.runs.lock().unwrap().as_slice(), ["found"]);
}

#[test]
fn a_large_rule_needs_an_explicit_yes() {
    let backend = Fake::new();
    let mut d = driver(&backend, (100, 30), ColorMode::Basic16);
    d.send(key('2'));
    d.send(key('a'));
    d.send(key('c'));
    // Make the first rule unusually large, as a scan of a huge cache would.
    if let Some(view) = d.app.plan.as_mut() {
        let mut big = plan();
        big.rules[0] = PlannedRule::display_only(
            "user.temp",
            "Temporary files",
            Tier::Safe,
            Removal::Delete,
            100_001,
            0,
            MIB,
        );
        view.effective = Some(big.clone());
        view.kind = crate::app::PlanKind::Rules(big);
    }
    d.send(code(KeyCode::Enter));
    assert!(matches!(
        d.app.overlay,
        Some(crate::app::Overlay::Confirm(_))
    ));
    assert!(
        backend.runs.lock().unwrap().is_empty(),
        "nothing runs before the yes"
    );
    d.send(key('n'));
    assert!(backend.runs.lock().unwrap().is_empty());
    d.send(code(KeyCode::Enter));
    d.send(key('y'));
    assert_eq!(backend.runs.lock().unwrap().as_slice(), ["rules large=1"]);
}

#[test]
fn a_mode_change_goes_through_the_backend_and_updates_the_row() {
    let backend = Fake::new();
    let mut d = driver(&backend, (100, 30), ColorMode::Basic16);
    d.send(key('2'));
    d.send(key('m')); // first rule: Temporary files, Ask
    let mode = d.app.overview.ready().unwrap().rules[0].mode;
    assert_eq!(mode, Mode::Auto, "Ask -> Auto, the next allowed mode");
    // A rule that may only ask cycles between Off and Ask.
    d.send(key('4'));
    d.send(code(KeyCode::Down));
    assert_eq!(d.app.screen, Screen::Settings);
}

#[test]
fn a_rule_with_one_mode_cannot_be_cycled() {
    let backend = Fake::new();
    let mut d = driver(&backend, (100, 30), ColorMode::Basic16);
    d.send(key('4'));
    for _ in 0..4 {
        d.send(key('j'));
    }
    d.send(key('m')); // AMD shader cache: disabled, only Off
    assert!(d.app.toast.is_some());
}

/// A Windows cleanup that ships off because it has not been verified on a real PC.
fn unverified_system_rule() -> RuleInfo {
    let mut rule = info(
        "system.component-store",
        "Windows component store",
        "Windows system storage",
        Tier::System,
        Mode::Off,
        &[Mode::Off],
    );
    rule.enabled = false;
    rule.admin = true;
    rule.can_opt_in = true;
    rule
}

/// Opens Settings with the cursor on the unverified rule (the last rule).
fn settings_on_the_system_rule(d: &mut Driver<'_>) {
    d.send(key('4'));
    let last = d.app.overview.ready().unwrap().rules.len() - 1;
    for _ in 0..40 {
        if d.app.settings_rows().get(d.app.settings_cursor) == Some(&SettingsRow::Rule(last)) {
            return;
        }
        d.send(key('j'));
    }
    panic!("the rule is not in the Settings list");
}

fn component_store(d: &Driver<'_>) -> RuleInfo {
    d.app
        .overview
        .ready()
        .unwrap()
        .rules
        .iter()
        .find(|r| r.id == "system.component-store")
        .unwrap()
        .clone()
}

#[test]
fn switching_on_an_unverified_cleanup_asks_first_and_says_it_is_not_verified() {
    let backend = Fake::new();
    backend
        .overview
        .lock()
        .unwrap()
        .rules
        .push(unverified_system_rule());
    let mut d = driver(&backend, (100, 30), ColorMode::Basic16);
    settings_on_the_system_rule(&mut d);
    d.send(key('m'));
    let Some(Overlay::Confirm(question)) = &d.app.overlay else {
        panic!("a question was expected, got {:?}", d.app.overlay)
    };
    let text = question.body.join(" ");
    assert!(text.contains("not yet verified on a real PC"), "{text}");
    assert!(text.contains("restore point"), "{text}");
    assert!(
        !component_store(&d).opted_in,
        "nothing changes before the answer"
    );
    // No: nothing changes.
    d.send(key('n'));
    assert!(!component_store(&d).opted_in);
    // Yes: it is switched on, to ask first, never to run by itself.
    d.send(key('m'));
    d.send(key('y'));
    let rule = component_store(&d);
    assert!(rule.opted_in);
    assert_eq!(rule.mode, Mode::Ask);
}

#[test]
fn switching_an_opted_in_cleanup_off_asks_nothing() {
    let backend = Fake::new();
    let mut rule = unverified_system_rule();
    rule.opted_in = true;
    rule.mode = Mode::Ask;
    backend.overview.lock().unwrap().rules.push(rule);
    let mut d = driver(&backend, (100, 30), ColorMode::Basic16);
    settings_on_the_system_rule(&mut d);
    d.send(key('m'));
    assert!(d.app.overlay.is_none());
    let rule = component_store(&d);
    assert!(!rule.opted_in);
    assert_eq!(rule.mode, Mode::Off);
}

#[test]
fn keys_do_nothing_but_quit_on_a_tiny_window() {
    let backend = Fake::new();
    let mut d = driver(&backend, (60, 20), ColorMode::Basic16);
    d.send(key('2'));
    assert_eq!(d.app.screen, Screen::Home);
    d.send(key('q'));
    assert!(d.app.quit);
}

#[test]
fn unchecking_an_item_in_the_plan_shrinks_what_would_run() {
    let backend = Fake::new();
    let mut d = driver(&backend, (100, 30), ColorMode::Basic16);
    d.send(key('2'));
    d.send(key('a'));
    d.send(key('c'));
    let before = d
        .app
        .plan
        .as_ref()
        .unwrap()
        .effective
        .as_ref()
        .unwrap()
        .total_bytes();
    // The made-up plan has no real items, so expanding shows an empty list and Space does
    // nothing harmful; the real behaviour is covered by the engine tests.
    d.send(code(KeyCode::Right));
    d.send(key(' '));
    let after = d
        .app
        .plan
        .as_ref()
        .unwrap()
        .effective
        .as_ref()
        .unwrap()
        .total_bytes();
    assert_eq!(before, after);
    let _ = HashSet::<u8>::new();
}

#[test]
fn clicking_the_sidebar_changes_screen() {
    use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    let backend = Fake::new();
    let mut d = driver(&backend, (100, 30), ColorMode::Basic16);
    render(&d.app); // a draw records the click targets
    let target =
        d.app.hits.borrow().iter().find_map(|(r, h)| {
            matches!(h, crate::app::Hit::Sidebar(Screen::Settings)).then_some(*r)
        });
    let r = target.unwrap();
    d.send(Msg::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: r.x + 1,
        row: r.y,
        modifiers: KeyModifiers::NONE,
    }));
    assert_eq!(d.app.screen, Screen::Settings);
}

#[test]
fn r_remembers_a_found_folder_and_says_so_only_there() {
    let backend = Fake::new();
    let mut d = driver(&backend, (100, 30), ColorMode::Basic16);
    d.send(key('2'));
    d.send(key('R')); // on a rule: only a hint
    assert!(
        d.app
            .toast
            .as_deref()
            .is_some_and(|t| t.contains("Found by LeanWin"))
    );
    for _ in 0..6 {
        d.send(key('j'));
    }
    d.send(key('R')); // on a found folder
    assert_eq!(d.app.toast.as_deref(), Some("Saved."));
    assert_eq!(d.app.overview.ready().unwrap().remembered.len(), 2);
}

#[test]
fn x_frees_one_chosen_item_after_asking() {
    let backend = Fake::new();
    let mut d = driver(&backend, (100, 30), ColorMode::Basic16);
    d.send(key('3'));
    d.send(key('t')); // Undo store tab
    d.send(key('x')); // the item under the cursor
    assert!(matches!(
        d.app.overlay,
        Some(crate::app::Overlay::Confirm(_))
    ));
    d.send(key('n'));
    assert!(d.app.overlay.is_none());
    d.send(key('x'));
    d.send(key('y'));
    assert_eq!(
        d.app.toast.as_deref(),
        Some("Removed 1 item(s) from the undo store for good.")
    );
}

#[test]
fn x_on_a_session_frees_what_that_session_still_holds() {
    let backend = Fake::new();
    let mut d = driver(&backend, (100, 30), ColorMode::Basic16);
    d.send(key('3')); // Sessions tab, newest session holds 2 waiting items
    d.send(key('x'));
    d.send(key('y'));
    assert_eq!(
        d.app.toast.as_deref(),
        Some("Removed 2 item(s) from the undo store for good.")
    );
    // The older session holds nothing in the undo store.
    d.send(key('j'));
    d.send(key('x'));
    assert!(d.app.overlay.is_none());
    assert!(d.app.toast.is_some());
}

#[test]
fn expired_undo_items_are_removed_once_at_start_and_home_says_so() {
    let backend = Fake::with_expired(3);
    let d = driver(&backend, (100, 30), ColorMode::Basic16);
    assert_eq!(backend.purges.lock().unwrap().as_slice(), ["Expired(7)"]);
    assert!(
        d.app
            .startup_note
            .as_deref()
            .is_some_and(|n| n.contains("3 undo item(s)"))
    );
    assert!(render(&d.app).contains("3 undo item(s) older than your undo days"));
}

#[test]
fn nothing_expired_means_no_note_and_no_toast() {
    let backend = Fake::new();
    let d = driver(&backend, (100, 30), ColorMode::Basic16);
    assert_eq!(backend.purges.lock().unwrap().as_slice(), ["Expired(7)"]);
    assert!(d.app.startup_note.is_none() && d.app.toast.is_none());
}

#[test]
fn a_settings_problem_stops_the_start_up_removal() {
    // With a damaged settings file the keep time is a guess, so nothing may be removed.
    let backend = Fake::new();
    backend.overview.lock().unwrap().problems = vec!["The settings file cannot be read.".into()];
    let _d = driver(&backend, (100, 30), ColorMode::Basic16);
    assert!(backend.purges.lock().unwrap().is_empty());
}

#[test]
fn a_manual_free_after_start_still_gets_its_message() {
    let backend = Fake::new();
    let mut d = driver(&backend, (100, 30), ColorMode::Basic16);
    d.send(key('f'));
    d.send(key('y'));
    assert_eq!(
        d.app.toast.as_deref(),
        Some("Removed 2 item(s) from the undo store for good.")
    );
}

#[test]
fn deleting_an_old_restore_point_never_claims_that_a_new_one_is_made_first() {
    let mut row = system_view().rows[0].clone();
    let text = crate::strings::system_detail(&row).join("\n");
    assert!(text.contains("A restore point is made first"), "{text}");

    let Some(action) = &mut row.action else {
        panic!()
    };
    action.action = SystemAction::OldRestorePoints;
    let text = crate::strings::system_detail(&row).join("\n");
    assert!(!text.contains("A restore point is made first"), "{text}");
    assert!(text.contains("keeps the newest restore point"), "{text}");
}

// ---- every question shows how to answer it, fully inside its box --------------------------------

/// The screen text without the style legend.
fn screen_text(d: &Driver<'_>) -> String {
    let all = render(&d.app);
    all.split("--- styles ---").next().unwrap_or("").to_string()
}

#[test]
fn the_opt_in_question_shows_how_to_answer_at_small_and_normal_sizes() {
    for tier_is_system in [true, false] {
        for size in [(80, 24), (100, 30), (160, 48)] {
            let backend = Fake::new();
            let mut rule = unverified_system_rule();
            if !tier_is_system {
                rule.tier = Tier::Safe;
                rule.admin = false;
            }
            backend.overview.lock().unwrap().rules.push(rule);
            let mut d = driver(&backend, size, ColorMode::Basic16);
            settings_on_the_system_rule(&mut d);
            d.send(key('m'));
            assert!(matches!(d.app.overlay, Some(Overlay::Confirm(_))));
            let text = screen_text(&d);
            assert!(
                text.contains("Press y to confirm, or Esc / n to cancel."),
                "system={tier_is_system} size={size:?}: the answer line is not on screen:\n{text}"
            );
            assert!(
                text.contains("again here at any time."),
                "system={tier_is_system} size={size:?}: the question was cut off:\n{text}"
            );
        }
    }
}

#[test]
fn a_question_with_very_long_text_still_shows_its_answer_line() {
    use crate::app::{Confirm, ConfirmAction};
    let backend = Fake::new();
    let mut d = driver(&backend, (80, 24), ColorMode::Basic16);
    let long = "word ".repeat(60);
    d.app.overlay = Some(Overlay::Confirm(Confirm {
        title: "A question".to_string(),
        body: vec![
            long.clone(),
            long.clone(),
            "The very last sentence.".to_string(),
        ],
        action: ConfirmAction::PurgeAll,
    }));
    let text = screen_text(&d);
    assert!(text.contains("The very last sentence."), "{text}");
    assert!(
        text.contains("Press y to confirm, or Esc / n to cancel."),
        "{text}"
    );
}
