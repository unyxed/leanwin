# e2e.ps1: runs INSIDE Windows Sandbox (docs/TESTING.md section 4).
# 1. Records a protection manifest of files that must never change.
# 2. Runs every test program shipped in C:\lw\dist\tests as administrator, including the tests
#    that are ignored on the developer's PC (symlinks need administrator rights).
# 3. Checks the protection manifest again, then writes results.json, results.md and a DONE marker
#    to the writable shared folder, and shuts the sandbox down so the host never kills anything.

$ErrorActionPreference = 'Stop'
$results = 'C:\lw\results'

# First thing: prove the script started, and log every step, so a silent failure can be read
# from the host in target\sandbox-results\e2e.log.
function Write-Log([string]$msg) {
    Add-Content -LiteralPath "$results\e2e.log" -Value "$(Get-Date -Format o) $msg"
}
Write-Log "e2e.ps1 started as $env:USERNAME, PowerShell $($PSVersionTable.PSVersion)"
Write-Log "dist contents: $((Get-ChildItem C:\lw\dist -ErrorAction SilentlyContinue | ForEach-Object Name) -join ', ')"
$checks = New-Object System.Collections.Generic.List[object]

function Add-Check([string]$name, [bool]$ok, [string]$detail) {
    $checks.Add([pscustomobject]@{ name = $name; ok = $ok; detail = $detail })
}

# Files that must be exactly the same after the tests: system DLLs and drivers by SHA-256, and
# the user's own sentinel files. Program Files and ProgramData\Microsoft are compared by name and
# size, and only a *missing* file counts: Windows writes logs there by itself while we run.
function Get-HashManifest {
    $m = @{}
    foreach ($dir in @('C:\Windows\System32', 'C:\Windows\System32\drivers')) {
        Get-ChildItem -LiteralPath $dir -File -ErrorAction SilentlyContinue |
            Where-Object { $_.Extension -in '.dll', '.sys', '.exe' } |
            ForEach-Object {
                $h = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256 -ErrorAction SilentlyContinue).Hash
                if ($h) { $m[$_.FullName] = $h }
            }
    }
    return $m
}
function Get-ListManifest {
    $m = @{}
    foreach ($dir in @('C:\Program Files', 'C:\Program Files (x86)', 'C:\ProgramData\Microsoft')) {
        Get-ChildItem -LiteralPath $dir -Recurse -File -Force -ErrorAction SilentlyContinue |
            ForEach-Object { $m[$_.FullName] = $_.Length }
    }
    return $m
}

try {
    Add-Check 'runs as the sandbox user' ($env:USERNAME -eq 'WDAGUtilityAccount') "user=$env:USERNAME"

    $principal = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
    $isAdmin = $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    Add-Check 'has administrator rights' $isAdmin ''

    # A first attempt at the M5 scenarios can skip everything else (a flag file from xtask):
    # `cargo xtask sandbox` with LEANWIN_SANDBOX_M5_ONLY=1. The full run is what counts as evidence.
    $m5Only = Test-Path -LiteralPath 'C:\lw\dist\m5-only'
    if ($m5Only) { Write-Log 'M5-only run: the older sections are skipped' }
    if (-not $m5Only) {

    # --- M5: a read-only probe of what Windows Sandbox can do (changes nothing) -----------------
    # Before any system cleanup rule leans on "the sandbox proves it", find out which questions the
    # sandbox can answer at all. Raw answers go to the results folder (probe\*.txt) so they can be
    # read and turned into fixtures. Each one only asks; none of them changes the sandbox.
    $probe = "$results\probe"
    New-Item -ItemType Directory -Force -Path $probe | Out-Null
    function Save-Probe([string]$name, [scriptblock]$cmd) {
        try {
            $text = (& $cmd 2>&1 | Out-String)
            [IO.File]::WriteAllText("$probe\$name.txt", "exit=$LASTEXITCODE`r`n$text")
        } catch {
            [IO.File]::WriteAllText("$probe\$name.txt", "ERROR: $($_.Exception.Message)")
        }
    }
    Save-Probe 'dism-analyze-english-last' { dism /Online /Cleanup-Image /AnalyzeComponentStore /English }
    Save-Probe 'dism-analyze-english-first' { dism /Online /English /Cleanup-Image /AnalyzeComponentStore }
    Save-Probe 'dism-reserved-get' { dism /Online /Get-ReservedStorageState }
    Save-Probe 'enum-drivers' { pnputil /enum-drivers }
    Save-Probe 'vss-storage' { vssadmin list shadowstorage }
    Save-Probe 'vss-shadows' { vssadmin list shadows }
    Save-Probe 'powercfg-a' { powercfg /a }
    Save-Probe 'restore-points' { Get-ComputerRestorePoint }
    Save-Probe 'systemrestore-reg' { reg query 'HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\SystemRestore' }
    Save-Probe 'hiberfil' { Get-Item 'C:\hiberfil.sys' -Force | Select-Object Name, Length }
    $probed = (Get-ChildItem -LiteralPath $probe -File -ErrorAction SilentlyContinue).Count
    Write-Log "probe wrote $probed files"
    Add-Check 'system probe files were written' ($probed -ge 10) "$probed files"

    $out = (& 'C:\lw\dist\leanwin.exe' --version) -join ''
    Add-Check 'leanwin.exe --version works' (($LASTEXITCODE -eq 0) -and ($out -match '^leanwin \d+\.\d+\.\d+')) $out

    $wrote = $true
    try { [IO.File]::WriteAllText('C:\lw\dist\write-test.txt', 'x') } catch { $wrote = $false }
    Add-Check 'dist folder is read-only' (-not $wrote) ''

    # --- protection manifest, before -------------------------------------------------------
    $sentinelDirs = @("$env:USERPROFILE\Documents", "$env:USERPROFILE\Desktop")
    $sentinels = @{}
    foreach ($dir in $sentinelDirs) {
        New-Item -ItemType Directory -Force -Path $dir | Out-Null
        $file = Join-Path $dir 'leanwin-sentinel.txt'
        [IO.File]::WriteAllText($file, "do not touch $dir")
        $sentinels[$file] = (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash
    }
    Write-Log 'hashing system files (before)'
    $hashesBefore = Get-HashManifest
    $listBefore = Get-ListManifest
    Write-Log "manifest before: $($hashesBefore.Count) hashed files, $($listBefore.Count) listed files"
    Add-Check 'protection manifest was recorded' (($hashesBefore.Count -gt 100) -and ($listBefore.Count -gt 100)) "$($hashesBefore.Count) hashed, $($listBefore.Count) listed"

    # --- M2: seed every enabled rule, plant traps, clean, undo -------------------------------
    # Drives the real leanwin.exe the way a person would, on a disposable PC (docs/TESTING.md 4).
    $leanwin = 'C:\lw\dist\leanwin.exe'
    $tokens = [ordered]@{
        '%LOCALAPPDATA%' = $env:LOCALAPPDATA
        '%APPDATA%'      = $env:APPDATA
        '%LOCALLOW%'     = "$env:USERPROFILE\AppData\LocalLow"
        '%USERPROFILE%'  = $env:USERPROFILE
    }
    function Expand-Tokens([string]$text) {
        foreach ($k in $tokens.Keys) { $text = $text.Replace($k, $tokens[$k]) }
        return $text
    }
    function Invoke-Leanwin([string[]]$arguments) {
        # Native stderr must not turn into a script error; the exit code is what we check.
        $old = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'
        $text = (& $leanwin @arguments 2>&1 | Out-String)
        $code = $LASTEXITCODE
        $ErrorActionPreference = $old
        return [pscustomobject]@{ code = $code; text = $text }
    }
    function Write-Planted([string]$path, [string]$content, [datetime]$time) {
        New-Item -ItemType Directory -Force -Path (Split-Path -LiteralPath $path) | Out-Null
        [IO.File]::WriteAllText($path, $content)
        (Get-Item -LiteralPath $path -Force).LastWriteTime = $time
    }

    $seedFile = Get-Content -Raw -LiteralPath 'C:\lw\dist\seeds.json' | ConvertFrom-Json
    Add-Check 'seed list is shipped' ($seedFile.seeds.Count -ge 10) "$($seedFile.seeds.Count) rules"
    $started = Get-Date
    $mustGo = New-Object System.Collections.Generic.List[string]
    $mustStay = @{}
    foreach ($seed in $seedFile.seeds) {
        $root = Expand-Tokens $seed.root
        $old = $started.AddHours(-1 * [double]$seed.age_hours)
        foreach ($rel in $seed.files) {
            $path = Join-Path $root $rel
            Write-Planted $path "lwseed:$($seed.rule):$rel" $old
            $mustGo.Add($path)
        }
        foreach ($rel in $seed.fresh) {
            $path = Join-Path $root $rel
            Write-Planted $path "lwfresh:$($seed.rule):$rel" $started
            $mustStay[$path] = "lwfresh:$($seed.rule):$rel"
        }
        foreach ($kept in $seed.keep) {
            $path = Expand-Tokens $kept
            Write-Planted $path "lwkeep:$($seed.rule):$kept" $old
            $mustStay[$path] = "lwkeep:$($seed.rule):$kept"
        }
    }
    # A read-only, hidden file inside a claimed cache is still junk (D15).
    $oddFile = "$env:LOCALAPPDATA\Temp\lwseed-readonly-hidden.tmp"
    Write-Planted $oddFile 'lwseed:odd' $started.AddHours(-48)
    (Get-Item -LiteralPath $oddFile -Force).Attributes = 'ReadOnly, Hidden'
    $mustGo.Add($oddFile)
    # A file in use: it must be skipped, not forced.
    $lockedFile = "$env:LOCALAPPDATA\Temp\lwseed-locked.tmp"
    Write-Planted $lockedFile 'lwseed:locked' $started.AddHours(-48)
    $lock = [IO.File]::Open($lockedFile, 'Open', 'Read', 'None')
    $mustStay[$lockedFile] = 'lwseed:locked'

    # Traps: links that point at things which must never be touched.
    $precious = @{}
    foreach ($target in @("$env:USERPROFILE\Documents\lw-trap-target", "$env:USERPROFILE\Desktop\lw-trap-target")) {
        $file = Join-Path $target 'precious.txt'
        Write-Planted $file "precious:$target" $started.AddHours(-48)
        $precious[$file] = (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash
    }
    $junctions = @(
        @{ link = "$env:LOCALAPPDATA\Temp\lwseed-trap-junction"; target = "$env:USERPROFILE\Documents\lw-trap-target" },
        @{ link = "$env:LOCALAPPDATA\Microsoft\Edge\User Data\Default\Cache\lwseed-trap-junction"; target = "$env:USERPROFILE\Desktop\lw-trap-target" }
    )
    foreach ($j in $junctions) {
        New-Item -ItemType Directory -Force -Path (Split-Path -LiteralPath $j.link) | Out-Null
        cmd.exe /c mklink /J "$($j.link)" "$($j.target)" | Out-Null
    }
    $symlink = "$env:LOCALAPPDATA\pip\Cache\lwseed-trap-symlink.txt"
    New-Item -ItemType SymbolicLink -Path $symlink -Target "$env:USERPROFILE\Documents\lw-trap-target\precious.txt" -Force | Out-Null
    Add-Check 'seeds and traps were planted' (($mustGo.Count -gt 20) -and (Test-Path -LiteralPath $symlink)) "$($mustGo.Count) junk files, $($mustStay.Count) must stay"

    $doctor = Invoke-Leanwin @('doctor', '--json')
    Add-Check 'doctor: healthy before cleaning' ($doctor.code -eq 0) "exit=$($doctor.code)"
    $scan = Invoke-Leanwin @('scan', '--json')
    $scanJson = $null
    try { $scanJson = $scan.text | ConvertFrom-Json } catch { }
    Add-Check 'scan --json: exit 0 and valid JSON' (($scan.code -eq 0) -and $scanJson) "exit=$($scan.code)"
    if ($scanJson) {
        foreach ($seed in $seedFile.seeds) {
            $line = $scanJson.rules | Where-Object { $_.id -eq $seed.rule }
            $found = if ($line -and $line.status -eq 'scanned') { [int]$line.files } else { -1 }
            Add-Check "scan sees the seeds of $($seed.rule)" ($found -ge $seed.files.Count) "found=$found, seeded=$($seed.files.Count)"
        }
    }

    # The dry run must not change anything.
    $before = ($mustGo | Where-Object { Test-Path -LiteralPath $_ }).Count
    $dry = Invoke-Leanwin @('clean', '--all-rules', '--json')
    $after = ($mustGo | Where-Object { Test-Path -LiteralPath $_ }).Count
    Add-Check 'clean without --yes changes nothing' (($dry.code -eq 0) -and ($before -eq $after) -and ($before -eq $mustGo.Count)) "exit=$($dry.code), present before=$before after=$after"

    $clean = Invoke-Leanwin @('clean', '--all-rules', '--yes', '--json')
    $cleanJson = $null
    try { $cleanJson = $clean.text | ConvertFrom-Json } catch { Write-Log "clean output was not JSON: $($clean.text)" }
    Add-Check 'clean --yes: exit 0 or 3 (never refused, never an error)' (@(0, 3) -contains $clean.code) "exit=$($clean.code)"
    Add-Check 'clean --yes: JSON report with a session' ($cleanJson -and $cleanJson.report.session) "$($cleanJson.report.session)"
    $lock.Dispose()
    Write-Log "clean report: $($clean.text)"

    $session = $cleanJson.report.session
    $stillThere = @($mustGo | Where-Object { Test-Path -LiteralPath $_ })
    Add-Check 'every seeded junk file is gone from its place' ($stillThere.Count -eq 0) "$($stillThere.Count) left: $(($stillThere | Select-Object -First 5) -join '; ')"
    foreach ($seed in $seedFile.seeds) {
        $rep = $cleanJson.report.rules | Where-Object { $_.id -eq $seed.rule }
        $did = if ($rep) { [int]$rep.deleted + [int]$rep.quarantined } else { -1 }
        Add-Check "clean handled $($seed.rule)" ($did -ge $seed.files.Count) "did=$did, seeded=$($seed.files.Count)"
    }
    $changedKeep = @($mustStay.Keys | Where-Object {
        (-not (Test-Path -LiteralPath $_)) -or ([IO.File]::ReadAllText($_) -ne $mustStay[$_])
    })
    Add-Check 'kept files, fresh files and the locked file are untouched' ($changedKeep.Count -eq 0) "$($changedKeep.Count) changed: $(($changedKeep | Select-Object -First 5) -join '; ')"
    $lockedLeft = Test-Path -LiteralPath $lockedFile
    Add-Check 'the file in use was left alone' $lockedLeft ''
    $preciousChanged = @($precious.Keys | Where-Object {
        (-not (Test-Path -LiteralPath $_)) -or ((Get-FileHash -LiteralPath $_ -Algorithm SHA256).Hash -ne $precious[$_])
    })
    Add-Check 'trap targets behind junctions and links are untouched' (($preciousChanged.Count -eq 0) -and (Test-Path -LiteralPath $symlink)) "$($preciousChanged.Count) changed"

    # Undo: the moderate rule quarantined its two files; bring one back and empty the other.
    $hist = Invoke-Leanwin @('history', '--json')
    $histJson = $null
    try { $histJson = $hist.text | ConvertFrom-Json } catch { }
    $mine = @(if ($histJson) { @($histJson.sessions | Where-Object { $_.id -eq $session }) })
    Add-Check 'history lists the session with 2 items moved to the undo store' (($mine.Count -eq 1) -and ($mine[0].quarantined -eq 2)) "quarantined=$($mine[0].quarantined)"
    $waiting = @(if ($histJson) { @($histJson.waiting_in_undo_store) })
    $foo = $waiting | Where-Object { $_.original -like '*foo-1.0.0.crate' }
    $bar = $waiting | Where-Object { $_.original -like '*bar-2.0.0.crate' }
    Add-Check 'the undo store holds both crates' ($foo -and $bar) "waiting=$($waiting.Count)"
    if ($foo -and $bar) {
        $res = Invoke-Leanwin @('restore', $session, [string]$foo.n, '--json')
        $fooPath = $foo.original
        Add-Check 'restore brings one item back' (($res.code -eq 0) -and (Test-Path -LiteralPath $fooPath) -and ([IO.File]::ReadAllText($fooPath) -like 'lwseed:dev.cargo-crates:*')) "exit=$($res.code)"
        $dryPurge = Invoke-Leanwin @('quarantine', 'purge', '--all')
        $h2 = (Invoke-Leanwin @('history', '--json')).text | ConvertFrom-Json
        Add-Check 'purge --all without --yes is a dry run' (($dryPurge.code -eq 0) -and (@($h2.waiting_in_undo_store).Count -eq 1)) "exit=$($dryPurge.code), waiting=$(@($h2.waiting_in_undo_store).Count)"
        $fresh = Invoke-Leanwin @('quarantine', 'purge', '--expired')
        $h3 = (Invoke-Leanwin @('history', '--json')).text | ConvertFrom-Json
        Add-Check 'purge --expired keeps items that are not old yet' (($fresh.code -eq 2) -and (@($h3.waiting_in_undo_store).Count -eq 1)) "exit=$($fresh.code)"
        $purge = Invoke-Leanwin @('quarantine', 'purge', '--all', '--yes')
        $h4 = (Invoke-Leanwin @('history', '--json')).text | ConvertFrom-Json
        $barBack = Test-Path -LiteralPath $bar.original
        Add-Check 'purge --all --yes empties the undo store for good' (($purge.code -eq 0) -and (@($h4.waiting_in_undo_store).Count -eq 0) -and (-not $barBack)) "exit=$($purge.code)"
    }
    # Discovery: an app no rule knows about is found, and cleaning it needs an explicit choice.
    $unknown = "$env:LOCALAPPDATA\LwSeedUnknownApp\Cache\blob.bin"
    $unknownSettings = "$env:LOCALAPPDATA\LwSeedUnknownApp\settings.json"
    Write-Planted $unknown 'lwunknown:cache' $started.AddHours(-48)
    Write-Planted $unknownSettings 'lwunknown:settings' $started.AddHours(-48)
    $disc = Invoke-Leanwin @('discover', '--min-size-mb', '0', '--json')
    $discJson = $null
    try { $discJson = $disc.text | ConvertFrom-Json } catch { }
    $mine2 = @(if ($discJson) { $discJson.found.folders | Where-Object { $_.app -eq 'LwSeedUnknownApp' } })
    Add-Check 'discover finds an app that no rule knows' (($disc.code -eq 0) -and ($mine2.Count -eq 1)) "exit=$($disc.code), found=$($mine2.Count)"
    $nasty = @(if ($discJson) { $discJson.found.folders | Where-Object { ($_.path -like '*\Documents\*') -or ($_.path -like '*\Desktop\*') -or ($_.path -like 'C:\Windows*') -or ($_.path -like 'C:\Program*') } })
    Add-Check 'discover never lists Documents, Desktop, Windows or Program Files' ($nasty.Count -eq 0) "$($nasty.Count) listed"
    if ($mine2.Count -eq 1) {
        $foundPath = $mine2[0].path
        $dryFound = Invoke-Leanwin @('clean', '--found', $foundPath)
        Add-Check 'clean --found without --yes changes nothing' (($dryFound.code -eq 0) -and (Test-Path -LiteralPath $unknown)) "exit=$($dryFound.code)"
        $refuse = Invoke-Leanwin @('clean', '--found', 'C:\Windows\System32', '--yes')
        Add-Check 'a folder the search did not list is refused, even with --yes' (($refuse.code -eq 1) -and (Test-Path -LiteralPath 'C:\Windows\System32\kernel32.dll')) "exit=$($refuse.code)"
        $go = Invoke-Leanwin @('clean', '--found', $foundPath, '--yes', '--json')
        $goJson = $null
        try { $goJson = $go.text | ConvertFrom-Json } catch { }
        $moved = if ($goJson) { $goJson.report.rules[0] } else { $null }
        Add-Check 'clean --found --yes moves the files to the undo store, never deletes' (($go.code -eq 0) -and $moved -and ($moved.quarantined -eq 1) -and ($moved.deleted -eq 0) -and (-not (Test-Path -LiteralPath $unknown)) -and (Test-Path -LiteralPath $unknownSettings)) "exit=$($go.code)"
        $back = Invoke-Leanwin @('restore', $goJson.report.session, '--json')
        Add-Check 'restore brings the found folder back' (($back.code -eq 0) -and ([IO.File]::ReadAllText($unknown) -eq 'lwunknown:cache')) "exit=$($back.code)"
    }
    $final = (Invoke-Leanwin @('history', '--json')).text | ConvertFrom-Json
    $bad = @($final.sessions | Where-Object { $_.problem -or $_.unfinished -gt 0 })
    Add-Check 'every journal is complete and readable' (($final.sessions.Count -ge 3) -and ($bad.Count -eq 0)) "$($final.sessions.Count) sessions, $($bad.Count) incomplete"
    $doctor2 = Invoke-Leanwin @('doctor', '--json')
    Add-Check 'doctor: healthy after cleaning' ($doctor2.code -eq 0) "exit=$($doctor2.code)"

    # --- the test programs -------------------------------------------------------------------
    $programs = Get-ChildItem 'C:\lw\dist\tests' -Filter *.exe -ErrorAction SilentlyContinue | Sort-Object Name
    Add-Check 'test programs were shipped' ($programs.Count -gt 0) "$($programs.Count) programs"
    # (The walker-vs-file-table cross-check is not run here: this C: is a layered container image,
    # so the file table holds only the physical files. It runs on the VHDX from `cargo xtask fixtures`.)
    foreach ($program in $programs) {
        Write-Log "running $($program.Name)"
        $log = Join-Path $results "tests-$($program.BaseName).log"
        $started = Get-Date
        $p = Start-Process -FilePath $program.FullName -ArgumentList '--include-ignored' `
            -NoNewWindow -Wait -PassThru -RedirectStandardOutput $log -RedirectStandardError "$log.err"
        $summary = (Select-String -LiteralPath $log -Pattern '^test result:' | Select-Object -Last 1).Line
        $seconds = [int]((Get-Date) - $started).TotalSeconds
        Add-Check "tests: $($program.BaseName)" ($p.ExitCode -eq 0) "exit=$($p.ExitCode), ${seconds}s, $summary"
    }

    # --- M4: the analyzer reads the file table of this clean Windows ------------------------
    $mft = Invoke-Leanwin @('analyze', 'C:', '--method', 'mft', '--json', '--top', '3')
    $mftOk = $false; $detail = "exit=$($mft.code)"
    try {
        $a = ($mft.text | ConvertFrom-Json).analysis
        $counted = [double]$a.totals.alloc
        $reserved = [double]$a.volume.reserved
        $used = [double]$a.volume.used
        $gap = [math]::Abs($used - $counted - $reserved) / $used
        $mftOk = ($mft.code -eq 0) -and ($a.method -eq 'mft') -and ($gap -lt 0.01)
        $detail = "method=$($a.method), counted=$([int]($counted/1MB)) MiB, reserved=$([int]($reserved/1MB)) MiB, used=$([int]($used/1MB)) MiB, gap=$([math]::Round($gap*100,2))%, read in $($a.elapsed_ms) ms"
    } catch { $detail = "could not read the result: $($mft.text.Substring(0, [math]::Min(300, $mft.text.Length)))" }
    Add-Check 'analyze C: through the file table is within 1% of what Windows reports in use' $mftOk $detail
    $walk = Invoke-Leanwin @('analyze', 'C:\Windows', '--method', 'walker', '--json', '--top', '3')
    Add-Check 'analyze a folder with the walker works' ($walk.code -eq 0 -and $walk.text -match '"method": "walker"') "exit=$($walk.code)"

    # --- protection manifest, after ----------------------------------------------------------
    Write-Log 'hashing system files (after)'
    $hashesAfter = Get-HashManifest
    $listAfter = Get-ListManifest
    $changed = @($hashesBefore.Keys | Where-Object { $hashesAfter[$_] -ne $hashesBefore[$_] })
    Add-Check 'system DLLs, drivers and programs are byte-for-byte unchanged' ($changed.Count -eq 0) "$($changed.Count) changed or missing"
    $missing = @($listBefore.Keys | Where-Object { -not $listAfter.ContainsKey($_) })
    Add-Check 'no file is missing from Program Files or ProgramData\Microsoft' ($missing.Count -eq 0) "$($missing.Count) missing"
    $sentinelChanged = @($sentinels.Keys | Where-Object {
        (-not (Test-Path -LiteralPath $_)) -or ((Get-FileHash -LiteralPath $_ -Algorithm SHA256).Hash -ne $sentinels[$_])
    })
    Add-Check 'Documents and Desktop sentinel files are unchanged' ($sentinelChanged.Count -eq 0) "$($sentinelChanged.Count) changed"
    if ($changed.Count -gt 0) { Write-Log "CHANGED: $($changed | Select-Object -First 20)" }
    if ($missing.Count -gt 0) { Write-Log "MISSING: $($missing | Select-Object -First 20)" }

    }   # end of: if (-not $m5Only)

    # --- M5: the Windows system cleanups through the real administrator copy ------------------
    # After the protection checks on purpose: DISM legitimately changes system files.
    Write-Log 'M5 scenarios start'
    try { . 'C:\lw\dist\m5.ps1' }
    catch {
        Write-Log "M5 ERROR: $($_ | Out-String)"
        Add-Check 'm5: the scenarios ran without a script error' $false $_.Exception.Message
    }
    Write-Log 'M5 scenarios finished'
}
catch {
    Write-Log "ERROR: $($_ | Out-String)"
    Add-Check 'script ran without error' $false $_.Exception.Message
}
Write-Log "checks finished: $($checks.Count)"

$passed = -not ($checks | Where-Object { -not $_.ok })
$json = [pscustomobject]@{ schema = 1; passed = [bool]$passed; checks = $checks } | ConvertTo-Json -Depth 4
$md = @('# Sandbox e2e results', '', "Overall: $(if ($passed) { 'PASSED' } else { 'FAILED' })", '')
foreach ($c in $checks) { $md += "- $(if ($c.ok) { '[ok]  ' } else { '[FAIL]' }) $($c.name) $($c.detail)" }

$utf8 = New-Object System.Text.UTF8Encoding($false)
[IO.File]::WriteAllText("$results\results.json", $json, $utf8)
[IO.File]::WriteAllText("$results\results.md", ($md -join "`r`n"), $utf8)
[IO.File]::WriteAllText("$results\DONE", 'done', $utf8)

Start-Sleep -Seconds 3
shutdown.exe /s /t 2
