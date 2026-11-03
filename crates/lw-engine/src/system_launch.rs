//! Starting a system cleanup from the normal copy of LeanWin: write the hand-off, start the
//! administrator copy (SAFETY section 6).
//!
//! Why it exists: the normal copy plans a cleanup but cannot run it. This turns a plan into a
//! hand-off file for the administrator copy and starts that copy. Everything that can be wrong is
//! found *before* the Windows consent prompt appears, so the user is never asked to approve
//! something that would then be refused:
//!
//! - the plan must contain at least one change, and every change must belong to a rule the user
//!   switched on;
//! - the target user is described from Windows' own answers (the account's SID, the profile list),
//!   never from environment variables;
//! - the exact text that will be written is checked with the same function the administrator copy
//!   uses (`handoff::parse_and_verify`), so a folder moved out of the profile (a redirected roaming
//!   folder, say) is reported here in plain words;
//! - if the copy cannot be started (the user said no at the prompt), the unused file is removed.
//!
//! Writing and starting are done by `lw-exec` only (S3). A development build refuses both (S16).

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use lw_catalog::Catalog;
use lw_core::Mode;
use lw_exec::elevate::start_elevated_copy;
use lw_exec::handoff_store::{discard_handoff, write_handoff};
use lw_safety::{Confinement, ToolOp};
use lw_win::WinError;

use crate::clean::{build_confinement, session_id};
use crate::env::Environment;
use crate::handoff::{
    Handoff, HandoffError, LOCAL_APP_DATA_FOLDER, PROFILE_FOLDER, ROAMING_APP_DATA_FOLDER,
    TargetUser, parse_and_verify,
};
use crate::now_filetime;
use crate::system_run::{Step, system_context, system_rule_meta};

/// Why the administrator copy was not started. Each one means "nothing was changed".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchError {
    /// The plan has no change in it.
    NothingToDo,
    /// This PC could not be described (the account, the profile).
    Setup(String),
    /// The hand-off would not pass the administrator copy's own checks.
    Handoff(HandoffError),
    /// A change in the plan belongs to a rule that is not switched on; carries the rule's name.
    RuleNotOn(String),
    /// The hand-off file could not be written.
    Write(String),
    /// The administrator copy could not be started (including the user declining the prompt).
    Start(String),
}

impl fmt::Display for LaunchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NothingToDo => f.write_str("There is nothing to do in this plan."),
            Self::Setup(why) => write!(f, "LeanWin could not tell whose folders these are: {why}"),
            Self::Handoff(e) => write!(f, "{e}"),
            Self::RuleNotOn(name) => write!(
                f,
                "\"{name}\" is not switched on. Switch it on in Settings first; nothing was started."
            ),
            Self::Write(why) => write!(f, "The plan could not be handed over: {why}"),
            Self::Start(why) => write!(
                f,
                "The administrator copy was not started, so nothing was changed. {why}"
            ),
        }
    }
}

impl std::error::Error for LaunchError {}

/// What was started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launched {
    /// The hand-off file the administrator copy was given (it removes it as it reads it).
    pub handoff: PathBuf,
}

/// Starts the administrator copy for `steps`, on this PC.
pub fn launch(
    steps: &[Step],
    env: &Environment,
    catalog: &Catalog,
) -> Result<Launched, LaunchError> {
    let now = now_filetime();
    let sid = lw_win::profile::current_user_sid()
        .map_err(|e| LaunchError::Setup(format!("Windows would not say who you are ({e}).")))?;
    let elevated = lw_win::process::is_elevated().unwrap_or(false);
    launch_with(
        steps,
        env,
        catalog,
        now,
        &sid,
        &|sid| lw_win::profile::profile_image_path(sid),
        &build_confinement(),
        &real_start(now, elevated),
    )
}

/// The real way to start the administrator copy: the consent prompt, or a fresh console window
/// when this process already is an administrator.
pub fn real_start(now: i64, elevated: bool) -> impl Fn(&Path) -> Result<(), String> {
    move |path| {
        let ctx = system_context(now, elevated).map_err(|e| e.to_string())?;
        start_elevated_copy(&ctx, path).map_err(|e| e.to_string())
    }
}

/// The same, with everything Windows would say supplied by the caller, and `start` doing the
/// actual starting.
#[allow(clippy::too_many_arguments)]
pub fn launch_with(
    steps: &[Step],
    env: &Environment,
    catalog: &Catalog,
    now: i64,
    sid: &str,
    profile_of: &dyn Fn(&str) -> Result<Option<String>, WinError>,
    confinement: &Confinement,
    start: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<Launched, LaunchError> {
    let ops: Vec<ToolOp> = steps
        .iter()
        .filter_map(|s| match s {
            Step::Tool(op) => Some(op.clone()),
            Step::MakeRestorePoint | Step::Files(_) => None,
        })
        .collect();
    let rules: Vec<String> = steps
        .iter()
        .filter_map(|s| match s {
            Step::Files(id) => Some(id.clone()),
            Step::MakeRestorePoint | Step::Tool(_) => None,
        })
        .collect();
    if ops.is_empty() && rules.is_empty() {
        return Err(LaunchError::NothingToDo);
    }
    for id in &rules {
        let rule = catalog
            .rules()
            .iter()
            .find(|r| r.id.as_str() == id)
            .ok_or_else(|| LaunchError::Setup(format!("there is no rule called `{id}`")))?;
        // Only administrator file rules, and only ones the user switched on.
        if !(matches!(rule.kind, lw_catalog::Kind::Paths) && rule.admin) {
            return Err(LaunchError::Setup(format!(
                "\"{}\" is not an administrator cleanup of files",
                rule.name
            )));
        }
        if env.settings.effective(rule).mode == Mode::Off {
            return Err(LaunchError::RuleNotOn(rule.name.clone()));
        }
    }
    for op in &ops {
        match system_rule_meta(catalog, &env.settings, op) {
            Some(meta) if meta.mode != Mode::Off => {}
            Some(_) => return Err(LaunchError::RuleNotOn(rule_name(catalog, op))),
            None => return Err(LaunchError::Setup("a rule is missing".to_string())),
        }
    }

    let folder = |token: &str| {
        env.tokens
            .expand(token)
            .map_err(|e| LaunchError::Setup(e.to_string()))
    };
    let profile = folder("%USERPROFILE%")?;
    let mut folders = BTreeMap::new();
    folders.insert(PROFILE_FOLDER.to_string(), profile.clone());
    folders.insert(LOCAL_APP_DATA_FOLDER.to_string(), folder("%LOCALAPPDATA%")?);
    folders.insert(ROAMING_APP_DATA_FOLDER.to_string(), folder("%APPDATA%")?);
    let target = TargetUser {
        sid: sid.to_string(),
        profile,
        folders,
    };
    let text = Handoff::new(now, target, &ops)
        .with_rules(rules.clone())
        .to_json()
        .map_err(|e| LaunchError::Setup(e.to_string()))?;
    // The exact text, through the exact checks the administrator copy will apply.
    let verified = parse_and_verify(&text, now, profile_of).map_err(LaunchError::Handoff)?;
    if verified.ops != ops || verified.rules != rules {
        return Err(LaunchError::Setup(
            "the plan did not survive the hand-off check unchanged".to_string(),
        ));
    }

    let dir = PathBuf::from(&env.local_app_data)
        .join("LeanWin")
        .join("handoff");
    let id = session_id(now, std::process::id());
    let path = write_handoff(&dir, &id, &text, confinement)
        .map_err(|e| LaunchError::Write(e.to_string()))?;
    if let Err(why) = start(&path) {
        // Best effort: an unused file also expires on its own after ten minutes.
        let _ = discard_handoff(&path, confinement);
        return Err(LaunchError::Start(why));
    }
    Ok(Launched { handoff: path })
}

fn rule_name(catalog: &Catalog, op: &ToolOp) -> String {
    catalog
        .rules()
        .iter()
        .find(|r| r.id.as_str() == op.rule_id())
        .map_or_else(|| op.rule_id().to_string(), |r| r.name.clone())
}

#[cfg(test)]
#[path = "system_launch_tests.rs"]
mod tests;
