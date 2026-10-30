//! Which paths a rule claims: its roots plus its `include` and `exclude` patterns (S1).
//!
//! Why it exists: a root alone is too coarse. `windows.thumbcache` claims only
//! `thumbcache_*.db` inside one folder, not the whole folder. The Guard asks [`claims`] for every
//! action, so the rule cannot touch anything its catalog entry did not name. Matching is
//! case-insensitive like NTFS. The root folder itself is never claimed: a rule cleans what is
//! inside a cache, not the cache folder (a folder is removed only when its claimed contents
//! are gone and it is itself matched by a pattern).
//!
//! Patterns are relative to a root, written with `/`, and are checked for unsafe shapes here as
//! well as in the catalog, so a bug in either cannot widen a claim.

use std::fmt;

use globset::{GlobBuilder, GlobMatcher};

use crate::canonical::CanonicalPath;

/// Why a pattern list was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatternError {
    /// The pattern has a shape a claim must never have (absolute, `..`, drive, ...).
    Unsafe {
        /// The pattern as written.
        pattern: String,
        /// What is wrong with it.
        why: &'static str,
    },
    /// The pattern is not valid glob syntax.
    Invalid {
        /// The pattern as written.
        pattern: String,
    },
}

impl fmt::Display for PatternError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PatternError::Unsafe { pattern, why } => write!(f, "pattern `{pattern}` {why}"),
            PatternError::Invalid { pattern } => {
                write!(f, "pattern `{pattern}` is not a valid pattern")
            }
        }
    }
}

impl std::error::Error for PatternError {}

/// Describes what is wrong with a pattern's shape, or `None` if the shape is acceptable: a
/// relative glob with forward slashes only, no `..`, no drive letter or stream colon, no
/// absolute start and no environment token.
#[must_use]
pub fn pattern_problem(pattern: &str) -> Option<&'static str> {
    if pattern.trim().is_empty() {
        Some("is empty")
    } else if pattern.contains('\\') {
        Some("uses a backslash (write patterns with /)")
    } else if pattern.contains(':') {
        Some("contains a colon (drive letters and streams are not allowed)")
    } else if pattern.contains('%') {
        Some("contains a % token")
    } else if pattern.starts_with('/') {
        Some("is absolute")
    } else if pattern.split('/').any(|part| part == "..") {
        Some("contains ..")
    } else {
        None
    }
}

/// A compiled list of relative glob patterns.
#[derive(Debug, Clone)]
pub struct Patterns {
    matchers: Vec<GlobMatcher>,
}

impl Patterns {
    /// A list that matches nothing: as `include` it claims nothing, as `exclude` it excludes nothing.
    #[must_use]
    pub fn none() -> Patterns {
        Patterns {
            matchers: Vec::new(),
        }
    }

    /// Compiles `patterns`. An empty list is allowed and matches nothing.
    pub fn new<S: AsRef<str>>(patterns: &[S]) -> Result<Patterns, PatternError> {
        let mut matchers = Vec::new();
        for pattern in patterns {
            let pattern = pattern.as_ref();
            if let Some(why) = pattern_problem(pattern) {
                return Err(PatternError::Unsafe {
                    pattern: pattern.to_string(),
                    why,
                });
            }
            let glob = GlobBuilder::new(pattern)
                .case_insensitive(true)
                .literal_separator(true)
                .build()
                .map_err(|_| PatternError::Invalid {
                    pattern: pattern.to_string(),
                })?;
            matchers.push(glob.compile_matcher());
        }
        Ok(Patterns { matchers })
    }

    fn matches(&self, relative: &str) -> bool {
        self.matchers.iter().any(|m| m.is_match(relative))
    }
}

/// True when some root claims `path`: the path is strictly below the root, matches an `include`
/// pattern and neither it nor any folder above it (below the root) matches an `exclude` pattern.
#[must_use]
pub fn claims(
    roots: &[CanonicalPath],
    include: &Patterns,
    exclude: &Patterns,
    path: &CanonicalPath,
) -> bool {
    roots.iter().any(|root| {
        if !path.starts_with(root) || path.depth() <= root.depth() {
            return false;
        }
        let parts = &path.components()[root.depth()..];
        if !include.matches(&parts.join("/")) {
            return false;
        }
        !(1..=parts.len()).any(|n| exclude.matches(&parts[..n].join("/")))
    })
}

#[cfg(test)]
#[path = "claim_tests.rs"]
mod tests;
