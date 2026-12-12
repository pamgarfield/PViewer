<#
.SYNOPSIS
  Compares the Rust screenshots (tests/ui/screenshots) with the legacy references
  (tests/ui/reference) pixel by pixel and writes tests/ui/report.md plus diff images.

.DESCRIPTION
  For every screenshot with a reference of the same name:
    * mean absolute difference over all channels, in percent of 255;
    * share of pixels whose largest channel difference exceeds -Threshold (default 24);
    * a diff image: differing pixels red, the rest the dimmed reference.
  The live-window references (more-menu, zoom-flyout: 1264 x 732 with the DWM border) are
  cropped to the 1262 x 730 content area first.

.EXAMPLE
  powershell -File tests\ui\compare.ps1
#>
param(
    [string]$ReferenceDir = (Join-Path $PSScriptRoot "reference"),
    [string]$ScreenshotDir = (Join-Path $PSScriptRoot "screenshots"),
    [string]$DiffDir = (Join-Path $PSScriptRoot "screenshots\diff"),
    [string]$Report = (Join-Path $PSScriptRoot "report.md"),
    [int]$Threshold = 24
)

$ErrorActionPreference = "Stop"
Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @"
using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;

public static class PvDiff
{
    public static Bitmap Load(string path, int x, int y, int w, int h)
    {
        using (var src = new Bitmap(path))
        {
            if (w <= 0) { w = src.Width; h = src.Height; }
            return src.Clone(new Rectangle(x, y, w, h), PixelFormat.Format32bppArgb);
        }
    }

    static byte[] Bytes(Bitmap b)
    {
        var data = b.LockBits(new Rectangle(0, 0, b.Width, b.Height), ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
        var bytes = new byte[data.Stride * b.Height];
        Marshal.Copy(data.Scan0, bytes, 0, bytes.Length);
        b.UnlockBits(data);
        return bytes;
    }

    // Returns { mean absolute difference in % of 255, % of pixels over the threshold }.
    public static double[] Compare(Bitmap reference, Bitmap actual, string diffPath, int threshold)
    {
        int w = reference.Width, h = reference.Height;
        byte[] a = Bytes(reference), b = Bytes(actual);
        var diff = new byte[a.Length];
        long sum = 0, over = 0;
        for (int i = 0; i < a.Length; i += 4)
        {
            int db = Math.Abs(a[i] - b[i]), dg = Math.Abs(a[i + 1] - b[i + 1]), dr = Math.Abs(a[i + 2] - b[i + 2]);
            sum += db + dg + dr;
            int max = Math.Max(db, Math.Max(dg, dr));
            if (max > threshold)
            {
                over++;
                diff[i] = 0; diff[i + 1] = 0; diff[i + 2] = 255;
            }
            else
            {
                byte luma = (byte)((a[i] * 29 + a[i + 1] * 150 + a[i + 2] * 77) >> 10);
                diff[i] = luma; diff[i + 1] = luma; diff[i + 2] = luma;
            }
            diff[i + 3] = 255;
        }
        using (var img = new Bitmap(w, h, PixelFormat.Format32bppArgb))
        {
            var data = img.LockBits(new Rectangle(0, 0, w, h), ImageLockMode.WriteOnly, PixelFormat.Format32bppArgb);
            Marshal.Copy(diff, 0, data.Scan0, diff.Length);
            img.UnlockBits(data);
            img.Save(diffPath, ImageFormat.Png);
        }
        long pixels = (long)w * h;
        return new double[] { 100.0 * sum / (pixels * 3.0 * 255.0), 100.0 * over / pixels };
    }
}
"@

New-Item -ItemType Directory -Force $DiffDir | Out-Null
$rows = @()
$shots = Get-ChildItem $ScreenshotDir -Filter "pviewer-*.png" | Sort-Object Name
foreach ($shot in $shots) {
    $refPath = Join-Path $ReferenceDir $shot.Name
    if (-not (Test-Path $refPath)) { continue }
    $probe = [System.Drawing.Image]::FromFile($refPath)
    $rw = $probe.Width; $rh = $probe.Height
    $probe.Dispose()
    $live = ($rw -eq 1264 -and $rh -eq 732)
    $reference = if ($live) { [PvDiff]::Load($refPath, 1, 1, 1262, 730) } else { [PvDiff]::Load($refPath, 0, 0, 0, 0) }
    $actual = [PvDiff]::Load($shot.FullName, 0, 0, 0, 0)
    $size = "{0}x{1}" -f $actual.Width, $actual.Height
    if ($reference.Width -ne $actual.Width -or $reference.Height -ne $actual.Height) {
        $rows += "| ``{0}`` | {1} | size differs (reference {2}x{3}) | | |" -f $shot.Name, $size, $reference.Width, $reference.Height
        "{0,-32} size differs" -f $shot.Name
    }
    else {
        $diffPath = Join-Path $DiffDir $shot.Name
        $r = [PvDiff]::Compare($reference, $actual, $diffPath, $Threshold)
        $rows += "| ``{0}`` | {1}{2} | {3:N2} % | {4:N2} % | [diff](screenshots/diff/{0}) |" -f $shot.Name, $size, $(if ($live) { " (live ref. cropped)" } else { "" }), $r[0], $r[1]
        "{0,-32} mean {1,6:N2} %   >{2}: {3,6:N2} %" -f $shot.Name, $r[0], $Threshold, $r[1]
    }
    $reference.Dispose(); $actual.Dispose()
}

$lines = @(
    "# UI comparison: Rust vs legacy screenshots",
    "",
    ("Generated {0} by ``tests/ui/compare.ps1`` (threshold {1}). Screenshots: ``tests/ui/capture-rust.ps1``; references: ``tests/ui/reference`` (legacy app, 125 % scaling)." -f (Get-Date -Format "yyyy-MM-dd HH:mm"), $Threshold),
    "",
    "| Screenshot | Size | Mean abs. diff | Pixels > threshold | Diff image |",
    "|---|---|---:|---:|---|"
) + $rows
Set-Content -Path $Report -Value $lines -Encoding UTF8
"Report: $Report"
