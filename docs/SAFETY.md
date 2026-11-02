# Safety specification

This is the most important document in the repo. If any other document, test, or convenience
conflicts with this one, **this one wins**. Changing it requires the owner's explicit approval
(record it in `DECISIONS.md`).

The one-sentence version: **LeanWin only removes things it can positively identify as safe to
remove, through one guarded code path, and keeps an undo copy of anything that isn't trivially
regenerated.**

---

## 1. Invariants (must always hold)

Each invariant has an ID. Tests reference these IDs. A PR that weakens one is rejected.

- **S1. Allowlist, never denylist-only.** A path can be acted on only if a catalog rule explicitly
  claims it (its `roots` + `include` patterns), or it's a user-confirmed item from a review feature
  (analyzer, duplicates, leftovers). "Looks unused" is never enough. The protected list (S2) is a
  *second* line of defense, not the first.
- **S2. Protected paths can't be overridden.** A hard-coded protected list (§3) is compiled into
  the binary. No config file, CLI flag, rule, or user selection can remove an entry. Whatever
  requested it, an action on a protected path is refused and logged.
- **S3. Single choke point.** Every filesystem or system mutation goes through
  `lw_exec::Executor`. Every action is authorized by `lw_safety::Guard::authorize()` **immediately
  before** it runs, not only at plan time (prevents time-of-check/time-of-use bugs). No other
  crate may call delete/move/rename/write APIs on user or system paths. CI enforces this with a
  forbidden-API scan (`cargo xtask check`).
- **S4. Never follow links.** Junctions, symbolic links, mount points, and any other reparse
  points are never traversed during deletion. If a reparse point is itself a cleanup target, only
  the link is removed, never what it points to. Scanners don't descend into reparse points either
  (except the analyzer, which shows them but doesn't count their target's size twice).
- **S5. Canonical paths only.** Before authorization, every path is resolved to its canonical form:
  `\\?\` prefix normalized, 8.3 short names expanded (`PROGRA~1`), case-folded the way NTFS
  compares, trailing dots/spaces handled, `..` and `.` removed, alternate data stream syntax
  (`file:stream`) rejected, device paths (`\\.\`, `\\?\GLOBALROOT`) rejected, UNC/network paths
  rejected in v1. At execution time, the Executor opens the target with
  `FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS`, reads its real path back with
  `GetFinalPathNameByHandleW`, re-authorizes that path, and deletes **via that handle**
  (`SetFileInformationByHandle` with `FileDispositionInfoEx`). So the file that was checked is
  the file that gets deleted.
- **S6. System changes only through official tools.** Windows-managed stores (component store,
  driver store, shadow copies, hibernation, reserved storage, Delivery Optimization) are changed
  only by invoking the official tool (`DISM`, `pnputil`, `vssadmin`, `powercfg`, the Delivery
  Optimization PowerShell cmdlet) with an argument list from a **fixed allowlist in code**.
  Arguments are never built from strings via a shell. Processes are spawned directly, never
  through `cmd /c`.
  Two documented exceptions use a verified procedure instead of a tool:
  the Windows Installer cache (§5.2) and `Windows.old` (§5.3).
- **S7. Fail closed.** If anything needed for a safety decision is unknown, the item is skipped,
  never acted on. That covers a failed API call, an unparseable tool output, an enumeration that
  errored partway, an unexpected file attribute, or an elevated process unsure whose profile it's
  cleaning (§6). Skips are reported with a reason. Attribute policy (owner decision D15):
  read-only and hidden files inside a claimed cache are deleted; files marked **system** are skipped.
- **S8. Preview before every change.** Every cleanup shows a plan (what, where, how big, how it's
  removed, whether it can be undone) before it runs. The only exception is Auto-mode rules (S9),
  which are reported afterwards.
- **S9. Auto is limited.** Auto mode is allowed only for rules with `tier = "safe"` **and**
  `max_mode = "auto"` in the catalog. The config loader rejects Auto on any other rule and
  falls back to Ask with a warning. System, review, and moderate tiers can never run unattended.
- **S10. Undo for anything not trivially regenerated.** Tiers `moderate` (unless the rule
  explicitly opts out with a documented reason, e.g. crash dumps), `review`, and the Installer-cache
  procedure always **quarantine** instead of deleting. Quarantine is a move on the same volume
  (instant, no copy). Items stay 7 days (configurable 1–90) and can be restored to their exact
  original path, timestamps, and attributes.
- **S11. Everything is journaled.** Every action (including skips and refusals) is written to an
  append-only session journal *before* it's executed (intent) and after (result). Restore and the
  "what did it do?" history are built from the journal. A crash mid-session leaves a journal
  that's enough to finish or roll back.
- **S12. Restore point before system changes.** Before any `system`-tier action, the Executor
  creates a System Restore point. If System Restore is disabled, the plan screen says so, and the
  user must explicitly confirm proceeding without one. (Windows by default allows only one
  restore point per 24h. If one was created recently, reuse is acceptable and the plan says so.)
- **S13. User data is never a cleanup target by rule.** Documents, Desktop, Pictures, Videos,
  Music, Downloads, OneDrive folders, `.git` directories, and game save locations are never
  matched by catalog rules. Only the user-driven review features (analyzer delete, duplicates) can
  touch files there, always as Ask, always through the Recycle Bin or quarantine, never direct delete.
- **S14. Don't hydrate or damage cloud files.** Files with `FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS`,
  `RECALL_ON_OPEN`, or `OFFLINE` (OneDrive/Dropbox placeholders) are never read (no hashing), and
  never deleted by rules. The analyzer shows them with their *on-disk* size (usually ~0).
- **S15. In-use is a skip, not a fight.** Locked files are skipped and counted. The tool never
  kills processes, schedules delete-on-reboot (`MoveFileEx` with delay), takes ownership, or
  rewrites ACLs. The single exception is `Windows.old` (§5.3). If a rule says "app must be closed"
  (browsers, Discord, Steam), the plan asks the user to close it, and the rule is skipped if
  it's still running.
- **S16. Development builds can't hurt the developer's machine.** See §7.

---

## 2. Risk tiers

Every catalog rule has exactly one tier. The tier decides everything else.

| Tier | Meaning | Allowed modes | Default removal | Admin | Restore point |
|------|---------|---------------|-----------------|-------|---------------|
| `safe` | Regenerates automatically. No data loss; worst case is a one-time slowdown (cache rebuild). | Off / Ask / Auto (if `max_mode = "auto"`) | Direct delete | Per rule | No |
| `moderate` | No effect on Windows, but you lose something: debug info, an old version, a re-download. | Off / Ask | Quarantine (rule may opt into direct delete with `quarantine = false` + `quarantine_optout_reason`) | Per rule | No |
| `system` | Windows-managed storage. Changed only via official tool (S6). | Off / Ask | Official tool | Yes | Yes (S12) |
| `review` | Heuristic findings: leftovers, duplicates, unreferenced installer files, inactive project folders. Each item is approved individually. | Off / Ask (item-by-item) | Quarantine, or Recycle Bin for user files | Per rule | Only if it's also a system location |

Plan-screen confirmation strength scales with tier:
- `safe` and `moderate`: press Enter on the plan.
- `system`: plan shows the exact command that will run, plus consequences. User presses a
  distinct key (`Shift+Enter` or typing `yes`). `/ResetBase` and turning hibernation off get an
  extra "this can't be undone from inside LeanWin" line.
- `review`: no bulk "select all" for leftovers with confidence below High. Duplicates require a
  keep-rule to be chosen explicitly.

---

## 3. Protected list (hard-coded, non-overridable)

Paths are canonicalized (S5) before matching. Environment-based entries are resolved from the
**target user's** profile (§6), not the process environment. "Subtree" means the path and
everything under it.

Protected subtrees, with explicit carve-outs:

- The root of every volume (`C:\`, `D:\`, ...) itself. Only specific children may be targets.
- `%SystemRoot%` (`C:\Windows`) and everything below it, **except** these exact carve-outs, which
  only the named catalog rules may touch:
  - `%SystemRoot%\Temp` → `windows.temp`
  - `%SystemRoot%\SoftwareDistribution\Download` → `windows.update-download`
  - `%SystemRoot%\Minidump`, `%SystemRoot%\MEMORY.DMP`, `%SystemRoot%\LiveKernelReports\**\*.dmp` → `crash.*`
  - `%SystemRoot%\Logs\CBS\CbsPersist_*.cab` (and `.log`) older than 30 days → `windows.cbs-old-logs`
  - `%SystemRoot%\Installer\*.msi|*.msp` top-level files only → `system.installer-orphans` (§5.2)
  - Nothing else. In particular: `System32`, `SysWOW64`, `WinSxS`, `servicing`, `assembly`,
    `Microsoft.NET`, `Fonts`, `Boot`, `Panther`, `Prefetch`, `INF`, `DriverStore`, `SystemApps`,
    `Installer\$PatchCache$`, `Installer\{GUID}` subfolders, all of `Logs` except the CBS carve-out.
- `%ProgramFiles%`, `%ProgramFiles(x86)%`, `%ProgramW6432%`. Only the leftovers feature can
  propose a direct child folder, and only when no installed program references it (§5.1). Nothing
  deeper.
- `%ProgramData%` subtree, except rule-claimed carve-outs (WER machine-wide folders, rule `windows.wer-machine`; NVIDIA/AMD downloader caches,
  `Package Cache` is **report-only**), and direct children proposed by leftovers.
- `%ProgramData%\Microsoft` (whole subtree, except WER report folders).
- `C:\System Volume Information`, `C:\$Recycle.Bin` (the bin is emptied only via
  `SHEmptyRecycleBinW`), `C:\Recovery`, `C:\Boot`, `C:\EFI`, `C:\$WinREAgent`, `C:\$SysReset`.
- `pagefile.sys`, `swapfile.sys`, `hiberfil.sys` (hiberfil only via `powercfg`, S6), `bootmgr`, `BOOTNXT`.
- `C:\Users` itself, every profile root (`C:\Users\<name>`), `C:\Users\Default`,
  `C:\Users\Public` subtree, `C:\Users\All Users`.
- Inside a profile: `NTUSER.DAT*`, `ntuser.*`, `AppData\Local\Microsoft\Windows\UsrClass.dat*`,
  `AppData\Roaming\Microsoft\Windows\Start Menu` (except broken `.lnk` files via leftovers),
  `AppData\Roaming\Microsoft\Credentials`, `AppData\Local\Microsoft\Credentials`,
  `AppData\Roaming\Microsoft\Protect`, `AppData\Roaming\Microsoft\Crypto`,
  `AppData\Local\Microsoft\Vault`, `AppData\Local\Packages` (except orphan PFN folders via
  leftovers §5.1), `AppData\Local\Microsoft\WindowsApps`.
- S13 user-data folders (Known Folders, resolved via `SHGetKnownFolderPath`, so relocated ones,
  like Documents on `D:`, are covered too): Documents, Desktop, Pictures, Videos, Music, Downloads,
  Saved Games, OneDrive roots, plus any folder named `.git`. Review features may touch user files
  here, but never as a rule target.
- Any `.ssh`, `.gnupg`, `.aws`, `.azure`, `.kube`, `.docker\config.json`, password-manager vaults
  (`*.kdbx`), browser profile files other than the rule-claimed cache subfolders (cookies, Login Data,
  History, Bookmarks, extensions are never touched).
- WSL/Docker/Hyper-V virtual disks (`*.vhdx`, `*.vhd`, `ext4.vhdx`): never deleted. Compaction
  (post-1.0) is a separate, explicit action.
- LeanWin's own quarantine root, journals, and config.
- Anything the user adds under Settings → Exclusions (users can **add** protection, never remove it).

The list lives in `crates/lw-safety/src/protected.rs` as code, not data. Every entry has a test.

---

## 4. The deletion pipeline

```
Scanner (read-only)  →  Findings  →  Plan (user-approved)  →  Executor  →  Journal
                                              │                   │
                                              └── Guard.authorize ┘  (at plan time AND per action)
```

For each action, the Executor:

1. Writes an `intent` record to the journal (fsync).
2. Re-authorizes with the Guard (rule match, protected list, tier/mode, admin, age, size, quotas).
3. Opens the target without following reparse points (S4/S5), verifies the final path, and
   re-authorizes it.
4. Checks the identity it saw at scan time (file ID + size + last-write time). If the file changed
   since the scan, it skips with reason `changed_since_scan`.
5. Performs exactly one of:
   - `Delete`: handle-based delete (safe tier, or moderate with opt-out).
   - `Quarantine`: same-volume rename into `<vol>:\.leanwin\quarantine\<session>\<n>\`
     with a manifest entry (original path, attributes, timestamps, security descriptor
     preserved by the rename, size, BLAKE3 for files ≤ 256 MiB).
   - `Recycle`: `IFileOperation` with `FOFX_RECYCLEONDELETE` (user files from review features).
   - `RunTool`: a fixed-argument official command (S6), with a timeout, stdout/stderr captured
     to the journal, and exit code checked against documented success codes.
6. Writes a `result` record (ok / skipped(reason) / failed(error)).

Per-session safety quotas (defense in depth against a bad rule): a single rule may not remove
more than 100,000 items or more than 200 GiB in one session without the plan screen showing a
"this is unusually large" confirmation. The thresholds are in config, but can't be disabled.

Directories are deleted bottom-up. A directory is removed only if it's empty after its claimed
children are removed. Unclaimed children (a user's file inside a cache folder that doesn't match
`include`) keep the directory alive.

---

## 5. Special procedures

### 5.1 Leftovers (review tier)

The full algorithm is in `CATALOG.md` → *Leftovers*. Safety rules:
- Candidates are only **direct children** of: `%APPDATA%`, `%LOCALAPPDATA%`, `%USERPROFILE%\AppData\LocalLow`,
  `%ProgramData%`, `%ProgramFiles%`, `%ProgramFiles(x86)%`, plus `vendor\product` two-level folders
  under those, plus orphaned `%LOCALAPPDATA%\Packages\<PackageFamilyName>` folders, plus broken
  Start Menu `.lnk` files.
- An item is shown only if the **installed inventory built successfully** from every source
  (S7: if any source fails, the feature shows "inventory incomplete, leftovers disabled this scan").
- Any reference from a running process, service, scheduled task, Run key, driver, COM server
  registration, or shortcut target disqualifies the folder entirely, at any confidence level.
- Always quarantine. Never Auto. Never bulk-approve below High confidence.
- Folders that contain likely user data (documents, images, archives, save-game patterns,
  `*.sqlite`/`*.db` over 10 MiB) are labelled **"may contain your data"** and drop one confidence level.

### 5.2 Windows Installer cache (`C:\Windows\Installer`) — verified procedure

1. Enumerate every product and patch for **all users and contexts** with the Windows Installer
   API (`MsiEnumProductsExW` / `MsiEnumPatchesExW` with `szUserSid = "s-1-1-0"` and
   `MSIINSTALLCONTEXT_ALL`). For each, read its local package path
   (`INSTALLPROPERTY_LOCALPACKAGE`) via `MsiGetProductInfoExW` / `MsiGetPatchInfoExW`.
2. If **any** enumeration call returns an error other than `ERROR_NO_MORE_ITEMS`, abort the
   feature for this scan (S7).
3. Candidate = a top-level `*.msi` / `*.msp` file in `%SystemRoot%\Installer` whose canonical path
   isn't in the referenced set. Subfolders and `$PatchCache$` are never candidates.
4. Sanity bound: if candidates exceed 60% of the files in the folder, abort (enumeration is
   probably wrong).
5. Always quarantine (never delete), with a 30-day minimum retention for this rule,
   regardless of the global setting.

### 5.3 `Windows.old` / `$WINDOWS.~BT` / `$WINDOWS.~WS`

1. Query the rollback window (`DISM /Online /Get-OSUninstallWindow`). If rollback is still possible,
   the plan says so in plain words ("you can still go back to the previous Windows version for N
   more days; removing this ends that").
2. These are the only folders where LeanWin may take ownership and grant itself delete rights.
   It does so only on these exact canonical paths at the volume root of the system drive, and
   never follows reparse points inside.
3. Direct delete (quarantining 20+ GB of old OS defeats the purpose). The plan says
   "can't be undone".

---

## 6. Elevation and "whose profile?"

- LeanWin starts **as invoker** (manifest `asInvoker`). User-level scans and cleanups run unelevated.
- When the plan contains admin actions, the user is offered "Relaunch as administrator". The
  unelevated instance writes a handoff file (the plan, plus the **target user's SID and resolved
  Known Folder paths**) to `%LOCALAPPDATA%\LeanWin\handoff\`, then launches itself via
  `ShellExecuteExW` with `runas`.
- The elevated instance **must not** use its own environment variables for user paths: if the user
  is a standard account and elevates with a different admin account, `%LOCALAPPDATA%` would point
  to the *admin's* profile. It uses the SIDs and paths from the handoff file, verifies each path is
  inside that SID's profile (`ProfileList` registry key), and fails closed otherwise (S7).
- The elevated instance does **only** what's in the handoff plan, re-authorizing everything (S3).

---

## 7. Protecting the development machine (S16)

LeanWin is built by an AI agent on the owner's real PC. Three independent layers make sure dev
work can never clean that PC:

1. **In the binary.** Builds with `debug_assertions` (all `cargo build` / `cargo test` / `cargo run`
   without `--release`), and any build where `LEANWIN_DEV=1` is set, enter **confined mode**:
   the Executor refuses every action unless (a) its target is inside a directory that contains a
   `.leanwin-test-root` marker file created by the test harness, **or** (b) the process runs as the
   Windows Sandbox user (`WDAGUtilityAccount`). Confined mode can't be turned off in debug builds.
2. **In the agent's tooling.** `.claude/hooks/guard-host.ps1` blocks shell commands that would run
   LeanWin's destructive subcommands or official system tools in destructive modes on the host.
   See `CLAUDE.md`.
3. **In process.** End-to-end destructive tests run only inside Windows Sandbox via
   `cargo xtask sandbox` (`TESTING.md`).

Release builds the **owner** runs on their own machine are normal, unconfined builds.

---

## 8. What LeanWin never does (v1)

Kill processes · schedule deletes on reboot · edit the registry (registry findings are report-only) ·
touch services/drivers except via `pnputil` · disable Windows features or updates · modify
Defender settings · clean network shares · run anything downloaded · send any data anywhere.
