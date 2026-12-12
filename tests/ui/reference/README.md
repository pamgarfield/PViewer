# Legacy PViewer Reference Screenshots

Captured on **2026-12-11** from the installed legacy .NET 8 + WinUI 3 binary (`C:\Program Files\PViewer\PViewer.exe`) via [`capture-legacy.ps1`](capture-legacy.ps1).

## Capture Environment & Side-Effect Protection

| Parameter | Value |
|---|---|
| Legacy Executable | `C:\Program Files\PViewer\PViewer.exe` (v1.0.0) |
| Sample Image | `sample-capture.png` (copied from `LEGACY\research\sample-capture.png`, `640×380` PNG, `49,944` bytes) |
| Display Resolution & Scaling | `1920 × 1080`, **125% scaling (`120 DPI`)**, `GetDpiForSystem() = 120` |
| Window Outer Size vs Client Size | `AppWindow.Resize(1280, 740)` physical px → `VisibleBounds = 1264×732`, `ClientRect = 1262×731` |
| Automation Capture Resolution | `1262 × 730` px (`RenderTargetBitmap` on `RootGrid`, excludes native caption buttons & outer border) |
| Live Window Capture Resolution | `1264 × 732` px (`DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS)` + `Graphics.CopyFromScreen`, includes caption buttons & 1px DWM border) |
| Folder Consistency Pass | Because `sample-capture.png` shares `tests\ui\reference\` with the 18 `pviewer-*.png` files, a second consistency pass re-captured all `loaded`, `info`, `crop`, and live window screenshots once all 19 PNGs existed so every loaded state uniformly displays `19 / 19  •  640 × 380 px  •  48.8 KB  •  100%`. |
| `settings.json` Protection | Backed up `%LOCALAPPDATA%\PViewer\settings.json` before launch (`SHA256 = CC1E6FD8C483BC373B55804F02645E79986C89824EE1C1B78223FAA43BD0FBB1`), restored byte-for-byte in `finally`, verified exact SHA-256 match (`Match=True`), then deleted `settings.json.audit-backup`. |

---

## File Inventory

### Automation Screenshots (`RenderTargetBitmap`, `96.0 DPI` tag in PNG metadata, `1262×730` px)

| File | Pixels | Bytes | Date | Command |
|---|---:|---:|---|---|
| `pviewer-dark-initial.png` | `1262×730` | `15,758` | 2026-12-11 | `"C:\Program Files\PViewer\PViewer.exe" /theme=dark /screenshot="C:\Users\pam\Documents\Rewrite PViewer\tests\ui\reference\pviewer-dark-initial.png" /auto-exit` |
| `pviewer-dark-loaded.png` | `1262×730` | `94,640` | 2026-12-11 | `"C:\Program Files\PViewer\PViewer.exe" "C:\Users\pam\Documents\Rewrite PViewer\tests\ui\reference\sample-capture.png" /theme=dark /screenshot="C:\Users\pam\Documents\Rewrite PViewer\tests\ui\reference\pviewer-dark-loaded.png" /auto-exit` |
| `pviewer-dark-settings.png` | `1262×730` | `64,980` | 2026-12-11 | `"C:\Program Files\PViewer\PViewer.exe" "C:\Users\pam\Documents\Rewrite PViewer\tests\ui\reference\sample-capture.png" /state=settings /theme=dark /screenshot="C:\Users\pam\Documents\Rewrite PViewer\tests\ui\reference\pviewer-dark-settings.png" /auto-exit` |
| `pviewer-dark-info.png` | `1262×730` | `120,552` | 2026-12-11 | `"C:\Program Files\PViewer\PViewer.exe" "C:\Users\pam\Documents\Rewrite PViewer\tests\ui\reference\sample-capture.png" /state=info /theme=dark /screenshot="C:\Users\pam\Documents\Rewrite PViewer\tests\ui\reference\pviewer-dark-info.png" /auto-exit` |
| `pviewer-dark-crop.png` | `1262×730` | `105,591` | 2026-12-11 | `"C:\Program Files\PViewer\PViewer.exe" "C:\Users\pam\Documents\Rewrite PViewer\tests\ui\reference\sample-capture.png" /state=crop /theme=dark /screenshot="C:\Users\pam\Documents\Rewrite PViewer\tests\ui\reference\pviewer-dark-crop.png" /auto-exit` |
| `pviewer-light-initial.png` | `1262×730` | `15,335` | 2026-12-11 | `"C:\Program Files\PViewer\PViewer.exe" /theme=light /screenshot="C:\Users\pam\Documents\Rewrite PViewer\tests\ui\reference\pviewer-light-initial.png" /auto-exit` |
| `pviewer-light-loaded.png` | `1262×730` | `93,560` | 2026-12-11 | `"C:\Program Files\PViewer\PViewer.exe" "C:\Users\pam\Documents\Rewrite PViewer\tests\ui\reference\sample-capture.png" /theme=light /screenshot="C:\Users\pam\Documents\Rewrite PViewer\tests\ui\reference\pviewer-light-loaded.png" /auto-exit` |
| `pviewer-light-settings.png` | `1262×730` | `64,726` | 2026-12-11 | `"C:\Program Files\PViewer\PViewer.exe" "C:\Users\pam\Documents\Rewrite PViewer\tests\ui\reference\sample-capture.png" /state=settings /theme=light /screenshot="C:\Users\pam\Documents\Rewrite PViewer\tests\ui\reference\pviewer-light-settings.png" /auto-exit` |
| `pviewer-light-info.png` | `1262×730` | `118,567` | 2026-12-11 | `"C:\Program Files\PViewer\PViewer.exe" "C:\Users\pam\Documents\Rewrite PViewer\tests\ui\reference\sample-capture.png" /state=info /theme=light /screenshot="C:\Users\pam\Documents\Rewrite PViewer\tests\ui\reference\pviewer-light-info.png" /auto-exit` |
| `pviewer-light-crop.png` | `1262×730` | `104,674` | 2026-12-11 | `"C:\Program Files\PViewer\PViewer.exe" "C:\Users\pam\Documents\Rewrite PViewer\tests\ui\reference\sample-capture.png" /state=crop /theme=light /screenshot="C:\Users\pam\Documents\Rewrite PViewer\tests\ui\reference\pviewer-light-crop.png" /auto-exit` |

### Live Window Screenshots (`Graphics.CopyFromScreen` + UI Automation, `120 DPI / 125%`, `1264×732` px)

| File | Pixels | Bytes | Date | Method & Notes |
|---|---:|---:|---|---|
| `pviewer-dark-window-loaded.png` | `1264×732` | `117,864` | 2026-12-11 | Launched `"C:\Program Files\PViewer\PViewer.exe" "C:\Users\pam\Documents\Rewrite PViewer\tests\ui\reference\sample-capture.png" /theme=dark`; captured visible bounds via `DwmGetWindowAttribute(9)` with cursor at `(0,0)`. |
| `pviewer-dark-hover-toolbar.png` | `1264×732` | `117,997` | 2026-12-11 | Same window; synthesized mouse move (`MOUSEEVENTF_MOVE \| MOUSEEVENTF_ABSOLUTE`) onto UIA `SaveButton` center (`250 ms` settle, before tooltip popup). |
| `pviewer-dark-more-menu.png` | `1264×732` | `146,766` | 2026-12-11 | Same window; UIA `MoreButton` `InvokePattern.Invoke()` opened `MoreMenuFlyout` (all 14 items + 3 separators visible within window bounds). |
| `pviewer-dark-zoom-flyout.png` | `1264×732` | `175,790` | 2026-12-11 | Same window; UIA `ZoomLevelButton` `InvokePattern.Invoke()` opened Zoom `Flyout` (`ZoomSlider`, `Fit window (F)`, `100% (1)`, and live slider `100` tooltip). |
| `pviewer-light-window-loaded.png` | `1264×732` | `117,765` | 2026-12-11 | Launched `"C:\Program Files\PViewer\PViewer.exe" "C:\Users\pam\Documents\Rewrite PViewer\tests\ui\reference\sample-capture.png" /theme=light`; captured visible bounds via `DwmGetWindowAttribute(9)` with cursor at `(0,0)`. |
| `pviewer-light-hover-toolbar.png` | `1264×732` | `117,928` | 2026-12-11 | Same window; synthesized mouse move onto UIA `SaveButton` center. |
| `pviewer-light-more-menu.png` | `1264×732` | `143,071` | 2026-12-11 | Same window; UIA `MoreButton` `InvokePattern.Invoke()` opened `MoreMenuFlyout`. |
| `pviewer-light-zoom-flyout.png` | `1264×732` | `165,622` | 2026-12-11 | Same window; UIA `ZoomLevelButton` `InvokePattern.Invoke()` opened Zoom `Flyout`. |

### Supporting Files

| File | Pixels | Bytes | Date | Description |
|---|---:|---:|---|---|
| `sample-capture.png` | `640×380` | `49,944` | 2026-12-11 | Fixed sample image copied from `C:\Users\pam\Documents\ORGANIZED\Projects\PViewer\research\sample-capture.png` |
| `capture-legacy.ps1` | — | `22,651` | 2026-12-11 | Reproducible PowerShell script that backs up `settings.json`, captures RAM/window metrics, generates all 18 screenshots, and verifies SHA-256 restore |
| `README.md` | — | — | 2026-12-11 | This inventory file |
