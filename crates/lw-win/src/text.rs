//! Case-insensitive comparison that matches how Windows compares file names.
//!
//! Why it exists: S5 and the protected list must treat `C:\WINDOWS` and `c:\windows` as the same
//! folder. Rust's `to_lowercase` follows Unicode, not the table NTFS uses, so a name could slip
//! past a comparison that Windows itself considers equal. `CompareStringOrdinal` with the
//! ignore-case flag uses the operating system's own simple upper-case table (Microsoft docs:
//! "`CompareStringOrdinal` function"), the closest public API to what NTFS does.

use windows::Win32::Foundation::LPARAM;
use windows::Win32::Globalization::{
    CP_OEMCP, CSTR_EQUAL, CompareStringOrdinal, LCMAP_UPPERCASE, LCMapStringEx,
    LOCALE_NAME_INVARIANT, MB_PRECOMPOSED, MultiByteToWideChar,
};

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

/// Upper-cases `text` with the operating system's own mapping (invariant locale), so that two
/// names Windows treats as equal fold to the same string and comparisons can be plain `==`.
///
/// Fails closed: if Windows cannot do the mapping, the caller must refuse the path.
pub fn fold_upper(text: &str) -> Result<String, WinError> {
    let fail = |code: u32| WinError {
        api: "LCMapStringEx",
        hresult: code.cast_signed(),
    };
    if text.is_empty() {
        return Ok(String::new());
    }
    let src: Vec<u16> = text.encode_utf16().collect();
    let mut dest: Vec<u16> = vec![0; src.len() * 2 + 4];
    // SAFETY: `src` and `dest` are valid slices for their lengths for the whole call; the locale
    // name is a static NUL-terminated string; the optional pointers are null.
    let written = unsafe {
        LCMapStringEx(
            LOCALE_NAME_INVARIANT,
            LCMAP_UPPERCASE,
            &src,
            Some(&mut dest),
            None,
            Some(std::ptr::null()),
            LPARAM(0),
        )
    };
    let written = usize::try_from(written).map_err(|_| fail(0x8007_0057))?;
    if written == 0 || written > dest.len() {
        return Err(fail(0x8007_0057));
    }
    String::from_utf16(&dest[..written]).map_err(|_| fail(0x8007_0057))
}

/// Turns the bytes a console program wrote into text, the way a console would show them: UTF-16
/// when there is a byte-order mark, otherwise in the PC's OEM code page (what Windows tools use
/// when their output is piped). Never fails; bytes that cannot be mapped become U+FFFD, and the
/// parsers treat such text as unrecognised.
#[must_use]
pub fn decode_console(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let (pairs, _) = rest.as_chunks::<2>();
        let wide: Vec<u16> = pairs.iter().map(|c| u16::from_le_bytes(*c)).collect();
        return String::from_utf16_lossy(&wide);
    }
    if bytes.is_ascii() {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    // SAFETY: `bytes` is valid for its length and only read; the first call passes no output
    // buffer and just asks for the size.
    let needed = unsafe { MultiByteToWideChar(CP_OEMCP, MB_PRECOMPOSED, bytes, None) };
    let Ok(len) = usize::try_from(needed) else {
        return String::from_utf8_lossy(bytes).into_owned();
    };
    if len == 0 {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let mut wide = vec![0u16; len];
    // SAFETY: `wide` is writable for `len` units, exactly the size the first call reported for
    // the same input.
    let written = unsafe { MultiByteToWideChar(CP_OEMCP, MB_PRECOMPOSED, bytes, Some(&mut wide)) };
    let written = usize::try_from(written).unwrap_or(0).min(wide.len());
    String::from_utf16_lossy(&wide[..written])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_ascii_output_is_unchanged() {
        assert_eq!(
            decode_console(b"Version: 10.0\r\nOK"),
            "Version: 10.0\r\nOK"
        );
        assert_eq!(decode_console(b""), "");
    }

    #[test]
    fn utf16_output_with_a_byte_order_mark_is_read() {
        let mut bytes = vec![0xFF, 0xFE];
        for unit in "Größe 1".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(decode_console(&bytes), "Größe 1");
    }

    #[test]
    fn odd_bytes_never_panic_and_keep_the_ascii_around_them() {
        let text = decode_console(&[b'a', 0xFF, 0x80, 0x00, b'z']);
        assert!(text.starts_with('a') && text.ends_with('z'));
    }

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

    #[test]
    fn folding_upper_cases_names() {
        assert_eq!(fold_upper("Windows").unwrap(), "WINDOWS");
        assert_eq!(fold_upper("").unwrap(), "");
        assert_eq!(fold_upper("Ünïcödé 日本語").unwrap(), "ÜNÏCÖDÉ 日本語");
    }

    /// The Guard compares folded strings with `==`. That is only safe if folding agrees with
    /// Windows' own name comparison, so check every character of the basic multilingual plane.
    #[test]
    fn fold_agrees_with_the_os_comparison_for_every_basic_plane_character() {
        let mut disagreements = Vec::new();
        for code in (0u32..=0xFFFF).filter(|c| !(0xD800..=0xDFFF).contains(c)) {
            let Some(c) = char::from_u32(code) else {
                continue;
            };
            let s = c.to_string();
            let folded = fold_upper(&s).unwrap();
            if !eq_ignore_case(&s, &folded).unwrap() {
                disagreements.push(format!("U+{code:04X}: its fold is not equal to it"));
            }
            for variant in c.to_lowercase().chain(c.to_uppercase()) {
                let v = variant.to_string();
                let os_equal = eq_ignore_case(&s, &v).unwrap();
                let fold_equal = folded == fold_upper(&v).unwrap();
                if os_equal != fold_equal {
                    disagreements.push(format!(
                        "U+{code:04X} vs U+{:04X}: os={os_equal} fold={fold_equal}",
                        variant as u32
                    ));
                }
            }
        }
        assert!(
            disagreements.is_empty(),
            "{} disagreements, first ones: {:?}",
            disagreements.len(),
            &disagreements[..disagreements.len().min(10)]
        );
    }
}
