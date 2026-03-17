#Requires -Version 5.1
<#
.SYNOPSIS
    Zero-touch cortex-remote fleet daemon installer for Windows.

.DESCRIPTION
    Downloads the cortex-remote binary from GitHub Releases, installs it under
    C:\Program Files\Cortex\, and registers it as a Windows Service that starts
    automatically at boot.

    Must be run as Administrator (the script self-elevates if needed).

.PARAMETER HubHost
    Hostname or IP of the cortex-mcp hub WebSocket server. Default: hub

.PARAMETER HubPort
    WebSocket port on the hub. Default: 9100

.PARAMETER NodeName
    Identifier for this node in the fleet. Default: current machine hostname.

.PARAMETER InstallDir
    Directory where the binary is placed. Default: C:\Program Files\Cortex

.PARAMETER Version
    GitHub release tag to download (e.g. "v0.3.0"). Default: latest

.PARAMETER SkipService
    Install the binary only; skip Windows Service creation.

.EXAMPLE
    .\install_remote.ps1 -HubHost 10.0.0.5

.EXAMPLE
    .\install_remote.ps1 -HubHost mybox.local -HubPort 9100 -Version v0.3.0
#>

[CmdletBinding()]
param(
    [string]$HubHost    = "hub",
    [string]$HubPort    = "9100",
    [string]$NodeName   = $env:COMPUTERNAME,
    [string]$InstallDir = "C:\Program Files\Cortex",
    [string]$Version    = "latest",
    [switch]$SkipService
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

# ── helpers ───────────────────────────────────────────────────────────────────
function Write-Ok   { param($Msg) Write-Host "[ok]    $Msg" -ForegroundColor Green  }
function Write-Info { param($Msg) Write-Host "[info]  $Msg" -ForegroundColor Cyan   }
function Write-Warn { param($Msg) Write-Host "[warn]  $Msg" -ForegroundColor Yellow }
function Write-Fail { param($Msg) Write-Host "[error] $Msg" -ForegroundColor Red; exit 1 }
function Write-Banner { param($Msg) Write-Host "`n=== $Msg ===" -ForegroundColor Cyan }

# ── elevation guard ───────────────────────────────────────────────────────────
$currentPrincipal = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
$isAdmin = $currentPrincipal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)

if (-not $isAdmin) {
    Write-Info "Relaunching as Administrator …"
    $argList = @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File", $PSCommandPath)
    $argList += @("-HubHost", $HubHost, "-HubPort", $HubPort, "-NodeName", $NodeName)
    $argList += @("-InstallDir", $InstallDir, "-Version", $Version)
    if ($SkipService) { $argList += "-SkipService" }
    Start-Process -FilePath "powershell.exe" -ArgumentList $argList -Verb RunAs -Wait
    exit $LASTEXITCODE
}

# ── constants ─────────────────────────────────────────────────────────────────
$GithubOrg  = "cortex-works"
$GithubRepo = "cortex-works"
$BinaryName = "cortex-remote.exe"
$ServiceName = "CortexRemote"
$Arch = if ([Environment]::Is64BitOperatingSystem) { "x86_64" } else { "aarch64" }
$Triple = "${Arch}-pc-windows-gnullvm"

# ── download URL ──────────────────────────────────────────────────────────────
if ($Version -eq "latest") {
    $ReleaseBase = "https://github.com/$GithubOrg/$GithubRepo/releases/latest/download"
} else {
    $ReleaseBase = "https://github.com/$GithubOrg/$GithubRepo/releases/download/$Version"
}

$ArchiveName = "cortex-remote-${Triple}.zip"
$DownloadUrl = "$ReleaseBase/$ArchiveName"

Write-Banner "cortex-remote fleet daemon installer (Windows)"
Write-Info "Platform : Windows / $Arch ($Triple)"
Write-Info "Hub      : ${HubHost}:${HubPort}"
Write-Info "Node     : $NodeName"
Write-Info "Dest     : $InstallDir\$BinaryName"

# ── download ──────────────────────────────────────────────────────────────────
$TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ([System.IO.Path]::GetRandomFileName())
New-Item -ItemType Directory -Path $TmpDir -Force | Out-Null

$ArchivePath = Join-Path $TmpDir $ArchiveName

Write-Info "Downloading $DownloadUrl …"
try {
    $ProgressPreference = "SilentlyContinue"
    Invoke-WebRequest -Uri $DownloadUrl -OutFile $ArchivePath -UseBasicParsing -TimeoutSec 120
} catch {
    Write-Fail "Download failed: $_"
}

# ── extract ───────────────────────────────────────────────────────────────────
Expand-Archive -Path $ArchivePath -DestinationPath $TmpDir -Force

$ExtractedBin = Get-ChildItem -Path $TmpDir -Filter "cortex-remote.exe" -Recurse | Select-Object -First 1
if (-not $ExtractedBin) {
    Write-Fail "cortex-remote.exe not found in downloaded archive."
}

# ── install binary ────────────────────────────────────────────────────────────
if (-not (Test-Path $InstallDir)) {
    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
}

$BinDest = Join-Path $InstallDir $BinaryName
Copy-Item -Path $ExtractedBin.FullName -Destination $BinDest -Force
Write-Ok "Installed $BinDest"

# ── cleanup temp ──────────────────────────────────────────────────────────────
Remove-Item -Path $TmpDir -Recurse -Force -ErrorAction SilentlyContinue

if ($SkipService) {
    Write-Ok "Skipping service setup (–SkipService)."
    exit 0
}

# ── Windows Service ───────────────────────────────────────────────────────────
$BinArgs = "--hub-host `"$HubHost`" --hub-port `"$HubPort`" --node-name `"$NodeName`""
$BinPath = "`"$BinDest`" $BinArgs"

# Remove existing service if present
$existing = Get-Service -Name $ServiceName -ErrorAction SilentlyContinue
if ($existing) {
    Write-Info "Stopping and removing existing $ServiceName service …"
    if ($existing.Status -eq "Running") {
        Stop-Service -Name $ServiceName -Force
    }
    & sc.exe delete $ServiceName | Out-Null
    Start-Sleep -Seconds 2
}

# Create new service
Write-Info "Registering Windows Service '$ServiceName' …"
New-Service `
    -Name        $ServiceName `
    -BinaryPathName $BinPath `
    -DisplayName "Cortex Remote Fleet Node" `
    -Description "cortex-remote fleet daemon — connects this node to the cortex-mcp hub at ${HubHost}:${HubPort}" `
    -StartupType Automatic | Out-Null

# Configure failure recovery: restart after 5 s, three times
& sc.exe failure $ServiceName reset= 86400 actions= restart/5000/restart/5000/restart/5000 | Out-Null

Start-Service -Name $ServiceName
$svc = Get-Service -Name $ServiceName
Write-Ok "Service '$ServiceName' is $($svc.Status)."

Write-Banner "Installation complete"
Write-Info "Binary  : $BinDest"
Write-Info "Hub     : ${HubHost}:${HubPort}"
Write-Info "Node ID : $NodeName"
Write-Info "Status  : Get-Service CortexRemote"
Write-Info "Logs    : Get-EventLog -LogName Application -Source CortexRemote -Newest 50"
