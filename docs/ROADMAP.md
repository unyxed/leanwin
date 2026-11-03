# Roadmap

Build in this order. **One milestone at a time.** A milestone is finished only when every "Done
when" line is true and its report (with acceptance checklist, `TESTING.md` §6) is written to
`docs/reports/M<n>.md`. Then stop and wait for the owner's go-ahead before starting the next one.

Safety comes before features on purpose: the Guard and Executor exist and are fully tested
before any rule can delete anything.

---

## M0: Foundation
Workspace skeleton, toolchain, CI, xtask, empty binary.

- [x] Cargo workspace with all crates from `ARCHITECTURE.md` §2 (empty where not needed yet), shared lints
      (`unsafe_code = forbid` except lw-win, `unwrap_used`/`expect_used` = deny), `rust-toolchain.toml`.
- [x] `lw-cli` builds `leanwin.exe` with embedded manifest (`asInvoker`, longPathAware, UTF-8 code page)
      and version resource. `leanwin --version` works.
- [x] `cargo xtask check` (fmt, clippy, test, forbidden-API scan, dep-graph rule, cargo-deny, and
      the host-guard hook self-test: `powershell -File .claude/hooks/guard-host.ps1 -SelfTest`).
      *All pass locally, hook self-test 61/61. Not yet proven in CI (see the CI item).*
- [x] Confirm the hook is actually active in this Claude Code session: run one harmless command that
      matches a block rule (e.g. `leanwin auto` when no binary exists) and check that it's blocked.
      If it isn't, stop and tell the owner.
- [x] GitHub Actions workflow on `windows-latest` running `cargo xtask check`.
      *Passed on GitHub (run 40568240123, 9m24s, branch `m0-foundation`).*
- [x] `cargo xtask sandbox` skeleton: starts a sandbox, runs a hello-world e2e script, collects
      `DONE`, stops the sandbox.
      *Proven: 4 of 4 checks passed and the sandbox shut itself down. The early failures were a
      wrongly named config file (decision T9).*

**Done when:** `cargo xtask check` passes locally and in CI. `cargo xtask sandbox` round-trips a result
file from inside Windows Sandbox. The forbidden-API scan demonstrably fails on a planted
`std::fs::remove_file` in `lw-scan` (test included, then removed).

## M1: Safety core
`lw-safety` + `lw-win` path/identity primitives + `lw-exec` (Executor, journal, quarantine, restore).
No rules yet.

- [x] `canonicalize()`, `CanonicalPath`, protected list (`SAFETY.md` §3) with Known Folder + target-user resolution.
      *Target user = the account running the program. The "elevated as a different admin account"
      case is M5 (elevation handoff).*
- [x] `Guard::authorize` with all checks (`ARCHITECTURE.md` §5), `Refusal` reasons.
- [x] Confinement mode (S16).
- [ ] Executor: Delete (handle-based), Quarantine, Recycle, journal, restore, expiry purge, quotas.
      *Everything except **Recycle**, which ships disabled (decision T16: it cannot yet be verified
      safely). File quarantine only (folders are deleted when empty, never moved whole). The manifest
      has no BLAKE3 hash yet; restore compares size and last-write time instead.*
- [x] `lw-testkit` harness.
- [x] All layer-2 tests (`TESTING.md` §2), integration tests for quarantine/restore/journal recovery.

**Done when:** 100% line coverage on `lw-safety` plus a test that provokes every `Refusal` variant (T14); the adversarial corpus (≥ 200 entries) and property
tests pass; link-trap and TOCTOU tests pass; the sandbox e2e plants traps and runs a test-only rule
against them, with the protection manifest unchanged.

## M2: Catalog + Clean (user-level rules) + CLI
- [x] Rule schema + validation (`CATALOG.md` §1), embedded catalog, seed fixtures checked against it
      (`tools/sandbox/seeds.json`, kept in step by a test).
- [x] `paths` rules; the `tool` kind is in the schema and validated, but running tools is deferred (T18).
      Rules from `CATALOG.md` §2.1 (user-level), §2.2 (`crash.user`), §2.3, §2.4, §2.5: each verified
      (evidence recorded) or shipped disabled. Not shipped: `shader.steam` (Program Files is protected)
      and the ProgramData part of `windows.wer` (admin, M5).
- [x] `apps_closed` detection, locked-file skips, age filters.
- [x] CLI: `scan`, `clean` (dry run by default), `history`, `restore`, `quarantine purge`, `doctor`, `--json`.
- [x] Config file with modes per rule (Auto validation S9).

**Done when:** sandbox e2e seeds and cleans every M2 rule and passes. A read-only `leanwin scan --json` on
the owner's machine produces plausible numbers (recorded in the report). Acceptance checklist uses the CLI.

## M3: TUI shell + Clean + Plan/Run/Results + History
- [x] App framework, navigation, theme, help, mouse, resize, too-small handling.
- [x] Home (without analyzer/system cards), Clean, Plan, Run, Results, History & Quarantine, Settings (modes, quarantine days, exclusions, remembered folders).
- [x] Snapshot tests for every screen.

**Done when:** the owner can do a full "scan → review → clean → undo" cycle in the TUI (acceptance
checklist). All snapshots pass at both sizes and in 16-color mode.

## M4: Analyzer
- [x] Walker with file-ID hard-link dedupe, index, tree / largest files / by type / treemap views, analyzer delete via Guard.
- [x] MFT reader (admin, NTFS) with cross-validation against the walker on VHDX fixtures.

**Done when:** on the owner's C: drive (read-only), totals are within 1% of used space reported by
Windows, and the MFT scan meets the `PRODUCT.md` §4.2 targets (measured numbers in the report).
WinSxS shows its real (deduplicated) size with an explanation.

## M5: Windows system (admin)
- [x] (sandbox-proven incl. a different standard user; a real consent prompt with another admin's password is not exercised, see docs/reports/M5.md) Elevation handoff (`SAFETY.md` §6) with the different-admin-account case tested.
- [x] Restore point creation. (proven in the sandbox only)
- [x] (all built except Windows.old, reserved storage and installer orphans, which are report-only by decisions D21/D22; see docs/reports/M5.md) Rules `windows.temp`, `windows.wer` (ProgramData), `windows.delivery-optimization`,
      `windows.update-download`, `windows.cbs-old-logs`, `crash.kernel/minidump/livekernel`, and all of `CATALOG.md` §2.8.
- [x] (non-English samples are synthetic by the owner's choice; the power tool has a real English fixture; see docs/reports/M5.md) Parsers with recorded fixtures (incl. non-English) for DISM, pnputil, vssadmin, powercfg.
- [x] System screen. (built and snapshot-tested; real-PC use is the acceptance checklist)

**Done when:** parsers pass all fixtures and fail closed on garbage; the sandbox e2e verifies command
construction and safe handling of unsupported operations; the read-only reports on the owner's
machine match what DISM/pnputil show directly. The acceptance checklist has the owner run component
store cleanup and driver-store cleanup for real, with a restore point, and confirm Windows still
works after a reboot.

## M6: Leftovers
- [ ] Inventory (all sources), never-candidate list, leftovers map, matching, confidence, reasons.
- [ ] Leftovers screen with ignore-forever.

**Done when:** sandbox e2e simulates 3 installed apps (Uninstall registry entries + Program Files /
AppData / ProgramData folders + a shortcut), "uninstalls" them by removing only their Uninstall
entries and executables, and LeanWin finds the remaining folders at High/Medium. It also finds
*nothing* for a 4th simulated app that is still installed, and nothing for one whose exe is
referenced by a scheduled task. On the
owner's machine (read-only), the report lists every finding with reasons, and the owner confirms
there are no false positives at High confidence (acceptance step). Any false positive becomes a test
case + map/ignore entry before the milestone closes.

## M7: Old app versions + Projects + Duplicates
- [ ] `app-versions` engine + rules (`CATALOG.md` §2.7).
- [ ] `projects` kind (§2.6).
- [ ] Duplicates (§3.2) with disk-aware parallelism and keep-rules. Hard-link replace (advanced).

**Done when:** e2e covers each. A duplicate scan of a 100k-file fixture tree finds every planted
duplicate and no false ones (hard links not reported). Acceptance on the owner's machine.

## M8: Schedule + "since you last looked"
- [ ] `schedule install/remove/status`, `leanwin auto`, pending report, Home summary card.

**Done when:** in the sandbox, a scheduled task runs `auto`, Auto rules above threshold are cleaned,
Ask rules are only reported, and the next TUI launch shows the summary.

## M8.5: Interface polish (before anything is given to other people)
The owner finds the screens too wordy and "prototype-like". Do this after the features (M6-M8) are in, so
it is done once, and before M9. **Ask the owner for the product decisions first** (how much text by default,
whether to keep a "explain everything" mode, the look they want).
- [ ] One visual language across the TUI: consistent boxes, spacing, colour roles, icons that also work in
      plain ASCII (legacy console fallback), proper narrow-window layouts.
- [ ] Less text by default: short labels first, the long explanation behind one key (`?`/Enter); keep every
      safety statement reachable, never removed (S-invariants that need the user to know something stay visible).
- [ ] The administrator window redesigned like the TUI: framed header, one line per step with the item's real
      name (driver names, folders), a progress/elapsed bar, a clear result table, outcomes in words
      ("in use, left alone" instead of "stopped with code N"), and a consistent finish.
- [ ] Group repeated items ("Old driver packages x20") into one plan line with an expandable list.
- [ ] Review every string in `strings.rs` for tone and length; screenshot tests for all screens at 80x24.
- [ ] Optional: a first-run welcome that is short.

**Done when:** the owner uses every screen and the administrator window and says it no longer feels like a
prototype; snapshot tests cover the new layouts; no safety wording was lost (checked against `SAFETY.md`).

## M9: Release 1.0
- [ ] README for users (screenshots/GIF via a recorded TUI session, safety explanation, SmartScreen note, uninstall steps).
- [ ] Release workflow, `SHA256SUMS`, changelog.
- [ ] Final full sandbox run + a fresh-profile run (new local user on the owner's machine is *not* required, sandbox is enough).
- [ ] Independent review: a separate Claude Code subagent that hasn't seen the implementation
      audits `lw-safety` and `lw-exec` against `SAFETY.md` invariant by invariant and reports findings.
      All findings fixed or explicitly accepted by the owner.

**Done when:** a tagged release exists with a working zip, and the audit report is in `docs/reports/audit-1.0.md`.

---

## Later (post-1.0, not committed)
Windows toast notifications · winget/Scoop · code signing · ARM64 build · VHDX compaction for WSL/Docker
(with `wsl --shutdown` + `Optimize-VHD` on Pro) · `docker system prune` as an action · registry orphan
removal with `.reg` backup · Store app debloat (with reinstall path) · translations · per-folder
"watch" (alert when a folder grows past a size) · non-system-drive quarantine policies.
