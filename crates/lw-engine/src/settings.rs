//! Changing and saving the user's settings.
//!
//! Why it exists: the Settings screen and the Clean screen's mode key must change what LeanWin
//! may clean, and that change has to be safe. Every change is checked first (Auto only where
//! S9 allows it, a damaged file is never overwritten, S7), the text is checked by reading it
//! back, and only then is it handed to `lw-exec`, the one crate allowed to write (S3), which also
//! applies the development-build confinement (S16). A change that is refused or fails to save
//! leaves the environment exactly as it was.

use std::fmt;

use lw_catalog::Catalog;
use lw_config::{ChangeError, Settings};
use lw_core::Mode;
use lw_exec::config_store::{ConfigSaveError, save_config};
use lw_safety::{Confinement, canonicalize};

use crate::clean::build_confinement;
use crate::env::{EnvError, Environment};

/// Why a settings change was not made.
#[derive(Debug)]
pub enum SettingsError {
    /// The change itself is not allowed.
    Change(ChangeError),
    /// There is no rule with that id.
    UnknownRule(String),
    /// The folder could not be resolved on this PC.
    Folder(String),
    /// The file could not be written.
    Save(ConfigSaveError),
    /// The protected list could not be rebuilt.
    Environment(EnvError),
}

impl fmt::Display for SettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SettingsError::Change(e) => write!(f, "{e}"),
            SettingsError::UnknownRule(id) => write!(f, "There is no rule called `{id}`."),
            SettingsError::Folder(why) => write!(f, "That folder cannot be used: {why}"),
            SettingsError::Save(e) => write!(f, "{e}"),
            SettingsError::Environment(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SettingsError {}

impl From<ChangeError> for SettingsError {
    fn from(e: ChangeError) -> Self {
        SettingsError::Change(e)
    }
}

/// The settings with `rule_id` set to `mode`. Nothing is saved.
pub fn set_mode(
    catalog: &Catalog,
    env: &Environment,
    rule_id: &str,
    mode: Mode,
) -> Result<Settings, SettingsError> {
    let rule = catalog
        .rules()
        .iter()
        .find(|r| r.id.as_str() == rule_id)
        .ok_or_else(|| SettingsError::UnknownRule(rule_id.to_string()))?;
    Ok(env.settings.with_mode(rule, mode)?)
}

/// The settings with the opt-in for an unverified Windows storage cleanup switched on or off
/// (decision D22). Only the cleanups that may act can be opted in to. Nothing is saved.
pub fn set_unverified_optin(
    catalog: &Catalog,
    env: &Environment,
    rule_id: &str,
    on: bool,
) -> Result<Settings, SettingsError> {
    let rule = catalog
        .rules()
        .iter()
        .find(|r| r.id.as_str() == rule_id)
        .ok_or_else(|| SettingsError::UnknownRule(rule_id.to_string()))?;
    Ok(env.settings.with_unverified_optin(rule, on)?)
}

/// The settings with a new keep time for the undo store. Nothing is saved.
pub fn set_quarantine_days(env: &Environment, days: u32) -> Result<Settings, SettingsError> {
    Ok(env.settings.with_quarantine_days(days)?)
}

/// The settings with one more protected folder. The folder is resolved on this PC first and the
/// resolved form is what is stored. Nothing is saved.
pub fn add_exclusion(env: &Environment, path: &str) -> Result<Settings, SettingsError> {
    // The disk resolves links and short names so the stored folder is the real one (S5); the
    // settings then check the shape of what is stored, as they do for a hand-edited file.
    let resolved = canonicalize(path).map_err(|e| SettingsError::Folder(e.to_string()))?;
    Ok(env.settings.with_exclusion(&resolved.to_string())?)
}

/// The settings with a found folder remembered. The folder must be one the search lists right
/// now (so only a real, unprotected, rule-free cache-like folder can be remembered), and what is
/// stored is the search's own resolved path. Nothing is saved.
pub fn remember_found(
    catalog: &Catalog,
    env: &Environment,
    path: &str,
) -> Result<Settings, SettingsError> {
    let listed = crate::found::found_report(catalog, env, 0);
    let wanted = crate::found::normalized(path);
    let folder = listed
        .folders
        .iter()
        .find(|f| crate::found::normalized(&f.path) == wanted)
        .ok_or_else(|| {
            SettingsError::Folder("it is not a cache-like folder LeanWin found.".to_string())
        })?;
    Ok(env.settings.with_remembered(&folder.path)?)
}

/// The settings with a remembered folder forgotten. Nothing is saved.
pub fn forget_found(env: &Environment, path: &str) -> Result<Settings, SettingsError> {
    Ok(env.settings.without_remembered(path)?)
}

/// Saves `settings` and returns the environment that uses them. In a development build this is
/// always refused (S16); a release build writes the real settings file.
pub fn save(env: &Environment, settings: Settings) -> Result<Environment, SettingsError> {
    save_with(env, settings, &build_confinement())
}

/// Like [`save`], with the confinement supplied (tests point it at a test root).
pub fn save_with(
    env: &Environment,
    settings: Settings,
    confinement: &Confinement,
) -> Result<Environment, SettingsError> {
    let text = settings.to_toml()?;
    // What is written must read back as exactly these settings, or nothing is written.
    if Settings::parse(&text) != settings {
        return Err(SettingsError::Change(ChangeError::Blocked(
            "The settings could not be written in a form LeanWin reads back.".to_string(),
        )));
    }
    save_config(&env.config_path, &text, confinement).map_err(SettingsError::Save)?;
    env.with_settings(settings)
        .map_err(SettingsError::Environment)
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
