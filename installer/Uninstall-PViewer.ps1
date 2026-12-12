[CmdletBinding(SupportsShouldProcess = $true, ConfirmImpact = 'Medium')]
param(
    [string]$InstallDir = "C:\Program Files\PViewer",
    [switch]$RemoveUserData,
    [switch]$RestoreDotnetBackup
)

$ErrorActionPreference = "Stop"

$extensions = @(
    ".jpg", ".jpeg", ".jpe", ".jfif",
    ".png", ".gif", ".bmp", ".dib", ".rle",
    ".tif", ".tiff", ".webp", ".ico", ".cur",
    ".heic", ".heif", ".avif", ".jxl",
    ".psd", ".tga", ".pcx", ".dds", ".svg",
    ".cr2", ".cr3", ".nef", ".nrw", ".arw", ".dng", ".orf", ".rw2", ".pef", ".raf", ".raw",
    ".jp2", ".j2k", ".pbm", ".pgm", ".ppm", ".qoi", ".exr", ".hdr"
)

$InstallDir = $InstallDir.TrimEnd('\')
$backupDir = "$InstallDir.dotnet-backup"
$isWhatIf = [bool]$WhatIfPreference

$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator
)
if (-not $isWhatIf -and -not $isAdmin) {
    Write-Host "Requesting Administrator privileges via UAC to uninstall PViewer..."
    $argList = "-NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`" -InstallDir `"$InstallDir`""
    if ($RemoveUserData) { $argList += " -RemoveUserData" }
    if ($RestoreDotnetBackup) { $argList += " -RestoreDotnetBackup" }
    $psExe = (Get-Process -Id $PID).Path
    $proc = Start-Process -FilePath $psExe -Verb RunAs -ArgumentList $argList -Wait -PassThru
    exit $proc.ExitCode
}

$timestamp = Get-Date -Format "yyyyMMdd-HHmmss"
$logDir = Join-Path $env:LOCALAPPDATA "PViewer\logs"
$logPath = Join-Path $logDir "uninstall-$timestamp.log"
$utf8NoBom = New-Object System.Text.UTF8Encoding($false)
$script:FileLoggingEnabled = -not $isWhatIf

function Format-SanitizedMessage {
    param([string]$Message)
    if ([string]::IsNullOrEmpty($Message)) { return $Message }
    $out = $Message
    $replacements = @(
        @{ Prefix = $env:TEMP; Token = "%TEMP%" },
        @{ Prefix = $env:LOCALAPPDATA; Token = "%LOCALAPPDATA%" },
        @{ Prefix = $env:APPDATA; Token = "%APPDATA%" },
        @{ Prefix = $env:USERPROFILE; Token = "%USERPROFILE%" }
    ) | Where-Object { -not [string]::IsNullOrWhiteSpace($_.Prefix) } |
        Sort-Object { $_.Prefix.Length } -Descending

    foreach ($r in $replacements) {
        $pattern = [regex]::Escape($r.Prefix.TrimEnd('\'))
        $out = [regex]::Replace($out, $pattern, $r.Token, [System.Text.RegularExpressions.RegexOptions]::IgnoreCase)
    }
    return $out
}

function Write-UninstallLog {
    param(
        [string]$Message,
        [string]$Level = "INF"
    )
    $clean = Format-SanitizedMessage -Message $Message
    Write-Host $clean
    if ($script:FileLoggingEnabled) {
        if (-not (Test-Path -LiteralPath $logDir)) {
            New-Item -ItemType Directory -Force -Path $logDir | Out-Null
        }
        $ts = (Get-Date).ToString("yyyy-MM-dd HH:mm:ss.fff zzz")
        $line = "$ts [$Level] $clean"
        [System.IO.File]::AppendAllText($logPath, $line + [Environment]::NewLine, $utf8NoBom)
    }
}

function Invoke-ShellAssocNotify {
    if ($PSCmdlet.ShouldProcess("Windows Shell", "Call SHChangeNotify(SHCNE_ASSOCCHANGED)")) {
        if (-not ("PViewerShellNotifyUninstall" -as [type])) {
            Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class PViewerShellNotifyUninstall {
    [DllImport("shell32.dll")]
    public static extern void SHChangeNotify(int wEventId, uint uFlags, IntPtr dwItem1, IntPtr dwItem2);
}
"@
        }
        [PViewerShellNotifyUninstall]::SHChangeNotify(0x08000000, 0x0000, [IntPtr]::Zero, [IntPtr]::Zero)
    }
}

function Remove-RegistryKeyIfExists {
    param([string]$Path)
    if (Test-Path -LiteralPath $Path) {
        if ($PSCmdlet.ShouldProcess($Path, "Remove registry key")) {
            Remove-Item -LiteralPath $Path -Recurse -Force
        }
    }
}

function Remove-RegistryValueIfExists {
    param(
        [string]$Path,
        [string]$Name
    )
    $key = Get-Item -LiteralPath $Path -ErrorAction SilentlyContinue
    if ($null -ne $key -and ($key.GetValueNames() -contains $Name)) {
        if ($PSCmdlet.ShouldProcess("$Path [$Name]", "Remove registry value")) {
            Remove-ItemProperty -LiteralPath $Path -Name $Name -Force
        }
    }
}

if ($RestoreDotnetBackup) {
    if (-not (Test-Path -LiteralPath $backupDir -PathType Container)) {
        throw "Rollback failed: backup directory '$backupDir' does not exist."
    }

    if ($isWhatIf) {
        $null = $PSCmdlet.ShouldProcess("%LOCALAPPDATA%\PViewer\logs\uninstall-$timestamp.log", "Write sanitized rollback log")
    }
    Write-UninstallLog "=== Rolling back PViewer from '$backupDir' to '$InstallDir' ==="

    $runningProcs = @(Get-Process -Name "PViewer" -ErrorAction SilentlyContinue)
    if ($runningProcs.Count -gt 0) {
        if ($PSCmdlet.ShouldProcess("Process 'PViewer' ($($runningProcs.Count) instance(s))", "Stop running process")) {
            $runningProcs | Stop-Process -Force -ErrorAction SilentlyContinue
            Start-Sleep -Milliseconds 300
        }
    }

    # Avoid holding a working-directory lock inside $InstallDir
    $currentPath = $PWD.ProviderPath.TrimEnd('\')
    if ($currentPath.StartsWith($InstallDir, [System.StringComparison]::OrdinalIgnoreCase)) {
        Set-Location -LiteralPath $env:SystemRoot
    }

    if (Test-Path -LiteralPath $InstallDir) {
        if ($PSCmdlet.ShouldProcess($InstallDir, "Remove current Rust installation directory")) {
            Remove-Item -LiteralPath $InstallDir -Recurse -Force
        }
    }

    if ($PSCmdlet.ShouldProcess($backupDir, "Restore .NET backup to '$InstallDir'")) {
        Move-Item -LiteralPath $backupDir -Destination $InstallDir -Force
    }

    $uninstallKey = "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PViewer"
    if (Test-Path -LiteralPath $uninstallKey) {
        $measureDir = if ($isWhatIf) { $backupDir } else { $InstallDir }
        $restoredBytes = (Get-ChildItem -LiteralPath $measureDir -Recurse -File | Measure-Object -Property Length -Sum).Sum
        if ($null -eq $restoredBytes) { $restoredBytes = 0 }
        $restoredKb = [int][Math]::Max(1, [Math]::Round($restoredBytes / 1024.0))
        if ($PSCmdlet.ShouldProcess("$uninstallKey [EstimatedSize]", "Update EstimatedSize DWord = $restoredKb")) {
            Set-ItemProperty -LiteralPath $uninstallKey -Name "EstimatedSize" -Value $restoredKb -Type DWord
        }
    } else {
        Write-UninstallLog "Registry Uninstall key was not present; run the legacy .NET installer if file associations need re-registration." "WRN"
    }

    Invoke-ShellAssocNotify
    Write-UninstallLog "=== Rollback to .NET backup complete ==="
    return
}

if ($isWhatIf) {
    $null = $PSCmdlet.ShouldProcess("%LOCALAPPDATA%\PViewer\logs\uninstall-$timestamp.log", "Write sanitized uninstall log")
}

Write-UninstallLog "=== Uninstalling PViewer ==="

# 1. Stop any running PViewer instances
$runningProcs = @(Get-Process -Name "PViewer" -ErrorAction SilentlyContinue)
if ($runningProcs.Count -gt 0) {
    if ($PSCmdlet.ShouldProcess("Process 'PViewer' ($($runningProcs.Count) instance(s))", "Stop running process")) {
        $runningProcs | Stop-Process -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 300
    }
}

# 2. Remove Start Menu shortcuts
$commonStartMenu = [Environment]::GetFolderPath([Environment+SpecialFolder]::CommonPrograms)
$lnkPath = Join-Path $commonStartMenu "PViewer.lnk"
if (Test-Path -LiteralPath $lnkPath) {
    if ($PSCmdlet.ShouldProcess($lnkPath, "Remove Start Menu shortcut")) {
        Remove-Item -LiteralPath $lnkPath -Force
    }
}

$userLnkPath = Join-Path ([Environment]::GetFolderPath([Environment+SpecialFolder]::Programs)) "PViewer.lnk"
if (Test-Path -LiteralPath $userLnkPath) {
    if ($PSCmdlet.ShouldProcess($userLnkPath, "Remove per-user Start Menu shortcut")) {
        Remove-Item -LiteralPath $userLnkPath -Force
    }
}

# 3. Remove PViewer registry keys and values (PRD Section 9.1)
Remove-RegistryKeyIfExists -Path "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PViewer"
Remove-RegistryKeyIfExists -Path "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\PViewer.exe"
Remove-RegistryKeyIfExists -Path "HKLM:\SOFTWARE\PViewer"
Remove-RegistryValueIfExists -Path "HKLM:\SOFTWARE\RegisteredApplications" -Name "PViewer"
Remove-RegistryKeyIfExists -Path "HKLM:\SOFTWARE\Classes\Applications\PViewer.exe"

$removedProgIds = New-Object System.Collections.Generic.HashSet[string]([System.StringComparer]::OrdinalIgnoreCase)
foreach ($ext in $extensions) {
    $cleanExt = $ext.TrimStart('.').ToLowerInvariant()
    $progId = "PViewer.$cleanExt"
    $null = $removedProgIds.Add($progId)

    Remove-RegistryKeyIfExists -Path "HKLM:\SOFTWARE\Classes\$progId"
    # Only remove the PViewer.<ext> value; never delete the <.ext> or OpenWithProgids key itself.
    Remove-RegistryValueIfExists -Path "HKLM:\SOFTWARE\Classes\$ext\OpenWithProgids" -Name $progId
    Remove-RegistryValueIfExists -Path "HKCU:\Software\Classes\$ext\OpenWithProgids" -Name $progId
}

# Also remove any extra HKLM\SOFTWARE\Classes\PViewer.* ProgID keys if present
$extraProgKeys = @(Get-ChildItem -Path "HKLM:\SOFTWARE\Classes" -ErrorAction SilentlyContinue |
    Where-Object { $_.PSChildName -like "PViewer.*" -and -not $removedProgIds.Contains($_.PSChildName) })
foreach ($k in $extraProgKeys) {
    Remove-RegistryKeyIfExists -Path $k.PSPath
}

# 4. Remove installation directory (preserve .dotnet-backup)
$currentPath = $PWD.ProviderPath.TrimEnd('\')
if ($currentPath.StartsWith($InstallDir, [System.StringComparison]::OrdinalIgnoreCase)) {
    Set-Location -LiteralPath $env:SystemRoot
}

if (Test-Path -LiteralPath $InstallDir) {
    if ($PSCmdlet.ShouldProcess($InstallDir, "Remove installation directory")) {
        Remove-Item -LiteralPath $InstallDir -Recurse -Force
    }
}

if (Test-Path -LiteralPath $backupDir) {
    Write-UninstallLog "Preserved .NET backup at '$backupDir'. Use -RestoreDotnetBackup to roll back."
}

# 5. Optionally remove user data directory (%LOCALAPPDATA%\PViewer)
if ($RemoveUserData) {
    $userDataDir = Join-Path $env:LOCALAPPDATA "PViewer"
    if (Test-Path -LiteralPath $userDataDir) {
        $script:FileLoggingEnabled = $false
        if ($PSCmdlet.ShouldProcess("%LOCALAPPDATA%\PViewer", "Remove user data directory")) {
            Remove-Item -LiteralPath $userDataDir -Recurse -Force
        }
    }
}

# 6. Notify Windows Shell
Invoke-ShellAssocNotify

Write-UninstallLog "=== PViewer Uninstall Complete ==="
