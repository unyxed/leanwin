//! User configuration: the mode of each rule and how long the undo store keeps things.
//!
//! Why it exists: the owner's choices (which rules are off, which may run on their own) must
//! survive upgrades and must never be loosened by accident. The file is `config.toml`, versioned.
//! A missing file means the catalog's defaults. A file that cannot be understood fails **closed**
//! (S7): LeanWin still starts, but every rule is Off and `doctor` says why, because falling back
//! to defaults could clean something the owner had switched off. An impossible choice for one
//! rule (Auto on a rule that may only ask, S9) turns just that rule Off and is reported.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use lw_catalog::{Catalog, Rule};
use lw_core::Mode;
use serde::Deserialize;

/// The only file format version understood so far.
pub const CONFIG_VERSION: u32 = 1;
/// How long the undo store keeps things unless the file says otherwise.
pub const DEFAULT_QUARANTINE_DAYS: u32 = 7;
/// The keep time the file may ask for, in days.
pub const QUARANTINE_DAYS: std::ops::RangeInclusive<u32> = 1..=90;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    version: u32,
    quarantine_days: Option<u32>,
    #[serde(default)]
    rules: BTreeMap<String, RawRule>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRule {
    mode: Option<String>,
    auto_threshold_mb: Option<u64>,
}

/// What the file says about one rule.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Choice {
    mode: Result<Option<Mode>, String>,
    auto_threshold_mb: Option<u64>,
}

/// The mode a rule actually runs in, and why it is not what was asked for, if it is not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Effective {
    /// The mode to use.
    pub mode: Mode,
    /// What is wrong with the setting, in plain words.
    pub problem: Option<String>,
}

/// The user's settings. Build with [`Settings::defaults`], [`Settings::parse`] or
/// [`Settings::load`]; none of them can fail, a bad file is remembered as a problem instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    quarantine_days: u32,
    days_problem: Option<String>,
    rules: BTreeMap<String, Choice>,
    file_problem: Option<String>,
}

impl Settings {
    /// No file: the catalog's own defaults.
    #[must_use]
    pub fn defaults() -> Settings {
        Settings {
            quarantine_days: DEFAULT_QUARANTINE_DAYS,
            days_problem: None,
            rules: BTreeMap::new(),
            file_problem: None,
        }
    }

    fn broken(problem: String) -> Settings {
        Settings {
            file_problem: Some(problem),
            ..Settings::defaults()
        }
    }

    /// Reads settings from the text of a config file.
    #[must_use]
    pub fn parse(text: &str) -> Settings {
        if text.trim().is_empty() {
            return Settings::defaults();
        }
        let raw: RawConfig = match toml::from_str(text) {
            Ok(raw) => raw,
            Err(e) => {
                return Settings::broken(format!(
                    "The settings file cannot be read: {}",
                    e.message()
                ));
            }
        };
        if raw.version != CONFIG_VERSION {
            return Settings::broken(format!(
                "The settings file is version {}, but this LeanWin understands version {CONFIG_VERSION}.",
                raw.version
            ));
        }
        let (quarantine_days, days_problem) = match raw.quarantine_days {
            None => (DEFAULT_QUARANTINE_DAYS, None),
            Some(days) if QUARANTINE_DAYS.contains(&days) => (days, None),
            Some(days) => (
                DEFAULT_QUARANTINE_DAYS,
                Some(format!(
                    "quarantine_days = {days} is not between {} and {} days; {DEFAULT_QUARANTINE_DAYS} is used instead.",
                    QUARANTINE_DAYS.start(),
                    QUARANTINE_DAYS.end()
                )),
            ),
        };
        let rules = raw
            .rules
            .into_iter()
            .map(|(id, rule)| {
                let mode = match rule.mode.as_deref() {
                    None => Ok(None),
                    Some(text) => Mode::parse(text)
                        .map(Some)
                        .ok_or_else(|| format!("`{text}` is not a mode; use off, ask or auto.")),
                };
                (
                    id,
                    Choice {
                        mode,
                        auto_threshold_mb: rule.auto_threshold_mb,
                    },
                )
            })
            .collect();
        Settings {
            quarantine_days,
            days_problem,
            rules,
            file_problem: None,
        }
    }

    /// Reads the file at `path`. A missing file is not a problem; one that exists but cannot be
    /// read fails closed.
    #[must_use]
    pub fn load(path: &Path) -> Settings {
        match fs::read_to_string(path) {
            Ok(text) => Settings::parse(&text),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Settings::defaults(),
            Err(e) => Settings::broken(format!("The settings file cannot be opened: {e}.")),
        }
    }

    /// How many days the undo store keeps things.
    #[must_use]
    pub fn quarantine_days(&self) -> u32 {
        self.quarantine_days
    }

    /// Set when the whole file could not be used (every rule is then Off).
    #[must_use]
    pub fn file_problem(&self) -> Option<&str> {
        self.file_problem.as_deref()
    }

    /// The mode `rule` runs in. Never stronger than the catalog allows (S9).
    #[must_use]
    pub fn effective(&self, rule: &Rule) -> Effective {
        let off = |problem: Option<String>| Effective {
            mode: Mode::Off,
            problem,
        };
        if let Some(problem) = &self.file_problem {
            return off(Some(problem.clone()));
        }
        if !rule.enabled {
            return off(None);
        }
        let chosen = match self.rules.get(rule.id.as_str()).map(|c| &c.mode) {
            None | Some(Ok(None)) => rule.default_mode,
            Some(Ok(Some(mode))) => *mode,
            Some(Err(problem)) => {
                return off(Some(format!("{}: {problem}", rule.name)));
            }
        };
        let auto_allowed = rule.tier.may_be_auto() && rule.max_mode == Mode::Auto;
        if !chosen.within(rule.max_mode) || (chosen == Mode::Auto && !auto_allowed) {
            return off(Some(format!(
                "{} can be {} at most, but the settings say {}; it stays off until that is fixed.",
                rule.name,
                rule.max_mode.as_str(),
                chosen.as_str()
            )));
        }
        Effective {
            mode: chosen,
            problem: None,
        }
    }

    /// For Auto mode: clean only when the rule's total is above this many MiB.
    #[must_use]
    pub fn auto_threshold_mb(&self, rule: &Rule) -> Option<u64> {
        self.rules
            .get(rule.id.as_str())
            .and_then(|c| c.auto_threshold_mb)
            .or(rule.auto_threshold_mb)
    }

    /// Everything wrong with the settings against `catalog`, in plain words (for `doctor`).
    #[must_use]
    pub fn problems(&self, catalog: &Catalog) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(problem) = &self.file_problem {
            out.push(problem.clone());
            return out;
        }
        out.extend(self.days_problem.clone());
        for id in self.rules.keys() {
            if !catalog.rules().iter().any(|r| r.id.as_str() == id) {
                out.push(format!(
                    "The settings mention a rule `{id}` that does not exist."
                ));
            }
        }
        for rule in catalog.rules() {
            out.extend(self.effective(rule).problem);
        }
        out
    }
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
