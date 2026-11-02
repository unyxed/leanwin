//! The Analyzer screen's state and keys: pick a drive, watch the scan, then browse the result.
//!
//! Why it exists: `app.rs` is already the biggest file in the crate, and the analyzer has its own
//! small world (a scan result, a current folder, three views). It is a child module of `app` so
//! it can use the app's private helpers. Nothing here touches the disk: the scan runs through the
//! backend, and browsing only reads the finished index.

use std::sync::Arc;

use lw_engine::{
    Analysis, DeletePlan, NodeId, TypeRow, biggest_children, by_category, largest_files,
};
use ratatui::crossterm::event::{KeyCode, KeyEvent};

use super::{
    App, Cmd, Confirm, ConfirmAction, Focus, InputPurpose, InputState, Load, Overlay, Screen, step,
};
use crate::model::AnalyzeProgress;
use crate::strings as s;

/// How many files the "largest files" view lists (`PRODUCT.md` section 4.2).
const LARGEST: usize = 1000;

/// The views of a finished scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnalyzerTab {
    /// Folder by folder, biggest first.
    #[default]
    Folders,
    /// The same folder as rectangles whose areas follow the sizes.
    Map,
    /// The biggest single files.
    Largest,
    /// Space by kind of file.
    Types,
}

impl AnalyzerTab {
    /// True for the two views that show one folder's children.
    #[must_use]
    pub fn is_folder_view(self) -> bool {
        matches!(self, AnalyzerTab::Folders | AnalyzerTab::Map)
    }

    fn next(self) -> AnalyzerTab {
        match self {
            AnalyzerTab::Folders => AnalyzerTab::Map,
            AnalyzerTab::Map => AnalyzerTab::Largest,
            AnalyzerTab::Largest => AnalyzerTab::Types,
            AnalyzerTab::Types => AnalyzerTab::Folders,
        }
    }
}

/// State of the Analyzer screen.
#[derive(Debug, Default)]
pub struct AnalyzerView {
    /// `Idle`: choosing what to scan. `Loading`: scanning. `Ready`: browsing. `Failed`: the reason.
    pub state: Load<Arc<Analysis>>,
    /// Latest progress while scanning.
    pub progress: Option<AnalyzeProgress>,
    /// What is being (or was) scanned.
    pub target: String,
    /// True once the user asked to stop.
    pub cancelling: bool,
    /// The view shown.
    pub tab: AnalyzerTab,
    /// The folder shown in the Folders view.
    pub folder: NodeId,
    /// The folder's children, biggest first.
    pub folder_rows: Vec<NodeId>,
    /// The biggest files of the whole scan.
    pub largest: Vec<NodeId>,
    /// Space by kind of file.
    pub types: Vec<TypeRow>,
    /// Cursor over the current view's rows.
    pub cursor: usize,
    /// Cursor over the drives while choosing.
    pub picker: usize,
    /// What the open question will do when answered yes.
    pub pending_delete: Option<DeletePlan>,
    /// True after a removal: the numbers on screen no longer match the disk.
    pub stale: bool,
}

impl AnalyzerView {
    /// Rows in the current view.
    #[must_use]
    pub fn rows(&self) -> usize {
        match self.tab {
            AnalyzerTab::Folders | AnalyzerTab::Map => self.folder_rows.len(),
            AnalyzerTab::Largest => self.largest.len(),
            AnalyzerTab::Types => self.types.len(),
        }
    }

    /// The entry under the cursor in the Folders or Largest view.
    #[must_use]
    pub fn selected(&self) -> Option<NodeId> {
        match self.tab {
            AnalyzerTab::Folders | AnalyzerTab::Map => self.folder_rows.get(self.cursor).copied(),
            AnalyzerTab::Largest => self.largest.get(self.cursor).copied(),
            AnalyzerTab::Types => None,
        }
    }
}

/// `C:` and `c:/` mean the drive root; everything else is taken as typed.
fn normalize(text: &str) -> String {
    let text = text.trim().replace('/', "\\");
    if text.len() == 2 && text.ends_with(':') {
        format!("{text}\\")
    } else {
        text
    }
}

impl App {
    /// The drives offered for scanning, as root paths.
    #[must_use]
    pub fn analyzer_targets(&self) -> Vec<String> {
        self.overview.ready().map_or_else(Vec::new, |o| {
            o.drives
                .iter()
                .map(|d| format!("{}:\\", d.letter))
                .collect()
        })
    }

    /// Starts scanning `path`.
    pub(super) fn start_analysis(&mut self, path: &str) -> Vec<Cmd> {
        let path = normalize(path);
        if path.is_empty() {
            return Vec::new();
        }
        self.analyzer = AnalyzerView {
            state: Load::Loading,
            target: path.clone(),
            picker: self.analyzer.picker,
            ..AnalyzerView::default()
        };
        vec![Cmd::Analyze(path)]
    }

    /// The scan finished (or was stopped and returned what it had).
    pub(super) fn on_analyzed(&mut self, result: Result<Arc<Analysis>, String>) {
        self.analyzer.progress = None;
        self.analyzer.cancelling = false;
        match result {
            Ok(analysis) => {
                let index = &analysis.index;
                self.analyzer.folder = index.root();
                self.analyzer.folder_rows = biggest_children(index, index.root());
                self.analyzer.largest = largest_files(index, LARGEST, None, None);
                self.analyzer.types = by_category(index);
                self.analyzer.cursor = 0;
                self.analyzer.tab = AnalyzerTab::Folders;
                self.analyzer.state = Load::Ready(analysis);
            }
            Err(e) => self.analyzer.state = Load::Failed(e),
        }
    }

    /// Opens the text box for a folder path.
    fn ask_analyze_path(&mut self) {
        self.overlay = Some(Overlay::Input(InputState {
            purpose: InputPurpose::AnalyzePath,
            title: s::ANALYZE_PATH_TITLE.to_string(),
            text: String::new(),
        }));
    }

    pub(super) fn analyzer_move(&mut self, delta: isize) {
        if self.analyzer.state.ready().is_some() {
            self.analyzer.cursor = step(self.analyzer.cursor, delta, self.analyzer.rows());
        } else {
            self.analyzer.picker = step(self.analyzer.picker, delta, self.analyzer_targets().len());
        }
    }

    pub(super) fn analyzer_set(&mut self, row: usize) {
        if self.analyzer.state.ready().is_some() {
            self.analyzer.cursor = row.min(self.analyzer.rows().saturating_sub(1));
        } else {
            self.analyzer.picker = row.min(self.analyzer_targets().len().saturating_sub(1));
        }
    }

    pub(super) fn analyzer_key(&mut self, key: KeyEvent) -> Vec<Cmd> {
        match &self.analyzer.state {
            Load::Loading => self.analyzer_loading_key(key),
            Load::Ready(_) => self.analyzer_browse_key(key),
            Load::Idle | Load::Failed(_) => self.analyzer_pick_key(key),
        }
    }

    fn analyzer_loading_key(&mut self, key: KeyEvent) -> Vec<Cmd> {
        if matches!(key.code, KeyCode::Esc | KeyCode::Char('q')) && !self.analyzer.cancelling {
            self.analyzer.cancelling = true;
            return vec![Cmd::Cancel];
        }
        Vec::new()
    }

    fn analyzer_pick_key(&mut self, key: KeyEvent) -> Vec<Cmd> {
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.analyzer_move(-1),
            KeyCode::Down | KeyCode::Char('j') => self.analyzer_move(1),
            KeyCode::Enter => {
                if let Some(path) = self.analyzer_targets().get(self.analyzer.picker).cloned() {
                    return self.start_analysis(&path);
                }
            }
            KeyCode::Char('/' | 'p') => self.ask_analyze_path(),
            KeyCode::Char('q') | KeyCode::Esc => {
                self.screen = Screen::Home;
                self.focus = Focus::Main;
            }
            _ => {}
        }
        Vec::new()
    }

    fn analyzer_browse_key(&mut self, key: KeyEvent) -> Vec<Cmd> {
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.analyzer_move(-1),
            KeyCode::Down | KeyCode::Char('j') => self.analyzer_move(1),
            KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => self.analyzer_open(),
            KeyCode::Left | KeyCode::Backspace | KeyCode::Char('h' | 'u') => self.analyzer_up(),
            KeyCode::Char('d') => return self.analyzer_ask_delete(),
            KeyCode::Char('v') => {
                self.analyzer.tab = self.analyzer.tab.next();
                self.analyzer.cursor = 0;
            }
            KeyCode::Char('/' | 'p') => self.ask_analyze_path(),
            KeyCode::Char('n') => {
                self.analyzer.state = Load::Idle;
            }
            KeyCode::Char('r') => {
                let target = self.analyzer.target.clone();
                return self.start_analysis(&target);
            }
            KeyCode::Char('q') | KeyCode::Esc => {
                if self.analyzer.tab.is_folder_view()
                    && self.analyzer.folder != self.analysis_root()
                {
                    self.analyzer_up();
                } else {
                    self.screen = Screen::Home;
                    self.focus = Focus::Main;
                }
            }
            _ => {}
        }
        Vec::new()
    }

    /// `d`: plan moving the entry under the cursor to the undo store. A protected entry gets its
    /// reason instead, with no question asked.
    fn analyzer_ask_delete(&mut self) -> Vec<Cmd> {
        let Some(analysis) = self.analyzer.state.ready().cloned() else {
            return Vec::new();
        };
        let Some(id) = self.analyzer.selected() else {
            return Vec::new();
        };
        if let Some(why) = analysis.protection_of(id) {
            self.toast = Some(format!("{}{why}", s::ANALYZE_LOCKED));
            return Vec::new();
        }
        vec![Cmd::PlanDelete(analysis.index.path(id))]
    }

    /// The plan for the pick arrived: show it and ask.
    pub(super) fn on_delete_plan(&mut self, result: Result<DeletePlan, String>) {
        match result {
            Ok(plan) => {
                let days = self.overview.ready().map_or(7, |o| o.quarantine_days);
                self.overlay = Some(Overlay::Confirm(Confirm {
                    title: s::DELETE_TITLE.to_string(),
                    body: s::delete_body(&plan, days),
                    action: ConfirmAction::DeletePicked,
                }));
                self.analyzer.pending_delete = Some(plan);
            }
            Err(e) => self.toast = Some(e),
        }
    }

    fn analysis_root(&self) -> NodeId {
        self.analyzer.state.ready().map_or(0, |a| a.index.root())
    }

    /// Enter: go into a folder (Folders view) or show a file where it lives (Largest view).
    fn analyzer_open(&mut self) {
        let Some(analysis) = self.analyzer.state.ready().cloned() else {
            return;
        };
        let index = &analysis.index;
        let Some(id) = self.analyzer.selected() else {
            return;
        };
        match self.analyzer.tab {
            AnalyzerTab::Folders | AnalyzerTab::Map => {
                let info = index.info(id);
                if info.is_dir && !info.is_link && !info.is_cloud && !index.children(id).is_empty()
                {
                    self.analyzer.folder = id;
                    self.analyzer.folder_rows = biggest_children(index, id);
                    self.analyzer.cursor = 0;
                }
            }
            AnalyzerTab::Largest => {
                if let Some(parent) = index.parent(id) {
                    self.analyzer.tab = AnalyzerTab::Folders;
                    self.analyzer.folder = parent;
                    self.analyzer.folder_rows = biggest_children(index, parent);
                    self.analyzer.cursor = self
                        .analyzer
                        .folder_rows
                        .iter()
                        .position(|r| *r == id)
                        .unwrap_or(0);
                }
            }
            AnalyzerTab::Types => {}
        }
    }

    /// One folder up, leaving the cursor on the folder we came out of.
    fn analyzer_up(&mut self) {
        let Some(analysis) = self.analyzer.state.ready().cloned() else {
            return;
        };
        let index = &analysis.index;
        if !self.analyzer.tab.is_folder_view() {
            return;
        }
        let from = self.analyzer.folder;
        if let Some(parent) = index.parent(from) {
            self.analyzer.folder = parent;
            self.analyzer.folder_rows = biggest_children(index, parent);
            self.analyzer.cursor = self
                .analyzer
                .folder_rows
                .iter()
                .position(|r| *r == from)
                .unwrap_or(0);
        }
    }

    /// A typed path in the Analyzer's text box.
    pub(super) fn apply_analyze_path(&mut self, text: &str) -> Vec<Cmd> {
        self.start_analysis(text)
    }
}
