//! Bulk, read-only listing of one folder: name, size, allocation, attributes, reparse tag and the
//! 128-bit file ID of every entry, from a single call per buffer.
//!
//! Why it exists: the analyzer must size millions of files quickly. Opening each file (as the rule
//! scanner does) is far too slow; `GetFileInformationByHandleEx(FileIdExtdDirectoryInfo)` returns
//! everything the analyzer needs for a whole folder at once, without opening the files and
//! without touching them (so cloud placeholders are never recalled, S14). The folder handle is
//! opened without following links (S4). File systems that do not support this class (FAT,
//! exFAT, some network drives) fall back to `FindFirstFileExW`, which has no file ID.

use std::ffi::c_void;
use std::mem::size_of;

use windows::Win32::Storage::FileSystem::{
    FIND_FIRST_EX_LARGE_FETCH, FileIdExtdDirectoryInfo, FileIdExtdDirectoryRestartInfo, FindClose,
    FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
    GetFileInformationByHandleEx, WIN32_FIND_DATAW,
};
use windows::core::PCWSTR;

use crate::error::WinError;
use crate::fs::{attr, open_existing};

/// `FILE_LIST_DIRECTORY`: the access needed to list a folder.
const FILE_LIST_DIRECTORY: u32 = 0x0001;
/// `FILE_READ_ATTRIBUTES`.
const FILE_READ_ATTRIBUTES: u32 = 0x0080;
/// Size of the listing buffer. 128 KiB holds roughly a thousand entries per call.
const BUFFER_BYTES: usize = 128 * 1024;
/// `ERROR_NO_MORE_FILES` as an `HRESULT`: the listing is finished.
const NO_MORE_FILES: i32 = 0x8007_0012_u32.cast_signed();
/// `ERROR_INVALID_PARAMETER` as an `HRESULT`: the file system does not support the info class.
const INVALID_PARAMETER: i32 = 0x8007_0057_u32.cast_signed();
/// `ERROR_NOT_SUPPORTED` as an `HRESULT`.
const NOT_SUPPORTED: i32 = 0x8007_0032_u32.cast_signed();
/// `ERROR_INVALID_DATA` as an `HRESULT`: the buffer does not look the way Windows documents it.
const INVALID_DATA: i32 = 0x8007_000D_u32.cast_signed();

// Byte offsets inside `FILE_ID_EXTD_DIR_INFO`, checked against the real struct in the tests.
const OFF_NEXT: usize = 0;
const OFF_WRITE: usize = 24;
const OFF_SIZE: usize = 40;
const OFF_ALLOC: usize = 48;
const OFF_ATTR: usize = 56;
const OFF_NAME_LEN: usize = 60;
const OFF_TAG: usize = 68;
const OFF_ID: usize = 72;
const OFF_NAME: usize = 88;

/// One entry of a folder listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    /// File name, without the folder. Unpaired UTF-16 halves become U+FFFD (see `lossy`).
    pub name: String,
    /// True when the name was not valid UTF-16, so it cannot be turned back into a real path.
    pub lossy: bool,
    /// Raw `FILE_ATTRIBUTE_*` bits.
    pub attributes: u32,
    /// Reparse tag, or 0 when the entry is not a reparse point.
    pub reparse_tag: u32,
    /// 128-bit file ID within the volume; 0 when the file system gave none (fallback listing).
    pub file_id: u128,
    /// Logical size in bytes (0 for folders).
    pub size: u64,
    /// Space reserved on disk, in bytes. In the fallback listing this equals `size`.
    pub allocated: u64,
    /// Last write time as Windows `FILETIME` ticks.
    pub last_write: i64,
}

impl DirEntry {
    /// True for folders (including folder links; check [`Self::is_reparse_point`] first).
    #[must_use]
    pub fn is_dir(&self) -> bool {
        self.attributes & attr::DIRECTORY != 0
    }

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
}

fn invalid_data() -> WinError {
    WinError {
        api: "FileIdExtdDirectoryInfo",
        hresult: INVALID_DATA,
    }
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn i64_at(bytes: &[u8], at: usize) -> Option<i64> {
    Some(i64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

/// Turns UTF-16 code units into a name, remembering whether anything had to be replaced.
fn decode_name(units: impl Iterator<Item = u16>) -> (String, bool) {
    let mut lossy = false;
    let name: String = char::decode_utf16(units)
        .map(|c| {
            c.unwrap_or_else(|_| {
                lossy = true;
                char::REPLACEMENT_CHARACTER
            })
        })
        .collect();
    (name, lossy)
}

/// Reads every entry out of one `FileIdExtdDirectoryInfo` buffer. `.` and `..` are skipped.
/// A buffer that does not hold what its own headers promise is an error, never a guess (S7).
pub fn parse_buffer(bytes: &[u8], visit: &mut impl FnMut(DirEntry)) -> Result<(), WinError> {
    let mut at = 0usize;
    loop {
        let next = u32_at(bytes, at + OFF_NEXT).ok_or_else(invalid_data)? as usize;
        let name_bytes = u32_at(bytes, at + OFF_NAME_LEN).ok_or_else(invalid_data)? as usize;
        let name_start = at + OFF_NAME;
        let name_raw = bytes
            .get(name_start..name_start + name_bytes)
            .ok_or_else(invalid_data)?;
        if !name_bytes.is_multiple_of(2) {
            return Err(invalid_data());
        }
        let id_raw: [u8; 16] = bytes
            .get(at + OFF_ID..at + OFF_ID + 16)
            .and_then(|s| s.try_into().ok())
            .ok_or_else(invalid_data)?;
        let (name, lossy) = decode_name(
            name_raw
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair)),
        );
        if name != "." && name != ".." {
            visit(DirEntry {
                name,
                lossy,
                attributes: u32_at(bytes, at + OFF_ATTR).ok_or_else(invalid_data)?,
                reparse_tag: u32_at(bytes, at + OFF_TAG).ok_or_else(invalid_data)?,
                file_id: u128::from_le_bytes(id_raw),
                size: u64::try_from(i64_at(bytes, at + OFF_SIZE).ok_or_else(invalid_data)?)
                    .unwrap_or(0),
                allocated: u64::try_from(i64_at(bytes, at + OFF_ALLOC).ok_or_else(invalid_data)?)
                    .unwrap_or(0),
                last_write: i64_at(bytes, at + OFF_WRITE).ok_or_else(invalid_data)?,
            });
        }
        if next == 0 {
            return Ok(());
        }
        at = at.checked_add(next).ok_or_else(invalid_data)?;
    }
}

/// Lists one folder, calling `visit` for each entry (not `.` or `..`). `path` is in the plain
/// `X:\a\b` form. The folder is opened as itself, never through a link (S4); a link given as
/// `path` therefore lists as an error or empty, not as its target.
///
/// Falls back to `FindFirstFileExW` when the file system does not support file IDs; entries then
/// have `file_id == 0` and `allocated == size`.
pub fn read_dir(path: &str, mut visit: impl FnMut(DirEntry)) -> Result<(), WinError> {
    let handle = open_existing(path, FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES)?;
    // A `u64` backing store gives the 8-byte alignment `FILE_ID_EXTD_DIR_INFO` needs.
    let mut buffer = vec![0u64; BUFFER_BYTES / size_of::<u64>()];
    let mut class = FileIdExtdDirectoryRestartInfo;
    let mut first = true;
    loop {
        // SAFETY: `buffer` is writable for `BUFFER_BYTES` bytes, 8-byte aligned, and outlives the call.
        let call = unsafe {
            GetFileInformationByHandleEx(
                handle.raw(),
                class,
                buffer.as_mut_ptr().cast::<c_void>(),
                u32::try_from(BUFFER_BYTES).unwrap_or(0),
            )
        };
        if let Err(e) = call {
            let code = e.code().0;
            if code == NO_MORE_FILES {
                return Ok(());
            }
            if first && (code == INVALID_PARAMETER || code == NOT_SUPPORTED) {
                return read_dir_fallback(path, visit);
            }
            return Err(WinError::from_windows("GetFileInformationByHandleEx", &e));
        }
        first = false;
        class = FileIdExtdDirectoryInfo;
        // SAFETY: Windows has filled `buffer`; viewing the same memory as bytes is always valid
        // for plain integers, and the slice does not outlive `buffer`.
        let bytes =
            unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), BUFFER_BYTES) };
        parse_buffer(bytes, &mut visit)?;
    }
}

/// Listing for file systems without file IDs.
fn read_dir_fallback(path: &str, mut visit: impl FnMut(DirEntry)) -> Result<(), WinError> {
    let pattern = format!("\\\\?\\{}\\*", path.trim_end_matches('\\'));
    let wide: Vec<u16> = pattern.encode_utf16().chain(std::iter::once(0)).collect();
    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: `wide` is nul-terminated and outlives the call; `data` is writable for the whole struct.
    let find = unsafe {
        FindFirstFileExW(
            PCWSTR(wide.as_ptr()),
            FindExInfoBasic,
            (&raw mut data).cast::<c_void>(),
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_LARGE_FETCH,
        )
    }
    .map_err(|e| WinError::from_windows("FindFirstFileExW", &e))?;
    let result = loop {
        let len = data
            .cFileName
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(data.cFileName.len());
        let (name, lossy) = decode_name(data.cFileName[..len].iter().copied());
        if name != "." && name != ".." {
            let size = (u64::from(data.nFileSizeHigh) << 32) | u64::from(data.nFileSizeLow);
            let write = (i64::from(data.ftLastWriteTime.dwHighDateTime) << 32)
                | i64::from(data.ftLastWriteTime.dwLowDateTime);
            let is_link = data.dwFileAttributes & attr::REPARSE_POINT != 0;
            visit(DirEntry {
                name,
                lossy,
                attributes: data.dwFileAttributes,
                reparse_tag: if is_link { data.dwReserved0 } else { 0 },
                file_id: 0,
                size,
                allocated: size,
                last_write: write,
            });
        }
        // SAFETY: `find` is the valid search handle from above; `data` is writable.
        if let Err(e) = unsafe { FindNextFileW(find, &raw mut data) } {
            break if e.code().0 == NO_MORE_FILES {
                Ok(())
            } else {
                Err(WinError::from_windows("FindNextFileW", &e))
            };
        }
    };
    // SAFETY: `find` came from `FindFirstFileExW` and is closed exactly once, here.
    unsafe {
        let _ = FindClose(find);
    }
    result
}

#[cfg(test)]
mod tests {
    use std::mem::offset_of;

    use windows::Win32::Storage::FileSystem::FILE_ID_EXTD_DIR_INFO;

    use super::*;
    use crate::fs::open_query;

    #[test]
    fn offsets_match_the_windows_struct() {
        assert_eq!(OFF_NEXT, offset_of!(FILE_ID_EXTD_DIR_INFO, NextEntryOffset));
        assert_eq!(OFF_WRITE, offset_of!(FILE_ID_EXTD_DIR_INFO, LastWriteTime));
        assert_eq!(OFF_SIZE, offset_of!(FILE_ID_EXTD_DIR_INFO, EndOfFile));
        assert_eq!(OFF_ALLOC, offset_of!(FILE_ID_EXTD_DIR_INFO, AllocationSize));
        assert_eq!(OFF_ATTR, offset_of!(FILE_ID_EXTD_DIR_INFO, FileAttributes));
        assert_eq!(
            OFF_NAME_LEN,
            offset_of!(FILE_ID_EXTD_DIR_INFO, FileNameLength)
        );
        assert_eq!(OFF_TAG, offset_of!(FILE_ID_EXTD_DIR_INFO, ReparsePointTag));
        assert_eq!(OFF_ID, offset_of!(FILE_ID_EXTD_DIR_INFO, FileId));
        assert_eq!(OFF_NAME, offset_of!(FILE_ID_EXTD_DIR_INFO, FileName));
    }

    #[allow(clippy::cast_possible_truncation)]
    /// Builds one fake entry the way Windows lays it out (header, name, padding to 8 bytes).
    fn entry(name: &str, size: i64, attributes: u32, id: u128, last: bool) -> Vec<u8> {
        let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let total = (OFF_NAME + units.len()).next_multiple_of(8);
        let mut out = vec![0u8; total];
        let next = if last { 0 } else { total as u32 };
        out[OFF_NEXT..OFF_NEXT + 4].copy_from_slice(&next.to_le_bytes());
        out[OFF_SIZE..OFF_SIZE + 8].copy_from_slice(&size.to_le_bytes());
        out[OFF_ALLOC..OFF_ALLOC + 8].copy_from_slice(&(size + 4096).to_le_bytes());
        out[OFF_ATTR..OFF_ATTR + 4].copy_from_slice(&attributes.to_le_bytes());
        out[OFF_NAME_LEN..OFF_NAME_LEN + 4].copy_from_slice(&(units.len() as u32).to_le_bytes());
        out[OFF_ID..OFF_ID + 16].copy_from_slice(&id.to_le_bytes());
        out[OFF_NAME..OFF_NAME + units.len()].copy_from_slice(&units);
        out
    }

    fn collect(bytes: &[u8]) -> Result<Vec<DirEntry>, WinError> {
        let mut all = Vec::new();
        parse_buffer(bytes, &mut |e| all.push(e))?;
        Ok(all)
    }

    #[test]
    fn a_synthetic_buffer_parses_and_skips_dot_entries() {
        let mut buf = entry(".", 0, attr::DIRECTORY, 1, false);
        buf.extend(entry("..", 0, attr::DIRECTORY, 2, false));
        buf.extend(entry("a.txt", 10, 0x20, 0xABCD, false));
        buf.extend(entry("Ünï", 0, attr::DIRECTORY, u128::MAX, true));
        let got = collect(&buf).unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].name, "a.txt");
        assert_eq!((got[0].size, got[0].allocated), (10, 4106));
        assert_eq!(got[0].file_id, 0xABCD);
        assert!(!got[0].is_dir());
        assert_eq!(got[1].name, "Ünï");
        assert!(got[1].is_dir());
        assert_eq!(got[1].file_id, u128::MAX);
    }

    #[test]
    fn unpaired_surrogates_are_flagged() {
        let mut buf = entry("ab", 1, 0, 5, true);
        // Replace the name with a lone high surrogate.
        buf[OFF_NAME_LEN..OFF_NAME_LEN + 4].copy_from_slice(&2u32.to_le_bytes());
        buf[OFF_NAME..OFF_NAME + 2].copy_from_slice(&0xD800u16.to_le_bytes());
        let got = collect(&buf).unwrap();
        assert!(got[0].lossy);
    }

    #[test]
    fn damaged_buffers_are_errors_not_guesses() {
        // Too short for a header.
        assert!(collect(&[0u8; 10]).is_err());
        // Name length runs past the end.
        let mut buf = entry("abc", 1, 0, 5, true);
        buf[OFF_NAME_LEN..OFF_NAME_LEN + 4].copy_from_slice(&9999u32.to_le_bytes());
        assert!(collect(&buf).is_err());
        // Odd name length.
        let mut buf = entry("abc", 1, 0, 5, true);
        buf[OFF_NAME_LEN..OFF_NAME_LEN + 4].copy_from_slice(&3u32.to_le_bytes());
        assert!(collect(&buf).is_err());
        // Next-entry offset points past the end.
        let mut buf = entry("abc", 1, 0, 5, true);
        buf[OFF_NEXT..OFF_NEXT + 4].copy_from_slice(&100_000u32.to_le_bytes());
        assert!(collect(&buf).is_err());
    }

    #[test]
    fn listing_system32_matches_the_standard_library() {
        let mut ours = Vec::new();
        read_dir("C:\\Windows\\System32", |e| ours.push(e)).unwrap();
        assert!(ours.len() > 1000, "only {} entries", ours.len());
        let mut theirs: Vec<String> = std::fs::read_dir("C:\\Windows\\System32")
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .collect();
        let mut names: Vec<String> = ours.iter().map(|e| e.name.clone()).collect();
        theirs.sort();
        names.sort();
        assert_eq!(names, theirs);
    }

    #[test]
    fn listed_sizes_and_ids_agree_with_opening_the_file() {
        // Observed in Windows Sandbox (decision T25): its base image is a layered container whose
        // listing reports different file IDs than the opened files have. Skip there, loudly; on
        // an ordinary PC and in CI this must hold.
        if std::env::var("USERNAME").is_ok_and(|u| u == "WDAGUtilityAccount") {
            eprintln!("SKIPPED: Windows Sandbox's layered image gives listing IDs that differ");
            return;
        }
        // Directory entries can in principle carry stale sizes (NTFS updates them lazily for open
        // or hard-linked files). Compare a good sample with the truth from an open handle and
        // report any difference loudly: the analyzer's accuracy depends on this.
        let mut ours = Vec::new();
        read_dir("C:\\Windows\\System32", |e| ours.push(e)).unwrap();
        let (mut checked, mut size_diff, mut id_diff) = (0, 0, 0);
        for e in ours
            .iter()
            .filter(|e| !e.is_dir() && !e.is_reparse_point())
            .take(400)
        {
            let Ok(h) = open_query(&format!("C:\\Windows\\System32\\{}", e.name)) else {
                continue;
            };
            let Ok(f) = h.facts() else { continue };
            checked += 1;
            if f.size != e.size {
                size_diff += 1;
                eprintln!(
                    "size differs for {}: list {} open {}",
                    e.name, e.size, f.size
                );
            }
            if f.file_id != e.file_id {
                id_diff += 1;
                eprintln!("id differs for {}", e.name);
            }
        }
        assert!(checked > 100, "only {checked} files could be checked");
        assert_eq!(id_diff, 0, "file IDs from the listing must be exact");
        // Finding (recorded as T25): a folder's listing can show an older size for a file that
        // another program is writing to right now. Rare (1 in several hundred here) and small, so
        // the analyzer accepts it; the MFT cross-check bounds it. Anything beyond 2% is a bug.
        assert!(
            size_diff * 50 <= checked,
            "too many listed sizes differ from the open files: {size_diff} of {checked}"
        );
    }

    #[test]
    fn a_missing_folder_is_not_found() {
        let e = read_dir("C:\\this\\does\\not\\exist-91c2", |_| {}).unwrap_err();
        assert!(e.is_not_found(), "{e}");
    }

    #[test]
    fn the_fallback_lists_the_same_names() {
        let mut a = Vec::new();
        read_dir_fallback("C:\\Windows\\System32\\drivers", |e| a.push(e.name)).unwrap();
        let mut b = Vec::new();
        read_dir("C:\\Windows\\System32\\drivers", |e| b.push(e.name)).unwrap();
        a.sort();
        b.sort();
        assert_eq!(a, b);
    }
}
