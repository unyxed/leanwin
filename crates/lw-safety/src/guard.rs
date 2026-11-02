//! The Guard: the one function that decides whether an action may happen (S1 to S16).
//!
//! Why it exists: every filesystem change goes through the Executor, and the Executor accepts
//! only an [`Authorized`] token. The only way to get one is [`authorize`], which runs the checks
//! below in a fixed order and stops at the first refusal. It is a pure function: everything it
//! needs about the file on disk is passed in as [`TargetFacts`], gathered by the caller from an
//! open handle immediately before the action. That is what makes it testable without a disk.
//!
//! Check order (docs/ARCHITECTURE.md section 5): action supported, confinement (S16), path is
//! still the one that was authorized (S5), protected list (S2), the rule claims the path (S1),
//! tier and mode (S9, S10, S13), admin, what the file really is (S4, S14, D15, delete pending,
//! changed since scan), age, quotas.
//!
//! A rule claims a path through its `roots`, `include` and `exclude` (see `claim`).

use std::collections::{HashMap, HashSet};
use std::fmt;

use lw_core::{Mode, RuleId, Tier};
use lw_win::fs::FileFacts;

use crate::action::{Action, ActionKind, ItemIdentity};
use crate::canonical::CanonicalPath;
use crate::claim::{Patterns, claims};
use crate::confine::Confinement;
use crate::protected::{Origin, ProtectedHit, ProtectedList};

/// Most items one rule may remove in a session without an explicit large-run confirmation.
const MAX_ITEMS_PER_RULE: u64 = 100_000;
/// Most bytes one rule may remove in a session without an explicit large-run confirmation.
const MAX_BYTES_PER_RULE: u64 = 200 * 1024 * 1024 * 1024;
/// Usage key for items approved one by one in a review feature.
const REVIEW_KEY: &str = "<review>";

/// What the Guard needs to know about a catalog rule.
#[derive(Debug, Clone)]
pub struct RuleMeta {
    /// The rule's id.
    pub id: RuleId,
    /// Its risk tier.
    pub tier: Tier,
    /// What the user chose for it.
    pub mode: Mode,
    /// The strongest mode the catalog allows for it.
    pub max_mode: Mode,
    /// The folders the rule claims (its `roots`).
    pub roots: Vec<CanonicalPath>,
    /// Patterns, relative to a root, that the rule claims (its `include`).
    pub include: Patterns,
    /// Patterns, relative to a root, that are never claimed (its `exclude`).
    pub exclude: Patterns,
    /// True when the rule needs an elevated process.
    pub needs_admin: bool,
    /// Items modified more recently than this many `FILETIME` ticks ago are skipped.
    pub min_age_ticks: Option<i64>,
    /// A `moderate` rule that documents why it deletes instead of quarantining.
    pub quarantine_optout: bool,
    /// The rule may remove a link itself (never what it points to).
    pub allow_link_target: bool,
}

/// Who is asking.
#[derive(Debug, Clone, Copy)]
pub enum Requester<'a> {
    /// A catalog rule.
    Rule(&'a RuleMeta),
    /// A review feature acting on an item the user approved individually.
    UserReview,
}

/// What the caller read from the open handle right before acting.
#[derive(Debug, Clone)]
pub struct TargetFacts {
    /// The real path of the open handle, canonicalized again (S5).
    pub final_path: CanonicalPath,
    /// Attributes, identity, size and reparse information.
    pub file: FileFacts,
}

/// Per-session limits. They cannot be switched off: the fields are private.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    max_items: u64,
    max_bytes: u64,
}

impl Limits {
    /// The standard limits from SAFETY section 4.
    #[must_use]
    pub fn standard() -> Limits {
        Limits {
            max_items: MAX_ITEMS_PER_RULE,
            max_bytes: MAX_BYTES_PER_RULE,
        }
    }

    /// True when one rule touching `items` items and `bytes` bytes is unusually large, so the
    /// plan screen must ask for an explicit confirmation before the Guard lets it run.
    #[must_use]
    pub fn exceeded_by(&self, items: u64, bytes: u64) -> bool {
        items > self.max_items || bytes > self.max_bytes
    }
}

#[cfg(test)]
impl Limits {
    /// Small limits so tests can reach the quota without thousands of items.
    pub(crate) fn for_test(max_items: u64, max_bytes: u64) -> Limits {
        Limits {
            max_items,
            max_bytes,
        }
    }

    pub(crate) fn max_items(&self) -> u64 {
        self.max_items
    }

    pub(crate) fn max_bytes(&self) -> u64 {
        self.max_bytes
    }
}

/// Everything the Guard knows about the session.
#[derive(Debug, Clone)]
pub struct GuardContext {
    /// The compiled protected list.
    pub protected: ProtectedList,
    /// Where actions are allowed to happen.
    pub confinement: Confinement,
    /// True when the process is elevated.
    pub elevated: bool,
    /// The current time as Windows `FILETIME` ticks.
    pub now: i64,
    /// Session limits.
    pub limits: Limits,
    /// Rules whose unusually large run the user confirmed on the plan screen.
    pub large_run_confirmed: HashSet<String>,
}

/// What has been authorized so far this session, per rule.
#[derive(Debug, Default)]
pub struct Usage {
    per_rule: HashMap<String, (u64, u64)>,
}

impl Usage {
    /// Items and bytes authorized so far for `key`.
    #[must_use]
    pub fn of(&self, key: &str) -> (u64, u64) {
        self.per_rule.get(key).copied().unwrap_or((0, 0))
    }
}

#[cfg(test)]
impl Usage {
    pub(crate) fn set_for_test(&mut self, key: &str, items: u64, bytes: u64) {
        self.per_rule.insert(key.to_string(), (items, bytes));
    }
}

/// Proof that the Guard approved one action. Cannot be built outside this module and cannot be
/// cloned, so the Executor can only act on what was really authorized.
#[derive(Debug)]
pub struct Authorized {
    kind: ActionKind,
    identity: ItemIdentity,
    link_only: bool,
}

impl Authorized {
    /// The approved kind of action.
    #[must_use]
    pub fn kind(&self) -> ActionKind {
        self.kind
    }

    /// The approved item.
    #[must_use]
    pub fn identity(&self) -> &ItemIdentity {
        &self.identity
    }

    /// True when the target is a link: remove only the link, never what it points to (S4).
    #[must_use]
    pub fn link_only(&self) -> bool {
        self.link_only
    }
}

/// Why the Guard said no. Each variant has a plain-language message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The action kind has no target or is not implemented yet.
    NotInThisBuild(ActionKind),
    /// A development build only acts inside test roots (S16).
    OutsideConfinement,
    /// A quarantine destination is on another volume, so a rename cannot be instant (S10).
    CrossVolume,
    /// A restore or purge named something that is not inside the undo store (S2).
    NotInQuarantine,
    /// The path read from the open handle is not the path that was approved (S5).
    PathChanged,
    /// The path is on the protected list (S2).
    Protected(ProtectedHit),
    /// No rule claims this path (S1).
    NotClaimed,
    /// Review features must use the Recycle Bin or quarantine, never delete directly (S13).
    ReviewCannotDeleteDirectly,
    /// The user turned the rule off.
    RuleOff,
    /// Auto is only allowed for safe rules whose catalog entry allows it (S9).
    AutoNotAllowed,
    /// System-tier changes go through the official tool, never through files (S6).
    SystemTierNeedsTool,
    /// This tier must be quarantined instead of deleted (S10).
    QuarantineRequired,
    /// Only review items may go to the Recycle Bin.
    RecycleNotAllowed,
    /// The rule needs an elevated process.
    NeedsAdmin,
    /// A delete is already pending on the item.
    DeletePending,
    /// The item is a link and the rule may not remove links (S4).
    ReparsePoint,
    /// The item is a cloud placeholder (S14).
    CloudPlaceholder,
    /// The item is marked as a system file (D15).
    SystemFile,
    /// The item is not the one that was scanned.
    ChangedSinceScan,
    /// The item was modified too recently for this rule.
    TooNew,
    /// The rule would remove more items than one session may remove without confirmation.
    QuotaItems,
    /// The rule would remove more data than one session may remove without confirmation.
    QuotaBytes,
    /// Development builds never start Windows tools; only a release build or the sandbox does (S16).
    ToolsConfined,
    /// The rule is not a system rule, or does not own this operation (S6).
    ToolNotForThisRule,
    /// A restore point is required first, or the user must choose to go without one (S12).
    NoRestorePoint,
}

impl Refusal {
    /// Every code [`Refusal::code`] can return. A test provokes each one.
    pub const ALL_CODES: &'static [&'static str] = &[
        "not_in_this_build",
        "outside_confinement",
        "cross_volume",
        "not_in_quarantine",
        "path_changed",
        "protected",
        "not_claimed",
        "review_cannot_delete_directly",
        "rule_off",
        "auto_not_allowed",
        "system_tier_needs_tool",
        "quarantine_required",
        "recycle_not_allowed",
        "needs_admin",
        "delete_pending",
        "reparse_point",
        "cloud_placeholder",
        "system_file",
        "changed_since_scan",
        "too_new",
        "quota_items",
        "quota_bytes",
        "tools_confined",
        "tool_not_for_this_rule",
        "no_restore_point",
    ];

    /// A stable machine-readable code, written to the journal.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Refusal::NotInThisBuild(_) => "not_in_this_build",
            Refusal::OutsideConfinement => "outside_confinement",
            Refusal::CrossVolume => "cross_volume",
            Refusal::NotInQuarantine => "not_in_quarantine",
            Refusal::PathChanged => "path_changed",
            Refusal::Protected(_) => "protected",
            Refusal::NotClaimed => "not_claimed",
            Refusal::ReviewCannotDeleteDirectly => "review_cannot_delete_directly",
            Refusal::RuleOff => "rule_off",
            Refusal::AutoNotAllowed => "auto_not_allowed",
            Refusal::SystemTierNeedsTool => "system_tier_needs_tool",
            Refusal::QuarantineRequired => "quarantine_required",
            Refusal::RecycleNotAllowed => "recycle_not_allowed",
            Refusal::NeedsAdmin => "needs_admin",
            Refusal::DeletePending => "delete_pending",
            Refusal::ReparsePoint => "reparse_point",
            Refusal::CloudPlaceholder => "cloud_placeholder",
            Refusal::SystemFile => "system_file",
            Refusal::ChangedSinceScan => "changed_since_scan",
            Refusal::TooNew => "too_new",
            Refusal::QuotaItems => "quota_items",
            Refusal::QuotaBytes => "quota_bytes",
            Refusal::ToolsConfined => "tools_confined",
            Refusal::ToolNotForThisRule => "tool_not_for_this_rule",
            Refusal::NoRestorePoint => "no_restore_point",
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Refusal::NotInThisBuild(_) => "This kind of action is not available yet.",
            Refusal::OutsideConfinement => {
                "This is a development build, which only works inside test folders."
            }
            Refusal::CrossVolume => {
                "The undo folder is on a different drive, so the item cannot be moved there instantly."
            }
            Refusal::NotInQuarantine => "That item is not in the undo folder.",
            Refusal::PathChanged => "The item is not at the place that was approved.",
            Refusal::Protected(_) => "This location is protected and is never cleaned.",
            Refusal::NotClaimed => "No cleaning rule covers this item.",
            Refusal::ReviewCannotDeleteDirectly => {
                "Items you choose yourself go to the Recycle Bin or the undo folder, not straight deletion."
            }
            Refusal::RuleOff => "This rule is turned off.",
            Refusal::AutoNotAllowed => "This rule is not allowed to run on its own.",
            Refusal::SystemTierNeedsTool => "Windows-managed storage is only changed with the official Windows tool.",
            Refusal::QuarantineRequired => "This kind of item is moved to the undo folder, not deleted.",
            Refusal::RecycleNotAllowed => "Only items you review yourself can go to the Recycle Bin.",
            Refusal::NeedsAdmin => "This needs administrator rights.",
            Refusal::DeletePending => "Windows is already deleting this item.",
            Refusal::ReparsePoint => "This is a link, and links are never followed.",
            Refusal::CloudPlaceholder => "This is a cloud file that is not stored on this PC, so it was left alone.",
            Refusal::SystemFile => "This is marked as a system file, so it was left alone.",
            Refusal::ChangedSinceScan => "This item changed after it was scanned, so it was skipped.",
            Refusal::TooNew => "This item was changed too recently.",
            Refusal::QuotaItems => "This would remove an unusually large number of items without confirmation.",
            Refusal::QuotaBytes => "This would remove an unusually large amount of data without confirmation.",
            Refusal::ToolsConfined => {
                "This is a development build, which never runs Windows' own cleanup tools."
            }
            Refusal::ToolNotForThisRule => {
                "This cleanup is not allowed to run that Windows tool."
            }
            Refusal::NoRestorePoint => {
                "A restore point is needed first, or you must choose to go on without one."
            }
        })
    }
}

impl std::error::Error for Refusal {}

/// Decides whether `action` may run. `facts` must come from an open handle on the target,
/// read immediately before acting. On success the item is counted against the session quota.
pub fn authorize(
    ctx: &GuardContext,
    usage: &mut Usage,
    action: &Action,
    who: Requester<'_>,
    facts: &TargetFacts,
) -> Result<Authorized, Refusal> {
    let kind = action.kind();
    let Some(identity) = action.target() else {
        return Err(Refusal::NotInThisBuild(kind));
    };

    if !ctx.confinement.permits(&identity.path) {
        return Err(Refusal::OutsideConfinement);
    }
    if facts.final_path != identity.path {
        return Err(Refusal::PathChanged);
    }

    let origin = match who {
        Requester::Rule(meta) => Origin::Rule(&meta.id),
        Requester::UserReview => Origin::UserReview,
    };
    ctx.protected
        .check(&identity.path, origin)
        .map_err(Refusal::Protected)?;

    match who {
        Requester::Rule(meta) => check_rule(meta, kind, &identity.path, ctx)?,
        Requester::UserReview => check_review(kind)?,
    }

    let allow_link = match who {
        Requester::Rule(meta) => meta.allow_link_target,
        Requester::UserReview => false,
    };
    check_facts(identity, &facts.file, allow_link)?;

    if let Requester::Rule(meta) = who
        && let Some(min) = meta.min_age_ticks
        && ctx.now.saturating_sub(facts.file.last_write) < min
    {
        return Err(Refusal::TooNew);
    }

    let key = match who {
        Requester::Rule(meta) => meta.id.as_str(),
        Requester::UserReview => REVIEW_KEY,
    };
    check_quota(ctx, usage, key, facts.file.size)?;

    let entry = usage.per_rule.entry(key.to_string()).or_insert((0, 0));
    entry.0 = entry.0.saturating_add(1);
    entry.1 = entry.1.saturating_add(facts.file.size);

    Ok(Authorized {
        kind,
        identity: identity.clone(),
        link_only: facts.file.is_reparse_point(),
    })
}

/// Checks where a quarantined item is about to go. The source was already approved by
/// [`authorize`]; this adds the checks that only the destination can fail: it must be inside the
/// confinement (S16) and on the same drive, because the move is a rename, not a copy (S10).
/// The destination is deliberately *not* run through the protected list: the undo folder is
/// LeanWin's own protected folder, and moving things into it is its whole purpose.
pub fn authorize_quarantine_destination(
    ctx: &GuardContext,
    approved: &Authorized,
    destination: &CanonicalPath,
) -> Result<(), Refusal> {
    if approved.kind != ActionKind::Quarantine {
        return Err(Refusal::NotInThisBuild(approved.kind));
    }
    if !ctx.confinement.permits(destination) {
        return Err(Refusal::OutsideConfinement);
    }
    if destination.drive() != approved.identity.path.drive() {
        return Err(Refusal::CrossVolume);
    }
    Ok(())
}

/// Checks a restore: moving `stored` (inside the undo store at `quarantine_root`) back to
/// `destination`, where it came from. The undo store is protected from being a *target*, so this
/// is its own narrow door: the source must be strictly inside the store, the destination must
/// pass confinement and the protected list for whoever put the item there (so a restore can never
/// put something back into a place that has since become protected), and both must be on one
/// drive because the move is a rename.
pub fn authorize_restore(
    ctx: &GuardContext,
    quarantine_root: &CanonicalPath,
    stored: &CanonicalPath,
    destination: &CanonicalPath,
    who: Requester<'_>,
) -> Result<(), Refusal> {
    if !ctx.confinement.permits(stored) || !ctx.confinement.permits(destination) {
        return Err(Refusal::OutsideConfinement);
    }
    if !is_strictly_inside(stored, quarantine_root) {
        return Err(Refusal::NotInQuarantine);
    }
    if stored.drive() != destination.drive() {
        return Err(Refusal::CrossVolume);
    }
    let origin = match who {
        Requester::Rule(meta) => Origin::Rule(&meta.id),
        Requester::UserReview => Origin::UserReview,
    };
    ctx.protected
        .check(destination, origin)
        .map_err(Refusal::Protected)
}

/// Checks removing an expired item from the undo store: it must be strictly inside the store
/// (never the store's root, never anything outside it) and inside the confinement.
pub fn authorize_purge(
    ctx: &GuardContext,
    quarantine_root: &CanonicalPath,
    stored: &CanonicalPath,
) -> Result<(), Refusal> {
    if !ctx.confinement.permits(stored) {
        return Err(Refusal::OutsideConfinement);
    }
    if !is_strictly_inside(stored, quarantine_root) {
        return Err(Refusal::NotInQuarantine);
    }
    Ok(())
}

fn is_strictly_inside(path: &CanonicalPath, root: &CanonicalPath) -> bool {
    path.starts_with(root) && path.depth() > root.depth()
}

/// Claim, mode and tier checks for a catalog rule.
fn check_rule(
    meta: &RuleMeta,
    kind: ActionKind,
    path: &CanonicalPath,
    ctx: &GuardContext,
) -> Result<(), Refusal> {
    if !claims(&meta.roots, &meta.include, &meta.exclude, path) {
        return Err(Refusal::NotClaimed);
    }
    match meta.mode {
        Mode::Off => return Err(Refusal::RuleOff),
        Mode::Auto if !(meta.tier.may_be_auto() && meta.max_mode == Mode::Auto) => {
            return Err(Refusal::AutoNotAllowed);
        }
        Mode::Auto | Mode::Ask => {}
    }
    if meta.tier == Tier::System {
        return Err(Refusal::SystemTierNeedsTool);
    }
    match kind {
        ActionKind::Delete => {
            let allowed =
                meta.tier == Tier::Safe || (meta.tier == Tier::Moderate && meta.quarantine_optout);
            if !allowed {
                return Err(Refusal::QuarantineRequired);
            }
        }
        ActionKind::Recycle if meta.tier != Tier::Review => return Err(Refusal::RecycleNotAllowed),
        _ => {}
    }
    if meta.needs_admin && !ctx.elevated {
        return Err(Refusal::NeedsAdmin);
    }
    Ok(())
}

/// A user-approved review item may be quarantined or recycled, never deleted outright (S13).
fn check_review(kind: ActionKind) -> Result<(), Refusal> {
    match kind {
        ActionKind::Delete => Err(Refusal::ReviewCannotDeleteDirectly),
        _ => Ok(()),
    }
}

/// What the item really is right now.
fn check_facts(identity: &ItemIdentity, file: &FileFacts, allow_link: bool) -> Result<(), Refusal> {
    if file.delete_pending {
        return Err(Refusal::DeletePending);
    }
    if file.is_reparse_point() && !allow_link {
        return Err(Refusal::ReparsePoint);
    }
    if file.is_cloud_placeholder() {
        return Err(Refusal::CloudPlaceholder);
    }
    if file.is_system() {
        return Err(Refusal::SystemFile);
    }
    if !identity.matches(file) {
        return Err(Refusal::ChangedSinceScan);
    }
    Ok(())
}

/// Session quotas (SAFETY section 4). A confirmed large run lifts them for that rule only.
fn check_quota(ctx: &GuardContext, usage: &Usage, key: &str, size: u64) -> Result<(), Refusal> {
    if ctx.large_run_confirmed.contains(key) {
        return Ok(());
    }
    let (items, bytes) = usage.of(key);
    if items.saturating_add(1) > ctx.limits.max_items {
        return Err(Refusal::QuotaItems);
    }
    if bytes.saturating_add(size) > ctx.limits.max_bytes {
        return Err(Refusal::QuotaBytes);
    }
    Ok(())
}
