//! Where quarantined items go, and the manifest that lets them come back (S10).
//!
//! Why it exists: "undo" must be a promise the program can keep. Each item is moved (a rename on
//! the same volume, so it is instant) into `<root>\<session>\<n>\<original name>`, and a manifest
//! line recording where it came from is flushed to disk **before** the move. Restore reads only
//! the manifest. The roots are always injected (decision T15): tests put them inside a test root
//! and never touch the real `X:\.leanwin` folders.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde_json::Value;

/// One quarantine root per drive letter.
#[derive(Debug, Clone, Default)]
pub struct QuarantineRoots {
    roots: BTreeMap<char, PathBuf>,
}

impl QuarantineRoots {
    /// No roots yet.
    #[must_use]
    pub fn new() -> QuarantineRoots {
        QuarantineRoots::default()
    }

    /// Sets the quarantine root for `drive` (a letter, any case).
    #[must_use]
    pub fn with_root(mut self, drive: char, root: PathBuf) -> QuarantineRoots {
        self.roots.insert(drive.to_ascii_uppercase(), root);
        self
    }

    /// The root for `drive`, if one was set.
    #[must_use]
    pub fn root_for(&self, drive: char) -> Option<&Path> {
        self.roots
            .get(&drive.to_ascii_uppercase())
            .map(PathBuf::as_path)
    }

    /// Every configured root.
    #[must_use]
    pub fn all(&self) -> Vec<PathBuf> {
        self.roots.values().cloned().collect()
    }

    /// The production location on a volume: `X:\.leanwin\quarantine`.
    #[must_use]
    pub fn standard_root(drive: char) -> PathBuf {
        PathBuf::from(format!(
            "{}:\\.leanwin\\quarantine",
            drive.to_ascii_uppercase()
        ))
    }
}

/// `<root>\<session>\<n>`: the folder that holds one quarantined item.
#[must_use]
pub fn item_folder(root: &Path, session: &str, n: u64) -> PathBuf {
    root.join(session).join(n.to_string())
}

/// `<root>\<session>\manifest.jsonl`.
#[must_use]
pub fn manifest_path(root: &Path, session: &str) -> PathBuf {
    root.join(session).join("manifest.jsonl")
}

/// Appends one manifest line and flushes it to disk, creating folders as needed.
pub fn append_manifest(root: &Path, session: &str, entry: &Value) -> io::Result<()> {
    let path = manifest_path(root, session);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut line = serde_json::to_string(entry).map_err(io::Error::other)?;
    line.push('\n');
    let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
    file.write_all(line.as_bytes())?;
    file.sync_all()
}

/// Reads a session's manifest (every quarantined item and every later restore/purge event).
pub fn read_manifest(root: &Path, session: &str) -> io::Result<Vec<Value>> {
    crate::journal::read(&manifest_path(root, session))
}

/// What became of item `n` according to the manifest: `None` while it is still waiting in the
/// undo store, otherwise `"restored"` or `"purged"`.
#[must_use]
pub fn fate(entries: &[Value], n: u64) -> Option<&str> {
    entries
        .iter()
        .filter(|e| e["n"].as_u64() == Some(n))
        .find_map(|e| e["event"].as_str())
}

/// The items still waiting in the undo store: quarantined and neither restored nor purged.
#[must_use]
pub fn pending(entries: &[Value]) -> Vec<&Value> {
    entries
        .iter()
        .filter(|e| e.get("original").is_some())
        .filter(|e| e["n"].as_u64().is_some_and(|n| fate(entries, n).is_none()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn items_are_pending_until_a_restore_or_purge_event_names_them() {
        let entries = vec![
            json!({"n": 1, "original": "C:\\a"}),
            json!({"n": 2, "original": "C:\\b"}),
            json!({"n": 3, "original": "C:\\c"}),
            json!({"n": 1, "event": "restored"}),
            json!({"n": 3, "event": "purged"}),
        ];
        let waiting = pending(&entries);
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0]["original"], "C:\\b");
        assert_eq!(fate(&entries, 1), Some("restored"));
        assert_eq!(fate(&entries, 3), Some("purged"));
        assert_eq!(fate(&entries, 2), None);
    }

    #[test]
    fn all_roots_are_listed() {
        let roots = QuarantineRoots::new()
            .with_root('D', PathBuf::from("D:\\q"))
            .with_root('E', PathBuf::from("E:\\q"));
        assert_eq!(
            roots.all(),
            vec![PathBuf::from("D:\\q"), PathBuf::from("E:\\q")]
        );
    }

    #[test]
    fn roots_are_looked_up_by_drive_letter_in_any_case() {
        let roots = QuarantineRoots::new()
            .with_root('d', PathBuf::from("D:\\q"))
            .with_root('E', PathBuf::from("E:\\q"));
        assert_eq!(roots.root_for('D'), Some(Path::new("D:\\q")));
        assert_eq!(roots.root_for('e'), Some(Path::new("E:\\q")));
        assert_eq!(roots.root_for('F'), None);
        assert_eq!(QuarantineRoots::new().root_for('C'), None);
    }

    #[test]
    fn the_standard_root_is_on_the_items_own_volume() {
        assert_eq!(
            QuarantineRoots::standard_root('c'),
            PathBuf::from("C:\\.leanwin\\quarantine")
        );
    }

    #[test]
    fn item_folders_and_manifests_live_under_the_session() {
        let root = Path::new("D:\\q");
        assert_eq!(item_folder(root, "s1", 7), PathBuf::from("D:\\q\\s1\\7"));
        assert_eq!(
            manifest_path(root, "s1"),
            PathBuf::from("D:\\q\\s1\\manifest.jsonl")
        );
    }

    #[test]
    fn manifest_lines_are_appended_and_readable() {
        let dir = tempfile::Builder::new()
            .prefix("leanwin-it-")
            .tempdir()
            .unwrap();
        append_manifest(dir.path(), "s1", &json!({"n": 1, "original": "C:\\a"})).unwrap();
        append_manifest(dir.path(), "s1", &json!({"n": 2, "original": "C:\\b"})).unwrap();
        let text = fs::read_to_string(manifest_path(dir.path(), "s1")).unwrap();
        let lines: Vec<Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1]["original"], "C:\\b");
    }
}
