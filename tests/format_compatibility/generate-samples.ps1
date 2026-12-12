param(
    [switch]$Force
)

$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$samplesDir = Join-Path $PSScriptRoot "samples"
$legacyDir = "C:\Users\pam\Documents\ORGANIZED\Projects\PViewer\src\PViewer.Tests\samples"
$generatorProj = Join-Path $PSScriptRoot "generator\SampleGenerator.csproj"

New-Item -ItemType Directory -Force -Path $samplesDir | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $samplesDir "corrupt") | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $samplesDir "large") | Out-Null

$legacyFiles = @(
    "sample_01.jpg",
    "sample_02.png",
    "sample_03.webp",
    "sample_04.bmp",
    "sample_05.ico",
    "sample_06_anim.gif",
    "sample_07_multipage.tif",
    "sample_08.tga"
)

Write-Host "=== 1. Ensuring 8 legacy samples ==="
foreach ($name in $legacyFiles) {
    $src = Join-Path $legacyDir $name
    $dst = Join-Path $samplesDir $name
    if (Test-Path -LiteralPath $src) {
        Copy-Item -LiteralPath $src -Destination $dst -Force
    } elseif (-not (Test-Path -LiteralPath $dst)) {
        throw "Legacy sample missing from both '$legacyDir' and '$samplesDir': $name"
    }
}

Write-Host "=== 2. Ensuring permissive HEIC / HEIF samples ==="
# Magick.NET-Q16-AnyCPU 14.0.0 on Windows does not include an HEVC encoder delegate
# (SupportsWriting = false for Heic/Heif), so we fetch tiny verified test files.
$externalSamples = @(
    @{
        File = "sample_heic.heic"
        Url = "https://raw.githubusercontent.com/strukturag/libheif/master/tests/data/rainbow-451x461.heic"
        Sha256 = "4b2ce727f093944975f143ba2b39c4c64511b766d94552f8d51a755916e7f983"
        License = "LGPL-3.0 (strukturag/libheif)"
    },
    @{
        File = "sample_heif.heif"
        Url = "https://raw.githubusercontent.com/bigcat88/pillow_heif/master/tests/images/heif/RGB_8__29x100.heif"
        Sha256 = "a28a4106084425aaf4b5b77aba75c397ed4a0d87857c1f349bd0ab7bb35fc884"
        License = "BSD-3-Clause (bigcat88/pillow_heif)"
    }
)

foreach ($item in $externalSamples) {
    $dst = Join-Path $samplesDir $item.File
    $needsDownload = $Force -or -not (Test-Path -LiteralPath $dst)
    if (-not $needsDownload) {
        $existingHash = (Get-FileHash -LiteralPath $dst -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($existingHash -ne $item.Sha256) {
            Write-Warning "$($item.File) hash mismatch; re-downloading..."
            $needsDownload = $true
        }
    }

    if ($needsDownload) {
        Write-Host "Downloading $($item.File) [$($item.License)]..."
        $tmp = "$dst.tmp"
        $wc = New-Object System.Net.WebClient
        try {
            $wc.Headers.Add("User-Agent", "PViewer-FormatCorpus/1.0")
            $wc.DownloadFile($item.Url, $tmp)
        } finally {
            $wc.Dispose()
        }
        $actual = (Get-FileHash -LiteralPath $tmp -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($actual -ne $item.Sha256) {
            Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue
            throw "SHA-256 mismatch for $($item.File): expected $($item.Sha256), got $actual"
        }
        Move-Item -LiteralPath $tmp -Destination $dst -Force
    }
    Write-Host "  OK  $($item.File) (SHA-256 verified)"
}

Write-Host "=== 3. Running C# SampleGenerator ==="
dotnet run --configuration Release --project $generatorProj -- $samplesDir
if ($LASTEXITCODE -ne 0) {
    throw "SampleGenerator failed with exit code $LASTEXITCODE"
}
