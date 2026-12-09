<#
.SYNOPSIS
    The uninstall test that m2-installer-test.ps1 cannot make: uninstall while the kill
    switch filters are really in (the gate is Armed), then check that nothing is left.

.DESCRIPTION
    Run it from an ADMINISTRATOR PowerShell with the v1 app closed (Disconnect, then Quit).
    It connects through the service, so the line of v1 is cut for a few minutes. Nobody
    needs to type anything: the log has the answers.

      1  before: the service runs, Charon is installed, no filter, the two HKCU keys exist
      2  kill switch on, connect, wait for Up: the filters must be in (Armed)
      3  uninstall (the silent arguments of the Updates screen) WHILE connected
      4  after: service, xray, adapter, Charon filters and every filter of the whole WFP,
         program folder, the two HKCU keys, uninstall entry, Start menu shortcut,
         saved data kept
      5  always: put things back (release filters if any are left, install again)

    The HKCU keys (the charon:// link and the toast name) are written by the window the
    first time it shows a toast. If they are missing, the script creates them as the window
    does, so the uninstaller has something to remove.

    Build the installer first with scripts/package-release.ps1, and the two tools with
    cargo build --release -p charon-service --example pipeprobe --example wfpcheck.
#>
param(
    [string]$Installer = (Join-Path $PSScriptRoot '..\dist\Charon-Setup-0.1.0.exe'),
    [string]$PipeProbe = (Join-Path $PSScriptRoot '..\target\release\examples\pipeprobe.exe'),
    [string]$WfpCheck = (Join-Path $PSScriptRoot '..\target\release\examples\wfpcheck.exe'),
    [string]$Stage = ([IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..\charon-essential\charon-m2-test'))),
    [string]$ProgramDir = "$env:ProgramFiles\Charon",
    [string]$DataDir = "$env:ProgramData\Charon"
)
#Requires -RunAsAdministrator
$ErrorActionPreference = 'Continue'
$Svc = 'charon-service'
$AppKey = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{C4A20700-8B4E-4D19-9A31-0000C4A20700}_is1'
$Shortcut = Join-Path $env:ProgramData 'Microsoft\Windows\Start Menu\Programs\Charon.lnk'
$LinkKey = 'HKCU:\Software\Classes\charon'
$ToastKey = 'HKCU:\Software\Classes\AppUserModelId\Charon.Desktop'
$LogDir = Join-Path $Stage 'logs'
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
New-Item -ItemType Directory -Force -Path $LogDir | Out-Null
Start-Transcript -Path (Join-Path $LogDir "uninstall-armed-$stamp.log") -Force | Out-Null

$results = New-Object System.Collections.Generic.List[string]
function Check([string]$name, [bool]$ok, [string]$detail = '') {
    $l = '{0}  {1}{2}' -f ($(if ($ok) { 'PASS' } else { 'FAIL' })), $name, $(if ($detail) { "  ($detail)" } else { '' })
    Write-Host $l -ForegroundColor $(if ($ok) { 'Green' } else { 'Red' })
    $results.Add($l)
}
function Step([string]$t) { Write-Host ''; Write-Host "=== $t" -ForegroundColor Cyan }
function Info([string]$text) { Write-Host "    $text" }

function State { return "$((Get-Service $Svc -ErrorAction SilentlyContinue).Status)" }
# A real client of the pipe (examples/pipeprobe.rs): a hung service must not hang the test.
function Probe([string]$command, [int]$timeout = 150) {
    if (-not (Test-Path $PipeProbe)) { Info "pipeprobe not found at $PipeProbe"; return @('PIPEPROBE MISSING') }
    $job = Start-Job -ScriptBlock { param($exe, $c) & $exe @($c -split ' ') 2>&1 } -ArgumentList $PipeProbe, $command
    if (Wait-Job $job -Timeout $timeout) { $out = Receive-Job $job } else { Stop-Job $job; $out = @('PROBE TIMEOUT') }
    Remove-Job $job -Force
    $lines = @($out | ForEach-Object { "$_" })
    $lines | ForEach-Object { Info $_ }
    return $lines
}
# "Charon filters installed: N" is the first line of `wfpcheck list`; -1 = could not be read.
function FilterCount {
    if (-not (Test-Path $WfpCheck)) { return -1 }
    $out = "$(& $WfpCheck list 2>&1 | Select-Object -First 1)"
    if ($out -match 'filters installed:\s*(\d+)') { return [int]$Matches[1] }
    return -1
}
# Every filter of the whole WFP (Xray's own leak filters have another provider than Charon's).
function WfpTotal {
    $f = Join-Path $env:TEMP 'charon-wfp-dump.xml'
    Remove-Item $f -ErrorAction SilentlyContinue
    & netsh.exe wfp show filters file=$f 2>&1 | Out-Null
    if (-not (Test-Path $f)) { return -1 }
    $n = ([regex]::Matches((Get-Content $f -Raw -ErrorAction SilentlyContinue), '<filterKey>')).Count
    Remove-Item $f -ErrorAction SilentlyContinue
    return $n
}
function LastStatus($lines) { return ($lines | Where-Object { $_ -match '^STATUS phase=' } | Select-Object -Last 1) }
function Field($status, $name) { if ($status -match "$name=(\S+)") { return $Matches[1] } return '' }

$didUninstall = $false
try {
    Step '1  before'
    $v1 = @(Get-Process CharonVPN -ErrorAction SilentlyContinue)
    $strayXray = @(Get-Process xray -ErrorAction SilentlyContinue | Where-Object { $_.Path -notlike "$ProgramDir\*" })
    if ($v1.Count -gt 0 -or $strayXray.Count -gt 0) {
        Write-Host 'The v1 app (or an xray that is not the service''s) is running. Disconnect, Quit (not End Task), run again.' -ForegroundColor Yellow
        Check 'v1 is closed' $false "$($v1.Count) CharonVPN, $($strayXray.Count) other xray"
        return
    }
    if (-not (Test-Path $Installer)) { throw "No installer at $Installer. Run scripts/package-release.ps1 first." }
    $Installer = (Resolve-Path $Installer).Path
    Check 'the service is running' ((State) -eq 'Running')
    Check 'Charon is installed (uninstall entry)' (Test-Path $AppKey)
    Check 'no Charon filter before the test' ((FilterCount) -eq 0)
    foreach ($k in $LinkKey, $ToastKey) {
        if (-not (Test-Path $k)) { New-Item -Path $k -Force | Out-Null; Info "created $k (the window had not yet)" }
    }
    Check 'the two HKCU keys exist' ((Test-Path $LinkKey) -and (Test-Path $ToastKey))
    $wfpBefore = WfpTotal
    Info "filters in the whole WFP before: $wfpBefore"

    Step '2  kill switch on, connect'
    [void](Probe 'killswitch on')
    $c = Probe 'connect' 120
    $st = LastStatus $c
    $up = $st -and (Field $st 'phase') -eq 'Up'
    Check 'connected: the phase reached Up' $up $st
    if (-not $up) { throw 'did not reach Up: nothing was uninstalled, so there is nothing to test' }
    Start-Sleep -Seconds 4
    $n1 = FilterCount
    Check 'the filters of the kill switch are in (Armed)' ($n1 -gt 0) "$n1 filters"
    if ($n1 -le 0) { throw 'no filter while connected: the uninstall would prove nothing' }
    $wfpDuring = WfpTotal
    Info "filters in the whole WFP while connected: $wfpDuring"
    Check 'the tunnel adapter charon0 is up' ((Get-NetAdapter -Name 'charon0' -ErrorAction SilentlyContinue).Status -eq 'Up')
    Check 'the service''s xray is running' (@(Get-Process xray -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$ProgramDir\*" }).Count -gt 0)

    Step '3  uninstall while connected and Armed'
    $un = "$((Get-ItemProperty $AppKey -ErrorAction SilentlyContinue).UninstallString)".Trim('"')
    if (-not $un -or -not (Test-Path $un)) { throw 'No uninstaller found.' }
    $ulog = Join-Path $LogDir "uninstall-armed-$stamp.inno.log"
    $didUninstall = $true
    $p = Start-Process -FilePath $un -ArgumentList ('/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /LOG="{0}"' -f $ulog) -PassThru
    [void]$p.WaitForExit(300000)
    $t0 = Get-Date
    while ((Test-Path $AppKey) -and ((Get-Date) - $t0).TotalSeconds -lt 60) { Start-Sleep -Seconds 1 }
    Check 'uninstaller exit code 0' ($p.ExitCode -eq 0) "exit $($p.ExitCode)"
    $codes = @(Select-String -Path $ulog -Pattern 'Process exit code: (-?\d+)' -ErrorAction SilentlyContinue | ForEach-Object { $_.Matches[0].Groups[1].Value })
    Check 'every program the uninstaller ran exited 0' (($codes.Count -gt 0) -and (@($codes | Where-Object { $_ -ne '0' }).Count -eq 0)) ('exit codes: ' + ($codes -join ','))

    Step '4  after'
    Start-Sleep -Seconds 3
    Check 'the service is gone' ($null -eq (Get-Service $Svc -ErrorAction SilentlyContinue))
    Check 'no xray of Charon is left' (@(Get-Process xray, charon-service -ErrorAction SilentlyContinue).Count -eq 0)
    Check 'the tunnel adapter charon0 is gone' ($null -eq (Get-NetAdapter -Name 'charon0' -ErrorAction SilentlyContinue))
    Check 'no Charon WFP filter is left (it was Armed before)' ((FilterCount) -eq 0) "$(FilterCount) left, $n1 before"
    $wfpAfter = WfpTotal
    if ($wfpBefore -ge 0 -and $wfpAfter -ge 0) {
        Check 'the whole WFP is back to what it was (Xray''s filters are gone too)' ($wfpAfter -eq $wfpBefore) "$wfpBefore before, $wfpDuring while connected, $wfpAfter now"
    }
    $t0 = Get-Date
    do {
        $left = @(Get-ChildItem $ProgramDir -Recurse -Force -ErrorAction SilentlyContinue)
        if ($left.Count -eq 0) { break }
        Start-Sleep -Seconds 1
    } while (((Get-Date) - $t0).TotalSeconds -lt 30)
    Check 'the program folder is gone' ($left.Count -eq 0) ('left: ' + (($left | ForEach-Object { $_.Name }) -join ', '))
    Check 'the Start menu shortcut is gone' (-not (Test-Path $Shortcut))
    Check 'the uninstall entry is gone' (-not (Test-Path $AppKey))
    Check 'HKCU charon:// link is gone' (-not (Test-Path $LinkKey))
    Check 'HKCU toast name Charon.Desktop is gone' (-not (Test-Path $ToastKey))
    Check 'the data folder is kept for a reinstall' (Test-Path (Join-Path $DataDir 'owner.sid'))
}
catch {
    Write-Host "STOPPED: $_" -ForegroundColor Red
    $results.Add("STOPPED  $_")
}
finally {
    Step '5  putting things back (always)'
    # Filters left behind would cut the internet: the release tool of the stage removes them.
    if ((FilterCount) -gt 0) {
        $rel = Join-Path $ProgramDir 'charon-release.exe'
        if (-not (Test-Path $rel)) { $rel = Join-Path $Stage 'charon-release.exe' }
        Write-Host "    $(FilterCount) filters are still in: releasing them with $rel" -ForegroundColor Yellow
        & $rel 2>&1 | ForEach-Object { Info "$_" }
        Check 'the filters were released by the emergency tool' ((FilterCount) -eq 0)
    }
    if ($didUninstall -or $null -eq (Get-Service $Svc -ErrorAction SilentlyContinue)) {
        Info 'installing again'
        $rp = Start-Process -FilePath $Installer -ArgumentList ('/SILENT /SUPPRESSMSGBOXES /NORESTART /LOG="{0}"' -f (Join-Path $LogDir "uninstall-armed-$stamp.reinstall.log")) -PassThru
        if (-not $rp.WaitForExit(300000)) { Stop-Process -Id $rp.Id -Force -ErrorAction SilentlyContinue }
        Check 'the reinstall exit code is 0' ($rp.ExitCode -eq 0) "exit $($rp.ExitCode)"
    }
    $t0 = Get-Date
    while ((State) -ne 'Running' -and ((Get-Date) - $t0).TotalSeconds -lt 25) { Start-Sleep -Milliseconds 500 }
    Check 'the service runs again' ((State) -eq 'Running')
    if ((State) -eq 'Running') {
        [void](Probe 'disconnect' 60)
        $h = Probe 'hello'
        Check 'Hello after the reinstall' (($h -join ' ') -match 'xray=26\.10\.31')
    }
    Info "filters now: $(FilterCount)"

    Step 'SUMMARY'
    $results | ForEach-Object { Write-Host $_ }
    $fails = @($results | Where-Object { $_ -notmatch '^PASS' }).Count
    Write-Host ''
    Write-Host ("{0} checks, {1} not passed." -f $results.Count, $fails) -ForegroundColor $(if ($fails -eq 0) { 'Green' } else { 'Red' })
    Write-Host 'DONE. You can start the v1 app again.' -ForegroundColor Cyan
    Stop-Transcript | Out-Null
}
