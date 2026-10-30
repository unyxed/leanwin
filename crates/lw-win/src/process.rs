//! Process-wide settings that do not touch files.
//!
//! Why it exists: the crash-recovery tests kill a child program the way a power cut would
//! (`abort()`). On a fresh Windows (Windows Sandbox, a clean CI machine) that raises the "has
//! stopped working" dialog and hangs the child until someone clicks it. The child asks Windows
//! not to show that dialog first, so the test behaves the same everywhere.

use std::mem::size_of;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Diagnostics::Debug::{
    SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode, THREAD_ERROR_MODE,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use crate::error::WinError;

/// True when this process runs with an elevated (administrator) token, as Windows reports it.
pub fn is_elevated() -> Result<bool, WinError> {
    let mut token = HANDLE::default();
    // SAFETY: `GetCurrentProcess` returns a pseudo-handle that needs no closing, and `token` is a
    // valid out-pointer that receives a real handle on success.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) }
        .map_err(|e| WinError::from_windows("OpenProcessToken", &e))?;
    let mut elevation = TOKEN_ELEVATION::default();
    let mut returned = 0u32;
    let size = u32::try_from(size_of::<TOKEN_ELEVATION>()).unwrap_or(4);
    // SAFETY: `elevation` is writable for exactly `size` bytes, which is what `TokenElevation`
    // fills in, and `token` is the valid handle opened above.
    let queried = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            Some((&raw mut elevation).cast()),
            size,
            &raw mut returned,
        )
    };
    // SAFETY: `token` was opened above and is closed exactly once here.
    let _ = unsafe { CloseHandle(token) };
    queried.map_err(|e| WinError::from_windows("GetTokenInformation", &e))?;
    Ok(elevation.TokenIsElevated != 0)
}

/// Stops Windows from showing crash and critical-error dialogs for this process. Returns the
/// error mode that was in effect before, as raw `SEM_*` bits.
#[must_use]
pub fn suppress_crash_dialogs() -> u32 {
    let wanted = THREAD_ERROR_MODE(SEM_FAILCRITICALERRORS.0 | SEM_NOGPFAULTERRORBOX.0);
    // SAFETY: `SetErrorMode` only changes this process's error-mode flags and has no pointers.
    // The flags are OR-ed with the existing ones below so nothing already set is cleared.
    let previous = unsafe { SetErrorMode(wanted) };
    // SetErrorMode replaces the mode, so put the old bits back in alongside the new ones.
    let combined = THREAD_ERROR_MODE(previous.0 | wanted.0);
    // SAFETY: as above.
    unsafe { SetErrorMode(combined) };
    previous.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_elevation_question_can_be_answered_and_stays_the_same() {
        let first = is_elevated().unwrap();
        assert_eq!(is_elevated().unwrap(), first);
    }

    #[test]
    fn the_crash_dialog_flag_is_set_afterwards_and_stays_set() {
        let _first = suppress_crash_dialogs();
        let again = suppress_crash_dialogs();
        assert_ne!(again & SEM_NOGPFAULTERRORBOX.0, 0);
        assert_ne!(again & SEM_FAILCRITICALERRORS.0, 0);
    }
}
