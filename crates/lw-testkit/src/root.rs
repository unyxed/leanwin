//! A throwaway test root and the fake profile inside it.

use std::io;
use std::path::{Component, Path, PathBuf};

/// Name of the marker file that makes a folder a test root (same name the Guard looks for).
pub const MARKER_FILE: &str = ".leanwin-test-root";
/// Every folder this crate makes starts with this, which is also the only pattern the project
/// rules allow it to delete.
const PREFIX: &str = "leanwin-it-";

/// A folder under the temp directory that is removed again when dropped.
#[derive(Debug)]
pub struct TestRoot {
    dir: tempfile::TempDir,
    /// The root's real path. `%TEMP%` may be spelled with a short 8.3 name (`RUNNER~1`) while
    /// Windows reports the long one, so tests are given the long, canonical spelling only.
    real: PathBuf,
}

/// The paths of a fake user profile inside a test root, as the cleaning rules will see them.
#[derive(Debug, Clone)]
pub struct FakeProfile {
    /// The folder that stands in for `C:\Users`.
    pub users_root: PathBuf,
    /// The fake profile, `<users_root>\testuser`.
    pub profile: PathBuf,
    /// `AppData\Local` inside the profile.
    pub local: PathBuf,
    /// `AppData\Roaming` inside the profile.
    pub roaming: PathBuf,
    /// `AppData\LocalLow` inside the profile.
    pub local_low: PathBuf,
    /// The folder that stands in for `%ProgramData%`.
    pub program_data: PathBuf,
}

impl TestRoot {
    /// Creates `%TEMP%\leanwin-it-<random>\` with the marker file inside.
    pub fn new() -> io::Result<TestRoot> {
        let dir = tempfile::Builder::new().prefix(PREFIX).tempdir()?;
        let canonical = std::fs::canonicalize(dir.path())?;
        // `canonicalize` returns the `\\?\C:\...` form; the rest of the project uses `C:\...`.
        let real = canonical
            .to_str()
            .and_then(|text| text.strip_prefix("\\\\?\\"))
            .map_or(canonical.clone(), PathBuf::from);
        std::fs::write(real.join(MARKER_FILE), b"")?;
        Ok(TestRoot { dir, real })
    }

    /// The root folder, spelled the way Windows spells it (no 8.3 short names).
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.real
    }

    /// The temp folder itself, which must outlive the root (kept so it is removed on drop).
    #[must_use]
    pub fn temp_dir_path(&self) -> &Path {
        self.dir.path()
    }

    /// `rel` below the root. Refuses absolute paths and `..`, so a test cannot reach outside.
    pub fn join(&self, rel: &str) -> io::Result<PathBuf> {
        let rel = Path::new(rel);
        let plain = rel
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
        if !plain {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("`{}` would leave the test root", rel.display()),
            ));
        }
        // Rebuilt component by component so the result uses backslashes only: `mklink` and the
        // query handles reject a path that mixes `/` into it.
        Ok(rel
            .components()
            .fold(self.path().to_path_buf(), |acc, c| acc.join(c)))
    }

    /// Creates a folder (and its parents) below the root.
    pub fn mkdir(&self, rel: &str) -> io::Result<PathBuf> {
        let path = self.join(rel)?;
        std::fs::create_dir_all(&path)?;
        Ok(path)
    }

    /// Writes a file below the root, creating parent folders.
    pub fn write(&self, rel: &str, contents: &[u8]) -> io::Result<PathBuf> {
        let path = self.join(rel)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, contents)?;
        Ok(path)
    }

    /// Removes a file below the root, to simulate something vanishing between scan and run.
    pub fn remove(&self, rel: &str) -> io::Result<()> {
        std::fs::remove_file(self.join(rel)?)
    }

    /// Creates `count` small files named `f00000.dat`, ... spread over `fan_out` subfolders of
    /// `rel`, and returns the folder. Used for the large-tree tests.
    pub fn fill(&self, rel: &str, count: usize, fan_out: usize) -> io::Result<PathBuf> {
        let base = self.mkdir(rel)?;
        let fan_out = fan_out.max(1);
        for n in 0..count {
            let dir = base.join(format!("d{:03}", n % fan_out));
            std::fs::create_dir_all(&dir)?;
            std::fs::write(dir.join(format!("f{n:05}.dat")), n.to_le_bytes())?;
        }
        Ok(base)
    }

    /// Creates the fake profile tree and returns its paths.
    pub fn fake_profile(&self) -> io::Result<FakeProfile> {
        let users_root = self.mkdir("Users")?;
        let profile = self.mkdir("Users\\testuser")?;
        let local = self.mkdir("Users\\testuser\\AppData\\Local")?;
        let roaming = self.mkdir("Users\\testuser\\AppData\\Roaming")?;
        let local_low = self.mkdir("Users\\testuser\\AppData\\LocalLow")?;
        let program_data = self.mkdir("ProgramData")?;
        Ok(FakeProfile {
            users_root,
            profile,
            local,
            roaming,
            local_low,
            program_data,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_root_is_named_and_marked_for_tests() {
        let root = TestRoot::new().unwrap();
        let name = root
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert!(name.starts_with("leanwin-it-"), "{name}");
        assert!(root.path().join(MARKER_FILE).is_file());
        // Compare real paths on both sides: %TEMP% may be spelled with 8.3 short names.
        let temp = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        assert!(
            std::fs::canonicalize(root.path())
                .unwrap()
                .starts_with(temp)
        );
    }

    #[test]
    fn the_root_path_is_the_real_long_spelling_that_windows_reports() {
        let root = TestRoot::new().unwrap();
        let reported = std::fs::canonicalize(root.path()).unwrap();
        let reported = reported.to_str().unwrap();
        let reported = reported.strip_prefix("\\\\?\\").unwrap_or(reported);
        assert_eq!(root.path().to_str().unwrap(), reported);
        // It is the same folder as the temp directory the OS handed out.
        assert_eq!(
            std::fs::canonicalize(root.temp_dir_path()).unwrap(),
            std::fs::canonicalize(root.path()).unwrap()
        );
    }

    #[test]
    fn dropping_a_root_removes_it() {
        let path;
        {
            let root = TestRoot::new().unwrap();
            root.write("a\\b\\c.txt", b"x").unwrap();
            path = root.path().to_path_buf();
            assert!(path.exists());
        }
        assert!(!path.exists());
    }

    #[test]
    fn paths_that_leave_the_root_are_refused() {
        let root = TestRoot::new().unwrap();
        for bad in [
            "..\\x",
            "a\\..\\..\\x",
            "C:\\Windows",
            "\\\\server\\share",
            "\\rooted",
        ] {
            assert!(root.join(bad).is_err(), "{bad}");
            assert!(root.write(bad, b"x").is_err(), "{bad}");
            assert!(root.mkdir(bad).is_err(), "{bad}");
        }
        assert!(root.join("a\\.\\b").is_ok());
    }

    #[test]
    fn write_creates_parents_and_contents() {
        let root = TestRoot::new().unwrap();
        let file = root.write("deep\\er\\file.bin", b"hello").unwrap();
        assert_eq!(std::fs::read(file).unwrap(), b"hello");
    }

    #[test]
    fn fill_makes_the_requested_number_of_files() {
        let root = TestRoot::new().unwrap();
        let base = root.fill("big", 250, 7).unwrap();
        let mut files = 0;
        for d in std::fs::read_dir(&base).unwrap() {
            files += std::fs::read_dir(d.unwrap().path()).unwrap().count();
        }
        assert_eq!(files, 250);
        // A fan-out of zero is treated as one folder.
        assert!(root.fill("one", 3, 0).is_ok());
    }

    #[test]
    fn the_fake_profile_has_the_standard_folders() {
        let root = TestRoot::new().unwrap();
        let p = root.fake_profile().unwrap();
        for dir in [
            &p.users_root,
            &p.profile,
            &p.local,
            &p.roaming,
            &p.local_low,
            &p.program_data,
        ] {
            assert!(dir.is_dir(), "{}", dir.display());
            assert!(dir.starts_with(root.path()));
        }
        assert!(p.local.ends_with("AppData\\Local"));
    }
}
