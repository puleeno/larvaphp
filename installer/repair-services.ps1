# Repairs / re-creates the LarvaPHP Windows services from a build output
# directory. Run it from an ELEVATED PowerShell:
#
#   .\repair-services.ps1                      # uses ..\target\release
#   .\repair-services.ps1 -SourceDir ..\target\debug
#
# What it does:
#   1. Copies larva-php-panel.exe and larva-php.exe into the install dir.
#   2. Re-creates the "LarvaPHP Panel" service. The service left behind by
#      older installers has a corrupted ImagePath (the executable path is
#      wrapped in backticks instead of quotes, so SCM looks for "C:\Program").
#   3. Registers the "LarvaPHP" main-server service, which was never created
#      by those installers.
#   4. Starts both services and prints their state.
#
# Afterwards:  net start "LarvaPHP Panel"   /   net stop "LarvaPHP Panel"
#              net start "LarvaPHP"         /   net stop "LarvaPHP"

param(
    # Directory containing the freshly built binaries.
    [string]$SourceDir = (Join-Path $PSScriptRoot "..\target\release"),
    # Installation directory (must match the service ImagePaths).
    [string]$InstallDir = "$env:ProgramFiles\LarvaPHP"
)

$ErrorActionPreference = "Stop"

# ---------------------------------------------------------------
# Must run elevated: services live under HKLM and files under Program Files.
# ---------------------------------------------------------------
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = New-Object Security.Principal.WindowsPrincipal($identity)
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Write-Host "This script needs an elevated PowerShell." -ForegroundColor Red
    Write-Host "Right-click PowerShell -> 'Run as administrator', then re-run it." -ForegroundColor Yellow
    exit 1
}

$SourceDir = (Resolve-Path $SourceDir).Path
$panelExe = Join-Path $InstallDir "larva-php-panel.exe"
$mainExe = Join-Path $InstallDir "larva-php.exe"

foreach ($exe in @("larva-php-panel.exe", "larva-php.exe")) {
    if (-not (Test-Path (Join-Path $SourceDir $exe))) {
        Write-Host "Missing $SourceDir\$exe - build it first, e.g.:" -ForegroundColor Red
        Write-Host "  powershell -ExecutionPolicy Bypass -File .\build.ps1 build --release -p larva-php -p larva-php-panel --bins" -ForegroundColor Yellow
        exit 1
    }
}

Write-Host "Source : $SourceDir" -ForegroundColor Cyan
Write-Host "Install: $InstallDir" -ForegroundColor Cyan

# ---------------------------------------------------------------
# 1. Stop and remove whatever service entries exist (including the
#    corrupted one created by older installers).
# ---------------------------------------------------------------
foreach ($svc in @("LarvaPHP Panel", "LarvaPHP")) {
    & sc.exe stop $svc 2>$null | Out-Null
    & sc.exe delete $svc 2>$null | Out-Null
}
# `sc delete` marks the key for deletion; give SCM a moment before re-creating.
Start-Sleep -Seconds 2

# ---------------------------------------------------------------
# 2. Copy the new binaries and make sure the directories exist.
# ---------------------------------------------------------------
New-Item -ItemType Directory -Force -Path `
    $InstallDir, "$InstallDir\data", "$InstallDir\logs", "$InstallDir\config", "$InstallDir\sites\default" | Out-Null

Copy-Item (Join-Path $SourceDir "larva-php-panel.exe") $panelExe -Force
Copy-Item (Join-Path $SourceDir "larva-php.exe") $mainExe -Force
Write-Host "Copied binaries to $InstallDir" -ForegroundColor Green

# Default document root for the main service (it refuses to start without --root).
$defaultIndex = Join-Path $InstallDir "sites\default\index.php"
if (-not (Test-Path $defaultIndex)) {
    Set-Content -Path $defaultIndex -Value @'
<?php
// Default LarvaPHP site. Replace with your application, or manage
// sites from the panel at http://<host>:9000/
phpinfo();
'@
}

# ---------------------------------------------------------------
# 3. (Re-)create the services.
#
# New-Service passes -BinaryPathName to the SCM verbatim, so the exe path
# and every path-valued argument are simply quoted here; no escaping games
# (sc.exe would parse the value itself and strip/mangle the quotes).
# ---------------------------------------------------------------
$panelArgs = "`"$panelExe`" --addr 0.0.0.0:9000 --db `"$InstallDir\data\larva-panel.db`""
$mainArgs = "`"$mainExe`" --root `"$InstallDir\sites\default`" --addr 0.0.0.0:80"

New-Service -Name "LarvaPHP Panel" `
    -BinaryPathName $panelArgs `
    -DisplayName "LarvaPHP Web Control Panel" `
    -StartupType Automatic `
    -Description "LarvaPHP v2 Web Control Panel - CyberPanel/OpenLiteSpeed style GUI" | Out-Null
Write-Host "Created service: LarvaPHP Panel" -ForegroundColor Green

New-Service -Name "LarvaPHP" `
    -BinaryPathName $mainArgs `
    -DisplayName "LarvaPHP Web Server" `
    -StartupType Automatic `
    -Description "LarvaPHP v2 - Modern PHP application server written in Rust" | Out-Null
Write-Host "Created service: LarvaPHP" -ForegroundColor Green

# Restart on failure (5 s apart, three times), reset the counter daily.
& sc.exe failure "LarvaPHP Panel" actions= restart/5000/restart/5000/restart/5000 reset= 86400 | Out-Null
& sc.exe failure "LarvaPHP" actions= restart/5000/restart/5000/restart/5000 reset= 86400 | Out-Null

# ---------------------------------------------------------------
# 4. Start both and show the result.
# ---------------------------------------------------------------
$failed = $false
foreach ($svc in @("LarvaPHP Panel", "LarvaPHP")) {
    Write-Host "Starting $svc ..." -ForegroundColor Cyan
    $out = & net start $svc 2>&1 | Out-String
    if ($LASTEXITCODE -eq 0) {
        Write-Host "  started." -ForegroundColor Green
    } else {
        $failed = $true
        Write-Host "  FAILED: $($out.Trim())" -ForegroundColor Red
        Write-Host "  Check the log file in $InstallDir\logs\ and 'Get-EventLog -LogName System -Newest 20'." -ForegroundColor Yellow
    }
}

Write-Host ""
foreach ($svc in @("LarvaPHP Panel", "LarvaPHP")) {
    Write-Host "--- sc query `"$svc`" ---" -ForegroundColor Cyan
    & sc.exe query $svc
}

if ($failed) { exit 1 }
Write-Host "Both services are running." -ForegroundColor Green
