//! What the screens show, independent of how the engine produces it.
//!
//! Why it exists: the screens are tested with made-up values (never this PC's real scan, so no
//! real paths end up in snapshots), and the engine types carry more than a screen needs. The
//! backend turns engine answers into these.

use lw_core::{Mode, Tier};
use lw_engine::{DriveInfo, SessionSummary, WaitingItem};

/// One catalog rule as the Clean and Settings screens need it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleInfo {
    /// Rule id (`user.temp`).
    pub id: String,
    /// Name shown to the user.
    pub name: String,
    /// Group heading on the Clean screen.
    pub group: String,
    /// Risk tier.
    pub tier: Tier,
    /// The mode the rule runs in now.
    pub mode: Mode,
    /// The modes `m` may cycle through (S9).
    pub allowed: Vec<Mode>,
    /// False when the rule ships switched off.
    pub enabled: bool,
    /// Why a disabled rule is off.
    pub note: String,
    /// Needs administrator rights.
    pub admin: bool,
    /// What is this?
    pub what: String,
    /// What happens if I remove it?
    pub effect: String,
    /// Will it come back?
    pub returns: String,
    /// True when removed files go to the undo store instead of being deleted.
    pub quarantines: bool,
    /// Programs that must be closed first.
    pub apps_closed: Vec<String>,
}

/// Everything the screens need to know about this PC and the settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overview {
    /// All rules, in catalog order.
    pub rules: Vec<RuleInfo>,
    /// Fixed drives.
    pub drives: Vec<DriveInfo>,
    /// Running with administrator rights.
    pub admin: bool,
    /// Plain-words problems with the settings (damaged file, bad choices).
    pub problems: Vec<String>,
    /// Days the undo store keeps things.
    pub quarantine_days: u32,
    /// Folders the user protected.
    pub exclusions: Vec<String>,
    /// Found folders the user asked LeanWin to keep offering.
    pub remembered: Vec<String>,
    /// True when this is a development build, which cannot change anything real (S16).
    pub confined: bool,
}

/// How far a scan of a drive or folder has got.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnalyzeProgress {
    /// Files found so far.
    pub files: u64,
    /// Folders read so far.
    pub dirs: u64,
    /// Space on disk found so far.
    pub bytes: u64,
    /// The folder being read.
    pub current: String,
}

/// Past sessions and what is waiting in the undo store.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Library {
    /// Sessions, newest first.
    pub sessions: Vec<SessionSummary>,
    /// Items waiting in the undo store.
    pub waiting: Vec<WaitingItem>,
    /// Days the undo store keeps things.
    pub retention_days: u32,
}
