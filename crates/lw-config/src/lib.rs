//! User configuration: the mode of each rule and how long the undo store keeps things.
//!
//! Why it exists: the owner's choices (which rules are off, which may run on their own) must
//! survive upgrades and must never be loosened by accident. The file is `config.toml`, versioned.
//! A missing file means the catalog's defaults. A file that cannot be understood fails **closed**
//! (S7): LeanWin still starts, but every rule is Off and `doctor` says why, because falling back
//! to defaults could clean something the owner had switched off. An impossible choice for one
//! rule (Auto on a rule that may only ask, S9) turns just that rule Off and is reported.
//!
//! Changing settings is pure here: `with_*` return a new [`Settings`] (or a refusal) and
//! [`Settings::to_toml`] gives the file text. Writing the text to disk belongs to `lw-exec`
//! (S3). Nothing can be written while the file on disk is damaged, because saving would replace
//! the owner's choices with defaults and could switch rules back on (S7).

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::Path;

use lw_catalog::{Catalog, Kind, Rule};
use lw_core::Mode;
use serde::{Deserialize, Serialize};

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
    exclusions: Vec<String>,
    #[serde(default)]
    remembered: Vec<String>,
    #[serde(default)]
    rules: BTreeMap<String, RawRule>,
}

/// The file as written back by [`Settings::to_toml`].
#[derive(Serialize)]
struct OutConfig<'a> {
    version: u32,
    quarantine_days: u32,
    exclusions: &'a [String],
    remembered: &'a [String],
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    rules: BTreeMap<&'a str, OutRule>,
}

#[derive(Serialize)]
struct OutRule {
    #[serde(skip_serializing_if = "Option::is_none")]
    mode: Option<&'static str>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    accept_unverified: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    auto_threshold_mb: Option<u64>,
}

/// Why a change to the settings was refused. Nothing was changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeError {
    /// The settings file on disk is damaged or has a choice that cannot be written back; saving
    /// now could switch off the owner's protections. Carries the reason.
    Blocked(String),
    /// The rule is shipped switched off, so no mode can be chosen for it.
    RuleDisabled(String),
    /// The rule may not run in that mode (invariant S9).
    ModeNotAllowed {
        /// Name of the rule.
        rule: String,
        /// The most it may do.
        max: Mode,
    },
    /// The keep time is not between 1 and 90 days.
    DaysOutOfRange,
    /// The folder cannot be an exclusion; carries why.
    BadExclusion(String),
    /// The rule cannot be switched on this way: it is not an unverified Windows storage cleanup
    /// that may act at all.
    OptInNotAvailable(String),
}

impl fmt::Display for ChangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ChangeError::Blocked(why) => write!(
                f,
                "Your settings file has a problem, so nothing was saved: {why} Fix or remove the file first."
            ),
            ChangeError::RuleDisabled(name) => {
                write!(f, "{name} is switched off in this version of LeanWin.")
            }
            ChangeError::ModeNotAllowed { rule, max } => {
                write!(f, "{rule} can be {} at most.", max.as_str())
            }
            ChangeError::DaysOutOfRange => write!(
                f,
                "The undo time must be between {} and {} days.",
                QUARANTINE_DAYS.start(),
                QUARANTINE_DAYS.end()
            ),
            ChangeError::BadExclusion(why) => write!(f, "That folder cannot be added: {why}"),
            ChangeError::OptInNotAvailable(name) => write!(
                f,
                "{name} cannot be switched on this way; it is either already verified, or it only reports and never acts."
            ),
        }
    }
}

impl std::error::Error for ChangeError {}

/// The modes `rule` may be set to, weakest first (Off, Ask, and Auto when S9 allows it).
#[must_use]
pub fn allowed_modes(rule: &Rule) -> Vec<Mode> {
    if !rule.enabled {
        return vec![Mode::Off];
    }
    let auto_allowed = rule.tier.may_be_auto() && rule.max_mode == Mode::Auto;
    Mode::ALL
        .into_iter()
        .filter(|mode| mode.within(rule.max_mode) && (*mode != Mode::Auto || auto_allowed))
        .collect()
}

/// Whether `rule` is a Windows storage cleanup (or an administrator file rule) that ships off because it has not been verified on
/// a real PC, and that may act at all. Only such a rule can be switched on with the explicit
/// opt-in (decision D22); a report-only area (`max_mode = "off"`) never can.
#[must_use]
pub fn can_opt_in_unverified(rule: &Rule) -> bool {
    // An administrator file rule counts too (D23): the normal copy never runs it, only the
    // administrator copy does, and only after this same explicit opt-in.
    (matches!(rule.kind, Kind::System(_)) || (matches!(rule.kind, Kind::Paths) && rule.admin))
        && !rule.enabled
        && !rule.verified
        && rule.max_mode != Mode::Off
}

/// A folder the user wants protected, checked only for shape here (the engine resolves it on the
/// disk before it is added).
fn check_exclusion(path: &str) -> Result<(), ChangeError> {
    let bad = |why: &str| Err(ChangeError::BadExclusion(why.to_string()));
    let bytes = path.as_bytes();
    if path.trim().is_empty() {
        return bad("it is empty.");
    }
    if path.trim() != path || path.chars().any(char::is_control) {
        return bad("it has stray spaces or control characters.");
    }
    if !(bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && bytes[2] == b'\\')
    {
        return bad("it must be a full path on a local drive, like D:\\Games.");
    }
    if path[3..].contains([':', '*', '?', '<', '>', '|', '"']) {
        return bad("it has characters Windows does not allow in a path.");
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRule {
    mode: Option<String>,
    auto_threshold_mb: Option<u64>,
    #[serde(default)]
    accept_unverified: bool,
}

/// What the file says about one rule.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Choice {
    mode: Result<Option<Mode>, String>,
    auto_threshold_mb: Option<u64>,
    /// The owner's explicit "I understand this is not yet verified on a real PC" (D22).
    accept_unverified: bool,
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
    exclusions: Vec<String>,
    remembered: Vec<String>,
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
            exclusions: Vec::new(),
            remembered: Vec::new(),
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
                        accept_unverified: rule.accept_unverified,
                    },
                )
            })
            .collect();
        Settings {
            quarantine_days,
            days_problem,
            exclusions: raw.exclusions,
            remembered: raw.remembered,
            rules,
            file_problem: None,
        }
    }

    /// Why nothing can be saved right now, if that is so. Saving a damaged file's settings, or
    /// dropping a choice that could not be read, would quietly change what LeanWin may clean
    /// (S7), so it is refused until the file is fixed.
    #[must_use]
    pub fn save_blocker(&self) -> Option<String> {
        if let Some(problem) = &self.file_problem {
            return Some(problem.clone());
        }
        self.rules.iter().find_map(|(id, choice)| {
            choice
                .mode
                .as_ref()
                .err()
                .map(|why| format!("The choice for `{id}` cannot be read ({why})."))
        })
    }

    fn editable(&self) -> Result<Settings, ChangeError> {
        match self.save_blocker() {
            Some(why) => Err(ChangeError::Blocked(why)),
            None => Ok(self.clone()),
        }
    }

    /// Folders the user asked to protect (add-only; the built-in protected list cannot shrink).
    #[must_use]
    pub fn exclusions(&self) -> &[String] {
        &self.exclusions
    }

    /// These settings with `rule` set to `mode`. Refused when the mode is stronger than the
    /// catalog allows (S9) or the rule ships disabled.
    pub fn with_mode(&self, rule: &Rule, mode: Mode) -> Result<Settings, ChangeError> {
        let mut next = self.editable()?;
        if !rule.enabled {
            return Err(ChangeError::RuleDisabled(rule.name.clone()));
        }
        if !allowed_modes(rule).contains(&mode) {
            return Err(ChangeError::ModeNotAllowed {
                rule: rule.name.clone(),
                max: rule.max_mode,
            });
        }
        let threshold = next
            .rules
            .get(rule.id.as_str())
            .and_then(|c| c.auto_threshold_mb);
        next.rules.insert(
            rule.id.to_string(),
            Choice {
                mode: Ok(Some(mode)),
                auto_threshold_mb: threshold,
                accept_unverified: false,
            },
        );
        Ok(next)
    }

    /// These settings with the opt-in for an unverified Windows storage cleanup switched on or
    /// off. Switching it on makes the rule ask first (never Auto, S9); switching it off makes it
    /// Off again and forgets the flag. Refused for any other rule.
    pub fn with_unverified_optin(&self, rule: &Rule, on: bool) -> Result<Settings, ChangeError> {
        let mut next = self.editable()?;
        if !can_opt_in_unverified(rule) {
            return Err(ChangeError::OptInNotAvailable(rule.name.clone()));
        }
        let threshold = next
            .rules
            .get(rule.id.as_str())
            .and_then(|c| c.auto_threshold_mb);
        if on {
            next.rules.insert(
                rule.id.to_string(),
                Choice {
                    mode: Ok(Some(Mode::Ask)),
                    auto_threshold_mb: threshold,
                    accept_unverified: true,
                },
            );
        } else {
            next.rules.remove(rule.id.as_str());
        }
        Ok(next)
    }

    /// Whether the owner has opted in to `rule` (and it is a rule that can be opted in to).
    #[must_use]
    pub fn is_opted_in(&self, rule: &Rule) -> bool {
        can_opt_in_unverified(rule)
            && self
                .rules
                .get(rule.id.as_str())
                .is_some_and(|c| c.accept_unverified)
    }

    /// Cache-like folders the user verified and asked LeanWin to keep offering. They are still
    /// cleaned only through the found-folder path (files to the undo store, never Auto, S9/S10).
    #[must_use]
    pub fn remembered(&self) -> &[String] {
        &self.remembered
    }

    /// These settings with one more remembered folder (a repeat is ignored).
    pub fn with_remembered(&self, path: &str) -> Result<Settings, ChangeError> {
        let mut next = self.editable()?;
        check_exclusion(path)?;
        if !next.remembered.iter().any(|e| e.eq_ignore_ascii_case(path)) {
            next.remembered.push(path.to_string());
        }
        Ok(next)
    }

    /// These settings without a remembered folder.
    pub fn without_remembered(&self, path: &str) -> Result<Settings, ChangeError> {
        let mut next = self.editable()?;
        next.remembered.retain(|e| !e.eq_ignore_ascii_case(path));
        Ok(next)
    }

    /// These settings with a new keep time for the undo store.
    pub fn with_quarantine_days(&self, days: u32) -> Result<Settings, ChangeError> {
        let mut next = self.editable()?;
        if !QUARANTINE_DAYS.contains(&days) {
            return Err(ChangeError::DaysOutOfRange);
        }
        next.quarantine_days = days;
        next.days_problem = None;
        Ok(next)
    }

    /// These settings with one more protected folder (a repeat is ignored).
    pub fn with_exclusion(&self, path: &str) -> Result<Settings, ChangeError> {
        let mut next = self.editable()?;
        check_exclusion(path)?;
        if !next.exclusions.iter().any(|e| e.eq_ignore_ascii_case(path)) {
            next.exclusions.push(path.to_string());
        }
        Ok(next)
    }

    /// The text of the config file for these settings.
    pub fn to_toml(&self) -> Result<String, ChangeError> {
        if let Some(why) = self.save_blocker() {
            return Err(ChangeError::Blocked(why));
        }
        let rules = self
            .rules
            .iter()
            .filter_map(|(id, choice)| {
                let mode = choice.mode.as_ref().ok().copied().flatten();
                (mode.is_some() || choice.auto_threshold_mb.is_some() || choice.accept_unverified)
                    .then(|| {
                        (
                            id.as_str(),
                            OutRule {
                                mode: mode.map(Mode::as_str),
                                accept_unverified: choice.accept_unverified,
                                auto_threshold_mb: choice.auto_threshold_mb,
                            },
                        )
                    })
            })
            .collect();
        let out = OutConfig {
            version: CONFIG_VERSION,
            quarantine_days: self.quarantine_days,
            exclusions: &self.exclusions,
            remembered: &self.remembered,
            rules,
        };
        toml::to_string(&out).map_err(|e| ChangeError::Blocked(e.to_string()))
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
        // A rule shipped switched off stays off, unless it is an unverified storage cleanup and
        // the owner explicitly opted in (D22). A mode written in the file is not enough.
        if !rule.enabled && !self.is_opted_in(rule) {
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
            let asked = self
                .rules
                .get(rule.id.as_str())
                .is_some_and(|c| c.accept_unverified);
            if asked && !can_opt_in_unverified(rule) {
                out.push(format!(
                    "The settings try to switch on {} as an unverified cleanup, which is not possible for it; the setting is ignored.",
                    rule.name
                ));
            }
            out.extend(self.effective(rule).problem);
        }
        out
    }
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
