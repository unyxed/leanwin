//! Reader for the sleep-states report of the power tool (`powercfg /a`), which says whether
//! hibernation and Fast Startup are available.
//!
//! Why it exists: switching hibernation off also switches Fast Startup off, and the screen should
//! be able to say whether either is on right now. The size of `hiberfil.sys` already tells whether
//! the file exists; this tells what Windows says it can do with it.
//!
//! The tool has no language switch, and the report is plain text, so this reader only understands
//! the English layout and refuses anything else (SAFETY S7): no cleanup depends on it. The layout
//! is: a heading line ending in a colon, then states indented by spaces, each followed by its
//! reasons indented by a tab. The two headings are told apart by the word "not".

use std::fmt;

/// What the report says.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct SleepStates {
    /// States Windows says are available, such as `Standby (S3)`.
    pub available: Vec<String>,
    /// States that are not, each with Windows' reasons.
    pub unavailable: Vec<(String, Vec<String>)>,
}

/// Why the report could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SleepError {
    /// The text did not look like the English report.
    NotRecognised,
}

impl fmt::Display for SleepError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Windows' answer was not in the expected form")
    }
}

impl std::error::Error for SleepError {}

impl SleepStates {
    /// Whether the named state (`Hibernate`, `Fast Startup`, ...) is listed as available.
    #[must_use]
    pub fn is_available(&self, state: &str) -> bool {
        self.available.iter().any(|s| s.eq_ignore_ascii_case(state))
    }

    /// Whether Windows lists the named state at all, available or not.
    #[must_use]
    pub fn mentions(&self, state: &str) -> bool {
        self.is_available(state)
            || self
                .unavailable
                .iter()
                .any(|(s, _)| s.eq_ignore_ascii_case(state))
    }
}

enum Section {
    Available,
    Unavailable,
}

/// Reads the report. Anything that is not the English layout is `NotRecognised`.
pub fn parse_sleep_states(text: &str) -> Result<SleepStates, SleepError> {
    let mut out = SleepStates::default();
    let mut section: Option<Section> = None;
    for line in text.lines() {
        let line = line.trim_end_matches(['\r', '\u{feff}']);
        if line.trim().is_empty() {
            continue;
        }
        if !line.starts_with([' ', '\t']) {
            let lower = line.to_ascii_lowercase();
            if !lower.contains("sleep states") || !lower.ends_with(':') {
                return Err(SleepError::NotRecognised);
            }
            section = Some(if lower.contains("not available") {
                Section::Unavailable
            } else if lower.contains("available") {
                Section::Available
            } else {
                return Err(SleepError::NotRecognised);
            });
        } else if line.starts_with('\t') {
            // A reason belongs to the state before it, and only unavailable states have any.
            match (&section, out.unavailable.last_mut()) {
                (Some(Section::Unavailable), Some((_, reasons))) => {
                    reasons.push(line.trim().to_string());
                }
                _ => return Err(SleepError::NotRecognised),
            }
        } else {
            let name = line.trim().to_string();
            match &section {
                Some(Section::Available) => out.available.push(name),
                Some(Section::Unavailable) => out.unavailable.push((name, Vec::new())),
                None => return Err(SleepError::NotRecognised),
            }
        }
    }
    if section.is_none() {
        return Err(SleepError::NotRecognised);
    }
    Ok(out)
}

#[cfg(test)]
#[path = "sleep_tests.rs"]
mod tests;
