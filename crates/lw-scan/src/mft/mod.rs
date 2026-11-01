//! The NTFS MFT reader: sizes a whole volume by reading its file table instead of walking folders.
//!
//! Why it exists: listing a million folders one by one takes tens of seconds even with bulk
//! calls; the `$MFT` holds every file's name, parent and size in one sequential run of the disk,
//! and it also shows what a normal user cannot list (other users' folders, the table itself,
//! metadata files). It needs administrator rights to open the raw volume, so the walker stays the
//! default and this is an upgrade.
//!
//! The reading logic works against a [`Source`] (anything that can read bytes at an offset), so it
//! is tested on a made-up in-memory volume. Only [`scan_volume`] touches a real disk, read-only,
//! through `lw_win::rawvol`. Every number is cross-checked against the walker on test volumes
//! (`cargo xtask fixtures`, `docs/TESTING.md`).

pub mod record;
pub mod table;

use std::fmt;

use lw_win::WinError;
use lw_win::rawvol::RawVolume;

use crate::index::Index;
use crate::walk::Control;
use record::{Run, Skip, mft_extents, parse};
use table::{Problems, Table};

/// How the volume is laid out, as NTFS reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Geometry {
    /// Bytes per cluster.
    pub bytes_per_cluster: u64,
    /// Bytes per file record (normally 1024).
    pub record_size: u64,
    /// First cluster of the `$MFT`.
    pub mft_start_lcn: u64,
    /// Bytes of the `$MFT` that hold records.
    pub mft_valid_length: u64,
}

/// Anything that can read bytes of the volume. Offsets and lengths are multiples of the sector
/// size, as raw volume reads require.
pub trait Source {
    /// Fills `buf` from `offset`.
    fn read(&mut self, offset: u64, buf: &mut [u8]) -> Result<(), WinError>;
}

impl Source for RawVolume {
    fn read(&mut self, offset: u64, buf: &mut [u8]) -> Result<(), WinError> {
        self.read_at(offset, buf)
    }
}

/// Why the table could not be read. The caller falls back to the walker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MftError {
    /// The volume cannot be opened or read (not NTFS, no administrator rights, I/O error).
    Volume(WinError),
    /// The table's own record is not in a shape this reader accepts.
    Unsupported(&'static str),
}

impl fmt::Display for MftError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MftError::Volume(e) => write!(f, "cannot read the volume: {e}"),
            MftError::Unsupported(why) => write!(f, "the file table cannot be read: {why}"),
        }
    }
}

impl std::error::Error for MftError {}

impl From<WinError> for MftError {
    fn from(e: WinError) -> Self {
        MftError::Volume(e)
    }
}

/// The finished MFT scan.
#[derive(Debug)]
pub struct MftScan {
    /// The index, same shape as the walker's.
    pub index: Index,
    /// What did not add up while reading.
    pub problems: Problems,
    /// Space NTFS keeps reserved for Windows (reserved storage), in bytes; not part of any file.
    pub reserved_bytes: u64,
}

/// Bytes read per call: a multiple of any cluster and record size in use.
const CHUNK: u64 = 4 * 1024 * 1024;

/// Reads the whole table through `source`.
pub fn read_table<S: Source>(
    source: &mut S,
    geometry: Geometry,
    control: &Control,
) -> Result<(Table, bool), MftError> {
    let Geometry {
        bytes_per_cluster,
        record_size,
        mft_start_lcn,
        mft_valid_length,
    } = geometry;
    if record_size < 512 || !record_size.is_power_of_two() || bytes_per_cluster == 0 {
        return Err(MftError::Unsupported("unusual record size"));
    }
    let record_len = usize::try_from(record_size).map_err(|_| MftError::Unsupported("size"))?;
    // Record 0 describes the table itself; the volume data only tells us where it starts.
    let first_len = bytes_per_cluster.max(record_size);
    let mut first =
        vec![0u8; usize::try_from(first_len).map_err(|_| MftError::Unsupported("size"))?];
    source.read(mft_start_lcn * bytes_per_cluster, &mut first)?;
    let mut zero = first[..record_len].to_vec();
    let Ok(record_zero) = parse(&mut zero) else {
        return Err(MftError::Unsupported("record 0 is damaged"));
    };
    // An attribute list on record 0 would mean the table is split across records we do not follow.
    if record_zero.has_attribute_list {
        return Err(MftError::Unsupported(
            "the file table is heavily fragmented",
        ));
    }
    let (runs, data_size) =
        mft_extents(&zero).ok_or(MftError::Unsupported("record 0 has no readable data runs"))?;
    let length = data_size.min(mft_valid_length.max(record_size));
    let total_records =
        usize::try_from(length / record_size).map_err(|_| MftError::Unsupported("size"))?;
    let mut table = Table::new(total_records);
    let mut done: u64 = 0; // bytes of the table consumed so far
    let mut buffer = vec![0u8; usize::try_from(CHUNK).map_err(|_| MftError::Unsupported("size"))?];
    let mut cancelled = false;
    'runs: for Run { lcn, clusters } in runs {
        let run_bytes = clusters * bytes_per_cluster;
        let mut inside = 0u64;
        while inside < run_bytes && done < length {
            if control.is_cancelled() {
                cancelled = true;
                break 'runs;
            }
            let want = CHUNK.min(run_bytes - inside).min(length - done);
            // Reads are in whole clusters; a short final chunk is rounded up and trimmed.
            let read_len = want.div_ceil(bytes_per_cluster) * bytes_per_cluster;
            let slice = &mut buffer
                [..usize::try_from(read_len).map_err(|_| MftError::Unsupported("size"))?];
            if let Some(lcn) = lcn {
                source.read(lcn * bytes_per_cluster + inside, slice)?;
                let mut at = 0u64;
                while at + record_size <= want {
                    let number = (done + at) / record_size;
                    let start = usize::try_from(at).map_err(|_| MftError::Unsupported("size"))?;
                    match parse(&mut slice[start..start + record_len]) {
                        Ok(rec) => table.add(number, &rec),
                        Err(Skip::Damaged) => table.note_damaged(),
                        Err(Skip::NotARecord | Skip::Free) => {}
                    }
                    at += record_size;
                }
                control.add_progress(want / record_size, 0, 0);
            }
            inside += want;
            done += want;
        }
    }
    Ok((table, cancelled))
}

/// Reads drive `letter` (such as `'C'`) through its file table. Needs administrator rights.
pub fn scan_volume(letter: char, control: &Control) -> Result<MftScan, MftError> {
    let mut volume = RawVolume::open(letter)?;
    let data = volume.ntfs_data()?;
    let geometry = Geometry {
        bytes_per_cluster: u64::from(data.bytes_per_cluster),
        record_size: u64::from(data.bytes_per_file_record),
        mft_start_lcn: data.mft_start_lcn,
        mft_valid_length: data.mft_valid_data_length,
    };
    let (table, cancelled) = read_table(&mut volume, geometry, control)?;
    let (index, problems) =
        table.into_index(&format!("{}:\\", letter.to_ascii_uppercase()), cancelled);
    Ok(MftScan {
        index,
        problems,
        reserved_bytes: data.reserved_bytes,
    })
}

#[cfg(test)]
mod tests;
