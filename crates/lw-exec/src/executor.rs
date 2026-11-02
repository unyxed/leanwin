//! The Executor: runs one approved action at a time, through one open handle (S3, S5).
//!
//! Why it exists: this is the only code that changes the filesystem. For every action it
//! (1) writes an intent record to the journal, (2) opens the target without following a link,
//! (3) reads the target's real path and facts from *that handle*, (4) asks the Guard to authorize
//! with those facts, and only then (5) acts through the same handle, then (6) writes the result.
//! There is no code path that deletes a path directly, and no recursive delete: a folder goes
//! only when it is empty, so anything inside it that no rule claimed keeps it alive.

use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use lw_safety::{
    Action, ActionKind, Authorized, CanonicalPath, GuardContext, ItemIdentity, Refusal, Requester,
    RestorePointStatus, TargetFacts, Usage, authorize, authorize_quarantine_destination,
    canonicalize,
};
use lw_win::WinError;
use lw_win::fs::Handle;
use lw_win::mutate::{delete, open_for_action, rename};
use serde_json::{Value, json};

use crate::journal::Journal;
use crate::quarantine::{QuarantineRoots, append_manifest, item_folder};

/// The longest the results of a batch stay unflushed (docs/ARCHITECTURE.md section 7).
pub const RESULT_FLUSH_INTERVAL: Duration = Duration::from_millis(50);

/// What happened to an item that was acted on.
#[derive(Debug)]
pub enum Done {
    /// The item was deleted.
    Deleted,
    /// The item was a link and only the link was removed.
    LinkRemoved,
    /// The item was moved into the undo store.
    Quarantined {
        /// Where it is now.
        destination: PathBuf,
    },
    /// The item was moved back out of the undo store.
    Restored {
        /// Where it is now (its original place, or a "(restored)" name next to it).
        destination: PathBuf,
    },
    /// An expired item was removed from the undo store for good.
    Purged,
    /// A restore point was made.
    RestorePointMade,
    /// An official Windows tool ran and finished its work.
    ToolRan {
        /// The tool's exit code (0, or 3010 when a restart is needed).
        exit_code: i32,
        /// Windows asked for a restart.
        reboot_needed: bool,
        /// The start of what the tool printed.
        output: String,
    },
}

/// The result of one action. Every variant is journaled.
#[derive(Debug)]
pub enum Outcome {
    /// The action ran.
    Done(Done),
    /// The action was not attempted or did not apply, for a reason that is not an error
    /// (the item is gone, in use, not empty...).
    Skipped(&'static str),
    /// The Guard said no.
    Refused(Refusal),
    /// Windows reported an unexpected error.
    Failed(WinError),
    /// An official Windows tool could not be started, or ended with an error code.
    ToolFailed {
        /// The exit code, or `None` when the tool could not be started.
        exit_code: Option<i32>,
        /// The start of what the tool printed (or why it could not be started).
        output: String,
    },
}

impl Outcome {
    /// `ok`, `skipped`, `refused` or `failed`.
    #[must_use]
    pub fn status(&self) -> &'static str {
        match self {
            Outcome::Done(_) => "ok",
            Outcome::Skipped(_) => "skipped",
            Outcome::Refused(_) => "refused",
            Outcome::Failed(_) | Outcome::ToolFailed { .. } => "failed",
        }
    }

    /// A stable code for the journal and the reports.
    #[must_use]
    pub fn code(&self) -> String {
        match self {
            Outcome::Done(Done::Deleted) => "deleted".to_string(),
            Outcome::Done(Done::LinkRemoved) => "link_removed".to_string(),
            Outcome::Done(Done::Quarantined { .. }) => "quarantined".to_string(),
            Outcome::Done(Done::Restored { .. }) => "restored".to_string(),
            Outcome::Done(Done::Purged) => "purged".to_string(),
            Outcome::Done(Done::RestorePointMade) => "restore_point_made".to_string(),
            Outcome::Done(Done::ToolRan {
                reboot_needed: false,
                ..
            }) => "tool_ran".to_string(),
            Outcome::Done(Done::ToolRan {
                reboot_needed: true,
                ..
            }) => "tool_ran_reboot_needed".to_string(),
            Outcome::ToolFailed {
                exit_code: Some(code),
                ..
            } => format!("tool_failed:{code}"),
            Outcome::ToolFailed {
                exit_code: None, ..
            } => "tool_not_started".to_string(),
            Outcome::Skipped(code) => (*code).to_string(),
            Outcome::Refused(refusal) => refusal.code().to_string(),
            Outcome::Failed(error) => {
                format!("{}:0x{:08X}", error.api, error.hresult.cast_unsigned())
            }
        }
    }
}

/// Runs actions for one session.
#[derive(Debug)]
pub struct Executor<'a> {
    pub(crate) ctx: &'a GuardContext,
    usage: Usage,
    pub(crate) journal: Journal,
    pub(crate) quarantine: QuarantineRoots,
    session: String,
    next_item: u64,
    /// Whether a restore point exists for this run (S12). Only the Executor's own restore-point
    /// steps change it; no caller can state it.
    pub(crate) restore: RestorePointStatus,
}

/// Where a quarantined item will go.
struct QuarantinePlan {
    /// This item's number within the session, fixed when the batch is planned.
    n: u64,
    root: PathBuf,
    folder: PathBuf,
    destination: PathBuf,
}

impl<'a> Executor<'a> {
    /// Starts a session. `journal_dir` and the quarantine roots are always supplied by the
    /// caller; nothing here reads the real user folders.
    pub fn new(
        ctx: &'a GuardContext,
        journal_dir: &std::path::Path,
        quarantine: QuarantineRoots,
        session: &str,
    ) -> io::Result<Executor<'a>> {
        Ok(Executor {
            ctx,
            usage: Usage::default(),
            journal: Journal::create(journal_dir, session)?,
            quarantine,
            session: session.to_string(),
            next_item: 1,
            restore: RestorePointStatus::NotDone,
        })
    }

    /// Starts a session for another user's profile: the administrator copy of LeanWin, which
    /// must write its journal where that user's History and start-up recovery look. The journal
    /// folder must lie inside `profile`, and no link on the way is followed (see
    /// [`Journal::create_in_profile`]).
    pub fn new_for_profile(
        ctx: &'a GuardContext,
        profile: &std::path::Path,
        journal_dir: &std::path::Path,
        quarantine: QuarantineRoots,
        session: &str,
    ) -> io::Result<Executor<'a>> {
        Ok(Executor {
            ctx,
            usage: Usage::default(),
            journal: Journal::create_in_profile(profile, journal_dir, session)?,
            quarantine,
            session: session.to_string(),
            next_item: 1,
            restore: RestorePointStatus::NotDone,
        })
    }

    /// The journal file of this session.
    #[must_use]
    pub fn journal_path(&self) -> &std::path::Path {
        self.journal.path()
    }

    /// Runs one action. An `Err` means the journal could not be written; in that case the action
    /// was either not started, or finished without its result record (recovery finds it).
    pub fn run(&mut self, action: &Action, who: Requester<'_>) -> io::Result<Outcome> {
        let mut outcomes = self.run_batch(&[(action, who)])?;
        outcomes.pop().ok_or_else(|| io::Error::other("no outcome"))
    }

    /// Runs several actions as one group. Every intent is written first and made durable with a
    /// single flush, and only then does the first action run, so a crash always leaves an intent
    /// behind for anything that may have happened. Results are flushed at most every
    /// [`RESULT_FLUSH_INTERVAL`]; if the program dies before a flush, recovery works out from
    /// the disk what became of those actions. Outcomes come back in the order given.
    pub fn run_batch(&mut self, items: &[(&Action, Requester<'_>)]) -> io::Result<Vec<Outcome>> {
        let mut planned = Vec::with_capacity(items.len());
        for (action, who) in items {
            let kind = action.kind();
            let Some(identity) = action.target() else {
                let seq = self
                    .journal
                    .intent_unflushed(&json!({ "action": kind_name(kind) }))?;
                planned.push((seq, Err("not_a_quarantine"), true));
                continue;
            };
            let plan = if kind == ActionKind::Quarantine {
                self.plan_quarantine(identity)
            } else {
                Err("not_a_quarantine")
            };
            let seq = self.journal.intent_unflushed(&intent_details(
                kind,
                identity,
                *who,
                plan.as_ref().ok().map(|p| &p.destination),
            ))?;
            planned.push((seq, plan, false));
        }
        self.journal.flush()?;
        abort_for_crash_test("LEANWIN_TEST_ABORT_AFTER_INTENT");

        let mut outcomes = Vec::with_capacity(items.len());
        let mut last_flush = Instant::now();
        for ((action, who), (seq, plan, no_target)) in items.iter().zip(planned) {
            let outcome = match (action.target(), no_target) {
                (Some(identity), false) => self.perform(action, identity, *who, plan),
                _ => Outcome::Refused(Refusal::NotInThisBuild(action.kind())),
            };
            abort_for_crash_test("LEANWIN_TEST_ABORT_AFTER_ACT");
            self.record_result(seq, &outcome)?;
            if last_flush.elapsed() >= RESULT_FLUSH_INTERVAL {
                self.journal.flush()?;
                last_flush = Instant::now();
            }
            outcomes.push(outcome);
        }
        self.journal.flush()?;
        Ok(outcomes)
    }

    /// Writes the result and flushes it at once (used for single, stand-alone operations).
    pub(crate) fn finish(&mut self, seq: u64, outcome: &Outcome) -> io::Result<()> {
        self.record_result(seq, outcome)?;
        self.journal.flush()
    }

    fn record_result(&mut self, seq: u64, outcome: &Outcome) -> io::Result<()> {
        let detail = match outcome {
            Outcome::Refused(refusal) => Some(refusal.to_string()),
            Outcome::Done(Done::Quarantined { destination } | Done::Restored { destination }) => {
                Some(destination.display().to_string())
            }
            Outcome::Failed(error) => Some(error.to_string()),
            Outcome::Done(Done::ToolRan { output, .. }) | Outcome::ToolFailed { output, .. } => {
                Some(output.clone())
            }
            _ => None,
        };
        self.journal
            .result_unflushed(seq, outcome.status(), &outcome.code(), detail.as_deref())
    }

    fn plan_quarantine(&mut self, identity: &ItemIdentity) -> Result<QuarantinePlan, &'static str> {
        let root = self
            .quarantine
            .root_for(identity.path.drive())
            .ok_or("no_quarantine_root")?
            .to_path_buf();
        let name = identity.path.file_name().ok_or("no_file_name")?;
        let n = self.next_item;
        let folder = item_folder(&root, &self.session, n);
        self.next_item += 1;
        let destination = folder.join(name);
        Ok(QuarantinePlan {
            n,
            root,
            folder,
            destination,
        })
    }

    fn perform(
        &mut self,
        action: &Action,
        identity: &ItemIdentity,
        who: Requester<'_>,
        plan: Result<QuarantinePlan, &'static str>,
    ) -> Outcome {
        // Not implemented yet, and not a reason to touch anything.
        if action.kind() == ActionKind::Recycle {
            return Outcome::Skipped("recycle_not_available_yet");
        }
        // Folders are only ever deleted when empty. Moving a whole folder into the undo store in
        // one rename could carry protected contents (a `.git`, say) into a store that is purged
        // later, so that is not offered until the review features need it.
        if action.kind() == ActionKind::Quarantine && identity.is_dir {
            return Outcome::Skipped("folder_quarantine_unsupported");
        }

        let handle = match open_for_action(&identity.path.to_string()) {
            Ok(handle) => handle,
            Err(e) => return open_failure(e),
        };
        let final_path = match handle.final_path() {
            Ok(path) => path,
            Err(e) => return Outcome::Failed(e),
        };
        let Ok(final_path) = CanonicalPath::from_final_path(&final_path) else {
            return Outcome::Skipped("path_unusable");
        };
        let file = match handle.facts() {
            Ok(file) => file,
            Err(e) => return Outcome::Failed(e),
        };
        let facts = TargetFacts { final_path, file };
        let approved = match authorize(self.ctx, &mut self.usage, action, who, &facts) {
            Ok(approved) => approved,
            Err(refusal) => return Outcome::Refused(refusal),
        };

        match approved.kind() {
            ActionKind::Delete => delete_item(&handle, &approved),
            ActionKind::Quarantine => {
                self.quarantine_item(&handle, &approved, plan, &requester_name(who))
            }
            kind => Outcome::Refused(Refusal::NotInThisBuild(kind)),
        }
    }

    fn quarantine_item(
        &mut self,
        handle: &Handle,
        approved: &Authorized,
        plan: Result<QuarantinePlan, &'static str>,
        requester: &str,
    ) -> Outcome {
        let plan = match plan {
            Ok(plan) => plan,
            Err(code) => return Outcome::Skipped(code),
        };
        let Ok(destination) = canonicalize(&plan.destination.display().to_string()) else {
            return Outcome::Skipped("destination_unusable");
        };
        if let Err(refusal) = authorize_quarantine_destination(self.ctx, approved, &destination) {
            return Outcome::Refused(refusal);
        }
        if std::fs::create_dir_all(&plan.folder).is_err() {
            return Outcome::Skipped("destination_unwritable");
        }
        let identity = approved.identity();
        let manifest = json!({
            "n": plan.n,
            "original": identity.path.to_string(),
            "stored": plan.destination.display().to_string(),
            "size": identity.size,
            "last_write": identity.last_write,
            "file_id": identity.file_id.to_string(),
            "volume": identity.volume_serial,
            "requester": requester,
            "at": self.ctx.now,
        });
        if append_manifest(&plan.root, &self.session, &manifest).is_err() {
            return Outcome::Skipped("manifest_unwritable");
        }
        match rename(handle, &plan.destination.display().to_string()) {
            Ok(()) => Outcome::Done(Done::Quarantined {
                destination: plan.destination,
            }),
            Err(e) => move_failure(e),
        }
    }
}

fn delete_item(handle: &Handle, approved: &Authorized) -> Outcome {
    match delete(handle) {
        Ok(()) if approved.link_only() => Outcome::Done(Done::LinkRemoved),
        Ok(()) => Outcome::Done(Done::Deleted),
        Err(e) if e.hresult == WinError::DIR_NOT_EMPTY => Outcome::Skipped("not_empty"),
        Err(e) if e.hresult == WinError::SHARING_VIOLATION => Outcome::Skipped("in_use"),
        Err(e) => Outcome::Failed(e),
    }
}

pub(crate) fn open_failure(e: WinError) -> Outcome {
    if e.is_not_found() {
        Outcome::Skipped("gone")
    } else if e.hresult == WinError::SHARING_VIOLATION {
        Outcome::Skipped("in_use")
    } else {
        Outcome::Failed(e)
    }
}

pub(crate) fn move_failure(e: WinError) -> Outcome {
    match e.hresult {
        h if h == WinError::NOT_SAME_DEVICE => Outcome::Skipped("cross_volume"),
        h if h == WinError::ALREADY_EXISTS || h == WinError::FILE_EXISTS => {
            Outcome::Skipped("destination_exists")
        }
        h if h == WinError::SHARING_VIOLATION => Outcome::Skipped("in_use"),
        _ => Outcome::Failed(e),
    }
}

/// Crash-recovery tests re-run the test program as a child with one of these variables set, and
/// the child dies here exactly as a power cut would: no destructors, no flushing. The check is
/// compiled only into debug builds, which are confined to test roots anyway (S16).
fn abort_for_crash_test(variable: &str) {
    if cfg!(debug_assertions) && std::env::var_os(variable).is_some() {
        let _previous_mode = lw_win::process::suppress_crash_dialogs();
        std::process::abort();
    }
}

/// Who asked, as written in the journal and the manifest.
pub(crate) fn requester_name(who: Requester<'_>) -> String {
    match who {
        Requester::Rule(meta) => meta.id.to_string(),
        Requester::UserReview => "user-review".to_string(),
    }
}

fn kind_name(kind: ActionKind) -> &'static str {
    match kind {
        ActionKind::Delete => "delete",
        ActionKind::Quarantine => "quarantine",
        ActionKind::Recycle => "recycle",
        ActionKind::RunTool => "run_tool",
        ActionKind::HardlinkReplace => "hardlink_replace",
    }
}

fn intent_details(
    kind: ActionKind,
    identity: &ItemIdentity,
    who: Requester<'_>,
    destination: Option<&PathBuf>,
) -> Value {
    let requester = requester_name(who);
    json!({
        "action": kind_name(kind),
        "path": identity.path.to_string(),
        "requester": requester,
        "scan": {
            "size": identity.size,
            "last_write": identity.last_write,
            "file_id": identity.file_id.to_string(),
            "volume": identity.volume_serial,
            "is_dir": identity.is_dir,
        },
        "destination": destination.map(|d| d.display().to_string()),
    })
}
