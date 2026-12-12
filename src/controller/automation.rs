//! Command-line automation output: `/screenshot=` writes the window content as PNG, like the
//! legacy `RenderTargetBitmap` of `RootGrid` (inside the window border, without the caption
//! buttons, which the caller hides with `capture-mode`).

use std::path::Path;
use std::time::Duration;

use slint::ComponentHandle;

use crate::ui::AppWindow;

/// Legacy `HandleAutomationCaptureAsync`: wait 650 ms after the launch options, capture, and
/// close 150 ms later.
pub const CAPTURE_DELAY: Duration = Duration::from_millis(650);
pub const EXIT_DELAY: Duration = Duration::from_millis(150);

/// Renders the window and saves its content area. `framed`: the window has the 1px border on
/// the left, right and bottom and its last client row is hidden below the window edge.
pub fn save_screenshot(ui: &AppWindow, path: &Path, framed: bool) -> Result<(), String> {
    let full = std::path::absolute(path).map_err(|e| e.to_string())?;
    if let Some(dir) = full.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let snapshot = ui.window().take_snapshot().map_err(|e| e.to_string())?;
    let (w, h) = (snapshot.width(), snapshot.height());
    let (x0, y0, cw, ch) = if framed { (1, 0, w.saturating_sub(2), h.saturating_sub(2)) } else { (0, 0, w, h) };
    if cw == 0 || ch == 0 {
        return Err("The window has no content to capture.".into());
    }
    let bytes = snapshot.as_bytes();
    let stride = w as usize * 4;
    let mut pixels = Vec::with_capacity(cw as usize * ch as usize * 4);
    for y in y0..y0 + ch {
        let start = y as usize * stride + x0 as usize * 4;
        pixels.extend_from_slice(&bytes[start..start + cw as usize * 4]);
    }
    let image = ::image::RgbaImage::from_raw(cw, ch, pixels).ok_or("The snapshot buffer has an unexpected size.")?;
    image.save_with_format(&full, ::image::ImageFormat::Png).map_err(|e| e.to_string())
}
