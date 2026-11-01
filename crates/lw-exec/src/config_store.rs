//! Saving LeanWin's own settings file.
//!
//! Why it exists: the forbidden-API scan (S3) lets only this crate write files, and the settings
//! screen must be able to remember a choice. This is deliberately not a general writer: it can
//! only create a file called `config.toml`, never more than 64 KiB, and only where the build's
//! confinement allows (S16, so a development build never rewrites the real settings). The new
//! text is written to a side file and renamed over the old one, so a crash leaves the old file
//! or the new one, never half of one. The caller (`lw-engine`) has already checked that the text
//! is a valid settings file and that the file on disk was not damaged (S7).

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

use lw_safety::{Confinement, canonicalize};

/// The most the settings file may hold. Real files are a few hundred bytes.
pub const MAX_CONFIG_BYTES: usize = 64 * 1024;
/// The only file name this module writes.
const CONFIG_NAME: &str = "config.toml";
/// Name of the side file the new text is written to first.
const SIDE_NAME: &str = "config.toml.new";

/// Why the settings could not be saved. The old file is untouched in every case.
#[derive(Debug)]
pub enum ConfigSaveError {
    /// The path is not a file called `config.toml`.
    NotTheConfigFile,
    /// The text is larger than [`MAX_CONFIG_BYTES`].
    TooBig,
    /// This build may not write there (S16), or the path could not be resolved (S7).
    Refused(String),
    /// Windows refused the write.
    Io(io::Error),
}

impl fmt::Display for ConfigSaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigSaveError::NotTheConfigFile => {
                write!(f, "Only the settings file can be saved here.")
            }
            ConfigSaveError::TooBig => write!(f, "The settings are unexpectedly large."),
            ConfigSaveError::Refused(why) => write!(f, "{why}"),
            ConfigSaveError::Io(e) => write!(f, "Windows would not save the settings: {e}."),
        }
    }
}

impl std::error::Error for ConfigSaveError {}

/// Writes `text` to the settings file at `path`.
pub fn save_config(
    path: &Path,
    text: &str,
    confinement: &Confinement,
) -> Result<(), ConfigSaveError> {
    let is_config = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case(CONFIG_NAME));
    if !is_config {
        return Err(ConfigSaveError::NotTheConfigFile);
    }
    if text.len() > MAX_CONFIG_BYTES {
        return Err(ConfigSaveError::TooBig);
    }
    let target = path.to_str().ok_or_else(|| {
        ConfigSaveError::Refused("The settings path is not valid text.".to_string())
    })?;
    let canonical = canonicalize(target)
        .map_err(|e| ConfigSaveError::Refused(format!("The settings path is not usable: {e}")))?;
    if !confinement.permits(&canonical) {
        return Err(ConfigSaveError::Refused(
            "This is a development build, which never changes real settings.".to_string(),
        ));
    }
    let folder = path.parent().ok_or(ConfigSaveError::NotTheConfigFile)?;
    fs::create_dir_all(folder).map_err(ConfigSaveError::Io)?;
    let side = folder.join(SIDE_NAME);
    let written = (|| {
        let mut file = File::create(&side)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&side, path)
    })();
    if let Err(e) = written {
        // Best effort: a stale side file is harmless, but there is no reason to leave it.
        let _ = fs::remove_file(&side);
        return Err(ConfigSaveError::Io(e));
    }
    Ok(())
}
