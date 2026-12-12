<#
.SYNOPSIS
  Captures the Rust PViewer screenshots that correspond to the legacy references.

.DESCRIPTION
  Runs PViewer.exe once per state with /screenshot and /auto-exit, using a throw-away data
  directory (PVIEWER_DATA_DIR) so the user's settings, recent files and logs are never touched.
  Output names follow tests/ui/reference: pviewer-<theme>-<state>.png. The more-menu and
  zoom-flyout states use the /state=menu and /state=zoom demo states (the legacy references for
  those were live-window captures).

.EXAMPLE
  powershell -File tests\ui\capture-rust.ps1
  powershell -File tests\ui\capture-rust.ps1 -Exe target\debug\PViewer.exe
#>
param(
    [string]$Exe,
    [string]$OutDir = (Join-Path $PSScriptRoot "screenshots")
)

$ErrorActionPreference = "Stop"
$root = Resolve-Path (Join-Path $PSScriptRoot "..\..")
if (-not $Exe) {
    $release = Join-Path $root "target\release\PViewer.exe"
    $Exe = if (Test-Path $release) { $release } else { Join-Path $root "target\debug\PViewer.exe" }
}
$Exe = (Resolve-Path $Exe).Path
$sample = (Resolve-Path (Join-Path $PSScriptRoot "reference\sample-capture.png")).Path
New-Item -ItemType Directory -Force $OutDir | Out-Null

$data = Join-Path ([System.IO.Path]::GetTempPath()) ("pviewer-ui-capture-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force $data | Out-Null
$env:PVIEWER_DATA_DIR = $data

$states = @(
    @{ Name = "initial";     Args = @() },
    @{ Name = "loaded";      Args = @("`"$sample`"") },
    @{ Name = "settings";    Args = @("`"$sample`"", "/state=settings") },
    @{ Name = "info";        Args = @("`"$sample`"", "/state=info") },
    @{ Name = "more-menu";   Args = @("`"$sample`"", "/state=menu") },
    @{ Name = "zoom-flyout"; Args = @("`"$sample`"", "/state=zoom") }
)

$failures = 0
try {
    foreach ($theme in @("dark", "light")) {
        foreach ($state in $states) {
            $out = Join-Path $OutDir ("pviewer-{0}-{1}.png" -f $theme, $state.Name)
            $arguments = $state.Args + @("/theme=$theme", "`"/screenshot=$out`"", "/auto-exit")
            # A stale file would pass for a new capture: PViewer only logs a failed save.
            Remove-Item -LiteralPath $out -Force -ErrorAction SilentlyContinue
            if (Test-Path -LiteralPath $out) { throw "Cannot replace $out (is it open somewhere?)" }
            $watch = [System.Diagnostics.Stopwatch]::StartNew()
            $p = Start-Process -FilePath $Exe -ArgumentList $arguments -Wait -PassThru
            $ok = ($p.ExitCode -eq 0) -and (Test-Path -LiteralPath $out)
            if (-not $ok) { $failures++ }
            "{0,-32} exit {1}  {2,5} ms  {3}" -f (Split-Path $out -Leaf), $p.ExitCode, $watch.ElapsedMilliseconds, $(if ($ok) { "ok" } else { "FAILED" })
        }
    }
    $crash = Join-Path $data "logs\unhandled.txt"
    if (Test-Path $crash) {
        $failures++
        "unhandled.txt was written:"
        Get-Content $crash
    }
}
finally {
    Remove-Item Env:\PVIEWER_DATA_DIR -ErrorAction SilentlyContinue
    Remove-Item -Recurse -Force $data -ErrorAction SilentlyContinue
}
if ($failures -gt 0) { exit 1 }
