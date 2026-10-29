//! The one error type for Win32 calls.
//!
//! Why it exists: callers (the Guard, the Executor) must treat "the OS said no" as data and fail
//! closed (S7), without importing the `windows` crate or reading raw numbers.

use std::fmt;

/// A failed Win32 call: which API, and the error code Windows returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WinError {
    /// Name of the API that failed, for logs and the journal.
    pub api: &'static str,
    /// The `HRESULT` Windows returned. Win32 errors appear as `0x8007xxxx`.
    pub hresult: i32,
}

impl WinError {
    /// `ERROR_FILE_NOT_FOUND` as an `HRESULT`.
    pub const FILE_NOT_FOUND: i32 = 0x8007_0002_u32.cast_signed();
    /// `ERROR_PATH_NOT_FOUND` as an `HRESULT`.
    pub const PATH_NOT_FOUND: i32 = 0x8007_0003_u32.cast_signed();
    /// `ERROR_ACCESS_DENIED` as an `HRESULT`.
    pub const ACCESS_DENIED: i32 = 0x8007_0005_u32.cast_signed();
    /// `ERROR_SHARING_VIOLATION` as an `HRESULT` (another program has the file open).
    pub const SHARING_VIOLATION: i32 = 0x8007_0020_u32.cast_signed();

    /// `ERROR_NOT_SAME_DEVICE` as an `HRESULT` (a rename tried to cross volumes).
    pub const NOT_SAME_DEVICE: i32 = 0x8007_0011_u32.cast_signed();
    /// `ERROR_FILE_EXISTS` as an `HRESULT`.
    pub const FILE_EXISTS: i32 = 0x8007_0050_u32.cast_signed();
    /// `ERROR_DIR_NOT_EMPTY` as an `HRESULT`.
    pub const DIR_NOT_EMPTY: i32 = 0x8007_0091_u32.cast_signed();
    /// `ERROR_ALREADY_EXISTS` as an `HRESULT`.
    pub const ALREADY_EXISTS: i32 = 0x8007_00B7_u32.cast_signed();

    /// True when the failure means "this path does not exist".
    #[must_use]
    pub fn is_not_found(&self) -> bool {
        self.hresult == Self::FILE_NOT_FOUND || self.hresult == Self::PATH_NOT_FOUND
    }

    pub(crate) fn from_windows(api: &'static str, error: &windows::core::Error) -> Self {
        WinError {
            api,
            hresult: error.code().0,
        }
    }
}

impl fmt::Display for WinError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} failed (0x{:08X})",
            self.api,
            self.hresult.cast_unsigned()
        )
    }
}

impl std::error::Error for WinError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn not_found_covers_file_and_path() {
        let a = WinError {
            api: "x",
            hresult: WinError::FILE_NOT_FOUND,
        };
        let b = WinError {
            api: "x",
            hresult: WinError::PATH_NOT_FOUND,
        };
        let c = WinError {
            api: "x",
            hresult: WinError::ACCESS_DENIED,
        };
        assert!(a.is_not_found() && b.is_not_found() && !c.is_not_found());
    }

    #[test]
    fn display_names_the_api_and_the_code() {
        let e = WinError {
            api: "CreateFileW",
            hresult: WinError::ACCESS_DENIED,
        };
        assert_eq!(e.to_string(), "CreateFileW failed (0x80070005)");
    }
}
