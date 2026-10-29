# Progress

Read this first at the start of every session. Update it at the end.

## Current milestone
M1: Safety core (branch `m1-safety-core`), IN PROGRESS. M0 is merged to main and pushed (report: `docs/reports/M0.md`).
Owner said go for M1 on 2026-10-29. M1 ships nothing the owner can use yet; cleaning arrives in M2.

## Done
- Toolchain setup: Rust 1.99.1 MSVC (pinned), MSVC Build Tools, Windows SDK, cargo-deny 0.20.2,
  cargo-llvm-cov 0.9.1, llvm-tools.
- Workspace with 12 crates, shared lints, `leanwin --version` with manifest + version resource.
- `cargo xtask check` (fmt, clippy, tests, S3 scan, dependency rule, deny, hook self-test 61/61) passes
  locally and in GitHub Actions (run 40568240123).
- Hook confirmed active. Planted-violation demo done.
- `cargo xtask sandbox` round trip works (4/4 checks). The earlier failures came from naming the
  generated config `*.wsb.generated`; Windows Sandbox only reads `.wsb` files (decision T9, unit test).

## Next concrete step
See "M1 sub-steps" below.

## Shell notes
- `cargo` is not on the Git Bash PATH; run cargo through `powershell -NoProfile -Command` with
  `$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"`.
- PowerShell 5.1 is the default; `Start-Job -WorkingDirectory` doesn't exist there.
- Git over SSH is rejected on this PC (no key). Push once over HTTPS with
  `git -c credential.helper= -c 'credential.helper=!gh auth git-credential' push https://github.com/unyxed/leanwin.git <branch>`.
- Sandbox: opening the `.wsb` via `cmd /C start` can show an "open with" picker the first time; pick Windows Sandbox.

## Open questions for the owner
- Optional: allow a CI runner as a second disposable Windows for admin-level e2e (changes T5; matters from M5).
- Optional: bump `actions/checkout` and `actions/cache` (Node 20 deprecation warning).

## M1 sub-steps (tests first for each)
1. [ ] Decisions T11-T15, D15 recorded (done) and docs wording updated (done).
2. [~] `lw-core` path-free types DONE; `lw-safety` path-bearing types (`CanonicalPath`, `ItemIdentity`, `Item`, `Finding`, `Action`, `Plan`) still to do (T11).
3. [x] `canonicalize()` + `CanonicalPath` (OS-folded names, handle final path, ancestor resolution) DONE. Lexical stage `LexicalPath::parse` + 236-entry corpus (`tests/fixtures/paths/adversarial.txt`, `<SP>` = space) done. Next: OS-assisted stage (8.3 expansion, final path by handle, OS case folding).
4. [~] `lw-win`: OS case compare, open-by-handle, final path, file ID, attributes, reparse tag DONE (14 tests on the real disk). Still to do: Known Folders, user profile/SID.
5. [x] Protected list + Guard (`authorize`, 20 typed refusals, `Authorized` token) DONE. 100% line coverage gate live in `cargo xtask check` (T14). Still open from step 4: real `SystemLayout` detection via Known Folders (lw-win) so the Guard can be built for this PC.
6. [x] Confinement (S16, real-marker integration test), quotas (per rule, session) and exclusions (protected list) DONE.
7. [x] `lw-testkit` (T13) DONE: TestRoot (marker, leanwin-it-* only, refuses paths that leave the root), fake profile, junction/hard-link traps (symlinks need admin, marked ignored), sentinel snapshot. xtask: testkit exempt from the scan; dev-dependency-only rule; `lw_win::mutate` forbidden outside lw-exec (T12).
8. [~] `lw-exec`: DONE: Executor (Delete + file Quarantine through one handle), journal (intent/result, fsync), quarantine manifest, destination Guard check (`cross_volume`), 20 real-NTFS tests incl. link traps and two TOCTOU races. TO DO: **restore** (own Action kind + Guard checks, T15: source must be a manifest entry, destination must not exist and must not be protected, "name (restored)" fallback), **expiry purge** (only recursive op; inside a registered quarantine root; deletes links not entering them; injected clock), **crash recovery** from unfinished intents (classify on disk, never re-run), **Recycle** (IFileOperation, no-UI flags; tests ignored on host, run in CI/sandbox), BLAKE3 in the manifest (<=256 MiB files; SAFETY section 4) - not added yet, restore will verify size + last-write time until then.
9. [~] TOCTOU + link traps DONE (in lw-exec tests); 100% line coverage gate on `lw-safety` DONE (T14). TO DO: property tests (`proptest`, >= 10,000 cases: random compositions of corpus segments never authorize a protected path), crash-recovery test (child process aborts after the Nth intent; use the test exe re-run with an env var), 50k-file tree test, symlink tests (`#[ignore = "admin"]`, run in CI/sandbox).
10. [ ] Sandbox e2e with a separate test-only binary; report `docs/reports/M1.md`; STOP.

## Also still open for M1 (found along the way)
- `SystemLayout` / Known Folder detection in lw-win so the Guard can be built for this PC (needed by the sandbox e2e and later milestones).
- Sandbox confinement constructor that reads the real user name from the OS (the string-taking one is crate-private on purpose).
- Rule `include` patterns are not part of the Guard's claim check yet (roots only); M2 MUST add them before any real rule is enabled.
- Tooling: shell heredocs/sed corrupted backslashes several times. Write and Edit tools only for source; Bash for cargo/git. After a shell edit, check the diff.

## Notes from the plan review
- Symlink-creating tests need privilege: mark `#[ignore = "admin"]`, run in CI / sandbox.
- Recycle tests only in CI or the sandbox (they would hit the owner's real Recycle Bin).
- Case folding must use the OS rules (verify the API in Microsoft docs), not Rust `to_lowercase`.
- `%SystemRoot%`/Program Files via Known Folders, not env vars.
- Check whether `WDAGUtilityAccount` exists on hosts with Sandbox enabled (weak confinement signal).
