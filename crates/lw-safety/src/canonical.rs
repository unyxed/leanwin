//! `CanonicalPath`: a path that has been resolved against the real disk (invariant S5).
//!
//! Why it exists: the Executor accepts only this type, so no string can reach a delete call
//! without having been normalized. The field is private and the only public constructor is
//! [`canonicalize`] (decision T11). Equality and prefix tests use names folded by the operating
//! system's own upper-casing, so `C:\WINDOWS` and `c:\windows` are the same folder.
//!
//! How resolution works: the lexical stage ([`LexicalPath`]) cleans the spelling. If the path
//! exists, Windows then reports its real final path through an open handle, which expands 8.3
//! names, fixes the casing and follows every *intermediate* link to the real location (the last
//! component is looked at, never followed). If it does not exist yet (a restore destination),
//! the deepest existing ancestor is resolved the same way and the rest is appended.

use std::fmt;
use std::hash::{Hash, Hasher};

use lw_win::WinError;
use lw_win::fs::{FinalPath, open_query};
use lw_win::text::fold_upper;

use crate::path::{LexicalPath, PathError, looks_like_short_name};

/// Why a path could not be canonicalized. Every variant means "refuse the action" (S7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CanonError {
    /// The text is not an acceptable path.
    Path(PathError),
    /// Windows could not answer (access denied, sharing violation, ...).
    Os(WinError),
    /// The path does not exist and contains an 8.3-looking name that cannot be expanded.
    Unresolvable,
}

impl fmt::Display for CanonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CanonError::Path(e) => write!(f, "{e}"),
            CanonError::Os(e) => write!(f, "Windows could not check the path ({e})"),
            CanonError::Unresolvable => {
                f.write_str("the path has a short (8.3) name that does not exist on disk")
            }
        }
    }
}

impl std::error::Error for CanonError {}

impl From<PathError> for CanonError {
    fn from(e: PathError) -> Self {
        CanonError::Path(e)
    }
}

impl From<WinError> for CanonError {
    fn from(e: WinError) -> Self {
        CanonError::Os(e)
    }
}

/// A fully resolved path. Cannot be built from a plain string.
#[derive(Debug, Clone)]
pub struct CanonicalPath {
    drive: char,
    parts: Vec<String>,
    key: Vec<String>,
}

impl CanonicalPath {
    /// Builds a path from an already-cleaned lexical path, folding names for comparison.
    /// `pub(crate)`: only code inside `lw-safety` (the protected list, the resolver) may do this.
    pub(crate) fn from_lexical(lexical: &LexicalPath) -> Result<CanonicalPath, CanonError> {
        let parts: Vec<String> = lexical.components().to_vec();
        let key = parts
            .iter()
            .map(|p| fold_upper(p))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(CanonicalPath {
            drive: lexical.drive(),
            parts,
            key,
        })
    }

    /// Builds a canonical path from the real path of an **open handle**, without opening the file
    /// again (a second open would be a race). [`FinalPath`] can only come from a handle, so this
    /// does not let a caller invent a path. The Executor uses it to re-check what it really holds.
    pub fn from_final_path(path: &FinalPath) -> Result<CanonicalPath, CanonError> {
        CanonicalPath::from_lexical(&LexicalPath::parse(path.as_str())?)
    }

    /// The drive letter, upper case.
    #[must_use]
    pub fn drive(&self) -> char {
        self.drive
    }

    /// The names below the drive root, with the real spelling from the disk.
    #[must_use]
    pub fn components(&self) -> &[String] {
        &self.parts
    }

    /// True for a volume root such as `C:\`.
    #[must_use]
    pub fn is_root(&self) -> bool {
        self.parts.is_empty()
    }

    /// The last name, or `None` for a volume root.
    #[must_use]
    pub fn file_name(&self) -> Option<&str> {
        self.parts.last().map(String::as_str)
    }

    /// The containing folder, or `None` for a volume root.
    #[must_use]
    pub fn parent(&self) -> Option<CanonicalPath> {
        if self.parts.is_empty() {
            return None;
        }
        let n = self.parts.len() - 1;
        Some(CanonicalPath {
            drive: self.drive,
            parts: self.parts[..n].to_vec(),
            key: self.key[..n].to_vec(),
        })
    }

    /// True when `self` is `prefix` itself or anything below it.
    #[must_use]
    pub fn starts_with(&self, prefix: &CanonicalPath) -> bool {
        self.drive == prefix.drive
            && self.key.len() >= prefix.key.len()
            && self.key[..prefix.key.len()] == prefix.key[..]
    }

    /// The names folded for comparison (upper-cased by the OS rules), outermost first.
    #[must_use]
    pub(crate) fn keys(&self) -> &[String] {
        &self.key
    }

    /// Number of names below the root. The root has depth 0.
    #[must_use]
    pub fn depth(&self) -> usize {
        self.parts.len()
    }
}

impl PartialEq for CanonicalPath {
    fn eq(&self, other: &Self) -> bool {
        self.drive == other.drive && self.key == other.key
    }
}

impl Eq for CanonicalPath {}

impl Hash for CanonicalPath {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.drive.hash(state);
        self.key.hash(state);
    }
}

impl fmt::Display for CanonicalPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:\\{}", self.drive, self.parts.join("\\"))
    }
}

/// Cleans `input` and resolves it against the real disk.
///
/// Existing paths come back with their real casing and long names, with intermediate links
/// resolved. A missing path keeps its tail as written, after resolving its deepest existing
/// ancestor. Anything Windows cannot answer is an error, never a guess (S7).
pub fn canonicalize(input: &str) -> Result<CanonicalPath, CanonError> {
    canonicalize_with(&RealDisk, input)
}

/// What the canonicalizer needs to ask the disk. A trait so tests can provoke answers a healthy
/// disk never gives (access denied, odd final paths).
pub(crate) trait DiskView {
    /// The real final path of an existing `X:\...` path, without the `\\?\` prefix.
    fn real_path(&self, path: &str) -> Result<String, WinError>;
}

/// The real disk, through an open handle.
struct RealDisk;

impl DiskView for RealDisk {
    fn real_path(&self, path: &str) -> Result<String, WinError> {
        open_query(path)?.final_path().map(FinalPath::into_string)
    }
}

pub(crate) fn canonicalize_with(
    disk: &dyn DiskView,
    input: &str,
) -> Result<CanonicalPath, CanonError> {
    let lexical = LexicalPath::parse(input)?;

    // Walk up from the full path to the deepest ancestor that exists.
    let all = lexical.components();
    for keep in (0..=all.len()).rev() {
        match disk.real_path(&join(lexical.drive(), &all[..keep])) {
            Ok(real) => {
                let resolved = LexicalPath::parse(&real)?;
                let rest = &all[keep..];
                if rest.iter().any(|p| looks_like_short_name(p)) {
                    return Err(CanonError::Unresolvable);
                }
                let mut parts = resolved.components().to_vec();
                parts.extend(rest.iter().cloned());
                let text = join(resolved.drive(), &parts);
                return CanonicalPath::from_lexical(&LexicalPath::parse(&text)?);
            }
            Err(e) if e.is_not_found() => {}
            Err(e) => return Err(CanonError::Os(e)),
        }
    }
    // Not even the volume root exists (a drive letter that is not mounted).
    Err(CanonError::Os(WinError {
        api: "CreateFileW",
        hresult: WinError::PATH_NOT_FOUND,
    }))
}

/// `X:\a\b`, or `X:\` when there are no names.
fn join(drive: char, parts: &[String]) -> String {
    format!("{drive}:\\{}", parts.join("\\"))
}

#[cfg(test)]
#[path = "canonical_disk_tests.rs"]
mod disk_tests;
#[cfg(test)]
#[path = "canonical_tests.rs"]
mod tests;
