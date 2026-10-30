//! Cache-like folders that no rule covers: find them, let the user pick, move them to the undo store.
//!
//! Why it exists: the catalog cannot know every program a person installs. `find` looks for
//! folders named like caches in the places programs keep their per-user data (the discovery search
//! in `lw-features`), leaves out everything an enabled rule already owns, and reports them as
//! *unverified*. Nothing here runs by itself and nothing is deleted: a folder the user approves
//! has its files moved into the undo store, checked by the Guard as a user-approved review item
//! (which can quarantine but never delete outright), so a wrong guess is one restore away.

use std::fmt;
use std::io;

use lw_catalog::{Catalog, Kind};
use lw_features::{Candidate, Claim, Item, Search, SearchRoot, discover};
use lw_safety::{Action, CanonicalPath, Origin, Requester, canonicalize};
use serde::Serialize;

use crate::clean::{RuleResult, RunReport, Runtime, tally};
use crate::env::Environment;
use lw_exec::Executor;

/// Folders smaller than this are not worth the user's attention.
pub const DEFAULT_MIN_BYTES: u64 = 1024 * 1024;

/// One folder that looks like a cache and that no rule covers.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct FoundFolder {
    /// The program's own folder it sits in.
    pub app: String,
    /// The folder, in full: this is what the user passes back to clean it.
    pub path: String,
    /// Files in it.
    pub files: u64,
    /// Space they take on disk.
    pub bytes: u64,
    /// When something in it last changed (Windows `FILETIME`).
    pub newest: i64,
    /// True when the user asked LeanWin to keep offering this folder (it is listed even when it
    /// is small). It is still cleaned only through the found-folder path.
    pub remembered: bool,
}

impl FoundFolder {
    fn of(candidate: &Candidate) -> FoundFolder {
        FoundFolder {
            app: candidate.app.clone(),
            path: candidate.path.to_string(),
            files: candidate.files.len() as u64,
            bytes: candidate.bytes,
            newest: candidate.newest,
            remembered: false,
        }
    }
}

/// What the search found.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct FoundReport {
    /// Biggest first.
    pub folders: Vec<FoundFolder>,
    /// Space all of them take.
    pub total_bytes: u64,
    /// Places Windows would not let the search read.
    pub unreadable: u64,
}

fn search_roots(env: &Environment) -> Vec<SearchRoot> {
    [
        ("%LOCALAPPDATA%", false),
        ("%APPDATA%", false),
        ("%LOCALLOW%", false),
        ("%USERPROFILE%", true),
    ]
    .into_iter()
    .filter_map(|(token, dot_folders_only)| {
        let folder = env.tokens.expand(token).ok()?;
        Some(SearchRoot {
            path: canonicalize(&folder).ok()?,
            dot_folders_only,
        })
    })
    .collect()
}

/// The folders of every enabled `paths` rule: the catalog owns these.
fn owned_roots(catalog: &Catalog, env: &Environment) -> Vec<CanonicalPath> {
    catalog
        .rules()
        .iter()
        .filter(|r| r.enabled && matches!(r.kind, Kind::Paths))
        .filter_map(|r| Claim::of(r, &env.tokens).ok())
        .flat_map(|claim| claim.roots)
        .collect()
}

fn search(catalog: &Catalog, env: &Environment, min_bytes: u64) -> lw_features::Discovery {
    let owned = owned_roots(catalog, env);
    discover(&Search {
        roots: search_roots(env),
        known: &|path| owned.iter().any(|root| path.starts_with(root)),
        contains_known: &|path| owned.iter().any(|root| root.starts_with(path)),
        excluded: &|path| env.protected.check(path, Origin::UserReview).is_err(),
        min_bytes,
    })
}

/// Searches this PC (read-only) and reports what was found.
#[must_use]
pub fn found_report(catalog: &Catalog, env: &Environment, min_bytes: u64) -> FoundReport {
    let remembered = env.settings.remembered();
    // A remembered folder is listed whatever its size, so the search must not cut it off.
    let found = search(
        catalog,
        env,
        if remembered.is_empty() { min_bytes } else { 0 },
    );
    let is_remembered = |path: &str| {
        let wanted = normalized(path);
        remembered.iter().any(|r| normalized(r) == wanted)
    };
    let folders: Vec<FoundFolder> = found
        .candidates
        .iter()
        .map(FoundFolder::of)
        .map(|mut f| {
            f.remembered = is_remembered(&f.path);
            f
        })
        .filter(|f| f.bytes >= min_bytes || f.remembered)
        .collect();
    FoundReport {
        total_bytes: folders.iter().map(|f| f.bytes).sum(),
        folders,
        unreadable: found.unreadable,
    }
}

/// Why a found-folder clean could not be planned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FoundError {
    /// No folder was named.
    NothingChosen,
    /// The named folder is not one the search finds (so it is never touched).
    NotFound(String),
}

impl fmt::Display for FoundError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FoundError::NothingChosen => f.write_str(
                "Name the folder to clean with --found (use the discover command to see them).",
            ),
            FoundError::NotFound(path) => write!(
                f,
                "`{path}` is not one of the cache-like folders LeanWin finds, so it was not touched. \
                 Run the discover command to see the list."
            ),
        }
    }
}

impl std::error::Error for FoundError {}

/// One chosen folder with the files that would be moved.
#[derive(Debug, Clone, Serialize)]
pub struct FoundPlanFolder {
    /// The folder.
    #[serde(flatten)]
    pub folder: FoundFolder,
    #[serde(skip)]
    items: Vec<Item>,
}

/// What cleaning the chosen folders would do. Building one changes nothing.
#[derive(Debug, Clone, Default, Serialize)]
pub struct FoundPlan {
    /// The chosen folders.
    pub folders: Vec<FoundPlanFolder>,
}

impl FoundPlan {
    /// A plan that only has numbers: no files, so running it does nothing. For screens and their
    /// tests, which need a plan to draw without a disk.
    #[must_use]
    pub fn display_only(folders: Vec<FoundFolder>) -> FoundPlan {
        FoundPlan {
            folders: folders
                .into_iter()
                .map(|folder| FoundPlanFolder {
                    folder,
                    items: Vec::new(),
                })
                .collect(),
        }
    }

    /// Space the chosen files take on disk.
    #[must_use]
    pub fn total_bytes(&self) -> u64 {
        self.folders.iter().map(|f| f.folder.bytes).sum()
    }
}

pub(crate) fn normalized(path: &str) -> String {
    path.replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

/// Plans cleaning the named folders. Each must be one the search finds right now; a path that is
/// not (a system folder, a file, a rule's folder, a typo) is an error and nothing is touched.
pub fn plan_found(
    catalog: &Catalog,
    env: &Environment,
    chosen: &[String],
) -> Result<FoundPlan, FoundError> {
    if chosen.is_empty() {
        return Err(FoundError::NothingChosen);
    }
    let found = search(catalog, env, 0);
    let mut plan = FoundPlan::default();
    for path in chosen {
        let wanted = normalized(path);
        let candidate = found
            .candidates
            .iter()
            .find(|c| normalized(&c.path.to_string()) == wanted)
            .ok_or_else(|| FoundError::NotFound(path.clone()))?;
        if !plan
            .folders
            .iter()
            .any(|f| f.folder.path == candidate.path.to_string())
        {
            plan.folders.push(FoundPlanFolder {
                folder: FoundFolder::of(candidate),
                items: candidate.files.clone(),
            });
        }
    }
    Ok(plan)
}

impl Runtime {
    /// The real setup for moving found folders: the undo store goes on every drive they touch.
    pub fn for_found(
        env: &Environment,
        plan: &FoundPlan,
        now: i64,
    ) -> Result<Runtime, crate::EngineError> {
        let drives = plan
            .folders
            .iter()
            .flat_map(|f| f.items.iter().map(|i| i.identity.path.drive()))
            .collect();
        Runtime::for_drives(env, drives, now)
    }
}

/// Moves the files of the planned folders into the undo store. Every file goes through the
/// Executor and the Guard as a user-approved review item, which can be quarantined but never
/// deleted outright; folders are left in place (the Executor never moves a whole folder).
pub fn run_found(plan: &FoundPlan, runtime: &Runtime) -> io::Result<RunReport> {
    let mut executor = Executor::new(
        &runtime.ctx,
        &runtime.journal_dir,
        runtime.quarantine.clone(),
        &runtime.session,
    )?;
    let mut report = RunReport {
        session: runtime.session.clone(),
        rules: Vec::new(),
        freed_bytes: 0,
        quarantined_bytes: 0,
        cancelled: false,
    };
    for folder in &plan.folders {
        let actions: Vec<Action> = folder
            .items
            .iter()
            .map(|item| Action::Quarantine(item.identity.clone()))
            .collect();
        let batch: Vec<_> = actions
            .iter()
            .map(|action| (action, Requester::UserReview))
            .collect();
        let outcomes = executor.run_batch(&batch)?;
        let mut result = RuleResult {
            id: "found".to_string(),
            name: format!("{}: {}", folder.folder.app, folder.folder.path),
            ..RuleResult::default()
        };
        for (item, outcome) in folder.items.iter().zip(&outcomes) {
            tally(&mut result, item, outcome);
        }
        report.quarantined_bytes = report
            .quarantined_bytes
            .saturating_add(result.bytes_quarantined);
        report.rules.push(result);
    }
    Ok(report)
}

#[cfg(test)]
#[path = "found_tests.rs"]
mod tests;
