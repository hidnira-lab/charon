<#
.SYNOPSIS
    The one thing the other update tests do not do: a person clicks Install in the window.

.DESCRIPTION
    Order of work: m2-update-e2e-prepare.ps1 -WithWindow, then m2-update-e2e-sign.ps1 (the
    owner of the release key runs that one), then this, from an ADMINISTRATOR PowerShell, with
    the v1 app closed (Disconnect, then Quit). About 10 minutes. The PC has no other tunnel
    while it runs.

    The script sets the stage and then WAITS for you:
      * a small web server on 127.0.0.1 serves the signed manifest m13 (app 0.1.1, same core)
      * the service is pointed there (an Environment value on the service) and restarted,
        with the update state cleared
      * then YOU, in the Charon window (open it from the Start menu, normal user, not admin):
          1  Connect (the update downloads only while connected)
          2  open Updates and press Check now
          3  wait until the update is ready, then press Install
          4  answer Yes on the Windows UAC prompt
        and look at what the screens say: write down anything that reads wrong.
      * the script sees the installed version become 0.1.1 and checks the result: the
        service runs 0.1.1, the filters, the window files
      * at the end (also when something breaks, or after 15 minutes of waiting) the 0.1.0
        installer goes back over it and the update address and state are removed.
#>
param(
    [string]$Dir = (Join-Path $PSScriptRoot '..\dist-e2e'),
    [string]$App = (Join-Path $PSScriptRoot '..\app'),
    [string]$Flutter = 'C:\flutter\bin\flutter.bat',
    [string]$LogDir = ([IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..\charon-essential\charon-m2-test\logs'))),
    [string]$WfpCheck = ([IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..\charon-essential\charon-m2-test\charon-wfpcheck.exe'))),
    [string]$ProgramDir = "$env:ProgramFiles\Charon",
    [string]$DataDir = "$env:ProgramData\Charon",
    [int]$Port = 8765,
    [int]$WaitMinutes = 15
)
#Requires -RunAsAdministrator
$ErrorActionPreference = 'Continue'
$Svc = 'charon-service'
$SvcKey = "HKLM:\SYSTEM\CurrentControlSet\Services\$Svc"
$AppKey = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{C4A20700-8B4E-4D19-9A31-0000C4A20700}_is1'
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
New-Item -ItemType Directory -Force -Path $LogDir | Out-Null
Start-Transcript -Path (Join-Path $LogDir "update-ui-$stamp.log") -Force | Out-Null

$results = New-Object System.Collections.Generic.List[string]
function Check([string]$name, [bool]$ok, [string]$detail = '') {
    $l = '{0}  {1}{2}' -f ($(if ($ok) { 'PASS' } else { 'FAIL' })), $name, $(if ($detail) { "  ($detail)" } else { '' })
    Write-Host $l -ForegroundColor $(if ($ok) { 'Green' } else { 'Red' })
    $results.Add($l)
}
function Step([string]$t) { Write-Host ''; Write-Host "=== $t" -ForegroundColor Cyan }
function Info([string]$text) { Write-Host "    $text" }
function State { return "$((Get-Service $Svc -ErrorAction SilentlyContinue).Status)" }
function WaitFor([string]$want, [int]$seconds = 30) {
    $t0 = Get-Date
    while (((Get-Date) - $t0).TotalSeconds -lt $seconds) { if ((State) -eq $want) { return $true }; Start-Sleep -Milliseconds 500 }
    return $false
}
function Sha([string]$path) { if (Test-Path $path) { return (Get-FileHash -Algorithm SHA256 -Path $path).Hash.ToLowerInvariant() } return 'missing' }
function WfpCount {
    if (-not (Test-Path $WfpCheck)) { return -1 }
    if ("$(& $WfpCheck list 2>&1 | Select-Object -First 1)" -match 'filters installed:\s*(\d+)') { return [int]$Matches[1] }
    return -1
}
function InstalledVersion { return "$((Get-ItemProperty $AppKey -ErrorAction SilentlyContinue).DisplayVersion)" }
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
function Versions {
    $h = Probe 'hello'
    if (($h -join ' ') -match 'service ([\d.]+), xray ([\d.]+)') { return @{ service = $Matches[1]; xray = $Matches[2] } }
    return @{ service = ''; xray = '' }
}
function StopSvc { Stop-Service $Svc -Force -ErrorAction SilentlyContinue; [void](WaitFor 'Stopped' 30) }
function StartSvc { Start-Service $Svc -ErrorAction SilentlyContinue; [void](WaitFor 'Running' 30); Start-Sleep -Seconds 4 }
function ResetUpdateState { Remove-Item (Join-Path $DataDir 'staging\*') -Recurse -Force -ErrorAction SilentlyContinue }
function SetManifestUrl($value) {
    if ($value) { Set-ItemProperty -Path $SvcKey -Name Environment -Value $value -Type MultiString }
    else { Remove-ItemProperty -Path $SvcKey -Name Environment -ErrorAction SilentlyContinue }
}

$web = $null
$originalEnv = $null
$changed = $false
try {
    Step '0  before'
    $Dir = (Resolve-Path $Dir).Path
    $App = (Resolve-Path $App).Path
    $serve = Join-Path $Dir 'serve'
    $mf = Join-Path $Dir 'manifests'
    $installer010 = Join-Path $serve 'Charon-Setup-0.1.0.exe'
    if (-not (Test-Path "$mf\m13.json.sig")) { throw "$mf\m13.json.sig is missing: run m2-update-e2e-sign.ps1 first. Nothing was changed." }
    foreach ($f in $installer010, (Join-Path $serve 'Charon-Setup-0.1.1.exe')) { if (-not (Test-Path $f)) { throw "$f is missing: run m2-update-e2e-prepare.ps1 -WithWindow first. Nothing was changed." } }
    if (@(Get-Process -Name CharonVPN -ErrorAction SilentlyContinue).Count -gt 0) { throw 'The v1 app (CharonVPN) is running. Disconnect and Quit it first. Nothing was changed.' }
    if ((State) -ne 'Running') { throw "The service is $(State), the test needs it running. Nothing was changed." }
    if ((InstalledVersion) -ne '0.1.0') { throw "Installed version is '$(InstalledVersion)', the test starts from 0.1.0. Nothing was changed." }
    $py = (Get-Command python -ErrorAction Stop).Source
    $originalEnv = (Get-ItemProperty -Path $SvcKey -Name Environment -ErrorAction SilentlyContinue).Environment
    Check 'installed 0.1.0, service running, v1 closed' $true
    Info "filters: $(WfpCount)"

    Step 'setup: web server, update address, clean update state'
    Copy-Item "$mf\m13.json" "$serve\manifest.json" -Force
    Copy-Item "$mf\m13.json.sig" "$serve\manifest.json.sig" -Force
    $changed = $true

    # The test must start from the build that was just made (the window, the service and install.ps1 are
    # in it): what is installed may be an older one, and a first run tested exactly that by mistake.
    Step 'setup: the freshly built 0.1.0 goes over what is installed'
    $p0 = Start-Process -FilePath $installer010 -ArgumentList ('/SILENT /SUPPRESSMSGBOXES /NORESTART /LOG="{0}"' -f (Join-Path $LogDir "update-ui-$stamp-start.inno.log")) -PassThru
    if (-not $p0.WaitForExit(300000)) { Stop-Process -Id $p0.Id -Force -ErrorAction SilentlyContinue }
    Check 'the fresh 0.1.0 installed, exit code 0' ($p0.ExitCode -eq 0) "exit $($p0.ExitCode)"
    [void](WaitFor 'Running' 40)
    Check 'the service runs again' ((State) -eq 'Running')
    $acl = "$(& icacls.exe "$DataDir\staging" 2>&1)"
    Check 'staging: the installing user can read it (the fix of install.ps1 is in)' ($acl -match '\(OI\)\(RX\)') ($acl -replace '\s+', ' ')
    Info ("charon.exe of this build: " + (Get-Item "$ProgramDir\charon.exe").LastWriteTime)
    $web = Start-Process -FilePath $py -ArgumentList @('-m', 'http.server', "$Port", '--bind', '127.0.0.1', '--directory', "`"$serve`"") -PassThru -WindowStyle Hidden
    Start-Sleep -Seconds 2
    $got = try { (Invoke-WebRequest -UseBasicParsing -Uri "http://127.0.0.1:$Port/manifest.json" -TimeoutSec 10).StatusCode } catch { 0 }
    Check 'the test web server answers' ($got -eq 200) "HTTP $got"
    StopSvc
    ResetUpdateState
    SetManifestUrl @("CHARON_MANIFEST_BASE_URL=http://127.0.0.1:$Port")
    StartSvc
    $v = Versions
    Check 'the service runs 0.1.0 with the update address set' ($v.service -eq '0.1.0') "service $($v.service), xray $($v.xray)"

    Step 'YOUR TURN: click Install in the window'
    Write-Host '    1  Open Charon from the Start menu (a normal window, not "as administrator").' -ForegroundColor Yellow
    Write-Host '    2  Connect.' -ForegroundColor Yellow
    Write-Host '    3  Open Updates, press Check now, wait until the update to 0.1.1 is ready.' -ForegroundColor Yellow
    Write-Host '    4  Press Install and answer Yes on the Windows prompt.' -ForegroundColor Yellow
    Write-Host '    Before step 4, on the Updates page, press the sidebar buttons: each must open its page. Then come back to Updates.' -ForegroundColor Yellow
    Write-Host "    This script waits up to $WaitMinutes minutes for the installed version to become 0.1.1." -ForegroundColor Yellow
    $t0 = Get-Date
    $seen = $false
    while (((Get-Date) - $t0).TotalMinutes -lt $WaitMinutes) {
        if ((InstalledVersion) -eq '0.1.1') { $seen = $true; break }
        Start-Sleep -Seconds 2
    }
    Check 'the window started the installer: the installed version became 0.1.1' $seen ("after {0:N0} s" -f ((Get-Date) - $t0).TotalSeconds)
    if (-not $seen) { throw "Nothing was installed within $WaitMinutes minutes. Everything is put back now." }

    Step 'after the install'
    Start-Sleep -Seconds 3
    Info "filters right after the installer: $(WfpCount)"
    [void](WaitFor 'Running' 40); Start-Sleep -Seconds 5
    Check 'the service runs again' ((State) -eq 'Running')
    $v = Versions
    Check 'the service that runs now is 0.1.1' ($v.service -eq '0.1.1') "service $($v.service), xray $($v.xray)"
    Check 'xray.exe is the pinned core' ((Sha "$ProgramDir\xray.exe") -eq (Sha (Join-Path $serve 'xray-windows-amd64.exe')))
    Check 'the window is still there (charon.exe)' (Test-Path "$ProgramDir\charon.exe")
    # The sequence number is used up only when the new version runs (it was used up at the click, and
    # a refused or failed installer left the release refused as a "downgrade").
    $seq = if (Test-Path "$DataDir\staging\sequence.txt") { (Get-Content "$DataDir\staging\sequence.txt" -Raw).Trim() } else { '' }
    Check 'the new version runs, so the release number 13 is now used up' ($seq -eq '13') "sequence.txt = '$seq'"
    Check 'the pending record is gone' (-not (Test-Path "$DataDir\staging\pending-app.txt"))
    # With auto reconnect on, the new service brings the tunnel back by itself: then the gate is Armed
    # and its filters are meant to be there. What must never happen is filters with NO tunnel (the
    # internet held for nothing), or a tunnel with no filters (the kill switch gone).
    $hs = Probe 'hello'
    $st = ($hs | Where-Object { $_ -match 'phase=' } | Select-Object -Last 1)
    $up = $st -match 'phase=PHASE_UP' -and $st -match 'gate=GATE_ARMED'
    $idle = $st -match 'phase=PHASE_IDLE' -and $st -match 'gate=GATE_DISARMED'
    Info "filters 30 s later: $(WfpCount)"
    Check 'the filters match the state: Up and Armed with filters, or Idle and Disarmed with none' (($up -and (WfpCount) -gt 0) -or ($idle -and (WfpCount) -eq 0)) "$(WfpCount) filters, $st"
}
catch {
    Write-Host "ABORTED: $_" -ForegroundColor Red
    $results.Add("ABORT  $_")
}
finally {
    Step 'putting things back (always)'
    if ($changed) {
        Get-Process -Name charon -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
        if ((State) -eq 'Running') { [void](Probe 'disconnect' 90) }
        if ($web) { Stop-Process -Id $web.Id -Force -ErrorAction SilentlyContinue }
        StopSvc
        if ($originalEnv) { SetManifestUrl $originalEnv } else { SetManifestUrl $null }
        ResetUpdateState
        Info 'the 0.1.0 installer goes over whatever is there now'
        $p = Start-Process -FilePath $installer010 -ArgumentList ('/SILENT /SUPPRESSMSGBOXES /NORESTART /LOG="{0}"' -f (Join-Path $LogDir "update-ui-$stamp-restore.inno.log")) -PassThru
        if (-not $p.WaitForExit(300000)) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue; Info 'the installer did not finish in 5 minutes' }
        else { Info "installer exit code: $($p.ExitCode)" }
        if ((State) -ne 'Running') { StartSvc }
        Remove-Item "$ProgramDir\xray.prev.exe" -Force -ErrorAction SilentlyContinue
        $v = Versions
        Check 'restore: the service is 0.1.0 with the pinned core again' ($v.service -eq '0.1.0' -and $v.xray -eq '26.10.31') "service $($v.service), xray $($v.xray)"
        Check 'restore: no update address left behind' ($null -eq (Get-ItemProperty -Path $SvcKey -Name Environment -ErrorAction SilentlyContinue).Environment -or [bool]$originalEnv)
        Check 'restore: no Charon filter is left' ((WfpCount) -eq 0) "$(WfpCount) filters"
        if ((WfpCount) -gt 0) { Write-Host '    Charon filters are still there. If the internet is blocked: "<program folder>\charon-release.exe" removes them.' -ForegroundColor Yellow }
    }
    Step 'SUMMARY'
    $results | ForEach-Object { Write-Host $_ }
    $fails = @($results | Where-Object { $_ -notmatch '^PASS' }).Count
    Write-Host ''
    Write-Host ("{0} checks, {1} not passed." -f $results.Count, $fails) -ForegroundColor $(if ($fails -eq 0) { 'Green' } else { 'Red' })
    Write-Host 'DONE. You can start the v1 app again.' -ForegroundColor Cyan
    Stop-Transcript | Out-Null
}
