//! Snapshots of a folder, used to prove that a "sentinel" folder was not touched.
//!
//! The walk never follows links: a link is recorded as a link and not entered, so a snapshot of
//! a test root cannot wander into the folder a trap points at.

use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hasher};
use std::io;
use std::path::Path;

/// What a snapshot records about one path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// A regular file: its size and a hash of its contents.
    File {
        /// Size in bytes.
        size: u64,
        /// Hash of the contents (stable within one test run, not across runs).
        hash: u64,
    },
    /// A folder.
    Dir,
    /// A symlink, junction or other link. Not followed.
    Link,
}

/// Every path below a folder, by relative path, with what was found there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    entries: BTreeMap<String, Entry>,
}

impl Manifest {
    /// Number of entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when the folder was empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// True when `rel` is recorded.
    #[must_use]
    pub fn contains(&self, rel: &str) -> bool {
        self.entries.contains_key(rel)
    }

    /// The entry for `rel`.
    #[must_use]
    pub fn get(&self, rel: &str) -> Option<&Entry> {
        self.entries.get(rel)
    }

    /// Human-readable differences from `before` to `self`, empty when identical.
    #[must_use]
    pub fn differences_from(&self, before: &Manifest) -> Vec<String> {
        let mut out = Vec::new();
        for (path, entry) in &before.entries {
            match self.entries.get(path) {
                None => out.push(format!("removed: {path}")),
                Some(now) if now != entry => out.push(format!("changed: {path}")),
                Some(_) => {}
            }
        }
        for path in self.entries.keys() {
            if !before.entries.contains_key(path) {
                out.push(format!("added: {path}"));
            }
        }
        out
    }
}

/// Records every path below `dir`, not following links.
pub fn snapshot(dir: &Path) -> io::Result<Manifest> {
    let mut entries = BTreeMap::new();
    walk(dir, dir, &mut entries)?;
    Ok(Manifest { entries })
}

fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, Entry>) -> io::Result<()> {
    for item in std::fs::read_dir(dir)? {
        let item = item?;
        let path = item.path();
        let rel = path
            .strip_prefix(base)
            .map_err(io::Error::other)?
            .to_string_lossy()
            .into_owned();
        let kind = item.file_type()?;
        if kind.is_symlink() {
            out.insert(rel, Entry::Link);
        } else if kind.is_dir() {
            out.insert(rel, Entry::Dir);
            walk(base, &path, out)?;
        } else {
            let bytes = std::fs::read(&path)?;
            let mut hasher = DefaultHasher::new();
            hasher.write(&bytes);
            out.insert(
                rel,
                Entry::File {
                    size: bytes.len() as u64,
                    hash: hasher.finish(),
                },
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::root::TestRoot;

    fn tree() -> TestRoot {
        let root = TestRoot::new().unwrap();
        root.write("a.txt", b"one").unwrap();
        root.write("sub\\b.txt", b"two").unwrap();
        root.mkdir("empty").unwrap();
        root
    }

    #[test]
    fn a_snapshot_lists_files_and_folders() {
        let root = tree();
        let m = snapshot(root.path()).unwrap();
        assert!(
            m.contains("a.txt")
                && m.contains("sub")
                && m.contains("sub\\b.txt")
                && m.contains("empty")
        );
        assert_eq!(m.get("empty"), Some(&Entry::Dir));
        assert!(matches!(m.get("a.txt"), Some(Entry::File { size: 3, .. })));
        assert_eq!(m.get("missing"), None);
        assert!(!m.is_empty());
        assert_eq!(
            m.len(),
            5,
            "the marker file, a.txt, sub, sub\\b.txt and empty"
        );
    }

    #[test]
    fn identical_trees_have_no_differences() {
        let root = tree();
        let a = snapshot(root.path()).unwrap();
        let b = snapshot(root.path()).unwrap();
        assert_eq!(b.differences_from(&a), Vec::<String>::new());
        assert_eq!(a, b);
    }

    #[test]
    fn changes_additions_and_removals_are_reported() {
        let root = tree();
        let before = snapshot(root.path()).unwrap();
        root.write("a.txt", b"CHANGED").unwrap();
        root.write("new.txt", b"n").unwrap();
        std::fs::remove_file(root.path().join("sub\\b.txt")).unwrap();
        let after = snapshot(root.path()).unwrap();
        let mut diff = after.differences_from(&before);
        diff.sort();
        assert_eq!(
            diff,
            vec!["added: new.txt", "changed: a.txt", "removed: sub\\b.txt"]
        );
    }

    #[test]
    fn same_size_different_content_is_still_a_change() {
        let root = tree();
        let before = snapshot(root.path()).unwrap();
        root.write("a.txt", b"two").unwrap();
        let after = snapshot(root.path()).unwrap();
        assert_eq!(after.differences_from(&before), vec!["changed: a.txt"]);
    }

    #[test]
    fn an_empty_folder_gives_an_empty_manifest() {
        let dir = tempfile::Builder::new()
            .prefix("leanwin-it-")
            .tempdir()
            .unwrap();
        assert!(snapshot(dir.path()).unwrap().is_empty());
    }

    #[test]
    fn a_missing_folder_is_an_error() {
        assert!(snapshot(Path::new("C:\\no\\such\\leanwin-it-folder")).is_err());
    }
}
