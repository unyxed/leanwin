//! Operations that change Windows-managed storage by running an official Windows tool (S6).
//!
//! Why it exists: the component store, driver store, restore points, hibernation file and reserved
//! storage can only be changed safely by the tool Windows provides for each. This module is the
//! complete list of what LeanWin may ask those tools to do. Every operation is a closed variant
//! whose command line is built here, in code, from fixed pieces plus at most one validated value
//! (a drive letter or a driver name). A catalog file can never supply an argument.
//!
//! The door, [`authorize_tool`], is the tool equivalent of the file checks in `guard`: it runs the
//! checks below in a fixed order and returns an opaque [`AuthorizedTool`] that only the Executor
//! turns into a real process. The order is: not a development build, the rule really owns this
//! operation, the rule is on and not automatic, the process is an administrator, and a restore
//! point exists (S12).
//!
//! No command line here ever contains a forced removal, "all", or an uninstall switch; tests
//! assert that for every operation.

use lw_core::{Mode, Tier};

use crate::guard::{GuardContext, Refusal, RuleMeta};

/// The official tools LeanWin may start. The Executor starts them by full path from the Windows
/// system folder, never by searching.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemTool {
    /// Windows servicing tool (component store, reserved storage).
    Dism,
    /// Driver store tool.
    Pnputil,
    /// Shadow copy (restore point) tool.
    Vssadmin,
    /// Power configuration tool (hibernation).
    Powercfg,
}

impl SystemTool {
    /// The file name of the tool inside the Windows system folder.
    #[must_use]
    pub fn exe_name(self) -> &'static str {
        match self {
            SystemTool::Dism => "dism.exe",
            SystemTool::Pnputil => "pnputil.exe",
            SystemTool::Vssadmin => "vssadmin.exe",
            SystemTool::Powercfg => "powercfg.exe",
        }
    }
}

/// A tool and its argument list, one entry per argument (never joined into a string).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCommand {
    /// Which tool to start.
    pub tool: SystemTool,
    /// The arguments, exactly as they will be passed.
    pub args: Vec<String>,
}

/// A drive letter, `A` to `Z`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DriveLetter(char);

impl DriveLetter {
    /// Accepts a single ASCII letter (either case); anything else is `None`.
    #[must_use]
    pub fn parse(c: char) -> Option<DriveLetter> {
        c.is_ascii_alphabetic()
            .then(|| DriveLetter(c.to_ascii_uppercase()))
    }

    /// The letter, uppercase.
    #[must_use]
    pub fn get(self) -> char {
        self.0
    }
}

/// The name a driver package has in the driver store, like `oem12.inf`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriverName(String);

impl DriverName {
    /// Accepts `oem<digits>.inf` (any case, at most six digits); anything else is `None`.
    #[must_use]
    pub fn parse(text: &str) -> Option<DriverName> {
        let lower = text.to_ascii_lowercase();
        let digits = lower.strip_prefix("oem")?.strip_suffix(".inf")?;
        let ok =
            !digits.is_empty() && digits.len() <= 6 && digits.bytes().all(|b| b.is_ascii_digit());
        ok.then_some(DriverName(lower))
    }

    /// The name, lowercase.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Where the restore point stands for this run (S12).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestorePointStatus {
    /// LeanWin made one for this run.
    Created,
    /// Windows already has one from the last 24 hours, and the plan said it would be reused.
    RecentlyCreated,
    /// System Restore is off or failed, and the user explicitly chose to go on without one.
    UserChoseToGoWithoutOne,
    /// No restore point and no explicit choice.
    NotDone,
}

/// Everything LeanWin may ask an official tool to change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolOp {
    /// Remove superseded components from the component store.
    CleanComponentStore,
    /// The same, and make the remaining updates permanent (no uninstalling them afterwards).
    ResetBaseComponentStore,
    /// Remove one older driver package. Never forced, so Windows refuses a driver in use.
    DeleteDriver(DriverName),
    /// Delete the oldest restore point on a drive. One at a time, never all.
    DeleteOldestRestorePoint(DriveLetter),
    /// Shrink the hibernation file; keeps Fast Startup.
    HibernateReduced,
    /// Switch hibernation off (also disables Fast Startup).
    HibernateOff,
    /// Switch hibernation back on.
    HibernateOn,
    /// Stop Windows reserving space for updates.
    DisableReservedStorage,
    /// Let Windows reserve space for updates again.
    EnableReservedStorage,
}

impl ToolOp {
    /// The catalog rule that owns this operation. Fixed here, never taken from a file.
    #[must_use]
    pub fn rule_id(&self) -> &'static str {
        match self {
            ToolOp::CleanComponentStore => "system.component-store",
            ToolOp::ResetBaseComponentStore => "system.component-store-resetbase",
            ToolOp::DeleteDriver(_) => "system.driver-store",
            ToolOp::DeleteOldestRestorePoint(_) => "system.restore-points",
            ToolOp::HibernateReduced | ToolOp::HibernateOff | ToolOp::HibernateOn => {
                "system.hibernation"
            }
            ToolOp::DisableReservedStorage | ToolOp::EnableReservedStorage => {
                "system.reserved-storage"
            }
        }
    }

    /// Whether S12 asks for a restore point first. Deleting a restore point is the one exception:
    /// making a new one right before deleting an old one would make "two copies exist" true by
    /// our own doing and defeat the rule that the newest copy is always kept.
    #[must_use]
    pub fn needs_restore_point(&self) -> bool {
        !matches!(self, ToolOp::DeleteOldestRestorePoint(_))
    }

    /// The exact command line. Built from fixed pieces; the only variable parts are the
    /// validated drive letter and driver name.
    #[must_use]
    pub fn command(&self) -> ToolCommand {
        let strs = |v: &[&str]| v.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        match self {
            ToolOp::CleanComponentStore => ToolCommand {
                tool: SystemTool::Dism,
                args: strs(&[
                    "/Online",
                    "/Cleanup-Image",
                    "/StartComponentCleanup",
                    "/English",
                ]),
            },
            ToolOp::ResetBaseComponentStore => ToolCommand {
                tool: SystemTool::Dism,
                args: strs(&[
                    "/Online",
                    "/Cleanup-Image",
                    "/StartComponentCleanup",
                    "/ResetBase",
                    "/English",
                ]),
            },
            ToolOp::DeleteDriver(name) => ToolCommand {
                tool: SystemTool::Pnputil,
                args: vec!["/delete-driver".to_string(), name.as_str().to_string()],
            },
            ToolOp::DeleteOldestRestorePoint(letter) => ToolCommand {
                tool: SystemTool::Vssadmin,
                args: vec![
                    "delete".to_string(),
                    "shadows".to_string(),
                    format!("/for={}:", letter.get()),
                    "/oldest".to_string(),
                    "/quiet".to_string(),
                ],
            },
            ToolOp::HibernateReduced => ToolCommand {
                tool: SystemTool::Powercfg,
                args: strs(&["/hibernate", "/type", "reduced"]),
            },
            ToolOp::HibernateOff => ToolCommand {
                tool: SystemTool::Powercfg,
                args: strs(&["/hibernate", "off"]),
            },
            ToolOp::HibernateOn => ToolCommand {
                tool: SystemTool::Powercfg,
                args: strs(&["/hibernate", "on"]),
            },
            ToolOp::DisableReservedStorage => ToolCommand {
                tool: SystemTool::Dism,
                args: strs(&[
                    "/Online",
                    "/Set-ReservedStorageState",
                    "/State:Disabled",
                    "/English",
                ]),
            },
            ToolOp::EnableReservedStorage => ToolCommand {
                tool: SystemTool::Dism,
                args: strs(&[
                    "/Online",
                    "/Set-ReservedStorageState",
                    "/State:Enabled",
                    "/English",
                ]),
            },
        }
    }
}

/// Proof that the Guard approved one tool operation. Cannot be built outside this crate and
/// cannot be cloned.
#[derive(Debug)]
pub struct AuthorizedTool {
    op: ToolOp,
}

impl AuthorizedTool {
    /// The approved operation.
    #[must_use]
    pub fn op(&self) -> &ToolOp {
        &self.op
    }

    /// The command line of the approved operation.
    #[must_use]
    pub fn command(&self) -> ToolCommand {
        self.op.command()
    }
}

#[cfg(feature = "test-support")]
impl AuthorizedTool {
    /// An approval that skipped the Guard. Exists only for other crates' tests, which cannot
    /// reach the real door because development builds refuse every tool (S16).
    #[must_use]
    pub fn for_test(op: ToolOp) -> AuthorizedTool {
        AuthorizedTool { op }
    }
}

/// Decides whether `op` may run on behalf of `rule`. Call it immediately before starting the tool.
pub fn authorize_tool(
    ctx: &GuardContext,
    rule: &RuleMeta,
    op: &ToolOp,
    restore_point: RestorePointStatus,
) -> Result<AuthorizedTool, Refusal> {
    if !ctx.confinement.permits_system_tools() {
        return Err(Refusal::ToolsConfined);
    }
    if rule.tier != Tier::System || rule.id.as_str() != op.rule_id() {
        return Err(Refusal::ToolNotForThisRule);
    }
    match rule.mode {
        Mode::Off => return Err(Refusal::RuleOff),
        Mode::Auto => return Err(Refusal::AutoNotAllowed),
        Mode::Ask => {}
    }
    if !ctx.elevated {
        return Err(Refusal::NeedsAdmin);
    }
    if op.needs_restore_point() && restore_point == RestorePointStatus::NotDone {
        return Err(Refusal::NoRestorePoint);
    }
    Ok(AuthorizedTool { op: op.clone() })
}

#[cfg(test)]
#[path = "tool_tests.rs"]
pub(crate) mod tests;
