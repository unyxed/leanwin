# Cleaning catalog

The catalog is the list of things LeanWin knows how to clean. It's data: TOML files in
`catalog/` embedded into the binary at build time (`include_str!`), parsed and validated at startup
(and in tests). A rule that fails validation is a build failure, not a runtime warning.

> **Path accuracy note for Claude Code:** the paths below are a researched starting point, not
> gospel. Third-party apps move their caches between versions. For every rule, before marking it
> `verified`, confirm the path and the "is it safe to delete" claim against the vendor's own docs
> or behavior, and, where possible, a **read-only** scan of the owner's machine
> (`leanwin scan --rule <id> --json`, which never deletes). Record the source in the rule's
> `evidence` field. If you can't confirm a rule, ship it as `enabled = false` with a note.
> Never guess.

---

## 1. Rule schema

```toml
[[rule]]
id          = "shader.nvidia"            # stable, dotted, never reused
name        = "NVIDIA shader cache"      # shown in the UI
group       = "Shader caches"            # UI grouping
tier        = "safe"                     # safe | moderate | system | review
default_mode = "ask"                     # off | ask | auto
max_mode    = "auto"                     # highest mode allowed (S9)
admin       = false
explain.what   = "Compiled GPU shaders saved by the NVIDIA driver so games load faster."
explain.effect = "Games may stutter or load slower the first time you play them again."
explain.returns = "Rebuilt automatically as you play."
kind        = "paths"                    # paths | tool | app-versions | projects | system-report | special
roots       = ["%LOCALAPPDATA%\\NVIDIA\\DXCache", "%LOCALAPPDATA%\\NVIDIA\\GLCache",
               "%USERPROFILE%\\AppData\\LocalLow\\NVIDIA\\PerDriverVersion\\DXCache"]
include     = ["**/*"]
exclude     = []
min_age_hours = 0
apps_closed = []                         # process names that must not be running
auto_threshold_mb = 500                  # in Auto: only clean when the rule's total exceeds this
quarantine  = true                       # ignored for safe tier (always direct)
evidence    = "https://… or 'observed on 25H2, driver 5xx'"
verified    = false                      # set true only after verification (see note above)
enabled     = true
```

Validation (unit-tested):
- `id` unique, `tier` valid, `default_mode ≤ max_mode`, `max_mode = auto` only if `tier = safe` (S9).
- Every root expands to a path that's **not** inside a protected subtree, unless it's
  exactly one of the carve-outs in `SAFETY.md` §3 *and* the carve-out names this rule's ID.
- `include` patterns can't contain `..`, absolute paths, or drive letters.
- `kind = tool` rules reference a tool ID from the fixed tool allowlist in `lw-exec` (S6).
- `explain.*` all present and ≤ 200 chars each, written for a non-technical reader.

Environment tokens (`%LOCALAPPDATA%` etc.) are resolved by LeanWin from Known Folders for the
**target user** (`SAFETY.md` §6), never by naive environment expansion.

### Modes and Auto behavior

- **Off**: not scanned.
- **Ask** (default for most): scanned. Results appear in Clean with sizes, and nothing happens until
  the user approves a plan.
- **Auto**: allowed only for `safe` + `max_mode = "auto"`. Cleaned during scheduled runs (or the
  "Run auto rules" action) **only if** the rule's total is above `auto_threshold_mb` (configurable
  per rule). Continuously wiping a cache that's helping you is pointless. Every Auto cleanup is
  logged and shown in the "Since you last looked" summary on next launch (D4).

---

## 2. Rules

Defaults reflect the owner's stated wishes: caches are cleaned, but the user decides per cache.
That's why shader caches default to **Ask** even though they're allowed to be Auto.

### 2.1 Temporary files and Windows caches

| id | What | Paths / method | Tier | Default | Max | Admin | Notes |
|----|------|----------------|------|---------|-----|-------|-------|
| `user.temp` | Your temp folder | `%LOCALAPPDATA%\Temp` (`%TEMP%` of target user) | safe | auto | auto | no | `min_age_hours = 24`, skip locked |
| `windows.temp` | Windows temp folder | `%SystemRoot%\Temp` | safe | auto | auto | yes | `min_age_hours = 24` |
| `windows.thumbcache` | Thumbnail & icon cache | `%LOCALAPPDATA%\Microsoft\Windows\Explorer\thumbcache_*.db`, `iconcache_*.db` | safe | ask | auto | no | Explorer locks the live DBs, so they're skipped. Fine |
| `windows.wer` | Error report archives | `%LOCALAPPDATA%\Microsoft\Windows\WER\{ReportArchive,ReportQueue,Temp}`, `%ProgramData%\Microsoft\Windows\WER\{ReportArchive,ReportQueue,Temp}` | safe | auto | auto | partly | ProgramData part needs admin |
| `windows.wer-machine` | Error report archives, all accounts | `%ProgramData%\Microsoft\Windows\WER\{ReportArchive,ReportQueue,Temp}` (three roots) | safe | ask | ask | yes | Split from `windows.wer` (D23): the protected list names this id for those three folders only. Runs only in the administrator window, deletes directly, no undo copy |
| `windows.delivery-optimization` | Delivery Optimization cache | tool: one fixed PowerShell command (see SAFETY S6, D23), never with the pinned-files switch | system (was `safe`, D23: tools only run for system-tier rules, so the restore point rule S12 applies too) | off | ask | yes | Size is not shown by the normal copy (the cache folder needs administrator rights). Runs only in the administrator window |
| `windows.recycle-bin` | Recycle Bin | `SHQueryRecycleBinW` / `SHEmptyRecycleBinW`, per drive | moderate | ask | ask | no | Things in the bin were deleted on purpose but are still "undo-able". The user decides |
| `windows.update-download` | Downloaded update files | `%SystemRoot%\SoftwareDistribution\Download` | moderate (was `system`, D23; the Guard refuses file actions at `system`) | ask | ask | yes | Only if no reboot is pending (check `RebootPending`/`RebootRequired` keys and `PendingFileRenameOperations`) **and** Windows Update isn't currently installing (`wuauserv` not in an active install). If anything is uncertain, skip (S7). Never stop services |
| `windows.cbs-old-logs` | Old servicing log archives | `%SystemRoot%\Logs\CBS\CbsPersist_*.{cab,log}` older than 30 days | moderate | ask | ask | yes | `quarantine = false`, reason: "logs are only for troubleshooting past updates" |

> **M5 status of these rows (decision D22, 2026-11-02).** `windows.temp` and `windows.cbs-old-logs` ship as
> path rules in `catalog/windows.toml`, **disabled** (contents not observable without administrator rights, or nothing old
> enough yet). `windows.update-download` ships as a `moderate` file rule since D23 (the Guard refuses file actions at tier
> `system`, S6). It runs only while no restart is pending and no Windows installer worker is running, asked when the
> plan is made and again right before it runs; anything Windows will not say means "not now". There is no documented
> "Windows Update is installing" signal, so the installer workers (TiWorker, TrustedInstaller) stand in for it. The ProgramData part of `windows.wer` is
> now the separate rule `windows.wer-machine` (D23); the protected list names that id for the three folders. `windows.delivery-optimization` ships as a `system` rule that runs the one approved PowerShell command (D23). All of them are unverified on a real PC and say so in their `note`.

### 2.2 Crash dumps

| id | What | Paths | Tier | Default | Admin | Notes |
|----|------|-------|------|---------|-------|-------|
| `crash.kernel` | Full system crash dump | `%SystemRoot%\MEMORY.DMP` | moderate | ask | yes | Often several GB. `quarantine = false`, reason: "dumps are only for diagnosing a past crash". Explain shows the dump's date |
| `crash.minidump` | Small crash dumps | `%SystemRoot%\Minidump\*.dmp` | moderate | ask | yes | same opt-out |
| `crash.livekernel` | Live kernel reports | `%SystemRoot%\LiveKernelReports\**\*.dmp` | moderate | ask | yes | same opt-out. Can be very large after GPU driver resets |
| `crash.user` | App crash dumps | `%LOCALAPPDATA%\CrashDumps\*.dmp` | moderate | ask | no | same opt-out |

### 2.3 Shader caches

All `safe`, default **ask**, max **auto**. `explain.effect` always mentions first-launch stutter.

| id | Paths |
|----|-------|
| `shader.directx` | `%LOCALAPPDATA%\D3DSCache` |
| `shader.nvidia` | `%LOCALAPPDATA%\NVIDIA\DXCache`, `%LOCALAPPDATA%\NVIDIA\GLCache`, `%USERPROFILE%\AppData\LocalLow\NVIDIA\PerDriverVersion\DXCache` |
| `shader.amd` | `%LOCALAPPDATA%\AMD\DxCache`, `%LOCALAPPDATA%\AMD\DxcCache`, `%LOCALAPPDATA%\AMD\GLCache`, `%LOCALAPPDATA%\AMD\VkCache` |
| `shader.intel` | `%USERPROFILE%\AppData\LocalLow\Intel\ShaderCache` |
| `shader.steam` | `<each Steam library>\steamapps\shadercache\*` (libraries from `libraryfolders.vdf`) | `apps_closed = ["steam.exe"]`. Show per game, using `appmanifest_<id>.acf` names |

### 2.4 Browser & app caches

`safe`, default **ask**, max **auto**, with `apps_closed` set. Only the cache subfolders listed. Never
profiles, cookies, history, logins, or extensions (S13/§3). Each browser profile is discovered
(`Default`, `Profile N`).

| id | Paths (per profile) | apps_closed |
|----|---------------------|-------------|
| `browser.chrome` | `%LOCALAPPDATA%\Google\Chrome\User Data\<profile>\{Cache,Code Cache,GPUCache,DawnCache,DawnGraphiteCache,DawnWebGPUCache}`, `User Data\{ShaderCache,GrShaderCache,GraphiteDawnCache}` | chrome.exe |
| `browser.edge` | same layout under `%LOCALAPPDATA%\Microsoft\Edge\User Data` | msedge.exe |
| `browser.brave` | same layout under `%LOCALAPPDATA%\BraveSoftware\Brave-Browser\User Data` | brave.exe |
| `browser.firefox` | `%LOCALAPPDATA%\Mozilla\Firefox\Profiles\<profile>\{cache2,startupCache,jumpListCache}` | firefox.exe |
| `app.electron-caches` | For known Electron apps (Discord, Slack, VS Code, Cursor, Teams, Spotify, Figma, Notion, Obsidian): `{Cache,Code Cache,GPUCache,DawnCache,CachedData}` under their `%APPDATA%` folder. One sub-rule per app so the user can toggle individually | each app's exe |
| `app.spotify-storage` | `%LOCALAPPDATA%\Spotify\Storage`, `%LOCALAPPDATA%\Spotify\Data` | Spotify.exe. Offline downloads live in `Data`. Explain says so. Default **ask**, max **ask** |

### 2.5 Developer caches (tool-first, T6)

If the tool is on `PATH`, run its own cleanup command. Otherwise fall back to the paths listed.
Size is always measured from disk (read-only) before and after.

| id | Tool command (preferred) | Fallback paths | Tier | Default | Max | Notes |
|----|--------------------------|----------------|------|---------|-----|----|
| `dev.npm` | `npm cache clean --force` | `%LOCALAPPDATA%\npm-cache\_cacache` | safe | ask | auto | |
| `dev.pnpm` | `pnpm store prune` (removes only unreferenced packages) | none. Never delete the store directly | safe | ask | auto | |
| `dev.yarn` | `yarn cache clean` | `%LOCALAPPDATA%\Yarn\Cache` | safe | ask | auto | |
| `dev.bun` | `bun pm cache rm` | `%USERPROFILE%\.bun\install\cache` | safe | ask | auto | |
| `dev.pip` | `pip cache purge` (each Python found by `py -0p`) | `%LOCALAPPDATA%\pip\Cache` | safe | ask | auto | |
| `dev.uv` | `uv cache prune` | none | safe | ask | auto | |
| `dev.cargo` | none built-in | `%USERPROFILE%\.cargo\registry\{cache,src}`, `%USERPROFILE%\.cargo\git\checkouts` | safe | ask | auto | |
| `dev.nuget-http` | `dotnet nuget locals http-cache --clear` and `plugins-cache` | `%LOCALAPPDATA%\NuGet\v3-cache`, `%LOCALAPPDATA%\NuGet\plugins-cache` | safe | ask | auto | |
| `dev.nuget-packages` | `dotnet nuget locals global-packages --clear` | `%USERPROFILE%\.nuget\packages` | moderate | ask | ask | Re-downloads every package on next restore. Offline builds break until then |
| `dev.go` | `go clean -cache` (and `-modcache` as a separate moderate rule `dev.go-mod`) | — | safe | ask | auto | |
| `dev.gradle` | — | `%USERPROFILE%\.gradle\caches`, `%USERPROFILE%\.gradle\wrapper\dists\*` except the newest per major | moderate | ask | ask | |
| `dev.maven` | — | `%USERPROFILE%\.m2\repository` | moderate | ask | ask | |
| `dev.unity-cache` | — | `%LOCALAPPDATA%\Unity\cache`, `%APPDATA%\Unity\Asset Store-5.x` (downloaded asset packages: moderate) | safe / moderate | ask | auto / ask | |
| `dev.unreal-ddc` | — | `%LOCALAPPDATA%\UnrealEngine\Common\DerivedDataCache` | safe | ask | auto | Explain: shaders recompile, first editor launch is slow |
| `dev.vs-cache` | — | `%LOCALAPPDATA%\Microsoft\VisualStudio\*\ComponentModelCache`, `%LOCALAPPDATA%\Temp\VSFeedbackIntelliCodeLogs` | safe | ask | auto | `apps_closed = ["devenv.exe"]` |
| `dev.docker-report` | `docker system df` (read-only) | — | report | — | — | Report only in v1: shows reclaimable images/build cache and suggests `docker system prune`. WSL/Docker `.vhdx` sizes shown, never deleted |


### 2.6 Inactive project build output (`projects` kind, review tier)

The user picks project roots (e.g. `D:\dev`). Nothing is scanned by default. LeanWin finds projects
whose **newest source file** (excluding the output folder itself) is older than N days
(default 30) and offers their regenerable output folders:

| Marker | Output folder offered |
|--------|----------------------|
| `package.json` | `node_modules`, `.next`, `.nuxt`, `.turbo`, `.parcel-cache`, `dist` only if listed in `.gitignore` |
| `Cargo.toml` | `target` |
| `*.uproject` | `DerivedDataCache`, `Intermediate`, `Binaries`. **Never `Saved`** (user data) or `Content` |
| `ProjectSettings/ProjectVersion.txt` (Unity) | `Library`, `Temp`, `obj`, `Logs` |
| `*.csproj` / `*.sln` | `bin`, `obj` |
| `CMakeLists.txt` | `build`, `out`, `cmake-build-*` only if they contain `CMakeCache.txt` |
| `pyproject.toml` / `requirements.txt` | `.venv`/`venv` only if it contains `pyvenv.cfg`. Labelled "you'll need to reinstall packages" |
| `build.gradle(.kts)` | `build`, `.gradle` |

An output folder is offered only if the project is a git repo **and** the folder is git-ignored
(`git check-ignore`), or the folder matches the strict marker checks above. Delete is direct
(regenerable) after the item is approved. The plan shows the "rebuild command" per project type.

### 2.7 Old app versions (`app-versions` kind, moderate tier, quarantine)

Generic engine: a version-family matcher (folder name regex → `(family, version)`). It keeps the
**newest** version, plus any version that a running process, shortcut, Run key, or the app's own
pointer file references. Others are offered.

| id | Location & pattern | Keep logic |
|----|--------------------|------------|
| `versions.squirrel` | `%LOCALAPPDATA%\<App>\app-<semver>` for Squirrel apps (Discord, Discord PTB/Canary, Slack, GitHub Desktop, Postman, others detected by presence of `Update.exe` + `app-*`) and `<App>\packages\*.nupkg` (except newest full) | newest `app-*` + the one `Update.exe`/shortcut points to |
| `versions.vscode-ext` | `%USERPROFILE%\.vscode\extensions\<publisher>.<name>-<ver>[-<platform>]` (also `.cursor`, `.vscode-insiders`, `.windsurf`) | keep the versions listed in `extensions.json` of that folder; respect `.obsolete` |
| `versions.jetbrains` | `%LOCALAPPDATA%\JetBrains\<Product><YYYY.N>`, `%APPDATA%\JetBrains\<Product><YYYY.N>` (caches/logs/config of old IDE versions) | keep any version whose IDE is installed (Uninstall keys / Toolbox `state.json`) **and** the newest per product. Config folders are review tier (they hold settings) |
| `versions.gradle-dists` | see `dev.gradle` | |
| `versions.nvidia-installer` | `C:\NVIDIA\DisplayDriver\*`, `%ProgramData%\NVIDIA Corporation\Downloader\*` | everything (extracted installers). Tier `safe`, Ask |
| `versions.amd-installer` | `C:\AMD\*` (extracted driver packages) | everything. Tier `safe`, Ask |
| `versions.dotnet-sdk-report` | `dotnet --list-sdks` / `--list-runtimes` | **report only**, recommends Microsoft's official uninstall tool. Never deletes SDKs |
| `versions.vcredist-report` | Visual C++ redistributables | **report only**, with explanation of why multiple versions are normal |

### 2.8 Windows system storage (system tier, admin, restore point, official tools only)

| id | Report (read-only) | Action | Default | Extra warnings |
|----|--------------------|--------|---------|----------------|
| `system.component-store` | `DISM /Online /Cleanup-Image /AnalyzeComponentStore`, parsed into: actual size, shared with Windows, backups & disabled features, cache & temp, reclaimable packages, "cleanup recommended". The UI explains why Explorer's WinSxS size is misleading (hard links) | `DISM /Online /Cleanup-Image /StartComponentCleanup` | ask | Can take 10+ minutes. Shows progress and can't be cancelled midway. The UI says so |
| `system.component-store-resetbase` | — | `DISM /Online /Cleanup-Image /StartComponentCleanup /ResetBase` | off | Separate rule, Off by default. "Installed updates can no longer be uninstalled." |
| `system.driver-store` | `pnputil /enum-drivers` (parse; prefer `/format xml` if available on this build, else text), grouped by original name + provider + class | `pnputil /delete-driver oemNN.inf` for **non-newest versions only**, **never with `/force`**, so pnputil itself refuses drivers in use | ask | Restore point. Shows driver name, version, date, size of each package from `DriverStore\FileRepository` |
| `system.installer-orphans` | MSI API (`SAFETY.md` §5.2) | Quarantine unreferenced `.msi`/`.msp` (30-day minimum) | ask | Restore point. "These files are used to repair or uninstall programs. LeanWin only moves files that no installed program refers to." |
| `system.package-cache-report` | `%ProgramData%\Package Cache` size per product | **report only** | — | Explains why deleting it breaks repairs/uninstalls |
| `system.windows-old` | Size of `C:\Windows.old`, `C:\$WINDOWS.~BT`, `C:\$WINDOWS.~WS`; rollback window via `DISM /Online /Get-OSUninstallWindow` | `SAFETY.md` §5.3 | ask | "Ends your ability to roll back to the previous Windows version." |
| `system.hibernation` | `hiberfil.sys` size + `powercfg /a` | Choice: `powercfg /hibernate /type reduced` (keeps Fast Startup) or `powercfg /hibernate off` | off | Off also disables Fast Startup and hibernate. Fully reversible via `powercfg /hibernate on`. LeanWin offers the reverse action in the same screen |
| `system.restore-points` | `vssadmin list shadowstorage` + `vssadmin list shadows` | `vssadmin delete shadows /for=C: /oldest` (repeatable, one at a time, never `/all`); or resize max storage via `vssadmin resize shadowstorage` | ask | Never deletes the newest restore point. Never deletes one LeanWin just created |
| `system.reserved-storage` | `DISM /Online /Get-ReservedStorageState` | `DISM /Online /Set-ReservedStorageState /State:Disabled` | off | "Updates may fail when your disk is almost full." Reversible |
| `system.pagefile-report` | pagefile size & config | **report only** | — | Explains why not to disable it |
| `system.registry-report` | Orphaned uninstall entries (Uninstall keys whose `InstallLocation`/`UninstallString` target is missing), orphaned `HKCU\Software\<Vendor>` with no matching install | **report only** (D9) | — | |

Every DISM/pnputil/vssadmin/powercfg output parser must be tested against **recorded real
outputs** in `tests/fixtures/tools/` (capture them read-only on the owner's machine with the
report commands only), including a non-English locale sample. Parsing is locale-sensitive: if a
parser can't recognize the output, the rule reports "couldn't read Windows' answer" and does
nothing (S7). Where a structured or locale-independent alternative exists (e.g. `/English` for DISM,
XML formats), use it.

---

## 3. Review features

### 3.1 Leftovers of uninstalled apps (`leftovers`)

**Inventory** (all must succeed, see `SAFETY.md` §5.1):
1. Uninstall keys: `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall`, the `WOW6432Node`
   twin, `HKCU\…\Uninstall` of the target user. Collect `DisplayName`, `Publisher`,
   `InstallLocation`, `DisplayIcon`, `UninstallString` and folder paths inside them.
2. MSIX/Store packages for the target user (`Windows.Management.Deployment.PackageManager`):
   name, publisher, family name, install path.
3. Package managers if present: `winget list` (export JSON), Scoop (`%USERPROFILE%\scoop\apps`),
   Chocolatey (`%ProgramData%\chocolatey\lib`).
4. Live references: running process image paths, service `ImagePath`s, scheduled task actions,
   `Run`/`RunOnce` keys (HKLM/HKCU), Start Menu & desktop shortcut targets, registered COM
   `LocalServer32`/`InprocServer32` paths (HKCR CLSID, both views).

**Candidates**: see `SAFETY.md` §5.1 locations.

**Never-candidate list** (data file `catalog/leftovers-ignore.toml`, owner-extendable): folders that
belong to Windows or are shared by many apps. Examples: `Microsoft`, `Windows`, `Packages`,
`Temp`, `Programs`, `Comms`, `ConnectedDevicesPlatform`, `D3DSCache`, `CrashDumps`, `PeerDistRepub`,
`Microsoft Help`, `Package Cache`, `NVIDIA Corporation`, `NVIDIA`, `Intel`, `AMD`, `Realtek`,
`Common Files`, `WindowsApps`, `Windows Defender`, `Windows NT`, `Windows Mail`,
`Windows Media Player`, `Windows Sidebar`, `Internet Explorer`, `ModifiableWindowsApps`,
`regid.*`, `ssh`, `USOShared`, `USOPrivate`, `SoftwareDistribution`, `LeanWin`, plus every
dev-tool cache folder already owned by a catalog rule.

**Matching & confidence**:
- Normalize names: lowercase, remove version numbers, bitness tags (`x64`, `(x86)`), punctuation,
  and corporate suffixes (`inc`, `llc`, `ltd`, `gmbh`, `corporation`, `software`, `technologies`, `games`, `studio(s)`).
- Folder is **matched** (not a candidate) if its normalized name equals, or is a token-prefix of, any
  inventory DisplayName or Publisher, is a path component of any inventory path, or appears in
  `catalog/leftovers-map.toml`: a curated map from folder names to the products that create them
  (e.g. `Code` → "Microsoft Visual Studio Code", `Mozilla` → Firefox|Thunderbird,
  `Battle.net`/`Blizzard Entertainment` → Battle.net). When in doubt, it's matched.
- Unmatched folders get a confidence score:
  - **High**: an MSIX family folder with no installed package, **or** the folder name exactly matches a
    product in the map whose product isn't installed **and** not modified in 30+ days.
  - **Medium**: no match anywhere, not modified in 90+ days, contains no executables referenced anywhere.
  - **Low**: everything else unmatched. Shown in a collapsed "Low confidence" section, never pre-selected.
  - "May contain your data" lowers confidence by one level (`SAFETY.md` §5.1).
- Every item shows its **reasons** in plain words, e.g. "No installed program is called 'Foo' or made
  by 'Foo Corp'. Last changed 14 months ago. 820 MB. Contains no files that look like your documents."

### 3.2 Duplicate files (`duplicates`)

- Roots: the user picks. Default suggestions: Downloads, Desktop, Documents, Pictures, Videos,
  Music, and other drives' top-level folders. Protected system locations are never scanned.
- Skip: files below a minimum size (default 1 MiB, configurable), reparse points, cloud
  placeholders (S14), system/hidden files unless enabled, and anything inside a catalog-rule path.
- Hard links to the same file (same volume serial + 128-bit file ID) aren't duplicates. Group
  them as one.
- Pipeline: group by size → hash first 16 KiB + last 16 KiB → full BLAKE3, streamed, parallel per
  physical disk (don't thrash one HDD with many threads: 1 thread per rotational disk,
  N per SSD; detect via `IOCTL_STORAGE_QUERY_PROPERTY` seek penalty).
- Results: groups sorted by wasted space. Keep-rules: newest, oldest, shortest path, by
  folder priority ("prefer keeping files in Pictures over Downloads"), manual.
- Actions: **Recycle Bin** (default), quarantine, or "replace with hard link" (same volume only,
  advanced, with warning "editing one will change all copies"). Never direct delete.

### 3.3 Analyzer delete

From the analyzer, the user may send any non-protected item to the Recycle Bin (or quarantine if
it's too large for the bin). Protected items show a lock icon and the reason. This goes through
the Guard like everything else (`review` tier semantics).
