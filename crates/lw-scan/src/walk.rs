//! The parallel directory walker (no administrator rights needed).
//!
//! Why it exists: it is the analyzer's always-available scan path, and the reference the NTFS
//! MFT reader is checked against. Worker threads take folders from a shared stack, list each one
//! with a single bulk call (`lw_win::enumerate`), and add the entries to the index in one short
//! step per folder. Links and cloud placeholders are listed but never entered (S4, S14): a
//! placeholder is never opened, so nothing is downloaded. Folders Windows refuses to list are
//! marked unreadable and counted, not guessed at (S7).

use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};

use lw_win::WinError;
use lw_win::enumerate::{DirEntry, read_dir};
use lw_win::fs::open_query;

use crate::index::{CLOUD, DIR, Index, LINK, Node, Raw, UNREADABLE};

/// How a scan is run.
#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    /// Worker threads. 0 picks a number from the machine.
    pub threads: usize,
}

/// Live progress and the cancel switch, shared with whoever started the scan.
#[derive(Debug, Default)]
pub struct Control {
    cancel: AtomicBool,
    files: AtomicU64,
    dirs: AtomicU64,
    bytes: AtomicU64,
    current: Mutex<String>,
}

impl Control {
    /// A fresh control, not cancelled.
    #[must_use]
    pub fn new() -> Control {
        Control::default()
    }

    /// Asks the scan to stop as soon as possible. The scan then returns what it has.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// True once [`Self::cancel`] was called.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// Files found so far.
    #[must_use]
    pub fn files(&self) -> u64 {
        self.files.load(Ordering::Relaxed)
    }

    /// Folders read so far.
    #[must_use]
    pub fn dirs(&self) -> u64 {
        self.dirs.load(Ordering::Relaxed)
    }

    /// Space on disk found so far (hard links not yet merged, so it can run a little high).
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.bytes.load(Ordering::Relaxed)
    }

    /// Adds to the progress counters (used by the MFT reader).
    pub(crate) fn add_progress(&self, files: u64, dirs: u64, bytes: u64) {
        self.files.fetch_add(files, Ordering::Relaxed);
        self.dirs.fetch_add(dirs, Ordering::Relaxed);
        self.bytes.fetch_add(bytes, Ordering::Relaxed);
    }

    /// The folder most recently read.
    #[must_use]
    pub fn current(&self) -> String {
        lock(&self.current).clone()
    }
}

/// Why a scan could not start or finish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanError {
    /// The path is not a plain `X:\...` path.
    BadPath(String),
    /// The root cannot be opened or listed.
    Root(WinError),
    /// The root is a link, so scanning it would follow the link (S4).
    RootIsLink,
    /// The root is a file, not a folder.
    RootIsFile,
    /// The disk holds more entries than the index can number.
    TooBig,
    /// The requested method cannot be used here.
    Unavailable(String),
}

impl fmt::Display for ScanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScanError::BadPath(p) => write!(f, "'{p}' is not a full path like C:\\Users"),
            ScanError::Root(e) => write!(f, "cannot read the folder: {e}"),
            ScanError::RootIsLink => write!(f, "that folder is a link, and links are not followed"),
            ScanError::RootIsFile => write!(f, "that is a file, not a folder"),
            ScanError::TooBig => write!(f, "too many files to index"),
            ScanError::Unavailable(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for ScanError {}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // A poisoned lock only means another worker panicked; the data is still plain records.
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct Shared {
    raw: Raw,
    stack: Vec<(u32, String)>,
    /// Folders on the stack plus folders being listed right now.
    pending: usize,
    too_big: bool,
}

struct Walk<'a> {
    state: Mutex<Shared>,
    wake: Condvar,
    control: &'a Control,
}

/// Scans `root` (a full path such as `C:\Users`) and returns the index. Cancelling returns what
/// was found so far, with `stats().cancelled` set.
pub fn scan(root: &str, options: Options, control: &Control) -> Result<Index, ScanError> {
    let bytes = root.as_bytes();
    if bytes.len() < 3 || bytes[1] != b':' || bytes[2] != b'\\' || !bytes[0].is_ascii_alphabetic() {
        return Err(ScanError::BadPath(root.to_string()));
    }
    let handle = open_query(root).map_err(ScanError::Root)?;
    let facts = handle.facts().map_err(ScanError::Root)?;
    if facts.is_reparse_point() {
        return Err(ScanError::RootIsLink);
    }
    if !facts.is_dir {
        return Err(ScanError::RootIsFile);
    }
    let real = handle.final_path().map_err(ScanError::Root)?.into_string();
    drop(handle);

    let mut raw = Raw {
        nodes: Vec::new(),
        names: String::new(),
        file_ids: Vec::new(),
    };
    push_node(&mut raw, 0, &real, DIR, 0, 0, facts.last_write, 0).ok_or(ScanError::TooBig)?;
    let walk = Walk {
        state: Mutex::new(Shared {
            raw,
            stack: vec![(0, real)],
            pending: 1,
            too_big: false,
        }),
        wake: Condvar::new(),
        control,
    };
    let threads = if options.threads == 0 {
        std::thread::available_parallelism()
            .map_or(4, std::num::NonZero::get)
            .clamp(2, 16)
    } else {
        options.threads
    };
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| walk.work());
        }
    });
    let shared = walk
        .state
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if shared.too_big {
        return Err(ScanError::TooBig);
    }
    Ok(Index::build(shared.raw, control.is_cancelled()))
}

#[allow(clippy::too_many_arguments)]
fn push_node(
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

impl Walk<'_> {
    fn work(&self) {
        loop {
            let task = {
                let mut state = lock(&self.state);
                loop {
                    if self.control.is_cancelled() || state.too_big {
                        // Nothing more will be added; let every waiting worker leave.
                        state.pending = 0;
                        state.stack.clear();
                        self.wake.notify_all();
                        return;
                    }
                    if let Some(task) = state.stack.pop() {
                        break task;
                    }
                    if state.pending == 0 {
                        self.wake.notify_all();
                        return;
                    }
                    state = self
                        .wake
                        .wait(state)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                }
            };
            let (id, path) = task;
            let mut entries = Vec::new();
            let listed = read_dir(&path, |e| entries.push(e));
            lock(&self.control.current).clone_from(&path);
            self.control.dirs.fetch_add(1, Ordering::Relaxed);
            self.finish(id, &path, listed, entries);
        }
    }

    fn finish(&self, dir: u32, path: &str, listed: Result<(), WinError>, entries: Vec<DirEntry>) {
        let mut state = lock(&self.state);
        if listed.is_err() {
            // Entries read before the failure are dropped: a half-listed folder would look
            // complete. The folder is marked unreadable instead (S7).
            state.raw.nodes[dir as usize].flags |= UNREADABLE;
        } else {
            let mut files = 0u64;
            let mut bytes = 0u64;
            for entry in entries {
                let mut flags = 0u8;
                let link = entry.is_reparse_point();
                let cloud = entry.is_cloud_placeholder();
                if entry.is_dir() {
                    flags |= DIR;
                }
                if cloud {
                    flags |= CLOUD;
                } else if link {
                    flags |= LINK;
                }
                let alloc = if entry.is_dir() { 0 } else { entry.allocated };
                let size = if entry.is_dir() { 0 } else { entry.size };
                let Some(id) = push_node(
                    &mut state.raw,
                    dir,
                    &entry.name,
                    flags,
                    size,
                    alloc,
                    entry.last_write,
                    entry.file_id,
                ) else {
                    state.too_big = true;
                    break;
                };
                if !entry.is_dir() {
                    files += 1;
                    bytes += alloc;
                }
                // Only plain folders are entered. A name that is not valid text could not be
                // turned back into a path, so that folder is left unread and counted.
                if entry.is_dir() && !link && !cloud {
                    if entry.lossy {
                        state.raw.nodes[id as usize].flags |= UNREADABLE;
                    } else {
                        let child = if path.ends_with('\\') {
                            format!("{path}{}", entry.name)
                        } else {
                            format!("{path}\\{}", entry.name)
                        };
                        state.stack.push((id, child));
                        state.pending += 1;
                    }
                }
            }
            self.control.files.fetch_add(files, Ordering::Relaxed);
            self.control.bytes.fetch_add(bytes, Ordering::Relaxed);
        }
        state.pending = state.pending.saturating_sub(1);
        self.wake.notify_all();
    }
}
