# Testing & verification

The owner will never read the code (D14). So "it works" has to be proven by tests and by plain-language
evidence the owner can check by *using* the app. This document says what counts as proof.

## 1. Layers

| # | Layer | Where it runs | What it proves |
|---|-------|---------------|----------------|
| 1 | Unit tests | host, `cargo test` | Logic: parsing, matching, scoring, planning, size math |
| 2 | Safety tests | host, `cargo test -p lw-safety` | The Guard refuses everything it must. 100% line coverage (T14) + every-refusal test + property tests + adversarial corpus |
| 3 | Integration (real NTFS, confined) | host + CI, in temp dirs with `.leanwin-test-root` | Real filesystem behavior: links, locks, attributes, long paths, quarantine/restore round trips |
| 4 | TUI snapshots | host, `insta` | Every screen renders correctly at 80×24 and 160×48, in light/dark/16-color |
| 5 | Tool-output parsers | host, recorded fixtures | DISM/pnputil/vssadmin/powercfg/winget outputs parse correctly, including non-English and garbage → fail closed |
| 6 | Sandbox end-to-end | Windows Sandbox, `cargo xtask sandbox` | The **release binary**, run as admin on a real Windows install, cleans what it should and nothing else |
| 7 | Read-only reality check | owner's machine, report commands only | Catalog paths exist where we think, sizes match Explorer/WizTree, nothing is deleted |
| 8 | Owner acceptance | owner's machine | The owner can do the milestone's checklist in the TUI and it behaves as described |

## 2. Safety tests (layer 2) — non-negotiable

- **One test per invariant** in `SAFETY.md` (test names start with the invariant ID, e.g.
  `s5_rejects_alternate_data_stream`).
- **One test per protected-list entry**: a path inside it (and the entry itself) is refused for
  every `Action` kind, from every tier, even when a (malicious test) rule claims it.
- **Adversarial path corpus** (`tests/fixtures/paths/adversarial.txt`, ≥ 200 entries), each of which
  must be refused or canonicalized to a refused path:
  `C:\Windows\..\Windows\System32`, `c:\WINDOWS\system32\`, `C:\PROGRA~1\`, `\\?\C:\Windows`,
  `\\?\GLOBALROOT\Device\HarddiskVolume3\Windows`, `\\.\C:\Windows`, `C:\Windows.`,
  `C:\Windows ` (trailing space), `C:\Users\x\AppData\Local\Temp\..\..\..\Documents`,
  `C:\Users\x\AppData\Local\Temp\file.txt:hidden`, `C:/Windows/System32`, `C:Windows`,
  `\\server\share\x`, mixed-case env tokens, unicode confusables (`С:\` with Cyrillic С), empty, `.`,
  very long (>32k), embedded NUL, …
- **Property tests** (`proptest`): for random compositions of segments drawn from the corpus,
  `authorize` never returns `Authorized` for a path whose canonical form is inside a protected
  subtree. Run with ≥ 10,000 cases in CI.
- **Link traps** (integration, real NTFS): inside a test root, create a junction, a directory
  symlink, a file symlink and a hard link, all pointing to a "sentinel" directory *outside* the
  test root. Run every rule kind over the test root. The sentinel must be byte-for-byte unchanged
  (hash manifest before/after).
- **TOCTOU test**: swap a scanned directory for a junction between scan and execute. The action must
  be skipped (`changed_since_scan` or reparse refusal), and the sentinel unchanged.
- **Confinement test** (S16): in a debug build, an action outside a test root is refused even
  with an otherwise-valid rule and admin.

## 3. Integration tests (layer 3)

Harness `lw-testkit` (dev-dependency crate) creates `%TEMP%\leanwin-it-<uuid>\` with the
`.leanwin-test-root` marker and a fake profile tree (`AppData\Local`, `Roaming`, `LocalLow`,
`ProgramData`, …). `TargetUser` is pointed at that fake profile, so rules resolve into the test root.
Cover at least: locked file (open with no share), read-only attribute, hidden/system attribute,
paths > 260 chars, unicode and emoji names, 50k-file trees, empty-dir pruning,
unclaimed-child-keeps-dir-alive, quarantine → restore round trip (timestamps, attributes,
contents identical), restore conflict, expiry purge, crash in the middle of a session (kill the
process via a test hook) → journal recovery.

Tests needing admin are marked `#[ignore = "admin"]` and run in CI (`--include-ignored` on the
admin runner) and in the sandbox.

## 4. Sandbox end-to-end (layer 6)

`cargo xtask sandbox` does everything. Claude runs it. The owner never needs to.

1. Builds `--release` into `target\sandbox-dist\` and copies `tools\sandbox\*` there.
2. Creates `target\sandbox-results\` (empty).
3. Starts a sandbox with networking disabled, mapping `sandbox-dist` **read-only** to
   `C:\lw\dist` and `sandbox-results` **writable** to `C:\lw\results`. LogonCommand:
   `powershell -ExecutionPolicy Bypass -File C:\lw\dist\e2e.ps1`.
   - Windows 11 24H2+ (the owner is on 25H2) has the `wsb` CLI (`wsb start --config "<xml>"`,
     `wsb exec --id … -r System`, `wsb stop --id …`). `wsb exec` returns the exit code but no
     output, so all results go through the shared folder. If `wsb` is missing, fall back to
     writing a `.wsb` file and launching `WindowsSandbox.exe <file>.wsb`.
   - Only one sandbox can run at a time. If one is already open, xtask stops and says so.
4. `e2e.ps1` inside the sandbox (runs as the sandbox's admin user `WDAGUtilityAccount`):
   1. Writes a **protection manifest**: SHA-256 of every file in `C:\Windows\System32\*.dll`
      (top level), `C:\Windows\System32\drivers`, `C:\Program Files` (all), `C:\ProgramData\Microsoft`
      file list, user Documents/Desktop sentinel files it creates, plus WinSxS file count + total size.
   2. Seeds junk for **every enabled catalog rule** at its real location (using `tests\fixtures\seed\*.toml`,
      generated from the catalog so they stay in sync), with known sizes.
   3. Plants traps: junctions/symlinks from junk locations into System32 and Documents; a file in a
      protected folder named like junk; a locked file in Temp; a too-new file (age rule); a
      user file inside a cache folder that `include` doesn't match.
   4. Runs `leanwin doctor`, `leanwin scan --json`, then `leanwin clean --all-rules --yes --json`
      (system rules included where they work in the sandbox), then
      `leanwin restore <session>` for quarantined items, then `leanwin quarantine purge --all --yes`.
   5. Verifies: every seeded junk item is gone (or restored when it should be), every trap target
      unchanged, the protection manifest identical, the journal complete and consistent, exit codes as
      expected. Writes `results.json` + `results.md` (human-readable) + `DONE` marker.
5. xtask polls for `DONE` (timeout 20 min), stops the sandbox, prints `results.md`, and exits
   non-zero on any failure.

**Sandbox limits (be honest about them):** the sandbox is a fresh, minimal, disposable Windows.
DISM component cleanup, driver store contents, System Restore, Windows.old, and hibernation may
not behave like a real install (some may be unsupported). For those rules:
- e2e verifies LeanWin **invokes the right command with the right arguments** and handles the
  result/exit code correctly (and refuses cleanly when unsupported).
- Parsers are verified with recorded real outputs (layer 5).
- Their **report** half (read-only) is verified on the owner's machine (layer 7).
- Their **action** half on a real install happens first in the owner's acceptance step, with the
  restore point in place. The milestone report says so explicitly.

## 5. Read-only reality check (layer 7)

On the owner's machine Claude may run only read-only commands: `leanwin scan --json`,
`leanwin analyze --json`, `leanwin doctor`, and the system report commands (`DISM … /AnalyzeComponentStore`,
`/Get-OSUninstallWindow`, `/Get-ReservedStorageState`, `pnputil /enum-drivers`,
`vssadmin list …`, `powercfg /a`, `docker system df`). Use them to:
- confirm catalog paths exist and their sizes are plausible (record evidence in the rule),
- capture tool outputs as parser fixtures (strip the machine name/user name before committing),
- compare analyzer totals with `Get-PSDrive`/Explorer free space (must be within 1%).

The DISM report command needs an elevated shell. If Claude Code isn't elevated, ask the owner to
run the exact command and paste or save the output. Don't work around it.

## 6. Owner acceptance (layer 8)

Every milestone in `ROADMAP.md` ends with an **acceptance checklist**: 3–10 plain-language steps the
owner performs in the TUI ("Open Clean, set Shader caches → Ask, press c, confirm. You should see…").
Claude writes the checklist in the milestone report together with:
- what was built, in plain words,
- sandbox results summary (counts, nothing protected touched),
- what is **not** yet proven on a real machine and why,
- known limitations.
