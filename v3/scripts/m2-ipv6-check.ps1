#Requires -RunAsAdministrator
<#
.SYNOPSIS
    A short test: does a name that has an IPv6 address fail while connected?

.DESCRIPTION
    Run it from an elevated PowerShell with the v1 app closed (same rules as m2-connect-test.ps1; build the two tools first, see there).
    It connects, asks the system for the A and AAAA records of one name, then fetches the
    name three ways: as the system chooses, forced to IPv4 and forced to IPv6. It always
    ends with a disconnect. The line cut for the owner lasts about one minute.
#>
param(
    [string]$PipeProbe = (Join-Path $PSScriptRoot '..\target\release\examples\pipeprobe.exe'),
    [string]$WfpCheck = (Join-Path $PSScriptRoot '..\target\release\examples\wfpcheck.exe'),
    [string]$Name = 'www.cloudflare.com',
    # on (the default) or off: the safety switch for the run. It is always put back to on.
    [ValidateSet('on', 'off')][string]$KillSwitch = 'on'
)
$ErrorActionPreference = 'Continue'
$PipeProbe = (Resolve-Path $PipeProbe).Path
$WfpCheck = (Resolve-Path $WfpCheck).Path

# One call of the probe (examples/pipeprobe.rs), in a job so that a hang cannot hold the test forever.
function Probe([string]$command, [int]$timeout = 150) {
    $job = Start-Job -ScriptBlock { param($exe, $c) & $exe @($c -split ' ') 2>&1 } -ArgumentList $PipeProbe, $command
    if (Wait-Job $job -Timeout $timeout) { $out = Receive-Job $job } else { Stop-Job $job; $out = @('PROBE TIMEOUT') }
    Remove-Job $job -Force
    $lines = @($out | ForEach-Object { "$_" })
    $lines | ForEach-Object { Write-Host "    $_" }
    return $lines
}

function Fetch([string]$label, [string[]]$extra) {
    $out = & curl.exe -sS -m 12 --ssl-no-revoke @extra -o NUL -w 'code=%{http_code} remote=%{remote_ip} connect=%{time_connect}s total=%{time_total}s' "https://$Name/cdn-cgi/trace" 2>&1
    Write-Host ("    {0,-22} {1}" -f $label, (($out | ForEach-Object { "$_" }) -join ' | '))
}

# Two public IPv6 addresses, no names, so DNS cannot be the reason. Two, because a network
# may not reach one of them even without a tunnel (seen with the first from a mobile line).
$Literals = @('2606:4700:4700::1111', '2400:3200::1')

# True when the address answers with any HTTP status.
function Reach([string]$ip) {
    $out = & curl.exe -sS -6 -k -m 8 -o NUL -w '%{http_code} after %{time_total}s' "https://[$ip]/" 2>&1
    $text = ($out | ForEach-Object { "$_" }) -join ' | '
    Write-Host ("    {0,-22} {1}" -f $ip, $text)
    return ($text -match '(^|\| )[1-5]\d\d after')
}

try {
    if (@(Get-Process CharonVPN -ErrorAction SilentlyContinue).Count -gt 0) {
        Write-Host 'The v1 app is running. Quit it first.' -ForegroundColor Yellow
        return
    }
    Write-Host '=== baseline: IPv6 without the tunnel'
    [void](Probe 'disconnect' 60)
    $base = @($Literals | Where-Object { Reach $_ })
    Write-Host "=== kill switch $KillSwitch"
    [void](Probe "killswitch $KillSwitch")
    Write-Host '=== connect'
    $c = Probe 'connect'
    $up = @($c | Where-Object { $_ -match '^STATUS phase=Up ' }).Count -gt 0
    if (-not $up) { Write-Host 'did not reach Up' -ForegroundColor Red; return }
    Start-Sleep -Seconds 5

    Write-Host "=== records of $Name"
    foreach ($t in 'A', 'AAAA') {
        $r = Resolve-DnsName $Name -Type $t -DnsOnly -ErrorAction SilentlyContinue | Where-Object { $_.Type -eq $t }
        Write-Host ("    {0,-5} {1}" -f $t, $(if ($r) { ($r.IPAddress -join ', ') } else { '(none)' }))
    }

    Write-Host '=== three fetches'
    Fetch 'system choice' @()
    Fetch 'forced IPv4 (-4)' @('-4')
    Fetch 'forced IPv6 (-6)' @('-6')
    Fetch 'system choice again' @()
    # The leak probe: the same addresses as before the connect. They must NOT answer now.
    # If none answered without the tunnel either, the silence proves nothing.
    Write-Host '=== IPv6 while connected'
    $leak = @($Literals | Where-Object { Reach $_ })
    if ($leak.Count -gt 0) {
        Write-Host "    FAIL  IPv6 LEAK: answered while connected: $($leak -join ', ')" -ForegroundColor Red
    } elseif ($base.Count -gt 0) {
        Write-Host "    PASS  no leak: $($base -join ', ') answered without the tunnel, nothing while connected" -ForegroundColor Green
    } else {
        Write-Host '    NOT PROVEN  no address answered without the tunnel either' -ForegroundColor Yellow
    }
    Write-Host '    verbose, system choice:'
    & curl.exe -sS -v -m 12 --ssl-no-revoke -o NUL "https://$Name/cdn-cgi/trace" 2>&1 |
        ForEach-Object { "$_" } | Where-Object { $_ -match 'Trying|Connected to|reset|error|SSL|refused|unreachable|denied' } |
        ForEach-Object { Write-Host "      $_" }
}
finally {
    Write-Host '=== disconnect (always)'
    [void](Probe 'disconnect' 60)
    [void](Probe 'killswitch on' 60)
    $left = & $WfpCheck list 2>&1 | Select-Object -First 1
    Write-Host "    $left"
    Write-Host 'You can start the v1 app again.' -ForegroundColor Cyan
}
