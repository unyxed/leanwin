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

    # --- the test programs -------------------------------------------------------------------
    $programs = Get-ChildItem 'C:\lw\dist\tests' -Filter *.exe -ErrorAction SilentlyContinue | Sort-Object Name
    Add-Check 'test programs were shipped' ($programs.Count -gt 0) "$($programs.Count) programs"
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
