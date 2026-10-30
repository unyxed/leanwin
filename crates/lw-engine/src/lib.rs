//! Orchestration: scan, findings, plan, execute, with progress events and cancellation.
//!
//! Why it exists: the TUI and the CLI must behave identically, so both drive this one engine.
//! Also owns the elevation handoff. So far (M2) it can read the environment and scan the
//! catalog; cleaning arrives next.

use std::fmt;

use lw_catalog::Problem;

pub mod clean;
pub mod doctor;
pub mod env;
pub mod found;
pub mod scan;
pub mod settings;
pub mod undo;

#[cfg(test)]
mod test_support;

pub use clean::{
    CleanRequestError, ExitCode, LeftOut, Plan, PlannedRule, Removal, RuleResult, RunReport,
    Runtime, Selection, build_plan, build_plan_with, plan_this_pc, run, run_with, session_id,
};
pub use doctor::{Check, DoctorReport, Level, doctor};
pub use env::{EnvError, Environment};
pub use found::{
    DEFAULT_MIN_BYTES, FoundError, FoundFolder, FoundPlan, FoundPlanFolder, FoundReport,
    found_report, plan_found, run_found,
};
pub use lw_catalog::Catalog;
pub use lw_catalog::embedded as embedded_catalog;
pub use lw_config::{ChangeError, Settings, allowed_modes};
pub use lw_features::now_filetime;
pub use scan::{
    RuleReport, ScanReport, ScanRequest, ScanRequestError, SkipReport, Status, scan_catalog,
    scan_this_pc,
};
pub use settings::{
    SettingsError, add_exclusion, save as save_settings, set_mode, set_quarantine_days,
};
pub use undo::{
    DEFAULT_RETENTION_DAYS, PurgeReport, PurgeScope, RestoreError, RestoreFailure, RestoredItem,
    SessionSummary, WaitingItem, history, purge, restore, waiting_items,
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
