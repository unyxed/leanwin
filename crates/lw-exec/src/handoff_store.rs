//! Writing and reading the hand-off file between the normal LeanWin and the administrator copy.
//!
//! Why it exists: the forbidden-API scan (S3) lets only this crate write or remove files, and the
//! elevated copy has to receive its plan somehow (SAFETY section 6). This is deliberately not a
//! general writer: it only makes files called `handoff-<id>.json`, with a plain id, never more
//! than 64 KiB, never over an existing file, and only where the build's confinement allows (S16).
//! Reading consumes the file: it is read and then removed, so a plan can be used only once, and
//! only files with the hand-off name are ever read or removed. The content is untrusted; the
//! engine validates it (`lw_engine::handoff`).

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use lw_safety::{Confinement, canonicalize};

/// The most a hand-off file may hold.
pub const MAX_HANDOFF_BYTES: usize = 64 * 1024;
/// Longest id accepted.
const MAX_ID: usize = 64;
/// Start of every hand-off file name.
const PREFIX: &str = "handoff-";
/// End of every hand-off file name.
const SUFFIX: &str = ".json";

/// Why a hand-off file could not be written or read. Nothing was changed, except that an I/O
/// error on the final removal leaves the file in place.
#[derive(Debug)]
pub enum HandoffStoreError {
    /// The id is not a plain id (letters, digits, dashes; up to 64).
    BadId,
    /// The path is not a hand-off file.
    NotAHandoffFile,
    /// The text is larger than [`MAX_HANDOFF_BYTES`].
    TooBig,
    /// This build may not touch that place (S16), or the path could not be resolved (S7).
    Refused(String),
    /// Windows refused the operation.
    Io(io::Error),
}

impl fmt::Display for HandoffStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadId => f.write_str("The hand-off name is not valid."),
            Self::NotAHandoffFile => f.write_str("That is not a hand-off file."),
            Self::TooBig => f.write_str("The hand-off is unexpectedly large."),
            Self::Refused(why) => f.write_str(why),
            Self::Io(e) => write!(f, "Windows would not complete the hand-off: {e}."),
        }
    }
}

impl std::error::Error for HandoffStoreError {}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

pub(crate) fn is_handoff_name(name: &str) -> bool {
    name.strip_prefix(PREFIX)
        .and_then(|rest| rest.strip_suffix(SUFFIX))
        .is_some_and(valid_id)
}

fn check_confined(path: &Path, confinement: &Confinement) -> Result<(), HandoffStoreError> {
    let text = path
        .to_str()
        .ok_or_else(|| HandoffStoreError::Refused("The path is not valid text.".to_string()))?;
    let canonical = canonicalize(text)
        .map_err(|e| HandoffStoreError::Refused(format!("The path is not usable: {e}")))?;
    if confinement.permits(&canonical) {
        Ok(())
    } else {
        Err(HandoffStoreError::Refused(
            "This is a development build, which never changes real files.".to_string(),
        ))
    }
}

/// Writes `text` as `handoff-<id>.json` inside `dir` (created if needed) and returns its path.
pub fn write_handoff(
    dir: &Path,
    id: &str,
    text: &str,
    confinement: &Confinement,
) -> Result<PathBuf, HandoffStoreError> {
    if !valid_id(id) {
        return Err(HandoffStoreError::BadId);
    }
    if text.len() > MAX_HANDOFF_BYTES {
        return Err(HandoffStoreError::TooBig);
    }
    let path = dir.join(format!("{PREFIX}{id}{SUFFIX}"));
    check_confined(&path, confinement)?;
    fs::create_dir_all(dir).map_err(HandoffStoreError::Io)?;
    // `create_new` fails if the name exists, so a hand-off is never replaced.
    let mut file = File::create_new(&path).map_err(HandoffStoreError::Io)?;
    let written = file
        .write_all(text.as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    if let Err(e) = written {
        let _ = fs::remove_file(&path);
        return Err(HandoffStoreError::Io(e));
    }
    Ok(path)
}

/// Removes a hand-off file that was written but not used (the user declined the consent prompt).
/// Only a file with the hand-off name, only where this build may touch. A file that is already
/// gone is fine.
pub fn discard_handoff(path: &Path, confinement: &Confinement) -> Result<(), HandoffStoreError> {
    let is_handoff = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(is_handoff_name);
    if !is_handoff {
        return Err(HandoffStoreError::NotAHandoffFile);
    }
    check_confined(path, confinement)?;
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(HandoffStoreError::Io(e)),
        _ => Ok(()),
    }
}

/// Reads a hand-off file and removes it, so it can be used once. A file that is too large, or
/// that cannot be removed after reading, is an error and nothing is returned.
pub fn consume_handoff(
    path: &Path,
    confinement: &Confinement,
) -> Result<String, HandoffStoreError> {
    let is_handoff = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(is_handoff_name);
    if !is_handoff {
        return Err(HandoffStoreError::NotAHandoffFile);
    }
    check_confined(path, confinement)?;
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(HandoffStoreError::Io)?
        .take(u64::try_from(MAX_HANDOFF_BYTES).unwrap_or(0) + 1)
        .read_to_end(&mut bytes)
        .map_err(HandoffStoreError::Io)?;
    if bytes.len() > MAX_HANDOFF_BYTES {
        return Err(HandoffStoreError::TooBig);
    }
    let text = String::from_utf8(bytes).map_err(|_| {
        HandoffStoreError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            "the hand-off is not text",
        ))
    })?;
    fs::remove_file(path).map_err(HandoffStoreError::Io)?;
    Ok(text)
}
