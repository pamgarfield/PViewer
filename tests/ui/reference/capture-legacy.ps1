[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'

$ExePath = 'C:\Program Files\PViewer\PViewer.exe'
$RefDir = 'C:\Users\pam\Documents\Rewrite PViewer\tests\ui\reference'
$SamplePath = Join-Path $RefDir 'sample-capture.png'
$LegacySampleSource = 'C:\Users\pam\Documents\ORGANIZED\Projects\PViewer\research\sample-capture.png'
$SettingsPath = Join-Path $env:LOCALAPPDATA 'PViewer\settings.json'
$BackupPath = Join-Path $env:LOCALAPPDATA 'PViewer\settings.json.audit-backup'

if (-not (Test-Path -LiteralPath $ExePath)) {
    throw "Legacy executable not found: $ExePath"
}
if (-not (Test-Path -LiteralPath $SettingsPath)) {
    throw "User settings.json not found: $SettingsPath"
}
if (Test-Path -LiteralPath $BackupPath) {
    throw "Backup file already exists at $BackupPath; aborting to avoid overwriting an existing backup."
}

New-Item -ItemType Directory -Path $RefDir -Force | Out-Null
Copy-Item -LiteralPath $LegacySampleSource -Destination $SamplePath -Force

Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms

Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;

public static class Win32Audit
{
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT
    {
        public int Left;
        public int Top;
        public int Right;
        public int Bottom;
        public int Width { get { return Right - Left; } }
        public int Height { get { return Bottom - Top; } }
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct POINT
    {
        public int X;
        public int Y;
        public POINT(int x, int y) { X = x; Y = y; }
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct MINMAXINFO
    {
        public POINT ptReserved;
        public POINT ptMaxSize;
        public POINT ptMaxPosition;
        public POINT ptMinTrackSize;
        public POINT ptMaxTrackSize;
    }

    [DllImport("user32.dll")]
    public static extern bool SetProcessDpiAwarenessContext(IntPtr value);

    [DllImport("user32.dll")]
    public static extern uint GetDpiForSystem();

    [DllImport("user32.dll")]
    public static extern uint GetDpiForWindow(IntPtr hwnd);

    [DllImport("user32.dll")]
    public static extern int GetSystemMetrics(int nIndex);

    [DllImport("user32.dll")]
    public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);

    [DllImport("user32.dll")]
    public static extern bool GetClientRect(IntPtr hWnd, out RECT lpRect);

    [DllImport("dwmapi.dll")]
    public static extern int DwmGetWindowAttribute(IntPtr hwnd, int dwAttribute, out RECT pvAttribute, int cbAttribute);

    [DllImport("user32.dll")]
    public static extern bool SetForegroundWindow(IntPtr hWnd);

    [DllImport("user32.dll")]
    public static extern IntPtr GetForegroundWindow();

    [DllImport("user32.dll")]
    public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);

    [DllImport("user32.dll")]
    public static extern bool SetWindowPos(IntPtr hWnd, IntPtr hWndInsertAfter, int X, int Y, int cx, int cy, uint uFlags);

    [DllImport("user32.dll")]
    public static extern bool SetCursorPos(int X, int Y);

    [DllImport("user32.dll")]
    public static extern void mouse_event(uint dwFlags, int dx, int dy, uint dwData, UIntPtr dwExtraInfo);

    public static void MoveAbs(int x, int y)
    {
        int sw = GetSystemMetrics(0);
        int sh = GetSystemMetrics(1);
        int ax = (int)Math.Round(x * 65535.0 / Math.Max(1, sw - 1));
        int ay = (int)Math.Round(y * 65535.0 / Math.Max(1, sh - 1));
        mouse_event(0x0001 | 0x8000, ax, ay, 0, UIntPtr.Zero);
    }

    [DllImport("user32.dll", CharSet = CharSet.Auto)]
    public static extern IntPtr SendMessage(IntPtr hWnd, uint Msg, IntPtr wParam, ref MINMAXINFO lParam);

    public static RECT GetVisibleBounds(IntPtr hwnd)
    {
        RECT r;
        int hr = DwmGetWindowAttribute(hwnd, 9, out r, Marshal.SizeOf(typeof(RECT)));
        if (hr != 0 || r.Width <= 0 || r.Height <= 0)
        {
            GetWindowRect(hwnd, out r);
        }
        return r;
    }

    public static void BringToTop(IntPtr hwnd)
    {
        ShowWindow(hwnd, 9); // SW_RESTORE
        SetWindowPos(hwnd, new IntPtr(-1), 0, 0, 0, 0, 0x0001 | 0x0002); // HWND_TOPMOST | NOSIZE | NOMOVE
        SetWindowPos(hwnd, new IntPtr(-2), 0, 0, 0, 0, 0x0001 | 0x0002); // HWND_NOTOPMOST
        SetForegroundWindow(hwnd);
    }

    public static void LeftClick(int x, int y)
    {
        MoveAbs(x, y);
        System.Threading.Thread.Sleep(60);
        mouse_event(0x0002, 0, 0, 0, UIntPtr.Zero);
        System.Threading.Thread.Sleep(40);
        mouse_event(0x0004, 0, 0, 0, UIntPtr.Zero);
    }
}
"@

# DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 = -4
$null = [Win32Audit]::SetProcessDpiAwarenessContext([IntPtr](-4))

$sysDpi = [Win32Audit]::GetDpiForSystem()
$scrW = [Win32Audit]::GetSystemMetrics(0)
$scrH = [Win32Audit]::GetSystemMetrics(1)
Write-Output ("System DPI: {0} ({1}%), Screen: {2}x{3}" -f $sysDpi, [Math]::Round($sysDpi * 100.0 / 96.0), $scrW, $scrH)

function Start-PViewerProcess([string]$ArgLine) {
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $ExePath
    $psi.Arguments = $ArgLine
    $psi.UseShellExecute = $false
    return [System.Diagnostics.Process]::Start($psi)
}

function Close-Gracefully([System.Diagnostics.Process]$Proc, [int]$TimeoutMs = 10000) {
    if ($null -eq $Proc) { return $true }
    try {
        if ($Proc.HasExited) { return $true }
        $null = $Proc.CloseMainWindow()
        if ($Proc.WaitForExit($TimeoutMs)) {
            return $true
        }
        $Proc.Kill()
        $null = $Proc.WaitForExit(3000)
        return $false
    } catch {
        try {
            if (-not $Proc.HasExited) {
                $Proc.Kill()
                $null = $Proc.WaitForExit(3000)
            }
        } catch {}
        return $false
    }
}

function Wait-ForWindowAndElement([System.Diagnostics.Process]$Proc, [string]$AutomationId, [int]$TimeoutMs = 12000) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $root = [System.Windows.Automation.AutomationElement]::RootElement
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        if ($Proc.HasExited) { throw "Process exited prematurely with code $($Proc.ExitCode)" }
        $Proc.Refresh()
        if ($Proc.MainWindowHandle -ne [IntPtr]::Zero) {
            try {
                $win = [System.Windows.Automation.AutomationElement]::FromHandle($Proc.MainWindowHandle)
                if ($null -ne $win) {
                    $cond = New-Object System.Windows.Automation.PropertyCondition(
                        [System.Windows.Automation.AutomationElement]::AutomationIdProperty,
                        $AutomationId
                    )
                    $el = $win.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond)
                    if ($null -ne $el) {
                        return @{ Window = $win; Element = $el }
                    }
                }
            } catch {}
        }
        Start-Sleep -Milliseconds 150
    }
    throw "Timed out waiting for MainWindowHandle / AutomationId '$AutomationId'."
}

function Find-ByAutomationId([System.Windows.Automation.AutomationElement]$Win, [string]$AutomationId) {
    $cond = New-Object System.Windows.Automation.PropertyCondition(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty,
        $AutomationId
    )
    return $Win.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond)
}

function Get-ProcessPopupBounds([int]$PidValue, [IntPtr]$MainHwnd, [System.Windows.Automation.AutomationElement]$MainWin) {
    $rects = @()
    $root = [System.Windows.Automation.AutomationElement]::RootElement
    $pidCond = New-Object System.Windows.Automation.PropertyCondition(
        [System.Windows.Automation.AutomationElement]::ProcessIdProperty,
        $PidValue
    )
    try {
        $topWins = $root.FindAll([System.Windows.Automation.TreeScope]::Children, $pidCond)
        foreach ($tw in $topWins) {
            try {
                $nh = $tw.Current.NativeWindowHandle
                if ($nh -ne 0 -and $nh -ne $MainHwnd.ToInt32()) {
                    $br = $tw.Current.BoundingRectangle
                    if (-not $br.IsEmpty -and $br.Width -gt 10 -and $br.Height -gt 10) {
                        $rects += $br
                    }
                }
            } catch {}
        }
    } catch {}

    # Also check in-tree popups / menus / flyouts across all top-level windows for this PID
    foreach ($tw in $topWins) {
        try {
            $menuCond = New-Object System.Windows.Automation.PropertyCondition(
                [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
                [System.Windows.Automation.ControlType]::Menu
            )
            $popupCond = New-Object System.Windows.Automation.PropertyCondition(
                [System.Windows.Automation.AutomationElement]::ClassNameProperty,
                'Popup'
            )
            $flyoutCond = New-Object System.Windows.Automation.PropertyCondition(
                [System.Windows.Automation.AutomationElement]::ClassNameProperty,
                'Flyout'
            )
            $flyoutPresCond = New-Object System.Windows.Automation.PropertyCondition(
                [System.Windows.Automation.AutomationElement]::ClassNameProperty,
                'FlyoutPresenter'
            )
            $orCond = New-Object System.Windows.Automation.OrCondition($menuCond, $popupCond, $flyoutCond, $flyoutPresCond)
            $desc = $tw.FindAll([System.Windows.Automation.TreeScope]::Descendants, $orCond)
            foreach ($d in $desc) {
                try {
                    $br = $d.Current.BoundingRectangle
                    if (-not $br.IsEmpty -and $br.Width -gt 20 -and $br.Height -gt 20) {
                        $rects += $br
                    }
                } catch {}
            }
        } catch {}
    }

    # Check specific flyout contents like ZoomSlider / SettingsMenuItem
    foreach ($aid in @('SettingsMenuItem', 'ZoomSlider')) {
        try {
            $el = Find-ByAutomationId $MainWin $aid
            if ($null -ne $el) {
                $br = $el.Current.BoundingRectangle
                if (-not $br.IsEmpty -and $br.Width -gt 5) { $rects += $br }
            }
        } catch {}
    }

    return $rects
}

function Capture-ScreenRect([int]$X, [int]$Y, [int]$W, [int]$H, [string]$OutFile) {
    $cx = [Math]::Max(0, $X)
    $cy = [Math]::Max(0, $Y)
    $right = [Math]::Min($scrW, $X + $W)
    $bottom = [Math]::Min($scrH, $Y + $H)
    $cw = [Math]::Max(1, $right - $cx)
    $ch = [Math]::Max(1, $bottom - $cy)

    $bmp = New-Object System.Drawing.Bitmap($cw, $ch, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $gfx = [System.Drawing.Graphics]::FromImage($bmp)
    try {
        $gfx.CopyFromScreen($cx, $cy, 0, 0, (New-Object System.Drawing.Size($cw, $ch)), [System.Drawing.CopyPixelOperation]::SourceCopy)
        $bmp.Save($OutFile, [System.Drawing.Imaging.ImageFormat]::Png)
    } finally {
        $gfx.Dispose()
        $bmp.Dispose()
    }
    return @{ Width = $cw; Height = $ch; X = $cx; Y = $cy }
}

function Invoke-Or-Click([System.Windows.Automation.AutomationElement]$Elem, [int]$PidValue, [IntPtr]$MainHwnd, [System.Windows.Automation.AutomationElement]$MainWin) {
    $invoked = $false
    try {
        $pat = $Elem.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)
        if ($null -ne $pat) {
            $pat.Invoke()
            $invoked = $true
        }
    } catch {}

    Start-Sleep -Milliseconds 450
    $popups = @(Get-ProcessPopupBounds -PidValue $PidValue -MainHwnd $MainHwnd -MainWin $MainWin)
    if ($popups.Count -eq 0) {
        $br = $Elem.Current.BoundingRectangle
        $cx = [int][Math]::Round($br.Left + $br.Width / 2.0)
        $cy = [int][Math]::Round($br.Top + $br.Height / 2.0)
        [Win32Audit]::LeftClick($cx, $cy)
        Start-Sleep -Milliseconds 450
        $popups = @(Get-ProcessPopupBounds -PidValue $PidValue -MainHwnd $MainHwnd -MainWin $MainWin)
        return @{ Method = 'MouseClickFallback'; Popups = $popups }
    }
    return @{ Method = $(if ($invoked) { 'InvokePattern' } else { 'MouseClick' }); Popups = $popups }
}

function Run-AutomationCapture([string]$Theme, [string]$OutName, [string]$ExtraArgs) {
    $outPath = Join-Path $RefDir $OutName
    $argLine = "$ExtraArgs /theme=$Theme /screenshot=`"$outPath`" /auto-exit".Trim()
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $p = Start-PViewerProcess $argLine
    $exited = $p.WaitForExit(20000)
    $killed = $false
    if (-not $exited) {
        $killed = $true
        try { $p.Kill(); $null = $p.WaitForExit(3000) } catch {}
    }
    $sw.Stop()
    $exists = Test-Path -LiteralPath $outPath
    $bytes = if ($exists) { (Get-Item -LiteralPath $outPath).Length } else { 0 }
    $dims = if ($exists) {
        $img = [System.Drawing.Image]::FromFile($outPath)
        $d = "$($img.Width)x$($img.Height)"
        $img.Dispose()
        $d
    } else { 'N/A' }
    Write-Output ("AUTO | {0} | exit={1} timedOut={2} ms={3} dims={4} bytes={5} | cmd: `"{6}`" {7}" -f $OutName, $(if ($exited) { $p.ExitCode } else { 'KILLED' }), $killed, $sw.ElapsedMilliseconds, $dims, $bytes, $ExePath, $argLine)
}

function Run-WindowCaptures([string]$Theme) {
    $argLine = "`"$SamplePath`" /theme=$Theme"
    $p = Start-PViewerProcess $argLine
    try {
        $info = Wait-ForWindowAndElement -Proc $p -AutomationId 'MoreButton' -TimeoutMs 15000
        $hwnd = $p.MainWindowHandle
        $win = $info.Window
        Start-Sleep -Milliseconds 600
        [Win32Audit]::BringToTop($hwnd)
        [Win32Audit]::MoveAbs(0, 0)
        Start-Sleep -Milliseconds 350

        $vis = [Win32Audit]::GetVisibleBounds($hwnd)
        $outLoaded = Join-Path $RefDir "pviewer-$Theme-window-loaded.png"
        $cap1 = Capture-ScreenRect $vis.Left $vis.Top $vis.Width $vis.Height $outLoaded
        Write-Output ("WIN  | pviewer-{0}-window-loaded.png | dims={1}x{2} pos=({3},{4}) | cmd: `"{5}`" {6}" -f $Theme, $cap1.Width, $cap1.Height, $cap1.X, $cap1.Y, $ExePath, $argLine)

        # Hover toolbar button (SaveButton)
        $saveBtn = Find-ByAutomationId $win 'SaveButton'
        if ($null -ne $saveBtn) {
            $sbr = $saveBtn.Current.BoundingRectangle
            $hx = [int][Math]::Round($sbr.Left + $sbr.Width / 2.0)
            $hy = [int][Math]::Round($sbr.Top + $sbr.Height / 2.0)
            [Win32Audit]::MoveAbs($hx - 2, $hy)
            Start-Sleep -Milliseconds 50
            [Win32Audit]::MoveAbs($hx, $hy)
            Start-Sleep -Milliseconds 250
            $vis = [Win32Audit]::GetVisibleBounds($hwnd)
            $outHover = Join-Path $RefDir "pviewer-$Theme-hover-toolbar.png"
            $capH = Capture-ScreenRect $vis.Left $vis.Top $vis.Width $vis.Height $outHover
            Write-Output ("WIN  | pviewer-{0}-hover-toolbar.png | target=SaveButton({1},{2}) dims={3}x{4}" -f $Theme, $hx, $hy, $capH.Width, $capH.Height)
            [Win32Audit]::MoveAbs(0, 0)
            Start-Sleep -Milliseconds 250
        } else {
            Write-Output ("WIN  | pviewer-{0}-hover-toolbar.png | FAILED: SaveButton not found" -f $Theme)
        }

        # Open More menu
        $moreBtn = Find-ByAutomationId $win 'MoreButton'
        if ($null -ne $moreBtn) {
            $resMore = Invoke-Or-Click -Elem $moreBtn -PidValue $p.Id -MainHwnd $hwnd -MainWin $win
            [Win32Audit]::MoveAbs(0, 0)
            Start-Sleep -Milliseconds 250
            $vis = [Win32Audit]::GetVisibleBounds($hwnd)
            $ux1 = $vis.Left; $uy1 = $vis.Top; $ux2 = $vis.Right; $uy2 = $vis.Bottom
            foreach ($pr in $resMore.Popups) {
                $ux1 = [Math]::Min($ux1, [int][Math]::Floor($pr.Left) - 12)
                $uy1 = [Math]::Min($uy1, [int][Math]::Floor($pr.Top) - 12)
                $ux2 = [Math]::Max($ux2, [int][Math]::Ceiling($pr.Right) + 12)
                $uy2 = [Math]::Max($uy2, [int][Math]::Ceiling($pr.Bottom) + 12)
            }
            $outMore = Join-Path $RefDir "pviewer-$Theme-more-menu.png"
            $capM = Capture-ScreenRect $ux1 $uy1 ($ux2 - $ux1) ($uy2 - $uy1) $outMore
            Write-Output ("WIN  | pviewer-{0}-more-menu.png | method={1} popups={2} dims={3}x{4}" -f $Theme, $resMore.Method, $resMore.Popups.Count, $capM.Width, $capM.Height)
            [System.Windows.Forms.SendKeys]::SendWait('{ESC}')
            Start-Sleep -Milliseconds 350
        }

        # Open Zoom flyout
        $zoomBtn = Find-ByAutomationId $win 'ZoomLevelButton'
        if ($null -ne $zoomBtn) {
            $resZoom = Invoke-Or-Click -Elem $zoomBtn -PidValue $p.Id -MainHwnd $hwnd -MainWin $win
            [Win32Audit]::MoveAbs(0, 0)
            Start-Sleep -Milliseconds 250
            $vis = [Win32Audit]::GetVisibleBounds($hwnd)
            $ux1 = $vis.Left; $uy1 = $vis.Top; $ux2 = $vis.Right; $uy2 = $vis.Bottom
            foreach ($pr in $resZoom.Popups) {
                $ux1 = [Math]::Min($ux1, [int][Math]::Floor($pr.Left) - 12)
                $uy1 = [Math]::Min($uy1, [int][Math]::Floor($pr.Top) - 12)
                $ux2 = [Math]::Max($ux2, [int][Math]::Ceiling($pr.Right) + 12)
                $uy2 = [Math]::Max($uy2, [int][Math]::Ceiling($pr.Bottom) + 12)
            }
            $outZoom = Join-Path $RefDir "pviewer-$Theme-zoom-flyout.png"
            $capZ = Capture-ScreenRect $ux1 $uy1 ($ux2 - $ux1) ($uy2 - $uy1) $outZoom
            Write-Output ("WIN  | pviewer-{0}-zoom-flyout.png | method={1} popups={2} dims={3}x{4}" -f $Theme, $resZoom.Method, $resZoom.Popups.Count, $capZ.Width, $capZ.Height)
            [System.Windows.Forms.SendKeys]::SendWait('{ESC}')
            Start-Sleep -Milliseconds 200
        }
    } finally {
        $graceful = Close-Gracefully $p 10000
        Write-Output ("WIN  | theme={0} closedGracefully={1}" -f $Theme, $graceful)
    }
}

$origHash = (Get-FileHash -LiteralPath $SettingsPath -Algorithm SHA256).Hash
Copy-Item -LiteralPath $SettingsPath -Destination $BackupPath -Force
$bakHash = (Get-FileHash -LiteralPath $BackupPath -Algorithm SHA256).Hash
if ($origHash -ne $bakHash) {
    throw "Backup verification failed before launch: $origHash != $bakHash"
}
Write-Output "BACKUP | settings.json SHA256=$origHash (verified copy created)"

try {
    # 1. Measure live RAM and window geometry (default theme, no automation flags)
    $ramProc = Start-PViewerProcess "`"$SamplePath`""
    try {
        Start-Sleep -Seconds 5
        $ramProc.Refresh()
        $ws = $ramProc.WorkingSet64
        $priv = $ramProc.PrivateMemorySize64
        $paged = $ramProc.PagedMemorySize64
        $peakWs = $ramProc.PeakWorkingSet64
        $hwnd = $ramProc.MainWindowHandle
        $wr = New-Object Win32Audit+RECT
        $cr = New-Object Win32Audit+RECT
        $null = [Win32Audit]::GetWindowRect($hwnd, [ref]$wr)
        $null = [Win32Audit]::GetClientRect($hwnd, [ref]$cr)
        $vis = [Win32Audit]::GetVisibleBounds($hwnd)
        $winDpi = [Win32Audit]::GetDpiForWindow($hwnd)
        $mmi = New-Object Win32Audit+MINMAXINFO
        $mmi.ptMinTrackSize = New-Object Win32Audit+POINT([Win32Audit]::GetSystemMetrics(34), [Win32Audit]::GetSystemMetrics(35))
        $mmi.ptMaxTrackSize = New-Object Win32Audit+POINT([Win32Audit]::GetSystemMetrics(59), [Win32Audit]::GetSystemMetrics(60))
        $null = [Win32Audit]::SendMessage($hwnd, 0x0024, [IntPtr]::Zero, [ref]$mmi)

        Write-Output ("METRICS | WorkingSet64={0} ({1:N2} MiB / {2:N2} MB)" -f $ws, ($ws / 1MB), ($ws / 1000000.0))
        Write-Output ("METRICS | PrivateMemorySize64={0} ({1:N2} MiB / {2:N2} MB)" -f $priv, ($priv / 1MB), ($priv / 1000000.0))
        Write-Output ("METRICS | PagedMemorySize64={0} ({1:N2} MiB) PeakWorkingSet64={2} ({3:N2} MiB)" -f $paged, ($paged / 1MB), $peakWs, ($peakWs / 1MB))
        Write-Output ("METRICS | WindowDpi={0} OuterRect={1}x{2}@({3},{4}) VisibleBounds={5}x{6}@({7},{8}) ClientRect={9}x{10} MinTrack={11}x{12}" -f `
            $winDpi, $wr.Width, $wr.Height, $wr.Left, $wr.Top, $vis.Width, $vis.Height, $vis.Left, $vis.Top, $cr.Width, $cr.Height, $mmi.ptMinTrackSize.X, $mmi.ptMinTrackSize.Y)
    } finally {
        $gracefulRam = Close-Gracefully $ramProc 10000
        Write-Output "METRICS | ClosedGracefully=$gracefulRam"
    }

    # 2. Automation screenshots (initial + pass 1)
    foreach ($t in @('dark', 'light')) {
        Run-AutomationCapture $t "pviewer-$t-initial.png" ''
        Run-AutomationCapture $t "pviewer-$t-loaded.png" "`"$SamplePath`""
        Run-AutomationCapture $t "pviewer-$t-settings.png" "`"$SamplePath`" /state=settings"
        Run-AutomationCapture $t "pviewer-$t-info.png" "`"$SamplePath`" /state=info"
        Run-AutomationCapture $t "pviewer-$t-crop.png" "`"$SamplePath`" /state=crop"
    }

    # 3. Real window captures via CopyFromScreen + UIA
    foreach ($t in @('dark', 'light')) {
        Run-WindowCaptures $t
    }

    # 4. Consistency pass once all 18 screenshots exist in RefDir (19 PNGs total)
    Write-Output "=== CONSISTENCY PASS (all 19 PNGs present) ==="
    foreach ($t in @('dark', 'light')) {
        Run-AutomationCapture $t "pviewer-$t-loaded.png" "`"$SamplePath`""
        Run-AutomationCapture $t "pviewer-$t-info.png" "`"$SamplePath`" /state=info"
        Run-AutomationCapture $t "pviewer-$t-crop.png" "`"$SamplePath`" /state=crop"
    }
    foreach ($t in @('dark', 'light')) {
        Run-WindowCaptures $t
    }
} finally {
    # Wait briefly for any async fire-and-forget Save() on exit and terminate stray PViewer processes
    Start-Sleep -Milliseconds 400
    Get-Process -Name 'PViewer' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 200

    Copy-Item -LiteralPath $BackupPath -Destination $SettingsPath -Force
    $restoredHash = (Get-FileHash -LiteralPath $SettingsPath -Algorithm SHA256).Hash
    $matches = ($restoredHash -eq $origHash) -and ($restoredHash -eq $bakHash)
    Write-Output "RESTORE | OriginalSHA256=$origHash"
    Write-Output "RESTORE | RestoredSHA256=$restoredHash"
    Write-Output "RESTORE | Match=$matches"
    if ($matches) {
        Remove-Item -LiteralPath $BackupPath -Force
        Write-Output "RESTORE | Backup deleted after hash verification."
    } else {
        throw "CRITICAL: Restored settings.json hash mismatch! Backup preserved at $BackupPath"
    }
}
