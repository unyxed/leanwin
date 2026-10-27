# Progress

Read this first at the start of every session. Update it at the end.

## Current milestone
M0: Foundation (branch `m0-foundation`, NOT merged to main yet). Report: `docs/reports/M0.md`.

## Done
- Toolchain setup: Rust 1.99.1 MSVC (pinned), MSVC Build Tools, Windows SDK, cargo-deny 0.20.2,
  cargo-llvm-cov 0.9.1, llvm-tools.
- Workspace with 12 crates, shared lints, `leanwin --version` with manifest + version resource.
- `cargo xtask check` (fmt, clippy, tests, S3 scan, dependency rule, deny, hook self-test 61/61) passes.
- Hook confirmed active. Planted-violation demo done.

## In progress / blocked
- Sandbox round trip now WORKS (4/4 checks). Cause of the earlier failures: the generated config was
  named `*.wsb.generated`; Windows Sandbox only reads files ending in `.wsb` (decision T9, unit test).
- CI workflow written, never run (no GitHub repo).

## Next concrete step
Owner creates the private GitHub repo so CI can run; then close M0 (tick the 3 roadmap boxes,
merge `m0-foundation` to `main`). Do not start M1 before the owner says so.

## Shell notes
- `cargo` is not on the Git Bash PATH; run cargo through `powershell -NoProfile -Command` with
  `$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"`.
- PowerShell 5.1 is the default; `Start-Job -WorkingDirectory` doesn't exist there.

## Open questions for the owner
- Create a private GitHub repo so CI can be proven (push needs OK).
- Optional: allow a CI runner as a second disposable Windows for admin-level e2e (changes T5; owner decides).
