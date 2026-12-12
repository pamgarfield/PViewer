[CmdletBinding(SupportsShouldProcess = $true, ConfirmImpact = 'Medium')]
param(
    [string]$SourceDir = "",
    [string]$InstallDir = "C:\Program Files\PViewer",
    [string]$DisplayVersion = "1.0.0",
    # Copy the Visual C++ runtime DLLs next to PViewer.exe even when Windows has a suitable copy.
    [switch]$AppLocalVcRuntime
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

$repoRoot = Split-Path -Path $PSScriptRoot -Parent
if ([string]::IsNullOrWhiteSpace($SourceDir)) {
    $SourceDir = $repoRoot
}
$SourceDir = [System.IO.Path]::GetFullPath($SourceDir).TrimEnd('\')
$InstallDir = $InstallDir.TrimEnd('\')
$isWhatIf = [bool]$WhatIfPreference

# Validate required source artifacts before making changes or elevating
$exeSrc = Join-Path $SourceDir "target\release\PViewer.exe"
$icoSrc = Join-Path $SourceDir "assets\icons\PViewer.ico"
$uninstSrc = Join-Path $SourceDir "installer\Uninstall-PViewer.ps1"

$missingSources = @()
foreach ($req in @(
    @{ Path = $exeSrc; Label = "target\release\PViewer.exe" },
    @{ Path = $icoSrc; Label = "assets\icons\PViewer.ico" },
    @{ Path = $uninstSrc; Label = "installer\Uninstall-PViewer.ps1" }
)) {
    if (-not (Test-Path -LiteralPath $req.Path -PathType Leaf)) {
        $missingSources += $req.Label
    }
}
if ($missingSources.Count -gt 0) {
    throw ("Missing required build artifact(s) under SourceDir: {0}" -f ($missingSources -join ", "))
}

# Require Administrator privileges unless running a -WhatIf dry run
$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator
)
if (-not $isWhatIf -and -not $isAdmin) {
    Write-Host "Requesting Administrator privileges via UAC to install PViewer to $InstallDir..."
    $argList = "-NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`" -SourceDir `"$SourceDir`" -InstallDir `"$InstallDir`" -DisplayVersion `"$DisplayVersion`""
    if ($AppLocalVcRuntime) { $argList += " -AppLocalVcRuntime" }
    $psExe = (Get-Process -Id $PID).Path
    $proc = Start-Process -FilePath $psExe -Verb RunAs -ArgumentList $argList -Wait -PassThru
    exit $proc.ExitCode
}

$timestamp = Get-Date -Format "yyyyMMdd-HHmmss"
$logDir = Join-Path $env:LOCALAPPDATA "PViewer\logs"
$logPath = Join-Path $logDir "install-$timestamp.log"
$utf8NoBom = New-Object System.Text.UTF8Encoding($false)

function Format-SanitizedMessage {
    param([string]$Message)
    if ([string]::IsNullOrEmpty($Message)) { return $Message }
    $out = $Message
    $replacements = @(
        @{ Prefix = $SourceDir; Token = "%PVIEWER_SOURCE%" },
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

function Write-InstallLog {
    param(
        [string]$Message,
        [string]$Level = "INF"
    )
    $clean = Format-SanitizedMessage -Message $Message
    Write-Host $clean
    if (-not $isWhatIf) {
        if (-not (Test-Path -LiteralPath $logDir)) {
            New-Item -ItemType Directory -Force -Path $logDir | Out-Null
        }
        $ts = (Get-Date).ToString("yyyy-MM-dd HH:mm:ss.fff zzz")
        $line = "$ts [$Level] $clean"
        [System.IO.File]::AppendAllText($logPath, $line + [Environment]::NewLine, $utf8NoBom)
    }
}

function Ensure-RegistryKey {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path)) {
        if ($PSCmdlet.ShouldProcess($Path, "Create registry key")) {
            New-Item -Path $Path -Force | Out-Null
        }
    }
}

function Set-RegistryValue {
    param(
        [string]$Path,
        [string]$Name,
        $Value,
        [ValidateSet("String", "DWord", "Binary")]
        [string]$Type = "String"
    )
    $displayVal = if ($Type -eq "Binary") {
        if ($null -eq $Value -or $Value.Length -eq 0) { "<empty binary>" } else { "byte[$($Value.Length)]" }
    } else {
        "$Value"
    }
    if ($PSCmdlet.ShouldProcess("$Path [$Name]", "Set $Type value = '$displayVal'")) {
        if (-not (Test-Path -LiteralPath $Path)) {
            New-Item -Path $Path -Force | Out-Null
        }
        Set-ItemProperty -LiteralPath $Path -Name $Name -Value $Value -Type $Type
    }
}

if ($isWhatIf) {
    $null = $PSCmdlet.ShouldProcess("%LOCALAPPDATA%\PViewer\logs\install-$timestamp.log", "Write sanitized install log")
}

Write-InstallLog "=== Installing PViewer (Rust) to $InstallDir ==="

# 1. Stop any running PViewer instances
$runningProcs = @(Get-Process -Name "PViewer" -ErrorAction SilentlyContinue)
if ($runningProcs.Count -gt 0) {
    if ($PSCmdlet.ShouldProcess("Process 'PViewer' ($($runningProcs.Count) instance(s))", "Stop running process")) {
        $runningProcs | Stop-Process -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 300
    }
}

# 2. Detect and preserve any existing .NET installation (never delete it)
$backupDir = "$InstallDir.dotnet-backup"
$isDotnetInstall = (Test-Path -LiteralPath (Join-Path $InstallDir "Microsoft.UI.Xaml.dll")) -or
                   (Test-Path -LiteralPath (Join-Path $InstallDir "Magick.NET-Q16-AnyCPU.dll"))

if ($isDotnetInstall) {
    $targetBackup = $backupDir
    if (Test-Path -LiteralPath $targetBackup) {
        $targetBackup = "$backupDir-$timestamp"
        Write-InstallLog "Existing .NET backup found at '$backupDir'; preserving it and backing up current .NET install to '$targetBackup'." "WRN"
    } else {
        Write-InstallLog "Detected existing .NET installation; moving to '$targetBackup' for rollback safety."
    }
    if ($PSCmdlet.ShouldProcess($InstallDir, "Move existing .NET install to '$targetBackup'")) {
        Move-Item -LiteralPath $InstallDir -Destination $targetBackup -Force
    }
}

# 3. Create installation directory and copy binaries, native DLLs, and licenses
if (-not (Test-Path -LiteralPath $InstallDir) -or $isDotnetInstall) {
    if ($PSCmdlet.ShouldProcess($InstallDir, "Create installation directory")) {
        New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
    }
}

$filesToCopy = New-Object System.Collections.Generic.List[object]
$filesToCopy.Add([pscustomobject]@{
    Source = $exeSrc
    Dest = (Join-Path $InstallDir "PViewer.exe")
    Label = "target\release\PViewer.exe"
})
$filesToCopy.Add([pscustomobject]@{
    Source = $icoSrc
    Dest = (Join-Path $InstallDir "PViewer.ico")
    Label = "assets\icons\PViewer.ico"
})
$filesToCopy.Add([pscustomobject]@{
    Source = $uninstSrc
    Dest = (Join-Path $InstallDir "Uninstall-PViewer.ps1")
    Label = "installer\Uninstall-PViewer.ps1"
})

$nativeDllDir = Join-Path $SourceDir "vendor\native\x64"
if (Test-Path -LiteralPath $nativeDllDir -PathType Container) {
    foreach ($dll in (Get-ChildItem -LiteralPath $nativeDllDir -Filter "*.dll" -File | Sort-Object Name)) {
        $filesToCopy.Add([pscustomobject]@{
            Source = $dll.FullName
            Dest = (Join-Path $InstallDir $dll.Name)
            Label = "vendor\native\x64\$($dll.Name)"
        })
    }
} else {
    Write-InstallLog "Optional native DLL directory not present (vendor\native\x64); skipping DLL copy." "WRN"
}

# Microsoft Visual C++ runtime. PViewer.exe (Skia) and the HEIF DLLs import MSVCP140.dll and
# VCRUNTIME140(_1).dll, which a clean Windows installation does not have. The system-wide
# "Visual C++ 2015-2022 Redistributable (x64)" is used when it is at least as new as the toolset
# that built the binaries (Windows Update services it); otherwise the DLLs are copied next to
# PViewer.exe from the Visual Studio redist folder (app-local deployment).
$vcRuntimeDlls = @("msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll")

function Get-LinkerVersion {
    param([string]$Path)
    $stream = [System.IO.File]::OpenRead($Path)
    try {
        $header = New-Object byte[] 4096
        $read = $stream.Read($header, 0, $header.Length)
    } finally {
        $stream.Dispose()
    }
    if ($read -lt 0x40 -or $header[0] -ne 0x4D -or $header[1] -ne 0x5A) { return $null }  # "MZ"
    $peOffset = [BitConverter]::ToInt32($header, 0x3C)
    if ($peOffset -lt 0x40 -or $peOffset + 28 -gt $read) { return $null }
    if ($header[$peOffset] -ne 0x50 -or $header[$peOffset + 1] -ne 0x45 -or $header[$peOffset + 2] -ne 0 -or $header[$peOffset + 3] -ne 0) {
        return $null  # "PE\0\0"
    }
    # PE signature (4 bytes) + COFF header (20 bytes) + optional header Magic (2 bytes).
    return [version]::new([int]$header[$peOffset + 26], [int]$header[$peOffset + 27])
}

# Version of the runtime DLLs Windows would load (64-bit system folder), the oldest of the
# three; $null when one is missing. The registry entries of the redistributable can disagree
# with the files (on the development machine: 14.44 under WOW6432Node, 14.51 on disk).
function Get-SystemVcRuntimeVersion {
    $system = if ([Environment]::Is64BitProcess) { "System32" } else { "Sysnative" }
    $versions = foreach ($dll in $vcRuntimeDlls) {
        $path = Join-Path $env:SystemRoot "$system\$dll"
        if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { return $null }
        $info = (Get-Item -LiteralPath $path).VersionInfo
        [version]::new($info.FileMajorPart, $info.FileMinorPart)
    }
    return $versions | Sort-Object | Select-Object -First 1
}

# Newest Visual Studio redist folder with all three DLLs, if it is at least $Minimum.
function Find-VcRuntimeDir {
    param([version]$Minimum)
    $vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
    if (-not (Test-Path -LiteralPath $vswhere -PathType Leaf)) { return $null }
    $roots = @(& $vswhere -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath)
    $candidates = foreach ($root in $roots | Where-Object { $_ }) {
        Get-ChildItem -Path (Join-Path $root "VC\Redist\MSVC\*\x64\Microsoft.VC*.CRT") -Directory -ErrorAction SilentlyContinue
    }
    $usable = foreach ($dir in $candidates) {
        # Folders are named after the toolset version, e.g. 14.44.35112.
        $version = $null
        if (-not [version]::TryParse($dir.Parent.Parent.Name, [ref]$version)) { continue }
        if ($version -lt $Minimum) { continue }
        $missing = @($vcRuntimeDlls | Where-Object { -not (Test-Path -LiteralPath (Join-Path $dir.FullName $_) -PathType Leaf) })
        if ($missing.Count -eq 0) { [pscustomobject]@{ Path = $dir.FullName; Version = $version } }
    }
    $newest = $usable | Sort-Object -Property Version -Descending | Select-Object -First 1
    if ($null -eq $newest) { return $null }
    return $newest.Path
}

$binaries = @($filesToCopy | Where-Object { $_.Dest -like "*.exe" -or $_.Dest -like "*.dll" })
$linkerVersions = foreach ($entry in $binaries) {
    $version = Get-LinkerVersion -Path $entry.Source
    if ($null -eq $version) { throw "$($entry.Label) is not a Windows executable or DLL." }
    $version
}
$requiredVc = $linkerVersions | Sort-Object -Descending | Select-Object -First 1
$systemVc = Get-SystemVcRuntimeVersion
if (-not $AppLocalVcRuntime -and $null -ne $systemVc -and $systemVc -ge $requiredVc) {
    Write-InstallLog "Using the installed Visual C++ runtime $systemVc (binaries need $requiredVc or newer)."
    # App-local copies from an earlier Rust install would shadow the serviced system copy (a
    # .NET install has just been moved to the backup folder).
    foreach ($dll in $vcRuntimeDlls) {
        $stale = Join-Path $InstallDir $dll
        if (-not $isDotnetInstall -and (Test-Path -LiteralPath $stale -PathType Leaf)) {
            if ($PSCmdlet.ShouldProcess($stale, "Remove app-local Visual C++ runtime DLL")) {
                Remove-Item -LiteralPath $stale -Force
            }
        }
    }
} else {
    $vcDir = Find-VcRuntimeDir -Minimum $requiredVc
    if ($null -ne $vcDir) {
        $reason = if ($AppLocalVcRuntime) { "requested with -AppLocalVcRuntime" } elseif ($null -eq $systemVc) { "no system-wide copy is installed" } else { "the installed $systemVc is older than $requiredVc" }
        Write-InstallLog "Deploying the Visual C++ runtime next to PViewer.exe ($reason)."
        foreach ($dll in $vcRuntimeDlls) {
            $filesToCopy.Add([pscustomobject]@{
                Source = (Join-Path $vcDir $dll)
                Dest = (Join-Path $InstallDir $dll)
                Label = "Visual C++ runtime\$dll"
            })
        }
    } elseif ($null -ne $systemVc -and $systemVc -ge $requiredVc) {
        Write-InstallLog "-AppLocalVcRuntime: no Visual Studio redist folder with runtime $requiredVc or newer was found; PViewer uses the installed runtime $systemVc." "WRN"
    } else {
        $message = ("PViewer needs the Microsoft Visual C++ 2015-2022 Redistributable (x64) {0} or newer. " +
            "It is not installed and no Visual Studio redist folder with that version was found; install it from " +
            "https://aka.ms/vs/17/release/vc_redist.x64.exe before starting PViewer.") -f $requiredVc
        Write-InstallLog $message "WRN"
    }
}

$nativeLicDir = Join-Path $SourceDir "vendor\native\licenses"
$licenseFiles = @()
if (Test-Path -LiteralPath $nativeLicDir -PathType Container) {
    $licenseFiles = @(Get-ChildItem -LiteralPath $nativeLicDir -File | Sort-Object Name)
    if ($licenseFiles.Count -gt 0) {
        $destLicDir = Join-Path $InstallDir "licenses"
        if (-not (Test-Path -LiteralPath $destLicDir) -or $isDotnetInstall) {
            if ($PSCmdlet.ShouldProcess($destLicDir, "Create licenses directory")) {
                New-Item -ItemType Directory -Force -Path $destLicDir | Out-Null
            }
        }
        foreach ($lic in $licenseFiles) {
            $filesToCopy.Add([pscustomobject]@{
                Source = $lic.FullName
                Dest = (Join-Path $destLicDir $lic.Name)
                Label = "vendor\native\licenses\$($lic.Name)"
            })
        }
    }
}

foreach ($entry in $filesToCopy) {
    if ($PSCmdlet.ShouldProcess($entry.Dest, "Copy $($entry.Label)")) {
        Copy-Item -LiteralPath $entry.Source -Destination $entry.Dest -Force
    }
}

if ($isWhatIf) {
    $totalBytes = [int64]0
    foreach ($entry in $filesToCopy) {
        $totalBytes += (Get-Item -LiteralPath $entry.Source).Length
    }
} else {
    $totalBytes = (Get-ChildItem -LiteralPath $InstallDir -Recurse -File | Measure-Object -Property Length -Sum).Sum
    if ($null -eq $totalBytes) { $totalBytes = 0 }
}
$sizeKb = [int][Math]::Max(1, [Math]::Round($totalBytes / 1024.0))

$exePath = Join-Path $InstallDir "PViewer.exe"
$icoPath = Join-Path $InstallDir "PViewer.ico"
$iconRef = "$icoPath,0"
$openCommand = "`"$exePath`" `"%1`""
$uninstallCommand = "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$InstallDir\Uninstall-PViewer.ps1`""

# 4. Create Start Menu shortcut (All Users)
$commonStartMenu = [Environment]::GetFolderPath([Environment+SpecialFolder]::CommonPrograms)
$lnkPath = Join-Path $commonStartMenu "PViewer.lnk"
if ($PSCmdlet.ShouldProcess($lnkPath, "Create Start Menu shortcut -> '$exePath'")) {
    $wsh = New-Object -ComObject WScript.Shell
    $shortcut = $wsh.CreateShortcut($lnkPath)
    $shortcut.TargetPath = $exePath
    $shortcut.WorkingDirectory = $InstallDir
    $shortcut.IconLocation = $iconRef
    $shortcut.Description = "PViewer - Modern Fast Image Viewer"
    $shortcut.Save()
}

$userStartMenuLnk = Join-Path ([Environment]::GetFolderPath([Environment+SpecialFolder]::Programs)) "PViewer.lnk"
if (Test-Path -LiteralPath $userStartMenuLnk) {
    if ($PSCmdlet.ShouldProcess($userStartMenuLnk, "Remove duplicate per-user Start Menu shortcut")) {
        Remove-Item -LiteralPath $userStartMenuLnk -Force -ErrorAction SilentlyContinue
    }
}

# 5. Register Uninstall entry (PRD Section 9.1)
$uninstallKey = "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PViewer"
Ensure-RegistryKey -Path $uninstallKey
Set-RegistryValue -Path $uninstallKey -Name "DisplayName" -Value "PViewer" -Type String
Set-RegistryValue -Path $uninstallKey -Name "DisplayVersion" -Value $DisplayVersion -Type String
Set-RegistryValue -Path $uninstallKey -Name "Publisher" -Value "pamgarfield" -Type String
Set-RegistryValue -Path $uninstallKey -Name "DisplayIcon" -Value $iconRef -Type String
Set-RegistryValue -Path $uninstallKey -Name "InstallLocation" -Value $InstallDir -Type String
Set-RegistryValue -Path $uninstallKey -Name "UninstallString" -Value $uninstallCommand -Type String
Set-RegistryValue -Path $uninstallKey -Name "NoModify" -Value 1 -Type DWord
Set-RegistryValue -Path $uninstallKey -Name "NoRepair" -Value 1 -Type DWord
Set-RegistryValue -Path $uninstallKey -Name "EstimatedSize" -Value $sizeKb -Type DWord

# 6. Register App Paths
$appPathKey = "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\PViewer.exe"
Ensure-RegistryKey -Path $appPathKey
Set-RegistryValue -Path $appPathKey -Name "(Default)" -Value $exePath -Type String
Set-RegistryValue -Path $appPathKey -Name "Path" -Value $InstallDir -Type String

# 7. Register Capabilities and RegisteredApplications
$capKey = "HKLM:\SOFTWARE\PViewer\Capabilities"
$fileAssocKey = "$capKey\FileAssociations"
Ensure-RegistryKey -Path $capKey
Ensure-RegistryKey -Path $fileAssocKey
Set-RegistryValue -Path $capKey -Name "ApplicationName" -Value "PViewer" -Type String
Set-RegistryValue -Path $capKey -Name "ApplicationDescription" -Value "PViewer - Fast Modern Photo and Image Viewer" -Type String
Set-RegistryValue -Path $capKey -Name "ApplicationIcon" -Value $iconRef -Type String

$regAppsKey = "HKLM:\SOFTWARE\RegisteredApplications"
Set-RegistryValue -Path $regAppsKey -Name "PViewer" -Value "SOFTWARE\PViewer\Capabilities" -Type String

# 8. Register HKLM:\SOFTWARE\Classes\Applications\PViewer.exe
$classesAppKey = "HKLM:\SOFTWARE\Classes\Applications\PViewer.exe"
$classesAppIconKey = "$classesAppKey\DefaultIcon"
$classesAppCmdKey = "$classesAppKey\shell\open\command"
$supportedTypesKey = "$classesAppKey\SupportedTypes"
Ensure-RegistryKey -Path $classesAppKey
Ensure-RegistryKey -Path $classesAppIconKey
Ensure-RegistryKey -Path $classesAppCmdKey
Ensure-RegistryKey -Path $supportedTypesKey
Set-RegistryValue -Path $classesAppKey -Name "FriendlyAppName" -Value "PViewer" -Type String
Set-RegistryValue -Path $classesAppIconKey -Name "(Default)" -Value $iconRef -Type String
Set-RegistryValue -Path $classesAppCmdKey -Name "(Default)" -Value $openCommand -Type String

# 9. Register ProgIDs (PViewer.<ext>) and OpenWithProgids for all 42 extensions
# Never write UserChoice or overwrite HKLM\SOFTWARE\Classes\<.ext>\(Default) (PRD Section 9).
foreach ($ext in $extensions) {
    $cleanExt = $ext.TrimStart('.').ToLowerInvariant()
    $progId = "PViewer.$cleanExt"
    $typeLabel = "PViewer $($cleanExt.ToUpperInvariant()) Image"

    Set-RegistryValue -Path $fileAssocKey -Name $ext -Value $progId -Type String
    Set-RegistryValue -Path $supportedTypesKey -Name $ext -Value "" -Type String

    $progKey = "HKLM:\SOFTWARE\Classes\$progId"
    $progIconKey = "$progKey\DefaultIcon"
    $progCmdKey = "$progKey\shell\open\command"
    Ensure-RegistryKey -Path $progKey
    Ensure-RegistryKey -Path $progIconKey
    Ensure-RegistryKey -Path $progCmdKey
    Set-RegistryValue -Path $progKey -Name "(Default)" -Value $typeLabel -Type String
    Set-RegistryValue -Path $progKey -Name "FriendlyTypeName" -Value $typeLabel -Type String
    Set-RegistryValue -Path $progIconKey -Name "(Default)" -Value $iconRef -Type String
    Set-RegistryValue -Path $progCmdKey -Name "(Default)" -Value $openCommand -Type String

    $owpKey = "HKLM:\SOFTWARE\Classes\$ext\OpenWithProgids"
    Ensure-RegistryKey -Path $owpKey
    Set-RegistryValue -Path $owpKey -Name $progId -Value ([byte[]]@()) -Type Binary
}

# 10. Notify Windows Shell of association changes
if ($PSCmdlet.ShouldProcess("Windows Shell", "Call SHChangeNotify(SHCNE_ASSOCCHANGED)")) {
    if (-not ("PViewerShellNotify" -as [type])) {
        Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class PViewerShellNotify {
    [DllImport("shell32.dll")]
    public static extern void SHChangeNotify(int wEventId, uint uFlags, IntPtr dwItem1, IntPtr dwItem2);
}
"@
    }
    [PViewerShellNotify]::SHChangeNotify(0x08000000, 0x0000, [IntPtr]::Zero, [IntPtr]::Zero)
}

Write-InstallLog "=== PViewer Installation Complete (EstimatedSize: $sizeKb KB) ==="
