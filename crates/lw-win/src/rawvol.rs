//! Read-only access to a raw NTFS volume (`\\.\C:`), for the MFT reader.
//!
//! Why it exists: the file table can only be read from the volume itself. The handle is opened
//! for reading only (never `GENERIC_WRITE`), so nothing here can change the disk, and it needs
//! administrator rights: without them opening fails with "access denied" and the analyzer falls
//! back to the folder walker. Raw volume reads must be sector-aligned in offset and length.

use std::ffi::c_void;
use std::mem::{MaybeUninit, size_of};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadFile,
};
use windows::Win32::System::IO::{DeviceIoControl, OVERLAPPED};
use windows::Win32::System::Ioctl::{FSCTL_GET_NTFS_VOLUME_DATA, NTFS_VOLUME_DATA_BUFFER};
use windows::core::PCWSTR;

use crate::error::WinError;

/// `GENERIC_READ`.
const GENERIC_READ: u32 = 0x8000_0000;

/// What NTFS says about its own layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NtfsData {
    /// Bytes per sector.
    pub bytes_per_sector: u32,
    /// Bytes per cluster.
    pub bytes_per_cluster: u32,
    /// Bytes per file record (normally 1024).
    pub bytes_per_file_record: u32,
    /// First cluster of the `$MFT`.
    pub mft_start_lcn: u64,
    /// Bytes of the `$MFT` that hold records.
    pub mft_valid_data_length: u64,
    /// Bytes NTFS has reserved (Windows' reserved storage for updates); 0 when not reported.
    pub reserved_bytes: u64,
}

/// An open raw volume, closed when dropped.
#[derive(Debug)]
pub struct RawVolume(HANDLE);

impl Drop for RawVolume {
    fn drop(&mut self) {
        // SAFETY: the handle came from `CreateFileW` and is closed exactly once, here.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

impl RawVolume {
    /// Opens drive `letter` for reading. Fails with access denied without administrator rights.
    pub fn open(letter: char) -> Result<RawVolume, WinError> {
        let path: Vec<u16> = format!("\\\\.\\{}:", letter.to_ascii_uppercase())
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `path` is nul-terminated and outlives the call; read access only, full sharing so
        // other programs keep working; no security attributes or template handle.
        let handle = unsafe {
            CreateFileW(
                PCWSTR(path.as_ptr()),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        }
        .map_err(|e| WinError::from_windows("CreateFileW(volume)", &e))?;
        Ok(RawVolume(handle))
    }

    /// The volume's NTFS geometry. Fails on a volume that is not NTFS.
    pub fn ntfs_data(&self) -> Result<NtfsData, WinError> {
        let mut out = MaybeUninit::<NTFS_VOLUME_DATA_BUFFER>::zeroed();
        let mut returned = 0u32;
        // SAFETY: `out` is a writable, zeroed buffer of exactly the size passed, for a plain-data
        // structure; the handle is live; no input buffer is needed for this control code.
        unsafe {
            DeviceIoControl(
                self.0,
                FSCTL_GET_NTFS_VOLUME_DATA,
                None,
                0,
                Some(out.as_mut_ptr().cast::<c_void>()),
                u32::try_from(size_of::<NTFS_VOLUME_DATA_BUFFER>()).unwrap_or(0),
                Some(&raw mut returned),
                None,
            )
            .map_err(|e| WinError::from_windows("DeviceIoControl(NTFS_VOLUME_DATA)", &e))?;
        }
        // SAFETY: the call succeeded, so Windows filled the structure.
        let d = unsafe { out.assume_init() };
        let bad = || WinError {
            api: "NTFS_VOLUME_DATA",
            hresult: 0x8007_000D_u32.cast_signed(),
        };
        Ok(NtfsData {
            bytes_per_sector: d.BytesPerSector,
            bytes_per_cluster: d.BytesPerCluster,
            bytes_per_file_record: d.BytesPerFileRecordSegment,
            mft_start_lcn: u64::try_from(d.MftStartLcn).map_err(|_| bad())?,
            mft_valid_data_length: u64::try_from(d.MftValidDataLength).map_err(|_| bad())?,
            reserved_bytes: u64::try_from(d.TotalReserved)
                .unwrap_or(0)
                .saturating_mul(u64::from(d.BytesPerCluster)),
        })
    }

    /// Reads exactly `buf.len()` bytes at `offset`. Both must be multiples of the sector size.
    pub fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), WinError> {
        let mut done = 0usize;
        while done < buf.len() {
            let at = offset + done as u64;
            let mut overlapped = OVERLAPPED::default();
            overlapped.Anonymous.Anonymous.Offset = (at & 0xFFFF_FFFF) as u32;
            overlapped.Anonymous.Anonymous.OffsetHigh = (at >> 32) as u32;
            let mut got = 0u32;
            // SAFETY: the buffer slice is writable for its whole length; `overlapped` and `got`
            // outlive the call; the handle is live and was opened synchronously, so the offset in
            // `overlapped` selects the position and the call completes before returning.
            unsafe {
                ReadFile(
                    self.0,
                    Some(&mut buf[done..]),
                    Some(&raw mut got),
                    Some(&raw mut overlapped),
                )
                .map_err(|e| WinError::from_windows("ReadFile(volume)", &e))?;
            }
            if got == 0 {
                return Err(WinError {
                    api: "ReadFile(volume)",
                    hresult: 0x8007_0026_u32.cast_signed(), // ERROR_HANDLE_EOF
                });
            }
            done += got as usize;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_volume_that_does_not_exist_is_an_error_not_a_crash() {
        // Drive letters this high are essentially never in use; if one is, opening still must not
        // panic. Without administrator rights every letter is "access denied", which is also fine.
        assert!(RawVolume::open('#').is_err());
    }

    #[test]
    fn without_admin_rights_opening_the_system_drive_fails_cleanly_or_works_read_only() {
        // Either outcome is valid on a developer PC; what matters is that it never panics and
        // that a successful open can describe the volume.
        if let Ok(volume) = RawVolume::open('C') {
            let data = volume.ntfs_data().unwrap();
            assert!(data.bytes_per_cluster >= 512 && data.bytes_per_file_record >= 512);
        }
    }
}
