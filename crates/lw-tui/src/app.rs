//! The app: state, messages and the one function that changes state.
//!
//! Why it exists: Elm-style (ARCHITECTURE section 9). `App::update` takes a [`Msg`] (a key, a
//! click, or an answer from the engine) and returns the [`Cmd`]s to start; it does no I/O, so
//! every flow can be tested by feeding messages in and reading the state out. `view` (in
//! `views.rs`) only reads the state.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

use lw_core::Mode;
use lw_engine::{
    Analysis, DeletePlan, FoundPlan, FoundReport, Plan, PlanEntry, Progress, PurgeReport,
    PurgeScope, RestoredItem, RunReport, ScanReport, Status,
};
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;

use crate::backend::{RunJob, SettingsChange};
use crate::model::{AnalyzeProgress, Library, Overview, RuleInfo, SystemAction, SystemView};
use crate::strings as s;
use crate::theme::Theme;

mod analyzer;
mod system;

pub use analyzer::{AnalyzerTab, AnalyzerView};

/// Smallest terminal that gets the real screens.
pub const MIN_WIDTH: u16 = 80;
/// Smallest terminal that gets the real screens.
pub const MIN_HEIGHT: u16 = 24;

/// A screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    /// The dashboard.
    Home,
    /// Rules and found folders.
    Clean,
    /// What a clean would do, before it does it.
    Plan,
    /// A clean in progress.
    Run,
    /// What a clean did.
    Results,
    /// Past sessions and the undo store.
    History,
    /// Modes, undo days, exclusions.
    Settings,
    /// Where the space went.
    Analyzer,
    /// Windows-managed storage: component store, drivers, restore points, hibernation.
    System,
}

/// The screens in the sidebar.
pub const SIDEBAR: [Screen; 6] = [
    Screen::Home,
    Screen::Clean,
    Screen::History,
    Screen::Settings,
    Screen::Analyzer,
    Screen::System,
];

/// Something loaded in the background.
#[derive(Debug, Clone, Default)]
pub enum Load<T> {
    /// Not asked for yet.
    #[default]
    Idle,
    /// Being worked on.
    Loading,
    /// Here.
    Ready(T),
    /// Could not be had; the reason in plain words.
    Failed(String),
}

impl<T> Load<T> {
    /// The value, when there is one.
    #[must_use]
    pub fn ready(&self) -> Option<&T> {
        match self {
            Load::Ready(v) => Some(v),
            _ => None,
        }
    }

    /// True while the answer is on its way.
    #[must_use]
    pub fn is_loading(&self) -> bool {
        matches!(self, Load::Loading)
    }
}

/// What an answer from the engine carries back.
#[derive(Debug)]
pub enum Reply {
    /// Rules, drives and settings.
    Overview(Result<Overview, String>),
    /// The scan of every rule.
    Scan(Result<ScanReport, String>),
    /// Folders found by discovery.
    Found(Result<FoundReport, String>),
    /// A plan for rules.
    Plan(Result<Plan, String>),
    /// A plan for found folders.
    PlanFound(Result<FoundPlan, String>),
    /// A step of a run.
    Progress(Progress),
    /// The end of a run.
    RunDone(Result<RunReport, String>),
    /// Sessions and the undo store.
    Library(Result<Library, String>),
    /// Items brought back.
    Restored(Result<Vec<RestoredItem>, String>),
    /// Items removed from the undo store.
    Purged(Result<PurgeReport, String>),
    /// A settings change was saved (or refused).
    Changed(Result<Overview, String>),
    /// A step of an analyzer scan.
    AnalyzeProgress(AnalyzeProgress),
    /// The end of an analyzer scan.
    Analyzed(Result<Arc<Analysis>, String>),
    /// What moving the analyzer pick would do.
    DeletePlan(Result<DeletePlan, String>),
    /// The Windows storage reports.
    System(Result<SystemView, String>),
    /// The administrator window was started (or could not be).
    SystemStarted(Result<String, String>),
}

/// An input to the app.
#[derive(Debug)]
pub enum Msg {
    /// A key press.
    Key(KeyEvent),
    /// A mouse event.
    Mouse(MouseEvent),
    /// The terminal was resized.
    Resize(u16, u16),
    /// A quarter of a second passed (moves the spinner).
    Tick,
    /// The engine answered.
    Reply(Reply),
}

/// Work the app asks the runner to start. Each answers with a [`Reply`].
#[derive(Debug)]
pub enum Cmd {
    /// Load rules, drives and settings.
    LoadOverview,
    /// Scan every rule.
    Scan,
    /// Look for unknown caches.
    Found,
    /// Plan the named rules.
    Plan(Vec<String>),
    /// Plan these found folders.
    PlanFound(Vec<String>),
    /// Run a job.
    Run(RunJob),
    /// Stop the running job after the current batch.
    Cancel,
    /// Load sessions and the undo store.
    LoadLibrary,
    /// Restore items of a session (empty = all of it).
    Restore {
        /// Session id.
        session: String,
        /// Item numbers.
        items: Vec<u64>,
    },
    /// Empty the undo store (all or expired).
    Purge(PurgeScope),
    /// Remove exactly these undo-store items (session id, item number) for good.
    Free(Vec<(String, u64)>),
    /// Save a settings change.
    Change(SettingsChange),
    /// Scan a drive or folder for the analyzer.
    Analyze(String),
    /// Plan moving something picked in the analyzer to the undo store.
    PlanDelete(String),
    /// Read the Windows storage reports.
    LoadSystem,
    /// Start the administrator window for a system cleanup.
    StartSystem(SystemAction),
    /// Leave the program.
    Quit,
}

/// What a click or a key aims at, recorded while drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    /// A sidebar entry.
    Sidebar(Screen),
    /// A row of the main list (index into that screen's rows).
    Row(usize),
}

/// A question waiting for an answer.
#[derive(Debug, Clone)]
pub struct Confirm {
    /// Heading.
    pub title: String,
    /// Plain-words explanation.
    pub body: Vec<String>,
    /// What `y` does.
    pub action: ConfirmAction,
}

/// What a confirmed question does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmAction {
    /// Allow the plan's unusually large rules to run.
    AllowLarge,
    /// Bring the whole session back.
    UndoSession(String),
    /// Bring the chosen undo-store items back.
    RestoreChosen,
    /// Empty the undo store now.
    PurgeAll,
    /// Remove exactly these undo-store items for good.
    FreeItems(Vec<(String, u64)>),
    /// Move the analyzer pick to the undo store.
    DeletePicked,
    /// Switch on a Windows cleanup that is not yet verified on a real PC (rule id).
    OptIn(String),
}

/// What the text box is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputPurpose {
    /// Narrow the Clean list.
    Filter,
    /// A folder to protect.
    Exclusion,
    /// A drive or folder to analyze.
    AnalyzePath,
}

/// A one-line text box.
#[derive(Debug, Clone)]
pub struct InputState {
    /// What it is for.
    pub purpose: InputPurpose,
    /// Heading.
    pub title: String,
    /// What was typed.
    pub text: String,
}

/// A layer over the screen.
#[derive(Debug, Clone)]
pub enum Overlay {
    /// Keys and glossary.
    Help,
    /// Text about one thing.
    Detail {
        /// Heading.
        title: String,
        /// Lines.
        body: Vec<String>,
    },
    /// A question.
    Confirm(Confirm),
    /// A text box.
    Input(InputState),
}

/// A row of the Clean list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CleanRow {
    /// A group heading.
    Group(String),
    /// A rule (index into the overview's rules).
    Rule(usize),
    /// The heading of the found-folders section.
    FoundHead,
    /// A found folder (index into the found report).
    Found(usize),
}

/// How the Clean list is ordered inside a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    /// Biggest first.
    Size,
    /// A to Z.
    Name,
}

/// State of the Clean screen.
#[derive(Debug, Default)]
pub struct CleanView {
    /// Index into the rows.
    pub cursor: usize,
    /// Rules ticked for the plan.
    pub selected: BTreeSet<String>,
    /// Found folders ticked for the plan.
    pub found_selected: BTreeSet<String>,
    /// Text the list is narrowed to.
    pub filter: String,
    /// Order.
    pub by_name: bool,
}

/// What a plan is for.
#[derive(Debug)]
pub enum PlanKind {
    /// Catalog rules.
    Rules(Plan),
    /// Found folders.
    Found(FoundPlan),
}

/// State of the Plan screen.
#[derive(Debug)]
pub struct PlanView {
    /// The plan as scanned.
    pub kind: PlanKind,
    /// For rules: the plan without the unchecked items (what would run).
    pub effective: Option<Plan>,
    /// Indexes into the plan's rules that have something to remove.
    pub rows: Vec<usize>,
    /// Cursor over `rows`.
    pub cursor: usize,
    /// Which row is expanded to its items.
    pub expanded: Option<usize>,
    /// Items of the expanded rule.
    pub entries: Vec<PlanEntry>,
    /// Cursor over `entries`.
    pub entry_cursor: usize,
    /// Unchecked items: (rule id, position).
    pub unchecked: HashSet<(String, usize)>,
    /// Rules the user allowed to be unusually large.
    pub large_confirmed: bool,
}

/// State of a run.
#[derive(Debug, Default)]
pub struct RunView {
    /// The latest step.
    pub progress: Option<Progress>,
    /// True once the user asked to stop.
    pub cancelling: bool,
    /// True for a found-folder run (no step-by-step progress).
    pub found: bool,
    /// Total items of the plan, for the display.
    pub total_items: u64,
}

/// State of the Results screen.
#[derive(Debug)]
pub struct ResultsView {
    /// What the run did.
    pub report: RunReport,
    /// Show the reasons for skipped items.
    pub details: bool,
}

/// Tabs of the History screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HistoryTab {
    /// Past sessions.
    #[default]
    Sessions,
    /// Items waiting in the undo store.
    Waiting,
}

/// State of the History screen.
#[derive(Debug, Default)]
pub struct HistoryView {
    /// Which tab.
    pub tab: HistoryTab,
    /// Cursor over the tab's rows.
    pub cursor: usize,
    /// Ticked undo-store items: (session, item number).
    pub selected: BTreeSet<(String, u64)>,
}

/// A row of the Settings list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsRow {
    /// A rule's mode (index into the overview's rules).
    Rule(usize),
    /// The undo keep time.
    Days,
    /// An exclusion (index).
    Exclusion(usize),
    /// A remembered found folder (index).
    Remembered(usize),
    /// The "add a folder" row.
    AddExclusion,
    /// The high-contrast switch.
    Contrast,
}

/// Where keys go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    /// The sidebar.
    Sidebar,
    /// The main area.
    Main,
}

/// The removal of expired undo items that happens once when LeanWin starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupPurge {
    /// Waiting for the settings to be read.
    NotYet,
    /// Asked for; the answer has not come back.
    Asked,
    /// Finished (or not needed).
    Done,
}

/// Everything the screens show.
#[derive(Debug)]
pub struct App {
    /// Colors.
    pub theme: Theme,
    /// Now, as Windows `FILETIME` ticks (set by the runner; fixed in tests).
    pub now: i64,
    /// Terminal size.
    pub size: (u16, u16),
    /// Quarter-seconds since start (spinner).
    pub tick: u64,
    /// The screen shown.
    pub screen: Screen,
    /// Where keys go.
    pub focus: Focus,
    /// The layer over the screen, if any.
    pub overlay: Option<Overlay>,
    /// A short message at the bottom.
    pub toast: Option<String>,
    /// Rules, drives and settings.
    pub overview: Load<Overview>,
    /// The latest scan.
    pub scan: Load<ScanReport>,
    /// Folders found by discovery.
    pub found: Load<FoundReport>,
    /// Sessions and the undo store.
    pub library: Load<Library>,
    /// Clean screen state.
    pub clean: CleanView,
    /// Plan screen state.
    pub plan: Option<PlanView>,
    /// Run state.
    pub run: Option<RunView>,
    /// Results state.
    pub results: Option<ResultsView>,
    /// History state.
    pub history: HistoryView,
    /// Settings cursor.
    pub settings_cursor: usize,
    /// Analyzer state.
    pub analyzer: AnalyzerView,
    /// The Windows storage reports.
    pub system: Load<SystemView>,
    /// Cursor on the System screen.
    pub system_cursor: usize,
    /// Set when the program should end.
    pub quit: bool,
    /// Click targets recorded by the last draw.
    pub hits: RefCell<Vec<(Rect, Hit)>>,
    /// Where the start-up removal of expired undo items is.
    pub startup_purge: StartupPurge,
    /// What the start-up removal did, shown on Home.
    pub startup_note: Option<String>,
}

impl App {
    /// A new app at the Home screen. Call [`App::start`] for the first commands.
    #[must_use]
    pub fn new(theme: Theme, now: i64, size: (u16, u16)) -> App {
        App {
            theme,
            now,
            size,
            tick: 0,
            screen: Screen::Home,
            focus: Focus::Main,
            overlay: None,
            toast: None,
            overview: Load::Idle,
            scan: Load::Idle,
            found: Load::Idle,
            library: Load::Idle,
            clean: CleanView::default(),
            plan: None,
            run: None,
            results: None,
            history: HistoryView::default(),
            settings_cursor: 0,
            analyzer: AnalyzerView::default(),
            system: Load::Idle,
            system_cursor: 0,
            quit: false,
            hits: RefCell::new(Vec::new()),
            startup_purge: StartupPurge::NotYet,
            startup_note: None,
        }
    }

    /// The first things to load.
    pub fn start(&mut self) -> Vec<Cmd> {
        self.overview = Load::Loading;
        self.scan = Load::Loading;
        self.found = Load::Loading;
        self.library = Load::Loading;
        vec![Cmd::LoadOverview, Cmd::Scan, Cmd::Found, Cmd::LoadLibrary]
    }

    /// True when the terminal is too small for the real screens.
    #[must_use]
    pub fn too_small(&self) -> bool {
        self.size.0 < MIN_WIDTH || self.size.1 < MIN_HEIGHT
    }

    // ---- reading the state -------------------------------------------------------------

    /// What the scan said about a rule.
    #[must_use]
    pub fn scan_of(&self, id: &str) -> Option<&lw_engine::RuleReport> {
        self.scan.ready()?.rules.iter().find(|r| r.id == id)
    }

    /// Files and bytes the scan found for a rule (zero when it was not scanned).
    #[must_use]
    pub fn found_in(&self, id: &str) -> (u64, u64) {
        match self.scan_of(id).map(|r| &r.status) {
            Some(Status::Scanned {
                files,
                folders,
                bytes,
                ..
            }) => (files + folders, *bytes),
            _ => (0, 0),
        }
    }

    /// True when the rule can be ticked for a clean right now.
    #[must_use]
    pub fn selectable(&self, rule: &RuleInfo) -> bool {
        rule.enabled && rule.mode != Mode::Off && self.found_in(&rule.id).0 > 0
    }

    /// The rows of the Clean list, after the filter and the order.
    #[must_use]
    pub fn clean_rows(&self) -> Vec<CleanRow> {
        let mut rows = Vec::new();
        let filter = self.clean.filter.to_lowercase();
        if let Some(overview) = self.overview.ready() {
            let mut groups: Vec<&str> = Vec::new();
            for rule in &overview.rules {
                if !groups.contains(&rule.group.as_str()) {
                    groups.push(&rule.group);
                }
            }
            for group in groups {
                let mut members: Vec<usize> = overview
                    .rules
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| {
                        r.group == group
                            && (filter.is_empty() || r.name.to_lowercase().contains(&filter))
                    })
                    .map(|(i, _)| i)
                    .collect();
                if members.is_empty() {
                    continue;
                }
                if self.clean.by_name {
                    members.sort_by(|a, b| overview.rules[*a].name.cmp(&overview.rules[*b].name));
                } else {
                    members.sort_by_key(|i| {
                        std::cmp::Reverse(self.found_in(&overview.rules[*i].id).1)
                    });
                }
                rows.push(CleanRow::Group(group.to_string()));
                rows.extend(members.into_iter().map(CleanRow::Rule));
            }
        }
        if let Some(found) = self.found.ready() {
            let members: Vec<usize> = found
                .folders
                .iter()
                .enumerate()
                .filter(|(_, f)| {
                    filter.is_empty()
                        || f.app.to_lowercase().contains(&filter)
                        || f.path.to_lowercase().contains(&filter)
                })
                .map(|(i, _)| i)
                .collect();
            if !members.is_empty() {
                rows.push(CleanRow::FoundHead);
                rows.extend(members.into_iter().map(CleanRow::Found));
            }
        }
        rows
    }

    /// The rows of the Settings list.
    #[must_use]
    pub fn settings_rows(&self) -> Vec<SettingsRow> {
        let mut rows = Vec::new();
        if let Some(o) = self.overview.ready() {
            rows.extend((0..o.rules.len()).map(SettingsRow::Rule));
            rows.push(SettingsRow::Days);
            rows.extend((0..o.exclusions.len()).map(SettingsRow::Exclusion));
            rows.extend((0..o.remembered.len()).map(SettingsRow::Remembered));
        }
        rows.push(SettingsRow::AddExclusion);
        rows.push(SettingsRow::Contrast);
        rows
    }

    /// The number of rows the History screen shows in its current tab.
    #[must_use]
    pub fn history_len(&self) -> usize {
        match (self.history.tab, self.library.ready()) {
            (HistoryTab::Sessions, Some(l)) => l.sessions.len(),
            (HistoryTab::Waiting, Some(l)) => l.waiting.len(),
            _ => 0,
        }
    }

    // ---- update ------------------------------------------------------------------------

    /// Applies one message and returns the work to start.
    pub fn update(&mut self, msg: Msg) -> Vec<Cmd> {
        match msg {
            Msg::Tick => {
                self.tick += 1;
                Vec::new()
            }
            Msg::Resize(w, h) => {
                self.size = (w, h);
                Vec::new()
            }
            Msg::Reply(reply) => self.on_reply(reply),
            Msg::Mouse(mouse) => self.on_mouse(mouse),
            Msg::Key(key) => {
                if key.kind != KeyEventKind::Press {
                    return Vec::new();
                }
                self.toast = None;
                self.on_key(key)
            }
        }
    }

    fn on_reply(&mut self, reply: Reply) -> Vec<Cmd> {
        let mut cmds = Vec::new();
        match reply {
            Reply::Overview(r) => {
                self.overview = ready_or_failed(r);
                // Once per start: remove undo items older than the user's keep time. Skipped when
                // the settings have any problem, because then the keep time is a guess (S7).
                if self.startup_purge == StartupPurge::NotYet
                    && let Some(o) = self.overview.ready()
                    && o.problems.is_empty()
                {
                    self.startup_purge = StartupPurge::Asked;
                    cmds.push(Cmd::Purge(PurgeScope::Expired(o.quarantine_days)));
                }
            }
            Reply::Scan(r) => {
                self.scan = ready_or_failed(r);
                self.forget_vanished_selection();
            }
            Reply::Found(r) => {
                self.found = ready_or_failed(r);
                let known: BTreeSet<String> = self
                    .found
                    .ready()
                    .map(|f| f.folders.iter().map(|d| d.path.clone()).collect())
                    .unwrap_or_default();
                self.clean.found_selected.retain(|p| known.contains(p));
            }
            Reply::Library(r) => self.library = ready_or_failed(r),
            Reply::System(r) => {
                self.system = ready_or_failed(r);
                self.system_cursor = self.system_cursor.min(self.system_len().saturating_sub(1));
            }
            Reply::SystemStarted(Ok(message)) => self.toast = Some(message),
            Reply::Plan(Ok(plan)) => self.open_plan(PlanKind::Rules(plan)),
            Reply::PlanFound(Ok(plan)) => self.open_plan(PlanKind::Found(plan)),
            Reply::Progress(p) => {
                if let Some(run) = &mut self.run {
                    run.progress = Some(p);
                }
            }
            Reply::RunDone(Ok(report)) => {
                self.run = None;
                if report.rules.iter().any(|r| r.id == "analyzer") {
                    self.analyzer.stale = true;
                }
                self.results = Some(ResultsView {
                    report,
                    details: false,
                });
                self.screen = Screen::Results;
                self.focus = Focus::Main;
                self.plan = None;
                self.clean.selected.clear();
                self.clean.found_selected.clear();
                self.scan = Load::Loading;
                self.library = Load::Loading;
                cmds.extend([Cmd::Scan, Cmd::LoadLibrary, Cmd::Found]);
                self.found = Load::Loading;
            }
            Reply::RunDone(Err(e)) => {
                self.run = None;
                self.screen = Screen::Clean;
                self.toast = Some(format!("{} {e}", s::RUN_FAILED));
                self.scan = Load::Loading;
                cmds.push(Cmd::Scan);
            }
            Reply::Restored(Ok(items)) => {
                let back = items.iter().filter(|i| i.status == "restored").count();
                self.toast = Some(s::restored_toast(back, items.len() - back));
                self.library = Load::Loading;
                self.scan = Load::Loading;
                cmds.extend([Cmd::LoadLibrary, Cmd::Scan]);
            }
            Reply::Purged(Err(e)) if self.startup_purge == StartupPurge::Asked => {
                // The quiet start-up removal failed; say nothing now, a later manual one speaks.
                self.startup_purge = StartupPurge::Done;
                let _ = e;
            }
            Reply::Plan(Err(e))
            | Reply::PlanFound(Err(e))
            | Reply::SystemStarted(Err(e))
            | Reply::Restored(Err(e))
            | Reply::Purged(Err(e))
            | Reply::Changed(Err(e)) => {
                self.toast = Some(e);
            }
            Reply::Purged(Ok(report)) if self.startup_purge == StartupPurge::Asked => {
                self.startup_purge = StartupPurge::Done;
                if report.purged > 0 {
                    self.startup_note = Some(s::startup_purged(report.purged));
                    self.library = Load::Loading;
                    cmds.push(Cmd::LoadLibrary);
                }
            }
            Reply::Purged(Ok(report)) => {
                self.toast = Some(s::purged_toast(report.purged, report.left));
                self.library = Load::Loading;
                cmds.push(Cmd::LoadLibrary);
            }
            Reply::AnalyzeProgress(p) => {
                if self.analyzer.state.is_loading() {
                    self.analyzer.progress = Some(p);
                }
            }
            Reply::Analyzed(r) => self.on_analyzed(r),
            Reply::DeletePlan(r) => self.on_delete_plan(r),
            Reply::Changed(Ok(overview)) => {
                // A switch in Settings changes what the System screen may start.
                if !self.system.is_loading() {
                    self.system = Load::Idle;
                }
                self.overview = Load::Ready(overview);
                self.toast = Some(s::SAVED.to_string());
                self.scan = Load::Loading;
                self.found = Load::Loading;
                cmds.extend([Cmd::Scan, Cmd::Found]);
            }
        }
        self.snap_clean_cursor();
        cmds
    }

    /// Keeps the Clean cursor on a real row, never on a group heading.
    fn snap_clean_cursor(&mut self) {
        let rows = self.clean_rows();
        let real = |r: &CleanRow| !matches!(r, CleanRow::Group(_) | CleanRow::FoundHead);
        if rows.get(self.clean.cursor).is_some_and(real) {
            return;
        }
        let after = rows
            .iter()
            .skip(self.clean.cursor)
            .position(real)
            .map(|p| p + self.clean.cursor);
        let before = rows.iter().position(real);
        self.clean.cursor = after.or(before).unwrap_or(0);
    }

    fn forget_vanished_selection(&mut self) {
        let usable: BTreeSet<String> = match self.overview.ready() {
            Some(o) => o
                .rules
                .iter()
                .filter(|r| self.selectable(r))
                .map(|r| r.id.clone())
                .collect(),
            None => return,
        };
        self.clean.selected.retain(|id| usable.contains(id));
    }

    fn open_plan(&mut self, kind: PlanKind) {
        let (rows, effective) = match &kind {
            PlanKind::Rules(plan) => (
                plan.rules
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| r.files + r.folders > 0)
                    .map(|(i, _)| i)
                    .collect::<Vec<_>>(),
                Some(plan.clone()),
            ),
            PlanKind::Found(plan) => ((0..plan.folders.len()).collect(), None),
        };
        if rows.is_empty() {
            self.toast = Some(s::NOTHING_TO_CLEAN.to_string());
            return;
        }
        self.plan = Some(PlanView {
            kind,
            effective,
            rows,
            cursor: 0,
            expanded: None,
            entries: Vec::new(),
            entry_cursor: 0,
            unchecked: HashSet::new(),
            large_confirmed: false,
        });
        self.screen = Screen::Plan;
        self.focus = Focus::Main;
    }

    // ---- mouse -------------------------------------------------------------------------

    fn on_mouse(&mut self, mouse: MouseEvent) -> Vec<Cmd> {
        // While a clean runs the only control is Esc; a stray click must not leave the screen.
        if self.too_small() || self.overlay.is_some() || self.screen == Screen::Run {
            return Vec::new();
        }
        match mouse.kind {
            MouseEventKind::ScrollDown => self.move_cursor(1),
            MouseEventKind::ScrollUp => self.move_cursor(-1),
            MouseEventKind::Down(MouseButton::Left) => {
                let hit = self
                    .hits
                    .borrow()
                    .iter()
                    .find(|(r, _)| {
                        mouse.column >= r.x
                            && mouse.column < r.x + r.width
                            && mouse.row >= r.y
                            && mouse.row < r.y + r.height
                    })
                    .map(|(_, h)| *h);
                match hit {
                    Some(Hit::Sidebar(screen)) => return self.go(screen),
                    Some(Hit::Row(row)) => self.set_cursor(row),
                    None => {}
                }
            }
            _ => {}
        }
        Vec::new()
    }

    // ---- keys --------------------------------------------------------------------------

    fn on_key(&mut self, key: KeyEvent) -> Vec<Cmd> {
        let ctrl_c =
            key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl_c {
            return self.interrupt();
        }
        if self.too_small() {
            return if matches!(key.code, KeyCode::Char('q') | KeyCode::Esc) {
                self.quit = true;
                vec![Cmd::Quit]
            } else {
                Vec::new()
            };
        }
        if self.overlay.is_some() {
            return self.on_overlay_key(key);
        }
        match key.code {
            KeyCode::Char('?') => {
                self.overlay = Some(Overlay::Help);
                return Vec::new();
            }
            KeyCode::Tab if self.screen != Screen::Run => {
                self.focus = if self.focus == Focus::Sidebar {
                    Focus::Main
                } else {
                    Focus::Sidebar
                };
                return Vec::new();
            }
            _ => {}
        }
        if self.focus == Focus::Sidebar {
            return self.on_sidebar_key(key);
        }
        if let KeyCode::Char(c @ '1'..='6') = key.code
            && !matches!(self.screen, Screen::Run)
        {
            let n = usize::from(c as u8 - b'1');
            return self.go(SIDEBAR[n]);
        }
        match self.screen {
            Screen::Home => self.home_key(key),
            Screen::Clean => self.clean_key(key),
            Screen::Plan => self.plan_key(key),
            Screen::Run => self.run_key(key),
            Screen::Results => self.results_key(key),
            Screen::History => self.history_key(key),
            Screen::Settings => self.settings_key(key),
            Screen::Analyzer => self.analyzer_key(key),
            Screen::System => self.system_key(key),
        }
    }

    /// Ctrl+C: stop a running clean first; otherwise leave.
    fn interrupt(&mut self) -> Vec<Cmd> {
        if self.screen == Screen::Run {
            return self.cancel_run();
        }
        self.quit = true;
        vec![Cmd::Quit]
    }

    fn cancel_run(&mut self) -> Vec<Cmd> {
        match &mut self.run {
            Some(run) if !run.cancelling => {
                run.cancelling = true;
                vec![Cmd::Cancel]
            }
            _ => Vec::new(),
        }
    }

    fn go(&mut self, screen: Screen) -> Vec<Cmd> {
        self.screen = screen;
        self.focus = Focus::Main;
        if screen == Screen::History && !self.library.is_loading() {
            self.library = Load::Loading;
            return vec![Cmd::LoadLibrary];
        }
        if screen == Screen::System && matches!(self.system, Load::Idle | Load::Failed(_)) {
            self.system = Load::Loading;
            return vec![Cmd::LoadSystem];
        }
        Vec::new()
    }

    fn on_sidebar_key(&mut self, key: KeyEvent) -> Vec<Cmd> {
        let at = SIDEBAR.iter().position(|s| *s == self.screen).unwrap_or(0);
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.screen = SIDEBAR[at.saturating_sub(1)];
                Vec::new()
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.screen = SIDEBAR[(at + 1).min(SIDEBAR.len() - 1)];
                Vec::new()
            }
            KeyCode::Enter | KeyCode::Right => self.go(self.screen),
            KeyCode::Char('q') | KeyCode::Esc => {
                self.focus = Focus::Main;
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn home_key(&mut self, key: KeyEvent) -> Vec<Cmd> {
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => {
                self.quit = true;
                vec![Cmd::Quit]
            }
            KeyCode::Enter | KeyCode::Char('c') => {
                self.go(Screen::Clean);
                self.select_all_of_tier(Some(lw_core::Tier::Safe));
                Vec::new()
            }
            KeyCode::Char('r') => self.rescan(),
            KeyCode::Char('h') => self.go(Screen::History),
            KeyCode::Char('v') => {
                self.history.tab = HistoryTab::Waiting;
                self.history.cursor = 0;
                self.go(Screen::History)
            }
            KeyCode::Char('f') => self.ask_purge_all(),
            KeyCode::Char('a') => self.go(Screen::Analyzer),
            _ => Vec::new(),
        }
    }

    fn rescan(&mut self) -> Vec<Cmd> {
        self.scan = Load::Loading;
        self.found = Load::Loading;
        vec![Cmd::Scan, Cmd::Found]
    }

    fn ask_purge_all(&mut self) -> Vec<Cmd> {
        let waiting = self.library.ready().map_or(0, |l| l.waiting.len());
        if waiting == 0 {
            self.toast = Some(s::UNDO_STORE_EMPTY.to_string());
        } else {
            self.overlay = Some(Overlay::Confirm(Confirm {
                title: s::PURGE_TITLE.to_string(),
                body: s::purge_body(waiting),
                action: ConfirmAction::PurgeAll,
            }));
        }
        Vec::new()
    }

    fn select_all_of_tier(&mut self, tier: Option<lw_core::Tier>) {
        let Some(overview) = self.overview.ready() else {
            return;
        };
        let picked: Vec<String> = overview
            .rules
            .iter()
            .filter(|r| self.selectable(r) && tier.is_none_or(|t| r.tier == t))
            .map(|r| r.id.clone())
            .collect();
        self.clean.selected = picked.into_iter().collect();
        self.clean.found_selected.clear();
    }

    // ---- Clean -------------------------------------------------------------------------

    fn clean_key(&mut self, key: KeyEvent) -> Vec<Cmd> {
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.move_cursor(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_cursor(1),
            KeyCode::Char(' ') => self.toggle_clean_row(),
            KeyCode::Char('a') => self.select_all_of_tier(None),
            KeyCode::Char('n') => {
                self.clean.selected.clear();
                self.clean.found_selected.clear();
            }
            KeyCode::Char('m') => return self.cycle_mode_at_cursor(),
            KeyCode::Char('s') => self.clean.by_name = !self.clean.by_name,
            KeyCode::Char('/') => {
                self.overlay = Some(Overlay::Input(InputState {
                    purpose: InputPurpose::Filter,
                    title: s::FILTER_TITLE.to_string(),
                    text: self.clean.filter.clone(),
                }));
            }
            KeyCode::Char('r') => return self.rescan(),
            KeyCode::Char('R') => return self.toggle_remember(),
            KeyCode::Enter => self.open_detail(),
            KeyCode::Char('c') => return self.start_plan(),
            KeyCode::Char('q') | KeyCode::Esc => {
                if self.clean.filter.is_empty() {
                    self.screen = Screen::Home;
                } else {
                    self.clean.filter.clear();
                    self.clean.cursor = 0;
                }
            }
            _ => {}
        }
        Vec::new()
    }

    fn toggle_clean_row(&mut self) {
        let rows = self.clean_rows();
        match rows.get(self.clean.cursor) {
            Some(CleanRow::Rule(i)) => {
                let Some(rule) = self.overview.ready().and_then(|o| o.rules.get(*i)) else {
                    return;
                };
                let (id, ok) = (rule.id.clone(), self.selectable(rule));
                if !ok {
                    self.toast = Some(s::CANNOT_TICK.to_string());
                } else if !self.clean.selected.remove(&id) {
                    self.clean.selected.insert(id);
                }
            }
            Some(CleanRow::Found(i)) => {
                let Some(path) = self
                    .found
                    .ready()
                    .and_then(|f| f.folders.get(*i))
                    .map(|f| f.path.clone())
                else {
                    return;
                };
                if !self.clean.found_selected.remove(&path) {
                    self.clean.found_selected.insert(path);
                }
            }
            _ => {}
        }
    }

    /// `R` on a found folder: keep offering it (or stop). It stays Ask-only; its files always go
    /// to the undo store.
    fn toggle_remember(&mut self) -> Vec<Cmd> {
        let rows = self.clean_rows();
        let Some(CleanRow::Found(i)) = rows.get(self.clean.cursor) else {
            self.toast = Some(s::REMEMBER_HINT.to_string());
            return Vec::new();
        };
        let Some(folder) = self.found.ready().and_then(|f| f.folders.get(*i)) else {
            return Vec::new();
        };
        let path = folder.path.clone();
        vec![Cmd::Change(if folder.remembered {
            SettingsChange::Forget(path)
        } else {
            SettingsChange::Remember(path)
        })]
    }

    fn cycle_mode_at_cursor(&mut self) -> Vec<Cmd> {
        let rows = self.clean_rows();
        let Some(CleanRow::Rule(i)) = rows.get(self.clean.cursor) else {
            return Vec::new();
        };
        self.cycle_mode(*i)
    }

    fn cycle_mode(&mut self, rule_index: usize) -> Vec<Cmd> {
        let Some(rule) = self.overview.ready().and_then(|o| o.rules.get(rule_index)) else {
            return Vec::new();
        };
        let at = rule
            .allowed
            .iter()
            .position(|m| *m == rule.mode)
            .unwrap_or(0);
        if rule.can_opt_in {
            if rule.opted_in {
                // Switching off is always safe: no question.
                return vec![Cmd::Change(SettingsChange::OptIn {
                    rule: rule.id.clone(),
                    on: false,
                })];
            }
            self.overlay = Some(Overlay::Confirm(Confirm {
                title: s::OPT_IN_TITLE.to_string(),
                body: s::opt_in_body(&rule.name, rule.tier != lw_core::Tier::System),
                action: ConfirmAction::OptIn(rule.id.clone()),
            }));
            return Vec::new();
        }
        let next = rule.allowed[(at + 1) % rule.allowed.len()];
        if next == rule.mode {
            self.toast = Some(s::ONLY_ONE_MODE.to_string());
            return Vec::new();
        }
        vec![Cmd::Change(SettingsChange::Mode {
            rule: rule.id.clone(),
            mode: next,
        })]
    }

    fn open_detail(&mut self) {
        let rows = self.clean_rows();
        let (title, body) = match rows.get(self.clean.cursor) {
            Some(CleanRow::Rule(i)) => match self.overview.ready().and_then(|o| o.rules.get(*i)) {
                Some(rule) => (
                    rule.name.clone(),
                    s::rule_detail(rule, self.found_in(&rule.id)),
                ),
                None => return,
            },
            Some(CleanRow::Found(i)) => match self.found.ready().and_then(|f| f.folders.get(*i)) {
                Some(f) => (f.app.clone(), s::found_detail(f)),
                None => return,
            },
            _ => return,
        };
        self.overlay = Some(Overlay::Detail { title, body });
    }

    fn start_plan(&mut self) -> Vec<Cmd> {
        let rules: Vec<String> = self.clean.selected.iter().cloned().collect();
        let found: Vec<String> = self.clean.found_selected.iter().cloned().collect();
        match (rules.is_empty(), found.is_empty()) {
            (true, true) => {
                self.toast = Some(s::TICK_SOMETHING.to_string());
                Vec::new()
            }
            (false, false) => {
                self.toast = Some(s::NOT_BOTH.to_string());
                Vec::new()
            }
            (false, true) => vec![Cmd::Plan(rules)],
            (true, false) => vec![Cmd::PlanFound(found)],
        }
    }

    // ---- cursor ------------------------------------------------------------------------

    fn set_cursor(&mut self, row: usize) {
        match self.screen {
            Screen::Clean => {
                let rows = self.clean_rows();
                if row < rows.len()
                    && !matches!(rows[row], CleanRow::Group(_) | CleanRow::FoundHead)
                {
                    self.clean.cursor = row;
                }
            }
            Screen::Plan => {
                if let Some(plan) = &mut self.plan {
                    if plan.expanded.is_some() {
                        plan.entry_cursor = row.min(plan.entries.len().saturating_sub(1));
                    } else {
                        plan.cursor = row.min(plan.rows.len().saturating_sub(1));
                    }
                }
            }
            Screen::History => self.history.cursor = row.min(self.history_len().saturating_sub(1)),
            Screen::Settings => {
                self.settings_cursor = row.min(self.settings_rows().len().saturating_sub(1));
            }
            Screen::Analyzer => self.analyzer_set(row),
            Screen::System => self.system_set(row),
            _ => {}
        }
    }

    fn move_cursor(&mut self, delta: isize) {
        match self.screen {
            Screen::Clean => {
                let rows = self.clean_rows();
                let selectable =
                    |r: &CleanRow| !matches!(r, CleanRow::Group(_) | CleanRow::FoundHead);
                let mut at = self.clean.cursor.min(rows.len().saturating_sub(1));
                loop {
                    let next = at.checked_add_signed(delta).filter(|n| *n < rows.len());
                    if let Some(n) = next {
                        at = n;
                        if selectable(&rows[n]) {
                            self.clean.cursor = n;
                            break;
                        }
                    } else {
                        // Nothing selectable further on: stay, unless the cursor sits on a
                        // heading, in which case land on the first real row.
                        if !rows.get(self.clean.cursor).is_some_and(selectable)
                            && let Some(first) = rows.iter().position(selectable)
                        {
                            self.clean.cursor = first;
                        }
                        break;
                    }
                }
            }
            Screen::Plan => {
                if let Some(plan) = &mut self.plan {
                    if plan.expanded.is_some() {
                        plan.entry_cursor = step(plan.entry_cursor, delta, plan.entries.len());
                    } else {
                        plan.cursor = step(plan.cursor, delta, plan.rows.len());
                    }
                }
            }
            Screen::History => {
                self.history.cursor = step(self.history.cursor, delta, self.history_len());
            }
            Screen::Settings => {
                self.settings_cursor =
                    step(self.settings_cursor, delta, self.settings_rows().len());
            }
            Screen::Analyzer => self.analyzer_move(delta),
            Screen::System => self.system_move(delta),
            _ => {}
        }
    }

    // ---- Plan --------------------------------------------------------------------------

    fn plan_key(&mut self, key: KeyEvent) -> Vec<Cmd> {
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.move_cursor(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_cursor(1),
            KeyCode::Right | KeyCode::Char('l') => self.expand_plan_row(),
            KeyCode::Left | KeyCode::Char('h') => {
                if let Some(plan) = &mut self.plan {
                    plan.expanded = None;
                }
            }
            KeyCode::Char(' ') => self.toggle_plan_entry(),
            KeyCode::Enter => return self.confirm_plan(),
            KeyCode::Char('q') | KeyCode::Esc => {
                let collapsed = self
                    .plan
                    .as_mut()
                    .is_some_and(|p| p.expanded.take().is_some());
                if !collapsed {
                    self.plan = None;
                    self.screen = Screen::Clean;
                }
            }
            _ => {}
        }
        Vec::new()
    }

    fn expand_plan_row(&mut self) {
        let Some(plan) = &mut self.plan else { return };
        let PlanKind::Rules(original) = &plan.kind else {
            return;
        };
        let Some(&rule_index) = plan.rows.get(plan.cursor) else {
            return;
        };
        plan.entries = original.rules[rule_index].entries();
        plan.expanded = Some(rule_index);
        plan.entry_cursor = 0;
    }

    fn toggle_plan_entry(&mut self) {
        let Some(plan) = &mut self.plan else { return };
        let (Some(rule_index), PlanKind::Rules(original)) = (plan.expanded, &plan.kind) else {
            return;
        };
        if plan.entry_cursor >= plan.entries.len() {
            return;
        }
        let key = (original.rules[rule_index].id.clone(), plan.entry_cursor);
        if !plan.unchecked.remove(&key) {
            plan.unchecked.insert(key);
        }
        plan.effective = Some(original.without_items(&plan.unchecked));
        // A new selection is a new decision: the large-run confirmation does not carry over.
        plan.large_confirmed = false;
    }

    fn confirm_plan(&mut self) -> Vec<Cmd> {
        let Some(plan) = &self.plan else {
            return Vec::new();
        };
        match &plan.kind {
            PlanKind::Found(found) => {
                let job = RunJob::Found(found.clone());
                self.begin_run(job, true)
            }
            PlanKind::Rules(_) => {
                let Some(effective) = &plan.effective else {
                    return Vec::new();
                };
                if effective.is_empty() {
                    self.toast = Some(s::NOTHING_LEFT.to_string());
                    return Vec::new();
                }
                let large = effective.large_rules();
                if !large.is_empty() && !plan.large_confirmed {
                    self.overlay = Some(Overlay::Confirm(Confirm {
                        title: s::LARGE_TITLE.to_string(),
                        body: s::large_body(&large),
                        action: ConfirmAction::AllowLarge,
                    }));
                    return Vec::new();
                }
                let job = RunJob::Rules {
                    plan: effective.clone(),
                    confirmed_large: if plan.large_confirmed {
                        large
                    } else {
                        Vec::new()
                    },
                };
                self.begin_run(job, false)
            }
        }
    }

    fn begin_run(&mut self, job: RunJob, found: bool) -> Vec<Cmd> {
        let total_items = match &job {
            RunJob::Rules { plan, .. } => plan.rules.iter().map(|r| r.files + r.folders).sum(),
            RunJob::Found(plan) => plan.folders.iter().map(|f| f.folder.files).sum(),
            RunJob::Delete(plan) => plan.files,
        };
        self.run = Some(RunView {
            progress: None,
            cancelling: false,
            found,
            total_items,
        });
        self.screen = Screen::Run;
        vec![Cmd::Run(job)]
    }

    // ---- Run & Results -----------------------------------------------------------------

    fn run_key(&mut self, key: KeyEvent) -> Vec<Cmd> {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q' | 'c') => self.cancel_run(),
            _ => Vec::new(),
        }
    }

    fn results_key(&mut self, key: KeyEvent) -> Vec<Cmd> {
        match key.code {
            KeyCode::Enter | KeyCode::Char('d') => {
                if let Some(r) = &mut self.results {
                    r.details = !r.details;
                }
            }
            KeyCode::Char('u') => {
                let Some(r) = &self.results else {
                    return Vec::new();
                };
                if r.report.quarantined_bytes == 0
                    && r.report.rules.iter().all(|x| x.quarantined == 0)
                {
                    self.toast = Some(s::NOTHING_TO_UNDO.to_string());
                } else {
                    self.overlay = Some(Overlay::Confirm(Confirm {
                        title: s::UNDO_TITLE.to_string(),
                        body: s::undo_body(&r.report.session),
                        action: ConfirmAction::UndoSession(r.report.session.clone()),
                    }));
                }
            }
            KeyCode::Char('f') => return self.ask_purge_all(),
            KeyCode::Char('q') | KeyCode::Esc => {
                self.results = None;
                self.screen = Screen::Clean;
            }
            _ => {}
        }
        Vec::new()
    }

    // ---- History -----------------------------------------------------------------------

    fn history_key(&mut self, key: KeyEvent) -> Vec<Cmd> {
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.move_cursor(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_cursor(1),
            KeyCode::Left | KeyCode::Right | KeyCode::Char('t') => {
                self.history.tab = match self.history.tab {
                    HistoryTab::Sessions => HistoryTab::Waiting,
                    HistoryTab::Waiting => HistoryTab::Sessions,
                };
                self.history.cursor = 0;
            }
            KeyCode::Char(' ') if self.history.tab == HistoryTab::Waiting => {
                if let Some(item) = self
                    .library
                    .ready()
                    .and_then(|l| l.waiting.get(self.history.cursor))
                {
                    let key = (item.session.clone(), item.n);
                    if !self.history.selected.remove(&key) {
                        self.history.selected.insert(key);
                    }
                }
            }
            KeyCode::Enter if self.history.tab == HistoryTab::Sessions => self.open_session(),
            KeyCode::Char('u') => return self.ask_restore(),
            KeyCode::Char('p') => return vec![Cmd::Purge(PurgeScope::Expired(self.keep_days()))],
            KeyCode::Char('x') => return self.ask_free_chosen(),
            KeyCode::Char('f') => return self.ask_purge_all(),
            KeyCode::Char('r') => {
                self.library = Load::Loading;
                return vec![Cmd::LoadLibrary];
            }
            KeyCode::Char('q') | KeyCode::Esc => self.screen = Screen::Home,
            _ => {}
        }
        Vec::new()
    }

    /// `x` on the History screen: free the ticked items, or the one under the cursor; on the
    /// Sessions tab, everything of that session still waiting. Always asks first.
    fn ask_free_chosen(&mut self) -> Vec<Cmd> {
        let Some(library) = self.library.ready() else {
            return Vec::new();
        };
        let chosen: Vec<&lw_engine::WaitingItem> = match self.history.tab {
            HistoryTab::Waiting if !self.history.selected.is_empty() => library
                .waiting
                .iter()
                .filter(|w| self.history.selected.contains(&(w.session.clone(), w.n)))
                .collect(),
            HistoryTab::Waiting => library
                .waiting
                .get(self.history.cursor)
                .into_iter()
                .collect(),
            HistoryTab::Sessions => match library.sessions.get(self.history.cursor) {
                Some(session) => library
                    .waiting
                    .iter()
                    .filter(|w| w.session == session.id)
                    .collect(),
                None => Vec::new(),
            },
        };
        if chosen.is_empty() {
            self.toast = Some(s::NOTHING_TO_FREE.to_string());
            return Vec::new();
        }
        let size: u64 = chosen.iter().map(|w| w.size).sum();
        let items = chosen.iter().map(|w| (w.session.clone(), w.n)).collect();
        self.overlay = Some(Overlay::Confirm(Confirm {
            title: s::FREE_TITLE.to_string(),
            body: s::free_body(chosen.len(), size),
            action: ConfirmAction::FreeItems(items),
        }));
        Vec::new()
    }

    fn keep_days(&self) -> u32 {
        self.overview
            .ready()
            .map_or(lw_engine::DEFAULT_RETENTION_DAYS, |o| o.quarantine_days)
    }

    fn open_session(&mut self) {
        let Some(library) = self.library.ready() else {
            return;
        };
        let Some(session) = library.sessions.get(self.history.cursor) else {
            return;
        };
        let waiting: Vec<_> = library
            .waiting
            .iter()
            .filter(|w| w.session == session.id)
            .collect();
        self.overlay = Some(Overlay::Detail {
            title: crate::fmt::session_label(&session.id),
            body: s::session_detail(session, &waiting),
        });
    }

    fn ask_restore(&mut self) -> Vec<Cmd> {
        let Some(library) = self.library.ready() else {
            return Vec::new();
        };
        match self.history.tab {
            HistoryTab::Waiting => {
                if self.history.selected.is_empty() {
                    self.toast = Some(s::TICK_ITEMS.to_string());
                    return Vec::new();
                }
                self.overlay = Some(Overlay::Confirm(Confirm {
                    title: s::RESTORE_TITLE.to_string(),
                    body: s::restore_body(self.history.selected.len()),
                    action: ConfirmAction::RestoreChosen,
                }));
            }
            HistoryTab::Sessions => {
                let Some(session) = library.sessions.get(self.history.cursor) else {
                    return Vec::new();
                };
                if session.quarantined == 0 {
                    self.toast = Some(s::NOTHING_TO_UNDO.to_string());
                    return Vec::new();
                }
                self.overlay = Some(Overlay::Confirm(Confirm {
                    title: s::UNDO_TITLE.to_string(),
                    body: s::undo_body(&session.id),
                    action: ConfirmAction::UndoSession(session.id.clone()),
                }));
            }
        }
        Vec::new()
    }

    // ---- Settings ----------------------------------------------------------------------

    fn settings_key(&mut self, key: KeyEvent) -> Vec<Cmd> {
        let rows = self.settings_rows();
        let row = rows.get(self.settings_cursor).cloned();
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.move_cursor(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_cursor(1),
            KeyCode::Char('m' | ' ') | KeyCode::Enter => match row {
                Some(SettingsRow::Rule(i)) => return self.cycle_mode(i),
                Some(SettingsRow::AddExclusion) => self.open_exclusion_input(),
                Some(SettingsRow::Remembered(i)) => {
                    let path = self
                        .overview
                        .ready()
                        .and_then(|o| o.remembered.get(i))
                        .cloned();
                    if let Some(path) = path {
                        return vec![Cmd::Change(SettingsChange::Forget(path))];
                    }
                }
                Some(SettingsRow::Contrast) => self.theme.high_contrast = !self.theme.high_contrast,
                _ => {}
            },
            KeyCode::Char('+' | '=' | 'l') | KeyCode::Right if row == Some(SettingsRow::Days) => {
                return self.change_days(1);
            }
            KeyCode::Char('-' | 'h') | KeyCode::Left if row == Some(SettingsRow::Days) => {
                return self.change_days(-1);
            }
            KeyCode::Char('a') => self.open_exclusion_input(),
            KeyCode::Char('q') | KeyCode::Esc => self.screen = Screen::Home,
            _ => {}
        }
        Vec::new()
    }

    fn change_days(&mut self, delta: i64) -> Vec<Cmd> {
        let current = i64::from(self.keep_days());
        let next = (current + delta).clamp(1, 90);
        if next == current {
            return Vec::new();
        }
        vec![Cmd::Change(SettingsChange::Days(
            u32::try_from(next).unwrap_or(7),
        ))]
    }

    fn open_exclusion_input(&mut self) {
        self.overlay = Some(Overlay::Input(InputState {
            purpose: InputPurpose::Exclusion,
            title: s::EXCLUDE_TITLE.to_string(),
            text: String::new(),
        }));
    }

    // ---- overlays ----------------------------------------------------------------------

    fn on_overlay_key(&mut self, key: KeyEvent) -> Vec<Cmd> {
        let Some(overlay) = self.overlay.take() else {
            return Vec::new();
        };
        match overlay {
            Overlay::Help | Overlay::Detail { .. } => {
                if !matches!(
                    key.code,
                    KeyCode::Esc | KeyCode::Char('q' | '?') | KeyCode::Enter
                ) {
                    self.overlay = Some(overlay);
                }
                Vec::new()
            }
            Overlay::Confirm(confirm) => match key.code {
                KeyCode::Char('y' | 'Y') => self.apply_confirm(confirm.action),
                KeyCode::Esc | KeyCode::Char('n' | 'N' | 'q') => Vec::new(),
                _ => {
                    self.overlay = Some(Overlay::Confirm(confirm));
                    Vec::new()
                }
            },
            Overlay::Input(mut input) => match key.code {
                KeyCode::Esc => Vec::new(),
                KeyCode::Enter => self.apply_input(&input),
                KeyCode::Backspace => {
                    input.text.pop();
                    self.overlay = Some(Overlay::Input(input));
                    Vec::new()
                }
                KeyCode::Char(c) => {
                    input.text.push(c);
                    self.overlay = Some(Overlay::Input(input));
                    Vec::new()
                }
                _ => {
                    self.overlay = Some(Overlay::Input(input));
                    Vec::new()
                }
            },
        }
    }

    fn apply_confirm(&mut self, action: ConfirmAction) -> Vec<Cmd> {
        match action {
            ConfirmAction::AllowLarge => {
                if let Some(plan) = &mut self.plan {
                    plan.large_confirmed = true;
                }
                self.confirm_plan()
            }
            ConfirmAction::UndoSession(session) => vec![Cmd::Restore {
                session,
                items: Vec::new(),
            }],
            ConfirmAction::RestoreChosen => {
                let mut by_session: Vec<(String, Vec<u64>)> = Vec::new();
                for (session, n) in &self.history.selected {
                    match by_session.iter_mut().find(|(s, _)| s == session) {
                        Some((_, items)) => items.push(*n),
                        None => by_session.push((session.clone(), vec![*n])),
                    }
                }
                self.history.selected.clear();
                by_session
                    .into_iter()
                    .map(|(session, items)| Cmd::Restore { session, items })
                    .collect()
            }
            ConfirmAction::DeletePicked => match self.analyzer.pending_delete.take() {
                Some(plan) => self.begin_run(RunJob::Delete(plan), true),
                None => Vec::new(),
            },
            ConfirmAction::OptIn(rule) => {
                vec![Cmd::Change(SettingsChange::OptIn { rule, on: true })]
            }
            ConfirmAction::PurgeAll => vec![Cmd::Purge(PurgeScope::All)],
            ConfirmAction::FreeItems(items) => {
                self.history.selected.clear();
                vec![Cmd::Free(items)]
            }
        }
    }

    fn apply_input(&mut self, input: &InputState) -> Vec<Cmd> {
        let text = input.text.trim().to_string();
        match input.purpose {
            InputPurpose::Filter => {
                self.clean.filter = text;
                self.clean.cursor = 0;
                self.move_cursor(1);
                Vec::new()
            }
            InputPurpose::AnalyzePath => self.apply_analyze_path(&text),
            InputPurpose::Exclusion => {
                if text.is_empty() {
                    Vec::new()
                } else {
                    vec![Cmd::Change(SettingsChange::Exclude(text))]
                }
            }
        }
    }
}

fn ready_or_failed<T>(r: Result<T, String>) -> Load<T> {
    match r {
        Ok(v) => Load::Ready(v),
        Err(e) => Load::Failed(e),
    }
}

/// Moves `at` by `delta` inside `0..len`.
fn step(at: usize, delta: isize, len: usize) -> usize {
    at.saturating_add_signed(delta).min(len.saturating_sub(1))
}
