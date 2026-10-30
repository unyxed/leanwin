//! The scanner for `paths` rules: finds what a rule would remove, without changing anything.
//!
//! Why it exists: the CLI and the TUI show sizes before anything happens (S8), and the Executor
//! needs the identity of each item as it was seen (S1, SAFETY section 4). The scanner walks only
//! below the rule's roots, offers only what the rule claims, and never follows a link (S4).
//! Everything the Guard would refuse anyway (links, cloud placeholders, system files, files that
//! are too new) is counted and left out, so the plan shows what will really happen.
//!
//! Each item costs one open of the file, which gives its real path, size and file ID in one
//! go. That is slower than the analyzer's bulk directory reads (M4) but simple and exact.

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use lw_catalog::{Rule, TokenError, Tokens};
use lw_core::{ByteSize, RuleId};
use lw_safety::{
    CanonError, CanonicalPath, ItemIdentity, PatternError, Patterns, canonicalize, claims,
};
use lw_win::fs::open_query;

/// Windows `FILETIME` ticks (100 ns) in one hour.
pub const TICKS_PER_HOUR: i64 = 36_000_000_000;
/// Seconds between 1601-01-01 (the `FILETIME` epoch) and 1970-01-01.
const EPOCH_GAP_SECS: u64 = 11_644_473_600;

/// What a rule claims on one machine: its roots with tokens expanded, and its patterns.
#[derive(Debug, Clone)]
pub struct Claim {
    /// The root folders, canonical.
    pub roots: Vec<CanonicalPath>,
    /// Patterns, relative to a root, that the rule claims.
    pub include: Patterns,
    /// Patterns, relative to a root, that are left alone.
    pub exclude: Patterns,
}

/// Why a rule could not be prepared for scanning. The rule is then not scanned at all (S7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanError {
    /// A root's token could not be expanded.
    Token(TokenError),
    /// A root could not be made canonical.
    Path(CanonError),
    /// A pattern was refused.
    Pattern(PatternError),
}

impl fmt::Display for ScanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScanError::Token(e) => write!(f, "{e}"),
            ScanError::Path(e) => write!(f, "{e}"),
            ScanError::Pattern(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ScanError {}

impl From<TokenError> for ScanError {
    fn from(e: TokenError) -> Self {
        ScanError::Token(e)
    }
}

impl From<CanonError> for ScanError {
    fn from(e: CanonError) -> Self {
        ScanError::Path(e)
    }
}

impl From<PatternError> for ScanError {
    fn from(e: PatternError) -> Self {
        ScanError::Pattern(e)
    }
}

impl Claim {
    /// Expands the rule's roots for one target user and compiles its patterns.
    pub fn of(rule: &Rule, tokens: &Tokens) -> Result<Claim, ScanError> {
        let roots = rule
            .roots
            .iter()
            .map(|root| Ok(canonicalize(&tokens.expand(root)?)?))
            .collect::<Result<Vec<_>, ScanError>>()?;
        Ok(Claim {
            roots,
            include: Patterns::new(&rule.include)?,
            exclude: Patterns::new(&rule.exclude)?,
        })
    }
}

/// One file or folder a rule would remove.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// What was seen, to be re-checked right before acting.
    pub identity: ItemIdentity,
    /// Space it takes on disk, in bytes (0 for folders).
    pub allocated: u64,
}

/// What the scan left out, and why. Shown to the user as "skipped N ...".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Skips {
    /// Links (symlinks, junctions): never followed (S4).
    pub links: u64,
    /// Cloud files that are not stored on this PC (S14).
    pub cloud: u64,
    /// Files marked as system files (S7, D15).
    pub system: u64,
    /// Items changed more recently than the rule's minimum age.
    pub too_new: u64,
    /// Items or folders Windows would not let the scan read.
    pub unreadable: u64,
    /// Roots that do not exist on this PC.
    pub roots_missing: u64,
}

/// The result of scanning one rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// The rule that was scanned.
    pub rule: RuleId,
    /// Everything the rule would remove, deepest first, so a folder comes after its contents.
    pub items: Vec<Item>,
    /// Space the files take on disk.
    pub total: ByteSize,
    /// What was left out.
    pub skips: Skips,
}

/// The current time as Windows `FILETIME` ticks.
#[must_use]
pub fn now_filetime() -> i64 {
    let since_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let ticks = u128::from(since_unix + EPOCH_GAP_SECS) * 10_000_000;
    i64::try_from(ticks).unwrap_or(i64::MAX)
}

/// Scans one `paths` rule. `now` is a `FILETIME` (see [`now_filetime`]).
#[must_use]
pub fn scan(rule: &Rule, claim: &Claim, now: i64) -> Finding {
    let min_age = i64::from(rule.min_age_hours).saturating_mul(TICKS_PER_HOUR);
    let mut finding = Finding {
        rule: rule.id.clone(),
        items: Vec::new(),
        total: ByteSize(0),
        skips: Skips::default(),
    };
    for root in &claim.roots {
        match open_query(&root.to_string()).and_then(|h| h.facts()) {
            Ok(facts) if facts.is_dir && !facts.is_reparse_point() => {
                walk(root, claim, min_age, now, &mut finding);
            }
            Ok(facts) if facts.is_reparse_point() => finding.skips.links += 1,
            Err(e) if e.is_not_found() => finding.skips.roots_missing += 1,
            Ok(_) | Err(_) => finding.skips.unreadable += 1,
        }
    }
    finding
        .items
        .sort_by_key(|i| std::cmp::Reverse(i.identity.path.depth()));
    finding.total = finding.items.iter().fold(ByteSize(0), |sum, i| {
        sum.saturating_add(ByteSize(i.allocated))
    });
    finding
}

/// Walks everything below `root`, depth first, without following links.
fn walk(root: &CanonicalPath, claim: &Claim, min_age: i64, now: i64, finding: &mut Finding) {
    let mut pending = vec![root.to_string()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            finding.skips.unreadable += 1;
            continue;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                finding.skips.unreadable += 1;
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            let child = format!("{}\\{name}", dir.trim_end_matches('\\'));
            // One open answers everything: real path, identity, attributes, sizes.
            let seen = open_query(&child).and_then(|h| Ok((h.facts()?, h.final_path()?)));
            let (facts, real) = match seen {
                Ok(pair) => pair,
                Err(e) if e.is_not_found() => continue,
                Err(_) => {
                    finding.skips.unreadable += 1;
                    continue;
                }
            };
            let Ok(path) = CanonicalPath::from_final_path(&real) else {
                finding.skips.unreadable += 1;
                continue;
            };
            if facts.is_reparse_point() {
                finding.skips.links += 1;
                continue;
            }
            if facts.is_cloud_placeholder() {
                finding.skips.cloud += 1;
                continue;
            }
            if facts.is_system() {
                finding.skips.system += 1;
                continue;
            }
            if facts.is_dir {
                pending.push(path.to_string());
            }
            if !claims(&claim.roots, &claim.include, &claim.exclude, &path) {
                continue;
            }
            if min_age > 0 && now.saturating_sub(facts.last_write) < min_age {
                finding.skips.too_new += 1;
                continue;
            }
            finding.items.push(Item {
                allocated: if facts.is_dir { 0 } else { facts.allocated },
                identity: ItemIdentity::from_facts(path, &facts),
            });
        }
    }
}

#[cfg(test)]
#[path = "paths_tests.rs"]
mod tests;
