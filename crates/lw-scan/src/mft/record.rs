//! Parsing one NTFS file record (a 1 KiB entry of the `$MFT`) into the few facts the analyzer needs.
//!
//! Why it exists: the MFT reader is only trustworthy if every byte it believes has been checked.
//! This module is pure (bytes in, facts out, no disk), so it is tested on hand-built records and
//! it fails closed: a record whose fix-up values, lengths or offsets do not add up is reported as
//! damaged and skipped, never half-read (S7). Layout is from the NTFS on-disk format as documented
//! by the Linux-NTFS project and Microsoft's `FILE_RECORD_SEGMENT_HEADER`.

/// `FILE_RECORD_SEGMENT_HEADER` flag: the record is in use.
const FLAG_IN_USE: u16 = 0x0001;
/// Flag: the record is a directory.
const FLAG_DIRECTORY: u16 = 0x0002;
/// The size of one fix-up stride. NTFS always protects every 512 bytes, whatever the disk's sectors.
const STRIDE: usize = 512;

const ATTR_STANDARD_INFORMATION: u32 = 0x10;
const ATTR_ATTRIBUTE_LIST: u32 = 0x20;
const ATTR_FILE_NAME: u32 = 0x30;
const ATTR_DATA: u32 = 0x80;
const ATTR_END: u32 = 0xFFFF_FFFF;

/// File names in the DOS-only namespace (8.3 aliases) are a second spelling, not a second file.
const NAMESPACE_DOS: u8 = 2;
/// Attribute flags: compressed / sparse data.
const ATTR_COMPRESSED: u16 = 0x0001;
const ATTR_SPARSE: u16 = 0x8000;

/// One name of a file: where it sits and what it is called.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name {
    /// Record number of the folder that holds it.
    pub parent: u64,
    /// Sequence number the folder must have for this name to be current.
    pub parent_seq: u16,
    /// The name.
    pub name: String,
}

/// The size of the unnamed data stream, as one attribute extent reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Data {
    /// Logical size in bytes.
    pub size: u64,
    /// Space on disk in bytes (0 for data kept inside the record).
    pub allocated: u64,
}

/// What was read from one record.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Record {
    /// True for a folder.
    pub is_dir: bool,
    /// Sequence number, bumped each time the record number is reused.
    pub sequence: u16,
    /// The record this one extends, or 0 when it is a base record.
    pub base: u64,
    /// `FILE_ATTRIBUTE_*` bits from `$STANDARD_INFORMATION`.
    pub attributes: u32,
    /// Last write time (`FILETIME`).
    pub last_write: i64,
    /// Every real name (DOS-only aliases left out).
    pub names: Vec<Name>,
    /// The unnamed data stream, when this record holds (part of) it.
    pub data: Option<Data>,
    /// True when the record says some attributes live in other records (`$ATTRIBUTE_LIST`).
    pub has_attribute_list: bool,
    /// True when `$STANDARD_INFORMATION` was found.
    pub has_standard_info: bool,
    /// Space on disk of everything else this record keeps outside itself: named data streams
    /// (Windows' compressed system files, the change journal), a folder's name index, and other
    /// large attributes. Not part of the file's main data, but real space all the same.
    pub extra_alloc: u64,
}

/// Why a record was not used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    /// Not a record (zeroed or never written): normal for unused slots.
    NotARecord,
    /// A record that is marked free: normal.
    Free,
    /// The record is damaged: fix-ups, lengths or offsets do not add up.
    Damaged,
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}
fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}
fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// Undoes the fix-up: the last two bytes of every 512-byte stride were replaced by a check value
/// when the record was written. Returns `false` when any stride does not carry the check value
/// (a torn or damaged write).
fn apply_fixups(record: &mut [u8]) -> bool {
    let (Some(offset), Some(count)) = (u16_at(record, 4), u16_at(record, 6)) else {
        return false;
    };
    let (offset, count) = (usize::from(offset), usize::from(count));
    if count < 2 || offset + count * 2 > record.len() || (count - 1) * STRIDE > record.len() {
        return false;
    }
    let check = [record[offset], record[offset + 1]];
    for i in 1..count {
        let end = i * STRIDE;
        let (a, b) = (end - 2, end - 1);
        if record[a] != check[0] || record[b] != check[1] {
            return false;
        }
        record[a] = record[offset + i * 2];
        record[b] = record[offset + i * 2 + 1];
    }
    true
}

/// Reads one record. `record` is modified in place (the fix-ups are undone).
pub fn parse(record: &mut [u8]) -> Result<Record, Skip> {
    if record.get(..4) != Some(b"FILE") {
        return Err(Skip::NotARecord);
    }
    if !apply_fixups(record) {
        return Err(Skip::Damaged);
    }
    let flags = u16_at(record, 0x16).ok_or(Skip::Damaged)?;
    if flags & FLAG_IN_USE == 0 {
        return Err(Skip::Free);
    }
    let used = u32_at(record, 0x18).ok_or(Skip::Damaged)? as usize;
    if used > record.len() || used < 0x30 {
        return Err(Skip::Damaged);
    }
    let mut out = Record {
        is_dir: flags & FLAG_DIRECTORY != 0,
        sequence: u16_at(record, 0x10).ok_or(Skip::Damaged)?,
        base: u64_at(record, 0x20).ok_or(Skip::Damaged)? & 0x0000_FFFF_FFFF_FFFF,
        ..Record::default()
    };
    let body = &record[..used];
    let mut at = usize::from(u16_at(body, 0x14).ok_or(Skip::Damaged)?);
    loop {
        let kind = u32_at(body, at).ok_or(Skip::Damaged)?;
        if kind == ATTR_END {
            break;
        }
        let len = u32_at(body, at + 4).ok_or(Skip::Damaged)? as usize;
        if len < 0x18 || !len.is_multiple_of(8) || at + len > body.len() {
            return Err(Skip::Damaged);
        }
        read_attribute(&body[at..at + len], kind, &mut out)?;
        at += len;
    }
    Ok(out)
}

fn read_attribute(attr: &[u8], kind: u32, out: &mut Record) -> Result<(), Skip> {
    let non_resident = *attr.get(8).ok_or(Skip::Damaged)? != 0;
    let name_len = *attr.get(9).ok_or(Skip::Damaged)?;
    let flags = u16_at(attr, 0xC).ok_or(Skip::Damaged)?;
    if non_resident && !(kind == ATTR_DATA && name_len == 0) {
        out.extra_alloc += occupied(attr, flags)?;
    }
    match kind {
        ATTR_STANDARD_INFORMATION if !non_resident => {
            let value = resident_value(attr)?;
            out.last_write = i64::try_from(u64_at(value, 8).ok_or(Skip::Damaged)?).unwrap_or(0);
            out.attributes = u32_at(value, 32).ok_or(Skip::Damaged)?;
            out.has_standard_info = true;
        }
        ATTR_FILE_NAME if !non_resident => {
            let value = resident_value(attr)?;
            let parent = u64_at(value, 0).ok_or(Skip::Damaged)?;
            let chars = usize::from(*value.get(64).ok_or(Skip::Damaged)?);
            let namespace = *value.get(65).ok_or(Skip::Damaged)?;
            let raw = value.get(66..66 + chars * 2).ok_or(Skip::Damaged)?;
            if namespace != NAMESPACE_DOS {
                let units = raw
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|p| u16::from_le_bytes(*p));
                let name: String = char::decode_utf16(units)
                    .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                    .collect();
                out.names.push(Name {
                    parent: parent & 0x0000_FFFF_FFFF_FFFF,
                    parent_seq: u16::try_from(parent >> 48).unwrap_or(0),
                    name,
                });
            }
        }
        ATTR_ATTRIBUTE_LIST => out.has_attribute_list = true,
        ATTR_DATA if name_len == 0 => {
            out.data = Some(if non_resident {
                let start_vcn = u64_at(attr, 0x10).ok_or(Skip::Damaged)?;
                if start_vcn != 0 {
                    // A later piece of a fragmented attribute: its sizes are zero by design.
                    return Ok(());
                }
                let allocated = u64_at(attr, 0x28).ok_or(Skip::Damaged)?;
                let size = u64_at(attr, 0x30).ok_or(Skip::Damaged)?;
                let unit = u16_at(attr, 0x22).ok_or(Skip::Damaged)?;
                let compressed = flags & (ATTR_COMPRESSED | ATTR_SPARSE) != 0 && unit != 0;
                Data {
                    size,
                    allocated: if compressed {
                        u64_at(attr, 0x40).ok_or(Skip::Damaged)?
                    } else {
                        allocated
                    },
                }
            } else {
                Data {
                    size: u64::from(u32_at(attr, 0x10).ok_or(Skip::Damaged)?),
                    allocated: 0,
                }
            });
        }
        _ => {}
    }
    Ok(())
}

/// Space a non-resident attribute really takes: for compressed and sparse attributes the stored
/// size, otherwise the allocated size. Later pieces of a fragmented attribute count as zero.
fn occupied(attr: &[u8], flags: u16) -> Result<u64, Skip> {
    if u64_at(attr, 0x10).ok_or(Skip::Damaged)? != 0 {
        return Ok(0);
    }
    let unit = u16_at(attr, 0x22).ok_or(Skip::Damaged)?;
    if flags & (ATTR_COMPRESSED | ATTR_SPARSE) != 0 && unit != 0 {
        u64_at(attr, 0x40).ok_or(Skip::Damaged)
    } else {
        u64_at(attr, 0x28).ok_or(Skip::Damaged)
    }
}

fn resident_value(attr: &[u8]) -> Result<&[u8], Skip> {
    let len = u32_at(attr, 0x10).ok_or(Skip::Damaged)? as usize;
    let off = usize::from(u16_at(attr, 0x14).ok_or(Skip::Damaged)?);
    attr.get(off..off + len).ok_or(Skip::Damaged)
}

/// One stretch of clusters of a non-resident attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run {
    /// First cluster, or `None` for a sparse (unstored) stretch.
    pub lcn: Option<u64>,
    /// Number of clusters.
    pub clusters: u64,
}

/// Decodes the data-run list of a non-resident attribute. `None` when the list is malformed.
#[must_use]
pub fn data_runs(list: &[u8]) -> Option<Vec<Run>> {
    let mut runs = Vec::new();
    let mut at = 0usize;
    let mut lcn: i64 = 0;
    loop {
        let header = *list.get(at)?;
        if header == 0 {
            return Some(runs);
        }
        let (len_size, off_size) = (usize::from(header & 0x0F), usize::from(header >> 4));
        if len_size == 0 || len_size > 8 || off_size > 8 {
            return None;
        }
        at += 1;
        let mut clusters = 0u64;
        for (i, b) in list.get(at..at + len_size)?.iter().enumerate() {
            clusters |= u64::from(*b) << (8 * i);
        }
        at += len_size;
        if off_size == 0 {
            runs.push(Run {
                lcn: None,
                clusters,
            });
        } else {
            let bytes = list.get(at..at + off_size)?;
            let mut delta: i64 = 0;
            for (i, b) in bytes.iter().enumerate() {
                delta |= i64::from(*b) << (8 * i);
            }
            // Sign-extend from the top byte of the stored width.
            if bytes[off_size - 1] & 0x80 != 0 && off_size < 8 {
                delta -= 1i64 << (8 * off_size);
            }
            lcn = lcn.checked_add(delta)?;
            runs.push(Run {
                lcn: Some(u64::try_from(lcn).ok()?),
                clusters,
            });
            at += off_size;
        }
    }
}

/// The data runs of the unnamed `$DATA` attribute of a (fixed-up) record, with its real size.
/// Used on record 0 (`$MFT`) to learn where the table itself lives. `None` when absent, resident
/// or malformed.
#[must_use]
pub fn mft_extents(record: &[u8]) -> Option<(Vec<Run>, u64)> {
    let used = u32_at(record, 0x18)? as usize;
    let body = record.get(..used)?;
    let mut at = usize::from(u16_at(body, 0x14)?);
    loop {
        let kind = u32_at(body, at)?;
        if kind == ATTR_END {
            return None;
        }
        let len = u32_at(body, at + 4)? as usize;
        if len < 0x18 || at + len > body.len() {
            return None;
        }
        let attr = &body[at..at + len];
        if kind == ATTR_DATA && attr[8] != 0 && attr[9] == 0 {
            let runs_at = usize::from(u16_at(attr, 0x20)?);
            let size = u64_at(attr, 0x30)?;
            return Some((data_runs(attr.get(runs_at..)?)?, size));
        }
        at += len;
    }
}
