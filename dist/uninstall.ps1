# uninstall.ps1 - remove ets2_xmas_portal plugin DLL, companion mod, and plugin log dir.
#
# Usage:
#   .\uninstall.ps1 -GameDir <path> [-ModDir <path>] [-DryRun]
#
# Removes ONLY our plugin's files. Never touches other plugins (e.g. ets2la_plugin.dll)
# or the player profiles/saves. Exit codes: 0 ok, 2 parameter error, 4 target dir missing.
# ASCII-only on purpose for Windows PowerShell 5.1.

[CmdletBinding()]
param(
    [Parameter(Mandatory = $false)]
    [string]$GameDir,
    [string]$ModDir,
    [switch]$DryRun
)

$ErrorActionPreference = 'Stop'

function Fail([int]$code, [string]$message) {
    [Console]::Error.WriteLine($message)
    exit $code
}

$pluginFolderName = 'ets2_xmas_portal'

if ([string]::IsNullOrWhiteSpace($GameDir)) {
    Fail 2 'GameDir is required.'
}
$pluginsDir = Join-Path $GameDir 'bin\win_x64\plugins'
if (-not (Test-Path $pluginsDir)) {
    Fail 4 "Plugins dir not found: $pluginsDir"
}

$targetDll = Join-Path $pluginsDir 'ets2_xmas_portal.dll'
$logDir = Join-Path $pluginsDir $pluginFolderName
$dataDir = Join-Path $logDir 'data'

$removed = @()

if ($DryRun) {
    foreach ($p in @($targetDll, $dataDir, $logDir)) {
        if (Test-Path $p) { Write-Host "[DryRun] Would remove: $p" }
    }
    if ($ModDir) {
        $c = Join-Path $ModDir 'ets2_xmas_portal_companion.zip'
        if (Test-Path $c) { Write-Host "[DryRun] Would remove: $c" }
    }
    Write-Host '[DryRun] No files removed.'
    exit 0
}

if (Test-Path $targetDll) {
    Remove-Item -Path $targetDll -Force
    $removed += $targetDll
}
# Remove the plugin data\ directory (runtime JSON the plugin reads) explicitly, then the
# plugin dir itself (which holds the log). Both live under our own plugin folder, so other
# plugins in bin\win_x64\plugins are never touched.
if (Test-Path $dataDir) {
    Remove-Item -Path $dataDir -Recurse -Force
    $removed += $dataDir
}
if (Test-Path $logDir) {
    Remove-Item -Path $logDir -Recurse -Force
    $removed += $logDir
}
if ($ModDir) {
    $companionTarget = Join-Path $ModDir 'ets2_xmas_portal_companion.zip'
    if (Test-Path $companionTarget) {
        Remove-Item -Path $companionTarget -Force
        $removed += $companionTarget
    }
}

if ($removed.Count -eq 0) {
    Write-Host 'Nothing to remove (already clean).'
} else {
    foreach ($r in $removed) { Write-Host "Removed: $r" }
}
Write-Host 'Uninstall complete. Other plugins and profiles left untouched.'
exit 0
