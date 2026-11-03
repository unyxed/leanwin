//! Where Windows says the well-known folders are, and who is running the program.
//!
//! Why it exists: the protected list must be built from the real locations on this PC, not from
//! guesses like `C:\Windows`. Known Folders (`SHGetKnownFolderPath`) also cover folders the user
//! moved, such as Documents on another drive (docs/SAFETY.md section 3). Everything here is
//! read-only.

use std::ffi::c_void;

use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::WindowsProgramming::GetUserNameW;
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_LocalAppData,
    FOLDERID_LocalAppDataLow, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Profile,
    FOLDERID_ProgramData, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86, FOLDERID_RoamingAppData,
    FOLDERID_SavedGames, FOLDERID_SkyDrive, FOLDERID_System, FOLDERID_UserProfiles,
    FOLDERID_Videos, FOLDERID_Windows, KNOWN_FOLDER_FLAG, SHGetKnownFolderPath,
};
use windows::core::{GUID, PWSTR};

use crate::error::WinError;

/// The folders the protected list cares about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnownFolder {
    /// `C:\Windows`.
    Windows,
    /// `C:\Windows\System32`, where Windows' own tools live.
    System,
    /// `C:\Program Files`.
    ProgramFiles,
    /// `C:\Program Files (x86)`.
    ProgramFilesX86,
    /// `C:\ProgramData`.
    ProgramData,
    /// `C:\Users`, the folder that holds profiles.
    UserProfiles,
    /// Documents of the current user (possibly moved to another drive).
    Documents,
    /// Desktop of the current user.
    Desktop,
    /// Pictures of the current user.
    Pictures,
    /// Videos of the current user.
    Videos,
    /// Music of the current user.
    Music,
    /// Downloads of the current user.
    Downloads,
    /// Saved Games of the current user.
    SavedGames,
    /// The OneDrive folder of the current user.
    OneDrive,
    /// The profile folder of the current user, such as `C:\Users\name`.
    Profile,
    /// `AppData\Local` of the current user.
    LocalAppData,
    /// `AppData\Roaming` of the current user.
    RoamingAppData,
    /// `AppData\LocalLow` of the current user.
    LocalAppDataLow,
}

impl KnownFolder {
    /// The user-data folders (SAFETY S13).
    pub const USER_DATA: [KnownFolder; 8] = [
        KnownFolder::Documents,
        KnownFolder::Desktop,
        KnownFolder::Pictures,
        KnownFolder::Videos,
        KnownFolder::Music,
        KnownFolder::Downloads,
        KnownFolder::SavedGames,
        KnownFolder::OneDrive,
    ];

    fn id(self) -> GUID {
        match self {
            KnownFolder::Windows => FOLDERID_Windows,
            KnownFolder::System => FOLDERID_System,
            KnownFolder::ProgramFiles => FOLDERID_ProgramFiles,
            KnownFolder::ProgramFilesX86 => FOLDERID_ProgramFilesX86,
            KnownFolder::ProgramData => FOLDERID_ProgramData,
            KnownFolder::UserProfiles => FOLDERID_UserProfiles,
            KnownFolder::Documents => FOLDERID_Documents,
            KnownFolder::Desktop => FOLDERID_Desktop,
            KnownFolder::Pictures => FOLDERID_Pictures,
            KnownFolder::Videos => FOLDERID_Videos,
            KnownFolder::Music => FOLDERID_Music,
            KnownFolder::Downloads => FOLDERID_Downloads,
            KnownFolder::SavedGames => FOLDERID_SavedGames,
            KnownFolder::OneDrive => FOLDERID_SkyDrive,
            KnownFolder::Profile => FOLDERID_Profile,
            KnownFolder::LocalAppData => FOLDERID_LocalAppData,
            KnownFolder::RoamingAppData => FOLDERID_RoamingAppData,
            KnownFolder::LocalAppDataLow => FOLDERID_LocalAppDataLow,
        }
    }
}

/// The path of a Known Folder for the current user. A folder this PC does not have (no OneDrive,
/// say) is an error whose [`WinError::is_not_found`] is true.
pub fn known_folder(folder: KnownFolder) -> Result<String, WinError> {
    let id = folder.id();
    // SAFETY: `id` outlives the call and the flags/token arguments are the documented "current
    // user, default" values. On success Windows returns a NUL-terminated string that this
    // function frees with `CoTaskMemFree` exactly once, after copying it.
    unsafe {
        let pwstr = SHGetKnownFolderPath(&raw const id, KNOWN_FOLDER_FLAG(0), None)
            .map_err(|e| WinError::from_windows("SHGetKnownFolderPath", &e))?;
        let text = pwstr_to_string(pwstr);
        CoTaskMemFree(Some(pwstr.0.cast::<c_void>().cast_const()));
        Ok(text)
    }
}

/// Copies a NUL-terminated wide string.
///
/// # Safety
/// `pwstr` must point to a valid NUL-terminated UTF-16 string.
unsafe fn pwstr_to_string(pwstr: PWSTR) -> String {
    // SAFETY: guaranteed by the caller.
    let wide = unsafe { pwstr.as_wide() };
    String::from_utf16_lossy(wide)
}

/// The name of the account that runs this program, as Windows reports it (not an environment
/// variable, which any parent process could set to anything).
pub fn current_user_name() -> Result<String, WinError> {
    let mut buffer = [0u16; 257]; // UNLEN + 1
    let mut len = u32::try_from(buffer.len()).unwrap_or(257);
    // SAFETY: the buffer is writable for `len` UTF-16 units and `len` is its exact size.
    unsafe { GetUserNameW(Some(PWSTR(buffer.as_mut_ptr())), &raw mut len) }
        .map_err(|e| WinError::from_windows("GetUserNameW", &e))?;
    // `len` counts the terminating NUL.
    let used = usize::try_from(len).unwrap_or(0).saturating_sub(1);
    Ok(String::from_utf16_lossy(&buffer[..used.min(buffer.len())]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_windows_folder_matches_the_environment_of_this_machine() {
        let from_api = known_folder(KnownFolder::Windows).unwrap();
        let from_env = std::env::var("SystemRoot").unwrap();
        assert!(
            from_api.eq_ignore_ascii_case(&from_env),
            "{from_api} vs {from_env}"
        );
    }

    #[test]
    fn the_system_folder_is_system32_inside_the_windows_folder() {
        let system = known_folder(KnownFolder::System).unwrap();
        let windows = known_folder(KnownFolder::Windows).unwrap();
        assert!(
            system.eq_ignore_ascii_case(&format!("{windows}\\System32")),
            "{system} vs {windows}"
        );
    }

    #[test]
    fn the_standard_system_folders_exist_and_are_absolute() {
        for folder in [
            KnownFolder::Windows,
            KnownFolder::ProgramFiles,
            KnownFolder::ProgramFilesX86,
            KnownFolder::ProgramData,
            KnownFolder::UserProfiles,
        ] {
            let path = known_folder(folder).unwrap();
            assert!(
                path.len() > 3 && path.as_bytes()[1] == b':',
                "{folder:?}: {path}"
            );
            assert!(std::path::Path::new(&path).is_dir(), "{folder:?}: {path}");
        }
    }

    #[test]
    fn the_profile_folders_exist_and_nest_the_way_windows_lays_them_out() {
        let profile = known_folder(KnownFolder::Profile).unwrap();
        for (folder, tail) in [
            (KnownFolder::LocalAppData, "\\AppData\\Local"),
            (KnownFolder::RoamingAppData, "\\AppData\\Roaming"),
            (KnownFolder::LocalAppDataLow, "\\AppData\\LocalLow"),
        ] {
            let path = known_folder(folder).unwrap();
            assert!(std::path::Path::new(&path).is_dir(), "{folder:?}: {path}");
            assert!(
                path.to_lowercase().starts_with(&profile.to_lowercase()),
                "{folder:?}: {path} is not below {profile}"
            );
            assert!(
                path.to_lowercase().ends_with(&tail.to_lowercase()),
                "{path}"
            );
        }
    }

    #[test]
    fn user_data_folders_resolve_or_report_not_found() {
        for folder in KnownFolder::USER_DATA {
            match known_folder(folder) {
                Ok(path) => assert!(path.contains(':'), "{folder:?}: {path}"),
                Err(e) => assert!(e.is_not_found(), "{folder:?}: {e}"),
            }
        }
    }

    #[test]
    fn the_current_user_name_is_not_empty_and_agrees_with_the_environment() {
        let name = current_user_name().unwrap();
        assert_ne!(name, "");
        assert!(name.eq_ignore_ascii_case(&std::env::var("USERNAME").unwrap()));
    }
}
