//! Readers for the shadow-copy (restore point) listings: how much space they use, and how many
//! copies exist.
//!
//! Why it exists: the rule `system.restore-points` may delete the *oldest* copy, one at a time,
//! and only while at least two exist, so the newest copy always stays. Windows picks the oldest
//! itself, so we never need to read dates (whose layout depends on the language). We only need a
//! reliable count and the storage figures.
//!
//! Labels are translated by Windows, so they are never read. Lines are recognised by shape: a
//! volume line looks like `(C:)\\?\Volume{...}\`, a copy is an ID line followed by such a volume
//! line, sizes look like `2.03 GB (0%)`. Anything else rejects the listing (SAFETY S7).

use std::collections::BTreeMap;
use std::fmt;

use crate::system::store::parse_size;

/// Shadow-copy storage use for one volume. Sizes are in bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShadowStorage {
    /// Drive letter of the volume being protected.
    pub drive: char,
    /// Space used by existing copies.
    pub used: u64,
    /// Space set aside so far.
    pub allocated: u64,
    /// The cap, or `None` when there is none ("UNBOUNDED").
    pub maximum: Option<u64>,
}

/// Why a listing could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShadowError {
    /// The text did not look like the tool's listing.
    NotRecognised,
    /// A size could not be read.
    BadFigure,
}

impl fmt::Display for ShadowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotRecognised => "Windows' answer was not in the expected form",
            Self::BadFigure => "a figure in Windows' answer could not be read",
        })
    }
}

impl std::error::Error for ShadowError {}

/// How many shadow copies exist on each drive, and how many of them are ordinary restore points.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CopyCounts {
    all: BTreeMap<char, usize>,
    restore_points: BTreeMap<char, usize>,
}

impl CopyCounts {
    /// Copies of any kind on `drive` (0 when none were listed).
    #[must_use]
    pub fn get(&self, drive: char) -> usize {
        self.all
            .get(&drive.to_ascii_uppercase())
            .copied()
            .unwrap_or(0)
    }

    /// Copies of any kind on every drive together.
    #[must_use]
    pub fn total(&self) -> usize {
        self.all.values().sum()
    }

    /// Copies on `drive` that are positively recognised as ordinary restore points: made by
    /// Windows' own software provider and of the client-accessible type.
    #[must_use]
    pub fn restore_points(&self, drive: char) -> usize {
        self.restore_points
            .get(&drive.to_ascii_uppercase())
            .copied()
            .unwrap_or(0)
    }

    /// Whether the oldest copy on `drive` may be deleted.
    ///
    /// The tool's "oldest" is scoped by drive only, not by what made the copy. So this is true
    /// only when *every* copy on the drive is a recognised restore point (a backup program's
    /// snapshot, or anything we cannot read, could otherwise be picked, or could make two copies
    /// look like two restore points) and at least two exist, so the newest always stays.
    #[must_use]
    pub fn may_delete_oldest(&self, drive: char) -> bool {
        self.get(drive) == self.restore_points(drive) && self.restore_points(drive) >= 2
    }
}

/// Parse the storage listing. At least one volume must be present.
pub fn parse_shadow_storage(text: &str) -> Result<Vec<ShadowStorage>, ShadowError> {
    let lines = checked_lines(text)?;
    let mut found = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let Some(first) = volume_letter(lines[i]) else {
            i += 1;
            continue;
        };
        // An entry whose storage is on another volume, or that is cut short, is partial data:
        // reject the whole listing rather than skip it.
        let complete =
            lines.get(i + 1).and_then(|l| volume_letter(l)) == Some(first) && i + 4 < lines.len();
        if !complete {
            return Err(ShadowError::NotRecognised);
        }
        let used = size_of(lines[i + 2])?;
        let allocated = size_of(lines[i + 3])?;
        let maximum = max_of(lines[i + 4])?;
        found.push(ShadowStorage {
            drive: first,
            used,
            allocated,
            maximum,
        });
        i += 5;
    }
    if found.is_empty() {
        return Err(ShadowError::NotRecognised);
    }
    Ok(found)
}

/// Count the shadow copies per drive in the copy listing. An empty answer counts zero.
pub fn count_shadow_copies(text: &str) -> Result<CopyCounts, ShadowError> {
    let lines = checked_lines(text)?;
    let mut counts = CopyCounts::default();
    for (i, pair) in lines.windows(2).enumerate() {
        let (true, Some(drive)) = (is_guid(value_of(pair[0])), volume_letter(pair[1])) else {
            continue;
        };
        *counts.all.entry(drive).or_insert(0) += 1;
        if is_restore_point(&lines[i..lines.len().min(i + 9)]) {
            *counts.restore_points.entry(drive).or_insert(0) += 1;
        }
    }
    Ok(counts)
}

/// The software provider that makes ordinary restore points (product name, in quotes).
const RESTORE_POINT_PROVIDER: &str = "'Microsoft Software Shadow Copy provider 1.0'";
/// The type System Restore points have in the listing (an identifier, not translated text).
const RESTORE_POINT_TYPE: &str = "ClientAccessibleWriters";

/// Whether one copy's lines show the Windows software provider and the restore-point type. The
/// provider is the quoted value after the machine lines and the type is the line right after it.
fn is_restore_point(entry: &[&str]) -> bool {
    let Some(at) = entry
        .iter()
        .skip(3)
        .position(|l| value_of(l).starts_with('\'') && value_of(l).ends_with('\''))
    else {
        return false;
    };
    let provider_line = at + 3;
    value_of(entry[provider_line]) == RESTORE_POINT_PROVIDER
        && entry
            .get(provider_line + 1)
            .is_some_and(|l| value_of(l) == RESTORE_POINT_TYPE)
}

/// The non-empty lines, after checking the tool's banner is the first line.
fn checked_lines(text: &str) -> Result<Vec<&str>, ShadowError> {
    let text = text.trim_start_matches('\u{feff}');
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    match lines.first() {
        Some(first) if first.to_ascii_lowercase().starts_with("vssadmin") => Ok(lines),
        _ => Err(ShadowError::NotRecognised),
    }
}

/// The text after the first colon, trimmed ("" when there is none).
fn value_of(line: &str) -> &str {
    line.split_once(':').map_or("", |(_, v)| v.trim())
}

/// For a volume line like `Label: (C:)\\?\Volume{...}\`, the drive letter.
fn volume_letter(line: &str) -> Option<char> {
    let value = value_of(line);
    let mut chars = value.chars();
    if chars.next()? != '(' {
        return None;
    }
    let letter = chars.next()?;
    if !letter.is_ascii_alphabetic() || chars.next()? != ':' || chars.next()? != ')' {
        return None;
    }
    value
        .contains("\\\\?\\Volume{")
        .then_some(letter.to_ascii_uppercase())
}

fn is_guid(value: &str) -> bool {
    let Some(inner) = value.strip_prefix('{').and_then(|v| v.strip_suffix('}')) else {
        return false;
    };
    let lengths = [8, 4, 4, 4, 12];
    let parts: Vec<&str> = inner.split('-').collect();
    parts.len() == lengths.len()
        && parts
            .iter()
            .zip(lengths)
            .all(|(p, n)| p.len() == n && p.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The size part of a value like `2.03 GB (0%)`.
fn size_text(line: &str) -> &str {
    let value = value_of(line);
    value.split(" (").next().unwrap_or(value).trim()
}

fn size_of(line: &str) -> Result<u64, ShadowError> {
    parse_size(size_text(line)).map_err(|_| ShadowError::BadFigure)
}

fn max_of(line: &str) -> Result<Option<u64>, ShadowError> {
    let text = size_text(line);
    if text == "UNBOUNDED" {
        return Ok(None);
    }
    parse_size(text)
        .map(Some)
        .map_err(|_| ShadowError::BadFigure)
}

#[cfg(test)]
#[path = "shadows_tests.rs"]
mod tests;
