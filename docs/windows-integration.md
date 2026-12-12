# PViewer Windows Integration & Deployment

This document defines the Windows installation, shell registration, upgrade, and verification contract for PViewer.

PViewer installs to `C:\Program Files\PViewer` and registers ProgIDs, `Capabilities`, `RegisteredApplications`, `App Paths`, and Start Menu entries without overwriting existing Windows `UserChoice` defaults.

---

## 1. Registered File Extensions (42)

Canonical extension list matching `src/image/registry.rs`, `installer/PViewer.iss`, and `installer/Install-PViewer.ps1`:

```text
.jpg  .jpeg .jpe  .jfif .png  .gif  .bmp  .dib  .rle  .tif  .tiff .webp .ico  .cur
.heic .heif .avif .jxl  .psd  .tga  .pcx  .dds  .svg  .cr2  .cr3  .nef  .nrw  .arw
.dng  .orf  .rw2  .pef  .raf  .raw  .jp2  .j2k  .pbm  .pgm  .ppm  .qoi  .exr  .hdr
```

ProgID naming rule: `PViewer.<ext_without_dot_lowercase>` (for example, `.jpg` → `PViewer.jpg`, `.tiff` → `PViewer.tiff`).

---

## 2. Filesystem & Registry Contract (PRD §9.1)

### 2.1 Installed Files & Shortcut

| Item | Path | Notes |
|---|---|---|
| Install directory | `C:\Program Files\PViewer` | Fixed install root |
| Executable | `C:\Program Files\PViewer\PViewer.exe` | Copied from `target\release\PViewer.exe` |
| Application icon | `C:\Program Files\PViewer\PViewer.ico` | Copied from `assets\icons\PViewer.ico` |
| Uninstaller | `C:\Program Files\PViewer\Uninstall-PViewer.ps1` | Copied from `installer\Uninstall-PViewer.ps1` |
| Native codec DLLs | `C:\Program Files\PViewer\*.dll` | Optional runtime DLLs from `vendor\native\x64\` (e.g. `libheif.dll`, `libde265.dll`, `dav1d.dll`) |
| Visual C++ runtime | `C:\Program Files\PViewer\msvcp140.dll`, `vcruntime140.dll`, `vcruntime140_1.dll` | Only when the system-wide Visual C++ 2015-2022 Redistributable (x64) is missing or older than the build toolset, or with `-AppLocalVcRuntime`; copied from the Visual Studio redist folder |
| Native licenses | `C:\Program Files\PViewer\licenses\*.txt` | Third-party license texts from `vendor\native\licenses\` |
| .NET rollback backup | `C:\Program Files\PViewer.dotnet-backup` | Created automatically when upgrading from .NET; never deleted by installer or standard uninstall |
| Start Menu shortcut | `C:\ProgramData\Microsoft\Windows\Start Menu\Programs\PViewer.lnk` | Target: `PViewer.exe`, WorkingDir: `C:\Program Files\PViewer`, Icon: `PViewer.ico,0`, Desc: `PViewer - Modern Fast Image Viewer` |
| Install/Uninstall logs | `%LOCALAPPDATA%\PViewer\logs\install-<timestamp>.log` / `uninstall-<timestamp>.log` | Sanitized (env tokens instead of personal user paths) |

### 2.2 Registry Keys & Values

| Registry Path | Value Name | Type | Exact Value / Pattern | Install | Uninstall | Verify |
|---|---|---|---|---|---|---|
| `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PViewer` | `DisplayName` | `REG_SZ` | `PViewer` | Write | Delete key | Exact match |
| `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PViewer` | `DisplayVersion` | `REG_SZ` | `1.0.0` (or `-DisplayVersion`) | Write | Delete key | Non-empty `REG_SZ` |
| `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PViewer` | `Publisher` | `REG_SZ` | `PViewer` | Write | Delete key | Exact match |
| `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PViewer` | `DisplayIcon` | `REG_SZ` | `C:\Program Files\PViewer\PViewer.ico,0` | Write | Delete key | Exact match |
| `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PViewer` | `InstallLocation` | `REG_SZ` | `C:\Program Files\PViewer` | Write | Delete key | Exact match |
| `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PViewer` | `UninstallString` | `REG_SZ` | `powershell.exe -NoProfile -ExecutionPolicy Bypass -File "C:\Program Files\PViewer\Uninstall-PViewer.ps1"` | Write | Delete key | Exact match |
| `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PViewer` | `NoModify` | `REG_DWORD` | `1` | Write | Delete key | Exact match |
| `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PViewer` | `NoRepair` | `REG_DWORD` | `1` | Write | Delete key | Exact match |
| `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PViewer` | `EstimatedSize` | `REG_DWORD` | Install size in KB (`> 0`) | Write | Delete key | `> 0` `REG_DWORD` |
| `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\PViewer.exe` | `(Default)` | `REG_SZ` | `C:\Program Files\PViewer\PViewer.exe` | Write | Delete key | Exact match |
| `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\PViewer.exe` | `Path` | `REG_SZ` | `C:\Program Files\PViewer` | Write | Delete key | Exact match |
| `HKLM\SOFTWARE\PViewer\Capabilities` | `ApplicationName` | `REG_SZ` | `PViewer` | Write | Delete `PViewer` tree | Exact match |
| `HKLM\SOFTWARE\PViewer\Capabilities` | `ApplicationDescription` | `REG_SZ` | `PViewer - Fast Modern Photo and Image Viewer` | Write | Delete `PViewer` tree | Exact match |
| `HKLM\SOFTWARE\PViewer\Capabilities` | `ApplicationIcon` | `REG_SZ` | `C:\Program Files\PViewer\PViewer.ico,0` | Write | Delete `PViewer` tree | Exact match |
| `HKLM\SOFTWARE\PViewer\Capabilities\FileAssociations` | `<.ext>` (42 values) | `REG_SZ` | `PViewer.<ext>` | Write | Delete `PViewer` tree | All 42 match |
| `HKLM\SOFTWARE\RegisteredApplications` | `PViewer` | `REG_SZ` | `SOFTWARE\PViewer\Capabilities` | Write | Delete **value only** | Exact match |
| `HKLM\SOFTWARE\Classes\Applications\PViewer.exe` | `FriendlyAppName` | `REG_SZ` | `PViewer` | Write | Delete key | Exact match |
| `HKLM\SOFTWARE\Classes\Applications\PViewer.exe\DefaultIcon` | `(Default)` | `REG_SZ` | `C:\Program Files\PViewer\PViewer.ico,0` | Write | Delete key | Exact match |
| `HKLM\SOFTWARE\Classes\Applications\PViewer.exe\shell\open\command` | `(Default)` | `REG_SZ` | `"C:\Program Files\PViewer\PViewer.exe" "%1"` | Write | Delete key | Exact match |
| `HKLM\SOFTWARE\Classes\Applications\PViewer.exe\SupportedTypes` | `<.ext>` (42 values) | `REG_SZ` | `""` (empty string) | Write | Delete key | All 42 present |
| `HKLM\SOFTWARE\Classes\PViewer.<ext>` | `(Default)` | `REG_SZ` | `PViewer <EXT> Image` | Write | Delete key | Non-empty `REG_SZ` |
| `HKLM\SOFTWARE\Classes\PViewer.<ext>` | `FriendlyTypeName` | `REG_SZ` | `PViewer <EXT> Image` | Write | Delete key | Non-empty `REG_SZ` |
| `HKLM\SOFTWARE\Classes\PViewer.<ext>\DefaultIcon` | `(Default)` | `REG_SZ` | `C:\Program Files\PViewer\PViewer.ico,0` | Write | Delete key | Exact match |
| `HKLM\SOFTWARE\Classes\PViewer.<ext>\shell\open\command` | `(Default)` | `REG_SZ` | `"C:\Program Files\PViewer\PViewer.exe" "%1"` | Write | Delete key | Exact match |
| `HKLM\SOFTWARE\Classes\<.ext>\OpenWithProgids` | `PViewer.<ext>` | `REG_BINARY` | Zero-length binary (`byte[0]`) | Write | Delete **value only** | Value present |

> **Never written by the Rust installer:**
> - `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\<.ext>\UserChoice` (forbidden by PRD §9; defaults are chosen by the user in Windows Settings).
> - `HKLM\SOFTWARE\Classes\<.ext>\(Default)` (forbidden silent takeover).

---

## 3. Lifecycle Workflows (`installer\`)

### 3.1 Install & Upgrade (`installer\Install-PViewer.ps1`)
- **Parameters:**
  - `-SourceDir` (default: repository root; requires `target\release\PViewer.exe`, `assets\icons\PViewer.ico`, `installer\Uninstall-PViewer.ps1`; copies optional `vendor\native\x64\*.dll` and `vendor\native\licenses\*`).
  - `-InstallDir` (default: `C:\Program Files\PViewer`).
  - `-DisplayVersion` (default: `1.0.0`).
  - `-AppLocalVcRuntime` (copy the Visual C++ runtime DLLs next to `PViewer.exe` even when Windows has a suitable copy).
  - `-WhatIf` / `-Confirm` (`[CmdletBinding(SupportsShouldProcess = $true)]`).
- **Behavior:**
  1. Validates all required source files exist before elevating or mutating state.
  2. Elevates via UAC unless `-WhatIf` is active (dry-runs work unelevated).
  3. Stops any running `PViewer` process.
  4. **Legacy .NET detection & backup:** Checks for `Microsoft.UI.Xaml.dll` or `Magick.NET-Q16-AnyCPU.dll` inside `$InstallDir`. When detected, moves `$InstallDir` to `C:\Program Files\PViewer.dotnet-backup` (or a timestamped sibling `PViewer.dotnet-backup-<timestamp>` if `.dotnet-backup` already exists — an existing backup is never deleted or overwritten).
  5. Copies the Rust executable, icon, uninstaller, native DLLs, and licenses; computes `EstimatedSize` in KB.
     `PViewer.exe` (Skia) and the HEIF DLLs import `MSVCP140.dll` / `VCRUNTIME140(_1).dll`. The installer reads the
     linker version of those binaries from their PE headers (14.44 for the current build) and uses the system-wide
     Visual C++ runtime when the three DLLs in the 64-bit system folder have at least that file version (removing
     app-local copies left by an earlier install). The file versions are used because the redistributable's registry
     entries can disagree with the files. Otherwise it copies the three DLLs from the newest Visual Studio redist
     folder (found with `vswhere`) that is at least that version next to `PViewer.exe`, or logs a warning naming the
     redistributable to install.
  6. Creates the All-Users Start Menu shortcut and removes any duplicate per-user shortcut.
  7. Writes all PRD §9.1 registry entries idempotently without recreating existing keys (`Test-Path` guard before `New-Item -Force`, preserving sibling apps in `OpenWithProgids`).
  8. Calls `SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, 0, 0)`.
  9. Logs sanitized steps (no personal file paths) to `%LOCALAPPDATA%\PViewer\logs\install-<timestamp>.log` (skipped under `-WhatIf`).

### 3.2 Rollback to .NET (`installer\Uninstall-PViewer.ps1 -RestoreDotnetBackup`)
- Verifies `C:\Program Files\PViewer.dotnet-backup` exists (aborts cleanly if missing).
- Stops any running `PViewer`, deletes the Rust install directory, and moves `C:\Program Files\PViewer.dotnet-backup` back to `C:\Program Files\PViewer`.
- Preserves the §9.1 registry entries and Start Menu shortcut (which point to the same paths), updates `Uninstall\PViewer\EstimatedSize` to the restored .NET install size, and calls `SHChangeNotify(SHCNE_ASSOCCHANGED)`.

### 3.3 Clean Uninstall (`installer\Uninstall-PViewer.ps1`)
- Supports `-InstallDir`, `-RemoveUserData`, `-RestoreDotnetBackup`, and `-WhatIf`.
- Elevates via UAC unless `-WhatIf` is active.
- Stops running `PViewer` processes, deletes the Start Menu shortcut, removes all PViewer-owned §9.1 registry keys, removes **only** the `PViewer` value from `HKLM\SOFTWARE\RegisteredApplications`, and removes **only** `PViewer.<ext>` values from `HKLM\SOFTWARE\Classes\<.ext>\OpenWithProgids` (plus `HKCU\Software\Classes\<.ext>\OpenWithProgids` for legacy cleanup) — never deleting any `<.ext>` or `OpenWithProgids` key itself.
- Deletes `$InstallDir` while preserving `PViewer.dotnet-backup` if present.
- Deletes `%LOCALAPPDATA%\PViewer` only when `-RemoveUserData` is passed.
- Calls `SHChangeNotify(SHCNE_ASSOCCHANGED)`.

### 3.4 Verification (`installer\Test-PViewerRegistration.ps1`)
- Strictly read-only script checking all files, shortcut fields, Uninstall values, App Paths, Capabilities, RegisteredApplications, `Applications\PViewer.exe`, all 42 `FileAssociations`, `SupportedTypes`, `PViewer.<ext>` ProgIDs, and `HKLM\...\OpenWithProgids` entries (**410 checks total**).
- Also runs a read-only policy/drift audit (installed flavor, `.dotnet-backup` status, `HKLM\...\<.ext>\(Default)` ownership, `HKCU` `OpenWithProgids` presence, `UserChoice` count, extra keys).
- Exits `0` if all 410 checks pass; `1` otherwise.

---

## 4. Deviations & Legacy Installer Audit (Live .NET Installation)

Running `Test-PViewerRegistration.ps1` against the currently installed .NET PViewer (`C:\Program Files\PViewer`) confirmed all **410 / 410** PRD §9.1 checks pass, and revealed the following differences between the legacy script and PRD §9 / Rust requirements:

1. **Silent `HKLM\SOFTWARE\Classes\<.ext>\(Default)` overwrite (30 / 42 extensions):**
   - *Legacy behavior:* `LEGACY\installer\Install-PViewer.ps1` overwrote `HKLM\SOFTWARE\Classes\<.ext>\(Default)` whenever the existing value was blank or matched `IrfanView*`. On the live machine, 30 of 42 extensions currently have `(Default) = PViewer.<ext>`: `.jpg .png .tif .webp .heic .heif .avif .jxl .psd .tga .pcx .cr2 .cr3 .nef .nrw .arw .dng .orf .rw2 .pef .raf .raw .jp2 .j2k .pbm .pgm .ppm .qoi .exr .hdr`.
   - *Rust behavior:* **Removed.** Per PRD §9, the Rust installer never writes `UserChoice` or overwrites `<.ext>\(Default)` silently.
2. **Legacy `New-Item -Force` key-clobber risk on `OpenWithProgids`:**
   - *Legacy behavior:* Called `New-Item -Path $owpKey -Force` unconditionally, which in PowerShell's Registry provider deletes and recreates existing keys (destroying sibling values in `OpenWithProgids`).
   - *Rust behavior:* Guarded by `if (-not (Test-Path -LiteralPath $Path))` before `New-Item -Force`.
3. **Extra per-user `HKCU\Software\Classes\<.ext>\OpenWithProgids` writes (42 / 42 extensions):**
   - *Legacy behavior:* Wrote both `HKLM` and `HKCU` `OpenWithProgids`.
   - *Rust behavior:* Registers machine-wide in `HKLM` per PRD §9.1; uninstaller still removes any `HKCU` `PViewer.<ext>` `OpenWithProgids` value so upgrades/legacy cleanups leave no stale entries.
4. **Live `UserChoice` state:**
   - 33 / 42 extensions currently have `HKCU\...\Explorer\FileExts\<.ext>\UserChoice\ProgId = PViewer.<ext>` on the machine (all using the exact same `PViewer.<ext>` ProgID names that the Rust installer preserves).
5. **Logging & Start Menu icon cache hacks:**
   - *Legacy behavior:* Used `Start-Transcript` into the repository `logs\` folder (capturing username and machine details) and forcefully killed `SearchApp`/`SearchHost`/`StartMenuExperienceHost` to binary-patch Windows Search's `AppIconCache\125`.
   - *Rust behavior:* Writes sanitized logs to `%LOCALAPPDATA%\PViewer\logs\` without `Start-Transcript` and relies on `SHChangeNotify(SHCNE_ASSOCCHANGED)`.

---

## 5. Live Verification Results (`Test-PViewerRegistration.ps1`)

Executed read-only against the currently installed .NET version (`EXIT_CODE=0`):

```text
=== PViewer Windows Registration Verification ===
InstallDir: C:\Program Files\PViewer

Status Group                  Item                         Expected
------ -----                  ----                         --------
PASS   Files                  InstallDir exists            C:\Program Files\PViewer
PASS   Files                  PViewer.exe exists           C:\Program Files\PViewer\PViewer.exe
PASS   Files                  PViewer.ico exists           C:\Program Files\PViewer\PViewer.ico
PASS   Files                  Uninstall-PViewer.ps1 exists C:\Program Files\PViewer\Uninstall-PViewer.ps1
PASS   StartMenu              Shortcut exists              C:\ProgramData\Microsoft\Windows\Start Menu\Programs\PViewer.lnk
PASS   StartMenu              Shortcut TargetPath          C:\Program Files\PViewer\PViewer.exe
PASS   StartMenu              Shortcut WorkingDirectory    C:\Program Files\PViewer
PASS   StartMenu              Shortcut IconLocation        C:\Program Files\PViewer\PViewer.ico,0
PASS   Uninstall              Key exists                   Present
PASS   Uninstall              DisplayName                  PViewer (String)
PASS   Uninstall              DisplayVersion               <non-empty String>
PASS   Uninstall              Publisher                    PViewer (String)
PASS   Uninstall              DisplayIcon                  C:\Program Files\PViewer\PViewer.ico,0 (String)
PASS   Uninstall              InstallLocation              C:\Program Files\PViewer (String)
PASS   Uninstall              UninstallString              powershell.exe -NoProfile -ExecutionPolicy Bypass -File "C:\Program Files\PViewer\Uninstall-PViewer.ps1" (String)
PASS   Uninstall              NoModify                     1 (DWord)
PASS   Uninstall              NoRepair                     1 (DWord)
PASS   Uninstall              EstimatedSize                > 0 (DWord)
PASS   AppPaths               Key exists                   Present
PASS   AppPaths               (Default)                    C:\Program Files\PViewer\PViewer.exe (String)
PASS   AppPaths               Path                         C:\Program Files\PViewer (String)
PASS   Capabilities           Capabilities key exists      Present
PASS   Capabilities           ApplicationName              PViewer (String)
PASS   Capabilities           ApplicationDescription       PViewer - Fast Modern Photo and Image Viewer (String)
PASS   Capabilities           ApplicationIcon              C:\Program Files\PViewer\PViewer.ico,0 (String)
PASS   Capabilities           FileAssociations key exists  Present
PASS   RegisteredApplications PViewer                      SOFTWARE\PViewer\Capabilities (String)
PASS   Applications           Key exists                   Present
PASS   Applications           FriendlyAppName              PViewer (String)
PASS   Applications           DefaultIcon (Default)        C:\Program Files\PViewer\PViewer.ico,0 (String)
PASS   Applications           shell\open\command (Default) "C:\Program Files\PViewer\PViewer.exe" "%1" (String)
PASS   Applications           SupportedTypes key exists    Present

=== Per-Extension Summary (42 Extensions) ===
Group                   Status Passed Failed Total
-----                   ------ ------ ------ -----
FileAssociations        PASS       42      0    42
SupportedTypes          PASS       42      0    42
ProgID-Keys             PASS       42      0    42
ProgID-Names            PASS       42      0    42
ProgID-FriendlyTypeName PASS       42      0    42
ProgID-Icons            PASS       42      0    42
ProgID-Commands         PASS       42      0    42
OpenWithProgids-Keys    PASS       42      0    42
OpenWithProgids-Values  PASS       42      0    42

=== Read-Only Legacy Drift & Policy Audit ===
Installed build flavor          : .NET / WinUI 3 (legacy)
.NET backup dir present         : False
HKLM <.ext> (Default)=PViewer.* : 30 / 42 (.jpg .png .tif .webp .heic .heif .avif .jxl .psd .tga .pcx .cr2 .cr3 .nef .nrw .arw .dng .orf .rw2 .pef .raf .raw .jp2 .j2k .pbm .pgm .ppm .qoi .exr .hdr)
HKCU OpenWithProgids PViewer.*  : 42 / 42
HKCU UserChoice PViewer.*       : 33 / 42
Extra HKLM PViewer.* ProgIDs    : None
Extra FileAssociations entries  : None
Extra SupportedTypes entries    : None

Summary: Total=410 | PASS=410 | FAIL=0
EXIT_CODE=0
```

---

## 6. Dry-Run Verification Outputs (`-WhatIf`)

### 6.1 `Install-PViewer.ps1 -WhatIf -SourceDir <dummy-build>` (trimmed)

```text
What if: Performing the operation "Write sanitized install log" on target "%LOCALAPPDATA%\PViewer\logs\install-20261211-130745.log".
=== Installing PViewer (Rust) to C:\Program Files\PViewer ===
Detected existing .NET installation; moving to 'C:\Program Files\PViewer.dotnet-backup' for rollback safety.
What if: Performing the operation "Move existing .NET install to 'C:\Program Files\PViewer.dotnet-backup'" on target "C:\Program Files\PViewer".
What if: Performing the operation "Create installation directory" on target "C:\Program Files\PViewer".
What if: Performing the operation "Create licenses directory" on target "C:\Program Files\PViewer\licenses".
What if: Performing the operation "Copy target\release\PViewer.exe" on target "C:\Program Files\PViewer\PViewer.exe".
What if: Performing the operation "Copy assets\icons\PViewer.ico" on target "C:\Program Files\PViewer\PViewer.ico".
What if: Performing the operation "Copy installer\Uninstall-PViewer.ps1" on target "C:\Program Files\PViewer\Uninstall-PViewer.ps1".
What if: Performing the operation "Copy vendor\native\x64\libheif.dll" on target "C:\Program Files\PViewer\libheif.dll".
What if: Performing the operation "Copy vendor\native\licenses\libheif-LICENSE.txt" on target "C:\Program Files\PViewer\licenses\libheif-LICENSE.txt".
What if: Performing the operation "Create Start Menu shortcut -> 'C:\Program Files\PViewer\PViewer.exe'" on target "C:\ProgramData\Microsoft\Windows\Start Menu\Programs\PViewer.lnk".
What if: Performing the operation "Set String value = 'PViewer'" on target "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PViewer [DisplayName]".
...
What if: Performing the operation "Set DWord value = '32'" on target "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PViewer [EstimatedSize]".
What if: Performing the operation "Set String value = 'C:\Program Files\PViewer\PViewer.exe'" on target "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\PViewer.exe [(Default)]".
What if: Performing the operation "Set String value = 'C:\Program Files\PViewer'" on target "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\PViewer.exe [Path]".
What if: Performing the operation "Set String value = 'PViewer'" on target "HKLM:\SOFTWARE\PViewer\Capabilities [ApplicationName]".
...
What if: Performing the operation "Set String value = 'SOFTWARE\PViewer\Capabilities'" on target "HKLM:\SOFTWARE\RegisteredApplications [PViewer]".
What if: Performing the operation "Set String value = 'PViewer'" on target "HKLM:\SOFTWARE\Classes\Applications\PViewer.exe [FriendlyAppName]".
...
What if: Performing the operation "Set String value = 'PViewer.jpg'" on target "HKLM:\SOFTWARE\PViewer\Capabilities\FileAssociations [.jpg]".
What if: Performing the operation "Set String value = ''" on target "HKLM:\SOFTWARE\Classes\Applications\PViewer.exe\SupportedTypes [.jpg]".
What if: Performing the operation "Set String value = 'PViewer JPG Image'" on target "HKLM:\SOFTWARE\Classes\PViewer.jpg [(Default)]".
What if: Performing the operation "Set String value = 'PViewer JPG Image'" on target "HKLM:\SOFTWARE\Classes\PViewer.jpg [FriendlyTypeName]".
What if: Performing the operation "Set String value = 'C:\Program Files\PViewer\PViewer.ico,0'" on target "HKLM:\SOFTWARE\Classes\PViewer.jpg\DefaultIcon [(Default)]".
What if: Performing the operation "Set String value = '"C:\Program Files\PViewer\PViewer.exe" "%1"'" on target "HKLM:\SOFTWARE\Classes\PViewer.jpg\shell\open\command [(Default)]".
What if: Performing the operation "Set Binary value = '<empty binary>'" on target "HKLM:\SOFTWARE\Classes\.jpg\OpenWithProgids [PViewer.jpg]".
... (repeated identically for all 42 extensions through .hdr) ...
What if: Performing the operation "Call SHChangeNotify(SHCNE_ASSOCCHANGED)" on target "Windows Shell".
=== PViewer Installation Complete (EstimatedSize: 32 KB) ===
INSTALL_WHATIF_EXIT=0
```

### 6.2 `Uninstall-PViewer.ps1 -WhatIf` (trimmed)

```text
What if: Performing the operation "Write sanitized uninstall log" on target "%LOCALAPPDATA%\PViewer\logs\uninstall-20261211-130747.log".
=== Uninstalling PViewer ===
What if: Performing the operation "Remove Start Menu shortcut" on target "C:\ProgramData\Microsoft\Windows\Start Menu\Programs\PViewer.lnk".
What if: Performing the operation "Remove registry key" on target "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PViewer".
What if: Performing the operation "Remove registry key" on target "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\PViewer.exe".
What if: Performing the operation "Remove registry key" on target "HKLM:\SOFTWARE\PViewer".
What if: Performing the operation "Remove registry value" on target "HKLM:\SOFTWARE\RegisteredApplications [PViewer]".
What if: Performing the operation "Remove registry key" on target "HKLM:\SOFTWARE\Classes\Applications\PViewer.exe".
What if: Performing the operation "Remove registry key" on target "HKLM:\SOFTWARE\Classes\PViewer.jpg".
What if: Performing the operation "Remove registry value" on target "HKLM:\SOFTWARE\Classes\.jpg\OpenWithProgids [PViewer.jpg]".
What if: Performing the operation "Remove registry value" on target "HKCU:\Software\Classes\.jpg\OpenWithProgids [PViewer.jpg]".
... (repeated cleanly for all 42 extensions through .hdr; never removes any <.ext> key) ...
What if: Performing the operation "Remove installation directory" on target "C:\Program Files\PViewer".
What if: Performing the operation "Call SHChangeNotify(SHCNE_ASSOCCHANGED)" on target "Windows Shell".
=== PViewer Uninstall Complete ===
UNINSTALL_WHATIF_EXIT=0
```

Running `Uninstall-PViewer.ps1 -RestoreDotnetBackup -WhatIf` when `C:\Program Files\PViewer.dotnet-backup` does not exist fails fast before making any change:

```text
Rollback failed: backup directory 'C:\Program Files\PViewer.dotnet-backup' does not exist.
```
