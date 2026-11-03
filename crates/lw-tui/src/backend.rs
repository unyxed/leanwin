//! The engine as the screens see it: one trait, so the app can be tested without a disk.
//!
//! Why it exists: the UI thread must never block on I/O and must never touch the disk itself
//! (ARCHITECTURE section 9). Every call here may be slow, so the runner calls them on worker
//! threads. Two implementations exist: [`crate::real::RealBackend`] for this PC and the made-up
//! ones in tests.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use lw_core::Mode;
use lw_engine::{
    Analysis, DeletePlan, FoundPlan, FoundReport, Plan, Progress, PurgeReport, PurgeScope,
    RestoredItem, RunReport, ScanReport,
};

use crate::model::{AnalyzeProgress, Library, Overview, SystemAction, SystemView};

/// What a run should do.
#[derive(Debug, Clone)]
pub enum RunJob {
    /// A clean of catalog rules. `confirmed_large` are the rules the user explicitly allowed to
    /// be unusually large (SAFETY section 4).
    Rules {
        /// The plan, after unchecked items were taken out.
        plan: Plan,
        /// Rules the user confirmed as large.
        confirmed_large: Vec<String>,
    },
    /// A clean of found folders; the files go to the undo store.
    Found(FoundPlan),
    /// Something picked in the analyzer; the files go to the undo store.
    Delete(DeletePlan),
}

/// A change to the settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsChange {
    /// Set a rule's mode.
    Mode {
        /// Rule id.
        rule: String,
        /// New mode.
        mode: Mode,
    },
    /// Switch an unverified Windows cleanup on (after the user said they understand) or off.
    OptIn {
        /// Rule id.
        rule: String,
        /// On or off.
        on: bool,
    },
    /// Set the undo keep time in days.
    Days(u32),
    /// Protect one more folder.
    Exclude(String),
    /// Keep offering this found folder (it stays Ask-only; files go to the undo store).
    Remember(String),
    /// Stop offering a remembered folder.
    Forget(String),
}

/// Everything the app asks of the engine. Errors are plain words for the screen.
pub trait Backend: Send + Sync {
    /// Rules, drives, settings.
    fn overview(&self) -> Result<Overview, String>;
    /// Scans every rule (read-only).
    fn scan(&self) -> Result<ScanReport, String>;
    /// Looks for cache-like folders no rule covers (read-only).
    fn found(&self) -> Result<FoundReport, String>;
    /// Plans a clean of the named rules (read-only).
    fn plan(&self, rule_ids: &[String]) -> Result<Plan, String>;
    /// Plans a clean of found folders (read-only).
    fn plan_found(&self, paths: &[String]) -> Result<FoundPlan, String>;
    /// Plans moving a file or folder picked in the analyzer to the undo store (read-only).
    fn plan_delete(&self, path: &str) -> Result<DeletePlan, String>;
    /// Runs a job, reporting progress and stopping between batches when `cancel` is set.
    fn run(
        &self,
        job: RunJob,
        observer: &mut dyn FnMut(&Progress),
        cancel: &AtomicBool,
    ) -> Result<RunReport, String>;
    /// Past sessions and the undo store.
    fn library(&self) -> Result<Library, String>;
    /// Brings items back (`items` empty = the whole session).
    fn restore(&self, session: &str, items: &[u64]) -> Result<Vec<RestoredItem>, String>;
    /// Removes items from the undo store for good.
    fn purge(&self, scope: PurgeScope) -> Result<PurgeReport, String>;
    /// Removes exactly these items (session id, item number) from the undo store for good.
    fn free(&self, items: &[(String, u64)]) -> Result<PurgeReport, String>;
    /// Scans a drive or folder (read-only), reporting progress. Stopping early returns what was
    /// found so far, marked as cancelled.
    fn analyze(
        &self,
        path: &str,
        observer: &mut dyn FnMut(&AnalyzeProgress),
        cancel: &AtomicBool,
    ) -> Result<Arc<Analysis>, String>;
    /// Reads the Windows storage reports (read-only; can take a minute).
    fn system(&self) -> Result<SystemView, String>;
    /// Starts the administrator window for one cleanup. It shows its own plan and asks again;
    /// nothing is changed here. Returns a plain-words message for the screen.
    fn start_system_cleanup(&self, action: SystemAction) -> Result<String, String>;
    /// Saves a settings change and returns the new overview.
    fn change(&self, change: SettingsChange) -> Result<Overview, String>;
}
