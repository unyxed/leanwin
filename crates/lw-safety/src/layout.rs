//! The real folder layout of this PC, as the protected list needs it.
//!
//! Why it exists: the protected list is only as good as the folders it is built from. Windows
//! says where the system folders and the user's (possibly moved) data folders are; this module
//! asks, resolves each answer to a [`CanonicalPath`], and fails closed (S7) if Windows cannot
//! answer: the caller must then refuse to act, never fall back to a guess.

use lw_win::WinError;
use lw_win::known::{KnownFolder, known_folder};

use crate::canonical::{CanonError, CanonicalPath, canonicalize};
use crate::protected::SystemLayout;

impl SystemLayout {
    /// Asks Windows for the system folders of this PC.
    pub fn detect() -> Result<SystemLayout, CanonError> {
        let resolve =
            |folder| -> Result<CanonicalPath, CanonError> { canonicalize(&known_folder(folder)?) };
        let mut program_files = vec![
            resolve(KnownFolder::ProgramFiles)?,
            resolve(KnownFolder::ProgramFilesX86)?,
        ];
        program_files.dedup();
        Ok(SystemLayout {
            system_root: resolve(KnownFolder::Windows)?,
            program_files,
            program_data: resolve(KnownFolder::ProgramData)?,
            users_root: resolve(KnownFolder::UserProfiles)?,
        })
    }
}

/// The current user's data folders (Documents, Desktop, Pictures, Videos, Music, Downloads,
/// Saved Games, OneDrive), wherever Windows keeps them. A folder this PC does not have is simply
/// left out; any other failure is an error.
pub fn detect_user_data_folders() -> Result<Vec<CanonicalPath>, CanonError> {
    let mut found = Vec::new();
    for folder in KnownFolder::USER_DATA {
        if let Some(path) = keep_or_fail(known_folder(folder))? {
            found.push(canonicalize(&path)?);
        }
    }
    Ok(found)
}

/// "Not there" is fine (no OneDrive); anything else Windows says is a failure (S7).
fn keep_or_fail(answer: Result<String, WinError>) -> Result<Option<String>, CanonError> {
    match answer {
        Ok(path) => Ok(Some(path)),
        Err(e) if e.is_not_found() => Ok(None),
        Err(e) => Err(CanonError::Os(e)),
    }
}

#[cfg(test)]
#[path = "layout_tests.rs"]
mod tests;
