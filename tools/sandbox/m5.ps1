# m5.ps1: the Windows system cleanups, driven through the real `leanwin.exe elevated`.
# Dot-sourced by e2e.ps1 INSIDE Windows Sandbox, inside its try block, after the protection checks
# (DISM legitimately changes system files). It uses Add-Check / Write-Log / $results from e2e.ps1.
#
# What this proves: the administrator copy (hand-off checks, plan, typed confirmation, restore
# point, the real tools, journal in the user's folder, COM set up first). The hand-off files are
# written HERE, by script, so it does NOT prove the normal-side builder (`system_launch`), the
# consent prompt, or the new-console start when already administrator. Those stay on the owner's
# acceptance checklist.
#
# Rules for this file:
# - Write files only with [IO.File]::WriteAllText + UTF-8 without BOM (PowerShell 5.1's Set-Content
#   adds a BOM or UTF-16, which makes the hand-off "malformed" and the settings "damaged").
# - If Windows' own tools cannot make a restore point here, every restore-point-dependent check is
#   marked SKIPPED (never [ok] by pretending). A failure of OUR code when Windows' tools work is a
#   FAIL.

$m5 = "$results\m5"
New-Item -ItemType Directory -Force -Path $m5 | Out-Null
$lw = 'C:\lw\dist\leanwin.exe'
$utf8 = New-Object System.Text.UTF8Encoding($false)
$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$journalDir = "$env:LOCALAPPDATA\LeanWin\journal"
$configPath = "$env:APPDATA\LeanWin\config.toml"
$script:handoffCounter = 0
$ourPointName = 'LeanWin: before a system cleanup'

function Save-M5([string]$name, [string]$text) { [IO.File]::WriteAllText("$m5\$name.txt", $text, $utf8) }
function Add-Skip([string]$name, [string]$why) { Add-Check "SKIPPED (not proven here): $name" $true $why }

function Invoke-Native([scriptblock]$cmd) {
    $old = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
    $text = (& $cmd 2>&1 | Out-String); $code = $LASTEXITCODE
    $ErrorActionPreference = $old
    return [pscustomobject]@{ code = $code; text = $text }
}

function New-Handoff([object[]]$ops, [int]$createdOffsetSeconds = 0) {
    $script:handoffCounter++
    $created = [DateTime]::UtcNow.AddSeconds($createdOffsetSeconds).ToFileTimeUtc()
    $o = [ordered]@{
        version = 1
        created = $created
        target  = [ordered]@{
            sid     = $sid
            profile = $env:USERPROFILE
            folders = [ordered]@{ Profile = $env:USERPROFILE; LocalAppData = $env:LOCALAPPDATA; RoamingAppData = $env:APPDATA }
        }
        ops     = $ops
    }
    $dir = "$env:LOCALAPPDATA\LeanWin\handoff"
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    $path = Join-Path $dir ("handoff-m5-{0}-{1}.json" -f $PID, $script:handoffCounter)
    [IO.File]::WriteAllText($path, (ConvertTo-Json -InputObject $o -Depth 6 -Compress), $utf8)
    return $path
}

# Runs the administrator copy with typed answers on standard input (the confirmation, then Enter).
function Invoke-Elevated([string]$file, [string[]]$typed) {
    $old = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
    $text = ($typed | & $lw elevated $file 2>&1 | Out-String); $code = $LASTEXITCODE
    $ErrorActionPreference = $old
    return [pscustomobject]@{ code = $code; text = $text }
}

function Get-JournalNames { @(Get-ChildItem -LiteralPath $journalDir -Filter *.jsonl -ErrorAction SilentlyContinue | ForEach-Object Name) }
function Get-NewJournal([string[]]$before) {
    $new = @(Get-JournalNames | Where-Object { $before -notcontains $_ })
    if ($new.Count -eq 0) { return $null }
    return Join-Path $journalDir $new[0]
}
function Read-Journal([string]$path) {
    if (-not $path) { return @() }
    @(Get-Content -LiteralPath $path -Encoding UTF8 | Where-Object { $_.Trim() } | ForEach-Object { $_ | ConvertFrom-Json })
}
# "restore_point" or "dism.exe" etc. for each intent, in order.
function Get-IntentNames($records) {
    @($records | Where-Object { $_.t -eq 'intent' } | ForEach-Object {
        if ($_.d.action -eq 'run_tool') { $_.d.tool } else { $_.d.action }
    })
}
function Get-ResultStatuses($records) { @($records | Where-Object { $_.t -eq 'result' } | ForEach-Object { "$($_.status):$($_.code)" }) }

function Get-RestorePoints { try { @(Get-ComputerRestorePoint -ErrorAction Stop) } catch { @() } }
function Get-ShadowCount { ([regex]::Matches((Invoke-Native { vssadmin list shadows }).text, 'Shadow Copy ID')).Count }
function Add-Baseline([string]$name) {
    try {
        Checkpoint-Computer -Description $name -RestorePointType 'MODIFY_SETTINGS' -ErrorAction Stop
        return $true
    } catch { Write-Log "Checkpoint-Computer failed: $($_.Exception.Message)"; return $false }
}

$opClean = [ordered]@{ op = 'clean_component_store' }
$opReset = [ordered]@{ op = 'reset_base_component_store' }
$opDelete = [ordered]@{ op = 'delete_oldest_restore_point'; drive = 'C' }

# --- 0. the user's settings: three cleanups switched on, the way the Settings screen writes them ---
New-Item -ItemType Directory -Force -Path (Split-Path -LiteralPath $configPath) | Out-Null
$config = @'
version = 1

[rules."system.component-store"]
mode = "ask"
accept_unverified = true

[rules."system.component-store-resetbase"]
mode = "ask"
accept_unverified = true

[rules."system.restore-points"]
mode = "ask"
accept_unverified = true
'@
[IO.File]::WriteAllText($configPath, $config, $utf8)
$doc = Invoke-Native { & $lw doctor --json }
Add-Check 'm5: doctor accepts the settings with the opt-ins' ($doc.code -eq 0) "exit=$($doc.code)"

# --- 1. what Windows' OWN tools can do here (raw answers saved) ----------------------------------
Save-M5 'probe-srfreq' (Invoke-Native { reg add 'HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\SystemRestore' /v SystemRestorePointCreationFrequency /t REG_DWORD /d 0 /f }).text
$enableErr = ''
try { Enable-ComputerRestore -Drive 'C:\' -ErrorAction Stop } catch { $enableErr = $_.Exception.Message }
Save-M5 'probe-enable-restore' "error=[$enableErr]"
$baselineOk = Add-Baseline 'lw-e2e-baseline'
$points0 = Get-RestorePoints
Save-M5 'probe-restore-points' (($points0 | Format-List | Out-String))
Save-M5 'probe-shadows-1' (Invoke-Native { vssadmin list shadows }).text
$canMakePoints = $baselineOk -and (@($points0 | Where-Object { $_.Description -eq 'lw-e2e-baseline' }).Count -ge 1)
Add-Check 'm5: probe finished (Windows own restore point tool tried)' $true "windows can make a restore point here: $canMakePoints; $enableErr"

# --- 2. the read-only report as administrator ---------------------------------------------------
$sys = Invoke-Native { & $lw system --json }
Save-M5 'leanwin-system-json' $sys.text
$sysJson = $null
try { $sysJson = $sys.text | ConvertFrom-Json } catch { }
Add-Check 'm5: leanwin system --json works as administrator' (($sys.code -eq 0) -and $sysJson) "exit=$($sys.code)"

# --- 3. typed anything but yes: nothing runs ----------------------------------------------------
$j0 = Get-JournalNames
$file = New-Handoff @($opClean)
$r = Invoke-Elevated $file @('no', '')
Save-M5 'elevated-declined' $r.text
$newJ = Get-NewJournal $j0
Add-Check 'm5: typing no runs nothing (exit 2, file used up, no journal)' (($r.code -eq 2) -and (-not (Test-Path -LiteralPath $file)) -and (-not $newJ) -and ($r.text -match 'Nothing was changed')) "exit=$($r.code)"

# --- 4. the user's settings do not switch the cleanup on: refused, nothing starts ---------------
Move-Item -LiteralPath $configPath -Destination "$configPath.off" -Force
$file = New-Handoff @($opClean)
$r = Invoke-Elevated $file @('yes', '')
Save-M5 'elevated-rule-off' $r.text
Move-Item -LiteralPath "$configPath.off" -Destination $configPath -Force
Add-Check 'm5: a cleanup that is not switched on is refused before any question' (($r.code -eq 1) -and ($r.text -match 'not switched on') -and (-not (Get-NewJournal $j0))) "exit=$($r.code)"

# --- 5. a stale hand-off is refused --------------------------------------------------------------
$file = New-Handoff @($opClean) -900
$r = Invoke-Elevated $file @('yes', '')
Save-M5 'elevated-stale' $r.text
Add-Check 'm5: a hand-off older than ten minutes is refused and used up' (($r.code -eq 1) -and ($r.text -match 'too old') -and (-not (Test-Path -LiteralPath $file))) "exit=$($r.code)"

# --- 6. a hand-off for a folder outside the profile is refused ----------------------------------
$file = New-Handoff @($opClean)
$bad = (Get-Content -LiteralPath $file -Raw -Encoding UTF8).Replace(($env:APPDATA -replace '\\', '\\'), 'D:\\Roaming')
[IO.File]::WriteAllText($file, $bad, $utf8)
$r = Invoke-Elevated $file @('yes', '')
Save-M5 'elevated-outside-profile' $r.text
Add-Check 'm5: a folder outside the profile is refused' (($r.code -eq 1) -and ($r.text -match 'outside')) "exit=$($r.code)"

if (-not $canMakePoints) {
    # Windows' own tool cannot make a restore point in this sandbox, so every cleanup but a
    # deletion stops at the restore point step BY DESIGN. Prove exactly that, and skip the rest.
    $j0 = Get-JournalNames
    $file = New-Handoff @($opClean)
    $r = Invoke-Elevated $file @('yes', '')
    Save-M5 'elevated-clean-no-restore' $r.text
    $recs = Read-Journal (Get-NewJournal $j0)
    Add-Check 'm5: when no restore point can be made, nothing after it runs' (($r.code -eq 1) -and ($r.text -match 'could not be made') -and ((Get-IntentNames $recs) -notcontains 'dism.exe')) "exit=$($r.code); intents=$((Get-IntentNames $recs) -join ',')"
    Add-Skip 'component store cleanup through leanwin' 'Windows Sandbox cannot make a restore point'
    Add-Skip 'restore point deletion through leanwin' 'Windows Sandbox cannot make restore points to delete'
    Add-Skip 'mixed plan order' 'Windows Sandbox cannot make a restore point'
    Add-Skip 'reset-base cleanup through leanwin' 'Windows Sandbox cannot make a restore point'
}
else {
    # --- 7. component store cleanup: restore point first, then the real tool -------------------
    Save-M5 'dism-analyze-before' (Invoke-Native { dism /Online /English /Cleanup-Image /AnalyzeComponentStore }).text
    $j0 = Get-JournalNames
    $file = New-Handoff @($opClean)
    $r = Invoke-Elevated $file @('yes', '')
    Save-M5 'elevated-clean' $r.text
    $jp = Get-NewJournal $j0
    $recs = Read-Journal $jp
    if ($jp) { Copy-Item -LiteralPath $jp -Destination "$m5\journal-clean.jsonl" }
    $names = Get-IntentNames $recs
    $stat = Get-ResultStatuses $recs
    $ours = @(Get-RestorePoints | Where-Object { $_.Description -eq $ourPointName })
    Add-Check 'm5: component store cleanup ran after a restore point (exit 0, journal: restore_point then dism)' (($r.code -eq 0) -and ($names.Count -eq 2) -and ($names[0] -eq 'restore_point') -and ($names[1] -eq 'dism.exe')) "exit=$($r.code); intents=$($names -join ','); results=$($stat -join ',')"
    Add-Check 'm5: the restore point LeanWin made is in Windows list' ($ours.Count -ge 1) "found $($ours.Count) named '$ourPointName'"
    Add-Check 'm5: the journal is in the user folder and both steps are ok' ($jp -and (($stat | Where-Object { $_ -notlike 'ok:*' }).Count -eq 0)) "$($stat -join ',')"
    Save-M5 'dism-analyze-after' (Invoke-Native { dism /Online /English /Cleanup-Image /AnalyzeComponentStore }).text

    # --- 8. deleting the oldest restore point: no new one is made, the newest stays --------------
    if (@(Get-RestorePoints).Count -lt 2) { [void](Add-Baseline 'lw-e2e-second') }
    $pts = @(Get-RestorePoints)
    Save-M5 'restore-points-before-delete' (($pts | Format-List | Out-String))
    Save-M5 'probe-shadows-2' (Invoke-Native { vssadmin list shadows }).text
    if ($pts.Count -ge 2) {
        $newestBefore = ($pts | Sort-Object SequenceNumber | Select-Object -Last 1).SequenceNumber
        $countBefore = $pts.Count
        $j0 = Get-JournalNames
        $file = New-Handoff @($opDelete)
        $r = Invoke-Elevated $file @('yes', '')
        Save-M5 'elevated-delete' $r.text
        $recs = Read-Journal (Get-NewJournal $j0)
        $after = @(Get-RestorePoints)
        $newestAfter = ($after | Sort-Object SequenceNumber | Select-Object -Last 1).SequenceNumber
        $names = Get-IntentNames $recs
        Add-Check 'm5: deleting the oldest restore point removes exactly one and keeps the newest' (($r.code -eq 0) -and ($after.Count -eq ($countBefore - 1)) -and ($newestAfter -eq $newestBefore)) "exit=$($r.code); before=$countBefore after=$($after.Count); newest $newestBefore -> $newestAfter"
        Add-Check 'm5: a deletion-only plan makes no new restore point' (($names -notcontains 'restore_point') -and ($names -contains 'vssadmin.exe')) "intents=$($names -join ',')"
    } else {
        Add-Skip 'restore point deletion through leanwin' 'fewer than two restore points could be made here'
    }

    # --- 9. mixed plan, written in the wrong order: deletion, restore point, cleanup -------------
    if (@(Get-RestorePoints).Count -lt 2) { [void](Add-Baseline 'lw-e2e-third') }
    if (@(Get-RestorePoints).Count -ge 2) {
        $j0 = Get-JournalNames
        $file = New-Handoff @($opClean, $opDelete)
        $r = Invoke-Elevated $file @('yes', '')
        Save-M5 'elevated-mixed' $r.text
        $jp = Get-NewJournal $j0
        $recs = Read-Journal $jp
        if ($jp) { Copy-Item -LiteralPath $jp -Destination "$m5\journal-mixed.jsonl" }
        $names = Get-IntentNames $recs
        Add-Check 'm5: a mixed plan runs deletion first, then the restore point, then the cleanup' (($names.Count -eq 3) -and ($names[0] -eq 'vssadmin.exe') -and ($names[1] -eq 'restore_point') -and ($names[2] -eq 'dism.exe')) "exit=$($r.code); intents=$($names -join ',')"
    } else {
        Add-Skip 'mixed plan order' 'fewer than two restore points could be made here'
    }

    # --- 10. make the updates permanent (cannot be undone: last on purpose) ----------------------
    $j0 = Get-JournalNames
    $file = New-Handoff @($opReset)
    $r = Invoke-Elevated $file @('yes', '')
    Save-M5 'elevated-resetbase' $r.text
    $jp = Get-NewJournal $j0
    $recs = Read-Journal $jp
    if ($jp) { Copy-Item -LiteralPath $jp -Destination "$m5\journal-resetbase.jsonl" }
    $names = Get-IntentNames $recs
    $stat = Get-ResultStatuses $recs
    $tool = @($recs | Where-Object { $_.t -eq 'intent' -and $_.d.tool -eq 'dism.exe' })
    $hasResetArg = ($tool.Count -eq 1) -and (@($tool[0].d.args) -contains '/ResetBase')
    # The exit code is a finding, not an assertion: record it. What must hold is that the run was
    # journaled and classified (ok, or failed with the code), and nothing crashed.
    Add-Check 'm5: reset-base ran through the tool, was journaled with its /ResetBase argument and classified' ($hasResetArg -and (($stat | Where-Object { $_ -like 'ok:*' -or $_ -like 'failed:*' }).Count -ge 1)) "exit=$($r.code); intents=$($names -join ','); results=$($stat -join ',')"
    Write-Log "reset-base exit=$($r.code) results=$($stat -join ',')"
}

# --- 11. the record: History counts it, every journal is complete, doctor is healthy -------------
$hist = Invoke-Native { & $lw history --json }
Save-M5 'history' $hist.text
$hj = $null
try { $hj = $hist.text | ConvertFrom-Json } catch { }
if ($hj) {
    $withTools = @($hj.sessions | Where-Object { $_.windows_changes -gt 0 })
    $withPoints = @($hj.sessions | Where-Object { $_.restore_points -gt 0 })
    $incomplete = @($hj.sessions | Where-Object { $_.problem -or $_.unfinished -gt 0 })
    if ($canMakePoints) {
        Add-Check 'm5: History counts the Windows cleanups and restore points' (($withTools.Count -ge 1) -and ($withPoints.Count -ge 1)) "sessions with cleanups=$($withTools.Count), with restore points=$($withPoints.Count)"
    }
    Add-Check 'm5: every journal is complete and readable' ($incomplete.Count -eq 0) "$($incomplete.Count) incomplete of $(@($hj.sessions).Count)"
} else {
    Add-Check 'm5: history --json is readable' $false "exit=$($hist.code)"
}
$doc2 = Invoke-Native { & $lw doctor --json }
Add-Check 'm5: doctor is healthy afterwards' ($doc2.code -eq 0) "exit=$($doc2.code)"
