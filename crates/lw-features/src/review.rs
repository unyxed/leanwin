//! Gathers the files a user-approved removal would touch: one chosen file, or every file under
//! one chosen folder.
//!
//! Why it exists: the analyzer lets a person pick any file or folder (the review path of
//! `SAFETY.md` S1 and S13). The pick is only a request: this module lists exactly what is under
//! it, leaves out what must never be touched (links S4, cloud files S14, system files S7), and
//! counts what it left out. Nothing here changes anything; the Executor and the Guard decide,
//! file by file, when it runs.

use lw_safety::{CanonicalPath, ItemIdentity};
use lw_win::fs::{FileFacts, open_query};

use crate::paths::Item;

/// What was under the chosen path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Gathered {
    /// The files that can be moved, in the order they were found.
    pub items: Vec<Item>,
    /// Links and mount points that were left alone (S4).
    pub links: u64,
    /// Online-only cloud files that were left alone (S14).
    pub cloud: u64,
    /// Files marked as system files that were left alone (S7).
    pub system: u64,
    /// Entries Windows would not let the scan read.
    pub unreadable: u64,
    /// True when the chosen path itself is a folder.
    pub is_dir: bool,
}

impl Gathered {
    /// Space the files take on disk.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.items.iter().map(|i| i.allocated).sum()
    }
}

struct Seen {
    path: CanonicalPath,
    facts: FileFacts,
}

fn look(path: &str) -> Option<Seen> {
    let handle = open_query(path).ok()?;
    let facts = handle.facts().ok()?;
    let real = handle.final_path().ok()?;
    let path = CanonicalPath::from_final_path(&real).ok()?;
    Some(Seen { path, facts })
}

/// Lists what a removal of `path` would touch. `None` when the path cannot be opened at all.
#[must_use]
pub fn gather(path: &str) -> Option<Gathered> {
    let top = look(path)?;
    let mut out = Gathered {
        is_dir: top.facts.is_dir,
        ..Gathered::default()
    };
    // The chosen path itself follows the same rules as anything inside it.
    if top.facts.is_reparse_point() {
        out.links += 1;
        return Some(out);
    }
    if !top.facts.is_dir {
        accept_file(&mut out, top);
        return Some(out);
    }
    let mut pending = vec![top.path.to_string()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            out.unreadable += 1;
            continue;
        };
        for entry in entries.flatten() {
            let child = format!(
                "{}\\{}",
                dir.trim_end_matches('\\'),
                entry.file_name().to_string_lossy()
            );
            let Some(seen) = look(&child) else {
                out.unreadable += 1;
                continue;
            };
            if seen.facts.is_reparse_point() {
                if seen.facts.is_cloud_placeholder() {
                    out.cloud += 1;
                } else {
                    out.links += 1;
                }
            } else if seen.facts.is_dir {
                pending.push(seen.path.to_string());
            } else {
                accept_file(&mut out, seen);
            }
        }
    }
    Some(out)
}

fn accept_file(out: &mut Gathered, seen: Seen) {
    if seen.facts.is_cloud_placeholder() {
        out.cloud += 1;
    } else if seen.facts.is_system() {
        out.system += 1;
    } else {
        out.items.push(Item {
            allocated: seen.facts.allocated,
            identity: ItemIdentity::from_facts(seen.path, &seen.facts),
        });
    }
}

#[cfg(test)]
#[path = "review_tests.rs"]
mod tests;
