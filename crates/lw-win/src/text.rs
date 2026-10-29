//! Case-insensitive comparison that matches how Windows compares file names.
//!
//! Why it exists: S5 and the protected list must treat `C:\WINDOWS` and `c:\windows` as the same
//! folder. Rust's `to_lowercase` follows Unicode, not the table NTFS uses, so a name could slip
//! past a comparison that Windows itself considers equal. `CompareStringOrdinal` with the
//! ignore-case flag uses the operating system's own simple upper-case table (Microsoft docs:
//! "`CompareStringOrdinal` function"), the closest public API to what NTFS does.

use windows::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};

use crate::error::WinError;

/// True when `a` and `b` are the same name ignoring case, by the operating system's rules.
pub fn eq_ignore_case(a: &str, b: &str) -> Result<bool, WinError> {
    let a16: Vec<u16> = a.encode_utf16().collect();
    let b16: Vec<u16> = b.encode_utf16().collect();
    // SAFETY: both slices are valid for their stated lengths and outlive the call; the API only
    // reads them.
    let result = unsafe { CompareStringOrdinal(&a16, &b16, true) };
    if result.0 == 0 {
        // The API returns 0 on failure. Fail closed: the caller must treat this as "unknown".
        return Err(WinError {
            api: "CompareStringOrdinal",
            hresult: 0x8007_0057_u32.cast_signed(), // E_INVALIDARG-style Win32 error
        });
    }
    Ok(result == CSTR_EQUAL)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_case_is_ignored() {
        assert!(eq_ignore_case("Windows", "WINDOWS").unwrap());
        assert!(eq_ignore_case("system32", "System32").unwrap());
    }

    #[test]
    fn different_names_are_different() {
        assert!(!eq_ignore_case("Windows", "Windows2").unwrap());
        assert!(!eq_ignore_case("a", "b").unwrap());
    }

    #[test]
    fn non_ascii_letters_fold_the_way_windows_does() {
        assert!(eq_ignore_case("Ünïcödé", "ÜNÏCÖDÉ").unwrap());
        assert!(eq_ignore_case("привет", "ПРИВЕТ").unwrap());
    }

    #[test]
    fn lookalike_letters_from_other_scripts_are_not_equal() {
        // Cyrillic small o (U+043E) is not Latin o.
        assert!(!eq_ignore_case("Windows", "Windоws").unwrap());
    }

    #[test]
    fn empty_strings_are_equal() {
        assert!(eq_ignore_case("", "").unwrap());
    }
}
