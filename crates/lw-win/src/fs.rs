//! Read-only facts about an existing file or folder, taken through an open handle.
//!
//! Why it exists: the Guard must decide from what a path *really is* (final path, file ID,
//! attributes, reparse tag), not from its spelling (S4, S5, S14). The handle is opened with
//! `FILE_FLAG_OPEN_REPARSE_POINT` so a link is looked at, never followed, and with only
//! "read attributes" access so opening it can neither change nor lock anything.

use std::ffi::c_void;
use std::mem::{MaybeUninit, size_of};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_TAG_INFO, FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FILE_INFO_BY_HANDLE_CLASS, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_STANDARD_INFO, FileAttributeTagInfo, FileBasicInfo,
    FileIdInfo, FileStandardInfo, GETFINALPATHNAMEBYHANDLE_FLAGS, GetFileInformationByHandleEx,
    GetFinalPathNameByHandleW, OPEN_EXISTING,
};
use windows::core::PCWSTR;

use crate::error::WinError;

/// `FILE_READ_ATTRIBUTES`: the weakest access that still lets us ask questions.
const FILE_READ_ATTRIBUTES: u32 = 0x0080;

/// File attribute bits that the Guard cares about.
pub mod attr {
    /// `FILE_ATTRIBUTE_READONLY`.
    pub const READONLY: u32 = 0x0000_0001;
    /// `FILE_ATTRIBUTE_HIDDEN`.
    pub const HIDDEN: u32 = 0x0000_0002;
    /// `FILE_ATTRIBUTE_SYSTEM`.
    pub const SYSTEM: u32 = 0x0000_0004;
    /// `FILE_ATTRIBUTE_DIRECTORY`.
    pub const DIRECTORY: u32 = 0x0000_0010;
    /// `FILE_ATTRIBUTE_OFFLINE`.
    pub const OFFLINE: u32 = 0x0000_1000;
    /// `FILE_ATTRIBUTE_REPARSE_POINT` (symlink, junction, mount point, cloud placeholder, ...).
    pub const REPARSE_POINT: u32 = 0x0000_0400;
    /// `FILE_ATTRIBUTE_RECALL_ON_OPEN`.
    pub const RECALL_ON_OPEN: u32 = 0x0004_0000;
    /// `FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS`.
    pub const RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
}

/// What Windows says about one file or folder right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileFacts {
    /// Raw `FILE_ATTRIBUTE_*` bits.
    pub attributes: u32,
    /// Reparse tag (`IO_REPARSE_TAG_*`), or 0 when this is not a reparse point.
    pub reparse_tag: u32,
    /// Serial number of the volume that holds the file.
    pub volume_serial: u64,
    /// 128-bit file ID, unique within the volume.
    pub file_id: u128,
    /// Logical size in bytes (0 for folders).
    pub size: u64,
    /// Space reserved on disk, in bytes.
    pub allocated: u64,
    /// Number of hard links to this file.
    pub links: u32,
    /// Last write time as Windows `FILETIME` ticks (100 ns since 1601).
    pub last_write: i64,
    /// True for folders.
    pub is_dir: bool,
    /// True when a delete is already pending on the object.
    pub delete_pending: bool,
}

impl FileFacts {
    /// True for symlinks, junctions, mount points, cloud placeholders and other reparse points.
    #[must_use]
    pub fn is_reparse_point(&self) -> bool {
        self.attributes & attr::REPARSE_POINT != 0
    }

    /// True for OneDrive-style placeholders whose contents are not on disk (S14).
    #[must_use]
    pub fn is_cloud_placeholder(&self) -> bool {
        self.attributes & (attr::OFFLINE | attr::RECALL_ON_OPEN | attr::RECALL_ON_DATA_ACCESS) != 0
    }

    /// True when the read-only attribute is set.
    #[must_use]
    pub fn is_read_only(&self) -> bool {
        self.attributes & attr::READONLY != 0
    }

    /// True when the hidden attribute is set.
    #[must_use]
    pub fn is_hidden(&self) -> bool {
        self.attributes & attr::HIDDEN != 0
    }

    /// True when the system attribute is set.
    #[must_use]
    pub fn is_system(&self) -> bool {
        self.attributes & attr::SYSTEM != 0
    }
}

/// The real path of an open handle, as Windows reports it (no `\\?\` prefix). Only this crate can
/// make one, so a `FinalPath` is proof the text came from a handle and not from a caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinalPath(String);

impl FinalPath {
    /// The path text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The path text, by value.
    #[must_use]
    pub fn into_string(self) -> String {
        self.0
    }
}

/// An open handle to a file or folder, closed when dropped.
#[derive(Debug)]
pub struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle was returned by `CreateFileW` and is closed exactly once, here.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Opens `path` for questions only, without following a link. `path` must already be in the form
/// produced by the lexical stage (`X:\a\b`, no `.` or `..`): Windows does not clean up a
/// verbatim path (the `\\?\` form used here), so a raw `..` is refused by the OS.
pub fn open_query(path: &str) -> Result<Handle, WinError> {
    open_existing(path, FILE_READ_ATTRIBUTES)
}

/// Opens an existing file or folder without following a link, with the given access rights and
/// full sharing (so other programs keep working). Links are opened as links, never followed.
/// `pub(crate)`: callers outside this crate get the two fixed forms, [`open_query`] and
/// `mutate::open_for_action`, never an arbitrary access mask.
pub(crate) fn open_existing(path: &str, access: u32) -> Result<Handle, WinError> {
    let verbatim = if path.starts_with("\\\\?\\") {
        path.to_string()
    } else {
        format!("\\\\?\\{path}")
    };
    let wide: Vec<u16> = verbatim.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is NUL-terminated and outlives the call. No security attributes or template
    // handle are passed. The caller chooses only the access mask, from this crate's fixed set.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    }
    .map_err(|e| WinError::from_windows("CreateFileW", &e))?;
    Ok(Handle(handle))
}

/// Asks Windows for one `FILE_INFO_BY_HANDLE_CLASS` structure.
fn query<T>(handle: &Handle, class: FILE_INFO_BY_HANDLE_CLASS) -> Result<T, WinError> {
    let mut out = MaybeUninit::<T>::zeroed();
    let size = u32::try_from(size_of::<T>()).map_err(|_| WinError {
        api: "GetFileInformationByHandleEx",
        hresult: 0x8007_0057_u32.cast_signed(),
    })?;
    // SAFETY: `out` is a writable, zero-initialized buffer of exactly `size` bytes, and `T` is a
    // plain-data Windows structure for which an all-zero pattern is valid. On success Windows
    // has filled it in.
    unsafe {
        GetFileInformationByHandleEx(handle.0, class, out.as_mut_ptr().cast::<c_void>(), size)
            .map_err(|e| WinError::from_windows("GetFileInformationByHandleEx", &e))?;
        Ok(out.assume_init())
    }
}

impl Handle {
    /// The raw handle, for this crate's mutating calls only.
    pub(crate) fn raw(&self) -> HANDLE {
        self.0
    }

    /// The real, normalized path of what this handle points to, without the `\\?\` prefix.
    /// For a link opened by [`open_query`], this is the link's own path, not its target's.
    pub fn final_path(&self) -> Result<FinalPath, WinError> {
        let flags = GETFINALPATHNAMEBYHANDLE_FLAGS(0); // FILE_NAME_NORMALIZED | VOLUME_NAME_DOS
        let mut buffer = vec![0u16; 1024];
        loop {
            // SAFETY: the buffer is valid for writes of its full length for the whole call.
            let needed = unsafe { GetFinalPathNameByHandleW(self.0, &mut buffer, flags) } as usize;
            if needed == 0 {
                return Err(WinError::from_windows(
                    "GetFinalPathNameByHandleW",
                    &windows::core::Error::from_thread(),
                ));
            }
            if needed < buffer.len() {
                let text = String::from_utf16_lossy(&buffer[..needed]);
                return Ok(FinalPath(
                    text.strip_prefix("\\\\?\\")
                        .map_or_else(|| text.clone(), str::to_string),
                ));
            }
            buffer = vec![0u16; needed + 1];
        }
    }

    /// Identity, size, attributes and reparse tag of what this handle points to.
    pub fn facts(&self) -> Result<FileFacts, WinError> {
        let tag: FILE_ATTRIBUTE_TAG_INFO = query(self, FileAttributeTagInfo)?;
        let id: FILE_ID_INFO = query(self, FileIdInfo)?;
        let std: FILE_STANDARD_INFO = query(self, FileStandardInfo)?;
        let basic: FILE_BASIC_INFO = query(self, FileBasicInfo)?;
        Ok(FileFacts {
            attributes: tag.FileAttributes,
            reparse_tag: tag.ReparseTag,
            volume_serial: id.VolumeSerialNumber,
            file_id: u128::from_le_bytes(id.FileId.Identifier),
            size: u64::try_from(std.EndOfFile).unwrap_or(0),
            allocated: u64::try_from(std.AllocationSize).unwrap_or(0),
            links: std.NumberOfLinks,
            last_write: basic.LastWriteTime,
            is_dir: std.Directory,
            delete_pending: std.DeletePending,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_windows_folder_is_a_plain_directory() {
        let h = open_query("C:\\Windows").unwrap();
        let f = h.facts().unwrap();
        assert!(f.is_dir);
        assert!(!f.is_reparse_point());
        assert_eq!(f.reparse_tag, 0);
        assert!(!f.is_cloud_placeholder());
        assert_ne!(f.volume_serial, 0);
    }

    #[test]
    fn the_final_path_has_the_real_spelling() {
        let h = open_query("c:\\WINDOWS\\system32").unwrap();
        assert_eq!(h.final_path().unwrap().as_str(), "C:\\Windows\\System32");
    }

    #[test]
    fn short_names_are_expanded() {
        // A fresh Windows install (Windows Sandbox) has 8.3 names turned off, so there is
        // nothing to expand there. That is safe: the Guard refuses a short-looking name it cannot
        // resolve (S5, S7). Say so loudly instead of failing or passing silently.
        let h = match open_query("C:\\PROGRA~1") {
            Ok(h) => h,
            Err(e) if e.is_not_found() => {
                eprintln!("SKIPPED: 8.3 short names are turned off on this Windows");
                return;
            }
            Err(e) => panic!("unexpected error: {e}"),
        };
        assert_eq!(h.final_path().unwrap().as_str(), "C:\\Program Files");
    }

    #[test]
    fn raw_dot_dot_is_refused_by_the_os_so_the_lexical_stage_must_run_first() {
        assert!(open_query("C:\\Windows\\System32\\..\\System32").is_err());
        let h = open_query("C:\\Windows\\System32").unwrap();
        assert_eq!(h.final_path().unwrap().as_str(), "C:\\Windows\\System32");
    }

    #[test]
    fn a_missing_path_is_reported_as_not_found() {
        let e = open_query("C:\\this\\path\\does\\not\\exist-7f3a").unwrap_err();
        assert!(e.is_not_found(), "{e}");
    }

    #[test]
    fn a_system_file_reports_its_size_and_identity() {
        let h = open_query("C:\\Windows\\System32\\kernel32.dll").unwrap();
        let f = h.facts().unwrap();
        assert!(!f.is_dir);
        assert!(f.size > 100_000);
        // Space on disk is NOT necessarily at least the file size: Windows can store system
        // files compressed (CompactOS), and a clean GitHub runner does. Any size accounting must
        // use the allocated figure as reported and never assume this relation.
        let _ = f.allocated;
        assert_ne!(f.file_id, 0);
        assert!(f.links >= 1);
    }

    #[test]
    fn attribute_helpers_read_the_right_bits() {
        let base = FileFacts {
            attributes: 0,
            reparse_tag: 0,
            volume_serial: 1,
            file_id: 1,
            size: 0,
            allocated: 0,
            links: 1,
            last_write: 0,
            is_dir: false,
            delete_pending: false,
        };
        assert!(!base.is_read_only() && !base.is_hidden() && !base.is_system());
        assert!(
            FileFacts {
                attributes: attr::READONLY,
                ..base
            }
            .is_read_only()
        );
        assert!(
            FileFacts {
                attributes: attr::HIDDEN,
                ..base
            }
            .is_hidden()
        );
        assert!(
            FileFacts {
                attributes: attr::SYSTEM,
                ..base
            }
            .is_system()
        );
        assert!(
            FileFacts {
                attributes: attr::REPARSE_POINT,
                ..base
            }
            .is_reparse_point()
        );
        for bit in [
            attr::OFFLINE,
            attr::RECALL_ON_OPEN,
            attr::RECALL_ON_DATA_ACCESS,
        ] {
            assert!(
                FileFacts {
                    attributes: bit,
                    ..base
                }
                .is_cloud_placeholder()
            );
        }
    }
}
