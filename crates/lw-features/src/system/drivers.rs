//! Reader for the driver-store listing (`pnputil /enum-drivers`).
//!
//! Why it exists: the rule `system.driver-store` may only offer driver packages that are
//! *older copies* of a driver that has a newer one installed. That decision rests on this text,
//! so the parser is strict: anything it cannot fully recognise is an error and the rule does
//! nothing (SAFETY S7).
//!
//! The labels in front of each value ("Published Name", ...) are translated by Windows, so they
//! are never read. Each block is recognised by the *position* and *shape* of its values instead.
//! Dates are only understood in the month/day/year layout; any other layout leaves the date
//! unknown and that driver's group is never offered (we do not guess day from month).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use lw_safety::{DriverName, DriverTarget};

/// A calendar date from the driver listing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    /// Four-digit year.
    pub year: u16,
    /// Month, 1 to 12.
    pub month: u8,
    /// Day, 1 to 31.
    pub day: u8,
}

impl Date {
    /// The same text read day first instead of month first. A date whose second number is above
    /// twelve can only be month first and reads the same either way.
    #[must_use]
    pub fn read_day_first(self) -> Date {
        if self.day <= 12 {
            Date {
                year: self.year,
                month: self.day,
                day: self.month,
            }
        } else {
            self
        }
    }
}

/// One driver package in the driver store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriverPackage {
    /// Name in the driver store, like `oem12.inf` (lowercase).
    pub published: String,
    /// Name the vendor gave the package, like `nvhda.inf` (as printed).
    pub original: String,
    /// Vendor name as printed.
    pub provider: String,
    /// Device class name as printed.
    pub class_name: String,
    /// Device class GUID, lowercase, with braces.
    pub class_guid: String,
    /// Driver date, when it was in the month/day/year layout.
    pub date: Option<Date>,
    /// Driver version text, like `1.0.0.10`.
    pub version: String,
    /// The version as numbers, for comparing.
    pub version_parts: Vec<u32>,
}

impl DriverPackage {
    /// Packages with the same key are versions of the same driver.
    #[must_use]
    pub fn group_key(&self) -> (String, String, String) {
        (
            self.original.to_lowercase(),
            self.provider.to_lowercase(),
            self.class_guid.clone(),
        )
    }

    /// Ordering key: later date wins, then the higher version.
    #[must_use]
    pub fn rank(&self) -> (Option<Date>, Vec<u32>) {
        (self.date, self.version_parts.clone())
    }
}

/// Why a listing could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DriverListError {
    /// No driver blocks were found.
    NoDrivers,
    /// A block did not look like a driver entry. Holds the 1-based block number.
    BadBlock(usize),
    /// Two blocks claimed the same published name.
    DuplicateName(String),
}

impl fmt::Display for DriverListError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoDrivers => write!(f, "no drivers found in the listing"),
            Self::BadBlock(n) => write!(f, "entry {n} of the driver listing is not recognisable"),
            Self::DuplicateName(name) => write!(f, "the listing names {name} twice"),
        }
    }
}

impl std::error::Error for DriverListError {}

/// Parse the text printed by the driver-store listing command.
///
/// An unrecognisable block anywhere rejects the whole listing.
pub fn parse_driver_list(text: &str) -> Result<Vec<DriverPackage>, DriverListError> {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut blocks: Vec<Vec<&str>> = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !current.is_empty() {
                blocks.push(std::mem::take(&mut current));
            }
        } else {
            current.push(line);
        }
    }
    if !current.is_empty() {
        blocks.push(current);
    }

    let starts_like_driver = |lines: &Vec<&str>| {
        lines
            .first()
            .and_then(|l| value_of(l))
            .is_some_and(is_published_name)
    };
    // With no driver-looking entry at all, say so plainly instead of blaming a block.
    if !blocks.iter().any(starts_like_driver) {
        return Err(DriverListError::NoDrivers);
    }
    let mut drivers = Vec::new();
    for (index, lines) in blocks.iter().enumerate() {
        let looks_like_driver = lines
            .first()
            .and_then(|l| value_of(l))
            .is_some_and(is_published_name);
        if !looks_like_driver {
            // Only the title paragraph in front of the first driver may be something else.
            if index == 0 {
                continue;
            }
            return Err(DriverListError::BadBlock(index + 1));
        }
        drivers.push(parse_block(lines).ok_or(DriverListError::BadBlock(index + 1))?);
    }
    if drivers.is_empty() {
        return Err(DriverListError::NoDrivers);
    }
    let mut seen = BTreeSet::new();
    for d in &drivers {
        if !seen.insert(d.published.clone()) {
            return Err(DriverListError::DuplicateName(d.published.clone()));
        }
    }
    Ok(drivers)
}

/// The packages that are older copies of a driver with a newer one installed.
///
/// A group is only considered when every member has a known date, and a copy is offered only
/// when it is older whether the dates are read month first or day first. Packages that tie for the
/// newest are all kept, so a tie offers nothing.
#[must_use]
pub fn older_versions(drivers: &[DriverPackage]) -> Vec<&DriverPackage> {
    let mut groups: BTreeMap<(String, String, String), Vec<&DriverPackage>> = BTreeMap::new();
    for d in drivers {
        groups.entry(d.group_key()).or_default().push(d);
    }
    let mut older: Vec<&DriverPackage> = Vec::new();
    for members in groups.values() {
        if members.len() < 2 || members.iter().any(|d| d.date.is_none()) {
            continue;
        }
        let Some(best) = members.iter().map(|d| d.rank()).max() else {
            continue;
        };
        // The listing does not say whether its dates are month first or day first. A copy counts
        // as older only when it is older under both readings; if they disagree, nothing is
        // offered, because a wrong guess would remove the newer driver.
        let day_first =
            |d: &DriverPackage| (d.date.map(Date::read_day_first), d.version_parts.clone());
        let Some(best_day_first) = members.iter().map(|d| day_first(d)).max() else {
            continue;
        };
        older.extend(
            members
                .iter()
                .filter(|d| d.rank() < best && day_first(d) < best_day_first),
        );
    }
    // Keep the order of the listing.
    older.sort_by_key(|d| drivers.iter().position(|x| x.published == d.published));
    older
}

/// What identifies a package for the check right before it is removed. `None` when the package
/// cannot be described completely (for example it has no vendor name).
#[must_use]
pub fn target_for(package: &DriverPackage) -> Option<DriverTarget> {
    DriverTarget::new(
        DriverName::parse(&package.published)?,
        &package.original,
        &package.provider,
        &package.class_guid,
        &package.version,
        package.date.map(|d| (d.year, d.month, d.day)),
    )
}

/// The check right before removing a driver: compare a fresh listing with what was scanned.
///
/// Windows can reuse a name like `oem12.inf` for a different package, so every field must match,
/// and the package must still be an older copy of something newer. The error is a stable code
/// for the journal: `driver_gone`, `driver_changed` or `driver_not_older`.
pub fn recheck_driver(
    current: &[DriverPackage],
    target: &DriverTarget,
) -> Result<(), &'static str> {
    let package = current
        .iter()
        .find(|p| p.published == target.name().as_str())
        .ok_or("driver_gone")?;
    let same = package.original.eq_ignore_ascii_case(target.original())
        && package.provider == target.provider()
        && package.class_guid == target.class_guid()
        && package.version == target.version()
        && package.date.map(|d| (d.year, d.month, d.day)) == target.date();
    if !same {
        return Err("driver_changed");
    }
    if older_versions(current)
        .iter()
        .any(|older| older.published == package.published)
    {
        Ok(())
    } else {
        Err("driver_not_older")
    }
}

/// The text after the first colon, trimmed.
fn value_of(line: &str) -> Option<&str> {
    line.split_once(':').map(|(_, v)| v.trim())
}

fn is_published_name(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower
        .strip_prefix("oem")
        .and_then(|rest| rest.strip_suffix(".inf"))
        .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

fn is_guid(value: &str) -> bool {
    let Some(inner) = value.strip_prefix('{').and_then(|v| v.strip_suffix('}')) else {
        return false;
    };
    let parts: Vec<&str> = inner.split('-').collect();
    let lengths = [8, 4, 4, 4, 12];
    parts.len() == lengths.len()
        && parts
            .iter()
            .zip(lengths)
            .all(|(p, n)| p.len() == n && p.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn parse_block(lines: &[&str]) -> Option<DriverPackage> {
    // A value that wraps (like several attributes) continues on an indented line with no label.
    let labelled: Vec<&&str> = lines
        .iter()
        .filter(|l| !l.starts_with(char::is_whitespace))
        .collect();
    if labelled.len() < 6 {
        return None;
    }
    let values: Vec<&str> = labelled
        .iter()
        .map(|l| value_of(l))
        .collect::<Option<_>>()?;
    let published = values[0];
    let original = values[1];
    let class_guid = values[4];
    if !is_published_name(published)
        || !original.to_ascii_lowercase().ends_with(".inf")
        || original.len() <= 4
        || !is_guid(class_guid)
    {
        return None;
    }
    // Some packages carry extra lines between the class and the driver version: an extension id
    // (a GUID) or a class version (a bare version number). Anything else there is not understood
    // and rejects the entry. The driver version line is found by its shape: "date version".
    let mut at = 5;
    let (date_text, version) = loop {
        let value = *values.get(at)?;
        if let Some(pair) = date_and_version(value) {
            break pair;
        }
        let harmless_extra = is_guid(value) || parse_version(value).is_some();
        if !harmless_extra || at >= 7 {
            return None;
        }
        at += 1;
    };
    let version_parts = parse_version(version)?;
    let date = match parse_date(date_text)? {
        ParsedDate::Known(d) => Some(d),
        ParsedDate::Unknown => None,
    };
    Some(DriverPackage {
        published: published.to_ascii_lowercase(),
        original: original.to_string(),
        provider: values[2].to_string(),
        class_name: values[3].to_string(),
        class_guid: class_guid.to_ascii_lowercase(),
        date,
        version: version.to_string(),
        version_parts,
    })
}

/// A value like `06/28/2024 1.0.0.1`: a date-shaped word, then a version number, and nothing else.
fn date_and_version(value: &str) -> Option<(&str, &str)> {
    let mut tokens = value.split_whitespace();
    let (date, version) = (tokens.next()?, tokens.next()?);
    if tokens.next().is_some() || parse_date(date).is_none() || parse_version(version).is_none() {
        return None;
    }
    Some((date, version))
}

fn parse_version(text: &str) -> Option<Vec<u32>> {
    let parts: Option<Vec<u32>> = text
        .split('.')
        .map(|p| {
            if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
                None
            } else {
                p.parse().ok()
            }
        })
        .collect();
    parts.filter(|p| (2..=4).contains(&p.len()))
}

/// What a date-shaped piece of text turned out to be.
enum ParsedDate {
    /// Month/day/year, understood.
    Known(Date),
    /// Date-shaped, but in a layout we do not trust.
    Unknown,
}

/// `None`: not a date at all.
fn parse_date(text: &str) -> Option<ParsedDate> {
    let separator = text.chars().find(|c| matches!(c, '/' | '.' | '-'))?;
    let parts: Vec<&str> = text.split(separator).collect();
    if parts.len() != 3
        || parts
            .iter()
            .any(|p| p.is_empty() || p.len() > 4 || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    if separator != '/' || parts[2].len() != 4 {
        return Some(ParsedDate::Unknown);
    }
    let month: u8 = parts[0].parse().ok()?;
    let day: u8 = parts[1].parse().ok()?;
    let year: u16 = parts[2].parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return Some(ParsedDate::Unknown);
    }
    Some(ParsedDate::Known(Date { year, month, day }))
}

#[cfg(test)]
#[path = "drivers_tests.rs"]
mod tests;
