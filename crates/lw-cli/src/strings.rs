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
