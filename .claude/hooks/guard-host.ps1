# guard-host.ps1: Claude Code PreToolUse hook.
#
# Blocks shell commands that could clean or change the OWNER'S REAL PC while LeanWin is being
# developed (docs/SAFETY.md S16, CLAUDE.md "Hard rules"). It's a guardrail against mistakes,
# not a security boundary. LeanWin's own confined mode is the primary protection.
#
# Contract (Claude Code hooks): JSON on stdin with tool_name and tool_input.command.
# Exit 0 = allow. Exit 2 = block, and stderr is shown to Claude.
# Any internal error also blocks (fail closed), with an explanation.
#
# Patterns live in guard-host.rules.json. Test cases live in guard-host.cases.json and are run by
# `cargo xtask check` (see ROADMAP M0). Compatible with Windows PowerShell 5.1 and PowerShell 7.

$ErrorActionPreference = 'Stop'

function Block([string]$reason, [string]$segment) {
    [Console]::Error.WriteLine("BLOCKED by .claude/hooks/guard-host.ps1: $reason")
    [Console]::Error.WriteLine("  command segment: $segment")
    [Console]::Error.WriteLine("  If you believe this is safe and necessary, explain it to the owner instead of working around the hook.")
    exit 2
}

function Test-Command([string]$command, $rules) {
    $opt = [System.Text.RegularExpressions.RegexOptions]::IgnoreCase
    $segments = [regex]::Split($command, '\s*(?:&&|\|\||;|\||&(?!>)|\r?\n)\s*')
    foreach ($seg in $segments) {
        if ([string]::IsNullOrWhiteSpace($seg)) { continue }

        $exempt = $false
        foreach ($p in $rules.exempt) { if ([regex]::IsMatch($seg, $p, $opt)) { $exempt = $true; break } }
        if ($exempt) { continue }

        foreach ($r in $rules.rules) {
            if (-not [regex]::IsMatch($seg, $r.when, $opt)) { continue }
            if (-not [regex]::IsMatch($seg, $r.block, $opt)) { continue }
            if ($r.unless -and [regex]::IsMatch($seg, $r.unless, $opt)) { continue }
            return @{ Blocked = $true; Reason = "[$($r.id)] $($r.reason)"; Segment = $seg }
        }

        if ([regex]::IsMatch($seg, $rules.delete_verbs, $opt)) {
            $tokens = [regex]::Split($seg, '[\s''"(),]+') | Where-Object { $_ -ne '' }
            foreach ($t in $tokens) {
                $t2 = $t -replace '^-[A-Za-z]+:', ''   # -Path:C:\x  ->  C:\x
                if ([regex]::IsMatch($t2, $rules.traversal_token, $opt)) {
                    return @{ Blocked = $true; Reason = "[delete-traversal] $($rules.delete_reason)"; Segment = $seg }
                }
                if ([regex]::IsMatch($t2, $rules.sensitive_path_token, $opt) -and
                    -not [regex]::IsMatch($t2, $rules.allowed_path_token, $opt)) {
                    return @{ Blocked = $true; Reason = "[delete-outside-repo] $($rules.delete_reason)"; Segment = $seg }
                }
            }
        }
    }
    return @{ Blocked = $false }
}

try {
    $rulesPath = Join-Path $PSScriptRoot 'guard-host.rules.json'
    $rules = Get-Content -Raw -LiteralPath $rulesPath | ConvertFrom-Json

    # Self-test mode: powershell -File guard-host.ps1 -SelfTest  (used by cargo xtask check)
    if ($args -contains '-SelfTest') {
        $cases = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'guard-host.cases.json') | ConvertFrom-Json
        $fail = 0
        foreach ($c in $cases.cases) {
            $res = Test-Command $c.command $rules
            $expected = ($c.expect -eq 'block')
            if ($res.Blocked -ne $expected) { $fail++; Write-Output "FAIL expect=$($c.expect): $($c.command)" }
        }
        Write-Output "guard-host self-test: $($cases.cases.Count - $fail)/$($cases.cases.Count) passed"
        if ($fail -gt 0) { exit 1 } else { exit 0 }
    }

    $raw = [Console]::In.ReadToEnd()
    if ([string]::IsNullOrWhiteSpace($raw)) { exit 0 }
    $payload = $raw | ConvertFrom-Json
    $command = $payload.tool_input.command
    if ([string]::IsNullOrWhiteSpace($command)) { exit 0 }

    $res = Test-Command $command $rules
    if ($res.Blocked) { Block $res.Reason $res.Segment }
    exit 0
}
catch {
    [Console]::Error.WriteLine("BLOCKED: guard-host.ps1 failed internally, so the command was blocked to be safe: $($_.Exception.Message)")
    exit 2
}
