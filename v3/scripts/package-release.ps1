# Builds everything a Windows release needs and writes it to v3\dist:
#   Charon-Setup-<version>.exe   the Inno installer, the "app" artifact of the manifest
#   xray-windows-amd64.exe       the pinned Xray core, the "core" artifact of the manifest
#   charon-sign.exe              the offline release tool
#   manifest.json                unsigned, the owner signs it offline with charon-sign
#
# The sync server is not part of v3 yet (it moves to Rust last), so the manifest names
# no sync-server artifact.
param(
    [string]$Version = "0.1.0",
    [uint64]$Sequence = 1,
    [string]$MinVersion = "0.1.0",
    [string]$OutDir = "dist",
    [string]$SignKeyPath = "",
    # Package without the window (the UI is not finished): only for testing the packaging.
    [switch]$SkipUi,
    # The Flutter window of v2 on top of the Rust service, for the window tests of F2.
    # Goes away when the egui window (F3) is what ships.
    [switch]$V2Window
)

$ErrorActionPreference = "Stop"

# Pinned third party binaries. Update them deliberately, with the hash taken from the
# official digest (Xray publishes a .dgst next to the zip).
$XrayVersion = "26.10.31"
$XrayUrl = "https://github.com/XTLS/Xray-core/releases/download/v$XrayVersion/Xray-windows-64.zip"
$XraySha256 = "2e04a9995a6f2ad1b28c0bb25c708ecb2695e43a1c9c7889c4b6ac2b48cf7a6a"
$WintunVersion = "0.14.1"
$WintunUrl = "https://www.wintun.net/builds/wintun-$WintunVersion.zip"
$WintunSha256 = "07c256185d6ee3652e09fa55c0b673e2624b565e02c4b9091c79ca7d2f24ef51"

# Native programs do not throw under $ErrorActionPreference, so a failed build would
# go by and leave a release without its parts.
function Assert-Ok([string]$what) {
    if ($LASTEXITCODE -ne 0) { throw "$what failed with exit code $LASTEXITCODE" }
}

function Get-Pinned([string]$url, [string]$sha256, [string]$to) {
    Invoke-WebRequest -Uri $url -OutFile $to -UseBasicParsing
    $got = (Get-FileHash -Algorithm SHA256 -Path $to).Hash.ToLowerInvariant()
    if ($got -ne $sha256) { throw "$url has sha256 $got, expected $sha256" }
}

$v3Root = Split-Path -Parent $PSScriptRoot
$distDir = Join-Path $v3Root $OutDir
if (Test-Path $distDir) {
    Remove-Item -Recurse -Force $distDir
}
New-Item -ItemType Directory -Force -Path $distDir | Out-Null
$stage = Join-Path $distDir "stage"
New-Item -ItemType Directory -Force -Path $stage | Out-Null

$commit = (git -C $v3Root rev-parse HEAD 2>$null)
if (-not $commit) { $commit = "unknown" } else { $commit = $commit.Trim() }

Write-Host "==> Building the service, the emergency release tool and charon-sign..."
# The service says its own version in Hello and compares it with the manifest, so the
# release version goes into the binary (option_env! in charon-service), or an installed
# 0.2.0 would still say 0.1.0 and be offered the same update again.
$env:CHARON_VERSION = $Version
Push-Location $v3Root
try {
    cargo build --release -p charon-service --bin charon-service --bin charon-release
    Assert-Ok "cargo build charon-service"
    cargo build --release -p charon-core --bin charon-sign
    Assert-Ok "cargo build charon-sign"
    if (-not $SkipUi -and -not $V2Window) {
        cargo build --release -p charon-ui --bin charon
        Assert-Ok "cargo build charon-ui"
    }
} finally {
    Pop-Location
    Remove-Item Env:\CHARON_VERSION -ErrorAction SilentlyContinue
}
$rel = Join-Path $v3Root "target\release"
Copy-Item (Join-Path $rel "charon-sign.exe") $distDir
foreach ($f in @("charon-service.exe", "charon-release.exe")) {
    Copy-Item (Join-Path $rel $f) $stage
}
if ($V2Window) {
    $app = Join-Path (Split-Path -Parent $v3Root) "v2\app"
    Push-Location $app
    try {
        flutter build windows --release --build-name=$Version --dart-define=CHARON_VERSION=$Version
        Assert-Ok "flutter build windows"
    } finally {
        Pop-Location
    }
    Copy-Item -Path (Join-Path $app "build\windows\x64\runner\Release\*") -Destination $stage -Recurse -Force
} elseif ($SkipUi) {
    Write-Warning "SkipUi: the installer has no charon.exe window, only for testing the packaging."
} else {
    Copy-Item (Join-Path $rel "charon.exe") $stage
}

Write-Host "==> Fetching pinned Xray $XrayVersion and wintun $WintunVersion..."
$dl = Join-Path $distDir "download"
New-Item -ItemType Directory -Force -Path $dl | Out-Null
$ProgressPreference = "SilentlyContinue"
Get-Pinned $XrayUrl $XraySha256 (Join-Path $dl "xray.zip")
Get-Pinned $WintunUrl $WintunSha256 (Join-Path $dl "wintun.zip")
Expand-Archive -Path (Join-Path $dl "xray.zip") -DestinationPath (Join-Path $dl "xray") -Force
Expand-Archive -Path (Join-Path $dl "wintun.zip") -DestinationPath (Join-Path $dl "wintun") -Force
$xrayExe = Join-Path $distDir "xray-windows-amd64.exe"
Copy-Item (Join-Path $dl "xray\xray.exe") $xrayExe
Copy-Item $xrayExe (Join-Path $stage "xray.exe")
Copy-Item (Join-Path $dl "wintun\wintun\bin\amd64\wintun.dll") (Join-Path $stage "wintun.dll")
Remove-Item -Recurse -Force $dl

Write-Host "==> Building the installer with Inno Setup..."
$iscc = @(
    (Get-Command iscc -ErrorAction SilentlyContinue).Source,
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
) | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
if (-not $iscc) {
    throw "Inno Setup 6 not found (winget install JRSoftware.InnoSetup)"
}
$iss = Join-Path $v3Root "installer\charon.iss"
& $iscc "/DMyAppVersion=$Version" "/DSourceDir=$stage" "/O$distDir" "/Q" $iss
Assert-Ok "iscc"
$installerPath = Join-Path $distDir "Charon-Setup-$Version.exe"
if (-not (Test-Path $installerPath)) {
    throw "iscc did not write $installerPath"
}
Remove-Item -Recurse -Force $stage

$signExe = Join-Path $distDir "charon-sign.exe"
$manifestPath = Join-Path $distDir "manifest.json"
Write-Host "==> Generating release manifest.json..."
& $signExe manifest `
    -version $Version -min-version $MinVersion -sequence "$Sequence" -commit $commit `
    -core-version $XrayVersion -core-file $xrayExe -out $manifestPath `
    -artifact "windows-amd64:app:$installerPath" `
    -artifact "windows-amd64:core:$xrayExe"
Assert-Ok "charon-sign manifest"

if ($SignKeyPath -ne "" -and (Test-Path $SignKeyPath)) {
    Write-Host "==> Signing manifest.json with the offline key..."
    & $signExe sign -key $SignKeyPath -in $manifestPath
    Assert-Ok "charon-sign sign"
}

Write-Host "==> Release artifacts packaged in $distDir"
