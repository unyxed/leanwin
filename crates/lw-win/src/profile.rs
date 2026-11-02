//! Who is running the program, and where Windows says a user's profile is (SAFETY section 6).
//!
//! Why it exists: when LeanWin relaunches as administrator, the elevated copy might run as a
//! different account than the user it is cleaning for, so `%LOCALAPPDATA%` and friends would point
//! at the wrong profile. The elevated copy therefore takes the target user's SID and folders from
//! the hand-off file and checks them against the profile list that Windows itself keeps. Both
//! lookups here are read-only.

use std::ffi::c_void;
use std::mem::size_of;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{PCWSTR, w};

use crate::error::WinError;

/// Longest SID string we accept (the real maximum is far shorter).
const MAX_SID_TEXT: usize = 100;

/// True for text shaped like a SID: `S-1-` followed by digits and dashes only. This is checked
/// before a SID is used as a registry key name, so a crafted value can never walk elsewhere.
#[must_use]
pub fn is_valid_sid(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("S-1-") else {
        return false;
    };
    text.len() <= MAX_SID_TEXT
        && !rest.is_empty()
        && rest
            .split('-')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

/// The SID, as text, of the account that runs this process.
pub fn current_user_sid() -> Result<String, WinError> {
    let mut token = HANDLE::default();
    // SAFETY: `GetCurrentProcess` returns a pseudo-handle that needs no closing, and `token` is a
    // valid out-pointer that receives a real handle on success.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) }
        .map_err(|e| WinError::from_windows("OpenProcessToken", &e))?;
    let result = sid_of_token(token);
    // SAFETY: `token` was opened above and is closed exactly once here.
    let _ = unsafe { CloseHandle(token) };
    result
}

fn sid_of_token(token: HANDLE) -> Result<String, WinError> {
    let mut needed = 0u32;
    // SAFETY: a size query: no buffer is passed, `needed` is a valid out-pointer.
    let _ = unsafe { GetTokenInformation(token, TokenUser, None, 0, &raw mut needed) };
    let words = (needed as usize).div_ceil(size_of::<u64>()).max(1);
    // Eight-byte aligned, so the TOKEN_USER structure inside is correctly aligned.
    let mut buffer = vec![0_u64; words];
    // SAFETY: the buffer is writable for `needed` bytes and the handle is live.
    unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast::<c_void>()),
            needed,
            &raw mut needed,
        )
    }
    .map_err(|e| WinError::from_windows("GetTokenInformation", &e))?;
    // SAFETY: on success the buffer starts with a TOKEN_USER whose Sid points into the same
    // buffer, which is alive and aligned.
    let sid = unsafe { (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    let mut text = windows::core::PWSTR::null();
    // SAFETY: `sid` is a valid SID inside `buffer`; `text` receives a string that is freed below.
    unsafe { ConvertSidToStringSidW(sid, &raw mut text) }
        .map_err(|e| WinError::from_windows("ConvertSidToStringSidW", &e))?;
    // SAFETY: on success `text` is a valid NUL-terminated wide string, copied here and then
    // freed exactly once with LocalFree.
    let copied = unsafe { text.to_string() };
    // SAFETY: allocated by ConvertSidToStringSidW, freed once.
    unsafe {
        let _ = LocalFree(Some(HLOCAL(text.0.cast::<c_void>())));
    }
    copied.map_err(|_| WinError {
        api: "ConvertSidToStringSidW",
        hresult: 0x8007_0057_u32.cast_signed(),
    })
}

/// The profile folder Windows lists for `sid` (`ProfileList`), or `None` when that SID has no
/// profile on this PC. The SID must pass [`is_valid_sid`]; anything else is an error.
pub fn profile_image_path(sid: &str) -> Result<Option<String>, WinError> {
    if !is_valid_sid(sid) {
        return Err(WinError {
            api: "profile_image_path",
            hresult: 0x8007_0057_u32.cast_signed(), // E_INVALIDARG
        });
    }
    let key = format!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\ProfileList\\{sid}");
    let key16: Vec<u16> = key.encode_utf16().chain(std::iter::once(0)).collect();
    let mut size = 0u32;
    // SAFETY: the key name is NUL-terminated and outlives the call; this is a size query.
    let rc = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key16.as_ptr()),
            w!("ProfileImagePath"),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
            None,
            None,
            Some(&raw mut size),
        )
    };
    // ERROR_FILE_NOT_FOUND (2) and ERROR_PATH_NOT_FOUND (3): no such profile.
    if rc.0 == 2 || rc.0 == 3 {
        return Ok(None);
    }
    if rc.0 != 0 {
        return Err(WinError {
            api: "RegGetValueW",
            hresult: (0x8007_0000_u32 | (rc.0 & 0xFFFF)).cast_signed(),
        });
    }
    let units = (size as usize).div_ceil(2).max(1);
    let mut buffer = vec![0_u16; units];
    // SAFETY: `buffer` is writable for `size` bytes (rounded up) and the names are as above.
    let rc = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key16.as_ptr()),
            w!("ProfileImagePath"),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
            None,
            Some(buffer.as_mut_ptr().cast::<c_void>()),
            Some(&raw mut size),
        )
    };
    if rc.0 != 0 {
        return Err(WinError {
            api: "RegGetValueW",
            hresult: (0x8007_0000_u32 | (rc.0 & 0xFFFF)).cast_signed(),
        });
    }
    let end = buffer.iter().position(|&u| u == 0).unwrap_or(buffer.len());
    Ok(Some(String::from_utf16_lossy(&buffer[..end])))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::known::{KnownFolder, known_folder};

    #[test]
    fn sid_shape_is_checked_strictly() {
        assert!(is_valid_sid("S-1-5-21-1004336348-1177238915-682003330-512"));
        assert!(is_valid_sid("S-1-5-18"));
        for bad in [
            "",
            "S-1-",
            "S-1-5-",
            "S-1--5",
            "s-1-5-18",
            "S-2-5-18",
            "S-1-5-18\\..\\..",
            "S-1-5-18 ",
            "S-1-5-1a",
            "S-1-5-18/x",
            "S-1-5-18\0",
            "../S-1-5-18",
        ] {
            assert!(!is_valid_sid(bad), "accepted {bad:?}");
        }
        assert!(!is_valid_sid(&format!("S-1-{}", "5-".repeat(60))));
    }

    #[test]
    fn this_process_has_a_valid_sid() {
        let sid = current_user_sid().unwrap();
        assert!(is_valid_sid(&sid), "{sid}");
    }

    #[test]
    fn the_profile_list_agrees_with_the_known_folders_for_this_user() {
        let sid = current_user_sid().unwrap();
        let listed = profile_image_path(&sid).unwrap().expect("a profile");
        let known = known_folder(KnownFolder::Profile).unwrap();
        assert!(listed.eq_ignore_ascii_case(&known), "{listed} vs {known}");
    }

    #[test]
    fn an_unknown_sid_has_no_profile_and_a_bad_one_is_an_error() {
        assert_eq!(profile_image_path("S-1-5-21-1-2-3-4").unwrap(), None);
        assert!(profile_image_path("S-1-5-18\\..").is_err());
        assert!(profile_image_path("").is_err());
    }
}
