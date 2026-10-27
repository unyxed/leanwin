# Progress

Read this first at the start of every session. Update it at the end.

## Current milestone
M0: Foundation is finished and waiting for owner acceptance. Report: `docs/reports/M0.md`.
M1 (Safety core) has NOT been started; do not start it until the owner says so.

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
Owner accepts M0 (checklist in the report). Then M1 on a new branch `m1-safety-core`.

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
