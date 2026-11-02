//! Orchestration: scan, findings, plan, execute, with progress events and cancellation.
//!
//! Why it exists: the TUI and the CLI must behave identically, so both drive this one engine.
//! Also owns the elevation handoff. So far (M2) it can read the environment and scan the
//! catalog; cleaning arrives next.

use std::fmt;

use lw_catalog::Problem;

pub mod analyze;
pub mod clean;
pub mod doctor;
pub mod elevated;
pub mod env;
pub mod found;
pub mod handoff;
pub mod machine;
pub mod review;
pub mod scan;
pub mod settings;
pub mod system;
pub mod system_launch;
pub mod system_run;
pub mod system_state;
pub mod undo;

#[cfg(test)]
mod run_tests;
#[cfg(test)]
mod test_support;

pub use analyze::{
    Analysis, Entry, Group, Method, Summary, Totals, VolumeUse, analyze, analyze_with, summarize,
};
pub use clean::{
    CleanRequestError, ExitCode, LeftOut, Plan, PlanEntry, PlannedRule, Progress, Removal,
    RuleResult, RunReport, Runtime, Selection, build_plan, build_plan_with, plan_this_pc, run,
    run_observed, run_with, running_programs, session_id,
};
pub use doctor::{Check, DoctorReport, Level, doctor};
pub use env::{EnvError, Environment};
pub use found::{
    DEFAULT_MIN_BYTES, FoundError, FoundFolder, FoundPlan, FoundPlanFolder, FoundReport,
    found_report, plan_found, run_found,
};
pub use lw_catalog::embedded as embedded_catalog;
pub use lw_catalog::{Catalog, Kind, Tokens};
pub use lw_config::{ChangeError, Settings, allowed_modes, can_opt_in_unverified};
pub use lw_exec::{Done, Outcome};
pub use lw_features::now_filetime;
pub use lw_scan::treemap::{Cells, layout as treemap_layout};
pub use lw_scan::views::{
    Category, TypeRow, biggest_children, by_category, category_of, extension_of, largest_files,
};
pub use lw_scan::{Control, Options, ScanError};
pub use lw_scan::{Index, Info, NodeId};
pub use review::{
    DeleteError, DeletePlan, plan_delete, protection_of, protection_of_text, protection_words,
    run_delete,
};
pub use scan::{
    RuleReport, ScanReport, ScanRequest, ScanRequestError, SkipReport, Status, scan_catalog,
    scan_this_pc,
};
pub use settings::{
    SettingsError, add_exclusion, forget_found, remember_found, save as save_settings, set_mode,
    set_quarantine_days, set_unverified_optin,
};
pub use undo::{
    DEFAULT_RETENTION_DAYS, PurgeReport, PurgeScope, RestoreError, RestoreFailure, RestoredItem,
    SessionSummary, WaitingItem, history, purge, purge_items, restore, waiting_items,
};

/// Why an engine operation failed before it could produce an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    /// The built-in catalog is invalid (a bug in LeanWin, caught by its own tests).
    Catalog(Vec<Problem>),
    /// Windows could not describe this PC or the user's folders.
    Environment(EnvError),
    /// The request itself was wrong.
    Request(ScanRequestError),
    /// The clean request itself was wrong.
    Clean(CleanRequestError),
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EngineError::Catalog(problems) => {
                write!(
                    f,
                    "The built-in rule list is invalid ({} problems).",
                    problems.len()
                )
            }
            EngineError::Environment(e) => write!(f, "{e}"),
            EngineError::Request(e) => write!(f, "{e}"),
            EngineError::Clean(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for EngineError {}

/// One fixed drive and how full it is (read-only).
pub use lw_win::drives::DriveInfo;

/// The fixed drives of this PC; empty when Windows would not say.
#[must_use]
pub fn fixed_drives() -> Vec<DriveInfo> {
    lw_win::drives::fixed_drives().unwrap_or_default()
}

/// True when LeanWin runs with administrator rights; `false` also when Windows would not say.
#[must_use]
pub fn is_elevated() -> bool {
    lw_win::process::is_elevated().unwrap_or(false)
}
