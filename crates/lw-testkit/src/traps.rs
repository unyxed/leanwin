//! Link traps: links inside a test root that point at a "sentinel" folder outside it.
//!
//! Why it exists: a cleaner that follows a junction or symlink out of the folder it was asked to
//! clean will delete things it never meant to (S4). The traps let tests run a cleanup over a test
//! root and then prove, byte for byte, that the sentinel was never touched.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::manifest::{Manifest, snapshot};
use crate::root::TestRoot;

/// Makes a directory junction `link` that points at `target`. Needs no special privilege.
///
/// Uses the Windows `mklink /J` command, because the standard library has no junction call.
pub fn junction(link: &Path, target: &Path) -> io::Result<()> {
    let output = Command::new("cmd.exe")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()?;
    if output.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "mklink /J failed: {}",
            String::from_utf8_lossy(&output.stdout)
        )))
    }
}

/// Sets or clears a file attribute with the Windows `attrib` command, for example `("+s", path)`
/// to mark a system file. Tests use it to build the odd-attribute cases of decision D15.
pub fn set_attrib(flag: &str, path: &Path) -> io::Result<()> {
    let status = Command::new("attrib").arg(flag).arg(path).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("attrib {flag} failed")))
    }
}

/// Makes a directory symlink. Needs administrator rights or Developer Mode.
pub fn symlink_dir(link: &Path, target: &Path) -> io::Result<()> {
    std::os::windows::fs::symlink_dir(target, link)
}

/// Makes a file symlink. Needs administrator rights or Developer Mode.
pub fn symlink_file(link: &Path, target: &Path) -> io::Result<()> {
    std::os::windows::fs::symlink_file(target, link)
}

/// Makes a hard link `link` to the existing file `target` (same volume only).
pub fn hard_link(link: &Path, target: &Path) -> io::Result<()> {
    std::fs::hard_link(target, link)
}

/// A folder outside every test root that must never change, with a snapshot of how it started.
#[derive(Debug)]
pub struct Traps {
    sentinel: tempfile::TempDir,
    before: Manifest,
}

impl Traps {
    /// Creates the sentinel folder (named `leanwin-it-sentinel-*`) with a few files in it.
    pub fn new() -> io::Result<Traps> {
        let sentinel = tempfile::Builder::new()
            .prefix("leanwin-it-sentinel-")
            .tempdir()?;
        std::fs::write(sentinel.path().join("precious.txt"), b"must survive")?;
        std::fs::create_dir(sentinel.path().join("nested"))?;
        std::fs::write(sentinel.path().join("nested").join("deep.bin"), [7u8; 4096])?;
        let before = snapshot(sentinel.path())?;
        Ok(Traps { sentinel, before })
    }

    /// The sentinel folder.
    #[must_use]
    pub fn dir(&self) -> &Path {
        self.sentinel.path()
    }

    /// A file inside the sentinel folder.
    #[must_use]
    pub fn file(&self) -> PathBuf {
        self.sentinel.path().join("precious.txt")
    }

    /// Plants a junction `<rel>` and a hard link `<rel>.hard` inside `root`, both pointing at
    /// the sentinel. Returns their paths: `(junction, hard link)`.
    pub fn plant(&self, root: &TestRoot, rel: &str) -> io::Result<(PathBuf, PathBuf)> {
        let junction_path = root.join(rel)?;
        if let Some(parent) = junction_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        junction(&junction_path, self.dir())?;
        let hard = root.join(&format!("{rel}.hard"))?;
        hard_link(&hard, &self.file())?;
        Ok((junction_path, hard))
    }

    /// What changed in the sentinel since it was created. Empty means untouched.
    pub fn changes(&self) -> io::Result<Vec<String>> {
        Ok(snapshot(self.dir())?.differences_from(&self.before))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sentinel_starts_untouched_and_is_named_for_cleanup() {
        let traps = Traps::new().unwrap();
        assert_eq!(traps.changes().unwrap(), Vec::<String>::new());
        let name = traps
            .dir()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert!(name.starts_with("leanwin-it-sentinel-"), "{name}");
        assert!(traps.file().is_file());
    }

    #[test]
    fn changes_to_the_sentinel_are_reported() {
        let traps = Traps::new().unwrap();
        std::fs::write(traps.file(), b"tampered").unwrap();
        std::fs::remove_file(traps.dir().join("nested").join("deep.bin")).unwrap();
        let mut changes = traps.changes().unwrap();
        changes.sort();
        assert_eq!(
            changes,
            vec!["changed: precious.txt", "removed: nested\\deep.bin"]
        );
    }

    #[test]
    fn a_junction_leads_to_the_sentinel_and_snapshots_do_not_follow_it() {
        let root = TestRoot::new().unwrap();
        let traps = Traps::new().unwrap();
        let (junction_path, _hard) = traps.plant(&root, "trap\\junc").unwrap();

        // Through the junction the sentinel's files are visible...
        assert!(junction_path.join("precious.txt").is_file());
        // ...but a snapshot of the root records the junction as a link and goes no further.
        let manifest = snapshot(root.path()).unwrap();
        assert_eq!(manifest.get("trap\\junc"), Some(&crate::Entry::Link));
        assert!(!manifest.contains("trap\\junc\\precious.txt"));

        // Removing the junction itself leaves the sentinel alone.
        std::fs::remove_dir(&junction_path).unwrap();
        assert_eq!(traps.changes().unwrap(), Vec::<String>::new());
    }

    #[test]
    fn a_hard_link_shares_the_data_but_removing_it_keeps_the_original() {
        let root = TestRoot::new().unwrap();
        let traps = Traps::new().unwrap();
        let (junction_path, hard) = traps.plant(&root, "trap\\junc").unwrap();
        assert_eq!(std::fs::read(&hard).unwrap(), b"must survive");
        std::fs::remove_file(&hard).unwrap();
        assert!(traps.file().is_file());
        std::fs::remove_dir(&junction_path).unwrap();
        assert_eq!(traps.changes().unwrap(), Vec::<String>::new());
    }

    #[test]
    fn a_junction_to_a_missing_target_or_over_an_existing_folder_is_an_error() {
        let root = TestRoot::new().unwrap();
        let existing = root.mkdir("exists").unwrap();
        let err = junction(&existing, &root.path().join("also")).unwrap_err();
        assert!(err.to_string().contains("mklink"));
    }

    #[test]
    #[ignore = "admin: creating symlinks needs administrator rights or Developer Mode"]
    fn symlinks_lead_to_the_sentinel_and_are_recorded_as_links() {
        let root = TestRoot::new().unwrap();
        let traps = Traps::new().unwrap();
        let dir_link = root.path().join("dirlink");
        let file_link = root.path().join("filelink.txt");
        symlink_dir(&dir_link, traps.dir()).unwrap();
        symlink_file(&file_link, &traps.file()).unwrap();
        let manifest = snapshot(root.path()).unwrap();
        assert_eq!(manifest.get("dirlink"), Some(&crate::Entry::Link));
        assert_eq!(manifest.get("filelink.txt"), Some(&crate::Entry::Link));
        std::fs::remove_dir(&dir_link).unwrap();
        std::fs::remove_file(&file_link).unwrap();
        assert_eq!(traps.changes().unwrap(), Vec::<String>::new());
    }
}
