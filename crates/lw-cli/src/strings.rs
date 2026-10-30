//! User-facing text for the CLI, kept in one place so it can be translated later.
//! Tone: calm, plain, honest (docs/PRODUCT.md §3).

/// One-line description shown in `--help`.
pub const ABOUT: &str = "Keep Windows lean without breaking it.";

/// Printed when `leanwin` is started with no arguments before the interface exists.
pub const NOT_BUILT_YET: &str = "LeanWin has no screens yet; this early build only reports its version.\nTry: leanwin --version";

/// Help for `leanwin scan`.
pub const SCAN_ABOUT: &str =
    "Show what could be cleaned and how much space it takes. Changes nothing.";
/// Help for `--json`.
pub const JSON_HELP: &str = "Print the answer as JSON for other programs.";
/// Help for `--rule`.
pub const RULE_HELP: &str = "Look at one rule only (for example `user.temp`).";

/// First line of the scan report.
pub const SCAN_HEADER: &str = "This was a look only. Nothing on your PC was changed.";
/// Shown when a rule's folders are not on this PC.
pub const NOT_ON_THIS_PC: &str = "not on this PC";
/// Shown when a rule found nothing to clean.
pub const NOTHING_TO_CLEAN: &str = "nothing to clean";
/// Heading for rules that are switched off.
pub const SWITCHED_OFF: &str = "Switched off";
/// Heading for rules that could not be checked.
pub const COULD_NOT_CHECK: &str = "Could not be checked";
/// Label before the grand total.
pub const TOTAL_LABEL: &str = "Could be cleaned in total";

/// Heading of a dry run.
pub const DRY_RUN_HEADER: &str = "This was a dry run. Nothing on your PC was changed.";
/// Last line of a dry run that found something.
pub const DRY_RUN_FOOTER: &str = "To do this for real, run the same command again with --yes.";
/// Heading of the result of a real run.
pub const RUN_HEADER: &str = "Done. Here is what happened:";
/// Heading for rules that were asked for but cannot be cleaned.
pub const LEFT_OUT: &str = "Left out";
/// Label before the space given back.
pub const FREED_LABEL: &str = "Space freed";
/// Label before the space held in the undo store.
pub const HELD_LABEL: &str = "Held in the undo store";
/// Start of the hint on how to undo a session.
pub const UNDO_HINT: &str = "undo with: leanwin restore";
/// Said when the record of a run could not be written, so nothing more was done.
pub const JOURNAL_FAILED: &str = "LeanWin could not write its record of this clean, so it stopped";
/// How a safe rule's files go.
pub const REMOVAL_DELETE: &str = "deleted";
/// How a moderate rule's files go.
pub const REMOVAL_QUARANTINE: &str = "moved to the undo store";
/// Reason an item was not removed: a program has it open.
pub const REASON_IN_USE: &str = "in use by a program";
/// Reason a whole rule was skipped: its app was opened after the plan was made.
pub const REASON_APP_OPEN: &str = "the app was opened; close it and try again";
/// Reason an item was not removed: it vanished since the scan.
pub const REASON_GONE: &str = "already gone";
/// Reason a folder stayed.
pub const REASON_NOT_EMPTY: &str = "folder still has other things in it";
/// Reason an item was not removed: it changed after the scan.
pub const REASON_CHANGED: &str = "changed since the scan";
/// Reason an item was not removed: too recent.
pub const REASON_TOO_NEW: &str = "changed too recently";
/// Reason nothing happened in a test build.
pub const REASON_CONFINED: &str = "this test build only works in test folders";
/// Help for `leanwin clean`.
pub const CLEAN_ABOUT: &str =
    "Clean the chosen rules. Without --yes this is a dry run that changes nothing.";
/// Help for `--yes`.
pub const YES_HELP: &str = "Really do it. Without this, only the plan is shown.";
/// Help for `--all-rules`.
pub const ALL_RULES_HELP: &str = "Cover every rule (narrow it with --tier).";
/// Help for `--tier`.
pub const TIER_HELP: &str = "Only rules of this tier.";
/// Help for `--rule` on `clean`.
pub const CLEAN_RULE_HELP: &str =
    "Clean this rule (repeat for more, for example `--rule user.temp`).";

/// Help for the history command.
pub const HISTORY_ABOUT: &str = "Show what LeanWin did before and what can still be undone.";
/// Help for the restore command.
pub const RESTORE_ABOUT: &str =
    "Put items back from the undo store, where they came from. Never overwrites.";
/// Help for `restore`'s session argument.
pub const SESSION_HELP: &str = "The session to restore from (see the history command).";
/// Help for `restore`'s item arguments.
pub const ITEMS_HELP: &str = "Only these item numbers; leave out for the whole session.";
/// Help for the quarantine command group.
pub const QUARANTINE_ABOUT: &str = "Manage the undo store.";
/// Help for the purge command.
pub const PURGE_ABOUT: &str = "Empty the undo store for good: old items, or everything.";
/// Help for `--expired`.
pub const EXPIRED_HELP: &str = "Remove only items that waited longer than the keep time (7 days).";
/// Help for `--all` on purge.
pub const PURGE_ALL_HELP: &str = "Remove everything in the undo store (needs --yes).";
/// Help for the doctor command.
pub const DOCTOR_ABOUT: &str = "Check that LeanWin is healthy. Changes nothing.";

/// Said by purge when no choice was made.
pub const PURGE_CHOOSE: &str =
    "Choose --expired (old items only) or --all (everything, needs --yes).";
/// Said when there is no history yet.
pub const NO_HISTORY: &str = "Nothing has been cleaned yet.";
/// First line of the history.
pub const HISTORY_HEADER: &str = "What LeanWin did, newest first:";
/// A session in which nothing was recorded.
pub const NOTHING_HAPPENED: &str = "nothing happened";
/// After the version in the doctor report.
pub const DOCTOR_HEADER: &str = "self-check. This only looks; nothing is changed.";
/// Doctor verdict, healthy.
pub const DOCTOR_HEALTHY: &str = "Everything looks fine.";
/// Doctor verdict, not healthy.
pub const DOCTOR_PROBLEMS: &str =
    "Something needs attention: LeanWin will not clean until it is fixed.";
