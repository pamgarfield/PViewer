param(
    [string]$InstallDir = "C:\Program Files\PViewer",
    [switch]$Detailed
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
$exePath = Join-Path $InstallDir "PViewer.exe"
$icoPath = Join-Path $InstallDir "PViewer.ico"
$iconRef = "$icoPath,0"
$openCmd = "`"$exePath`" `"%1`""
$uninstPath = Join-Path $InstallDir "Uninstall-PViewer.ps1"
$expectedUninstCmd = "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$uninstPath`""
$commonStartMenu = [Environment]::GetFolderPath([Environment+SpecialFolder]::CommonPrograms)
$lnkPath = Join-Path $commonStartMenu "PViewer.lnk"

$results = New-Object System.Collections.Generic.List[object]

function Add-Check {
    param(
        [string]$Group,
        [string]$Item,
        [bool]$Passed,
        [string]$Expected,
        [string]$Actual
    )
    $results.Add([pscustomobject]@{
        Group = $Group
        Item = $Item
        Status = if ($Passed) { "PASS" } else { "FAIL" }
        Passed = $Passed
        Expected = $Expected
        Actual = $Actual
    })
}

function Get-RegValueInfo {
    param(
        [string]$KeyPath,
        [string]$ValueName
    )
    $key = Get-Item -LiteralPath $KeyPath -ErrorAction SilentlyContinue
    if ($null -eq $key) {
        return [pscustomobject]@{ KeyExists = $false; ValueExists = $false; Kind = $null; Value = $null }
    }
    $rawName = if ($ValueName -eq "(Default)") { "" } else { $ValueName }
    $names = @($key.GetValueNames())
    if (-not ($names -contains $rawName)) {
        return [pscustomobject]@{ KeyExists = $true; ValueExists = $false; Kind = $null; Value = $null }
    }
    $val = $key.GetValue($rawName, $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
    $kind = $key.GetValueKind($rawName)
    return [pscustomobject]@{ KeyExists = $true; ValueExists = $true; Kind = $kind; Value = $val }
}

function Check-RegString {
    param(
        [string]$Group,
        [string]$Item,
        [string]$KeyPath,
        [string]$ValueName,
        [string]$Expected
    )
    $info = Get-RegValueInfo -KeyPath $KeyPath -ValueName $ValueName
    if (-not $info.KeyExists) {
        Add-Check -Group $Group -Item $Item -Passed $false -Expected $Expected -Actual "<missing key>"
        return
    }
    if (-not $info.ValueExists) {
        Add-Check -Group $Group -Item $Item -Passed $false -Expected $Expected -Actual "<missing value>"
        return
    }
    $actualStr = [string]$info.Value
    $ok = ($info.Kind -eq [Microsoft.Win32.RegistryValueKind]::String) -and ($actualStr -eq $Expected)
    Add-Check -Group $Group -Item $Item -Passed $ok -Expected "$Expected (String)" -Actual "$actualStr ($($info.Kind))"
}

function Check-RegNonEmptyString {
    param(
        [string]$Group,
        [string]$Item,
        [string]$KeyPath,
        [string]$ValueName
    )
    $info = Get-RegValueInfo -KeyPath $KeyPath -ValueName $ValueName
    if (-not $info.KeyExists) {
        Add-Check -Group $Group -Item $Item -Passed $false -Expected "<non-empty String>" -Actual "<missing key>"
        return
    }
    if (-not $info.ValueExists) {
        Add-Check -Group $Group -Item $Item -Passed $false -Expected "<non-empty String>" -Actual "<missing value>"
        return
    }
    $actualStr = [string]$info.Value
    $ok = ($info.Kind -eq [Microsoft.Win32.RegistryValueKind]::String) -and (-not [string]::IsNullOrWhiteSpace($actualStr))
    Add-Check -Group $Group -Item $Item -Passed $ok -Expected "<non-empty String>" -Actual "$actualStr ($($info.Kind))"
}

function Check-RegDWord {
    param(
        [string]$Group,
        [string]$Item,
        [string]$KeyPath,
        [string]$ValueName,
        [int]$Expected,
        [switch]$GreaterThanZero
    )
    $info = Get-RegValueInfo -KeyPath $KeyPath -ValueName $ValueName
    if (-not $info.KeyExists) {
        Add-Check -Group $Group -Item $Item -Passed $false -Expected "DWord" -Actual "<missing key>"
        return
    }
    if (-not $info.ValueExists) {
        Add-Check -Group $Group -Item $Item -Passed $false -Expected "DWord" -Actual "<missing value>"
        return
    }
    $num = [int64]$info.Value
    $isDword = ($info.Kind -eq [Microsoft.Win32.RegistryValueKind]::DWord)
    if ($GreaterThanZero) {
        $ok = $isDword -and ($num -gt 0)
        Add-Check -Group $Group -Item $Item -Passed $ok -Expected "> 0 (DWord)" -Actual "$num ($($info.Kind))"
    } else {
        $ok = $isDword -and ($num -eq $Expected)
        Add-Check -Group $Group -Item $Item -Passed $ok -Expected "$Expected (DWord)" -Actual "$num ($($info.Kind))"
    }
}

# 1. Installation files
Add-Check -Group "Files" -Item "InstallDir exists" -Passed (Test-Path -LiteralPath $InstallDir -PathType Container) -Expected $InstallDir -Actual (Test-Path -LiteralPath $InstallDir -PathType Container)
Add-Check -Group "Files" -Item "PViewer.exe exists" -Passed (Test-Path -LiteralPath $exePath -PathType Leaf) -Expected $exePath -Actual (Test-Path -LiteralPath $exePath -PathType Leaf)
Add-Check -Group "Files" -Item "PViewer.ico exists" -Passed (Test-Path -LiteralPath $icoPath -PathType Leaf) -Expected $icoPath -Actual (Test-Path -LiteralPath $icoPath -PathType Leaf)
Add-Check -Group "Files" -Item "Uninstall-PViewer.ps1 exists" -Passed (Test-Path -LiteralPath $uninstPath -PathType Leaf) -Expected $uninstPath -Actual (Test-Path -LiteralPath $uninstPath -PathType Leaf)

# 2. Start Menu shortcut
$lnkExists = Test-Path -LiteralPath $lnkPath -PathType Leaf
Add-Check -Group "StartMenu" -Item "Shortcut exists" -Passed $lnkExists -Expected $lnkPath -Actual $lnkExists
if ($lnkExists) {
    $wsh = New-Object -ComObject WScript.Shell
    $sc = $wsh.CreateShortcut($lnkPath)
    Add-Check -Group "StartMenu" -Item "Shortcut TargetPath" -Passed ($sc.TargetPath -eq $exePath) -Expected $exePath -Actual $sc.TargetPath
    Add-Check -Group "StartMenu" -Item "Shortcut WorkingDirectory" -Passed ($sc.WorkingDirectory -eq $InstallDir) -Expected $InstallDir -Actual $sc.WorkingDirectory
    Add-Check -Group "StartMenu" -Item "Shortcut IconLocation" -Passed ($sc.IconLocation -eq $iconRef) -Expected $iconRef -Actual $sc.IconLocation
} else {
    Add-Check -Group "StartMenu" -Item "Shortcut TargetPath" -Passed $false -Expected $exePath -Actual "<missing shortcut>"
    Add-Check -Group "StartMenu" -Item "Shortcut WorkingDirectory" -Passed $false -Expected $InstallDir -Actual "<missing shortcut>"
    Add-Check -Group "StartMenu" -Item "Shortcut IconLocation" -Passed $false -Expected $iconRef -Actual "<missing shortcut>"
}

# 3. Uninstall key
$uninstKey = "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PViewer"
Add-Check -Group "Uninstall" -Item "Key exists" -Passed (Test-Path -LiteralPath $uninstKey) -Expected "Present" -Actual (Test-Path -LiteralPath $uninstKey)
Check-RegString -Group "Uninstall" -Item "DisplayName" -KeyPath $uninstKey -ValueName "DisplayName" -Expected "PViewer"
Check-RegNonEmptyString -Group "Uninstall" -Item "DisplayVersion" -KeyPath $uninstKey -ValueName "DisplayVersion"
Check-RegString -Group "Uninstall" -Item "Publisher" -KeyPath $uninstKey -ValueName "Publisher" -Expected "pamgarfield"
Check-RegString -Group "Uninstall" -Item "DisplayIcon" -KeyPath $uninstKey -ValueName "DisplayIcon" -Expected $iconRef
Check-RegString -Group "Uninstall" -Item "InstallLocation" -KeyPath $uninstKey -ValueName "InstallLocation" -Expected $InstallDir
Check-RegString -Group "Uninstall" -Item "UninstallString" -KeyPath $uninstKey -ValueName "UninstallString" -Expected $expectedUninstCmd
Check-RegDWord -Group "Uninstall" -Item "NoModify" -KeyPath $uninstKey -ValueName "NoModify" -Expected 1
Check-RegDWord -Group "Uninstall" -Item "NoRepair" -KeyPath $uninstKey -ValueName "NoRepair" -Expected 1
Check-RegDWord -Group "Uninstall" -Item "EstimatedSize" -KeyPath $uninstKey -ValueName "EstimatedSize" -Expected 0 -GreaterThanZero

# 4. App Paths
$appPathKey = "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\PViewer.exe"
Add-Check -Group "AppPaths" -Item "Key exists" -Passed (Test-Path -LiteralPath $appPathKey) -Expected "Present" -Actual (Test-Path -LiteralPath $appPathKey)
Check-RegString -Group "AppPaths" -Item "(Default)" -KeyPath $appPathKey -ValueName "(Default)" -Expected $exePath
Check-RegString -Group "AppPaths" -Item "Path" -KeyPath $appPathKey -ValueName "Path" -Expected $InstallDir

# 5. Capabilities
$capKey = "HKLM:\SOFTWARE\PViewer\Capabilities"
$faKey = "$capKey\FileAssociations"
Add-Check -Group "Capabilities" -Item "Capabilities key exists" -Passed (Test-Path -LiteralPath $capKey) -Expected "Present" -Actual (Test-Path -LiteralPath $capKey)
Check-RegString -Group "Capabilities" -Item "ApplicationName" -KeyPath $capKey -ValueName "ApplicationName" -Expected "PViewer"
Check-RegString -Group "Capabilities" -Item "ApplicationDescription" -KeyPath $capKey -ValueName "ApplicationDescription" -Expected "PViewer - Fast Modern Photo and Image Viewer"
Check-RegString -Group "Capabilities" -Item "ApplicationIcon" -KeyPath $capKey -ValueName "ApplicationIcon" -Expected $iconRef
Add-Check -Group "Capabilities" -Item "FileAssociations key exists" -Passed (Test-Path -LiteralPath $faKey) -Expected "Present" -Actual (Test-Path -LiteralPath $faKey)

# 6. RegisteredApplications
Check-RegString -Group "RegisteredApplications" -Item "PViewer" -KeyPath "HKLM:\SOFTWARE\RegisteredApplications" -ValueName "PViewer" -Expected "SOFTWARE\PViewer\Capabilities"

# 7. Applications\PViewer.exe
$appKey = "HKLM:\SOFTWARE\Classes\Applications\PViewer.exe"
$supKey = "$appKey\SupportedTypes"
Add-Check -Group "Applications" -Item "Key exists" -Passed (Test-Path -LiteralPath $appKey) -Expected "Present" -Actual (Test-Path -LiteralPath $appKey)
Check-RegString -Group "Applications" -Item "FriendlyAppName" -KeyPath $appKey -ValueName "FriendlyAppName" -Expected "PViewer"
Check-RegString -Group "Applications" -Item "DefaultIcon (Default)" -KeyPath "$appKey\DefaultIcon" -ValueName "(Default)" -Expected $iconRef
Check-RegString -Group "Applications" -Item "shell\open\command (Default)" -KeyPath "$appKey\shell\open\command" -ValueName "(Default)" -Expected $openCmd
Add-Check -Group "Applications" -Item "SupportedTypes key exists" -Passed (Test-Path -LiteralPath $supKey) -Expected "Present" -Actual (Test-Path -LiteralPath $supKey)

# 8. Per-extension checks across all 42 extensions
foreach ($ext in $extensions) {
    $cleanExt = $ext.TrimStart('.').ToLowerInvariant()
    $progId = "PViewer.$cleanExt"

    # Capabilities\FileAssociations\<ext>
    Check-RegString -Group "FileAssociations" -Item $ext -KeyPath $faKey -ValueName $ext -Expected $progId

    # Applications\PViewer.exe\SupportedTypes\<ext>
    $stInfo = Get-RegValueInfo -KeyPath $supKey -ValueName $ext
    Add-Check -Group "SupportedTypes" -Item $ext -Passed $stInfo.ValueExists -Expected "Value present" -Actual $(if ($stInfo.ValueExists) { "Present ($($stInfo.Kind))" } else { "<missing>" })

    # ProgID key
    $progKey = "HKLM:\SOFTWARE\Classes\$progId"
    $progExists = Test-Path -LiteralPath $progKey
    Add-Check -Group "ProgID-Keys" -Item $progId -Passed $progExists -Expected "Present" -Actual $progExists
    Check-RegNonEmptyString -Group "ProgID-Names" -Item "$progId (Default)" -KeyPath $progKey -ValueName "(Default)"
    Check-RegNonEmptyString -Group "ProgID-FriendlyTypeName" -Item "$progId FriendlyTypeName" -KeyPath $progKey -ValueName "FriendlyTypeName"
    Check-RegString -Group "ProgID-Icons" -Item "$progId\DefaultIcon" -KeyPath "$progKey\DefaultIcon" -ValueName "(Default)" -Expected $iconRef
    Check-RegString -Group "ProgID-Commands" -Item "$progId\shell\open\command" -KeyPath "$progKey\shell\open\command" -ValueName "(Default)" -Expected $openCmd

    # OpenWithProgids
    $owpKey = "HKLM:\SOFTWARE\Classes\$ext\OpenWithProgids"
    $owpExists = Test-Path -LiteralPath $owpKey
    Add-Check -Group "OpenWithProgids-Keys" -Item "$ext\OpenWithProgids" -Passed $owpExists -Expected "Present" -Actual $owpExists
    $owpInfo = Get-RegValueInfo -KeyPath $owpKey -ValueName $progId
    Add-Check -Group "OpenWithProgids-Values" -Item "$ext -> $progId" -Passed $owpInfo.ValueExists -Expected "Value present" -Actual $(if ($owpInfo.ValueExists) { "Present ($($owpInfo.Kind))" } else { "<missing>" })
}

# Print formatted report
Write-Host "=== PViewer Windows Registration Verification ==="
Write-Host "InstallDir: $InstallDir"
Write-Host ""

$coreGroups = @("Files", "StartMenu", "Uninstall", "AppPaths", "Capabilities", "RegisteredApplications", "Applications")
$coreChecks = @($results | Where-Object { $coreGroups -contains $_.Group })
$coreChecks | Select-Object Status, Group, Item, Expected, Actual | Format-Table -AutoSize

Write-Host "=== Per-Extension Summary (42 Extensions) ==="
$extGroups = @(
    "FileAssociations", "SupportedTypes",
    "ProgID-Keys", "ProgID-Names", "ProgID-FriendlyTypeName", "ProgID-Icons", "ProgID-Commands",
    "OpenWithProgids-Keys", "OpenWithProgids-Values"
)
$extSummary = foreach ($g in $extGroups) {
    $rows = @($results | Where-Object { $_.Group -eq $g })
    $p = @($rows | Where-Object { $_.Passed }).Count
    $f = $rows.Count - $p
    [pscustomobject]@{
        Group = $g
        Status = if ($f -eq 0) { "PASS" } else { "FAIL" }
        Passed = $p
        Failed = $f
        Total = $rows.Count
    }
}
$extSummary | Format-Table -AutoSize

$failedRows = @($results | Where-Object { -not $_.Passed })
if ($failedRows.Count -gt 0) {
    Write-Host "=== Failed Checks ==="
    $failedRows | Select-Object Status, Group, Item, Expected, Actual | Format-Table -AutoSize
}

if ($Detailed) {
    Write-Host "=== Detailed Per-Extension Checks ==="
    $results | Where-Object { $extGroups -contains $_.Group } | Select-Object Status, Group, Item, Expected, Actual | Format-Table -AutoSize
}

# Read-only audit for PRD Section 9 / legacy installer drift
Write-Host "=== Read-Only Legacy Drift & Policy Audit ==="
$hasWinUI = Test-Path -LiteralPath (Join-Path $InstallDir "Microsoft.UI.Xaml.dll") -PathType Leaf
$hasMagick = Test-Path -LiteralPath (Join-Path $InstallDir "Magick.NET-Q16-AnyCPU.dll") -PathType Leaf
$flavor = if ($hasWinUI -or $hasMagick) { ".NET / WinUI 3 (legacy)" } elseif (Test-Path -LiteralPath $exePath -PathType Leaf) { "Rust (or non-.NET)" } else { "Not installed" }
$backupExists = Test-Path -LiteralPath "$InstallDir.dotnet-backup" -PathType Container

$hklmDefaultOwned = @()
$hkcuOwpPresent = @()
$userChoiceOwned = @()

foreach ($ext in $extensions) {
    $progId = "PViewer.$($ext.TrimStart('.').ToLowerInvariant())"
    $defInfo = Get-RegValueInfo -KeyPath "HKLM:\SOFTWARE\Classes\$ext" -ValueName "(Default)"
    if ($defInfo.ValueExists -and ([string]$defInfo.Value -eq $progId)) {
        $hklmDefaultOwned += $ext
    }
    $cuInfo = Get-RegValueInfo -KeyPath "HKCU:\Software\Classes\$ext\OpenWithProgids" -ValueName $progId
    if ($cuInfo.ValueExists) {
        $hkcuOwpPresent += $ext
    }
    $ucInfo = Get-RegValueInfo -KeyPath "HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\$ext\UserChoice" -ValueName "ProgId"
    if ($ucInfo.ValueExists -and ([string]$ucInfo.Value -like "PViewer*")) {
        $userChoiceOwned += $ext
    }
}

$expectedProgIds = New-Object System.Collections.Generic.HashSet[string]([System.StringComparer]::OrdinalIgnoreCase)
foreach ($ext in $extensions) {
    $null = $expectedProgIds.Add("PViewer.$($ext.TrimStart('.').ToLowerInvariant())")
}
$extraProgIds = @(Get-ChildItem -Path "HKLM:\SOFTWARE\Classes" -ErrorAction SilentlyContinue |
    Where-Object { $_.PSChildName -like "PViewer.*" -and -not $expectedProgIds.Contains($_.PSChildName) } |
    Select-Object -ExpandProperty PSChildName)

$faNames = if (Test-Path -LiteralPath $faKey) { @((Get-Item -LiteralPath $faKey).GetValueNames()) } else { @() }
$extraFa = @($faNames | Where-Object { $extensions -notcontains $_ })
$stNames = if (Test-Path -LiteralPath $supKey) { @((Get-Item -LiteralPath $supKey).GetValueNames()) } else { @() }
$extraSt = @($stNames | Where-Object { $extensions -notcontains $_ })

Write-Host "Installed build flavor          : $flavor"
Write-Host ".NET backup dir present         : $backupExists"
Write-Host "HKLM <.ext> (Default)=PViewer.* : $($hklmDefaultOwned.Count) / $($extensions.Count) ($($hklmDefaultOwned -join ' '))"
Write-Host "HKCU OpenWithProgids PViewer.*  : $($hkcuOwpPresent.Count) / $($extensions.Count)"
Write-Host "HKCU UserChoice PViewer.*       : $($userChoiceOwned.Count) / $($extensions.Count)"
Write-Host "Extra HKLM PViewer.* ProgIDs    : $(if ($extraProgIds.Count -eq 0) { 'None' } else { $extraProgIds -join ', ' })"
Write-Host "Extra FileAssociations entries  : $(if ($extraFa.Count -eq 0) { 'None' } else { $extraFa -join ', ' })"
Write-Host "Extra SupportedTypes entries    : $(if ($extraSt.Count -eq 0) { 'None' } else { $extraSt -join ', ' })"
Write-Host ""

$total = $results.Count
$passCount = @($results | Where-Object { $_.Passed }).Count
$failCount = $total - $passCount
Write-Host ("Summary: Total={0} | PASS={1} | FAIL={2}" -f $total, $passCount, $failCount)

if ($failCount -eq 0) {
    exit 0
} else {
    exit 1
}
