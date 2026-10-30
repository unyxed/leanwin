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
