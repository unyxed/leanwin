//! Read-only questions about the registry: does this key, or this value, exist?
//!
//! Why it exists: whether Windows is waiting for a restart is recorded as the *presence* of
//! certain keys and values, not as data in them. This answers only "is it there?", with three
//! outcomes that must not be mixed up: there, not there, and "Windows would not say" (access
//! denied, a broken hive...). A caller that decides something safety-relevant treats the third
//! like the first (S7). Nothing here writes.

use windows::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
};
use windows::core::PCWSTR;

use crate::error::WinError;

/// `ERROR_FILE_NOT_FOUND`
const NOT_FOUND: u32 = 2;
/// `ERROR_PATH_NOT_FOUND`
const PATH_NOT_FOUND: u32 = 3;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn error(api: &'static str, code: u32) -> WinError {
    WinError {
        api,
        hresult: (0x8007_0000_u32 | (code & 0xFFFF)).cast_signed(),
    }
}

/// Opens `subkey` of `HKEY_LOCAL_MACHINE` for reading. `Ok(None)` when it does not exist.
fn open(subkey: &str) -> Result<Option<HKEY>, WinError> {
    let name = wide(subkey);
    let mut key = HKEY::default();
    // SAFETY: `name` is NUL-terminated and outlives the call; `key` is a writable handle slot.
    let rc = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(name.as_ptr()),
            None,
            KEY_QUERY_VALUE,
            &raw mut key,
        )
    };
    match rc.0 {
        0 => Ok(Some(key)),
        NOT_FOUND | PATH_NOT_FOUND => Ok(None),
        other => Err(error("RegOpenKeyExW", other)),
    }
}

/// Whether `HKEY_LOCAL_MACHINE\<subkey>` exists.
pub fn key_exists(subkey: &str) -> Result<bool, WinError> {
    match open(subkey)? {
        Some(key) => {
            // SAFETY: `key` is the valid handle opened above and is closed exactly once.
            let _ = unsafe { RegCloseKey(key) };
            Ok(true)
        }
        None => Ok(false),
    }
}

/// Whether the value `name` exists under `HKEY_LOCAL_MACHINE\<subkey>`. A missing key means no
/// value. Only the presence is asked; the data is never read.
pub fn value_exists(subkey: &str, name: &str) -> Result<bool, WinError> {
    let Some(key) = open(subkey)? else {
        return Ok(false);
    };
    let value = wide(name);
    let mut size = 0u32;
    // SAFETY: `key` is valid; `value` is NUL-terminated; only the size is asked for, so no data
    // buffer is passed.
    let rc = unsafe {
        RegQueryValueExW(
            key,
            PCWSTR(value.as_ptr()),
            None,
            None,
            None::<*mut u8>,
            Some(&raw mut size),
        )
    };
    // SAFETY: `key` is the valid handle opened above and is closed exactly once.
    let _ = unsafe { RegCloseKey(key) };
    match rc.0 {
        0 => Ok(true),
        NOT_FOUND | PATH_NOT_FOUND => Ok(false),
        other => Err(error("RegQueryValueExW", other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_every_windows_has_exists_and_an_invented_one_does_not() {
        assert_eq!(
            key_exists(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
            Ok(true)
        );
        assert_eq!(
            key_exists(r"SOFTWARE\Microsoft\LeanWinTestKeyThatIsNeverThere"),
            Ok(false)
        );
    }

    #[test]
    fn a_value_every_windows_has_exists_and_an_invented_one_does_not() {
        let key = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
        assert_eq!(value_exists(key, "ProductName"), Ok(true));
        assert_eq!(value_exists(key, "LeanWinNeverThere"), Ok(false));
        // A missing key holds no value; that is "no", not an error.
        assert_eq!(
            value_exists(r"SOFTWARE\LeanWinNeverThere", "ProductName"),
            Ok(false)
        );
    }
}
