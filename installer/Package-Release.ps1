[CmdletBinding()]
param(
    [string]$Version = "1.0.0",
    [string]$OutputDir = "",
    [ValidateSet("setup", "zip", "all")]
    [string]$Format = "setup"
)

$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Path $PSScriptRoot -Parent
if ([string]::IsNullOrWhiteSpace($OutputDir)) {
    $OutputDir = Join-Path $repoRoot "dist"
}

$exePath = Join-Path $repoRoot "target\release\PViewer.exe"
if (-not (Test-Path -LiteralPath $exePath -PathType Leaf)) {
    throw "Release binary not found at '$exePath'. Run 'cargo build --release --bin PViewer' first."
}

New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null

function Find-Iscc {
    $cmd = Get-Command iscc -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    foreach ($candidate in @(
        (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe"),
        "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
        "C:\Program Files\Inno Setup 6\ISCC.exe"
    )) {
        if (Test-Path -LiteralPath $candidate -PathType Leaf) { return $candidate }
    }
    return $null
}

function Find-VcRedistDir {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
    if (-not (Test-Path -LiteralPath $vswhere -PathType Leaf)) { return $null }
    $roots = @(& $vswhere -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath)
    $dirs = foreach ($root in ($roots | Where-Object { $_ })) {
        Get-ChildItem -Path (Join-Path $root "VC\Redist\MSVC\*\x64\Microsoft.VC*.CRT") -Directory -ErrorAction SilentlyContinue
    }
    $valid = foreach ($dir in $dirs) {
        $ok = @("msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll") | Where-Object {
            -not (Test-Path -LiteralPath (Join-Path $dir.FullName $_) -PathType Leaf)
        }
        if ($ok.Count -eq 0) { $dir }
    }
    $newest = $valid | Sort-Object { $_.Parent.Parent.Name } -Descending | Select-Object -First 1
    if ($newest) { return $newest.FullName }
    return $null
}

if ($Format -eq "setup" -or $Format -eq "all") {
    $iscc = Find-Iscc
    if (-not $iscc) {
        throw "Inno Setup 6 (ISCC.exe) not found. Install it via: winget install --id JRSoftware.InnoSetup -e --scope user"
    }
    $issPath = Join-Path $PSScriptRoot "PViewer.iss"
    $isccArgs = @(
        "/DMyAppVersion=$Version",
        "/O$OutputDir"
    )
    $vcDir = Find-VcRedistDir
    if ($vcDir) {
        $isccArgs += "/DVcRedistDir=$vcDir"
    }
    $isccArgs += $issPath
    & $iscc @isccArgs
    if ($LASTEXITCODE -ne 0) {
        throw "ISCC.exe failed with exit code $LASTEXITCODE"
    }
    $setupExe = Join-Path $OutputDir "PViewer-$Version-Setup.exe"
    $setupSizeMb = [math]::Round((Get-Item -LiteralPath $setupExe).Length / 1MB, 2)
    Write-Host "Created Windows Setup installer: $setupExe ($setupSizeMb MB)"
}

if ($Format -eq "zip" -or $Format -eq "all") {
    $stageName = "PViewer-v$Version-win64"
    $stageRoot = Join-Path $env:TEMP ("pviewer-pkg-" + [guid]::NewGuid().ToString("N"))
    $stageDir = Join-Path $stageRoot $stageName

    try {
        New-Item -ItemType Directory -Force -Path $stageDir | Out-Null
        New-Item -ItemType Directory -Force -Path (Join-Path $stageDir "target\release") | Out-Null
        New-Item -ItemType Directory -Force -Path (Join-Path $stageDir "assets\icons") | Out-Null
        New-Item -ItemType Directory -Force -Path (Join-Path $stageDir "installer") | Out-Null

        # Keep the directory structure expected by Install-PViewer.ps1
        Copy-Item -LiteralPath $exePath -Destination (Join-Path $stageDir "target\release\PViewer.exe") -Force
        Copy-Item -LiteralPath (Join-Path $repoRoot "assets\icons\PViewer.ico") -Destination (Join-Path $stageDir "assets\icons\PViewer.ico") -Force
        Copy-Item -LiteralPath (Join-Path $repoRoot "installer\Install-PViewer.ps1") -Destination (Join-Path $stageDir "installer\Install-PViewer.ps1") -Force
        Copy-Item -LiteralPath (Join-Path $repoRoot "installer\Uninstall-PViewer.ps1") -Destination (Join-Path $stageDir "installer\Uninstall-PViewer.ps1") -Force
        Copy-Item -LiteralPath (Join-Path $repoRoot "installer\Test-PViewerRegistration.ps1") -Destination (Join-Path $stageDir "installer\Test-PViewerRegistration.ps1") -Force

        # Optional native HEIF/AVIF DLLs & third-party licenses
        $nativeDllDir = Join-Path $repoRoot "vendor\native\x64"
        if (Test-Path -LiteralPath $nativeDllDir -PathType Container) {
            $dstDllDir = Join-Path $stageDir "vendor\native\x64"
            New-Item -ItemType Directory -Force -Path $dstDllDir | Out-Null
            Get-ChildItem -LiteralPath $nativeDllDir -Filter "*.dll" -File | ForEach-Object {
                Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $dstDllDir $_.Name) -Force
            }
        }
        $nativeLicDir = Join-Path $repoRoot "vendor\native\licenses"
        if (Test-Path -LiteralPath $nativeLicDir -PathType Container) {
            $dstLicDir = Join-Path $stageDir "vendor\native\licenses"
            New-Item -ItemType Directory -Force -Path $dstLicDir | Out-Null
            Get-ChildItem -LiteralPath $nativeLicDir -File | ForEach-Object {
                Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $dstLicDir $_.Name) -Force
            }
        }

        foreach ($doc in @("README.md", "LICENSE")) {
            $srcDoc = Join-Path $repoRoot $doc
            if (Test-Path -LiteralPath $srcDoc -PathType Leaf) {
                Copy-Item -LiteralPath $srcDoc -Destination (Join-Path $stageDir $doc) -Force
            }
        }

        $zipPath = Join-Path $OutputDir "$stageName.zip"
        if (Test-Path -LiteralPath $zipPath) {
            Remove-Item -LiteralPath $zipPath -Force
        }
        Compress-Archive -Path $stageDir -DestinationPath $zipPath -CompressionLevel Optimal
        $zipSizeMb = [math]::Round((Get-Item -LiteralPath $zipPath).Length / 1MB, 2)
        Write-Host "Created release archive: $zipPath ($zipSizeMb MB)"
    } finally {
        if (Test-Path -LiteralPath $stageRoot) {
            Remove-Item -LiteralPath $stageRoot -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
}
