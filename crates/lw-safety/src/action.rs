//! What the Executor may be asked to do, and what it saw at scan time.
//!
//! Why it exists: an `Action` carries the identity of the item as the scanner saw it, so the
//! Guard can compare it with what is on disk right before acting (SAFETY section 4, step 4).
//! These types hold paths, so they live here and not in `lw-core` (decision T11).

use lw_win::fs::FileFacts;

use crate::canonical::CanonicalPath;

/// What was seen at scan time. Re-checked immediately before the action runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemIdentity {
    /// Where the item was.
    pub path: CanonicalPath,
    /// Serial number of the volume that held it.
    pub volume_serial: u64,
    /// Its 128-bit file ID.
    pub file_id: u128,
    /// Logical size in bytes (0 for folders).
    pub size: u64,
    /// Last write time, Windows `FILETIME` ticks.
    pub last_write: i64,
    /// True for folders.
    pub is_dir: bool,
}

impl ItemIdentity {
    /// Builds an identity from a path and the facts read from its handle.
    #[must_use]
    pub fn from_facts(path: CanonicalPath, facts: &FileFacts) -> ItemIdentity {
        ItemIdentity {
            path,
            volume_serial: facts.volume_serial,
            file_id: facts.file_id,
            size: facts.size,
            last_write: facts.last_write,
            is_dir: facts.is_dir,
        }
    }

    /// True when `facts` still describes the same thing that was scanned. Folders change size and
    /// time whenever a child changes, so only their identity is compared; files must also have
    /// the same size and last-write time.
    #[must_use]
    pub fn matches(&self, facts: &FileFacts) -> bool {
        let same_object = self.volume_serial == facts.volume_serial
            && self.file_id == facts.file_id
            && self.is_dir == facts.is_dir;
        if self.is_dir {
            same_object
        } else {
            same_object && self.size == facts.size && self.last_write == facts.last_write
        }
    }
}

/// The kinds of action the Executor knows. `RunTool` and `HardlinkReplace` exist only so the
/// Guard can refuse them until the milestones that implement them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActionKind {
    /// Remove an item for good, through its handle.
    Delete,
    /// Move an item into the undo store.
    Quarantine,
    /// Send an item to the Recycle Bin.
    Recycle,
    /// Run an official system tool. Not available yet.
    RunTool,
    /// Replace a duplicate with a hard link. Not available yet.
    HardlinkReplace,
}

/// One requested action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// See [`ActionKind::Delete`].
    Delete(ItemIdentity),
    /// See [`ActionKind::Quarantine`].
    Quarantine(ItemIdentity),
    /// See [`ActionKind::Recycle`].
    Recycle(ItemIdentity),
    /// See [`ActionKind::RunTool`].
    RunTool,
    /// See [`ActionKind::HardlinkReplace`].
    HardlinkReplace,
}

impl Action {
    /// Which kind of action this is.
    #[must_use]
    pub fn kind(&self) -> ActionKind {
        match self {
            Action::Delete(_) => ActionKind::Delete,
            Action::Quarantine(_) => ActionKind::Quarantine,
            Action::Recycle(_) => ActionKind::Recycle,
            Action::RunTool => ActionKind::RunTool,
            Action::HardlinkReplace => ActionKind::HardlinkReplace,
        }
    }

    /// The item acted on, if the action has one.
    #[must_use]
    pub fn target(&self) -> Option<&ItemIdentity> {
        match self {
            Action::Delete(i) | Action::Quarantine(i) | Action::Recycle(i) => Some(i),
            Action::RunTool | Action::HardlinkReplace => None,
        }
    }
}

#[cfg(test)]
#[path = "action_tests.rs"]
mod tests;
