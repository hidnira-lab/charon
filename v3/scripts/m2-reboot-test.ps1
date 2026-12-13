#Requires -RunAsAdministrator
<#
.SYNOPSIS
    Do the persistent filters of Charon still hold the traffic after a restart?

.DESCRIPTION
    Two runs from an elevated PowerShell, with the other VPN closed (Disconnect, then Quit).
    Build the two tools first (cargo build --release -p charon-service --example pipeprobe
    --example wfpcheck).

      m2-reboot-test.ps1          sets the service to manual start (at boot it would remove
                                  the filters of a disconnected session), holds the traffic
                                  with persistent filters, then you RESTART Windows
      m2-reboot-test.ps1 -After   checks the filters are still there and still block, then
                                  starts the service again and checks that it removes them

    The network is cut from the first run until the end of the second. If anything is left:
    "%ProgramFiles%\Charon\charon-release.exe" from an elevated shell removes every filter.
#>
param(
    [switch]$After,
    [string]$WfpCheck = (Join-Path $PSScriptRoot '..\target\release\examples\wfpcheck.exe'),
    [string]$PipeProbe = (Join-Path $PSScriptRoot '..\target\release\examples\pipeprobe.exe'),
    [string]$LogDir = ([IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..\charon-essential\charon-m2-test\logs'))),
    # A public address that answers without any tunnel, asked by number so that no DNS is needed.
    [string]$Target = '223.5.5.5'
)
$ErrorActionPreference = 'Continue'
$Svc = 'charon-service'
$Sc = Join-Path $env:SystemRoot 'System32\sc.exe'
$WfpCheck = (Resolve-Path $WfpCheck).Path
$PipeProbe = (Resolve-Path $PipeProbe).Path
New-Item -ItemType Directory -Force -Path $LogDir | Out-Null
$phase = if ($After) { 'after' } else { 'before' }
Start-Transcript -Path (Join-Path $LogDir "reboot-$phase-$(Get-Date -Format 'yyyyMMdd-HHmmss').log") -Force | Out-Null

function Check([string]$name, [bool]$ok, [string]$detail = '') {
    Write-Host ('{0}  {1}  ({2})' -f $(if ($ok) { 'PASS' } else { 'FAIL' }), $name, $detail) -ForegroundColor $(if ($ok) { 'Green' } else { 'Red' })
}
function WfpCount {
    if ("$(& $WfpCheck list 2>&1 | Select-Object -First 1)" -match 'filters installed:\s*(\d+)') { return [int]$Matches[1] }
    return -1
}
# The Windows socket error of one real connection. A filter refuses with AccessDenied; no
# network (WiFi off) is NetworkUnreachable and proves nothing, so the two must not be mixed.
function Reach {
    $client = New-Object Net.Sockets.TcpClient
    try {
        $got = if ($client.ConnectAsync($Target, 443).Wait(8000)) { 'Connected' } else { 'TimedOut' }
    } catch {
        $e = $_.Exception
        while ($e.InnerException) { $e = $e.InnerException }
        $got = if ($e -is [Net.Sockets.SocketException]) { "$($e.SocketErrorCode)" } else { $e.Message }
    } finally { $client.Close() }
    Write-Host "    ${Target}:443 -> $got"
    if ($got -eq 'Connected') { return 'answered' }
    if ($got -eq 'AccessDenied') { return 'blocked' }
    return $got
}
# A one time task that runs the -After part at the next sign in, so nothing has to be typed
# while the network is cut. The -After run removes it before it does anything else.
$Task = 'CharonRebootTest'
function RemoveTask { Unregister-ScheduledTask -TaskName $Task -Confirm:$false -ErrorAction SilentlyContinue }
function AddTask {
    $me = [Security.Principal.WindowsIdentity]::GetCurrent().Name
    $action = New-ScheduledTaskAction -Execute 'powershell.exe' -Argument "-NoExit -NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`" -After"
    $trigger = New-ScheduledTaskTrigger -AtLogOn -User $me
    $principal = New-ScheduledTaskPrincipal -UserId $me -LogonType Interactive -RunLevel Highest
    $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
    Register-ScheduledTask -TaskName $Task -Action $action -Trigger $trigger -Principal $principal -Settings $settings -Force -ErrorAction Stop | Out-Null
}
function RestoreService {
    & $Sc config $Svc start= auto | Out-Null
    Start-Service $Svc -ErrorAction SilentlyContinue
}

if (-not $After) {
    $held = $false
    try {
        if (@(Get-Process CharonVPN -ErrorAction SilentlyContinue).Count -gt 0) {
            Write-Host 'The other VPN app is running. Disconnect and Quit it first.' -ForegroundColor Yellow
            return
        }
        # The last session must count as disconnected, or the service would rightly keep the filters.
        & $PipeProbe disconnect 2>&1 | Out-Null
        $r = Reach
        Check 'before: the address answers' ($r -eq 'answered') $r
        if ($r -ne 'answered') { return }
        & $Sc config $Svc start= demand | Out-Null
        Check 'before: the service is set to manual start' ($LASTEXITCODE -eq 0) "sc exit $LASTEXITCODE"
        & $WfpCheck hold --persist
        $n = WfpCount
        $r = Reach
        $held = ($n -gt 0) -and ($r -eq 'blocked')
        Check 'before: the filters are installed and block' $held "$n filters, $r"
        if ($held) {
            AddTask
            Check 'before: the check will start by itself at the next sign in' $true $Task
        }
    }
    finally {
        if ($held) {
            Write-Host ''
            Write-Host 'NOW: Start menu > Power > RESTART (not Shut down).' -ForegroundColor Cyan
            Write-Host 'After signing in a window opens by itself. Type nothing, wait for DONE.' -ForegroundColor Cyan
            Write-Host 'If no window opens within a minute: run this script with -After.' -ForegroundColor Cyan
        } else {
            RemoveTask
            & $WfpCheck release | Out-Null
            RestoreService
            Write-Host 'Nothing is held: everything was put back.' -ForegroundColor Yellow
        }
        Stop-Transcript | Out-Null
    }
    return
}

RemoveTask
# A second -After run has nothing left to look at: say so instead of failing every check.
if ((Get-Service $Svc).Status -eq 'Running' -and (WfpCount) -eq 0) {
    Write-Host 'Everything is already put back. To test again, start with a run without -After.' -ForegroundColor Yellow
    Stop-Transcript | Out-Null
    return
}

try {
    $boot = (Get-CimInstance Win32_OperatingSystem).LastBootUpTime
    Write-Host "    Windows started at $boot"
    Check 'after: the service did not start by itself' ((Get-Service $Svc).Status -ne 'Running') "$((Get-Service $Svc).Status)"
    $n = WfpCount
    Check 'after: the filters survived the restart' ($n -gt 0) "$n filters"
    # WiFi may join a while after the sign in. Without a network nothing can be told.
    $r = Reach
    for ($i = 0; $i -lt 60 -and $r -eq 'NetworkUnreachable'; $i++) {
        Start-Sleep -Seconds 3
        $r = Reach
    }
    Check 'after: the traffic is still blocked' ($r -eq 'blocked') $r
    RestoreService
    Start-Sleep -Seconds 8
    $n = WfpCount
    Check 'after: the service removed the filters of a disconnected session' ($n -eq 0) "$n filters"
}
finally {
    RestoreService
    if ((WfpCount) -ne 0) { & $WfpCheck release | Out-Null }
    $r = Reach
    Check 'restore: no filter is left and the address answers' (((WfpCount) -eq 0) -and ($r -eq 'answered')) "$(WfpCount) filters, $r"
    Write-Host 'DONE. You can start the other VPN again.' -ForegroundColor Cyan
    Stop-Transcript | Out-Null
}
