# Progress

Read this first at the start of every session. Update it at the end.

## Current milestone
M0: Foundation (branch `m0-foundation`, NOT merged to main yet). Report: `docs/reports/M0.md`.

## Done
- Toolchain setup: Rust 1.99.1 MSVC (pinned), MSVC Build Tools, Windows SDK, cargo-deny 0.20.2,
  cargo-llvm-cov 0.9.1, llvm-tools.
- Workspace with 12 crates, shared lints, `leanwin --version` with manifest + version resource.
- `cargo xtask check` (fmt, clippy, tests, S3 scan, dependency rule, deny) passes with `--skip-hook-test`.
- Hook confirmed active. Planted-violation demo done.

## In progress / blocked
- **Sandbox round trip fails**: Windows Sandbox starts but ignores the .wsb (no `C:\lw` inside, script
  never runs). One bug fixed (`--` in an XML comment). Next: diagnose with the owner (e.g. does a
  hand-written minimal .wsb with one mapped folder work? Is the "Update failed, Classic Windows
  Sandbox" dialog related?). `tools/sandbox/e2e.ps1` now logs to `e2e.log` in the results folder.
- Hook self-test step not run (owner to run once and allow it).
- CI workflow written, never run (no GitHub repo).

## Next concrete step
Owner decides on the sandbox, hook test and GitHub repo; then close M0 (tick the 3 roadmap boxes,
merge `m0-foundation` to `main`). Do not start M1 before the owner says so.

## Shell notes
- `cargo` is not on the Git Bash PATH; run cargo through `powershell -NoProfile -Command` with
  `$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"`.
- PowerShell 5.1 is the default; `Start-Job -WorkingDirectory` doesn't exist there.

## Open questions for the owner
- Run the hook self-test once and allow it for xtask.
- Create a private GitHub repo so CI can be proven (push needs OK).
- When to revisit the sandbox.
