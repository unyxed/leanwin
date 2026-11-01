//! Fixed drives and how full they are (read-only).
//!
//! Why it exists: the Home screen shows each drive's used and free space. Only fixed disks are
//! listed, so a disconnected network drive or an empty card reader can never make the screen
//! slow or fail.

use windows::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
};
use windows::core::PCWSTR;

use crate::error::WinError;

/// `GetDriveTypeW` answer for a fixed disk.
const DRIVE_FIXED: u32 = 3;

/// One fixed drive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveInfo {
    /// Drive letter, upper case.
    pub letter: char,
    /// Size of the volume in bytes.
    pub total_bytes: u64,
    /// Bytes free for the current user.
    pub free_bytes: u64,
    /// File system name as Windows gives it (`NTFS`, `exFAT`, ...), empty when unknown.
    pub file_system: String,
}

/// Every fixed drive whose size Windows will tell. A drive that does not answer is left out.
pub fn fixed_drives() -> Result<Vec<DriveInfo>, WinError> {
    // SAFETY: takes no arguments and only reads the list of drive letters.
    let mask = unsafe { GetLogicalDrives() };
    if mask == 0 {
        return Err(WinError {
            api: "GetLogicalDrives",
            hresult: WinError::PATH_NOT_FOUND,
        });
    }
    let mut drives = Vec::new();
    for bit in 0..26u8 {
        if mask & (1 << bit) == 0 {
            continue;
        }
        let letter = char::from(b'A' + bit);
        let root: Vec<u16> = format!("{letter}:\\").encode_utf16().chain([0]).collect();
        // SAFETY: `root` is a valid, nul-terminated wide string that outlives the call.
        if unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } != DRIVE_FIXED {
            continue;
        }
        let (mut free, mut total) = (0u64, 0u64);
        // SAFETY: `root` is nul-terminated; the two out-pointers are valid for writes.
        let sized = unsafe {
            GetDiskFreeSpaceExW(
                PCWSTR(root.as_ptr()),
                Some(&raw mut free),
                Some(&raw mut total),
                None,
            )
        };
        if sized.is_err() {
            continue;
        }
        let mut name = [0u16; 32];
        // SAFETY: `root` is nul-terminated and `name` is a writable buffer whose length is passed
        // along; every other out-parameter is omitted.
        let named = unsafe {
            GetVolumeInformationW(
                PCWSTR(root.as_ptr()),
                None,
                None,
                None,
                None,
                Some(&mut name),
            )
        };
        let file_system = if named.is_ok() {
            let len = name.iter().position(|u| *u == 0).unwrap_or(name.len());
            String::from_utf16_lossy(&name[..len])
        } else {
            String::new()
        };
        drives.push(DriveInfo {
            letter,
            total_bytes: total,
            free_bytes: free,
            file_system,
        });
    }
    Ok(drives)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_pc_has_a_fixed_drive_with_sensible_numbers() {
        let drives = fixed_drives().unwrap();
        assert_ne!(drives.len(), 0);
        for d in &drives {
            assert!(d.total_bytes > 0);
            assert!(d.free_bytes <= d.total_bytes);
            assert!(d.letter.is_ascii_uppercase());
        }
    }
}
