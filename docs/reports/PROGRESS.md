# Progress

Read this first at the start of every session. Update it at the end.

## Current milestone
**M1: Safety core is finished and waiting for owner acceptance** (branch `m1-safety-core`, NOT merged
to `main` yet). Report: `docs/reports/M1.md`. M0 is merged and pushed (`docs/reports/M0.md`).
Do **not** start M2 until the owner says "go M2".

## Done
- M0: toolchain, 12-crate workspace, `cargo xtask check`, CI, `cargo xtask sandbox` round trip.
- M1 (details in `docs/reports/M1.md`): lexical + disk-resolved paths (236-entry corpus), protected list
  (one test per entry), the Guard (`authorize`, 22 typed refusals, opaque `Authorized`, opaque
  `Confinement`), Known Folder detection, `lw-win` handle-based delete/rename, `lw-testkit`, the
  Executor (delete, file quarantine, restore, expiry purge, crash recovery, batched journal), property
  tests, 50k-file test, 100% line coverage gate on `lw-safety`, sandbox run of all test programs with a
  protection manifest (PASSED).

## M1 leftovers (all recorded in `docs/reports/M1.md`)
- **Recycle ships disabled** (decision T16). First needed in M4.
- No BLAKE3 hash in the quarantine manifest yet (restore compares size + last-write time).
- Rule `include` patterns are not part of the Guard's claim check (roots only). **M2 must add them
  before any real rule is enabled.**
- Whole-folder quarantine is unsupported (folders are deleted only when empty).
- Different-admin elevation (SAFETY section 6) is M5.
- CI is GREEN (run 40918401142 on `3208043`). Earlier failures were clean-machine differences in tests
  (CompactOS-compressed files, 8.3 names in %TEMP%) plus one unformatted commit. Lesson: run the
  full `cargo xtask check` before every push, not just `cargo fmt`.

## Next concrete step
Owner runs the acceptance checklist in `docs/reports/M1.md`, answers the Recycle question, says "go M2".
Then: merge `m1-safety-core` into `main`, branch `m2-catalog`, write the rule schema + validation.

## Shell and tooling notes
- `cargo` is not on the Git Bash PATH; run cargo through `powershell -NoProfile -Command` with
  `$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"`. PowerShell reports exit code 1 whenever cargo
  prints progress text, so do not chain `&&` after a cargo call inside PowerShell.
- Git over SSH is rejected on this PC (no key). Push once over HTTPS with
  `git -c credential.helper= -c 'credential.helper=!gh auth git-credential' push https://github.com/unyxed/leanwin.git <branch>`.
- Sandbox: `cargo xtask sandbox` opens a window for a few minutes; the owner must not close it.
- **Shell heredocs and `sed` corrupted backslashes in Rust source four times.** Use the Write and Edit
  tools for source files, Bash only for cargo/git, and check the diff after any shell edit.
- The hook once blocked a harmless shell command that only appended text mentioning "LeanWin ... restore
  ... purge". Not worked around; the edit was made with the file-edit tool. Owner may want the pattern tightened.
- The test programs in `lw-exec` re-run themselves as a child and abort (crash tests); they pass
  `LEANWIN_TEST_ABORT_AFTER_INTENT` / `_AFTER_ACT`, honoured only in debug builds.

## Open questions for the owner
- Recycle disabled until M4: OK? (T16)
- Optional: allow a CI runner as a second disposable Windows for admin-level e2e (changes T5; matters from M5).
- Optional: bump `actions/checkout` and `actions/cache` (Node 20 deprecation warning).
