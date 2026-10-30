//! Finds folders that look like caches but that no catalog rule covers.
//!
//! Why it exists: the catalog can only name apps someone has already looked at, but people install
//! all sorts of things. This walks the places where programs keep their per-user data and offers
//! every folder that is *named* like a cache or temp folder, so a new app is noticed on the day it
//! is installed. Nothing found here is trusted: the result is a list for the user to look at and
//! approve one by one, and whatever they approve is moved into the undo store, never deleted.
//!
//! The walk is read-only, never follows a link (S4), never looks inside folders an enabled rule
//! already owns, skips areas that belong to Windows or to LeanWin itself, skips protected places
//! (S2, S13), and skips names that suggest logins or secrets.

use lw_safety::{CanonicalPath, ItemIdentity};
use lw_win::fs::open_query;

use crate::paths::Item;

/// How many levels below an app's own folder a cache folder may sit.
const MAX_DEPTH: usize = 4;
/// Top-level or second-level folders that are never searched (path below the search root).
const NEVER_SEARCHED: &[&str] = &[
    "packages",
    "microsoft\\windows",
    "microsoft\\windowsapps",
    "microsoft\\fontcache",
    "programs",
    "temp",
    "publishers",
    "virtualstore",
    "comms",
    "connecteddevicesplatform",
    "packagestaging",
    "leanwin",
];
/// Names (lower case) that are cache folders exactly.
const CACHE_NAMES: &[&str] = &["tmp", "temp", "caches", "cache2", "cacheddata", "cachedata"];
/// A folder whose name contains one of these is never offered, however it ends.
const SECRET_WORDS: &[&str] = &[
    "token", "cred", "auth", "secret", "password", "cookie", "session", "login", "wallet", "vault",
    "keychain", "key",
];

/// A place to search.
#[derive(Debug, Clone)]
pub struct SearchRoot {
    /// The folder, for example the user's local app-data folder.
    pub path: CanonicalPath,
    /// True for the profile folder itself: only hidden `.something` folders are searched there, so
    /// Documents, Downloads and the like are never looked into.
    pub dot_folders_only: bool,
}

/// What to search and what to leave out.
pub struct Search<'a> {
    /// Where to look.
    pub roots: Vec<SearchRoot>,
    /// True for a path inside a folder an enabled rule already owns: not searched at all.
    pub known: &'a dyn Fn(&CanonicalPath) -> bool,
    /// True for a path that contains a folder an enabled rule owns: searched, but not offered.
    pub contains_known: &'a dyn Fn(&CanonicalPath) -> bool,
    /// True for a path nothing may touch (the protected list).
    pub excluded: &'a dyn Fn(&CanonicalPath) -> bool,
    /// Candidates that take less space than this are not worth listing.
    pub min_bytes: u64,
}

/// One cache-like folder and everything in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// The program's own folder it was found in, for example `Unity`.
    pub app: String,
    /// The cache-like folder itself.
    pub path: CanonicalPath,
    /// Every file inside, to be re-checked right before acting. No folders and no links.
    pub files: Vec<Item>,
    /// Space the files take on disk.
    pub bytes: u64,
    /// When something in it last changed (Windows `FILETIME`).
    pub newest: i64,
}

/// The result of a search.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Discovery {
    /// Biggest first.
    pub candidates: Vec<Candidate>,
    /// Folders or roots Windows would not let the search read.
    pub unreadable: u64,
}

/// True when a folder name looks like a cache or temp folder and nothing in it suggests secrets.
#[must_use]
pub fn looks_like_a_cache(name: &str) -> bool {
    let lower = name.to_lowercase();
    if lower.is_empty() || SECRET_WORDS.iter().any(|word| lower.contains(word)) {
        return false;
    }
    CACHE_NAMES.contains(&lower.as_str())
        || lower == "cache"
        || (lower.len() > 5 && lower.ends_with("cache"))
        || (lower.len() > 6 && lower.ends_with(" cache"))
}

/// What a directory entry turned out to be, read through one open handle.
struct Seen {
    path: CanonicalPath,
    facts: lw_win::fs::FileFacts,
}

fn look(path: &str) -> Option<Seen> {
    let handle = open_query(path).ok()?;
    let facts = handle.facts().ok()?;
    let real = handle.final_path().ok()?;
    let path = CanonicalPath::from_final_path(&real).ok()?;
    Some(Seen { path, facts })
}

/// Searches `search.roots` and returns the candidates, biggest first.
#[must_use]
pub fn discover(search: &Search<'_>) -> Discovery {
    let mut found = Discovery::default();
    for root in &search.roots {
        let Ok(apps) = std::fs::read_dir(root.path.to_string()) else {
            found.unreadable += 1;
            continue;
        };
        for app in apps.flatten() {
            let name = app.file_name().to_string_lossy().into_owned();
            if root.dot_folders_only && !name.starts_with('.') {
                continue;
            }
            let Some(seen) = look(&format!(
                "{}\\{name}",
                root.path.to_string().trim_end_matches('\\')
            )) else {
                found.unreadable += 1;
                continue;
            };
            if !seen.facts.is_dir || seen.facts.is_reparse_point() || seen.facts.is_system() {
                continue;
            }
            if is_never_searched(&seen.path, &root.path) || (search.excluded)(&seen.path) {
                continue;
            }
            descend(search, &name, &seen.path, &root.path, 1, &mut found);
        }
    }
    found.candidates.sort_by_key(|c| std::cmp::Reverse(c.bytes));
    found
}

fn is_never_searched(path: &CanonicalPath, root: &CanonicalPath) -> bool {
    let below = path.components()[root.depth()..].join("\\").to_lowercase();
    NEVER_SEARCHED.contains(&below.as_str())
}

/// Looks for cache-like folders directly below `dir` (which sits `depth - 1` levels under the app).
fn descend(
    search: &Search<'_>,
    app: &str,
    dir: &CanonicalPath,
    root: &CanonicalPath,
    depth: usize,
    found: &mut Discovery,
) {
    if depth > MAX_DEPTH || (search.known)(dir) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir.to_string()) else {
        found.unreadable += 1;
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(seen) = look(&format!(
            "{}\\{name}",
            dir.to_string().trim_end_matches('\\')
        )) else {
            found.unreadable += 1;
            continue;
        };
        let facts = &seen.facts;
        if !facts.is_dir
            || facts.is_reparse_point()
            || facts.is_system()
            || facts.is_cloud_placeholder()
        {
            continue;
        }
        if is_never_searched(&seen.path, root)
            || (search.excluded)(&seen.path)
            || (search.known)(&seen.path)
        {
            continue;
        }
        if looks_like_a_cache(&name) {
            if (search.contains_known)(&seen.path) {
                continue;
            }
            if let Some(candidate) = collect(app, &seen.path, found)
                && candidate.bytes >= search.min_bytes
            {
                found.candidates.push(candidate);
            }
        } else {
            descend(search, app, &seen.path, root, depth + 1, found);
        }
    }
}

/// Gathers every file below a candidate folder; `None` when it holds no file at all.
fn collect(app: &str, folder: &CanonicalPath, found: &mut Discovery) -> Option<Candidate> {
    let mut files = Vec::new();
    let mut newest = 0i64;
    let mut pending = vec![folder.to_string()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            found.unreadable += 1;
            continue;
        };
        for entry in entries.flatten() {
            let child = format!(
                "{}\\{}",
                dir.trim_end_matches('\\'),
                entry.file_name().to_string_lossy()
            );
            let Some(seen) = look(&child) else {
                found.unreadable += 1;
                continue;
            };
            let facts = &seen.facts;
            if facts.is_reparse_point() || facts.is_cloud_placeholder() || facts.is_system() {
                continue;
            }
            if facts.is_dir {
                pending.push(seen.path.to_string());
                continue;
            }
            newest = newest.max(facts.last_write);
            files.push(Item {
                allocated: facts.allocated,
                identity: ItemIdentity::from_facts(seen.path, facts),
            });
        }
    }
    if files.is_empty() {
        return None;
    }
    let bytes = files.iter().map(|f| f.allocated).sum();
    Some(Candidate {
        app: app.to_string(),
        path: folder.clone(),
        files,
        bytes,
        newest,
    })
}

#[cfg(test)]
#[path = "discover_tests.rs"]
mod tests;
