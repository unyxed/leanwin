//! Every word the screens show, in one place so it can be translated later.
//! Tone: calm, plain, honest (docs/PRODUCT.md section 3). No scare words.

use lw_core::Mode;
use lw_engine::{FoundFolder, SessionSummary, WaitingItem};

use crate::fmt::{bytes, session_label};
use crate::model::{ActionState, RuleInfo, SystemAction, SystemRow};

// ---- chrome ----------------------------------------------------------------------------

pub const APP_NAME: &str = "LeanWin";
pub const TOO_SMALL: &str = "This window is too small.";
pub const TOO_SMALL_HELP: &str =
    "LeanWin needs at least 80 columns by 24 rows. Make the window bigger, or press q to quit.";
pub const SIDEBAR_HOME: &str = "Home";
pub const SIDEBAR_SYSTEM: &str = "System";
pub const SIDEBAR_CLEAN: &str = "Clean";
pub const SIDEBAR_HISTORY: &str = "History";
pub const SIDEBAR_SETTINGS: &str = "Settings";
pub const SIDEBAR_HINT: &str = "? help";
/// Sidebar entry.
pub const SIDEBAR_ANALYZE: &str = "Analyze";
/// Title of the box that asks for a folder to analyze.
pub const ANALYZE_PATH_TITLE: &str = "Folder or drive to analyze (like D:\\Games)";
/// Heading of the picker.
pub const ANALYZE_PICK: &str = "What do you want to look at?";
/// Under the drive list.
pub const ANALYZE_PICK_HINT: &str = "Enter scans the drive. Press / to type any folder instead.";
/// Said while a scan runs.
pub const ANALYZE_READING: &str =
    "Reading the disk. Nothing is changed. Esc stops and shows what was found.";
/// Said after a scan was stopped early.
pub const ANALYZE_PARTIAL: &str = "Stopped early: these numbers are incomplete.";
/// Explains the gap between Windows' figure and the count.
pub const ANALYZE_GAP: &str =
    "of that needs administrator rights to see (file table, shadow copies, other users' folders).";
/// Explains the reserved storage line.
pub const ANALYZE_RESERVED: &str = "is kept free by Windows for updates (reserved storage).";
/// Detail pane: Windows' component store.
pub const ANALYZE_WINSXS: &str = "This is Windows' component store. Most of its files are the same files that also appear in System32 and other Windows folders (hard links), so Explorer's properties show a bigger number. LeanWin counts every file once, so this is the real space it takes. Windows manages it; LeanWin never removes it.";
/// Detail pane: a link.
pub const ANALYZE_IS_LINK: &str = "A link. Shown, but never followed.";
/// Detail pane: a cloud file.
pub const ANALYZE_IS_CLOUD: &str = "Stored online. Only what it takes on this PC is counted.";
/// Detail pane: an unreadable folder.
pub const ANALYZE_UNREADABLE: &str =
    "Windows would not let LeanWin open this folder, so its size is unknown.";
/// Title of the question before an analyzer removal.
pub const DELETE_TITLE: &str = "Move this to the undo store?";
/// Shown after an analyzer removal, until the next scan.
pub const ANALYZE_STALE: &str = "You removed something since this scan. Press r to scan again.";
/// Detail pane: why an entry has a lock.
pub const ANALYZE_LOCKED: &str = "Protected: ";
/// Detail pane: a protected entry cannot be removed.
pub const ANALYZE_NOT_REMOVABLE: &str = "LeanWin will not remove this.";

/// The question before an analyzer removal, in plain words.
#[must_use]
pub fn delete_body(plan: &lw_engine::DeletePlan, days: u32) -> Vec<String> {
    let what = if plan.is_dir {
        format!("{} files in {}", plan.files, plan.path)
    } else {
        plan.path.clone()
    };
    let mut lines = vec![
        what,
        format!("They take {} on disk.", crate::fmt::bytes(plan.bytes)),
        String::new(),
        format!(
            "Nothing is deleted. The files move to LeanWin's undo store and stay there for {days} days; \
             History (or u on the results) brings them back."
        ),
    ];
    if plan.is_dir {
        lines.push("Empty folders stay where they are.".to_string());
    }
    let mut left = Vec::new();
    for (n, what) in [
        (plan.protected, "protected files"),
        (plan.system, "system files"),
        (plan.cloud, "online-only files"),
        (plan.links, "links"),
        (plan.unreadable, "unreadable entries"),
    ] {
        if n > 0 {
            left.push(format!("{n} {what}"));
        }
    }
    if !left.is_empty() {
        lines.push(String::new());
        lines.push(format!("Left alone: {}.", left.join(", ")));
    }
    lines.push(String::new());
    lines.push("y move them    n keep them".to_string());
    lines
}

/// Detail pane: a repeated hard link.
pub const ANALYZE_LINK_COPY: &str =
    "Same file as another name: its space is counted once, under the other name.";

pub const DEV_BUILD: &str = "development build: changes nothing real";
pub const NO_ADMIN: &str = "Running without admin rights.";
pub const ADMIN: &str = "Running as administrator.";

// ---- toasts and errors ------------------------------------------------------------------

pub const SAVED: &str = "Saved.";
pub const NOTHING_TO_CLEAN: &str = "Nothing to clean there right now.";
pub const NOTHING_LEFT: &str = "Every item is unchecked, so there is nothing to clean.";
pub const UNDO_STORE_EMPTY: &str = "The undo store is empty.";
pub const CANNOT_TICK: &str = "Nothing to clean here, or this rule is off.";
pub const ONLY_ONE_MODE: &str = "This rule has only one mode it may use.";
/// Heading of the System list.
pub const SYSTEM_TITLE: &str = "Windows system storage";
/// Shown while the reports are being read.
pub const SYSTEM_LOADING: &str = "Reading Windows' reports. This can take a minute...";
/// State column: only reported.
pub const SYSTEM_STATE_REPORT: &str = "report only";
/// State column: switched off in Settings.
pub const SYSTEM_STATE_OFF: &str = "switched off";
/// State column: can be started.
pub const SYSTEM_STATE_READY: &str = "ready";
/// Toast: an area with no action.
pub const SYSTEM_ONLY_REPORTS: &str = "LeanWin only shows this area; it never changes it.";
/// Toast: the cleanup is not switched on.
pub const SYSTEM_SWITCHED_OFF: &str =
    "Switched off. Switch it on in Settings (4) first; it is not yet verified on a real PC.";
/// Toast: starting.
pub const SYSTEM_STARTING: &str = "Starting the administrator window...";

/// The report and the action of one System row, in plain words: the report first, then what the
/// action does, the exact command, and whether it can be started.
#[must_use]
pub fn system_detail(row: &SystemRow) -> Vec<String> {
    let mut lines = vec![row.summary.clone(), String::new()];
    lines.extend(row.lines.iter().cloned());
    let Some(action) = &row.action else {
        lines.push(String::new());
        lines.push("LeanWin only shows this; it never changes it.".to_string());
        return lines;
    };
    lines.extend([
        String::new(),
        "What is this?".to_string(),
        format!("  {}", action.what),
        "What happens if I do it?".to_string(),
        format!("  {}", action.effect),
        "Will it come back?".to_string(),
        format!("  {}", action.returns),
        String::new(),
        "Exact command:".to_string(),
    ]);
    lines.extend(action.commands.iter().map(|c| format!("  {c}")));
    lines.push(String::new());
    lines.push(if matches!(action.action, SystemAction::AdminFiles(_)) {
        "No restore point is made for this one, and LeanWin keeps no undo copy: the files are deleted for good. Windows and programs rebuild what they need.".to_string()
    } else if action.action == SystemAction::OldRestorePoints {
        // The one cleanup that makes no restore point: making one first would count as "two
        // exist" by our own doing and defeat the rule that the newest is always kept.
        "No new restore point is made for this one. LeanWin keeps the newest restore point and deletes the oldest only while two or more exist.".to_string()
    } else {
        "A restore point is made first where Windows allows it, so you can go back.".to_string()
    });
    if action.unverified {
        lines.push("This cleanup is not yet verified on a real PC.".to_string());
    }
    lines.push(match action.state {
        ActionState::Ready => "Press s to start. A separate administrator window opens, shows the plan and asks you to confirm.".to_string(),
        ActionState::SwitchedOff => "Switched off. Switch it on in Settings (4) first.".to_string(),
    });
    lines
}

/// Heading of the question before an unverified Windows cleanup is switched on.
pub const OPT_IN_TITLE: &str = "Switch on a cleanup that is not yet verified?";

/// The last line of every question: how to answer it.
pub const CONFIRM_HINT: &str = "Press y to confirm, or Esc / n to cancel.";

/// The question before an unverified Windows cleanup is switched on (decision D22).
#[must_use]
pub fn opt_in_body(name: &str, files: bool) -> Vec<String> {
    if files {
        return vec![
            format!("{name} is not yet verified on a real PC."),
            "It deletes files in Windows' own folders for good: LeanWin keeps no undo copy of them."
                .to_string(),
            "It asks you again in a separate administrator window, which shows what it found first."
                .to_string(),
            String::new(),
            "Switch it on only if you understand that. You can switch it off again here at any time."
                .to_string(),
        ];
    }
    vec![
        format!("{name} is not yet verified on a real PC."),
        "It changes Windows itself, so LeanWin will make a restore point first and ask you again"
            .to_string(),
        "in a separate administrator window before anything is changed.".to_string(),
        String::new(),
        "Switch it on only if you understand that. You can switch it off again here at any time."
            .to_string(),
    ]
}
pub const TICK_SOMETHING: &str = "Tick something first (Space), or press a to tick everything.";
pub const NOT_BOTH: &str = "Clean rules and found folders one at a time.";
pub const NOTHING_TO_UNDO: &str = "Nothing from that session is waiting in the undo store.";
pub const TICK_ITEMS: &str = "Tick items first (Space).";
pub const RUN_FAILED: &str = "The clean stopped because LeanWin could not keep its journal:";
pub const REMEMBER_HINT: &str = "R works on a folder under 'Found by LeanWin'.";
pub const FILTER_TITLE: &str = "Show only names containing";
pub const EXCLUDE_TITLE: &str = "Folder to protect (for example D:\\Games)";

#[must_use]
pub fn restored_toast(back: usize, left: usize) -> String {
    if left == 0 {
        format!("Restored {back} item(s) to where they came from.")
    } else {
        format!("Restored {back} item(s); {left} could not be put back (see History).")
    }
}

#[must_use]
pub fn purged_toast(purged: u64, left: u64) -> String {
    if left == 0 {
        format!("Removed {purged} item(s) from the undo store for good.")
    } else {
        format!("Removed {purged} item(s); {left} could not be removed.")
    }
}

// ---- confirmations -----------------------------------------------------------------------

#[must_use]
pub fn startup_purged(n: u64) -> String {
    format!("On start, {n} undo item(s) older than your undo days were removed for good.")
}

pub const NOTHING_TO_FREE: &str = "Nothing is waiting there to free.";
pub const FREE_TITLE: &str = "Free these for good?";
#[must_use]
pub fn free_body(n: usize, size: u64) -> Vec<String> {
    vec![
        format!(
            "{n} item(s), {}, will be removed from the undo store for good.",
            bytes(size)
        ),
        "That frees the space, and they can no longer be brought back.".to_string(),
        String::new(),
        "y = remove them for good    n = keep them".to_string(),
    ]
}

pub const PURGE_TITLE: &str = "Free the undo store now?";
#[must_use]
pub fn purge_body(n: usize) -> Vec<String> {
    vec![
        format!(
            "{n} item(s) are waiting in the undo store. All of them (from every session) will be removed for good."
        ),
        "This is the only thing in LeanWin that cannot be undone.".to_string(),
        String::new(),
        "y = remove them for good    n = keep them".to_string(),
    ]
}

pub const LARGE_TITLE: &str = "This is unusually large";
#[must_use]
pub fn large_body(rules: &[String]) -> Vec<String> {
    vec![
        format!(
            "{} touches more than 100,000 items or 200 GiB.",
            rules.join(", ")
        ),
        "That is far more than a normal clean. Check the plan again before you go on.".to_string(),
        String::new(),
        "y = I checked, continue    n = go back".to_string(),
    ]
}

pub const UNDO_TITLE: &str = "Undo this session?";
#[must_use]
pub fn undo_body(session: &str) -> Vec<String> {
    vec![
        format!(
            "Everything moved to the undo store in {} goes back to where it was.",
            session_label(session)
        ),
        "Anything that already exists there is left alone, never overwritten.".to_string(),
        String::new(),
        "y = bring it back    n = cancel".to_string(),
    ]
}

pub const RESTORE_TITLE: &str = "Bring these items back?";
#[must_use]
pub fn restore_body(n: usize) -> Vec<String> {
    vec![
        format!(
            "{n} item(s) go back to where they came from. Anything already there is left alone."
        ),
        String::new(),
        "y = bring them back    n = cancel".to_string(),
    ]
}

// ---- details ----------------------------------------------------------------------------

#[must_use]
pub fn mode_word(mode: Mode) -> &'static str {
    match mode {
        Mode::Off => "Off",
        Mode::Ask => "Ask",
        Mode::Auto => "Auto",
    }
}

#[must_use]
pub fn rule_detail(rule: &RuleInfo, found: (u64, u64)) -> Vec<String> {
    let mut lines = vec![
        "What is this?".to_string(),
        format!("  {}", rule.what),
        "What happens if I remove it?".to_string(),
        format!("  {}", rule.effect),
        "Will it come back?".to_string(),
        format!("  {}", rule.returns),
        String::new(),
    ];
    if rule.enabled {
        lines.push(format!("Mode: {}", mode_word(rule.mode)));
        lines.push(if rule.quarantines {
            "Removed files are moved to the undo store first.".to_string()
        } else {
            "Removed files are deleted (they regenerate by themselves).".to_string()
        });
        lines.push(format!(
            "Found now: {} item(s), {}",
            found.0,
            bytes(found.1)
        ));
    } else if rule.can_opt_in {
        lines.push(if rule.opted_in {
            "Switched on by you. Not yet verified on a real PC.".to_string()
        } else {
            "Switched off. You can switch it on in Settings (not yet verified on a real PC)."
                .to_string()
        });
    } else {
        lines.push(format!("Switched off in this version: {}", rule.note));
    }
    if rule.admin {
        lines.push("Needs administrator rights.".to_string());
    }
    if !rule.apps_closed.is_empty() {
        lines.push(format!("Close first: {}", rule.apps_closed.join(", ")));
    }
    lines
}

#[must_use]
pub fn found_detail(folder: &FoundFolder) -> Vec<String> {
    vec![
        "No rule covers this folder; it only looks like a cache.".to_string(),
        format!("App: {}", folder.app),
        format!("Folder: {}", folder.path),
        format!("{} file(s), {}", folder.files, bytes(folder.bytes)),
        String::new(),
        "Cleaning it moves the files to the undo store; nothing is deleted outright.".to_string(),
    ]
}

#[must_use]
pub fn session_detail(session: &SessionSummary, waiting: &[&WaitingItem]) -> Vec<String> {
    let mut lines = vec![
        format!("Session {}", session.id),
        format!(
            "Removed for good: {} item(s), {}",
            session.deleted,
            bytes(session.bytes_deleted)
        ),
        format!("Moved to the undo store: {}", session.quarantined),
        format!("Brought back: {}", session.restored),
        format!(
            "Windows cleanups done: {}   restore points made: {}",
            session.windows_changes, session.restore_points
        ),
        format!(
            "Left alone: {}   kept safe by LeanWin: {}   failed: {}",
            session.skipped, session.refused, session.failed
        ),
    ];
    if session.unfinished > 0 {
        lines.push(format!(
            "{} action(s) were interrupted; History shows what Windows says happened.",
            session.unfinished
        ));
    }
    if let Some(problem) = &session.problem {
        lines.push(format!("Journal problem: {problem}"));
    }
    if !session.rules.is_empty() {
        lines.push(format!("Rules: {}", session.rules.join(", ")));
    }
    lines.push(String::new());
    if waiting.is_empty() {
        lines.push("Nothing from this session is waiting in the undo store.".to_string());
    } else {
        lines.push(format!("Waiting in the undo store ({}):", waiting.len()));
        for item in waiting.iter().take(12) {
            lines.push(format!("  {}  {}", bytes(item.size), item.original));
        }
        if waiting.len() > 12 {
            lines.push(format!("  ... and {} more", waiting.len() - 12));
        }
    }
    lines
}

/// Why an item was not removed, in words (unknown codes are shown as they are).
#[must_use]
pub fn reason_words(code: &str) -> String {
    match code {
        "in_use" => "in use by a program",
        "app_running" => "the app was open",
        "gone" => "already gone",
        "not_empty" => "folder not empty",
        "changed_since_scan" => "changed since the scan",
        "too_new" => "too new to clean",
        "outside_confinement" => "development build, changes nothing real",
        other => other,
    }
    .to_string()
}

// ---- help ---------------------------------------------------------------------------------

pub const HELP_TITLE: &str = "Help";
pub const HELP_KEYS: &[&str] = &[
    "Up/Down or j/k   move          Enter   open / run",
    "Space            tick          Tab     switch sidebar / main",
    "1-4              jump to Home, Clean, History, Settings",
    "/ filter   s sort   m change mode   a tick all   n untick all",
    "c                plan a clean from what is ticked    R  remember a found folder",
    "Esc or q         back           ?       this help      Ctrl+C  quit",
    "Mouse: click a row or a sidebar entry; the wheel scrolls.",
];
pub const HELP_GLOSSARY: &[&str] = &[
    "Safe     comes back by itself. Deleted, nothing to undo.",
    "Mod      you lose something small. Moved to the undo store first.",
    "Ask      shows a plan and waits for you.     Off  never touched.",
    "Undo store   where removed files wait (default 7 days) before",
    "         they are really gone. Restore them from History.",
];
