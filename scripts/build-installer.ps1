# Builds the release binaries and packs them into dist\usage-meter-setup-<version>.exe.
# Needs Inno Setup 6 (winget install JRSoftware.InnoSetup).
#
#   powershell -ExecutionPolicy Bypass -File scripts\build-installer.ps1 [-SkipBuild]

param(
    [switch]$SkipBuild
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

# Version from the root package's Cargo.toml.
$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
if (-not $version) { throw 'version not found in Cargo.toml' }

if (-not $SkipBuild) {
    cargo build --release --workspace
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }
}

# Honors a build.target-dir override from .cargo/config.toml.
$targetDir = (cargo metadata --format-version 1 --no-deps | ConvertFrom-Json).target_directory
$binDir = Join-Path $targetDir 'release'
foreach ($exe in 'usage-meter.exe', 'usage-meter-settings.exe') {
    if (-not (Test-Path (Join-Path $binDir $exe))) { throw "$exe not found in $binDir" }
}

$iscc = @(
    (Get-Command ISCC.exe -ErrorAction SilentlyContinue).Source,
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe"
) | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
if (-not $iscc) { throw 'ISCC.exe not found. Install Inno Setup 6: winget install JRSoftware.InnoSetup' }

& $iscc /Q "/DAppVersion=$version" "/DBinDir=$binDir" installer\usage-meter.iss
if ($LASTEXITCODE -ne 0) { throw "ISCC failed ($LASTEXITCODE)" }

Write-Host "Installer: $(Join-Path $root "dist\usage-meter-setup-$version.exe")"
