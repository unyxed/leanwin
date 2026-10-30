//! What the engine needs to know about this PC and its user, asked from Windows.
//!
//! Why it exists: catalog roots mean "this folder of the target user" and the protected list
//! must be built from the real layout, so both come from Known Folders (SAFETY section 6), never
//! from environment variables. Any answer Windows cannot give is an error: the engine then
//! refuses to scan or act (S7).

use std::fmt;

use lw_catalog::Tokens;
use lw_config::Settings;
use lw_safety::{
    CanonError, CanonicalPath, ExtraProtected, ProtectedList, SystemLayout, canonicalize,
    detect_user_data_folders,
};
use lw_win::WinError;
use lw_win::known::{KnownFolder, known_folder};

/// Why the environment could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnvError {
    /// Windows could not name a folder.
    Windows(WinError),
    /// A folder Windows named is not an acceptable path.
    Path(CanonError),
}

impl fmt::Display for EnvError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EnvError::Windows(e) => write!(f, "Windows could not say where a folder is ({e})"),
            EnvError::Path(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for EnvError {}

impl From<WinError> for EnvError {
    fn from(e: WinError) -> Self {
        EnvError::Windows(e)
    }
}

impl From<CanonError> for EnvError {
    fn from(e: CanonError) -> Self {
        EnvError::Path(e)
    }
}

/// The folders of the target user and the protected list built around them.
#[derive(Debug, Clone)]
pub struct Environment {
    /// Folder for each catalog token.
    pub tokens: Tokens,
    /// The compiled protected list for this PC.
    pub protected: ProtectedList,
    /// What the protected list was built from, kept so it can be rebuilt with LeanWin's own
    /// folders (journals, undo store) once the caller knows them.
    pub layout: SystemLayout,
    /// The user's own data folders (S13).
    pub user_data_folders: Vec<CanonicalPath>,
    /// The user's local app-data folder; LeanWin keeps its journals under it.
    pub local_app_data: String,
    /// The user's settings (rule modes, keep time); a damaged file turns every rule off.
    pub settings: Settings,
}

impl Environment {
    /// Reads the real folders of the user running the program.
    pub fn detect() -> Result<Environment, EnvError> {
        let folder = |f: KnownFolder| -> Result<String, EnvError> { Ok(known_folder(f)?) };
        let windows = folder(KnownFolder::Windows)?;
        let drive = windows.get(..2).unwrap_or("C:").to_string();
        let tokens = Tokens::new()
            .with("LOCALAPPDATA", &folder(KnownFolder::LocalAppData)?)
            .with("APPDATA", &folder(KnownFolder::RoamingAppData)?)
            .with("LOCALLOW", &folder(KnownFolder::LocalAppDataLow)?)
            .with("USERPROFILE", &folder(KnownFolder::Profile)?)
            .with("PROGRAMDATA", &folder(KnownFolder::ProgramData)?)
            .with("SYSTEMROOT", &windows)
            .with("SYSTEMDRIVE", &drive);
        // The user's own data folders are protected from every rule (S13); LeanWin's own
        // folders are added by the Executor, which owns them.
        let user_data_folders = detect_user_data_folders()?;
        let extra = ExtraProtected {
            user_data_folders: user_data_folders.clone(),
            ..ExtraProtected::default()
        };
        let layout = SystemLayout::detect()?;
        let protected = ProtectedList::new(&layout, &extra)?;
        // Prove the profile root resolves, so a half-working Windows fails here and not later.
        canonicalize(&folder(KnownFolder::Profile)?)?;
        let config = std::path::Path::new(&folder(KnownFolder::RoamingAppData)?)
            .join("LeanWin")
            .join("config.toml");
        Ok(Environment {
            tokens,
            protected,
            layout,
            user_data_folders,
            local_app_data: folder(KnownFolder::LocalAppData)?,
            settings: Settings::load(&config),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_pc_gives_a_complete_environment() {
        let env = Environment::detect().unwrap();
        let local = env.tokens.expand("%LOCALAPPDATA%\\Temp").unwrap();
        assert!(
            local.to_lowercase().ends_with("\\appdata\\local\\temp"),
            "{local}"
        );
        assert_eq!(env.tokens.expand("%SYSTEMDRIVE%\\x").unwrap().len(), 4);
        assert!(!env.protected.is_empty());
    }

    #[test]
    fn errors_read_as_words() {
        let from_path: EnvError = CanonError::Unresolvable.into();
        assert_ne!(from_path.to_string(), "");
    }
}
