[CmdletBinding()]
param(
    [string]$VcpkgCommit = "a883d1219da1209e38c5bec577673ae309788a89",
    [string]$Triplet = "x64-windows-release",
    [string]$WorkRoot = "",
    [switch]$CleanBuild
)

$ErrorActionPreference = "Stop"

function Invoke-External {
    param(
        [string]$FilePath,
        [string[]]$ArgumentList,
        [switch]$IgnoreExitCode
    )
    $prev = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        & $FilePath @ArgumentList
        $code = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $prev
    }
    if (-not $IgnoreExitCode -and $code -ne 0) {
        throw "Command '$FilePath $($ArgumentList -join ' ')' failed with exit code $code"
    }
    return $code
}

$nativeRoot = $PSScriptRoot
$vcpkgDir = Join-Path $nativeRoot ".vcpkg"
$tripletsDir = Join-Path $nativeRoot "triplets"
$outDllDir = Join-Path $nativeRoot "x64"
$outLicDir = Join-Path $nativeRoot "licenses"

if (-not (Test-Path -LiteralPath (Join-Path $tripletsDir "$Triplet.cmake") -PathType Leaf)) {
    throw "Triplet file not found: $(Join-Path $tripletsDir "$Triplet.cmake")"
}

# 1. Clone/fetch pinned vcpkg commit into vendor\native\.vcpkg
if (-not (Test-Path -LiteralPath (Join-Path $vcpkgDir ".git"))) {
    Write-Host "Initializing vcpkg repository in $vcpkgDir..."
    New-Item -ItemType Directory -Force -Path $vcpkgDir | Out-Null
    $null = Invoke-External -FilePath "git" -ArgumentList @("-C", $vcpkgDir, "init")
    $null = Invoke-External -FilePath "git" -ArgumentList @("-C", $vcpkgDir, "remote", "add", "origin", "https://github.com/microsoft/vcpkg.git")
}

$needCheckout = $true
$prevEap = $ErrorActionPreference
$ErrorActionPreference = "Continue"
$headSha = & git -C $vcpkgDir rev-parse --verify HEAD 2>$null
$revExit = $LASTEXITCODE
$ErrorActionPreference = $prevEap
if ($revExit -eq 0 -and ($headSha -is [string]) -and ($headSha.Trim() -eq $VcpkgCommit)) {
    $needCheckout = $false
}

if ($needCheckout) {
    Write-Host "Fetching pinned vcpkg commit $VcpkgCommit..."
    $null = Invoke-External -FilePath "git" -ArgumentList @("-C", $vcpkgDir, "fetch", "--depth", "1", "origin", $VcpkgCommit)
    $null = Invoke-External -FilePath "git" -ArgumentList @("-C", $vcpkgDir, "checkout", "--force", "FETCH_HEAD")
} else {
    Write-Host "Using pinned vcpkg commit $VcpkgCommit"
}

# 2. Bootstrap vcpkg
$vcpkgExe = Join-Path $vcpkgDir "vcpkg.exe"
if (-not (Test-Path -LiteralPath $vcpkgExe -PathType Leaf)) {
    Write-Host "Bootstrapping vcpkg..."
    $null = Invoke-External -FilePath (Join-Path $vcpkgDir "bootstrap-vcpkg.bat") -ArgumentList @("-disableMetrics")
}

# 3. Determine build/install roots
if ([string]::IsNullOrWhiteSpace($WorkRoot)) {
    $installRoot = Join-Path $vcpkgDir "installed"
    $buildtreesRoot = Join-Path $vcpkgDir "buildtrees"
    $packagesRoot = Join-Path $vcpkgDir "packages"
} else {
    $WorkRoot = [System.IO.Path]::GetFullPath($WorkRoot).TrimEnd('\')
    $installRoot = Join-Path $WorkRoot "installed"
    $buildtreesRoot = Join-Path $WorkRoot "buildtrees"
    $packagesRoot = Join-Path $WorkRoot "packages"
    $downloadsRoot = Join-Path $WorkRoot "downloads"
    New-Item -ItemType Directory -Force -Path $WorkRoot | Out-Null
    $env:VCPKG_DOWNLOADS = $downloadsRoot
}

if ($CleanBuild) {
    Write-Host "Cleaning previous build outputs..."
    foreach ($dir in @($outDllDir, $outLicDir, $buildtreesRoot, $packagesRoot, $installRoot)) {
        if (Test-Path -LiteralPath $dir) {
            Remove-Item -LiteralPath $dir -Recurse -Force
        }
    }
}

# 4. Build libheif with libde265 (HEVC decoder) and dav1d (AV1 decoder) only.
# Using [core,libde265,dav1d] avoids default-features ('hevc' = GPL x265 encoder)
# and keeps enable-plugin-loading OFF so decoders are built directly into libheif.dll.
$spec = "libheif[core,libde265,dav1d]:$Triplet"
Write-Host "Installing $spec via vcpkg..."
$vcpkgArgs = @(
    "install",
    $spec,
    "--overlay-triplets=$tripletsDir",
    "--disable-metrics"
)
if (-not [string]::IsNullOrWhiteSpace($WorkRoot)) {
    $vcpkgArgs += "--x-install-root=$installRoot"
    $vcpkgArgs += "--x-buildtrees-root=$buildtreesRoot"
    $vcpkgArgs += "--x-packages-root=$packagesRoot"
}

$null = Invoke-External -FilePath $vcpkgExe -ArgumentList $vcpkgArgs

# 5. Collect runtime DLLs into vendor\native\x64\
$tripletRoot = Join-Path $installRoot $Triplet
$binDir = Join-Path $tripletRoot "bin"
if (-not (Test-Path -LiteralPath $binDir -PathType Container)) {
    throw "Expected vcpkg bin directory not found: $binDir"
}

$pluginsDir = Join-Path $tripletRoot "plugins\libheif"
if (Test-Path -LiteralPath $pluginsDir -PathType Container) {
    $pluginDlls = @(Get-ChildItem -LiteralPath $pluginsDir -Filter "*.dll" -File -ErrorAction SilentlyContinue)
    if ($pluginDlls.Count -gt 0) {
        Write-Warning "Detected $($pluginDlls.Count) external plugin DLL(s) under $pluginsDir. App must configure LIBHEIF_PLUGIN_PATH."
    }
}

New-Item -ItemType Directory -Force -Path $outDllDir | Out-Null
Get-ChildItem -LiteralPath $outDllDir -Filter "*.dll" -File -ErrorAction SilentlyContinue | Remove-Item -Force

$builtDlls = @(Get-ChildItem -LiteralPath $binDir -Filter "*.dll" -File | Sort-Object Name)
if ($builtDlls.Count -eq 0) {
    throw "No DLLs produced in $binDir"
}

$hasLibheifName = $builtDlls | Where-Object { $_.Name -ieq "libheif.dll" }
foreach ($dll in $builtDlls) {
    if ((-not $hasLibheifName) -and ($dll.Name -ieq "heif.dll")) {
        $destName = "libheif.dll"
    } else {
        $destName = $dll.Name
    }
    Copy-Item -LiteralPath $dll.FullName -Destination (Join-Path $outDllDir $destName) -Force
}

# 6. Collect license/copyright texts into vendor\native\licenses\
New-Item -ItemType Directory -Force -Path $outLicDir | Out-Null
Get-ChildItem -LiteralPath $outLicDir -File -ErrorAction SilentlyContinue | Remove-Item -Force

$shareDir = Join-Path $tripletRoot "share"
if (Test-Path -LiteralPath $shareDir -PathType Container) {
    $pkgDirs = @(Get-ChildItem -LiteralPath $shareDir -Directory | Sort-Object Name)
    foreach ($pkg in $pkgDirs) {
        if ($pkg.Name -like "vcpkg-*") { continue }
        $copyFile = Join-Path $pkg.FullName "copyright"
        if (Test-Path -LiteralPath $copyFile -PathType Leaf) {
            $destLic = Join-Path $outLicDir "$($pkg.Name)-LICENSE.txt"
            Copy-Item -LiteralPath $copyFile -Destination $destLic -Force
        }
    }
}

Write-Host ""
Write-Host "=== Produced Runtime DLLs ($outDllDir) ==="
Get-ChildItem -LiteralPath $outDllDir -Filter "*.dll" -File | Sort-Object Name |
    Select-Object Name, Length, @{ Name = "KB"; Expression = { [Math]::Round($_.Length / 1024.0, 1) } } |
    Format-Table -AutoSize

Write-Host "=== Collected License Files ($outLicDir) ==="
Get-ChildItem -LiteralPath $outLicDir -File | Sort-Object Name |
    Select-Object Name, Length |
    Format-Table -AutoSize
