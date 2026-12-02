# SPDX-License-Identifier: Apache-2.0
<#
.SYNOPSIS
  Builds the Windows app and the terminal app on Windows, in debug, release or both.

.DESCRIPTION
  A PowerShell counterpart to `./build.sh windows` and `./build.sh tui` for Windows hosts without Git Bash.
  Works in Windows PowerShell 5.1 and PowerShell 7. Needs the MSVC Rust toolchain (rustup, cargo) and the
  Rust target for the chosen architecture.

  Outputs go to dist\windows-<arch>-<debug|release>\, the same folders build.sh uses:
    planner-explorer-win.exe   the Windows app
    planner-explorer.exe       the terminal app

.PARAMETER Configuration
  Debug, Release or Both (default: Both).

.PARAMETER Arch
  x64 or arm64 (default: the host's architecture).

.PARAMETER App
  What to build: All (default), Windows (the Windows app only) or Tui (the terminal app only).

.PARAMETER SelfTest
  Run each built exe's self-test after building.

.EXAMPLE
  .\build.ps1
  Builds both apps in debug and release for the host architecture.

.EXAMPLE
  .\build.ps1 -Configuration Release -Arch arm64
  Builds both apps in release for Arm64.

.EXAMPLE
  .\build.ps1 -Configuration Debug -App Windows -SelfTest
  Builds the Windows app in debug and runs its self-test.
#>
[CmdletBinding()]
param(
    [ValidateSet('Debug', 'Release', 'Both')]
    [string]$Configuration = 'Both',

    [ValidateSet('x64', 'arm64')]
    [string]$Arch,

    [ValidateSet('All', 'Windows', 'Tui')]
    [string]$App = 'All',

    [switch]$SelfTest
)

$ErrorActionPreference = 'Stop'
$Root = $PSScriptRoot
Set-Location $Root

function Write-Step([string]$Text) { Write-Host "==> $Text" -ForegroundColor Cyan }

function Stop-Build([string]$Text) {
    Write-Host "error: $Text" -ForegroundColor Red
    exit 1
}

# Runs a native command and stops the build if it fails.
function Invoke-Native([string]$Exe, [string[]]$Arguments) {
    & $Exe @Arguments
    if ($LASTEXITCODE -ne 0) { Stop-Build "$Exe $($Arguments -join ' ') failed (exit code $LASTEXITCODE)" }
}

if ($env:OS -ne 'Windows_NT') { Stop-Build 'build.ps1 is for Windows. On macOS and Linux use ./build.sh.' }

foreach ($tool in 'cargo', 'rustup') {
    if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) {
        Stop-Build "$tool is missing. Install Rust from https://rustup.rs (choose the MSVC toolchain)."
    }
}

if (-not $Arch) {
    # PROCESSOR_ARCHITEW6432 is set when this PowerShell runs emulated (x64 PowerShell on Arm64 Windows).
    $hostArch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
    $Arch = if ($hostArch -eq 'ARM64') { 'arm64' } else { 'x64' }
}
$Triple = if ($Arch -eq 'arm64') { 'aarch64-pc-windows-msvc' } else { 'x86_64-pc-windows-msvc' }

$installed = & rustup target list --installed
if ($installed -notcontains $Triple) {
    Stop-Build "the Rust target $Triple is missing. Install it with:`n  rustup target add $Triple"
}

$profs = switch ($Configuration) {
    'Debug' { @('debug') }
    'Release' { @('release') }
    'Both' { @('debug', 'release') }
}

$packages = @()
if ($App -in 'All', 'Windows') { $packages += @{ Name = 'planner-explorer-win'; Exe = 'planner-explorer-win.exe'; Label = 'Windows app'; SelfTest = @('--selftest') } }
if ($App -in 'All', 'Tui') { $packages += @{ Name = 'planner-explorer-cli'; Exe = 'planner-explorer.exe'; Label = 'terminal app'; SelfTest = @('selftest') } }

$built = @()
foreach ($prof in $profs) {
    $out = Join-Path $Root "dist\windows-$Arch-$prof"
    New-Item -ItemType Directory -Force $out | Out-Null
    foreach ($p in $packages) {
        Write-Step "Building the $($p.Label) for $Triple ($prof)"
        $cargoArgs = @('build', '-p', $p.Name, '--target', $Triple)
        if ($prof -eq 'release') { $cargoArgs += '--release' }
        Invoke-Native 'cargo' $cargoArgs

        $targetDir = Join-Path $Root "target\$Triple\$prof"
        Copy-Item (Join-Path $targetDir $p.Exe) $out -Force
        # The WebView2 loader is linked statically by default; copy it if a build produced one.
        $loader = Join-Path $targetDir 'WebView2Loader.dll'
        if ($p.Name -eq 'planner-explorer-win' -and (Test-Path $loader)) { Copy-Item $loader $out -Force }
        $exePath = Join-Path $out $p.Exe
        Write-Step "Built $exePath"
        $built += @{ Path = $exePath; Label = "$($p.Label) ($prof)"; SelfTest = $p.SelfTest }
    }
}

if ($SelfTest) {
    $failed = @()
    foreach ($b in $built) {
        Write-Step "Self-test: $($b.Label)"
        # The Windows app is a GUI exe: wait for it and print its console output.
        $testArgs = $b.SelfTest
        & $b.Path @testArgs | Out-Host
        if ($LASTEXITCODE -ne 0) { $failed += $b.Label }
    }
    if ($failed.Count -gt 0) { Stop-Build "self-test failed: $($failed -join ', ')" }
    Write-Step 'All self-tests passed'
}

Write-Host ''
Write-Host 'Done:' -ForegroundColor Green
foreach ($b in $built) { Write-Host "  $($b.Path)" }
