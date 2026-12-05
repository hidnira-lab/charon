<#
.SYNOPSIS
    Does the connect still work when another program holds port 10808, and does the
    service's Xray take a free port of its own?

.DESCRIPTION
    Run it from an ADMINISTRATOR PowerShell with the v1 app closed (Disconnect, then Quit).
    The verification goes through a local SOCKS inbound of Xray. That port used to be fixed
    (10808), so any other proxy on the PC (the v1 app keeps one there) made Xray fail to
    bind and the connect fail. Now the service asks the OS for a free port at every start.

      0  optional: install the installer that was just built (-Install), so the service
         under test is the new build
      1  this script itself listens on 127.0.0.1:10808 (the other program)
      2  connect through the service and wait for Up
      3  the service's Xray listens on loopback, and none of its ports is 10808
      4  always: disconnect, free 10808, check that no filter is left

    The run cuts the line of v1 for about two minutes. The log goes to the test folder.
#>
param(
    [string]$App = (Join-Path $PSScriptRoot '..\app'),
    [string]$Flutter = 'C:\flutter\bin\flutter.bat',
    [string]$Installer = (Join-Path $PSScriptRoot '..\dist\Charon-Setup-0.1.0.exe'),
    [string]$Stage = ([IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..\charon-essential\charon-m2-test'))),
    [string]$ProgramDir = "$env:ProgramFiles\Charon",
    [switch]$Install
)
#Requires -RunAsAdministrator
$ErrorActionPreference = 'Continue'
$App = (Resolve-Path $App).Path
$WfpCheck = Join-Path $Stage 'charon-wfpcheck.exe'
$LogDir = Join-Path $Stage 'logs'
New-Item -ItemType Directory -Force -Path $LogDir | Out-Null
Start-Transcript -Path (Join-Path $LogDir ("socks-port-{0}.log" -f (Get-Date -Format 'yyyyMMdd-HHmmss'))) -Force | Out-Null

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

$holder = $null
try {
    if (@(Get-Process CharonVPN -ErrorAction SilentlyContinue).Count -gt 0) {
        Write-Host 'The v1 app is running. Disconnect, Quit (not End Task), run again.' -ForegroundColor Yellow
        Check 'v1 is closed' $false
        return
    }
    if ($Install) {
        Step '0  install the new build'
        if (-not (Test-Path $Installer)) { throw "$Installer is missing: run package-release.ps1 first." }
        $p = Start-Process -FilePath $Installer -ArgumentList '/SILENT /SUPPRESSMSGBOXES /NORESTART' -PassThru -Wait
        Check 'the installer finished' ($p.ExitCode -eq 0) "exit $($p.ExitCode)"
        Start-Sleep -Seconds 5
    }
    Check 'the service is running' ((Get-Service charon-service -ErrorAction SilentlyContinue).Status -eq 'Running')
    Check 'no Charon filter before the test' ((FilterCount) -eq 0)

    Step '1  another program holds port 10808'
    try {
        $holder = New-Object Net.Sockets.TcpListener([Net.IPAddress]::Loopback, 10808)
        $holder.Start()
    }
    catch { throw "Port 10808 is already in use by something else, so it cannot be held here: $_" }
    Check 'this script listens on 127.0.0.1:10808' ($null -ne (Get-NetTCPConnection -LocalPort 10808 -State Listen -ErrorAction SilentlyContinue))

    Step '2  connect'
    $c = Probe 'connect' 120
    $st = LastStatus $c
    $up = $st -and (Field $st 'phase') -eq 'PHASE_UP'
    Check 'connected: the phase reached Up while 10808 was held' $up $st
    if (-not $up) { throw 'did not reach Up' }
    Start-Sleep -Seconds 3

    Step '3  the SOCKS port of the service''s Xray'
    $x = @(Get-Process xray -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$ProgramDir\*" })
    Check 'the service''s xray is running' ($x.Count -gt 0)
    $ports = @()
    foreach ($proc in $x) {
        $ports += @(Get-NetTCPConnection -OwningProcess $proc.Id -State Listen -ErrorAction SilentlyContinue | Select-Object -ExpandProperty LocalPort)
    }
    Info "xray listens on: $($ports -join ', ')"
    Check 'xray has a loopback listener' ($ports.Count -gt 0)
    Check 'none of its ports is 10808' (($ports.Count -gt 0) -and ($ports -notcontains 10808))
}
catch {
    Write-Host "STOPPED: $_" -ForegroundColor Red
    $results.Add("STOPPED  $_")
}
finally {
    Step '4  disconnect (always)'
    [void](Probe 'disconnect' 60)
    if ($holder) { $holder.Stop() }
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
