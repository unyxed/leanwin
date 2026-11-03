//! The hand-off file between the normal LeanWin and the administrator copy (SAFETY section 6).
//!
//! Why it exists: LeanWin starts as a normal user. When a plan contains system actions it
//! relaunches itself elevated, and passes the plan in a file. The elevated copy must not trust its
//! own environment for "whose profile is this": a standard user who approves the elevation prompt
//! with a *different* administrator account would otherwise make `%LOCALAPPDATA%` point at the
//! administrator's profile. So the file carries the target user's SID and folders, and this module
//! checks them against the profile list Windows keeps, and fails closed on anything odd (S7).
//!
//! The file sits in a place the normal user can write, so it is untrusted input. Everything in it
//! is validated: format, version, age, the SID's shape and profile, every folder, and every
//! operation (rebuilt through the same checked constructors the planner uses). Even a valid file
//! only lists operations; the elevated copy shows the plan again, asks the user to confirm, and
//! authorizes each operation with the Guard before anything runs.
//!
//! This module only reads and checks. Writing the file is done by `lw-exec`, the only crate
//! allowed to write.

use std::collections::BTreeMap;
use std::fmt;

use lw_safety::{DriveLetter, DriverName, DriverTarget, ToolOp};
use lw_win::WinError;
use lw_win::profile::is_valid_sid;
use lw_win::text::fold_upper;
use serde::{Deserialize, Serialize};

/// The only file format version this build understands.
pub const VERSION: u32 = 1;
/// Largest file we will parse.
pub const MAX_BYTES: usize = 64 * 1024;
/// Most operations one file may carry.
pub const MAX_OPS: usize = 64;
/// Most file rules one file may name.
pub const MAX_RULES: usize = 16;
/// A hand-off older than this is refused (`FILETIME` ticks, 10 minutes).
const MAX_AGE: i64 = 10 * 60 * 10_000_000;
/// How far in the future a hand-off may be dated (clock differences, 60 seconds).
const MAX_SKEW: i64 = 60 * 10_000_000;

/// The user the cleaning is for, as the normal copy saw it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TargetUser {
    /// The user's SID as text.
    pub sid: String,
    /// The user's profile folder.
    pub profile: String,
    /// The user's Known Folders by name. Every one must be inside the profile.
    pub folders: BTreeMap<String, String>,
}

/// The name of the user's profile folder in [`TargetUser::folders`].
pub const PROFILE_FOLDER: &str = "Profile";
/// The name of the user's local app-data folder in [`TargetUser::folders`].
pub const LOCAL_APP_DATA_FOLDER: &str = "LocalAppData";
/// The name of the user's roaming app-data folder in [`TargetUser::folders`]; the settings file
/// lives there.
pub const ROAMING_APP_DATA_FOLDER: &str = "RoamingAppData";
/// The three folders a hand-off carries, and no others.
pub const REQUIRED_FOLDERS: [&str; 3] = [
    PROFILE_FOLDER,
    LOCAL_APP_DATA_FOLDER,
    ROAMING_APP_DATA_FOLDER,
];

impl TargetUser {
    /// The local app-data folder, where the user's LeanWin journals live.
    #[must_use]
    pub fn local_app_data(&self) -> Option<&str> {
        self.folders.get(LOCAL_APP_DATA_FOLDER).map(String::as_str)
    }

    /// Where this user's settings file is (or would be): `LeanWin\config.toml` in their roaming
    /// app-data folder. The administrator copy reads the settings from here, never from its own
    /// profile, because the opt-in for system cleanups is the user's.
    #[must_use]
    pub fn config_path(&self) -> Option<String> {
        let roaming = self.folders.get(ROAMING_APP_DATA_FOLDER)?;
        Some(format!(
            r"{}\LeanWin\config.toml",
            roaming.trim_end_matches(['\\', '/'])
        ))
    }
}

/// One planned operation in file form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum PlannedOp {
    /// See [`ToolOp::CleanComponentStore`].
    CleanComponentStore,
    /// See [`ToolOp::ResetBaseComponentStore`].
    ResetBaseComponentStore,
    /// See [`ToolOp::DeleteDriver`]; carries the full scan-time identity.
    DeleteDriver {
        /// Name in the driver store.
        published: String,
        /// The vendor's file name.
        original: String,
        /// The vendor.
        provider: String,
        /// Device class GUID.
        class_guid: String,
        /// Driver version text.
        version: String,
        /// Driver date as year, month, day.
        date: Option<(u16, u8, u8)>,
    },
    /// See [`ToolOp::DeleteOldestRestorePoint`].
    DeleteOldestRestorePoint {
        /// The drive letter.
        drive: char,
    },
    /// See [`ToolOp::HibernateReduced`].
    HibernateReduced,
    /// See [`ToolOp::HibernateOff`].
    HibernateOff,
    /// See [`ToolOp::HibernateOn`].
    HibernateOn,
    /// See [`ToolOp::DisableReservedStorage`].
    DisableReservedStorage,
    /// See [`ToolOp::EnableReservedStorage`].
    EnableReservedStorage,
    /// See [`ToolOp::ClearDeliveryOptimizationCache`].
    ClearDeliveryOptimizationCache,
}

impl PlannedOp {
    /// The file form of an operation.
    #[must_use]
    pub fn from_tool_op(op: &ToolOp) -> PlannedOp {
        match op {
            ToolOp::CleanComponentStore => PlannedOp::CleanComponentStore,
            ToolOp::ResetBaseComponentStore => PlannedOp::ResetBaseComponentStore,
            ToolOp::DeleteDriver(t) => PlannedOp::DeleteDriver {
                published: t.name().as_str().to_string(),
                original: t.original().to_string(),
                provider: t.provider().to_string(),
                class_guid: t.class_guid().to_string(),
                version: t.version().to_string(),
                date: t.date(),
            },
            ToolOp::DeleteOldestRestorePoint(d) => {
                PlannedOp::DeleteOldestRestorePoint { drive: d.get() }
            }
            ToolOp::HibernateReduced => PlannedOp::HibernateReduced,
            ToolOp::HibernateOff => PlannedOp::HibernateOff,
            ToolOp::HibernateOn => PlannedOp::HibernateOn,
            ToolOp::DisableReservedStorage => PlannedOp::DisableReservedStorage,
            ToolOp::EnableReservedStorage => PlannedOp::EnableReservedStorage,
            ToolOp::ClearDeliveryOptimizationCache => PlannedOp::ClearDeliveryOptimizationCache,
        }
    }

    /// Rebuilds the operation through the checked constructors. `None` if any value is invalid.
    fn to_tool_op(&self) -> Option<ToolOp> {
        Some(match self {
            PlannedOp::CleanComponentStore => ToolOp::CleanComponentStore,
            PlannedOp::ResetBaseComponentStore => ToolOp::ResetBaseComponentStore,
            PlannedOp::DeleteDriver {
                published,
                original,
                provider,
                class_guid,
                version,
                date,
            } => ToolOp::DeleteDriver(DriverTarget::new(
                DriverName::parse(published)?,
                original,
                provider,
                class_guid,
                version,
                *date,
            )?),
            PlannedOp::DeleteOldestRestorePoint { drive } => {
                ToolOp::DeleteOldestRestorePoint(DriveLetter::parse(*drive)?)
            }
            PlannedOp::HibernateReduced => ToolOp::HibernateReduced,
            PlannedOp::HibernateOff => ToolOp::HibernateOff,
            PlannedOp::HibernateOn => ToolOp::HibernateOn,
            PlannedOp::DisableReservedStorage => ToolOp::DisableReservedStorage,
            PlannedOp::EnableReservedStorage => ToolOp::EnableReservedStorage,
            PlannedOp::ClearDeliveryOptimizationCache => ToolOp::ClearDeliveryOptimizationCache,
        })
    }
}

/// The file's content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Handoff {
    /// File format version.
    pub version: u32,
    /// When the file was made, as `FILETIME` ticks.
    pub created: i64,
    /// Whom the cleaning is for.
    pub target: TargetUser,
    /// What to do, in order.
    pub ops: Vec<PlannedOp>,
    /// Administrator file rules to run, by id only. The administrator copy scans their folders
    /// itself; the file never carries a path or a file list (D23). Absent in older files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<String>,
}

impl Handoff {
    /// A new hand-off for `ops`.
    #[must_use]
    pub fn new(created: i64, target: TargetUser, ops: &[ToolOp]) -> Handoff {
        Handoff {
            version: VERSION,
            created,
            target,
            ops: ops.iter().map(PlannedOp::from_tool_op).collect(),
            rules: Vec::new(),
        }
    }

    /// The same hand-off, also naming administrator file rules by id.
    #[must_use]
    pub fn with_rules(mut self, rules: Vec<String>) -> Handoff {
        self.rules = rules;
        self
    }

    /// The file text.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }
}

/// A hand-off that passed every check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verified {
    /// Whom the cleaning is for, verified against the profile list.
    pub target: TargetUser,
    /// The operations, rebuilt through the checked constructors.
    pub ops: Vec<ToolOp>,
    /// Ids of the administrator file rules to run. Only their shape is checked here; whether each
    /// is a real rule, an administrator rule, and switched on is checked against the catalog and
    /// the user's settings by the caller.
    pub rules: Vec<String>,
}

/// Why a hand-off was refused. Each one means "do nothing".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandoffError {
    /// The file is larger than [`MAX_BYTES`].
    TooBig,
    /// Not valid, or has unknown or missing fields or operations.
    Malformed,
    /// Made by another version of the format.
    WrongVersion,
    /// Older than ten minutes.
    Stale,
    /// Dated in the future.
    FromTheFuture,
    /// The SID is not shaped like one.
    BadSid,
    /// Windows lists no profile for the SID.
    NoSuchProfile,
    /// The profile in the file is not the one Windows lists for that SID.
    ProfileMismatch,
    /// Windows could not be asked.
    LookupFailed,
    /// A folder is not inside the profile.
    FolderOutsideProfile(String),
    /// The file names a folder other than the two that are allowed.
    UnexpectedFolder(String),
    /// A required folder is missing from the file.
    MissingFolder(&'static str),
    /// The file carries no operations.
    NoOps,
    /// The file carries too many operations.
    TooManyOps,
    /// The operation at this position has an invalid value.
    BadOp(usize),
    /// The rule id at this position is not shaped like one, or repeats an earlier one.
    BadRule(usize),
}

impl fmt::Display for HandoffError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooBig => f.write_str("The hand-off file is too large."),
            Self::Malformed => f.write_str("The hand-off file is not in the expected form."),
            Self::WrongVersion => f.write_str("The hand-off file is from another version."),
            Self::Stale => f.write_str("The hand-off file is too old; start the action again."),
            Self::FromTheFuture => f.write_str("The hand-off file is dated in the future."),
            Self::BadSid => f.write_str("The hand-off file names a user that is not valid."),
            Self::NoSuchProfile => f.write_str("Windows has no profile for the user named."),
            Self::ProfileMismatch => {
                f.write_str("The user's folders do not match what Windows lists for them.")
            }
            Self::LookupFailed => f.write_str("Windows could not confirm whose profile this is."),
            Self::FolderOutsideProfile(name) => {
                write!(f, "The folder {name} is outside the user's profile.")
            }
            Self::UnexpectedFolder(name) => {
                write!(f, "The hand-off file names a folder it may not ({name}).")
            }
            Self::MissingFolder(name) => {
                write!(
                    f,
                    "The hand-off file does not say where the {name} folder is."
                )
            }
            Self::NoOps => f.write_str("The hand-off file has nothing to do."),
            Self::TooManyOps => f.write_str("The hand-off file asks for too many actions."),
            Self::BadOp(n) => write!(f, "Action {} in the hand-off file is not valid.", n + 1),
            Self::BadRule(n) => write!(f, "Rule {} in the hand-off file is not valid.", n + 1),
        }
    }
}

impl std::error::Error for HandoffError {}

/// Checks a hand-off file's text. `now` is the current time in `FILETIME` ticks. `profile_of`
/// asks Windows for the profile folder of a SID (`Ok(None)`: no such profile).
pub fn parse_and_verify(
    text: &str,
    now: i64,
    profile_of: &dyn Fn(&str) -> Result<Option<String>, WinError>,
) -> Result<Verified, HandoffError> {
    if text.len() > MAX_BYTES {
        return Err(HandoffError::TooBig);
    }
    let handoff: Handoff = serde_json::from_str(text).map_err(|_| HandoffError::Malformed)?;
    if handoff.version != VERSION {
        return Err(HandoffError::WrongVersion);
    }
    let age = now.saturating_sub(handoff.created);
    if age < -MAX_SKEW {
        return Err(HandoffError::FromTheFuture);
    }
    if age > MAX_AGE {
        return Err(HandoffError::Stale);
    }

    let target = handoff.target;
    if !is_valid_sid(&target.sid) {
        return Err(HandoffError::BadSid);
    }
    let listed = profile_of(&target.sid)
        .map_err(|_| HandoffError::LookupFailed)?
        .ok_or(HandoffError::NoSuchProfile)?;
    let profile = folded(&target.profile).ok_or(HandoffError::ProfileMismatch)?;
    if folded(&listed).as_deref() != Some(profile.as_str()) {
        return Err(HandoffError::ProfileMismatch);
    }
    // Exactly the three folders the elevated copy needs, nothing else: a user whose Documents
    // live on another drive must still be able to clean, and an unknown name is never trusted.
    // (A roaming folder redirected out of the profile fails the check below, by design.)
    if let Some(name) = target
        .folders
        .keys()
        .find(|k| !REQUIRED_FOLDERS.contains(&k.as_str()))
    {
        return Err(HandoffError::UnexpectedFolder(name.clone()));
    }
    for required in REQUIRED_FOLDERS {
        if !target.folders.contains_key(required) {
            return Err(HandoffError::MissingFolder(required));
        }
    }
    for (name, path) in &target.folders {
        let ok = if name == PROFILE_FOLDER {
            folded(path).as_deref() == Some(profile.as_str())
        } else {
            inside(&profile, path)
        };
        if !ok {
            return Err(HandoffError::FolderOutsideProfile(name.clone()));
        }
    }

    if handoff.ops.is_empty() && handoff.rules.is_empty() {
        return Err(HandoffError::NoOps);
    }
    if handoff.ops.len() > MAX_OPS || handoff.rules.len() > MAX_RULES {
        return Err(HandoffError::TooManyOps);
    }
    for (index, id) in handoff.rules.iter().enumerate() {
        if !is_rule_id(id) || handoff.rules[..index].contains(id) {
            return Err(HandoffError::BadRule(index));
        }
    }
    let mut ops = Vec::with_capacity(handoff.ops.len());
    for (index, planned) in handoff.ops.iter().enumerate() {
        ops.push(planned.to_tool_op().ok_or(HandoffError::BadOp(index))?);
    }
    Ok(Verified {
        target,
        ops,
        rules: handoff.rules,
    })
}

/// A catalog rule id: lower-case letters, digits, dots and dashes, up to 64 characters.
fn is_rule_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
}

/// An absolute `X:\...` path with forward slashes turned into backslashes, no trailing slash, and
/// no `.` or `..` parts, folded the way Windows compares names. `None` for anything else.
fn folded(path: &str) -> Option<String> {
    let normal = path.replace('/', "\\");
    let trimmed = normal.trim_end_matches('\\');
    let bytes = trimmed.as_bytes();
    let absolute =
        bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\';
    if !absolute || trimmed.split('\\').any(|part| part == "." || part == "..") {
        return None;
    }
    fold_upper(trimmed).ok()
}

/// True when `path` is the profile or something below it. `profile` is already folded.
fn inside(profile: &str, path: &str) -> bool {
    folded(path).is_some_and(|p| p == profile || p.starts_with(&format!("{profile}\\")))
}

#[cfg(test)]
#[path = "handoff_tests.rs"]
mod tests;
