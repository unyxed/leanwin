# e2e.ps1: runs INSIDE Windows Sandbox (docs/TESTING.md §4). M0 skeleton: hello world.
# Writes results.json, results.md and finally a DONE marker to the writable shared folder,
# then shuts the sandbox down so the host never has to kill anything.

$ErrorActionPreference = 'Stop'
$results = 'C:\lw\results'

# First thing: prove the script started, and log every step, so a silent failure can be read
# from the host in target\sandbox-results\e2e.log.
function Write-Log([string]$msg) {
    Add-Content -LiteralPath "$results\e2e.log" -Value "$(Get-Date -Format o) $msg"
}
Write-Log "e2e.ps1 started as $env:USERNAME, PowerShell $($PSVersionTable.PSVersion)"
Write-Log "dist contents: $((Get-ChildItem C:\lw\dist -ErrorAction SilentlyContinue | % Name) -join ', ')"
$checks = New-Object System.Collections.Generic.List[object]

function Add-Check([string]$name, [bool]$ok, [string]$detail) {
    $checks.Add([pscustomobject]@{ name = $name; ok = $ok; detail = $detail })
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
