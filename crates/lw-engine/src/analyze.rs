//! The analyzer, as the CLI and the TUI use it: scan a drive or folder, then ask questions.
//!
//! Why it exists: both front ends must show the same numbers. This module runs the scan
//! (`lw-scan`), compares a whole-drive result with what Windows says is used, and turns the index
//! into a plain, serializable summary. It only reads; deleting from the analyzer goes through
//! the Guard and the Executor like everything else.

use std::time::{Duration, Instant};

use lw_safety::ProtectedList;
use lw_scan::views::{biggest_children, by_category, by_extension, largest_files};
use lw_scan::{Control, Index, Options, ScanError, scan};
use serde::Serialize;

/// A finished scan plus what the machine says about the drive it was on.
#[derive(Debug)]
pub struct Analysis {
    /// The scan result.
    pub index: Index,
    /// How long the scan took.
    pub elapsed: Duration,
    /// Windows' own figures for the drive, when a whole drive was scanned.
    pub volume: Option<VolumeUse>,
    /// The protected list, so the screens can show a lock on what LeanWin never removes.
    pub protection: Option<ProtectedList>,
    /// How the disk was read: `mft` (the file table, administrator) or `walker` (folder by folder).
    pub method: &'static str,
    /// Why the faster `mft` method was not used, when it was wanted but could not be.
    pub note: Option<String>,
}

impl Analysis {
    /// Adds the protected list used to mark locked entries.
    #[must_use]
    pub fn with_protection(mut self, list: ProtectedList) -> Analysis {
        self.protection = Some(list);
        self
    }

    /// Why a user-approved removal of this entry would be refused, in plain words; `None` when it
    /// would not be (or when no list was attached). Purely lexical, so it is cheap enough to ask
    /// for every visible row.
    #[must_use]
    pub fn protection_of(&self, id: lw_scan::NodeId) -> Option<&'static str> {
        let list = self.protection.as_ref()?;
        crate::review::protection_of_text(list, &self.index.path(id))
    }
}

/// How full a drive is according to Windows, set against what the scan could count.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct VolumeUse {
    /// Size of the drive.
    pub total: u64,
    /// Free space.
    pub free: u64,
    /// `total - free`: what Windows says is in use.
    pub used: u64,
    /// `used - counted`: space in use that the scan cannot see (system metadata such as the MFT,
    /// shadow copies, folders this user may not open, and the page file when it is hidden).
    pub not_counted: u64,
    /// Space Windows keeps reserved for updates (only known when the file table was read).
    pub reserved: u64,
}

/// How to read the disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Method {
    /// The file table for a whole NTFS drive when allowed, otherwise the walker.
    #[default]
    Auto,
    /// Always folder by folder.
    Walker,
    /// The file table only; an error when it cannot be used.
    Mft,
}

/// Scans `path` (a full path such as `C:\` or `C:\Users`), choosing the method automatically.
pub fn analyze(path: &str, options: Options, control: &Control) -> Result<Analysis, ScanError> {
    analyze_with(path, Method::Auto, options, control)
}

/// Scans `path` with the given method.
pub fn analyze_with(
    path: &str,
    method: Method,
    options: Options,
    control: &Control,
) -> Result<Analysis, ScanError> {
    let started = Instant::now();
    let mut note = None;
    let mut used_method = "walker";
    let mut mft_index = None;
    let mut reserved = 0u64;
    if method != Method::Walker {
        match whole_drive(path) {
            Some(letter) => match lw_scan::mft::scan_volume(letter, control) {
                Ok(done) => {
                    reserved = done.reserved_bytes;
                    let p = done.problems;
                    if p != lw_scan::mft::table::Problems::default() {
                        let gib = |b: u64| lw_core::ByteSize(b).to_string();
                        note = Some(format!(
                            "File table: {} damaged records; {} names without a valid folder ({}); {} inside folders that could not be reached ({}); {} files with missing data.",
                            p.damaged,
                            p.orphans,
                            gib(p.orphan_bytes),
                            p.unreached,
                            gib(p.unreached_bytes),
                            p.incomplete
                        ));
                    }
                    mft_index = Some(done.index);
                    used_method = "mft";
                }
                Err(e) if method == Method::Mft => {
                    return Err(ScanError::Unavailable(e.to_string()));
                }
                Err(e) => note = Some(mft_reason(&e)),
            },
            None if method == Method::Mft => {
                return Err(ScanError::Unavailable(
                    "the file table can only be read for a whole drive, like C:".to_string(),
                ));
            }
            None => {}
        }
    }
    let index = match mft_index {
        Some(index) => index,
        None => scan(path, options, control)?,
    };
    let elapsed = started.elapsed();
    let volume = whole_drive(path).and_then(|letter| {
        let drive = lw_win::drives::fixed_drives()
            .ok()?
            .into_iter()
            .find(|d| d.letter == letter)?;
        let used = drive.total_bytes.saturating_sub(drive.free_bytes);
        Some(VolumeUse {
            total: drive.total_bytes,
            free: drive.free_bytes,
            used,
            not_counted: used
                .saturating_sub(index.stats().total_alloc)
                .saturating_sub(reserved),
            reserved,
        })
    });
    Ok(Analysis {
        index,
        elapsed,
        volume,
        protection: None,
        method: used_method,
        note,
    })
}

/// Plain words for why the file table was not used.
fn mft_reason(e: &lw_scan::mft::MftError) -> String {
    match e {
        lw_scan::mft::MftError::Volume(w) if w.hresult == lw_win::WinError::ACCESS_DENIED => {
            "Run LeanWin as administrator to read the file table: it is much faster and sees more."
                .to_string()
        }
        other => {
            format!("The file table could not be used ({other}), so folders were read one by one.")
        }
    }
}

/// The drive letter when `path` is exactly a drive root like `C:\`.
fn whole_drive(path: &str) -> Option<char> {
    let b = path.as_bytes();
    (b.len() <= 3 && b.len() >= 2 && b[1] == b':' && (b.len() == 2 || b[2] == b'\\'))
        .then(|| char::from(b[0].to_ascii_uppercase()))
}

/// One line of a summary list.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Entry {
    /// Name (first level) or full path (largest files).
    pub name: String,
    /// Space on disk.
    pub alloc: u64,
    /// Logical size.
    pub size: u64,
    /// Files below it (1 for a file).
    pub files: u64,
    /// True for folders.
    pub is_dir: bool,
}

/// Space used by a group of files.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Group {
    /// Category or extension.
    pub label: String,
    /// Files in it.
    pub files: u64,
    /// Space on disk.
    pub alloc: u64,
}

/// Totals of the scan.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct Totals {
    /// Files seen.
    pub files: u64,
    /// Folders seen.
    pub dirs: u64,
    /// Space on disk, hard links once.
    pub alloc: u64,
    /// Logical size, hard links once.
    pub size: u64,
    /// Folders that could not be read.
    pub unreadable: u64,
    /// Links listed but not entered.
    pub links: u64,
    /// Cloud placeholders (counted by their on-disk size only).
    pub cloud: u64,
    /// True when the scan was stopped early.
    pub cancelled: bool,
}

/// Everything the `analyze` command prints.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Summary {
    /// The scanned folder, with its real spelling.
    pub root: String,
    /// Scan time in milliseconds.
    pub elapsed_ms: u64,
    /// How the disk was read: `mft` or `walker`.
    pub method: &'static str,
    /// The most memory the program has used so far, in bytes (0 if unknown).
    pub peak_memory_bytes: u64,
    /// Why the faster file-table method was not used, if it was wanted.
    pub note: Option<String>,
    /// Totals.
    pub totals: Totals,
    /// Windows' figures, for a whole drive.
    pub volume: Option<VolumeUse>,
    /// The root's children, biggest first.
    pub top_level: Vec<Entry>,
    /// The biggest files, biggest first.
    pub largest: Vec<Entry>,
    /// Space by kind of file.
    pub by_type: Vec<Group>,
    /// Space by extension (top 15).
    pub by_extension: Vec<Group>,
}

/// Builds the summary, with at most `top` rows in each list.
#[must_use]
pub fn summarize(analysis: &Analysis, top: usize) -> Summary {
    let index = &analysis.index;
    let stats = index.stats();
    let entry = |id| {
        let info = index.info(id);
        (info, index.name(id).to_string())
    };
    let top_level = biggest_children(index, index.root())
        .into_iter()
        .take(top)
        .map(|id| {
            let (info, name) = entry(id);
            Entry {
                name,
                alloc: info.total_alloc,
                size: info.total_size,
                files: info.files,
                is_dir: info.is_dir,
            }
        })
        .collect();
    let largest = largest_files(index, top, None, None)
        .into_iter()
        .map(|id| {
            let info = index.info(id);
            Entry {
                name: index.path(id),
                alloc: info.alloc,
                size: info.size,
                files: 1,
                is_dir: false,
            }
        })
        .collect();
    let group = |r: lw_scan::views::TypeRow| Group {
        label: r.label,
        files: r.files,
        alloc: r.alloc,
    };
    Summary {
        root: index.path(index.root()),
        elapsed_ms: u64::try_from(analysis.elapsed.as_millis()).unwrap_or(u64::MAX),
        method: analysis.method,
        peak_memory_bytes: lw_win::process::peak_memory_bytes(),
        note: analysis.note.clone(),
        totals: Totals {
            files: stats.files,
            dirs: stats.dirs,
            alloc: stats.total_alloc,
            size: stats.total_size,
            unreadable: stats.unreadable,
            links: stats.links,
            cloud: stats.cloud,
            cancelled: stats.cancelled,
        },
        volume: analysis.volume,
        top_level,
        largest,
        by_type: by_category(index).into_iter().map(group).collect(),
        by_extension: by_extension(index, 15).into_iter().map(group).collect(),
    }
}
