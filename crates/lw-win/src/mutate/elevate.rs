//! Starting LeanWin again with administrator rights (SAFETY section 6).
//!
//! Why it exists: LeanWin starts as the normal user and asks for administrator rights only when a
//! plan contains system actions. The documented way is `ShellExecuteExW` with the `runas` verb,
//! which shows the Windows consent prompt. The program path is the running executable (asked of
//! Windows, never taken from the plan) and the only argument is the quoted path of a hand-off
//! file. Nothing here can be exercised without showing a consent prompt, so only the argument
//! building has unit tests.

use std::mem::size_of;

use windows::Win32::UI::Shell::{SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{PCWSTR, w};

use crate::error::WinError;

/// The command-line word that makes the elevated copy read a hand-off file.
pub const ELEVATED_COMMAND: &str = "elevated";

/// The parameter string for the elevated copy: `elevated "<path>"`. `None` when the path is
/// empty or contains a quote, a control character or a trailing backslash (which could change
/// how Windows splits the line).
#[must_use]
pub fn build_parameters(handoff_path: &str) -> Option<String> {
    let bad = handoff_path.is_empty()
        || handoff_path.ends_with('\\')
        || handoff_path.chars().any(|c| c == '"' || c.is_control());
    (!bad).then(|| format!("{ELEVATED_COMMAND} \"{handoff_path}\""))
}

/// Starts `exe` with administrator rights and `parameters`, showing the Windows consent prompt.
/// Returns once the request was handed to Windows; it does not wait for the new process.
pub fn run_as_admin(exe: &str, parameters: &str) -> Result<(), WinError> {
    let exe16: Vec<u16> = exe.encode_utf16().chain(std::iter::once(0)).collect();
    let params16: Vec<u16> = parameters
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut info = SHELLEXECUTEINFOW {
        cbSize: u32::try_from(size_of::<SHELLEXECUTEINFOW>()).unwrap_or(0),
        fMask: SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe16.as_ptr()),
        lpParameters: PCWSTR(params16.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: `info` is fully initialised with its exact size; the strings it points to are
    // NUL-terminated and outlive the call.
    unsafe { ShellExecuteExW(&raw mut info) }
        .map_err(|e| WinError::from_windows("ShellExecuteExW", &e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parameters_are_the_command_and_one_quoted_path() {
        assert_eq!(
            build_parameters("C:\\Users\\a b\\AppData\\Local\\LeanWin\\handoff\\handoff-1.json")
                .unwrap(),
            "elevated \"C:\\Users\\a b\\AppData\\Local\\LeanWin\\handoff\\handoff-1.json\""
        );
    }

    #[test]
    fn paths_that_could_change_how_the_line_is_split_are_refused() {
        for bad in [
            "",
            "C:\\x\"y",
            "C:\\x\" /c calc",
            "C:\\folder\\",
            "C:\\a\nb",
            "C:\\a\0b",
        ] {
            assert_eq!(build_parameters(bad), None, "{bad:?}");
        }
    }
}
