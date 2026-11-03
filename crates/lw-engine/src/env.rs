//! What the engine needs to know about this PC and its user, asked from Windows.
//!
//! Why it exists: catalog roots mean "this folder of the target user" and the protected list
//! must be built from the real layout, so both come from Known Folders (SAFETY section 6), never
//! from environment variables. Any answer Windows cannot give is an error: the engine then
//! refuses to scan or act (S7).

use std::fmt;
use std::path::PathBuf;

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
    /// Where the settings file lives (or would live).
    pub config_path: PathBuf,
    /// The folders the user asked to protect, resolved. They are part of `protected`.
    pub exclusions: Vec<CanonicalPath>,
    /// Exclusions that could not be resolved (the drive is not connected, say) and so protect
    /// nothing right now; shown by `doctor` and the settings screen.
    pub exclusion_problems: Vec<String>,
}

/// Resolves the exclusions of `settings`. One that cannot be resolved is reported, not fatal: an
/// unplugged drive must not stop LeanWin from starting, and nothing on it can be reached anyway.
pub(crate) fn resolve_exclusions(settings: &Settings) -> (Vec<CanonicalPath>, Vec<String>) {
    let mut resolved = Vec::new();
    let mut problems = Vec::new();
    for text in settings.exclusions() {
        match canonicalize(text) {
            Ok(path) => resolved.push(path),
            Err(e) => problems.push(format!(
                "The protected folder {text} cannot be checked ({e})."
            )),
        }
    }
    (resolved, problems)
}

/// The protected list for this PC: the built-in entries plus the user's own folders, LeanWin's
/// own folders, and the exclusions. Used both for planning and for running, so an exclusion
/// added after a plan was made still stops that plan at the Guard.
pub(crate) fn build_protected(
    layout: &SystemLayout,
    user_data_folders: &[CanonicalPath],
    leanwin_roots: Vec<CanonicalPath>,
    exclusions: &[CanonicalPath],
) -> Result<ProtectedList, EnvError> {
    let extra = ExtraProtected {
        user_data_folders: user_data_folders.to_vec(),
        leanwin_roots,
        exclusions: exclusions.to_vec(),
    };
    Ok(ProtectedList::new(layout, &extra)?)
}

impl Environment {
    /// The same environment with other settings: the exclusions are resolved again and the
    /// protected list rebuilt, so a folder just excluded is protected from now on.
    pub fn with_settings(&self, settings: Settings) -> Result<Environment, EnvError> {
        let (exclusions, exclusion_problems) = resolve_exclusions(&settings);
        let protected = build_protected(
            &self.layout,
            &self.user_data_folders,
            Vec::new(),
            &exclusions,
        )?;
        Ok(Environment {
            protected,
            settings,
            exclusions,
            exclusion_problems,
            ..self.clone()
        })
    }

    /// The environment of a *verified hand-off's* user, as seen by the administrator copy: the
    /// user's folders come from the hand-off, the machine's from `machine`. Nothing is read from
    /// the elevated process's own profile, which may belong to a different account. The user's
    /// data folders are taken at their standard places inside the profile (a redirected one is
    /// not followed); administrator rules never reach the profile anyway, so this is only an
    /// extra protection.
    pub fn for_target(
        target: &crate::handoff::TargetUser,
        machine: &crate::machine::Machine,
        settings: Settings,
    ) -> Result<Environment, EnvError> {
        // The hand-off check guarantees both folders; if one is missing anyway, fail closed.
        let missing = || {
            EnvError::Windows(WinError {
                api: "hand-off",
                // ERROR_INVALID_PARAMETER
                hresult: 0x8007_0057_u32.cast_signed(),
            })
        };
        let local = target.local_app_data().ok_or_else(missing)?;
        let roaming = target
            .folders
            .get(crate::handoff::ROAMING_APP_DATA_FOLDER)
            .ok_or_else(missing)?;
        let profile = target.profile.trim_end_matches('\\');
        let tokens = machine
            .tokens()
            .with("LOCALAPPDATA", local)
            .with("APPDATA", roaming)
            .with("LOCALLOW", &format!(r"{profile}\AppData\LocalLow"))
            .with("USERPROFILE", profile);
        let user_data_folders: Vec<CanonicalPath> = [
            "Documents",
            "Desktop",
            "Pictures",
            "Videos",
            "Music",
            "Downloads",
            "Saved Games",
            "OneDrive",
        ]
        .iter()
        .filter_map(|name| canonicalize(&format!(r"{profile}\{name}")).ok())
        .collect();
        let (exclusions, exclusion_problems) = resolve_exclusions(&settings);
        let protected =
            build_protected(&machine.layout, &user_data_folders, Vec::new(), &exclusions)?;
        Ok(Environment {
            tokens,
            protected,
            layout: machine.layout.clone(),
            user_data_folders,
            local_app_data: local.to_string(),
            config_path: PathBuf::from(roaming).join("LeanWin").join("config.toml"),
            settings,
            exclusions,
            exclusion_problems,
        })
    }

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
        let layout = SystemLayout::detect()?;
        // Prove the profile root resolves, so a half-working Windows fails here and not later.
        canonicalize(&folder(KnownFolder::Profile)?)?;
        let config_path = PathBuf::from(&folder(KnownFolder::RoamingAppData)?)
            .join("LeanWin")
            .join("config.toml");
        let settings = Settings::load(&config_path);
        let (exclusions, exclusion_problems) = resolve_exclusions(&settings);
        let protected = build_protected(&layout, &user_data_folders, Vec::new(), &exclusions)?;
        Ok(Environment {
            tokens,
            protected,
            layout,
            user_data_folders,
            local_app_data: folder(KnownFolder::LocalAppData)?,
            settings,
            config_path,
            exclusions,
            exclusion_problems,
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
