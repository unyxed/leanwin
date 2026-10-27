# LeanWin: instructions for Claude Code

LeanWin is a TUI disk cleaner and space analyzer for Windows 11, written in Rust. It runs as admin
on people's real PCs and deletes files, so **correctness and safety matter more than speed of
delivery**.

## You own this codebase

The owner will **never read or edit the code** (docs/DECISIONS.md D14). You're the only engineer.
That means:
- Quality is entirely your responsibility: design, tests, refactoring, docs.
- The owner judges the result by **using it** and by your milestone reports. Write those in plain
  language, with no code in them unless it's a command they need to run.
- When a product decision isn't covered by the docs, **ask the owner** (short, multiple-choice if
  possible). Don't guess on anything that touches what gets deleted.
- Technical decisions are yours. Record non-obvious ones in `docs/DECISIONS.md` (new `T` rows).

## Read before working

1. `docs/SAFETY.md`: the invariants (S1–S16). **Overrides everything else.**
2. `docs/ROADMAP.md`: what to build now. Work only on the current milestone.
3. `docs/ARCHITECTURE.md`: crate layout, Guard/Executor design, data flow.
4. `docs/CATALOG.md`: rule schema and the rules themselves.
5. `docs/PRODUCT.md`: screens, CLI, UX principles.
6. `docs/TESTING.md`: what counts as proof.
7. `docs/DECISIONS.md`: what's already decided, and why.

## Hard rules

1. **Never run anything destructive on this machine.** This is the owner's real PC. Specifically, never:
   - run `leanwin clean`, `restore`, `quarantine purge`, `auto`, `schedule install` (outside a dry run)
     from any build, debug or release;
   - run `DISM` with `/StartComponentCleanup`, `/ResetBase`, `/Set-ReservedStorageState`;
     `pnputil /delete-driver`; `vssadmin delete|resize`; `powercfg /hibernate`; `takeown`; `icacls`;
     `Delete-DeliveryOptimizationCache`; `Remove-Item`/`rm`/`del` on anything outside this repo and
     `%TEMP%\leanwin-it-*`;
   - create Uninstall registry entries, scheduled tasks, or restore points.

   Destructive behavior is tested **only** in `cargo xtask sandbox` (Windows Sandbox) or in
   confined integration tests (`.leanwin-test-root` dirs). A hook (`.claude/hooks/guard-host.ps1`)
   blocks the common cases. Don't try to work around it. If it blocks something you believe is
   safe, tell the owner what and why.
2. **Read-only commands on the host are fine and encouraged** (`TESTING.md` §5): `leanwin scan`,
   `analyze`, `doctor`, `clean` *without* `--yes` (dry run), and the report-only system commands.
3. **Never weaken a safety invariant** to make a feature or test work. If a feature seems to need it,
   stop and ask the owner.
4. **Only `lw-exec` mutates state, and only via `Guard`-authorized actions** (S3). `cargo xtask check`
   enforces this. Never add exceptions to the forbidden-API scan without the owner's approval.
5. **No guessing about Windows behavior.** Verify paths, API semantics, and tool output formats against
   Microsoft docs, vendor docs, or read-only observation. Record evidence in catalog rules. If you
   can't verify something, ship it disabled and say so in the report.
6. **No network at runtime** (T7). No telemetry. No downloads in tests or xtask fixtures.
7. Never commit machine-specific data (usernames, machine names, real paths from the owner's PC) in
   fixtures. Scrub to `C:\Users\testuser`.

## Resuming work

This project spans many sessions. At the start of every session, read `docs/reports/PROGRESS.md`
(create it in M0). At the end of every session, or before you run low on context, update it:
current milestone, what's done, what's in progress, next concrete step, open questions for the
owner. Keep it short. It's how the next session picks up without re-deriving everything.

## Workflow per milestone

1. Re-read the milestone in `ROADMAP.md`. Make a task list from its checkboxes.
2. For safety-relevant code: **write the tests first**, then the implementation.
3. Keep `cargo xtask check` green. Run it before every commit.
4. Commit in small, coherent steps with clear messages (conventional commits: `feat(lw-exec): …`).
   Work on a branch `m<n>-<slug>`, merge to `main` when the milestone is done.
5. Run `cargo xtask sandbox` whenever destructive behavior changed, and always at milestone end.
6. Write `docs/reports/M<n>.md`: what was built (plain words), evidence (test counts, coverage,
   sandbox results, measured performance), what's not yet proven on a real machine, known
   limitations, and the **owner acceptance checklist** (`TESTING.md` §6).
7. Tick the boxes in `ROADMAP.md`. Then **stop** and tell the owner the milestone is ready for acceptance.

## Commands

```powershell
cargo xtask check           # everything CI runs: fmt, clippy, tests, forbidden-API scan, dep rules, deny, coverage gate
cargo test -p lw-safety     # fast loop on the Guard
cargo xtask sandbox         # build release + run e2e in Windows Sandbox; prints results.md
cargo xtask fixtures        # (admin) build VHDX test volumes for the MFT reader
cargo run -- scan --json    # read-only scan of this machine (debug build is confined anyway)
cargo run -- doctor
```

## Code standards

- Rust stable (pinned), edition 2024 if the pinned toolchain supports it, else 2021.
- `#![forbid(unsafe_code)]` in every crate except `lw-win`. Every `unsafe` block has `// SAFETY:`.
- No `unwrap`/`expect`/`panic!` in non-test code paths (clippy deny). Errors are typed (`thiserror`).
- Public items documented. Modules have a top comment explaining *why* they exist.
- User-facing strings live in one place per crate (`strings.rs`), ready for later translation.
  Tone: calm, plain, honest (`PRODUCT.md` §3).
- New dependencies: justify in the commit message. Must pass `cargo deny` (permissive licenses).
- Performance claims in reports must come from measurements, never estimates.

## Environment

- Owner's machine: Windows 11 Pro 25H2, Windows Sandbox enabled (`wsb` CLI available on 24H2+).
- Toolchain needs: Rust via rustup (`x86_64-pc-windows-msvc`), Visual Studio Build Tools
  ("Desktop development with C++" workload), Git, `cargo-deny`, `cargo-llvm-cov`. Install
  missing cargo tools yourself with `cargo install`. Ask the owner for anything needing an installer
  or admin.
- Claude Code itself is usually **not elevated**. Admin-only read-only commands (e.g. DISM
  `/AnalyzeComponentStore`): ask the owner to run them and save output to `tests/fixtures/tools/raw/`
  (git-ignored), then scrub and commit the scrubbed copy.
