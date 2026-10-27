# Decisions log

Why things are the way they are. Each entry was decided with the owner before any code existed.
If you (Claude Code) want to change one of these, stop and ask the owner. Do not change it silently.

## Product

| # | Decision | Reason |
|---|----------|--------|
| D1 | The goal is **disk space and tidiness** ("clean like Arch"). Performance tuning is **out of scope**. | The owner said so explicitly. It also keeps the tool honest: we never promise "faster PC". |
| D2 | **Trust is the product.** The tool must never be able to break Windows, even through a bug. | It's the owner's main requirement ("doesn't suddenly delete System32"). See `SAFETY.md`. |
| D3 | Every cleaning category has a mode: **Off / Ask / Auto**. Auto is only allowed for categories that regenerate on their own. | The owner wants control and automation together, e.g. keeping shader caches. |
| D4 | The tool always **tells** the user what it cleaned, including automatic runs. | Owner: "it should definitely clear the caches, but it should tell me." |
| D5 | It includes a **WizTree-style analyzer** (space tree, largest files, by extension). | The owner asked for it. Analyzers find things no fixed list knows about. |
| D6 | It includes **both** duplicate features: old app *versions* and duplicate *files*. | The owner asked for both. |
| D7 | It includes **leftovers of uninstalled apps**. This is always review-only and always quarantined. | The owner asked for it ("such a pain to do yourself"). It's heuristic, so a human approves each item. |
| D8 | It includes **Windows system cleanup** (WinSxS, Installer folder, Update cache, drivers, Windows.old, etc.), done **only through official Windows tools or a verified procedure**. Never by deleting files in WinSxS directly. | The owner has cleaned these by hand many times and wants it automated. Doing it the official way is what makes it safe. |
| D9 | **Registry cleaning is report-only** in v1. | Orphaned keys free almost no space, and wrong deletions break uninstallers and file associations. Low value, real risk. |
| D10 | **Debloating (removing preinstalled Store apps)** is out of scope for v1 and goes on the post-1.0 list. | It's a different job from disk cleaning, and some removals are hard to reverse. |
| D11 | Riskier deletions go to a **quarantine for 7 days** (configurable). Regenerating caches are deleted immediately. | The undo window is what makes "Ask" items trustworthy. Caches don't need it, and quarantining them would delay freeing space. |
| D12 | Admin is acceptable. The app starts **unelevated** and asks to relaunch as admin only when a system item is selected. | User-level cleaning should not need admin, and running less code elevated is safer. |
| D13 | The owner uses it first, then **shares it publicly**. It ships as a GitHub Release `.exe` (unsigned for now; SmartScreen warning accepted). winget and Scoop come later. | Sharing raises the bar: plain-language explanations, safe defaults, no knowledge of Windows internals assumed. |
| D14 | **The owner will never read or edit the code.** Claude Code owns the entire implementation, including its quality. | So verification must be automated and the owner gets plain-language reports and acceptance checklists. See `TESTING.md`. |

## Technical

| # | Decision | Reason |
|---|----------|--------|
| T1 | **Rust**, stable toolchain, MSVC target `x86_64-pc-windows-msvc`. `aarch64-pc-windows-msvc` is a post-1.0 addition. | Single static `.exe`, no runtime to install, direct Win32 access via `windows` crate, and memory safety in code that runs as admin. |
| T2 | TUI: `ratatui` + `crossterm`. | The most mature Rust TUI stack, works in Windows Terminal and conhost, and has a test backend for snapshot tests. |
| T3 | The cleaning catalog is **data** (TOML files embedded at compile time), not code scattered through the app. | Rules can be reviewed, tested and extended without touching engine code. Every rule gets the same safety checks. |
| T4 | Exactly **one crate may change the filesystem or system state** (`lw-exec`), and every change passes the **Guard** (`lw-safety`) right before it happens. | One choke point is something tests can fully cover. See `ARCHITECTURE.md`. |
| T5 | Destructive tests run only in **Windows Sandbox** (owner is on Windows 11 Pro 25H2, Sandbox enabled), or in throwaway test folders that the Guard confines tests to. | The owner's real machine is never a test target. |
| T6 | Prefer a tool's **own cleanup command** when it exists (`npm cache clean`, `pnpm store prune`, `DISM`, `pnputil`, ...) over deleting its files. | The tool knows its own invariants. We only delete paths ourselves when no official command exists. |
| T7 | No telemetry and no network access, except optional "check for updates" (off by default, post-1.0). | Trust. A disk cleaner that phones home is suspicious. |
| T8 | The forbidden-API scan (S3) reads `src/` and `build.rs` of every crate except `lw-exec` and `lw-win/src/mutate/`. It ignores comments and string contents and matches whole identifiers. Integration-test directories (`tests/`) are not scanned. There is no per-line allow marker. | Tests run in confined roots (TESTING §3), and scanning them would force exceptions. No allow marker keeps CLAUDE.md rule 4 true. |
| T9 | `cargo xtask sandbox` opens the generated config with `cmd /C start` (file association); the `wsb` CLI is not used yet. The generated config's name MUST end in `.wsb` (a unit test checks it): Windows Sandbox silently ignores any other extension and starts a default sandbox. The sandbox script shuts the sandbox down itself, so xtask never kills host processes. | `wsb` is missing on the owner's PC and Microsoft's docs don't say what `wsb start` prints, so the sandbox ID can't be parsed without guessing. The first M0 runs failed only because the config was named `e2e.wsb.generated`. |
| T10 | `rust-toolchain.toml` pins an exact compiler (1.99.1) with clippy, rustfmt and llvm-tools. The static CRT is on for all builds (`.cargo/config.toml`). | Reproducible builds and CI. A bare Windows (the sandbox) has no VC++ redistributable. Owner approved the pin. |
