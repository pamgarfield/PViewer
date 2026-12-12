//! Frameless main window helpers: native hit testing for the custom title bar, window icons,
//! the DWM border colour and the Pictures folder.
//!
//! The legacy window extended its content into the title bar (`ExtendsContentIntoTitleBar`) and
//! left dragging, Aero Snap, double-click maximise, the system menu and edge resizing to Windows.
//! The Rust window is a frameless winit window, so the same behaviour comes from answering
//! `WM_NCHITTEST` in a comctl32 subclass: `HTCAPTION` over the title bar (minus the back and
//! caption buttons, which Slint draws and handles), `HT*` edges for resizing, `HTCLIENT` elsewhere.

use std::io;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IsZoomed,
    WM_DWMCOLORIZATIONCOLORCHANGED, WM_NCDESTROY, WM_NCHITTEST, WM_SETTINGCHANGE, WM_THEMECHANGED,
};

const SUBCLASS_ID: usize = 0x5056_6965; // "PVie"

/// Title-bar layout in DIPs, written by the UI thread and read by the window procedure.
#[derive(Debug)]
pub struct CaptionArea {
    /// `false` in full screen (no title bar, no resize edges).
    pub enabled: AtomicBool,
    /// Title bar height (32).
    pub title_height: AtomicU32,
    /// Width reserved at the right for the caption buttons (138).
    pub caption_width: AtomicU32,
    /// The Settings back button (x 12–48, y 2–30) is visible and must stay clickable.
    pub back_button: AtomicBool,
    /// Resize band along the window edges.
    pub resize_border: AtomicU32,
}

impl Default for CaptionArea {
    fn default() -> Self {
        CaptionArea {
            enabled: AtomicBool::new(true),
            title_height: AtomicU32::new(32),
            caption_width: AtomicU32::new(138),
            back_button: AtomicBool::new(false),
            resize_border: AtomicU32::new(5),
        }
    }
}

/// Where a client-area point falls, in device pixels. `height` is the visible client height.
fn classify(area: &CaptionArea, x: i32, y: i32, width: i32, height: i32, scale: f32, zoomed: bool) -> u32 {
    if !area.enabled.load(Ordering::Relaxed) {
        return HTCLIENT;
    }
    let px = |dip: u32| (dip as f32 * scale).round() as i32;
    let border = px(area.resize_border.load(Ordering::Relaxed));
    if !zoomed && border > 0 {
        let corner = border * 2;
        let (left, right) = (x < border, x >= width - border);
        let (top, bottom) = (y < border, y >= height - border);
        let (near_left, near_right) = (x < corner, x >= width - corner);
        let (near_top, near_bottom) = (y < corner, y >= height - corner);
        if (top && near_left) || (left && near_top) {
            return HTTOPLEFT;
        }
        if (top && near_right) || (right && near_top) {
            return HTTOPRIGHT;
        }
        if (bottom && near_left) || (left && near_bottom) {
            return HTBOTTOMLEFT;
        }
        if (bottom && near_right) || (right && near_bottom) {
            return HTBOTTOMRIGHT;
        }
        if top {
            return HTTOP;
        }
        if bottom {
            return HTBOTTOM;
        }
        if left {
            return HTLEFT;
        }
        if right {
            return HTRIGHT;
        }
    }
    if y < px(area.title_height.load(Ordering::Relaxed)) {
        if x >= width - px(area.caption_width.load(Ordering::Relaxed)) {
            return HTCLIENT;
        }
        if area.back_button.load(Ordering::Relaxed) && x >= px(12) && x < px(48) && y >= px(2) && y < px(30) {
            return HTCLIENT;
        }
        return HTCAPTION;
    }
    HTCLIENT
}

struct Chrome {
    area: std::sync::Arc<CaptionArea>,
    /// The winit undecorated-shadow frame moves the client area one pixel down, so its last row
    /// is below the window edge.
    hidden_bottom_rows: i32,
}

static ON_THEME_CHANGE: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// Set while PViewer itself changes the native window theme.
static SETTING_WINDOW_THEME: AtomicBool = AtomicBool::new(false);

/// Runs `f`, which sets the native window theme, without reporting it as a system theme change.
/// winit's `set_theme` calls `SetWindowTheme`, which sends WM_THEMECHANGED straight back to the
/// window; passing that on would apply the theme again, endlessly.
pub fn setting_window_theme<R>(f: impl FnOnce() -> R) -> R {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            SETTING_WINDOW_THEME.store(false, Ordering::Relaxed);
        }
    }
    SETTING_WINDOW_THEME.store(true, Ordering::Relaxed);
    let _reset = Reset;
    f()
}

unsafe extern "system" fn subclass_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, _id: usize, data: usize) -> LRESULT {
    // SAFETY: `data` is the `Box<Chrome>` leaked in `install`; it lives until WM_NCDESTROY.
    let chrome = unsafe { &*(data as *const Chrome) };
    match msg {
        WM_NCHITTEST => {
            let mut pt = POINT { x: (lparam.0 & 0xFFFF) as u16 as i16 as i32, y: ((lparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32 };
            let mut rc = RECT::default();
            // SAFETY: hwnd is the window this procedure belongs to; both out-pointers are locals.
            let ok = unsafe { ScreenToClient(hwnd, &mut pt).as_bool() && GetClientRect(hwnd, &mut rc).is_ok() };
            if !ok {
                return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            }
            // SAFETY: plain queries on our own window.
            let (dpi, zoomed) = unsafe { (GetDpiForWindow(hwnd), IsZoomed(hwnd).as_bool()) };
            let scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
            let hidden = if zoomed { 0 } else { chrome.hidden_bottom_rows };
            let hit = classify(&chrome.area, pt.x, pt.y, rc.right - rc.left, rc.bottom - rc.top - hidden, scale, zoomed);
            LRESULT(hit as isize)
        }
        WM_DWMCOLORIZATIONCOLORCHANGED | WM_SETTINGCHANGE | WM_THEMECHANGED => {
            if !SETTING_WINDOW_THEME.load(Ordering::Relaxed)
                && let Some(cb) = ON_THEME_CHANGE.get()
            {
                cb();
            }
            // SAFETY: forwarding the unchanged message to the next procedure in the chain.
            unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
        }
        WM_NCDESTROY => {
            // SAFETY: removing our own subclass, then freeing the box leaked in `install` exactly once.
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID);
                drop(Box::from_raw(data as *mut Chrome));
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
        }
        // SAFETY: forwarding the unchanged message to the next procedure in the chain.
        _ => unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) },
    }
}

/// Installs the title-bar hit test on `hwnd` (from winit's `Win32WindowHandle`).
/// `on_theme_change` runs on the UI thread when the theme, accent or DWM colour changes.
pub fn install(hwnd: isize, area: std::sync::Arc<CaptionArea>, on_theme_change: impl Fn() + Send + Sync + 'static) -> io::Result<()> {
    let _ = ON_THEME_CHANGE.set(Box::new(on_theme_change));
    let chrome = Box::into_raw(Box::new(Chrome { area, hidden_bottom_rows: 1 }));
    // SAFETY: hwnd is a live top-level window owned by this thread; the leaked box outlives it.
    let ok = unsafe { SetWindowSubclass(HWND(hwnd as *mut _), Some(subclass_proc), SUBCLASS_ID, chrome as usize).as_bool() };
    if ok {
        Ok(())
    } else {
        // SAFETY: the subclass was not installed, so nothing else references the box.
        drop(unsafe { Box::from_raw(chrome) });
        Err(io::Error::last_os_error())
    }
}

/// Sets the window's big (taskbar, Alt+Tab) and small icons from icon resource `id` of the exe,
/// at the sizes for the window's DPI.
pub fn set_icons_from_resource(hwnd: isize, id: u16) {
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, SM_CXICON, SM_CXSMICON, SendMessageW, WM_SETICON,
    };
    let hwnd = HWND(hwnd as *mut _);
    // SAFETY: MAKEINTRESOURCE(id) is a valid resource name. The icons are deliberately never
    // destroyed: WM_SETICON does not take ownership and the window uses them while it lives;
    // this runs once per window. (LR_SHARED would hand out the first size loaded for any size.)
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else { return };
        let dpi = GetDpiForWindow(hwnd).max(96);
        for (which, metric) in [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)] {
            let size = GetSystemMetricsForDpi(metric, dpi);
            if let Ok(icon) = LoadImageW(Some(module.into()), windows::core::PCWSTR(id as usize as *const u16), IMAGE_ICON, size, size, LR_DEFAULTCOLOR) {
                SendMessageW(hwnd, WM_SETICON, Some(WPARAM(which as usize)), Some(LPARAM(icon.0 as isize)));
            }
        }
    }
}

/// The 1px window border colour as `0xRRGGBB` while "Show accent colour on title bars and window
/// borders" is on (DWM `ColorizationColor`), else `None`.
pub fn accent_border_color() -> Option<u32> {
    use windows::Win32::Graphics::Dwm::DwmGetColorizationColor;
    let prevalence = super::windows::read_hkcu_dword(r"Software\Microsoft\Windows\DWM", "ColorPrevalence").unwrap_or(0);
    if prevalence == 0 {
        return None;
    }
    let mut color = 0u32;
    let mut opaque = windows::core::BOOL(0);
    // SAFETY: both out-pointers are locals.
    unsafe { DwmGetColorizationColor(&mut color, &mut opaque) }.ok()?;
    Some(color & 0x00FF_FFFF)
}

/// DPI of the primary monitor at sign-in (`GetDpiForSystem`), at least 96.
pub fn system_dpi() -> u32 {
    use windows::Win32::UI::HiDpi::GetDpiForSystem;
    // SAFETY: no arguments; valid for a per-monitor-aware process.
    unsafe { GetDpiForSystem() }.max(96)
}

/// Width of the invisible resize band Windows keeps outside the 1px visible border of a standard
/// window at `dpi` (8 px at 120 DPI).
pub fn invisible_border(dpi: u32) -> u32 {
    use windows::Win32::UI::WindowsAndMessaging::{SM_CXPADDEDBORDER, SM_CXSIZEFRAME};
    // SAFETY: plain metric queries.
    let (frame, padded) = unsafe { (GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi), GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)) };
    (frame + padded - 1).max(0) as u32
}

/// Inner size of the frameless window that matches a WinUI window after `AppWindow.Resize(outer)`:
/// the outer size includes the invisible borders left, right and bottom (the extended title bar
/// has none at the top), e.g. 1280 × 740 → 1264 × 732 at 120 DPI.
pub fn legacy_inner_size(outer: (u32, u32), dpi: u32) -> (u32, u32) {
    let b = invisible_border(dpi);
    (outer.0.saturating_sub(2 * b), outer.1.saturating_sub(b))
}

/// The user's Pictures folder (the FileOpenPicker's `PicturesLibrary` start location).
pub fn pictures_dir() -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Pictures, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    // SAFETY: the returned buffer is NUL-terminated and freed with CoTaskMemFree after copying.
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Pictures, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(back: bool) -> CaptionArea {
        let a = CaptionArea::default();
        a.back_button.store(back, Ordering::Relaxed);
        a
    }

    #[test]
    fn title_bar_regions_at_125_percent() {
        let a = area(false);
        let (w, h, s) = (1262, 730, 1.25);
        assert_eq!(classify(&a, 300, 20, w, h, s, false), HTCAPTION, "title text area drags");
        assert_eq!(classify(&a, 30, 20, w, h, s, false), HTCAPTION, "icon area drags");
        assert_eq!(classify(&a, w - 100, 20, w, h, s, false), HTCLIENT, "caption buttons are Slint's");
        assert_eq!(classify(&a, 300, 40, w, h, s, false), HTCLIENT, "toolbar starts at 32 DIP = 40 px");
        assert_eq!(classify(&a, 300, 39, w, h, s, false), HTCAPTION);
        let b = area(true);
        assert_eq!(classify(&b, 30, 20, w, h, s, false), HTCLIENT, "back button stays clickable");
        assert_eq!(classify(&b, 70, 20, w, h, s, false), HTCAPTION);
    }

    #[test]
    fn resize_edges_and_corners() {
        let a = area(false);
        let (w, h, s) = (1262, 730, 1.25);
        assert_eq!(classify(&a, 0, 300, w, h, s, false), HTLEFT);
        assert_eq!(classify(&a, w - 1, 300, w, h, s, false), HTRIGHT);
        assert_eq!(classify(&a, 600, h - 1, w, h, s, false), HTBOTTOM);
        assert_eq!(classify(&a, 600, 0, w, h, s, false), HTTOP);
        assert_eq!(classify(&a, 2, 2, w, h, s, false), HTTOPLEFT);
        assert_eq!(classify(&a, w - 2, h - 2, w, h, s, false), HTBOTTOMRIGHT);
        assert_eq!(classify(&a, 600, 0, w, h, s, true), HTCAPTION, "no resize edges when maximised");
        a.enabled.store(false, Ordering::Relaxed);
        assert_eq!(classify(&a, 0, 0, w, h, s, false), HTCLIENT, "full screen");
    }

    #[test]
    fn legacy_window_size_at_120_dpi() {
        // Measured on the legacy app: AppWindow.Resize(1280, 740) → 1264 × 732 visible.
        assert_eq!(legacy_inner_size((1280, 740), 120), (1264, 732));
        assert_eq!(legacy_inner_size((1280, 740), 96), (1266, 733));
    }

    #[test]
    fn pictures_folder_exists() {
        assert!(pictures_dir().is_some_and(|p| p.is_absolute()));
    }

    #[test]
    fn theme_messages_sent_while_setting_the_window_theme_are_not_reported() {
        use std::sync::atomic::AtomicUsize;
        use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, SendMessageW, WINDOW_EX_STYLE, WS_POPUP};
        use windows::core::w;

        static REPORTED: AtomicUsize = AtomicUsize::new(0);
        // SAFETY: a hidden window of a system class, created and destroyed on this thread.
        let hwnd = unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, None, None) }.unwrap();
        install(hwnd.0 as isize, std::sync::Arc::new(CaptionArea::default()), || {
            REPORTED.fetch_add(1, Ordering::Relaxed);
        })
        .unwrap();
        // What SetWindowTheme does inside winit's set_theme.
        // SAFETY: a message without pointers to our own window.
        let echo = || unsafe { SendMessageW(hwnd, WM_THEMECHANGED, Some(WPARAM(usize::MAX)), Some(LPARAM(0))) };

        setting_window_theme(echo);
        assert_eq!(REPORTED.load(Ordering::Relaxed), 0, "own theme change reported");
        echo();
        assert_eq!(REPORTED.load(Ordering::Relaxed), 1, "system theme change not reported");
        // SAFETY: the window created above; WM_NCDESTROY removes the subclass.
        unsafe { DestroyWindow(hwnd) }.unwrap();
    }
}
