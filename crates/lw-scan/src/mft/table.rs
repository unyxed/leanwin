//! Turns parsed MFT records into the analyzer's [`Index`].
//!
//! Why it exists: the MFT stores a flat table (record number, parent record number, name). The
//! analyzer needs a tree with sizes, so this module collects every record, joins records that
//! extend one another, checks that each name's parent is really a live folder, and then lays the
//! tree out parent-before-child exactly as the walker's index requires. Anything that does not
//! add up (a name whose parent was reused, a record the parser rejected) is counted and left out,
//! not guessed at (S7), so the totals can be compared honestly with the walker's.

use crate::index::{CLOUD, DIR, Index, LINK, Node, Raw};
use crate::mft::record::Record;

/// The root folder is always record 5.
const ROOT: u32 = 5;
/// The record number of `$BadClus`.
const BAD_CLUSTERS: u64 = 8;
/// `FILE_ATTRIBUTE_REPARSE_POINT` and the cloud-placeholder bits (same rule as the walker).
const REPARSE: u32 = 0x400;
const CLOUD_BITS: u32 = 0x1000 | 0x4_0000 | 0x40_0000;

#[derive(Clone, Copy, Default)]
struct Slot {
    in_use: bool,
    is_dir: bool,
    seq: u16,
    attributes: u32,
    last_write: i64,
    size: u64,
    allocated: u64,
    extra: u64,
    has_data: bool,
}

#[derive(Clone, Copy)]
struct NameRef {
    record: u32,
    parent: u32,
    parent_seq: u16,
    start: u32,
    len: u16,
}

/// What building the index found wrong with the table.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Problems {
    /// Records the parser rejected as damaged.
    pub damaged: u64,
    /// Names whose parent folder is gone, reused or not a folder.
    pub orphans: u64,
    /// Space on disk of the files behind those names.
    pub orphan_bytes: u64,
    /// Names inside a link or cloud folder, which are listed but not entered.
    pub under_links: u64,
    /// Space on disk of the files behind those names.
    pub under_links_bytes: u64,
    /// Names inside a folder that was itself never reached.
    pub unreached: u64,
    /// Space on disk of the files behind those names.
    pub unreached_bytes: u64,
    /// Records whose attributes live in other records that could not be read (so their size is
    /// unknown and counted as zero).
    pub incomplete: u64,
}

/// All records of a volume, collected before the tree is built.
pub struct Table {
    slots: Vec<Slot>,
    names: Vec<NameRef>,
    arena: String,
    pending_list: Vec<bool>,
    /// What went wrong so far.
    pub problems: Problems,
}

impl Table {
    /// A table for a volume with `records` file records.
    #[must_use]
    pub fn new(records: usize) -> Table {
        Table {
            slots: vec![Slot::default(); records],
            names: Vec::new(),
            arena: String::new(),
            pending_list: vec![false; records],
            problems: Problems::default(),
        }
    }

    /// Counts a record the parser rejected as damaged.
    pub fn note_damaged(&mut self) {
        self.problems.damaged += 1;
    }

    /// Adds one parsed record. Extension records are merged into the record they extend.
    pub fn add(&mut self, number: u64, rec: &Record) {
        let owner = if rec.base == 0 { number } else { rec.base };
        let (Ok(n), Ok(o)) = (usize::try_from(number), usize::try_from(owner)) else {
            return;
        };
        if n >= self.slots.len() || o >= self.slots.len() {
            return;
        }
        if rec.base == 0 {
            let slot = &mut self.slots[o];
            slot.in_use = true;
            slot.is_dir = rec.is_dir;
            slot.seq = rec.sequence;
            slot.attributes = rec.attributes;
            slot.last_write = rec.last_write;
        }
        if rec.has_attribute_list && rec.base == 0 {
            self.pending_list[o] = true;
        }
        // `$BadClus` (record 8) holds a sparse stream as long as the whole volume that stores
        // nothing: it is bookkeeping, not space.
        if number != BAD_CLUSTERS {
            self.slots[o].extra += rec.extra_alloc;
        }
        if let Some(data) = rec.data {
            let slot = &mut self.slots[o];
            if !slot.has_data {
                slot.size = data.size;
                slot.allocated = data.allocated;
                slot.has_data = true;
            }
        }
        for name in &rec.names {
            let (Ok(parent), Ok(start), Ok(len)) = (
                u32::try_from(name.parent),
                u32::try_from(self.arena.len()),
                u16::try_from(name.name.len()),
            ) else {
                self.problems.damaged += 1;
                continue;
            };
            self.arena.push_str(&name.name);
            self.names.push(NameRef {
                record: u32::try_from(o).unwrap_or(u32::MAX),
                parent,
                parent_seq: name.parent_seq,
                start,
                len,
            });
        }
    }

    /// Builds the tree below `root_name` (such as `C:\`). Only names whose parent is a live folder
    /// are kept; links and cloud files are listed but their children are not entered.
    #[must_use]
    #[allow(clippy::too_many_lines)] // one pass over the table, clearer kept together
    pub fn into_index(mut self, root_name: &str, cancelled: bool) -> (Index, Problems) {
        // Records that depend on an attribute list but never got their data are incomplete.
        for (i, pending) in self.pending_list.iter().enumerate() {
            if *pending && self.slots[i].in_use && !self.slots[i].is_dir && !self.slots[i].has_data
            {
                self.problems.incomplete += 1;
            }
        }
        // Group the names by parent record (counting sort).
        let n = self.slots.len();
        let mut count = vec![0u32; n + 1];
        for r in &self.names {
            if (r.parent as usize) < n {
                count[r.parent as usize] += 1;
            }
        }
        let mut start = vec![0u32; n + 1];
        for i in 0..n {
            start[i + 1] = start[i] + count[i];
        }
        let mut fill = start.clone();
        let mut by_parent = vec![0u32; start[n] as usize];
        for (i, r) in self.names.iter().enumerate() {
            if (r.parent as usize) < n {
                by_parent[fill[r.parent as usize] as usize] = u32::try_from(i).unwrap_or(u32::MAX);
                fill[r.parent as usize] += 1;
            }
        }
        let mut raw = Raw {
            nodes: Vec::new(),
            names: String::new(),
            file_ids: Vec::new(),
        };
        let root_slot = self.slots[ROOT as usize];
        push(&mut raw, 0, root_name, DIR, 0, 0, root_slot.last_write, 0);
        // Breadth first, so a parent always has a smaller number than its children.
        let mut queue: Vec<(u32, u32)> = vec![(0, ROOT)]; // (node, record)
        let mut at = 0;
        let mut kept = vec![false; self.names.len()];
        let mut reached = vec![false; n];
        reached[ROOT as usize] = true;
        while at < queue.len() {
            let (node, record) = queue[at];
            at += 1;
            let parent_slot = self.slots[record as usize];
            let (a, b) = (
                start[record as usize] as usize,
                start[record as usize + 1] as usize,
            );
            for &name_idx in &by_parent[a..b] {
                let r = self.names[name_idx as usize];
                let child = self.slots[r.record as usize];
                if !child.in_use || r.record == record {
                    continue;
                }
                if !parent_slot.is_dir || parent_slot.seq != r.parent_seq {
                    continue;
                }
                kept[name_idx as usize] = true;
                reached[r.record as usize] = true;
                let mut flags = 0u8;
                if child.is_dir {
                    flags |= DIR;
                }
                if child.attributes & CLOUD_BITS != 0 {
                    flags |= CLOUD;
                } else if child.attributes & REPARSE != 0 {
                    flags |= LINK;
                }
                // A folder's name index and a file's extra streams are real space on disk.
                let (size, alloc) = if child.is_dir {
                    (0, child.extra)
                } else {
                    (child.size, child.allocated + child.extra)
                };
                let text = &self.arena[r.start as usize..r.start as usize + usize::from(r.len)];
                let Some(id) = push(
                    &mut raw,
                    node,
                    text,
                    flags,
                    size,
                    alloc,
                    child.last_write,
                    u128::from(r.record) + 1,
                ) else {
                    continue;
                };
                if child.is_dir && flags & (LINK | CLOUD) == 0 {
                    queue.push((id, r.record));
                }
            }
        }
        // A name that was never reached is an orphan (its folder is gone or was reused).
        for (i, r) in self.names.iter().enumerate() {
            let slot = self.slots[r.record as usize];
            if kept[i] || !slot.in_use || r.record == ROOT {
                continue;
            }
            let bytes = if slot.is_dir {
                0
            } else {
                slot.allocated + slot.extra
            };
            let parent = self.slots.get(r.parent as usize);
            let valid_parent =
                parent.is_some_and(|p| p.in_use && p.is_dir && p.seq == r.parent_seq);
            let p = &mut self.problems;
            if !valid_parent {
                p.orphans += 1;
                p.orphan_bytes += bytes;
            } else if reached[r.parent as usize] {
                p.under_links += 1;
                p.under_links_bytes += bytes;
            } else {
                p.unreached += 1;
                p.unreached_bytes += bytes;
            }
        }
        (Index::build(raw, cancelled), self.problems)
    }
}

#[allow(clippy::too_many_arguments)]
fn push(
    raw: &mut Raw,
    parent: u32,
    name: &str,
    flags: u8,
    size: u64,
    alloc: u64,
    mtime: i64,
    file_id: u128,
) -> Option<u32> {
    let id = u32::try_from(raw.nodes.len()).ok()?;
    let name_start = u32::try_from(raw.names.len()).ok()?;
    let name_len = u16::try_from(name.len()).ok()?;
    raw.names.push_str(name);
    raw.nodes.push(Node {
        parent,
        name_start,
        name_len,
        flags,
        size,
        alloc,
        mtime,
    });
    raw.file_ids.push(file_id);
    Some(id)
}
