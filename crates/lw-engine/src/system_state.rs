//! Questions about the state of this PC that decide whether an administrator file rule may run
//! right now (S7: fail closed).
//!
//! Why it exists: the downloaded update files (`windows.update-download`) must only be removed
//! when Windows is neither waiting for a restart nor installing updates (CATALOG section 2.1).
//! The answers come from read-only reads of Windows, behind a small trait so every branch is
//! tested without touching a real PC. Anything Windows will not say counts as "not safe now".
//!
//! What is and is not known, honestly:
//! - A pending restart is recorded in documented places: the `RebootPending` key under Component
//!   Based Servicing, the `RebootRequired` key under Windows Update's Auto Update, and the
//!   `PendingFileRenameOperations` value of Session Manager. Any of them present means "pending".
//! - There is no exact, documented signal for "Windows Update is installing right now". The
//!   installer worker programs (`TiWorker.exe`, `TrustedInstaller.exe`) run while servicing
//!   changes are applied, so their presence is read as "busy". This is a conservative stand-in,
//!   not a guarantee; the report says so.

use std::fmt;

/// What the administrator copy may ask about this PC.
pub trait SystemState: fmt::Debug + Send + Sync {
    /// Whether Windows is waiting for a restart. `Err` when Windows would not say.
    fn restart_pending(&self) -> Result<bool, String>;
    /// Whether Windows seems to be installing updates right now. `Err` when Windows would not say.
    fn updates_busy(&self) -> Result<bool, String>;
}

/// The rules whose files may only be removed while nothing is pending or installing.
const NEEDS_QUIET_WINDOWS: [&str; 1] = ["windows.update-download"];

/// Why a rule may not run right now, or `Ok(())` when it may. Called when the plan is made and
/// again right before the rule runs, because the user may take minutes to answer.
pub fn precondition(rule_id: &str, state: &dyn SystemState) -> Result<(), String> {
    if !NEEDS_QUIET_WINDOWS.contains(&rule_id) {
        return Ok(());
    }
    match state.restart_pending() {
        Ok(false) => {}
        Ok(true) => {
            return Err("Windows is waiting for a restart. Restart first, then try again.".into());
        }
        Err(why) => {
            return Err(format!(
                "Windows would not say whether a restart is pending ({why}), so this was left alone."
            ));
        }
    }
    match state.updates_busy() {
        Ok(false) => Ok(()),
        Ok(true) => {
            Err("Windows seems to be installing updates right now. Try again later.".into())
        }
        Err(why) => Err(format!(
            "Windows would not say whether it is installing updates ({why}), so this was left alone."
        )),
    }
}

/// Whether `rule_id` has a precondition at all (for tests and for the screens).
#[must_use]
pub fn has_precondition(rule_id: &str) -> bool {
    NEEDS_QUIET_WINDOWS.contains(&rule_id)
}

/// A PC with nothing pending and nothing installing. For tests, so they never depend on the PC
/// they run on; a real run uses [`RealState`].
#[derive(Debug, Clone, Copy, Default)]
pub struct AlwaysQuiet;

impl SystemState for AlwaysQuiet {
    fn restart_pending(&self) -> Result<bool, String> {
        Ok(false)
    }
    fn updates_busy(&self) -> Result<bool, String> {
        Ok(false)
    }
}

/// The real answers, from read-only reads of this PC.
#[derive(Debug, Clone, Copy, Default)]
pub struct RealState;

const SERVICING: &str =
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending";
const AUTO_UPDATE: &str =
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired";
const SESSION_MANAGER: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager";
const RENAMES: &str = "PendingFileRenameOperations";
/// Lower case, as `running_process_names` returns them.
const INSTALLERS: [&str; 2] = ["tiworker.exe", "trustedinstaller.exe"];

impl SystemState for RealState {
    fn restart_pending(&self) -> Result<bool, String> {
        let asked = |r: Result<bool, lw_win::WinError>| r.map_err(|e| e.to_string());
        Ok(asked(lw_win::registry::key_exists(SERVICING))?
            || asked(lw_win::registry::key_exists(AUTO_UPDATE))?
            || asked(lw_win::registry::value_exists(SESSION_MANAGER, RENAMES))?)
    }

    fn updates_busy(&self) -> Result<bool, String> {
        let names = lw_win::process::running_process_names().map_err(|e| e.to_string())?;
        Ok(names.iter().any(|n| INSTALLERS.contains(&n.as_str())))
    }
}

#[cfg(test)]
#[path = "system_state_tests.rs"]
mod tests;
