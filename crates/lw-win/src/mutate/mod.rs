//! The few Windows calls that change the filesystem. Only `lw-exec` may use this module.
//!
//! Why it exists: invariant S3 says one crate mutates state, and the forbidden-API scan allows
//! mutation APIs only in `lw-exec` and in this folder (decisions T8 and T12). Everything here
//! works on an **open handle** that the caller already inspected, so the file that was checked is
//! the file that is changed (S5): there is no "delete this path" function.
//!
//! Semantics, from Microsoft's documentation of `FILE_DISPOSITION_INFORMATION_EX` and
//! `FILE_RENAME_INFORMATION`:
//! - Delete needs `DELETE` access. With `POSIX_SEMANTICS` the name disappears at once even if
//!   another program has the file open; without it a folder would still look non-empty to its
//!   parent. `IGNORE_READONLY_ATTRIBUTE` lets read-only files go (decision D15).
//! - Rename needs `DELETE` access, never replaces an existing target here, cannot cross volumes,
//!   and `FileNameLength` counts bytes.

pub mod elevate;
pub mod restore_point;

use std::ffi::c_void;
use std::mem::{offset_of, size_of};

use windows::Win32::Storage::FileSystem::{
    FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
    FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO_EX,
    FILE_DISPOSITION_INFO_EX_FLAGS, FILE_RENAME_INFO, FileDispositionInfoEx, FileRenameInfoEx,
    SetFileInformationByHandle,
};

use crate::error::WinError;
use crate::fs::{Handle, open_existing};

/// `DELETE`: the access right both delete and rename need.
const DELETE: u32 = 0x0001_0000;
/// `FILE_READ_ATTRIBUTES`: needed to read the facts that the Guard checks.
const FILE_READ_ATTRIBUTES: u32 = 0x0080;

/// Opens an existing item for an action: delete/rename access plus the right to read its
/// attributes, without following a link. A program that has the item open without sharing makes
/// this fail with a sharing violation, which callers treat as "in use, skip" (S15).
pub fn open_for_action(path: &str) -> Result<Handle, WinError> {
    open_existing(path, DELETE | FILE_READ_ATTRIBUTES)
}

/// Deletes the item the handle points to, by POSIX semantics, ignoring the read-only attribute.
/// For a folder this fails with `ERROR_DIR_NOT_EMPTY` unless it is empty. For a link, only the
/// link goes (the handle was opened with `FILE_FLAG_OPEN_REPARSE_POINT`).
pub fn delete(handle: &Handle) -> Result<(), WinError> {
    let info = FILE_DISPOSITION_INFO_EX {
        // The flag type has no `|`, so combine the raw values (0x1, 0x2 and 0x10 in the docs).
        Flags: FILE_DISPOSITION_INFO_EX_FLAGS(
            FILE_DISPOSITION_FLAG_DELETE.0
                | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS.0
                | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE.0,
        ),
    };
    // SAFETY: `info` is a valid, initialized FILE_DISPOSITION_INFO_EX that outlives the call, the
    // size passed is its exact size, and the handle is a live handle owned by `handle`.
    unsafe {
        SetFileInformationByHandle(
            handle.raw(),
            FileDispositionInfoEx,
            std::ptr::addr_of!(info).cast::<c_void>(),
            u32::try_from(size_of::<FILE_DISPOSITION_INFO_EX>()).unwrap_or(0),
        )
    }
    .map_err(|e| WinError::from_windows("SetFileInformationByHandle(delete)", &e))
}

/// Renames (moves) the item the handle points to onto `new_path`, an absolute `X:\...` path on
/// the **same volume**. Never replaces an existing item: if `new_path` exists the call fails.
pub fn rename(handle: &Handle, new_path: &str) -> Result<(), WinError> {
    let verbatim = if new_path.starts_with("\\\\?\\") {
        new_path.to_string()
    } else {
        format!("\\\\?\\{new_path}")
    };
    let name: Vec<u16> = verbatim.encode_utf16().collect();
    let name_bytes = name.len() * size_of::<u16>();
    let header = offset_of!(FILE_RENAME_INFO, FileName);
    // Room for the header, the name and a terminating NUL (not counted in FileNameLength).
    let total = header + name_bytes + size_of::<u16>();
    let file_name_length = u32::try_from(name_bytes).map_err(|_| too_big())?;
    let total_u32 = u32::try_from(total).map_err(|_| too_big())?;

    // A Vec<u64> gives the 8-byte alignment FILE_RENAME_INFO needs (it holds a HANDLE).
    let mut buffer = vec![0u64; total.div_ceil(size_of::<u64>())];
    let base = buffer.as_mut_ptr().cast::<u8>();
    // SAFETY: `buffer` holds at least `total` zeroed bytes and is 8-byte aligned. The header
    // fields are written at their declared offsets, and the name is copied to FileName's offset
    // with room for `name_bytes` plus the NUL (already zero). Flags and ReplaceIfExists stay 0 (no
    // replacing) and RootDirectory stays NULL (the name is absolute).
    unsafe {
        // Copied as bytes (little-endian, as on every Windows target) to avoid a pointer cast.
        std::ptr::copy_nonoverlapping(
            file_name_length.to_le_bytes().as_ptr(),
            base.add(offset_of!(FILE_RENAME_INFO, FileNameLength)),
            size_of::<u32>(),
        );
        std::ptr::copy_nonoverlapping(name.as_ptr().cast::<u8>(), base.add(header), name_bytes);
    }
    // SAFETY: `buffer` is a valid FILE_RENAME_INFO of `total_u32` bytes built above, and it
    // outlives the call; the handle is live.
    unsafe {
        SetFileInformationByHandle(
            handle.raw(),
            FileRenameInfoEx,
            buffer.as_ptr().cast::<c_void>(),
            total_u32,
        )
    }
    .map_err(|e| WinError::from_windows("SetFileInformationByHandle(rename)", &e))
}

fn too_big() -> WinError {
    WinError {
        api: "SetFileInformationByHandle",
        hresult: 0x8007_006F_u32.cast_signed(), // ERROR_BUFFER_OVERFLOW
    }
}
