# Builds libxray.so (arm64) into android/app/src/main/jniLibs. Run from PowerShell.
# -checklinkname=0: a quic-go dependency of Xray uses go:linkname that newer Go refuses.
param([string]$Ndk = "$env:ANDROID_HOME\ndk\28.2.13676358")
$ErrorActionPreference = "Stop"
$out = Join-Path $PSScriptRoot "..\android\app\src\main\jniLibs\arm64-v8a\libxray.so"
New-Item -ItemType Directory -Force (Split-Path $out) | Out-Null
$env:GOOS = "android"; $env:GOARCH = "arm64"; $env:CGO_ENABLED = "1"
$env:CC = "$Ndk\toolchains\llvm\prebuilt\windows-x86_64\bin\aarch64-linux-android24-clang.cmd"
Push-Location $PSScriptRoot
try {
    go build -buildmode=c-shared -trimpath "-ldflags=-checklinkname=0 -s -w" -o $out .
    if ($LASTEXITCODE -ne 0) { throw "go build failed ($LASTEXITCODE)" }
    Remove-Item ([IO.Path]::ChangeExtension($out, ".h")) -ErrorAction SilentlyContinue
    "built $out ($([math]::Round((Get-Item $out).Length / 1MB, 1)) MB)"
} finally { Pop-Location }
