# install.ps1 - install ets2_xmas_portal plugin DLL and (optionally) the companion mod.
#
# Usage:
#   .\install.ps1 -GameDir <path> [-ModDir <path>] [-Companion] [-DryRun]
#
# Exit codes: 0 ok, 2 parameter error, 3 game running, 4 target dir missing, 5 hash mismatch.
# ASCII-only on purpose so Windows PowerShell 5.1 parses it regardless of console codepage.

[CmdletBinding()]
param(
    [Parameter(Mandatory = $false)]
    [string]$GameDir,
    [string]$ModDir,
    [switch]$Companion,
    [switch]$DryRun
)

$ErrorActionPreference = 'Stop'

function Fail([int]$code, [string]$message) {
    [Console]::Error.WriteLine($message)
    exit $code
}

$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$sourceDll = Join-Path $scriptDir 'ets2_xmas_portal.dll'
$sourceHashFile = Join-Path $scriptDir 'ets2_xmas_portal.dll.sha256'
$companionZip = Join-Path $scriptDir 'companion\ets2_xmas_portal_companion.zip'
$pluginFolderName = 'ets2_xmas_portal'

if ([string]::IsNullOrWhiteSpace($GameDir)) {
    Fail 2 'GameDir is required.'
}
if (-not (Test-Path $sourceDll)) {
    Fail 2 "Source DLL not found: $sourceDll"
}

# 1) Refuse to install while the game is running (its DLL is locked and unsafe to swap).
$running = Get-Process -Name 'eurotrucks2' -ErrorAction SilentlyContinue
if ($null -ne $running) {
    Fail 3 'Euro Truck Simulator 2 is running. Close the game before installing.'
}

# 2) Target plugins dir must exist.
$pluginsDir = Join-Path $GameDir 'bin\win_x64\plugins'
if (-not (Test-Path $pluginsDir)) {
    Fail 4 "Plugins dir not found: $pluginsDir"
}

# 3) Verify the source DLL against its recorded SHA-256 (a corrupted dist DLL fails here).
$sourceHash = (Get-FileHash -Algorithm SHA256 -Path $sourceDll).Hash.ToLower()
$expectedHash = $null
if (Test-Path $sourceHashFile) {
    $expectedHash = ((Get-Content -Path $sourceHashFile -TotalCount 1) -split '\s+')[0].Trim().ToLower()
    if ($sourceHash -ne $expectedHash) {
        Fail 5 "Source DLL hash mismatch. expected=$expectedHash actual=$sourceHash"
    }
}

$targetDll = Join-Path $pluginsDir 'ets2_xmas_portal.dll'
$logDir = Join-Path $pluginsDir $pluginFolderName
$dataTarget = Join-Path $logDir 'data'
$timestamp = Get-Date -Format 'yyyyMMdd_HHmmss'
$backupDir = Join-Path $pluginsDir ('.backup\' + $timestamp)

# Resolve the plugin data dir to ship: prefer <scriptDir>\data, else <scriptDir>\..\data
# (the crate's data\ folder is a sibling of dist\). The plugin loads it at runtime from
# <DLL dir>\ets2_xmas_portal\data (see src\paths.rs), so it must land under $logDir.
$dataSource = $null
foreach ($candidate in @((Join-Path $scriptDir 'data'), (Join-Path (Split-Path -Parent $scriptDir) 'data'))) {
    if (Test-Path (Join-Path $candidate 'portal-map.json')) { $dataSource = $candidate; break }
}
if ($null -eq $dataSource) {
    Fail 2 'Plugin data dir not found (expected portal-map.json under dist\data or ..\data).'
}

if ($DryRun) {
    Write-Host "[DryRun] Would install plugin:"
    Write-Host "  source    : $sourceDll ($sourceHash)"
    Write-Host "  target    : $targetDll"
    Write-Host "  backup dir: $backupDir"
    Write-Host "  data      : $dataSource -> $dataTarget (-Recurse)"
    if ($Companion) {
        $dryMod = if ($ModDir) { $ModDir } else { 'mod (ModDir not set)' }
        Write-Host "  companion : $companionZip -> $dryMod"
    }
    Write-Host "[DryRun] No files written."
    exit 0
}

# 4) Back up an existing same-named target before overwriting (keeps user logs).
if (Test-Path $targetDll) {
    New-Item -ItemType Directory -Force -Path $backupDir | Out-Null
    Copy-Item -Path $targetDll -Destination (Join-Path $backupDir 'ets2_xmas_portal.dll') -Force
}

# 5) Copy the DLL and verify target == expected.
Copy-Item -Path $sourceDll -Destination $targetDll -Force
$targetHash = (Get-FileHash -Algorithm SHA256 -Path $targetDll).Hash.ToLower()
$reference = if ($expectedHash) { $expectedHash } else { $sourceHash }
if ($targetHash -ne $reference) {
    Fail 5 "Target DLL hash mismatch after copy. expected=$reference actual=$targetHash"
}
Write-Host "Installed plugin DLL: $targetDll"
Write-Host "  sha256=$targetHash"

# 5b) Copy the plugin data\ directory next to the DLL's plugin folder. The plugin reads
#     these JSON files at runtime from <DLL dir>\ets2_xmas_portal\data. Copy-Item
#     -Recurse -Force overwrites existing files, so re-running is idempotent.
New-Item -ItemType Directory -Force -Path $dataTarget | Out-Null
Copy-Item -Path (Join-Path $dataSource '*') -Destination $dataTarget -Recurse -Force
$dataFiles = @('portal-map.json', 'ui-patch.json')
foreach ($f in $dataFiles) {
    if (-not (Test-Path (Join-Path $dataTarget $f))) {
        Fail 2 "Data file missing after copy: $(Join-Path $dataTarget $f)"
    }
}
Write-Host "Installed plugin data: $dataTarget ($($dataFiles -join ', '))"

# 6) Optionally install the companion mod zip.
if ($Companion) {
    if (-not (Test-Path $companionZip)) {
        Fail 2 "Companion zip not found: $companionZip"
    }
    if ([string]::IsNullOrWhiteSpace($ModDir)) {
        Fail 2 'Companion requested but ModDir not provided.'
    }
    if (-not (Test-Path $ModDir)) {
        Fail 4 "Mod dir not found: $ModDir"
    }
    $companionTarget = Join-Path $ModDir 'ets2_xmas_portal_companion.zip'
    if (Test-Path $companionTarget) {
        New-Item -ItemType Directory -Force -Path $backupDir | Out-Null
        Copy-Item -Path $companionTarget -Destination (Join-Path $backupDir 'ets2_xmas_portal_companion.zip') -Force
    }
    Copy-Item -Path $companionZip -Destination $companionTarget -Force
    $companionHash = (Get-FileHash -Algorithm SHA256 -Path $companionTarget).Hash.ToLower()
    Write-Host "Installed companion mod: $companionTarget"
    Write-Host "  sha256=$companionHash"
}

Write-Host 'Install complete.'
exit 0
