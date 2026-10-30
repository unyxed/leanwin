//! Process-wide settings that do not touch files.
//!
//! Why it exists: the crash-recovery tests kill a child program the way a power cut would
//! (`abort()`). On a fresh Windows (Windows Sandbox, a clean CI machine) that raises the "has
//! stopped working" dialog and hangs the child until someone clicks it. The child asks Windows
//! not to show that dialog first, so the test behaves the same everywhere.

use windows::Win32::System::Diagnostics::Debug::{
    SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode, THREAD_ERROR_MODE,
};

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
    fn the_crash_dialog_flag_is_set_afterwards_and_stays_set() {
        let _first = suppress_crash_dialogs();
        let again = suppress_crash_dialogs();
        assert_ne!(again & SEM_NOGPFAULTERRORBOX.0, 0);
        assert_ne!(again & SEM_FAILCRITICALERRORS.0, 0);
    }
}
