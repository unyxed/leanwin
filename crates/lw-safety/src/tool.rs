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

use crate::action::ActionKind;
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
    /// Windows PowerShell, only for the one fixed Delivery Optimization command (decision D23).
    PowerShell,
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
            SystemTool::PowerShell => "powershell.exe",
        }
    }

    /// Where the tool is, relative to the Windows system folder. Fixed here; the Executor joins
    /// it to the system folder Windows reports and never searches the path.
    #[must_use]
    pub fn relative_path(self) -> &'static str {
        match self {
            SystemTool::PowerShell => r"WindowsPowerShell\v1.0\powershell.exe",
            other => other.exe_name(),
        }
    }
}

/// A tool and its argument list, one entry per argument (never joined into a string).
///
/// The fields are private and nothing outside this crate can build one: the only sources are
/// [`ToolOp::command`] (a change, which needs the Guard's approval to be started) and
/// [`QueryOp::command`] (a fixed read-only question). So no other crate can invent a command line.
///
/// ```compile_fail
/// // No other crate can build a command line of its own.
/// let _ = lw_safety::ToolCommand {
///     tool: lw_safety::SystemTool::Powercfg,
///     args: vec![],
/// };
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCommand {
    tool: SystemTool,
    args: Vec<String>,
}

impl ToolCommand {
    fn new(tool: SystemTool, args: &[&str]) -> ToolCommand {
        ToolCommand {
            tool,
            args: args.iter().map(|s| (*s).to_string()).collect(),
        }
    }

    /// Which tool to start.
    #[must_use]
    pub fn tool(&self) -> SystemTool {
        self.tool
    }

    /// The arguments, exactly as they will be passed.
    #[must_use]
    pub fn args(&self) -> &[String] {
        &self.args
    }
}

/// Read-only questions we may ask the tools. Their output feeds the parsers in `lw-features`.
/// They change nothing, so they need no approval, and they are a different type from [`ToolOp`]
/// so a question can never be mistaken for a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryOp {
    /// The component store report (needs administrator rights).
    ComponentStore,
    /// The driver store listing.
    DriverList,
    /// Space used by restore points (needs administrator rights).
    ShadowStorage,
    /// The list of restore points (needs administrator rights).
    ShadowCopies,
}

impl QueryOp {
    /// The exact command line.
    #[must_use]
    pub fn command(self) -> ToolCommand {
        match self {
            QueryOp::ComponentStore => ToolCommand::new(
                SystemTool::Dism,
                &[
                    "/Online",
                    "/English",
                    "/Cleanup-Image",
                    "/AnalyzeComponentStore",
                ],
            ),
            QueryOp::DriverList => ToolCommand::new(SystemTool::Pnputil, &["/enum-drivers"]),
            QueryOp::ShadowStorage => {
                ToolCommand::new(SystemTool::Vssadmin, &["list", "shadowstorage"])
            }
            QueryOp::ShadowCopies => ToolCommand::new(SystemTool::Vssadmin, &["list", "shadows"]),
        }
    }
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

/// A driver package as it was seen at scan time. Removing a driver carries all of this, because
/// Windows may reuse a name like `oem12.inf` for a different package after one is removed; the
/// check right before removal compares every field with a fresh listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriverTarget {
    name: DriverName,
    original: String,
    provider: String,
    class_guid: String,
    version: String,
    date: Option<(u16, u8, u8)>,
}

impl DriverTarget {
    /// Builds a target. The original name, provider, class GUID and version must all be present;
    /// a package we cannot describe completely is never removed. `date` is year, month, day.
    #[must_use]
    pub fn new(
        name: DriverName,
        original: &str,
        provider: &str,
        class_guid: &str,
        version: &str,
        date: Option<(u16, u8, u8)>,
    ) -> Option<DriverTarget> {
        let complete = [original, provider, class_guid, version]
            .iter()
            .all(|field| !field.trim().is_empty());
        complete.then(|| DriverTarget {
            name,
            original: original.to_string(),
            provider: provider.to_string(),
            class_guid: class_guid.to_ascii_lowercase(),
            version: version.to_string(),
            date,
        })
    }

    /// The name in the driver store.
    #[must_use]
    pub fn name(&self) -> &DriverName {
        &self.name
    }

    /// The name the vendor gave the package.
    #[must_use]
    pub fn original(&self) -> &str {
        &self.original
    }

    /// The vendor.
    #[must_use]
    pub fn provider(&self) -> &str {
        &self.provider
    }

    /// The device class GUID, lowercase, with braces.
    #[must_use]
    pub fn class_guid(&self) -> &str {
        &self.class_guid
    }

    /// The driver version text.
    #[must_use]
    pub fn version(&self) -> &str {
        &self.version
    }

    /// The driver date as year, month, day, when it was understood.
    #[must_use]
    pub fn date(&self) -> Option<(u16, u8, u8)> {
        self.date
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
    DeleteDriver(DriverTarget),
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
    /// Empty the Delivery Optimization cache (never the pinned files).
    ClearDeliveryOptimizationCache,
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
            ToolOp::ClearDeliveryOptimizationCache => "windows.delivery-optimization",
        }
    }

    /// Whether the Guard will approve this operation at all in this version.
    ///
    /// Turning reserved storage off belongs to the group of cleanups the owner asked to be
    /// report-only first (decision D21: "ask again before enabling any of its actions"). Until
    /// the owner confirms, the Guard refuses it. The reverse (turning it back on) is allowed.
    #[must_use]
    pub fn is_available(&self) -> bool {
        !matches!(self, ToolOp::DisableReservedStorage)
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
        match self {
            ToolOp::CleanComponentStore => ToolCommand::new(
                SystemTool::Dism,
                &[
                    "/Online",
                    "/English",
                    "/Cleanup-Image",
                    "/StartComponentCleanup",
                ],
            ),
            ToolOp::ResetBaseComponentStore => ToolCommand::new(
                SystemTool::Dism,
                &[
                    "/Online",
                    "/English",
                    "/Cleanup-Image",
                    "/StartComponentCleanup",
                    "/ResetBase",
                ],
            ),
            ToolOp::DeleteDriver(target) => ToolCommand::new(
                SystemTool::Pnputil,
                &["/delete-driver", target.name().as_str()],
            ),
            ToolOp::DeleteOldestRestorePoint(letter) => ToolCommand::new(
                SystemTool::Vssadmin,
                &[
                    "delete",
                    "shadows",
                    &format!("/for={}:", letter.get()),
                    "/oldest",
                    "/quiet",
                ],
            ),
            ToolOp::HibernateReduced => {
                ToolCommand::new(SystemTool::Powercfg, &["/hibernate", "/type", "reduced"])
            }
            ToolOp::HibernateOff => ToolCommand::new(SystemTool::Powercfg, &["/hibernate", "off"]),
            ToolOp::HibernateOn => ToolCommand::new(SystemTool::Powercfg, &["/hibernate", "on"]),
            ToolOp::DisableReservedStorage => ToolCommand::new(
                SystemTool::Dism,
                &[
                    "/Online",
                    "/English",
                    "/Set-ReservedStorageState",
                    "/State:Disabled",
                ],
            ),
            ToolOp::EnableReservedStorage => ToolCommand::new(
                SystemTool::Dism,
                &[
                    "/Online",
                    "/English",
                    "/Set-ReservedStorageState",
                    "/State:Enabled",
                ],
            ),
            ToolOp::ClearDeliveryOptimizationCache => ToolCommand::new(
                SystemTool::PowerShell,
                &[
                    "-NoProfile",
                    "-NonInteractive",
                    "-NoLogo",
                    // Everything after `-Command` is the command itself, so no argument needs a
                    // space or a shell character. `-Force` only skips the cmdlet's own
                    // confirmation question; pinned files are only touched with
                    // `-IncludePinnedFiles`, which is never used.
                    "-Command",
                    "Delete-DeliveryOptimizationCache",
                    "-Force",
                ],
            ),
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

/// Proof that the Guard approved making a restore point (S12). Opaque and not cloneable.
#[derive(Debug)]
pub struct AuthorizedRestorePoint(());

/// Decides whether a restore point may be made now: the same conditions as running a tool
/// (not a development build, administrator), because making one changes the system.
pub fn authorize_restore_point(ctx: &GuardContext) -> Result<AuthorizedRestorePoint, Refusal> {
    if !ctx.confinement.permits_system_tools() {
        return Err(Refusal::ToolsConfined);
    }
    if !ctx.elevated {
        return Err(Refusal::NeedsAdmin);
    }
    Ok(AuthorizedRestorePoint(()))
}

#[cfg(feature = "test-support")]
impl AuthorizedRestorePoint {
    /// An approval that skipped the Guard, for other crates' tests only (see
    /// the matching constructor on the tool approval).
    #[must_use]
    pub fn for_test() -> AuthorizedRestorePoint {
        AuthorizedRestorePoint(())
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
    // Last, so the more useful reasons are given first. See `ToolOp::is_available`.
    if !op.is_available() {
        return Err(Refusal::NotInThisBuild(ActionKind::RunTool));
    }
    Ok(AuthorizedTool { op: op.clone() })
}

#[cfg(test)]
#[path = "tool_tests.rs"]
pub(crate) mod tests;
