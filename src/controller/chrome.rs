//! Window plumbing: renderer selection, the frameless winit window (DWM shadow, icons, native
//! title-bar hit testing), theme colours and full screen.

use std::sync::Arc;

use slint::ComponentHandle;
use slint::winit_030::WinitWindowAccessor;
use slint::winit_030::winit;
use winit::platform::windows::{WindowAttributesExtWindows, WindowExtWindows};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

use pviewer::config::ThemePreference;
use pviewer::platform::window_chrome::{self, CaptionArea};
use pviewer::platform::windows as win;

use crate::ui::{AppWindow, Fonts, Theme};

/// Initial outer size of the legacy window (`AppWindow.Resize(1280, 740)`, physical pixels).
const LEGACY_OUTER_SIZE: (u32, u32) = (1280, 740);
/// Exe icon resource id (assets/windows/pviewer.rc).
const ICON_RESOURCE_ID: u16 = 1;

fn native_theme(dark: bool) -> winit::window::Theme {
    if dark { winit::window::Theme::Dark } else { winit::window::Theme::Light }
}

/// Selects the winit backend. The default renderer is Slint's pure-Rust CPU software renderer
/// (instant startup, no OpenGL/GPU driver init, 0 VRAM, minimal binary size); `PVIEWER_RENDERER`
/// can override it. Every window gets the DWM drop shadow although it has no frame.
///
/// Windows also get an explicit theme. winit puts the Windows app theme back on a window without
/// one at every WM_SETTINGCHANGE, which any program can broadcast; with PViewer's theme set to
/// the other one, the window showed the wrong theme until [`apply_theme`] ran again. The window
/// starts with the Windows app theme, as before; `apply_theme` sets PViewer's before it is shown.
pub fn select_backend() -> Result<(), slint::PlatformError> {
    let requested = std::env::var("PVIEWER_RENDERER").ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let candidates: Vec<String> = match requested {
        Some(name) => vec![name],
        None => vec!["software".into()],
    };
    let mut last_error = None;
    for name in candidates {
        let selected = slint::BackendSelector::new()
            .backend_name("winit".into())
            .renderer_name(name.clone())
            .with_winit_window_attributes_hook(|attributes| {
                attributes.with_undecorated_shadow(true).with_theme(Some(native_theme(!win::system_uses_light_theme())))
            })
            .select();
        match selected {
            Ok(()) => {
                tracing::info!("Renderer: {name}");
                return Ok(());
            }
            Err(e) => {
                tracing::warn!("Renderer {name} is not available: {e}");
                last_error = Some(e);
            }
        }
    }
    Err(last_error.unwrap_or_else(|| slint::PlatformError::Other("No renderer is available.".into())))
}

/// Family name of the Segoe UI copies with XAML line metrics (`pviewer::platform::fonts`).
const XAML_SEGOE_UI: &str = "PViewer Segoe UI";
static UI_FAMILY: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

/// Registers the installed Segoe UI faces, with XAML line metrics, under a private family name
/// (see `pviewer::platform::fonts`). Call after [`select_backend`] and before the window is
/// created. Windows 11 keeps Segoe UI Variable and its own metrics: there are no legacy
/// screenshots from Windows 11 to calibrate against.
pub fn register_ui_fonts() {
    let started = std::time::Instant::now();
    let system = win::ui_font_family();
    let family = if system == "Segoe UI" && register_xaml_segoe_ui() { XAML_SEGOE_UI } else { system };
    let _ = UI_FAMILY.set(family);
    tracing::info!("UI font: {family} ({} ms)", started.elapsed().as_millis());
}

fn register_xaml_segoe_ui() -> bool {
    use pviewer::platform::fonts;
    use slint::fontique_012::fontique;
    let mut collection = slint::fontique_012::shared_collection();
    let mut regular = false;
    for (i, face) in fonts::SEGOE_UI_FACES.iter().enumerate() {
        let Some(mut data) = fonts::installed_font_path(face).and_then(|p| std::fs::read(p).ok()) else {
            continue;
        };
        if !fonts::with_xaml_line_metrics(&mut data) {
            continue;
        }
        let names = fontique::FontInfoOverride { family_name: Some(XAML_SEGOE_UI), ..Default::default() };
        let registered = !collection.register_fonts(fontique::Blob::new(Arc::new(data)), Some(names)).is_empty();
        regular |= registered && i == 0;
    }
    // Without the regular face most text would fall back to another family.
    regular
}

/// The UI text family: the XAML-metric Segoe UI when it was registered.
pub fn ui_font_family() -> &'static str {
    UI_FAMILY.get().copied().unwrap_or_else(win::ui_font_family)
}

/// Gives the window the client size the legacy window had after `AppWindow.Resize(1280, 740)`.
pub fn set_initial_size(ui: &AppWindow) {
    let (w, h) = window_chrome::legacy_inner_size(LEGACY_OUTER_SIZE, window_chrome::system_dpi());
    ui.window().set_size(slint::PhysicalSize::new(w, h));
}

fn hwnd_of(window: &winit::window::Window) -> Option<isize> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

/// Once winit has created the native window: taskbar/Alt+Tab icons at the window's DPI, the
/// title-bar hit test, and live theme updates. `on_ready` runs afterwards on the UI thread.
pub fn after_window_created(ui: &AppWindow, caption: Arc<CaptionArea>, on_theme_change: fn(), on_ready: impl FnOnce() + 'static) {
    let weak = ui.as_weak();
    let spawned = slint::spawn_local(async move {
        let Some(ui) = weak.upgrade() else { return };
        let hwnd = match ui.window().winit_window().await {
            Ok(window) => hwnd_of(&window),
            Err(e) => {
                tracing::warn!("The native window is not available: {e}");
                None
            }
        };
        if let Some(hwnd) = hwnd {
            window_chrome::set_icons_from_resource(hwnd, ICON_RESOURCE_ID);
            let installed = window_chrome::install(hwnd, caption, move || {
                let _ = slint::invoke_from_event_loop(on_theme_change);
            });
            if let Err(e) = installed {
                tracing::warn!("Title bar hit testing could not be installed: {e}");
            }
        }
        drop(ui);
        on_ready();
    });
    if let Err(e) = spawned {
        tracing::warn!("Window setup could not be scheduled: {e}");
    }
}

/// `true` for a dark UI: the `/theme=` switch wins, then the saved preference, then Windows'
/// app mode.
pub fn resolve_dark(forced: Option<&str>, preference: ThemePreference) -> bool {
    match forced.map(|f| f.trim().to_ascii_lowercase()).as_deref() {
        Some("dark") => true,
        Some("light") => false,
        _ => match preference {
            ThemePreference::Dark => true,
            ThemePreference::Light => false,
            ThemePreference::System => !win::system_uses_light_theme(),
        },
    }
}

fn rgb(c: u32) -> slint::Color {
    slint::Color::from_rgb_u8((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

/// Pushes theme, accent, window-border colour and fonts into the UI globals and tells DWM the
/// window's theme (the colour of the 1px line it draws above the client area).
pub fn apply_theme(ui: &AppWindow, dark: bool) {
    let theme = ui.global::<Theme>();
    theme.set_dark(dark);
    if let Some(palette) = win::accent_palette() {
        theme.set_accent_light2(rgb(palette[1]));
        theme.set_accent_dark1(rgb(palette[4]));
    }
    // With "Show accent colour on title bars and window borders" off, Windows draws a grey border.
    let border = window_chrome::accent_border_color().unwrap_or(if dark { 0x5a5a5a } else { 0xaaaaaa });
    theme.set_window_border_active(rgb(border));
    let fonts = ui.global::<Fonts>();
    fonts.set_ui(ui_font_family().into());
    fonts.set_icons(win::icon_font_family().into());
    apply_native_theme(ui, dark);
}

pub fn apply_native_theme(ui: &AppWindow, dark: bool) {
    let native = native_theme(dark);
    ui.window().with_winit_window(|w| window_chrome::setting_window_theme(|| w.set_theme(Some(native))));
}

/// Borderless full screen on the current monitor. The DWM shadow frame is switched off first:
/// it would leave a 1px line above the client area.
pub fn set_full_screen(ui: &AppWindow, on: bool) {
    if on {
        ui.window().with_winit_window(|w| w.set_undecorated_shadow(false));
        ui.window().set_fullscreen(true);
    } else {
        ui.window().set_fullscreen(false);
        ui.window().with_winit_window(|w| w.set_undecorated_shadow(true));
    }
}
