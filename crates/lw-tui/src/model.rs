//! What the screens show, independent of how the engine produces it.
//!
//! Why it exists: the screens are tested with made-up values (never this PC's real scan, so no
//! real paths end up in snapshots), and the engine types carry more than a screen needs. The
//! backend turns engine answers into these.

use lw_core::{Mode, Tier};
use lw_engine::{DriveInfo, SessionSummary, WaitingItem};

/// One catalog rule as the Clean and Settings screens need it.
// The flags are independent facts about the rule; grouping them would only hide them.
#[allow(clippy::struct_excessive_bools)]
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
    /// A Windows cleanup that ships off because it is not yet verified on a real PC, and that the
    /// user may switch on on purpose (decision D22).
    pub can_opt_in: bool,
    /// The user has switched it on.
    pub opted_in: bool,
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

/// A cleanup of Windows-managed storage that the System screen can start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystemAction {
    /// The normal component store cleanup.
    StoreClean,
    /// The component store cleanup that also makes installed updates permanent.
    StoreResetBase,
    /// Every older copy of a driver that a newer version replaces.
    OlderDrivers,
    /// The oldest restore point on the system drive.
    OldRestorePoints,
    /// Make the hibernation file smaller.
    HibernationReduced,
    /// Switch hibernation off.
    HibernationOff,
    /// Empty the Delivery Optimization cache.
    DeliveryOptimization,
    /// An administrator file rule (Windows temp, crash dumps, ...), by catalog id. The
    /// administrator window scans its folders and deletes what it finds, for good.
    AdminFiles(String),
}

/// Whether a cleanup can be started now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionState {
    /// The user has not switched it on in Settings.
    SwitchedOff,
    /// Switched on; the administrator window can be started.
    Ready,
}

/// The action of one System row, with its exact consequences.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemActionInfo {
    /// Which cleanup.
    pub action: SystemAction,
    /// What this is.
    pub what: String,
    /// What happens when it runs.
    pub effect: String,
    /// Whether it comes back.
    pub returns: String,
    /// The exact command lines, as they will be run.
    pub commands: Vec<String>,
    /// Whether it can be started.
    pub state: ActionState,
    /// True while it has not been verified on a real PC.
    pub unverified: bool,
}

/// One area on the System screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemRow {
    /// Name of the area (and the action, when it has one).
    pub title: String,
    /// One line for the list.
    pub summary: String,
    /// The report in plain words.
    pub lines: Vec<String>,
    /// What can be done about it; `None` for an area LeanWin only shows.
    pub action: Option<SystemActionInfo>,
}

/// The System screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemView {
    /// The areas, in order.
    pub rows: Vec<SystemRow>,
    /// True when this LeanWin has administrator rights (so the admin-only reports were read).
    pub admin: bool,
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
