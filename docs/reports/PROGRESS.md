# Progress

Read this first at the start of every session. Update it at the end.

## Current milestone
M0: Foundation (branch `m0-foundation`)

## Done
- Toolchain setup (2026-10-27): Rust 1.99.1 MSVC, MSVC Build Tools, Windows SDK 10.0.26100, cargo-deny 0.20.2,
  cargo-llvm-cov 0.9.1 and the llvm-tools component were present or installed per-user.
- Host-guard hook confirmed active (`leanwin auto` was blocked before any binary existed).

## In progress
- Workspace skeleton, lw-cli manifest/version resource, xtask check, CI workflow, sandbox skeleton.

## Next concrete step
Finish the M0 checklist in `docs/ROADMAP.md`, then write `docs/reports/M0.md` and stop.

## Open questions for the owner
- Run the hook self-test once and allow it for xtask (see M0 report).
- Create a private GitHub repo so CI can be proven (needs the owner's OK to push).
