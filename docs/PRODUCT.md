# LeanWin: product specification

> Working name: **LeanWin**. Tagline: *Keep Windows as lean as the day you set it up, without
> breaking it.*

## 1. Who it's for

1. **The owner**: a developer on Windows 11 Pro who wants an Arch-like "nothing here I didn't
   ask for" system and is tired of manually cleaning WinSxS, Installer, caches, dumps, and app
   leftovers.
2. **People the owner shares it with**: people who care about their storage but don't know
   Windows internals. They must be able to use it safely without reading docs. Every item
   explains itself in plain language.

## 2. What it does (v1)

| Area | Summary | Spec |
|------|---------|------|
| **Analyzer** | WizTree-style "where did my space go": sorted tree with size bars, largest files, size by file type, treemap. Fast (MFT-based when admin). | §4.2 |
| **Clean** | The catalog: caches, temp, dumps, shader caches, dev caches, old app versions. Each rule is Off / Ask / Auto. | `CATALOG.md` §2 |
| **System** | Windows-managed storage: component store (WinSxS), Installer orphans, driver store, update downloads, Windows.old, hibernation, restore points, reserved storage. Official tools only. | `CATALOG.md` §2.8 |
| **Leftovers** | Folders left behind by uninstalled apps, with confidence and reasons. | `CATALOG.md` §3.1 |
| **Duplicates** | Identical files across folders you choose. | `CATALOG.md` §3.2 |
| **Projects** | Old `node_modules`, `target`, Unreal/Unity intermediates in projects you haven't touched in a while. | `CATALOG.md` §2.6 |
| **History & Undo** | Everything LeanWin did, with restore from quarantine. | `SAFETY.md` §4 |
| **Schedule** | Background scan + Auto rules, with a "since you last looked" summary. | §5 |

**Not in v1:** performance tweaks, startup app management, debloating Store apps, registry
deletion, network drives, VHDX compaction, auto-update. See `ROADMAP.md` → Later.

## 3. Principles for every screen

- **Say what, why, and what happens.** Every item has "What is this?", "What happens if I remove
  it?", "Will it come back?". No jargon without a one-line explanation.
- **Numbers you can trust.** Sizes are *on-disk* sizes (allocated, hard links counted once,
  compression-aware). Where Windows itself shows a different number (WinSxS in Explorer), the UI
  explains the difference.
- **Show "freed now" vs "freed after quarantine".** Quarantined items still use space until the
  quarantine expires. Results always show both numbers, plus a "Free it now" button per session.
- **Nothing surprising.** No pre-selected review items below High confidence. No Auto on anything
  that isn't regenerable. Plans always show the total before anything runs.
- **Calm, honest copy.** No scare words ("CRITICAL JUNK!"), no inflated numbers, no promises of speed.

## 4. Screens

Navigation: left sidebar with screens, main area, and a right detail pane (collapsible below 100 columns).
Keys: `↑↓`/`jk` move, `Enter` open, `Space` toggle, `Tab` switch pane, `/` filter, `s` sort,
`?` help (keys + glossary), `q`/`Esc` back. Full mouse support (click, scroll, select).
Minimum terminal size 80×24, with a graceful "too small" message below that.

### 4.1 Home (dashboard)
- Each fixed drive: used / free bar, filesystem, and whether it's SSD/HDD.
- "Reclaimable" summary from the last scan, split: **Safe** (one-click), **Needs your review**,
  **Windows system**. Each is clickable.
- "Since you last looked" card: what Auto rules cleaned on schedule (date, rule, size) and new
  Ask findings over the threshold (D4).
- Quarantine card: N items, X GB, oldest expires on date → [Free now] [Review].
- Admin status: "Running without admin. 6 system items need admin [Relaunch as admin]".
- First launch: a 3-step intro (what LeanWin does, how the modes work, the undo window) and a quick
  scan that only reads.

### 4.2 Analyzer
- Pick a drive or folder. Scan runs with live progress (files/s, current path). Partial results
  are browsable while scanning.
- **Tree view**: columns Name · Size on disk · % of parent (bar) · Files · Modified. Sort by any.
  Expand/collapse, drill into folders, breadcrumb.
- **Largest files** view: top 1,000 files, filterable by extension and path.
- **By type** view: extensions grouped into categories (Video, Archives, Disk images, Games,
  Dev, Executables, …) with totals.
- **Treemap** view: squarified treemap drawn with block characters + colors by type. Enter zooms in.
- Item actions: open in Explorer, copy path, "Why is this here?" (if a catalog rule or known
  location matches, show its explanation and jump to it in Clean), send to Recycle Bin (Guarded,
  `CATALOG.md` §3.3).
- Protected items show 🔒 (ASCII fallback `[P]`) and the reason.
- Hard links: size counted once. Shows "also linked from N places" in details.
- Performance targets (on a typical SSD with ~1M files): MFT path < 15 s, fallback walker < 90 s.
  Memory < 300 MB for 2M entries (compact arena, interned names).

### 4.3 Clean
- Grouped list of catalog rules (Temp & Windows caches, Crash dumps, Shader caches, Browsers & apps,
  Developer, Old app versions). Each row: checkbox, name, size, item count, mode badge
  `[Off|Ask|Auto]`, tier color.
- `m` cycles mode (only through the allowed modes). Mode changes persist to config.
- Expand a rule to see its items (paths, sizes, ages). Individual items can be unchecked.
- Detail pane: the three explanations, paths, removal method (deleted / quarantined / Windows
  tool), whether admin is needed, apps that must be closed.
- `c` → Plan.

### 4.4 System
Same list pattern as Clean, but each item opens a dedicated detail page with the read-only report
first (e.g. the component store analysis in plain words), and then the available action(s) with
their exact consequences and the exact command that will run. Long operations (DISM) show a progress
bar parsed from tool output, or an indeterminate spinner with elapsed time.

### 4.5 Leftovers
List grouped by confidence (High expanded, Medium expanded, Low collapsed). Each item: folder,
size, last changed, reasons, "may contain your data" badge. Actions: approve, ignore once,
**ignore forever** (adds to user ignore list), open in Explorer.

### 4.6 Duplicates
Setup (roots, min size, include hidden?) → scan progress → groups sorted by wasted space. Each group
shows the files with the one being kept marked. Keep-rule picker at the top.

### 4.7 Projects
Setup (project roots, inactivity days) → list of projects with offered folders and sizes, project
type icon, last activity, rebuild command.

### 4.8 Plan (shared by all features)
- Summary: N items, total size, split by method: **deleted now** / **moved to quarantine (undo
  for 7 days)** / **sent to Recycle Bin** / **Windows tool**.
- Requirements: admin? apps to close? restore point (will be created / System Restore is off)?
- Warnings (large-quota warnings, irreversible actions).
- Confirmation per `SAFETY.md` §2.

### 4.9 Run & Results
Live progress per action, a scrolling log, and a final summary: freed now, held in quarantine,
skipped (in use / changed / protected, with counts and expandable reasons), failed (with error).
"Undo this session" button when anything was quarantined.

### 4.10 History & Quarantine
Sessions (date, what, freed, status). Drill into a session to see every action from the journal.
Restore a whole session or single items. Purge expired / purge now.

### 4.11 Settings
Rule modes (same as Clean, as one table), auto thresholds, quarantine days (1–90), schedule,
exclusions (add-only protection), duplicate/project roots, theme (follows terminal by default,
plus high-contrast), language (English v1, strings externalized for later translation).

## 5. CLI (same engine, scriptable)

```
leanwin                         # opens the TUI
leanwin scan [--rule ID]... [--json]           # read-only, prints findings
leanwin discover [--min-size-mb N] [--json]    # read-only: cache-like folders no rule covers (new apps)
leanwin clean --found <PATH>... [--yes]        # one of those folders; files go to the undo store, never deleted
leanwin analyze <PATH> [--json] [--top N]      # read-only
leanwin clean [--rule ID]... [--all-rules] [--tier safe] [--yes]   # without --yes: prints the plan and exits (dry run)
leanwin auto                    # run Auto rules now (what the schedule runs)
leanwin history [--json]
leanwin restore <SESSION> [ITEM]...
leanwin quarantine purge [--expired | --all --yes]
leanwin schedule install|remove|status
leanwin doctor                  # self-check: admin?, sandbox?, System Restore on?, tool versions, catalog validity
```
Exit codes: 0 ok, 1 error, 2 nothing to do, 3 partial (some skipped/failed), 10 refused by safety.
`--json` output has a versioned schema (`schema: 1`).

## 6. Scheduling (the "automation" half)

- `schedule install` creates a Task Scheduler task `\LeanWin\Auto` for the current user, **not
  elevated**. It runs daily or weekly (user's choice), only when idle, not on battery (default),
  and runs `leanwin auto`.
- `leanwin auto`: scans enabled rules, cleans Auto rules above their thresholds, purges expired
  quarantine, and writes a "pending findings" report for Ask rules. Never anything else (S9).
- Next TUI launch shows the "Since you last looked" card (D4). Optional: Windows toast
  notification with the summary (post-1.0 if AUMID registration for an unpackaged app proves
  fiddly. In v1 the summary card is the source of truth).
- No elevated scheduled task in v1. System-tier items are only ever run interactively.

## 7. Files LeanWin creates

| What | Where |
|------|-------|
| Config (TOML, versioned) | `%APPDATA%\LeanWin\config.toml` |
| Journals, history, pending report, logs | `%LOCALAPPDATA%\LeanWin\` |
| Quarantine | `<volume>:\.leanwin\quarantine\` on each volume that had quarantined items. Hidden + system attributes, ACL: owner user + Administrators + SYSTEM only. Excluded from the analyzer and duplicates |
| Elevation handoff | `%LOCALAPPDATA%\LeanWin\handoff\` (deleted after use) |

Uninstall = delete the exe + `leanwin schedule remove` + those folders. `leanwin doctor --uninstall-help`
prints the exact steps. README documents them too.

## 8. Distribution

GitHub Releases: `leanwin-<ver>-x86_64-windows.zip` with `leanwin.exe` (static CRT, embedded
manifest `asInvoker` + long-path aware + UTF-8 active code page, version resource, icon),
`README.txt`, `LICENSE`, and `SHA256SUMS`. Unsigned in v1 (SmartScreen "unknown publisher" is
expected and documented). Later: winget manifest, Scoop bucket, and code signing (e.g. a free
OSS signing program) if adoption grows. License: MIT (owner can change before first release).
