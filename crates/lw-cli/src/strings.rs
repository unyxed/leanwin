//! User-facing text for the CLI, kept in one place so it can be translated later.
//! Tone: calm, plain, honest (docs/PRODUCT.md §3).

/// One-line description shown in `--help`.
pub const ABOUT: &str = "Keep Windows lean without breaking it.";

/// Printed when `leanwin` is started with no arguments but not from a terminal.
pub const NEEDS_A_TERMINAL: &str = "LeanWin's screens need a terminal window.\nOpen Windows Terminal and run: leanwin\nFor scripts, see: leanwin --help";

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
/// Said when the search finds nothing.
pub const FOUND_NOTHING: &str =
    "No cache-like folders turned up that LeanWin's rules do not already cover.";
/// First line of the discover list.
pub const FOUND_HEADER: &str = "Folders that look like caches but that no rule covers yet. This was a look only; nothing was changed.";
/// Label before the total of the discover list.
pub const FOUND_TOTAL: &str = "Together";
/// How to clean one of the folders found.
pub const FOUND_HOW_TO: &str = "These are not checked by LeanWin: they are only guessed from their names. To clean one,\ncopy its path and use the clean command with --found \"<path>\" (and --yes to really do it).\nThe files are moved to the undo store, not deleted, so you can bring them back.";
/// Note in the plan for found folders.
pub const FOUND_UNDO_NOTE: &str =
    "Nothing is deleted: the files move to the undo store, which keeps them for";
/// Help for the discover command.
pub const DISCOVER_ABOUT: &str = "Find cache-like folders that no rule covers, such as from newly installed programs. Changes nothing.";
/// Help for `--min-size-mb`.
pub const MIN_SIZE_HELP: &str = "Only list folders of at least this many MiB (default 1).";
/// Help for `--found`.
pub const FOUND_HELP: &str = "Clean a folder from the discover list instead of a rule (repeat for more). Files move to the undo store.";
/// Said when --found is mixed with rule options.
pub const FOUND_ALONE: &str = "Use --found on its own, without --rule, --tier or --all-rules.";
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

/// Help for the analyze command.
pub const ANALYZE_ABOUT: &str =
    "Show where the space went on a drive or in a folder. Changes nothing.";
/// Help for analyze's path argument.
pub const ANALYZE_PATH_HELP: &str = "A drive like C: or a full folder path like C:\\Users.";
/// Help for `--method`.
pub const METHOD_HELP: &str =
    "auto: read the file table of a whole drive when run as administrator, else folder by folder.";
/// Help for `--top`.
pub const TOP_HELP: &str = "How many rows to show in each list.";
/// Title line of the analyze report.
pub const ANALYZE_TITLE: &str = "Space on";
/// Why part of a drive cannot be counted.
pub const ANALYZE_NOT_VISIBLE: &str = "system data that needs administrator rights to open (file table, shadow copies, other users' folders)";
/// Explains the reserved storage line.
pub const ANALYZE_RESERVED: &str = "kept free by Windows for updates (reserved storage)";
/// Shown when the scan was stopped early.
pub const ANALYZE_PARTIAL: &str = "The scan was stopped early, so these numbers are incomplete.";
/// Heading of the folder list.
pub const ANALYZE_FOLDERS: &str = "Biggest folders and files here";
/// Heading of the file list.
pub const ANALYZE_FILES: &str = "Biggest single files";
/// Heading of the type list.
pub const ANALYZE_TYPES: &str = "By kind of file";

/// Help for `leanwin system`.
pub const SYSTEM_ABOUT: &str = "Show what Windows itself is using space for (component store, drivers, restore points...). Changes nothing.";
/// First line of the system report.
pub const SYSTEM_HEADER: &str =
    "Windows system storage. This was a look only. Nothing on your PC was changed.";
/// Shown for a section that needs administrator rights.
pub const SYSTEM_NEEDS_ADMIN: &str =
    "Needs administrator rights to look. Run LeanWin as administrator to see this.";
/// Start of the reason a section could not be read.
pub const SYSTEM_UNREADABLE: &str = "Could not be read, so nothing is offered here.";
/// Section headings.
pub const SYSTEM_STORE: &str = "Windows component store (WinSxS)";
/// Section heading.
pub const SYSTEM_DRIVERS: &str = "Driver packages";
/// Section heading.
pub const SYSTEM_RESTORE: &str = "Restore points";
/// Shown when no restore points exist.
pub const SYSTEM_NO_RESTORE: &str = "No restore points were found.";
/// Section heading.
pub const SYSTEM_HIBERNATION: &str = "Hibernation file";
/// Shown when there is no hibernation file.
pub const SYSTEM_NO_HIBERNATION: &str = "There is no hibernation file.";
/// Section heading.
pub const SYSTEM_PAGEFILE: &str = "Paging files (extra memory on disk)";
/// Section heading.
pub const SYSTEM_UPGRADE: &str = "Leftovers of a previous Windows version";
/// Shown when there are none.
pub const SYSTEM_NO_UPGRADE: &str = "None found.";
/// Explains what removing the leftovers would cost.
pub const SYSTEM_UPGRADE_NOTE: &str = "Removing these would end your ability to go back to the previous Windows. LeanWin only shows them.";
/// Section heading.
pub const SYSTEM_PACKAGE_CACHE: &str = "Installer package cache";
/// Explains why it is never changed.
pub const SYSTEM_PACKAGE_NOTE: &str =
    "Programs use it to repair or uninstall themselves, so LeanWin only shows it.";

/// Help for the hidden `elevated` command.
pub const ELEVATED_ABOUT: &str =
    "Internal: the administrator copy that runs a system cleanup. Started by LeanWin itself.";
/// Help for its file argument.
pub const ELEVATED_FILE_HELP: &str = "The hand-off file LeanWin wrote.";
/// Heading of the administrator copy's window.
pub const ELEVATED_TITLE: &str = "LeanWin, administrator copy";
/// Says whose folders are involved.
pub const ELEVATED_FOR_USER: &str = "This will change Windows for the user whose folder is";
/// Introduces the list of steps.
pub const ELEVATED_ORDER: &str = "It will do these things, in this order:";
/// The restore point step, in the plan.
pub const ELEVATED_RESTORE_POINT: &str =
    "Make a Windows restore point first, so you can go back if something goes wrong.";
/// The restore point step, in the result.
pub const ELEVATED_RESTORE_POINT_SHORT: &str = "Restore point";
/// Said under a file rule's line in the plan, before its figures.
pub const ELEVATED_FILES_FOUND: &str = "Found:";
/// Said under a file rule that has nothing to remove.
pub const ELEVATED_FILES_NONE: &str = "Nothing to remove right now.";
/// Said under every file rule: the files are deleted for good (D23).
pub const ELEVATED_NO_UNDO: &str =
    "These files are deleted for good. LeanWin keeps no undo copy of them.";
/// What a file rule's result line says, before its counts.
pub const ELEVATED_FILES_DONE: &str = "removed";
/// Said next to every cleanup that has not run on a real PC yet (D22).
pub const ELEVATED_UNVERIFIED: &str =
    "Not yet verified on a real PC. You switched it on yourself in the settings.";
/// Said when the restore point set-up failed.
pub const ELEVATED_COM_PROBLEM: &str = "Warning: the restore point could not be prepared, so the first step will fail and nothing after it will run:";
/// Warns not to close the window.
pub const ELEVATED_DONT_CLOSE: &str =
    "Do not close this window while it runs. A cleanup can take ten minutes or more.";
/// Heading of the figures shown before the question.
pub const ELEVATED_FIGURES: &str = "What Windows reports right now:";
/// The question.
pub const ELEVATED_ASK: &str =
    "Type yes and press Enter to start. Anything else stops here and nothing is changed.";
/// Said when the user did not confirm.
pub const ELEVATED_DECLINED: &str = "Nothing was changed.";
/// Introduces what was typed, shown when the answer was not yes.
pub const ELEVATED_READ: &str = "What was read:";
/// Said as the run starts.
pub const ELEVATED_RUNNING: &str = "Working. Please wait.";
/// Printed now and then while a long step runs, followed by the time spent.
pub const ELEVATED_STILL_WORKING: &str = "Still working, do not close this window. Time so far:";
/// Said when the journal could not be written, so nothing was started.
pub const ELEVATED_JOURNAL_FAILED: &str =
    "LeanWin could not write its record of this run, so it did not start. Nothing was changed.";
/// Heading of the result.
pub const ELEVATED_RESULT: &str = "Result";
/// A restore point exists.
pub const ELEVATED_RESTORE_OK: &str = "a restore point is in place.";
/// A change finished.
pub const ELEVATED_DONE: &str = "done.";
/// A change finished and needs a restart.
pub const ELEVATED_DONE_RESTART: &str = "done; Windows needs a restart to finish.";
/// A change was left alone for a harmless reason.
pub const ELEVATED_SKIPPED: &str = "left alone";
/// The Guard said no.
pub const ELEVATED_REFUSED: &str = "not allowed:";
/// A tool stopped with an error code.
pub const ELEVATED_TOOL_FAILED: &str = "Windows' tool stopped with code";
/// A tool could not be started.
pub const ELEVATED_NOT_STARTED: &str = "Windows' tool could not be started:";
/// Windows reported an error.
pub const ELEVATED_WINDOWS_ERROR: &str = "Windows reported an error:";
/// A step that never started.
pub const ELEVATED_NOT_RUN: &str = "not started.";
/// Said when the run stopped before the end.
pub const ELEVATED_STOPPED: &str =
    "The restore point could not be made, so nothing after it was started.";
/// Said when a restart is needed.
pub const ELEVATED_RESTART: &str = "Restart Windows when it suits you to finish the cleanup.";
/// Points to the record of the run.
pub const ELEVATED_JOURNAL: &str = "The full record of this run is in";
/// Last line before the window closes.
pub const ELEVATED_PRESS_ENTER: &str = "Press Enter to close this window.";
/// Skip reasons.
pub const SKIP_RESTORE_ALREADY: &str = "a restore point was already made";
/// Skip reasons.
pub const SKIP_DRIVER_GONE: &str = "that driver is no longer installed";
/// Skip reasons.
pub const SKIP_DRIVER_CHANGED: &str = "that driver changed since LeanWin looked";
/// Skip reasons.
pub const SKIP_DRIVER_NOT_OLDER: &str = "a newer version of that driver is no longer installed";
/// Skip reasons.
pub const SKIP_RESTORE_NOT_DELETABLE: &str = "that drive no longer has two restore points";
/// Skip reasons.
pub const SKIP_RECHECK_UNREADABLE: &str = "Windows would not say what is installed now";
/// Skip reasons.
pub const SKIP_OTHER: &str = "nothing to do";
