<#
.SYNOPSIS
    Does a DNS query to a resolver on the home network leave the PC outside the tunnel
    while connected?

.DESCRIPTION
    Run it from an ADMINISTRATOR PowerShell with the v1 app closed (Disconnect, then Quit).
    The kill switch lets the home network through (allow local network is on by default),
    so a resolver at 192.168.x.x or 10.x.x.x is reachable by the filters of the Gate. The
    decision of Charon is that DNS must still not leave the tunnel: Xray adds its own
    leak filters (autoSystemWfpBlockLeak: dns, misconfigtun) for that. This is the test.

      1  find a resolver on the home network: the default gateway of the physical adapter,
         unless -Resolver names another. It must answer a direct query before the connect,
         or the test stops (no private resolver here, nothing to prove)
      2  connect through the service and wait for Up
      3  query that resolver directly (UDP and TCP, unique names): both must get no answer
      4  the system resolver must still work (it goes through the tunnel)
      5  always: disconnect, check that no filter is left

    The run cuts the line of v1 for about two minutes. The log goes to the test folder.
#>
param(
    [string]$App = (Join-Path $PSScriptRoot '..\app'),
    [string]$Flutter = 'C:\flutter\bin\flutter.bat',
    [string]$Stage = ([IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..\charon-essential\charon-m2-test'))),
    # A resolver at a private address. Empty: the default gateway of the physical adapter.
    [string]$Resolver = ''
)
#Requires -RunAsAdministrator
$ErrorActionPreference = 'Continue'
$App = (Resolve-Path $App).Path
$WfpCheck = Join-Path $Stage 'charon-wfpcheck.exe'
$LogDir = Join-Path $Stage 'logs'
New-Item -ItemType Directory -Force -Path $LogDir | Out-Null
Start-Transcript -Path (Join-Path $LogDir ("dns-lan-{0}.log" -f (Get-Date -Format 'yyyyMMdd-HHmmss'))) -Force | Out-Null

$results = New-Object System.Collections.Generic.List[string]
function Check([string]$name, [bool]$ok, [string]$detail = '') {
    $l = '{0}  {1}{2}' -f ($(if ($ok) { 'PASS' } else { 'FAIL' })), $name, $(if ($detail) { "  ($detail)" } else { '' })
    Write-Host $l -ForegroundColor $(if ($ok) { 'Green' } else { 'Red' })
    $results.Add($l)
}
function Step([string]$t) { Write-Host ''; Write-Host "=== $t" -ForegroundColor Cyan }
function Info([string]$text) { Write-Host "    $text" }

function Probe([string]$command, [int]$timeout = 150) {
    $job = Start-Job -ScriptBlock {
        param($app, $flutter, $c)
        $env:CHARON_PROBE = $c
        Set-Location $app
        & $flutter test test/m2_probe_test.dart 2>&1
    } -ArgumentList $App, $Flutter, $command
    if (Wait-Job $job -Timeout $timeout) { $out = Receive-Job $job } else { Stop-Job $job; $out = @('Shell: PROBE TIMEOUT') }
    Remove-Job $job -Force
    $lines = @($out | ForEach-Object { "$_" } | Where-Object { $_ -match '^Shell:' } | ForEach-Object { $_ -replace '^Shell:\s?', '' })
    $lines | ForEach-Object { Info $_ }
    return $lines
}
function FilterCount {
    if (-not (Test-Path $WfpCheck)) { return -1 }
    $out = "$(& $WfpCheck list 2>&1 | Select-Object -First 1)"
    if ($out -match 'filters installed:\s*(\d+)') { return [int]$Matches[1] }
    return -1
}
function LastStatus($lines) { return ($lines | Where-Object { $_ -match 'phase=' } | Select-Object -Last 1) }
function Field($status, $name) { if ($status -match "$name=(\S+)") { return $Matches[1] } return '' }

# One direct query to $server with a name nobody asked before (so no cache can answer).
# Returns $true when an answer came back.
function Ask([string]$server, [bool]$tcp) {
    $name = 'leak-{0}.example.com' -f ([guid]::NewGuid().ToString('N').Substring(0, 10))
    $a = @{ Name = $name; Type = 'A'; DnsOnly = $true; Server = $server; ErrorAction = 'SilentlyContinue'; QuickTimeout = $true }
    if ($tcp) { $a.TcpOnly = $true }
    $t0 = Get-Date
    $r = Resolve-DnsName @a
    $ms = [int]((Get-Date) - $t0).TotalMilliseconds
    Info ("{0} to {1}: {2} after {3} ms" -f $(if ($tcp) { 'TCP' } else { 'UDP' }), $server, $(if ($r) { 'ANSWER' } else { 'no answer' }), $ms)
    return [bool]$r
}

# One raw TCP connect. 'open', 'error' (refused at once: a local filter or a RST) or 'timeout' (the SYN got no reply).
function TcpState([string]$server, [int]$port, [int]$wait = 3000) {
    $c = New-Object Net.Sockets.TcpClient
    $t0 = Get-Date
    try {
        $r = $c.BeginConnect($server, $port, $null, $null)
        if ($r.AsyncWaitHandle.WaitOne($wait)) { try { $c.EndConnect($r); $s = 'open' } catch { $s = 'error' } } else { $s = 'timeout' }
    }
    catch { $s = 'error' }
    finally { $c.Close() }
    Info ("raw TCP {0}:{1} {2} after {3} ms" -f $server, $port, $s, [int]((Get-Date) - $t0).TotalMilliseconds)
    return $s
}

try {
    Step '1  a resolver on the home network'
    if (@(Get-Process CharonVPN -ErrorAction SilentlyContinue).Count -gt 0) {
        Write-Host 'The v1 app is running. Disconnect, Quit (not End Task), run again.' -ForegroundColor Yellow
        Check 'v1 is closed' $false
        return
    }
    if (-not $Resolver) {
        $gw = Get-NetRoute -DestinationPrefix '0.0.0.0/0' -ErrorAction SilentlyContinue |
            Where-Object { $_.NextHop -ne '0.0.0.0' -and (Get-NetAdapter -InterfaceIndex $_.ifIndex -Physical -ErrorAction SilentlyContinue) } |
            Sort-Object RouteMetric | Select-Object -First 1
        if ($gw) { $Resolver = $gw.NextHop }
    }
    if (-not $Resolver) { throw 'No default gateway on a physical adapter and no -Resolver given.' }
    Info "resolver under test: $Resolver"
    $ip = [Net.IPAddress]::Parse($Resolver).GetAddressBytes()
    $private = ($ip[0] -eq 10) -or ($ip[0] -eq 192 -and $ip[1] -eq 168) -or ($ip[0] -eq 172 -and $ip[1] -ge 16 -and $ip[1] -le 31) -or ($ip[0] -eq 169 -and $ip[1] -eq 254)
    Check 'the resolver is on a private address (the Gate lets it through)' $private $Resolver
    if (-not $private) { throw 'The resolver is not private, so the LAN permit is not what is tested. Pass -Resolver with a private address.' }
    Check 'no Charon filter before the test' ((FilterCount) -eq 0)
    $before = Ask $Resolver $false
    Check 'the resolver answers a direct query before the connect' $before
    if (-not $before) { throw 'The resolver does not answer here, so a silent answer later would prove nothing.' }
    # Many routers do not speak DNS over TCP. Without an answer here, the TCP check later proves nothing.
    $beforeTcp = Ask $Resolver $true
    Info "the resolver answers over TCP before the connect: $beforeTcp"
    # A router that does not speak DNS over TCP gives no answer either way. So also record how TCP 53 fails
    # (a dropped SYN times out, a local filter fails at once) and find a control port on the same host that is open.
    $base53 = TcpState $Resolver 53
    $ctlPort = foreach ($p in 23, 22, 80, 443, 8080) { if ((TcpState $Resolver $p 1500) -eq 'open') { $p; break } }

    Step '2  connect'
    $c = Probe 'connect' 120
    $st = LastStatus $c
    $up = $st -and (Field $st 'phase') -eq 'PHASE_UP'
    Check 'connected: the phase reached Up' $up $st
    if (-not $up) { throw 'did not reach Up' }
    Start-Sleep -Seconds 4
    Check 'the filters of the kill switch are in (Armed)' ((FilterCount) -gt 0) "$(FilterCount) filters"

    Step '3  direct queries to the resolver of the home network'
    $udp = Ask $Resolver $false
    $tcp = Ask $Resolver $true
    Check 'UDP 53 to the home resolver gets no answer while connected' (-not $udp)
    if ($beforeTcp) { Check 'TCP 53 to the home resolver gets no answer while connected' (-not $tcp) }
    else {
        # Proof without a TCP answer: 53 timed out before (SYN dropped by the router), now fails at once (a local
        # filter), while the control port on the same host still connects (the LAN permit works, only 53 is shut).
        $a53 = TcpState $Resolver 53
        $aCtl = if ($ctlPort) { TcpState $Resolver $ctlPort } else { 'none' }
        Check 'TCP 53 to the home resolver is shut by a local filter, a control port on the same host still connects' (($base53 -eq 'timeout') -and ($a53 -eq 'error') -and ($aCtl -eq 'open')) "before $base53, now $a53, control port $ctlPort $aCtl"
    }

    Step '4  the system resolver still works'
    $t0 = Get-Date
    $okName = Resolve-DnsName example.com -Type A -DnsOnly -ErrorAction SilentlyContinue
    Check 'a normal lookup works while connected (it goes through the tunnel)' ($null -ne $okName) "$([int]((Get-Date) - $t0).TotalMilliseconds) ms"
    $res = (Get-DnsClientServerAddress -InterfaceAlias 'charon0' -AddressFamily IPv4 -ErrorAction SilentlyContinue).ServerAddresses
    Info "DNS servers of charon0: $($res -join ', ')"
}
catch {
    Write-Host "STOPPED: $_" -ForegroundColor Red
    $results.Add("STOPPED  $_")
}
finally {
    Step '5  disconnect (always)'
    [void](Probe 'disconnect' 60)
    Start-Sleep -Seconds 2
    if ((FilterCount) -gt 0) {
        Write-Host '    filters are still in: releasing them' -ForegroundColor Yellow
        & $WfpCheck release 2>&1 | ForEach-Object { Info "$_" }
    }
    Check 'no Charon filter is left' ((FilterCount) -eq 0)
    Check 'the tunnel adapter is gone' ($null -eq (Get-NetAdapter -Name 'charon0' -ErrorAction SilentlyContinue))

    Step 'SUMMARY'
    $results | ForEach-Object { Write-Host $_ }
    $fails = @($results | Where-Object { $_ -notmatch '^PASS' }).Count
    Write-Host ''
    Write-Host ("{0} checks, {1} not passed." -f $results.Count, $fails) -ForegroundColor $(if ($fails -eq 0) { 'Green' } else { 'Red' })
    Write-Host 'DONE. You can start the v1 app again.' -ForegroundColor Cyan
    Stop-Transcript | Out-Null
}
