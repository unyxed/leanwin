//! Removing something the user picked in the analyzer: plan it, explain it, move it to the undo store.
//!
//! Why it exists: this is the review path of `SAFETY.md` (S1, S13). The user's pick is a request,
//! not permission: the chosen path and every file under it are checked against the protected list
//! as a user-approved review item (which can reach Documents and Downloads, but never Windows,
//! secrets, virtual disks or LeanWin's own folders), and each file then goes through the Executor,
//! where the Guard checks it again right before it moves. Files are quarantined, never deleted
//! outright, so every pick can be undone for as long as the undo store keeps it. (The Recycle Bin
//! is a later addition, decision T16.)

use std::fmt;
use std::io;

use lw_features::{Gathered, Item, gather};
use lw_safety::{
    Action, CanonError, CanonicalPath, Origin, ProtectedList, Requester, canonicalize,
};

use crate::clean::{RuleResult, RunReport, Runtime, tally};
use crate::env::Environment;
use lw_exec::Executor;

/// Why the analyzer removal cannot go ahead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeleteError {
    /// The path no longer exists or cannot be opened.
    NotFound(String),
    /// The path is not acceptable.
    Path(String),
    /// The path is protected; the text says why, in plain words.
    Protected(String),
    /// Nothing under the path can be moved (everything is a link, a cloud file or protected).
    NothingToMove,
}

impl fmt::Display for DeleteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DeleteError::NotFound(p) => write!(f, "`{p}` cannot be opened any more."),
            DeleteError::Path(e) => f.write_str(e),
            DeleteError::Protected(why) => f.write_str(why),
            DeleteError::NothingToMove => f.write_str(
                "Nothing here can be moved: it holds only links, online-only files, system files \
                 or protected files.",
            ),
        }
    }
}

impl std::error::Error for DeleteError {}

/// The plain-words reason a protected entry gives. Unknown ids get a general sentence, never a
/// raw id.
#[must_use]
pub fn protection_words(id: &str) -> &'static str {
    match id {
        "volume-root" => "The top of a drive is never touched.",
        "system-root"
        | "program-files"
        | "program-data"
        | "program-data-microsoft"
        | "package-cache"
        | "winre-agent"
        | "system-volume-information"
        | "recycle-bin" => "Part of Windows or an installed program. LeanWin never removes it.",
        "users-folder" | "profile-root" | "all-users" | "default-profile" | "public-profile" => {
            "A user account folder. LeanWin never removes it."
        }
        "registry-hive"
        | "profile-usrclass"
        | "profile-credentials-local"
        | "profile-credentials-roaming"
        | "profile-crypto"
        | "profile-dpapi"
        | "profile-vault"
        | "secret-folder"
        | "password-vault"
        | "docker-config" => "Holds passwords, keys or account data. LeanWin never removes it.",
        "profile-packages" | "profile-start-menu" | "profile-windowsapps" => {
            "Part of how your apps and Start menu work. LeanWin never removes it."
        }
        "boot" | "bootmgr" | "bootnxt" | "efi" | "recovery" | "sysreset" => {
            "Needed to start or repair Windows. It is never removed."
        }
        "pagefile" | "swapfile" | "hiberfil" => {
            "Windows manages this file itself (memory paging or hibernation). It is never removed."
        }
        "virtual-disk" => {
            "A virtual disk (WSL, Docker or a virtual machine). Removing it would delete a whole \
             system, so LeanWin never does."
        }
        "leanwin-own-folder" => "LeanWin's own undo store and records.",
        "user-exclusion" => "You asked LeanWin to protect this folder (Settings).",
        _ => "LeanWin never removes this.",
    }
}

/// `Some(reason)` when a user-approved removal of `path` would be refused outright.
#[must_use]
pub fn protection_of(list: &ProtectedList, path: &CanonicalPath) -> Option<&'static str> {
    list.check(path, Origin::UserReview)
        .err()
        .map(|hit| protection_words(hit.id))
}

/// Like [`protection_of`], for a path given as text that the scan has already read from the disk
/// (the analyzer's own index). Display only: the real check is made again from the disk when a
/// removal is planned and when it runs. `None` also when the text is not a usable path.
#[must_use]
pub fn protection_of_text(list: &ProtectedList, path: &str) -> Option<&'static str> {
    list.check_text(path, Origin::UserReview)
        .map(|hit| protection_words(hit.id))
}

/// What removing the chosen file or folder would do. Building one changes nothing.
#[derive(Debug, Clone)]
pub struct DeletePlan {
    /// The chosen path, in full.
    pub path: String,
    /// True when it is a folder.
    pub is_dir: bool,
    /// Files that would move to the undo store.
    pub files: u64,
    /// Space they take on disk.
    pub bytes: u64,
    /// Links left alone.
    pub links: u64,
    /// Online-only files left alone.
    pub cloud: u64,
    /// System files left alone.
    pub system: u64,
    /// Files left alone because they are protected.
    pub protected: u64,
    /// Entries that could not be read.
    pub unreadable: u64,
    items: Vec<Item>,
}

impl DeletePlan {
    /// A plan that only has numbers, so running it does nothing. For screens and their tests.
    #[must_use]
    pub fn display_only(path: &str, is_dir: bool, files: u64, bytes: u64) -> DeletePlan {
        DeletePlan {
            path: path.to_string(),
            is_dir,
            files,
            bytes,
            links: 0,
            cloud: 0,
            system: 0,
            protected: 0,
            unreadable: 0,
            items: Vec::new(),
        }
    }
}

fn canon_error(e: &CanonError) -> DeleteError {
    DeleteError::Path(e.to_string())
}

/// Plans removing `path`: refused when the path itself is protected, and every file under it that
/// is protected is left out of the plan (and counted), so the plan shows what will really happen.
pub fn plan_delete(env: &Environment, path: &str) -> Result<DeletePlan, DeleteError> {
    let canonical = canonicalize(path).map_err(|e| canon_error(&e))?;
    if let Some(why) = protection_of(&env.protected, &canonical) {
        return Err(DeleteError::Protected(why.to_string()));
    }
    let gathered = gather(&canonical.to_string())
        .ok_or_else(|| DeleteError::NotFound(canonical.to_string()))?;
    plan_from(&env.protected, &canonical, &gathered)
}

fn plan_from(
    list: &ProtectedList,
    chosen: &CanonicalPath,
    gathered: &Gathered,
) -> Result<DeletePlan, DeleteError> {
    let mut protected = 0u64;
    let items: Vec<Item> = gathered
        .items
        .iter()
        .filter(|item| {
            let hit = protection_of(list, &item.identity.path).is_some();
            protected += u64::from(hit);
            !hit
        })
        .cloned()
        .collect();
    if items.is_empty() {
        return Err(DeleteError::NothingToMove);
    }
    Ok(DeletePlan {
        path: chosen.to_string(),
        is_dir: gathered.is_dir,
        files: items.len() as u64,
        bytes: items.iter().map(|i| i.allocated).sum(),
        links: gathered.links,
        cloud: gathered.cloud,
        system: gathered.system,
        protected,
        unreadable: gathered.unreadable,
        items,
    })
}

impl Runtime {
    /// The real setup for an analyzer removal: the undo store goes on every drive it touches.
    pub fn for_delete(
        env: &Environment,
        plan: &DeletePlan,
        now: i64,
    ) -> Result<Runtime, crate::EngineError> {
        let drives = plan.items.iter().map(|i| i.identity.path.drive()).collect();
        Runtime::for_drives(env, drives, now)
    }
}

/// Moves the planned files into the undo store. Every file goes through the Executor and the
/// Guard as a user-approved review item, which can be quarantined but never deleted outright.
/// Folders are left in place (the Executor never moves a whole folder).
pub fn run_delete(plan: &DeletePlan, runtime: &Runtime) -> io::Result<RunReport> {
    let mut executor = Executor::new(
        &runtime.ctx,
        &runtime.journal_dir,
        runtime.quarantine.clone(),
        &runtime.session,
    )?;
    let actions: Vec<Action> = plan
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
        id: "analyzer".to_string(),
        name: format!("Picked in the analyzer: {}", plan.path),
        ..RuleResult::default()
    };
    for (item, outcome) in plan.items.iter().zip(&outcomes) {
        tally(&mut result, item, outcome);
    }
    Ok(RunReport {
        session: runtime.session.clone(),
        freed_bytes: 0,
        quarantined_bytes: result.bytes_quarantined,
        rules: vec![result],
        cancelled: false,
    })
}

#[cfg(test)]
#[path = "review_tests.rs"]
mod tests;
