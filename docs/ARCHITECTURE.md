# Architecture

## 1. Overview

```
                ┌───────────────────────────── leanwin.exe ─────────────────────────────┐
                │                                                                        │
   user ──────► │  lw-cli (clap)  ──►  lw-tui (ratatui)                                  │
                │        │                  │                                            │
                │        └──────┬───────────┘                                            │
                │               ▼                                                        │
                │          lw-engine  (orchestrates: scan → findings → plan → execute)   │
                │      ┌────────┼─────────────┬──────────────┬──────────────┐            │
                │      ▼        ▼             ▼              ▼              ▼            │
                │  lw-catalog  lw-scan     lw-features    lw-sched      lw-config        │
                │  (rules,     (analyzer,  (leftovers,    (Task         (config,         │
                │  validation) walker,MFT) dupes,projects, Scheduler)    profiles)        │
                │                          versions,                                     │
                │                          system reports)                               │
                │      ── everything above is READ-ONLY w.r.t. user/system state ──      │
                │               ▼                                                        │
                │          lw-exec  (Executor, quarantine, journal, tool runner)         │
                │               │  every action ──► lw-safety::Guard::authorize          │
                │               ▼                                                        │
                │          lw-win  (the only crate with `unsafe`; Win32/WinRT wrappers)  │
                │                                                                        │
                │          lw-core (shared types, no dependencies on the others)         │
                └────────────────────────────────────────────────────────────────────────┘
```

Rust workspace, one binary. The rule that shapes everything: **read-only crates can't depend on
`lw-exec`**, and **`lw-exec` is the only crate allowed to mutate state** (S3). This is enforced
two ways:
1. Dependency graph: `cargo xtask check` runs `cargo metadata` and fails if any crate other than
   `lw-engine` and `lw-cli` depends on `lw-exec`.
2. Forbidden-API scan: `cargo xtask check` greps the source of every crate except `lw-exec` and
   `lw-win/src/mutate/` for mutation APIs (`std::fs::remove_*`, `fs::rename`, `fs::write`
   to non-LeanWin paths, `DeleteFileW`, `RemoveDirectoryW`, `MoveFileExW`, `SetFileInformationByHandle`,
   `IFileOperation`, `SHEmptyRecycleBinW`, `Command::new` for tools in the allowlist, …) and fails
   if any are found. LeanWin's own config/journal writes go through `lw-config`'s and
   `lw-exec`'s whitelisted writers, which only write under LeanWin's own directories.

## 2. Workspace layout

```
leanwin/
├─ Cargo.toml                 # [workspace], shared lints, profiles
├─ rust-toolchain.toml        # pinned stable
├─ CLAUDE.md
├─ catalog/                   # TOML rule files (embedded) + leftovers-map.toml + leftovers-ignore.toml
├─ crates/
│  ├─ lw-core/      types: RuleId, Tier, Mode, Finding, Item, ItemIdentity, Plan, Action, Outcome, ByteSize, Reason
│  ├─ lw-win/       safe wrappers: paths (canonicalize, 8.3, final path), file IDs, attributes,
│  │                reparse points, known folders, SIDs/profiles, elevation, privileges,
│  │                volumes & disk type, MSI API, PackageManager (WinRT), registry (read),
│  │                processes/services/tasks enumeration (read), recycle bin query,
│  │                restore points, Task Scheduler COM, raw volume reads (MFT)
│  │                └─ src/mutate/  the few mutating wrappers, `pub(crate)`-exposed only to lw-exec via a sealed token type
│  ├─ lw-safety/    Guard, protected list (code), canonical path type, confinement (S16), quotas
│  ├─ lw-catalog/   rule schema, TOML parsing, validation, token expansion (target-user aware)
│  ├─ lw-scan/      parallel directory walker, NTFS MFT reader, size accounting, analyzer index
│  ├─ lw-features/  rule scanners per `kind`, leftovers, duplicates, projects, app-versions, system reports (tool output parsers)
│  ├─ lw-exec/      Executor, actions, quarantine store, journal, restore, tool runner (fixed allowlist)
│  ├─ lw-config/    config schema + migration, user exclusions, ignore lists
│  ├─ lw-sched/     schedule install/remove/status, `auto` run, pending report
│  ├─ lw-engine/    orchestration, progress events, cancellation, elevation handoff
│  ├─ lw-tui/       app state, screens, widgets (tree, treemap, size bar), theme, input
│  └─ lw-cli/       binary `leanwin`: arg parsing, JSON output, exit codes, manifest/resources (build.rs)
├─ xtask/           cargo xtask: check, sandbox, fixtures, release
├─ tests/fixtures/  recorded tool outputs, path corpora, catalog test cases
├─ tools/sandbox/   .wsb template + in-sandbox e2e scripts
└─ docs/
```

`unsafe` is allowed only in `lw-win` (`#![forbid(unsafe_code)]` everywhere else). Every
`unsafe` block has a `// SAFETY:` comment.

## 3. Core types (`lw-core`)

```rust
pub enum Tier { Safe, Moderate, System, Review }
pub enum Mode { Off, Ask, Auto }

pub struct ItemIdentity {           // what we saw at scan time; re-checked before acting (SAFETY §4 step 4)
    pub path: CanonicalPath,        // newtype from lw-safety, can only be built by canonicalization
    pub volume_serial: u64,
    pub file_id: u128,
    pub size_on_disk: u64,
    pub last_write: FileTime,
    pub is_dir: bool,
}

pub struct Finding {                // produced by scanners (read-only)
    pub rule: RuleId,
    pub items: Vec<Item>,           // Item = identity + display size + reasons + confidence (review)
    pub total: ByteSize,
    pub notes: Vec<Reason>,         // e.g. "skipped 12 locked files"
}

pub enum Action {
    Delete(ItemIdentity),
    Quarantine(ItemIdentity),
    Recycle(ItemIdentity),
    RunTool { tool: ToolId, args: ToolArgs },   // ToolArgs is an enum per tool, never a free string (S6)
    HardlinkReplace { keep: ItemIdentity, replace: ItemIdentity },
}

pub struct Plan { pub id: PlanId, pub actions: Vec<PlannedAction>, pub requires_admin: bool,
                  pub restore_point: RestorePointNeed, pub target_user: TargetUser, … }
```

`CanonicalPath` can only be constructed by `lw_safety::canonicalize()`, so no code path can hand
the Executor an unchecked string.

## 4. Data flow

1. **Scan**: `lw-engine` asks `lw-catalog` for enabled rules, then dispatches each to its scanner
   in `lw-features` (rayon pool, bounded per physical disk). Scanners stream `Finding`s back
   through a channel with progress events. Scanning is cancellable (`CancellationToken` checked
   per directory).
2. **Select**: TUI/CLI turns user choices into a `Plan`. `Guard::authorize_plan()` pre-checks every
   action and annotates refusals, so they show on the plan screen.
3. **Execute**: `lw-exec::Executor::run(plan)` processes actions sequentially per volume (parallel
   across volumes), re-authorizes each one (S3), journals intent/result (S11), and emits progress
   events.
4. **Report**: results summarized from the journal, not from in-memory state, so the
   report is always what really happened.

## 5. Guard (`lw-safety`)

```rust
pub fn authorize(ctx: &GuardContext, action: &Action, rule: &RuleMeta) -> Result<Authorized, Refusal>;
```
`GuardContext` holds: target user (SID, profile, known folders), elevation state, confinement mode,
protected list, user exclusions, session quotas. Checks run in this order, all must pass:
1. Confinement (S16) → 2. canonical path valid (S5) → 3. protected list & exclusions (S2) → 4. rule
claims the path (S1) or a review feature with user approval → 5. tier/mode allowed (S9) → 6. admin
present if needed → 7. reparse/cloud/attribute checks (S4/S14) → 8. age/size constraints → 9. quotas.

`Authorized` is an unforgeable token type, the only thing the Executor's mutate functions accept.
The `Refusal` enum is exhaustive and each variant maps to a user-facing reason string.

Coverage target: **100% line coverage for `lw-safety`** (`cargo llvm-cov`, stable; branch coverage needs nightly, see T14) plus a test that provokes every `Refusal` variant, plus
property tests (`proptest`) and the adversarial path corpus (`TESTING.md` §2).

## 6. Scanning & the analyzer (`lw-scan`)

- **Walker (always available, no admin)**: open each directory once and enumerate it with
  `GetFileInformationByHandleEx(FileIdExtdDirectoryInfo)` in large buffers (64 KiB+). That returns
  name, attributes, sizes, timestamps, reparse tag and the **128-bit file ID** for every entry in one
  call, without opening the files. `\\?\` long paths, parallel work-stealing over directories,
  never following reparse points. Hard links are deduplicated by `(volume serial, file ID)`, so
  WinSxS/System32 aren't double-counted. Size on disk: `AllocationSize` from the same call
  (compression/sparse-aware). Fall back to `FindFirstFileExW` (`FindExInfoBasic`,
  `FIND_FIRST_EX_LARGE_FETCH`) on filesystems that don't support the ID class (FAT/exFAT), where
  hard links don't exist anyway.
- **MFT reader (admin, NTFS only)**: open `\\.\C:`, read `$MFT` extents
  (`FSCTL_GET_NTFS_VOLUME_DATA` + `$MFT`'s own data runs), parse FILE records in large sequential
  reads (apply update sequence fixups; handle `$ATTRIBUTE_LIST`, non-resident `$DATA`,
  multiple `$FILE_NAME` = hard links, skip DOS-namespace names). Build a parent-ref tree. This is
  what makes WizTree fast.
  - Implement this ourselves (it's ~1–2k lines and needs to be exactly right) or evaluate the
    `ntfs` crate. Either way it must be **cross-validated against the walker**: on every test volume,
    totals per directory must match within allocation rounding, and any mismatch fails the test.
  - Test volumes: VHDX images created and populated by `cargo xtask fixtures` (admin, via
    `New-VHD`/`diskpart` + `Mount-VHD`), including hard links, ADS, sparse, compressed, 300k files,
    deep paths, unicode names.
- **Index**: arena of nodes (`u32` parent index, interned name, size, alloc, flags, mtime), sorted
  child slices. Supports drill-down, top-N files (heap), by-extension aggregation, and treemap layout.
  Memory budget: ≤ 150 bytes/entry amortized.

## 7. Executor, quarantine, journal (`lw-exec`)

- **Journal**: JSON Lines, one file per session in `%LOCALAPPDATA%\LeanWin\journal\<session>.jsonl`,
  `intent` before and `result` after each action, fsync'd per record (batched: fsync at most every
  50 ms, and always before any irreversible action). Schema-versioned. History screen and restore
  read only from journals.
- **Quarantine**: per volume `X:\.leanwin\quarantine\<session-id>\<item-n>\<original-name>` +
  `manifest.jsonl`. Same-volume rename, so it's instant. Restoring moves back, recreates missing
  parent dirs, and refuses to overwrite (offers "restore next to it as `name (restored)`").
  Expiry: purge on launch, on `auto`, or manually. Per-rule minimum retention (installer orphans: 30 days).
- **Tool runner**: `ToolId` enum → absolute path resolved from `%SystemRoot%\System32` (never from
  `PATH` for system tools, which prevents PATH hijack). For dev tools (npm, pnpm, …), resolve via
  `PATH`, but show the resolved absolute path in the plan. Args come from `ToolArgs` enums. Spawned
  directly (`CreateProcessW`, no shell), with timeout, environment scrubbed to a minimal set,
  `/English` or equivalent where available, stdout/stderr captured (size-capped) into the journal.
- **Restore point**: `SRSetRestorePointW` (`BEGIN_SYSTEM_CHANGE`/`END_SYSTEM_CHANGE`,
  `MODIFY_SETTINGS`) around system sessions.

## 8. Elevation (`lw-engine`)

See `SAFETY.md` §6. The handoff file contains the serialized `Plan` + `TargetUser`. The elevated child
re-validates everything and runs headless with a minimal progress TUI, or as a second TUI instance
in the same console. Prefer relaunching the whole TUI elevated in a new Windows Terminal tab/window,
then continuing on the Plan screen. Keep this simple and robust over clever.

## 9. TUI (`lw-tui`)

- Elm-style: `App { state }`, `update(Msg) -> Vec<Cmd>`, `view(&state, frame)`. Engine events arrive
  as `Msg`s over a channel. The UI thread never blocks on I/O.
- Widgets: `SizeTree`, `Treemap`, `SizeBar`, `RuleList`, `PlanSummary`, `DetailPane`, `Toast`.
- Theme: 16-color safe palette by default (works in conhost), truecolor enhancements if
  `COLORTERM` or Windows Terminal is detected. Tier colors: safe = green, moderate = yellow,
  system = blue, review = magenta. Never rely on color alone (tier also shown as a text badge).
- Snapshot tests with ratatui `TestBackend` + `insta` for every screen at 80×24 and 160×48.

## 10. Errors, logging, config

- `thiserror` in libraries, `anyhow` only in `lw-cli`/`xtask`. No `unwrap()`/`expect()` outside tests
  (clippy `unwrap_used`, `expect_used` = deny), except at startup for invariant violations,
  with a message.
- `tracing` to `%LOCALAPPDATA%\LeanWin\logs\leanwin.log` (rotating, 5 × 5 MB). No paths of user
  documents in logs at default level.
- Config: TOML with `version` field and forward migrations. Unknown keys are preserved. Invalid config
  → start with defaults, show a banner, keep the bad file as `config.toml.bad`.

## 11. Dependencies (initial; any addition must be justified in the PR description)

`windows` (Win32 + WinRT features as needed), `ratatui`, `crossterm`, `clap` (derive), `serde`,
`serde_json`, `toml`, `rayon`, `crossbeam-channel`, `blake3`, `globset`, `thiserror`, `anyhow`,
`tracing`, `tracing-subscriber`, `tracing-appender`, `time`, `uuid`, `bytesize` (or own),
`unicode-width`. Dev: `proptest`, `insta`, `tempfile`, `assert_cmd`, `predicates`.
Build: `embed-resource` or `winresource` for the manifest/version resource. Licenses must be
MIT/Apache/BSD/Zlib/Unicode (checked with `cargo deny`).

## 12. Build & CI

- `cargo xtask check` = `fmt --check` + `clippy --all-targets -D warnings` (pedantic subset) +
  `test --workspace` + forbidden-API scan + dependency-graph rule + catalog validation + `cargo deny`
  + `llvm-cov` threshold for `lw-safety`.
- GitHub Actions on `windows-latest`: `check` on every push. Integration tests that need admin run
  there too (runners are admin). Release workflow on tag: build with `-C target-feature=+crt-static`,
  zip, `SHA256SUMS`, draft release.
