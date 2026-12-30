# Build Windows executables (CLI + GUI).
# Outputs:
#   target\release\winnavi-cli.exe
#   target\release\WinNavi.exe

$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

Write-Host "Building WinNavi (CLI + GUI)..." -ForegroundColor Cyan
& "$PSScriptRoot\build-release.ps1"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$cli = Join-Path $PSScriptRoot "target\release\winnavi-cli.exe"
$gui = Join-Path $PSScriptRoot "target\release\WinNavi.exe"
Write-Host "OK:" -ForegroundColor Green
Get-Item $cli, $gui | Format-Table Name, Length, LastWriteTime -AutoSize
