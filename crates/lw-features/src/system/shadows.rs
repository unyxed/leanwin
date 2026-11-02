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

/// Whether deleting the oldest copy is allowed: only when another copy would remain.
#[must_use]
pub fn may_delete_oldest(copies: usize) -> bool {
    copies >= 2
}

/// Parse the storage listing. At least one volume must be present.
pub fn parse_shadow_storage(text: &str) -> Result<Vec<ShadowStorage>, ShadowError> {
    let lines = checked_lines(text)?;
    let mut found = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let (Some(first), Some(second)) = (volume_letter(lines[i]), lines.get(i + 1)) else {
            i += 1;
            continue;
        };
        if volume_letter(second) != Some(first) || i + 4 >= lines.len() {
            i += 1;
            continue;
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

/// Count the shadow copies in the copy listing. An empty answer counts zero.
pub fn count_shadow_copies(text: &str) -> Result<usize, ShadowError> {
    let lines = checked_lines(text)?;
    Ok(lines
        .windows(2)
        .filter(|pair| is_guid(value_of(pair[0])) && volume_letter(pair[1]).is_some())
        .count())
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
