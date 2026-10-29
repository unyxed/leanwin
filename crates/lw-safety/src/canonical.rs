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
use lw_win::fs::open_query;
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
    let lexical = LexicalPath::parse(input)?;

    // Walk up from the full path to the deepest ancestor that exists.
    let all = lexical.components();
    for keep in (0..=all.len()).rev() {
        let candidate = join(lexical.drive(), &all[..keep]);
        match open_query(&candidate) {
            Ok(handle) => {
                let real = handle.final_path()?;
                let resolved = LexicalPath::parse(&real)?;
                let mut parts = resolved.components().to_vec();
                let rest = &all[keep..];
                if rest.iter().any(|p| looks_like_short_name(p)) {
                    return Err(CanonError::Unresolvable);
                }
                parts.extend(rest.iter().cloned());
                let mut text = join(resolved.drive(), &parts);
                if parts.is_empty() {
                    text = format!("{}:\\", resolved.drive());
                }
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
mod tests {
    use super::*;

    #[test]
    fn s5_real_casing_and_long_names_come_from_the_disk() {
        let p = canonicalize("c:\\WINDOWS\\system32").unwrap();
        assert_eq!(p.to_string(), "C:\\Windows\\System32");
        let p = canonicalize("C:\\PROGRA~1").unwrap();
        assert_eq!(p.to_string(), "C:\\Program Files");
    }

    #[test]
    fn s5_dot_dot_and_trailing_junk_are_cleaned() {
        let p = canonicalize("C:/Windows/./System32/../System32/").unwrap();
        assert_eq!(p.to_string(), "C:\\Windows\\System32");
    }

    #[test]
    fn s5_the_volume_root_is_canonical() {
        let p = canonicalize("c:\\").unwrap();
        assert_eq!(p.to_string(), "C:\\");
        assert!(p.is_root());
        assert_eq!(p.parent(), None);
        assert_eq!(p.file_name(), None);
    }

    #[test]
    fn s5_a_missing_tail_is_kept_after_the_existing_ancestor_is_resolved() {
        let p = canonicalize("c:\\windows\\nope-9f2a\\inner").unwrap();
        assert_eq!(p.to_string(), "C:\\Windows\\nope-9f2a\\inner");
    }

    #[test]
    fn s5_a_missing_8_3_name_cannot_be_trusted() {
        assert_eq!(
            canonicalize("C:\\PROGRA~1\\NOSUCH~1"),
            Err(CanonError::Unresolvable)
        );
        assert_eq!(
            canonicalize("C:\\Windows\\NOSUCH~7"),
            Err(CanonError::Unresolvable)
        );
    }

    #[test]
    fn s5_an_unmounted_drive_is_an_error_not_a_guess() {
        // Drive letters from the end of the alphabet are very unlikely to be mounted; skip the
        // test if this machine really has one.
        let letter = ('Q'..='Z')
            .rev()
            .find(|l| open_query(&format!("{l}:\\")).is_err());
        if let Some(l) = letter {
            assert!(matches!(
                canonicalize(&format!("{l}:\\x")),
                Err(CanonError::Os(_))
            ));
        }
    }

    #[test]
    fn s5_text_that_is_not_a_path_is_refused_with_the_lexical_reason() {
        assert_eq!(
            canonicalize("\\\\.\\C:\\Windows"),
            Err(CanonError::Path(PathError::DevicePath))
        );
        assert_eq!(
            canonicalize("C:\\a:b"),
            Err(CanonError::Path(PathError::IllegalCharacter))
        );
    }

    #[test]
    fn comparison_ignores_case_and_prefix_tests_work_per_name() {
        let a = canonicalize("C:\\Windows").unwrap();
        let b = canonicalize("c:\\WINDOWS\\system32").unwrap();
        let c = canonicalize("C:\\WindowsX").unwrap();
        assert!(b.starts_with(&a));
        assert!(a.starts_with(&a));
        assert!(!a.starts_with(&b));
        // "Windows" must not be treated as a prefix of "WindowsX": compare whole names.
        assert!(!c.starts_with(&a));
        assert_eq!(a, canonicalize("c:\\windows").unwrap());
        assert_eq!(b.parent().unwrap(), canonicalize("C:\\Windows").unwrap());
        assert_eq!(b.file_name(), Some("System32"));
        assert_eq!(b.depth(), 2);
    }

    #[test]
    fn paths_on_different_drives_are_never_prefixes() {
        let c = LexicalPath::parse("C:\\a").unwrap();
        let d = LexicalPath::parse("D:\\a").unwrap();
        let c = CanonicalPath::from_lexical(&c).unwrap();
        let d = CanonicalPath::from_lexical(&d).unwrap();
        assert!(!c.starts_with(&d));
        assert_ne!(c, d);
    }

    #[test]
    fn equal_paths_hash_equally() {
        use std::collections::HashSet;
        let mut set = HashSet::new();
        set.insert(canonicalize("C:\\Windows").unwrap());
        assert!(set.contains(&canonicalize("c:\\WINDOWS").unwrap()));
    }

    #[test]
    fn errors_read_as_plain_words() {
        assert!(CanonError::Unresolvable.to_string().contains("short"));
        assert!(
            CanonError::Path(PathError::Empty)
                .to_string()
                .contains("empty")
        );
        let os = CanonError::Os(WinError {
            api: "X",
            hresult: 0,
        });
        assert!(os.to_string().contains("Windows could not"));
    }
}
