//! The analyzer's in-memory index: one compact record per file or folder.
//!
//! Why it exists: the tree, largest-files, by-type and treemap views all read the same scan
//! result, and a disk can hold millions of entries. Records live in flat arrays (parent as a
//! number, names packed into one string, children as offsets), which keeps each entry to well
//! under the 150 bytes `ARCHITECTURE.md` section 6 budgets. Building the index also settles two
//! accuracy questions in one deterministic place:
//!
//! * **Hard links** (the same file under several names, as in WinSxS and System32) are counted
//!   once. Of the names seen, the one with the smallest path (compared ignoring case) carries the
//!   size, so the result never depends on thread timing. The others show "also linked from N
//!   places" and count as zero.
//! * **Totals** per folder are summed bottom-up after the scan, so every view agrees.

use std::cmp::Ordering;
use std::collections::HashMap;

/// Position of an entry in the index. Entry 0 is always the scan root.
pub type NodeId = u32;

/// The entry is a folder.
pub const DIR: u8 = 1;
/// The entry is a link (symlink, junction, mount point). Shown, never followed (S4).
pub const LINK: u8 = 2;
/// The entry is a cloud placeholder; only its on-disk size is counted (S14).
pub const CLOUD: u8 = 4;
/// The folder could not be read, so its contents are unknown.
pub const UNREADABLE: u8 = 8;
/// A hard link whose size is counted under another name.
pub const LINK_COPY: u8 = 16;

/// One record, as stored.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Node {
    pub parent: u32,
    pub name_start: u32,
    pub name_len: u16,
    pub flags: u8,
    pub size: u64,
    pub alloc: u64,
    pub mtime: i64,
}

/// What a view needs to know about one entry.
#[allow(clippy::struct_excessive_bools)] // independent yes/no facts, read by name
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Info {
    /// True for folders.
    pub is_dir: bool,
    /// True for symlinks, junctions and mount points.
    pub is_link: bool,
    /// True for cloud placeholders.
    pub is_cloud: bool,
    /// True when a folder could not be read.
    pub unreadable: bool,
    /// Logical size of this entry alone, as listed (0 for folders).
    pub size: u64,
    /// Space on disk counted for this entry alone (0 for folders and for repeated hard links).
    pub alloc: u64,
    /// Logical size of everything below, counting hard links once.
    pub total_size: u64,
    /// Space on disk of everything below, counting hard links once.
    pub total_alloc: u64,
    /// Number of files below (a file itself counts as 1; repeated hard links count too).
    pub files: u64,
    /// Last write time as Windows `FILETIME` ticks.
    pub mtime: i64,
    /// True when this name is a repeated hard link whose size is counted under another name.
    pub link_copy: bool,
    /// How many names (seen in this scan) point at the same file; 1 when it is not hard-linked.
    pub names: u32,
}

/// Totals for the whole scan.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    /// Files seen (links and placeholders included).
    pub files: u64,
    /// Folders seen, the root included.
    pub dirs: u64,
    /// Space on disk of everything counted, hard links once.
    pub total_alloc: u64,
    /// Logical size of everything counted, hard links once.
    pub total_size: u64,
    /// Folders that could not be read.
    pub unreadable: u64,
    /// Links that were listed but not entered.
    pub links: u64,
    /// Cloud placeholders (listed with their on-disk size only).
    pub cloud: u64,
    /// True when the scan was cancelled before it finished, so the numbers are partial.
    pub cancelled: bool,
}

/// The finished scan result.
#[derive(Debug)]
pub struct Index {
    pub(crate) nodes: Vec<Node>,
    pub(crate) names: String,
    /// `child_start[i]..child_start[i + 1]` indexes `child_list` for entry `i`.
    child_start: Vec<u32>,
    child_list: Vec<u32>,
    total_alloc: Vec<u64>,
    total_size: Vec<u64>,
    files: Vec<u32>,
    /// Names pointing at the same file, for entries that are hard-linked at all.
    link_names: HashMap<u32, u32>,
    stats: Stats,
}

/// A record plus its file ID, while the scan is still running.
pub(crate) struct Raw {
    pub nodes: Vec<Node>,
    pub names: String,
    pub file_ids: Vec<u128>,
}

impl Index {
    /// Builds the index from raw records. `cancelled` is carried into [`Stats`].
    pub(crate) fn build(raw: Raw, cancelled: bool) -> Index {
        let Raw {
            nodes,
            names,
            file_ids,
        } = raw;
        let mut index = Index {
            nodes,
            names,
            child_start: Vec::new(),
            child_list: Vec::new(),
            total_alloc: Vec::new(),
            total_size: Vec::new(),
            files: Vec::new(),
            link_names: HashMap::new(),
            stats: Stats {
                cancelled,
                ..Stats::default()
            },
        };
        index.link_children();
        index.settle_hard_links(&file_ids);
        index.sum_up();
        index
    }

    fn link_children(&mut self) {
        let n = self.nodes.len();
        let mut counts = vec![0u32; n + 1];
        for node in self.nodes.iter().skip(1) {
            counts[node.parent as usize] += 1;
        }
        let mut start = Vec::with_capacity(n + 1);
        let mut running = 0u32;
        for c in &counts[..n] {
            start.push(running);
            running += c;
        }
        start.push(running);
        let mut fill = start.clone();
        let mut list = vec![0u32; running as usize];
        for (i, node) in self.nodes.iter().enumerate().skip(1) {
            let slot = &mut fill[node.parent as usize];
            list[*slot as usize] = u32::try_from(i).unwrap_or(u32::MAX);
            *slot += 1;
        }
        // Sorted by name (ignoring case) so every view lists children the same way.
        for i in 0..n {
            let (a, b) = (start[i] as usize, start[i + 1] as usize);
            list[a..b].sort_by(|x, y| {
                cmp_ignore_case(self.name(*x), self.name(*y)).then_with(|| x.cmp(y))
            });
        }
        self.child_start = start;
        self.child_list = list;
    }

    /// Finds files reachable under several names and picks, deterministically, the one name that
    /// carries the size.
    fn settle_hard_links(&mut self, file_ids: &[u128]) {
        let mut order: Vec<u32> = (0..u32::try_from(self.nodes.len()).unwrap_or(u32::MAX))
            .filter(|i| file_ids[*i as usize] != 0 && self.nodes[*i as usize].flags & DIR == 0)
            .collect();
        order.sort_unstable_by_key(|i| file_ids[*i as usize]);
        let mut at = 0;
        while at < order.len() {
            let id = file_ids[order[at] as usize];
            let mut end = at + 1;
            while end < order.len() && file_ids[order[end] as usize] == id {
                end += 1;
            }
            if end - at > 1 {
                let group = &order[at..end];
                let winner = group
                    .iter()
                    .copied()
                    .min_by(|a, b| cmp_ignore_case(&self.path(*a), &self.path(*b)))
                    .unwrap_or(group[0]);
                let count = u32::try_from(group.len()).unwrap_or(u32::MAX);
                for member in group {
                    self.link_names.insert(*member, count);
                    if *member != winner {
                        self.nodes[*member as usize].flags |= LINK_COPY;
                    }
                }
            }
            at = end;
        }
    }

    fn sum_up(&mut self) {
        let n = self.nodes.len();
        let mut alloc = vec![0u64; n];
        let mut size = vec![0u64; n];
        let mut files = vec![0u32; n];
        let mut stats = self.stats;
        for i in (0..n).rev() {
            let node = self.nodes[i];
            let counted = node.flags & LINK_COPY == 0;
            if node.flags & DIR != 0 {
                stats.dirs += 1;
                if node.flags & UNREADABLE != 0 {
                    stats.unreadable += 1;
                }
            } else {
                files[i] += 1;
                stats.files += 1;
            }
            if node.flags & LINK != 0 {
                stats.links += 1;
            }
            if node.flags & CLOUD != 0 {
                stats.cloud += 1;
            }
            if counted {
                alloc[i] += node.alloc;
                size[i] += node.size;
            }
            if i > 0 {
                let p = node.parent as usize;
                alloc[p] += alloc[i];
                size[p] += size[i];
                files[p] = files[p].saturating_add(files[i]);
            }
        }
        stats.total_alloc = alloc.first().copied().unwrap_or(0);
        stats.total_size = size.first().copied().unwrap_or(0);
        self.total_alloc = alloc;
        self.total_size = size;
        self.files = files;
        self.stats = stats;
    }

    /// Number of entries, the root included.
    #[must_use]
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// True when nothing was recorded (never the case for a finished scan: the root is entry 0).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Totals for the whole scan.
    #[must_use]
    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// The scan root.
    #[must_use]
    pub fn root(&self) -> NodeId {
        0
    }

    /// The entry's name (for the root, its full path).
    #[must_use]
    pub fn name(&self, id: NodeId) -> &str {
        let n = &self.nodes[id as usize];
        let start = n.name_start as usize;
        &self.names[start..start + usize::from(n.name_len)]
    }

    /// The entry's folder, or `None` for the root.
    #[must_use]
    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        (id != 0).then(|| self.nodes[id as usize].parent)
    }

    /// The entry's children, sorted by name (ignoring case).
    #[must_use]
    pub fn children(&self, id: NodeId) -> &[NodeId] {
        let (a, b) = (
            self.child_start[id as usize] as usize,
            self.child_start[id as usize + 1] as usize,
        );
        &self.child_list[a..b]
    }

    /// The full path of an entry.
    #[must_use]
    pub fn path(&self, id: NodeId) -> String {
        let mut parts = Vec::new();
        let mut at = id;
        while let Some(p) = self.parent(at) {
            parts.push(self.name(at));
            at = p;
        }
        let mut out = self.name(0).trim_end_matches('\\').to_string();
        for part in parts.iter().rev() {
            out.push('\\');
            out.push_str(part);
        }
        if id == 0 && out.ends_with(':') {
            out.push('\\');
        }
        out
    }

    /// What the views need to know about one entry.
    #[must_use]
    pub fn info(&self, id: NodeId) -> Info {
        let n = &self.nodes[id as usize];
        let copy = n.flags & LINK_COPY != 0;
        Info {
            is_dir: n.flags & DIR != 0,
            is_link: n.flags & LINK != 0,
            is_cloud: n.flags & CLOUD != 0,
            unreadable: n.flags & UNREADABLE != 0,
            size: n.size,
            alloc: if copy { 0 } else { n.alloc },
            total_size: self.total_size[id as usize],
            total_alloc: self.total_alloc[id as usize],
            files: u64::from(self.files[id as usize]),
            mtime: n.mtime,
            link_copy: copy,
            names: self.link_names.get(&id).copied().unwrap_or(1),
        }
    }
}

impl Index {
    /// Builds an index from a list of files without touching any disk: `(path below the root,
    /// size, size on disk)`. Folders are created as needed. For tests and screens that need a
    /// believable, deterministic scan result; real scans come from [`crate::scan`].
    #[must_use]
    pub fn synthetic(root: &str, files: &[(&str, u64, u64)]) -> Index {
        let mut raw = Raw {
            nodes: Vec::new(),
            names: String::new(),
            file_ids: Vec::new(),
        };
        let add = |raw: &mut Raw, parent: u32, name: &str, flags: u8, size: u64, alloc: u64| {
            let id = u32::try_from(raw.nodes.len()).unwrap_or(u32::MAX);
            raw.nodes.push(Node {
                parent,
                name_start: u32::try_from(raw.names.len()).unwrap_or(u32::MAX),
                name_len: u16::try_from(name.len()).unwrap_or(u16::MAX),
                flags,
                size,
                alloc,
                mtime: 0,
            });
            raw.names.push_str(name);
            raw.file_ids.push(0);
            id
        };
        add(&mut raw, 0, root, DIR, 0, 0);
        let mut folders: HashMap<String, u32> = HashMap::new();
        for (path, size, alloc) in files {
            let mut parent = 0u32;
            let mut so_far = String::new();
            let parts: Vec<&str> = path.split('\\').collect();
            for (i, part) in parts.iter().enumerate() {
                if i + 1 == parts.len() {
                    add(&mut raw, parent, part, 0, *size, *alloc);
                } else {
                    so_far.push('\\');
                    so_far.push_str(part);
                    parent = *folders
                        .entry(so_far.clone())
                        .or_insert_with(|| add(&mut raw, parent, part, DIR, 0, 0));
                }
            }
        }
        Index::build(raw, false)
    }
}

/// Compares two names the way users expect to see them listed: case does not matter.
pub(crate) fn cmp_ignore_case(a: &str, b: &str) -> Ordering {
    a.chars()
        .flat_map(char::to_lowercase)
        .cmp(b.chars().flat_map(char::to_lowercase))
}
