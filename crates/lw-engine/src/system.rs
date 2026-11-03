//! The read-only report on Windows-managed storage (the System screen, `leanwin system`).
//!
//! Why it exists: before anyone is offered a system cleanup they should see, in plain terms, what
//! each Windows storage area is using and whether a cleanup would make sense. This module asks
//! Windows' own tools only fixed, read-only questions, feeds the answers to the strict parsers in
//! `lw-features`, and measures a few files and folders. It changes nothing.
//!
//! Every section is one of three things: a reading, "needs administrator rights", or "could not
//! be read" with a reason. A figure that could not be read is never shown as zero (S7). The
//! questions and the file sizes are injected (`Spawner`, `FsProbe`), so every case is tested with
//! fakes and the real captured outputs.

use lw_exec::{Spawner, SystemSpawner, run_query};
pub use lw_features::system::drivers::DriverPackage;
use lw_features::system::drivers::{older_versions, parse_driver_list};
use lw_features::system::shadows::{
    CopyCounts, ShadowStorage, count_shadow_copies, parse_shadow_storage,
};
pub use lw_features::system::store::StoreReport;
use lw_features::system::store::parse_store_report;
use lw_safety::QueryOp;
use lw_win::enumerate::read_dir;
use lw_win::known::{KnownFolder, known_folder};
use lw_win::process::is_elevated;

/// One part of the report.
#[derive(Debug, Clone, PartialEq)]
pub enum Section<T> {
    /// Read successfully.
    Ready(T),
    /// Windows lets only administrators ask this question, and LeanWin is not elevated.
    NeedsAdmin,
    /// The answer could not be read; the reason is in plain words.
    Unreadable(String),
}

/// What the driver store holds.
#[derive(Debug, Clone, PartialEq)]
pub struct DriverSummary {
    /// How many third-party driver packages are installed.
    pub total: usize,
    /// The ones that are older copies of a driver with a newer version installed.
    pub older: Vec<DriverPackage>,
}

/// What the restore points use.
#[derive(Debug, Clone, PartialEq)]
pub struct RestoreSummary {
    /// Storage use per protected drive.
    pub storage: Vec<ShadowStorage>,
    /// Restore point counts per drive.
    pub copies: CopyCounts,
    /// Drives where the oldest restore point could be offered for deletion.
    pub deletable_drives: Vec<char>,
}

/// Sizes of the paging files, when they exist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PagefileInfo {
    /// `pagefile.sys`.
    pub pagefile: Option<u64>,
    /// `swapfile.sys`.
    pub swapfile: Option<u64>,
}

/// Everything the System screen shows.
#[derive(Debug, Clone, PartialEq)]
pub struct SystemReport {
    /// The component store (WinSxS), as Windows' own report gives it.
    pub store: Section<StoreReport>,
    /// Driver packages.
    pub drivers: Section<DriverSummary>,
    /// Restore points.
    pub restore: Section<RestoreSummary>,
    /// Size of the hibernation file; `None` when there is none.
    pub hibernation: Section<Option<u64>>,
    /// The paging files.
    pub pagefile: Section<PagefileInfo>,
    /// Leftovers of an earlier Windows version, with their sizes.
    pub upgrade_leftovers: Section<Vec<(String, u64)>>,
    /// Size of the installer package cache; `None` when there is none.
    pub package_cache: Section<Option<u64>>,
    /// The drive Windows is installed on (the only one a restore point deletion is planned for
    /// without administrator rights).
    pub system_drive: char,
}

/// Where things are on this PC.
#[derive(Debug, Clone)]
pub struct SystemPaths {
    /// The drive Windows is installed on.
    pub system_drive: char,
    /// The ProgramData folder.
    pub program_data: String,
}

/// Measures files and folders. `Ok(None)` means it does not exist; an `Err` means it exists or
/// might, but could not be measured.
pub trait FsProbe {
    /// Disk space used by the file, or by everything inside the folder, without following links.
    fn size_of(&self, path: &str) -> Result<Option<u64>, String>;
}

/// The report for this PC, using Windows' real tools (read-only questions only).
pub fn report_this_pc() -> Result<SystemReport, String> {
    let spawner = SystemSpawner::new().map_err(|e| e.to_string())?;
    let windows = known_folder(KnownFolder::Windows).map_err(|e| e.to_string())?;
    let program_data = known_folder(KnownFolder::ProgramData).map_err(|e| e.to_string())?;
    let system_drive = windows
        .chars()
        .next()
        .filter(char::is_ascii_alphabetic)
        .map(|c| c.to_ascii_uppercase())
        .ok_or_else(|| "Windows did not say which drive it is on.".to_string())?;
    // If we cannot tell, assume not elevated: the safe answer is "needs administrator rights".
    let elevated = is_elevated().unwrap_or(false);
    Ok(gather(
        &spawner,
        &RealFs,
        &SystemPaths {
            system_drive,
            program_data,
        },
        elevated,
    ))
}

/// Gathers the report. `elevated` says whether LeanWin has administrator rights.
pub fn gather(
    spawner: &dyn Spawner,
    fs: &dyn FsProbe,
    paths: &SystemPaths,
    elevated: bool,
) -> SystemReport {
    let drive = paths.system_drive;
    let left = ["Windows.old", "$WINDOWS.~BT", "$WINDOWS.~WS"];
    SystemReport {
        store: if elevated {
            store_section(spawner)
        } else {
            Section::NeedsAdmin
        },
        drivers: drivers_section(spawner),
        restore: if elevated {
            restore_section(spawner)
        } else {
            Section::NeedsAdmin
        },
        hibernation: measured(fs, &format!("{drive}:\\hiberfil.sys")),
        pagefile: pagefile_section(fs, drive),
        upgrade_leftovers: leftovers_section(fs, drive, &left),
        package_cache: measured(fs, &format!("{}\\Package Cache", paths.program_data)),
        system_drive: drive,
    }
}

fn answer(spawner: &dyn Spawner, query: QueryOp) -> Result<String, String> {
    run_query(spawner, query)
        .map(|r| r.text)
        .map_err(|_| "Windows' tool could not be started.".to_string())
}

pub(crate) fn store_section(spawner: &dyn Spawner) -> Section<StoreReport> {
    match answer(spawner, QueryOp::ComponentStore) {
        Ok(text) => parse_store_report(&text)
            .map_or_else(|e| Section::Unreadable(e.to_string()), Section::Ready),
        Err(why) => Section::Unreadable(why),
    }
}

fn drivers_section(spawner: &dyn Spawner) -> Section<DriverSummary> {
    let text = match answer(spawner, QueryOp::DriverList) {
        Ok(text) => text,
        Err(why) => return Section::Unreadable(why),
    };
    match parse_driver_list(&text) {
        Ok(drivers) => Section::Ready(DriverSummary {
            total: drivers.len(),
            older: older_versions(&drivers).into_iter().cloned().collect(),
        }),
        Err(e) => Section::Unreadable(e.to_string()),
    }
}

pub(crate) fn restore_section(spawner: &dyn Spawner) -> Section<RestoreSummary> {
    let (storage_text, copies_text) = match (
        answer(spawner, QueryOp::ShadowStorage),
        answer(spawner, QueryOp::ShadowCopies),
    ) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(why), _) | (_, Err(why)) => return Section::Unreadable(why),
    };
    let copies = match count_shadow_copies(&copies_text) {
        Ok(copies) => copies,
        Err(e) => return Section::Unreadable(e.to_string()),
    };
    let storage = match parse_shadow_storage(&storage_text) {
        Ok(storage) => storage,
        // "Nothing to list" reads as an error to the strict storage parser; with no copies
        // either, that is simply a PC without restore points.
        Err(_) if copies.total() == 0 => Vec::new(),
        Err(e) => return Section::Unreadable(e.to_string()),
    };
    let deletable_drives = storage
        .iter()
        .map(|s| s.drive)
        .filter(|d| copies.may_delete_oldest(*d))
        .collect();
    Section::Ready(RestoreSummary {
        storage,
        copies,
        deletable_drives,
    })
}

fn measured(fs: &dyn FsProbe, path: &str) -> Section<Option<u64>> {
    match fs.size_of(path) {
        Ok(size) => Section::Ready(size),
        Err(why) => Section::Unreadable(why),
    }
}

fn pagefile_section(fs: &dyn FsProbe, drive: char) -> Section<PagefileInfo> {
    let page = fs.size_of(&format!("{drive}:\\pagefile.sys"));
    let swap = fs.size_of(&format!("{drive}:\\swapfile.sys"));
    match (page, swap) {
        (Ok(pagefile), Ok(swapfile)) => Section::Ready(PagefileInfo { pagefile, swapfile }),
        (Err(why), _) | (_, Err(why)) => Section::Unreadable(why),
    }
}

fn leftovers_section(fs: &dyn FsProbe, drive: char, names: &[&str]) -> Section<Vec<(String, u64)>> {
    let mut found = Vec::new();
    for name in names {
        match fs.size_of(&format!("{drive}:\\{name}")) {
            Ok(Some(size)) => found.push(((*name).to_string(), size)),
            Ok(None) => {}
            Err(why) => return Section::Unreadable(why),
        }
    }
    Section::Ready(found)
}

/// The real file system. Reads only, never follows links, and never shows a partial total as if
/// it were complete: a folder it cannot fully list is an error.
#[derive(Debug, Default)]
pub struct RealFs;

/// Deepest folder nesting the measurer will follow before giving up.
const MAX_DEPTH: usize = 128;

impl FsProbe for RealFs {
    fn size_of(&self, path: &str) -> Result<Option<u64>, String> {
        let trimmed = path.trim_end_matches('\\');
        let Some((parent, name)) = trimmed.rsplit_once('\\') else {
            return Err("The path is not valid.".to_string());
        };
        // `C:` + `\hiberfil.sys` splits as ("C:", "hiberfil.sys"); list the drive root.
        let parent = if parent.ends_with(':') {
            format!("{parent}\\")
        } else {
            parent.to_string()
        };
        let mut entry = None;
        let listed = read_dir(&parent, |e| {
            if e.name.eq_ignore_ascii_case(name) {
                entry = Some(e);
            }
        });
        match listed {
            Ok(()) => {}
            Err(e) if e.is_not_found() => return Ok(None),
            Err(e) => return Err(format!("Windows would not list a folder ({e}).")),
        }
        match entry {
            None => Ok(None),
            Some(e) if e.is_reparse_point() => Ok(Some(0)),
            Some(e) if e.is_dir() => folder_total(trimmed, 0).map(Some),
            Some(e) => Ok(Some(e.allocated)),
        }
    }
}

fn folder_total(path: &str, depth: usize) -> Result<u64, String> {
    if depth > MAX_DEPTH {
        return Err("A folder is nested too deeply to measure.".to_string());
    }
    let mut files = 0u64;
    let mut subfolders = Vec::new();
    read_dir(path, |e| {
        if e.is_reparse_point() {
            return; // links are never followed, and what they point to is not counted twice
        }
        if e.is_dir() {
            subfolders.push(e.name);
        } else {
            files = files.saturating_add(e.allocated);
        }
    })
    .map_err(|e| format!("Windows would not let LeanWin look inside a folder ({e})."))?;
    let mut total = files;
    for name in subfolders {
        total = total.saturating_add(folder_total(&format!("{path}\\{name}"), depth + 1)?);
    }
    Ok(total)
}

#[cfg(test)]
#[path = "system_tests.rs"]
mod tests;
