//! `leanwin doctor`: a read-only self-check.
//!
//! Why it exists: when something looks wrong, the owner (or a support conversation) needs one
//! place that says what LeanWin sees: which build this is and what it is allowed to touch, whether
//! it runs as administrator, whether the rule list is valid for this PC, and what is waiting in the
//! history and the undo store. It changes nothing.

use std::path::Path;

use lw_catalog::Catalog;
use lw_safety::Confinement;
use serde::Serialize;

use crate::env::Environment;
use crate::undo::{discover_drives, history, waiting_items};
use lw_exec::QuarantineRoots;

/// How serious a line is.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// All good.
    Ok,
    /// Worth knowing, not a problem.
    Note,
    /// Something is wrong and LeanWin will not act until it is fixed.
    Problem,
}

/// One line of the report.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Check {
    /// Short stable name, for scripts.
    pub id: &'static str,
    /// How serious it is.
    pub level: Level,
    /// What was found, in plain words.
    pub detail: String,
}

fn check(id: &'static str, level: Level, detail: impl Into<String>) -> Check {
    Check {
        id,
        level,
        detail: detail.into(),
    }
}

/// The whole report.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct DoctorReport {
    /// LeanWin's version.
    pub version: &'static str,
    /// One entry per check.
    pub checks: Vec<Check>,
}

impl DoctorReport {
    /// True when no check is a problem.
    #[must_use]
    pub fn healthy(&self) -> bool {
        self.checks.iter().all(|c| c.level != Level::Problem)
    }
}

/// What this build is allowed to touch (S16).
#[must_use]
pub fn build_check() -> Check {
    let dev = std::env::var("LEANWIN_DEV").is_ok_and(|v| v == "1");
    if Confinement::detect_sandbox().is_some() {
        check(
            "build",
            Level::Note,
            "Running inside Windows Sandbox: a disposable PC, so LeanWin may act anywhere in it.",
        )
    } else if Confinement::unconfined(dev).is_some() {
        check(
            "build",
            Level::Ok,
            "Release build: it can clean this PC, always through the safety checks.",
        )
    } else {
        check(
            "build",
            Level::Note,
            "Test build: it can only change files inside its own test folders, never your real ones.",
        )
    }
}

/// Whether LeanWin runs as administrator.
#[must_use]
pub fn admin_check() -> Check {
    match lw_win::process::is_elevated() {
        Ok(true) => check(
            "admin",
            Level::Note,
            "Running as administrator. The rules so far do not need it.",
        ),
        Ok(false) => check(
            "admin",
            Level::Ok,
            "Running as a normal user. The rules so far do not need administrator rights.",
        ),
        Err(e) => check(
            "admin",
            Level::Problem,
            format!("Windows would not say ({e})."),
        ),
    }
}

/// Whether the rule list is valid and usable on this PC.
#[must_use]
pub fn catalog_check(catalog: &Catalog, env: &Environment) -> Check {
    let enabled = catalog.rules().iter().filter(|r| r.enabled).count();
    let total = catalog.rules().len();
    let problems = catalog.check_roots(&env.tokens, &env.protected);
    if problems.is_empty() {
        check(
            "rules",
            Level::Ok,
            format!("{total} rules, {enabled} switched on; every folder they use is allowed."),
        )
    } else {
        check(
            "rules",
            Level::Problem,
            format!(
                "{} rule folder(s) point at protected places on this PC; those rules will not run.",
                problems.len()
            ),
        )
    }
}

/// Whether the settings file is understood.
#[must_use]
pub fn settings_check(catalog: &Catalog, env: &Environment) -> Check {
    let mut problems = env.settings.problems(catalog);
    problems.extend(env.exclusion_problems.iter().cloned());
    if problems.is_empty() {
        check(
            "settings",
            Level::Ok,
            format!(
                "Settings are fine. The undo store keeps things {} days.",
                env.settings.quarantine_days()
            ),
        )
    } else {
        check("settings", Level::Problem, problems.join(" "))
    }
}

/// What the journals say about past sessions.
#[must_use]
pub fn history_check(journal_dir: &Path) -> Check {
    match history(journal_dir) {
        Err(e) => check(
            "history",
            Level::Problem,
            format!("Cannot read the history ({e})."),
        ),
        Ok(sessions) => {
            let broken = sessions.iter().filter(|s| s.problem.is_some()).count();
            let unfinished: u64 = sessions.iter().map(|s| s.unfinished).sum();
            if broken > 0 {
                check(
                    "history",
                    Level::Problem,
                    format!(
                        "{broken} of {} history record(s) are damaged.",
                        sessions.len()
                    ),
                )
            } else if unfinished > 0 {
                check(
                    "history",
                    Level::Note,
                    format!(
                        "{} past session(s); {unfinished} action(s) were interrupted before they finished.",
                        sessions.len()
                    ),
                )
            } else {
                check(
                    "history",
                    Level::Ok,
                    format!("{} past session(s), all complete.", sessions.len()),
                )
            }
        }
    }
}

/// What is waiting in the undo store.
#[must_use]
pub fn undo_check(roots: &QuarantineRoots) -> Check {
    match waiting_items(roots) {
        Err(e) => check(
            "undo_store",
            Level::Problem,
            format!("Cannot read the undo store ({e})."),
        ),
        Ok(items) if items.is_empty() => check(
            "undo_store",
            Level::Ok,
            "Nothing is waiting in the undo store.",
        ),
        Ok(items) => {
            let bytes: u64 = items.iter().map(|i| i.size).sum();
            check(
                "undo_store",
                Level::Note,
                format!(
                    "{} item(s), {} bytes, can still be brought back.",
                    items.len(),
                    bytes
                ),
            )
        }
    }
}

/// Runs every check on this PC.
#[must_use]
pub fn doctor() -> DoctorReport {
    let mut checks = vec![build_check(), admin_check()];
    match (lw_catalog::embedded(), Environment::detect()) {
        (Ok(catalog), Ok(env)) => {
            checks.push(catalog_check(&catalog, &env));
            checks.push(settings_check(&catalog, &env));
            let journal_dir = Path::new(&env.local_app_data)
                .join("LeanWin")
                .join("journal");
            checks.push(history_check(&journal_dir));
        }
        (Err(problems), _) => checks.push(check(
            "rules",
            Level::Problem,
            format!(
                "The built-in rule list is invalid ({} problems).",
                problems.len()
            ),
        )),
        (_, Err(e)) => checks.push(check(
            "windows_folders",
            Level::Problem,
            format!("Windows could not describe this PC ({e})."),
        )),
    }
    let mut roots = QuarantineRoots::new();
    for drive in discover_drives() {
        roots = roots.with_root(drive, QuarantineRoots::standard_root(drive));
    }
    checks.push(undo_check(&roots));
    DoctorReport {
        version: env!("CARGO_PKG_VERSION"),
        checks,
    }
}

#[cfg(test)]
#[path = "doctor_tests.rs"]
mod tests;
