; PViewer Windows Setup Script (Inno Setup 6)
; Builds dist\PViewer-<Version>-Setup.exe with full 42-format Windows registration.

#ifndef MyAppVersion
  #define MyAppVersion "1.0.0"
#endif

#define MyAppName "PViewer"
#define MyAppPublisher "pamgarfield"
#define MyAppURL "https://github.com/pamgarfield/PViewer"
#define MyAppExeName "PViewer.exe"

[Setup]
AppId={{7E8E4A21-6C5F-4A4E-9B4C-3F9A8A1D2B10}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}/issues
AppUpdatesURL={#MyAppURL}/releases
DefaultDirName={autopf}\{#MyAppName}
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
DisableProgramGroupPage=yes
LicenseFile=..\LICENSE
OutputDir=..\dist
OutputBaseFilename=PViewer-{#MyAppVersion}-Setup
SetupIconFile=..\assets\icons\PViewer.ico
UninstallDisplayIcon={app}\PViewer.ico
UninstallDisplayName={#MyAppName}
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=admin
ChangesAssociations=yes
CloseApplications=yes
RestartApplications=no
VersionInfoVersion={#MyAppVersion}.0
VersionInfoProductName={#MyAppName}
VersionInfoDescription={#MyAppName} Setup
VersionInfoCompany={#MyAppPublisher}
VersionInfoCopyright=Copyright (C) 2026 {#MyAppPublisher}

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\target\release\PViewer.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\assets\icons\PViewer.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
; Native HEIF/AVIF decoders and their third-party licenses
Source: "..\vendor\native\x64\*.dll"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "..\vendor\native\licenses\*"; DestDir: "{app}\licenses"; Flags: ignoreversion skipifsourcedoesntexist
#ifdef VcRedistDir
; App-local Visual C++ runtime fallback when system System32 lacks the required CRT DLLs
Source: "{#VcRedistDir}\msvcp140.dll"; DestDir: "{app}"; Flags: ignoreversion; Check: NeedsVcRuntime
Source: "{#VcRedistDir}\vcruntime140.dll"; DestDir: "{app}"; Flags: ignoreversion; Check: NeedsVcRuntime
Source: "{#VcRedistDir}\vcruntime140_1.dll"; DestDir: "{app}"; Flags: ignoreversion; Check: NeedsVcRuntime
#endif

[Icons]
Name: "{commonprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\PViewer.ico"; Comment: "PViewer - Fast Modern Photo and Image Viewer"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\PViewer.ico"; Comment: "PViewer - Fast Modern Photo and Image Viewer"; Tasks: desktopicon

[Registry]
; App Paths
Root: HKLM; Subkey: "SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\PViewer.exe"; ValueType: string; ValueName: ""; ValueData: "{app}\PViewer.exe"; Flags: uninsdeletekey
Root: HKLM; Subkey: "SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\PViewer.exe"; ValueType: string; ValueName: "Path"; ValueData: "{app}"

; Capabilities & RegisteredApplications (Windows Settings -> Default apps)
Root: HKLM; Subkey: "SOFTWARE\PViewer"; Flags: uninsdeletekey
Root: HKLM; Subkey: "SOFTWARE\PViewer\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "PViewer"
Root: HKLM; Subkey: "SOFTWARE\PViewer\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "PViewer - Fast Modern Photo and Image Viewer"
Root: HKLM; Subkey: "SOFTWARE\PViewer\Capabilities"; ValueType: string; ValueName: "ApplicationIcon"; ValueData: "{app}\PViewer.ico,0"
Root: HKLM; Subkey: "SOFTWARE\RegisteredApplications"; ValueType: string; ValueName: "PViewer"; ValueData: "SOFTWARE\PViewer\Capabilities"; Flags: uninsdeletevalue

; Applications\PViewer.exe
Root: HKLM; Subkey: "SOFTWARE\Classes\Applications\PViewer.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "PViewer"; Flags: uninsdeletekey
Root: HKLM; Subkey: "SOFTWARE\Classes\Applications\PViewer.exe\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\PViewer.ico,0"
Root: HKLM; Subkey: "SOFTWARE\Classes\Applications\PViewer.exe\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\PViewer.exe"" ""%1"""

; 42 Supported Image Format Associations (ProgIDs + OpenWithProgids; never overwrites UserChoice)
#dim Exts[42]
#define Exts[0] "jpg"
#define Exts[1] "jpeg"
#define Exts[2] "jpe"
#define Exts[3] "jfif"
#define Exts[4] "png"
#define Exts[5] "gif"
#define Exts[6] "bmp"
#define Exts[7] "dib"
#define Exts[8] "rle"
#define Exts[9] "tif"
#define Exts[10] "tiff"
#define Exts[11] "webp"
#define Exts[12] "ico"
#define Exts[13] "cur"
#define Exts[14] "heic"
#define Exts[15] "heif"
#define Exts[16] "avif"
#define Exts[17] "jxl"
#define Exts[18] "psd"
#define Exts[19] "tga"
#define Exts[20] "pcx"
#define Exts[21] "dds"
#define Exts[22] "svg"
#define Exts[23] "cr2"
#define Exts[24] "cr3"
#define Exts[25] "nef"
#define Exts[26] "nrw"
#define Exts[27] "arw"
#define Exts[28] "dng"
#define Exts[29] "orf"
#define Exts[30] "rw2"
#define Exts[31] "pef"
#define Exts[32] "raf"
#define Exts[33] "raw"
#define Exts[34] "jp2"
#define Exts[35] "j2k"
#define Exts[36] "pbm"
#define Exts[37] "pgm"
#define Exts[38] "ppm"
#define Exts[39] "qoi"
#define Exts[40] "exr"
#define Exts[41] "hdr"

#define I 0
#sub RegisterExt
  #define private ExtLower LowerCase(Exts[I])
  #define private ExtUpper UpperCase(Exts[I])
Root: HKLM; Subkey: "SOFTWARE\PViewer\Capabilities\FileAssociations"; ValueType: string; ValueName: ".{#ExtLower}"; ValueData: "PViewer.{#ExtLower}"
Root: HKLM; Subkey: "SOFTWARE\Classes\Applications\PViewer.exe\SupportedTypes"; ValueType: string; ValueName: ".{#ExtLower}"; ValueData: ""
Root: HKLM; Subkey: "SOFTWARE\Classes\PViewer.{#ExtLower}"; ValueType: string; ValueName: ""; ValueData: "PViewer {#ExtUpper} Image"; Flags: uninsdeletekey
Root: HKLM; Subkey: "SOFTWARE\Classes\PViewer.{#ExtLower}"; ValueType: string; ValueName: "FriendlyTypeName"; ValueData: "PViewer {#ExtUpper} Image"
Root: HKLM; Subkey: "SOFTWARE\Classes\PViewer.{#ExtLower}\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\PViewer.ico,0"
Root: HKLM; Subkey: "SOFTWARE\Classes\PViewer.{#ExtLower}\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\PViewer.exe"" ""%1"""
Root: HKLM; Subkey: "SOFTWARE\Classes\.{#ExtLower}\OpenWithProgids"; ValueType: binary; ValueName: "PViewer.{#ExtLower}"; ValueData: ""; Flags: uninsdeletevalue
#endsub
#for {I = 0; I < 42; I++} RegisterExt

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent

[Code]
function NeedsVcRuntime: Boolean;
begin
  Result :=
    (not FileExists(ExpandConstant('{sys}\msvcp140.dll'))) or
    (not FileExists(ExpandConstant('{sys}\vcruntime140.dll'))) or
    (not FileExists(ExpandConstant('{sys}\vcruntime140_1.dll')));
end;
