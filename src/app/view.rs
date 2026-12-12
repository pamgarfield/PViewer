//! View math: zoom, fit, scrolling, status bar and title text (pure functions).
//!
//! Sizes are in logical pixels (WinUI DIPs): like the legacy app, "100%" means one image pixel
//! per logical pixel, so at 125 % display scaling the image is drawn 1.25× physically.

use crate::text::{NumberFormat, format_file_size};

pub const ZOOM_MIN: f64 = 0.05;
pub const ZOOM_MAX: f64 = 32.0;
pub const ZOOM_BUTTON_STEP: f64 = 1.25;
pub const ZOOM_WHEEL_STEP: f64 = 1.15;
/// `ImageStageGrid` margin around the bordered image.
pub const STAGE_MARGIN: f64 = 20.0;
/// `ImageShadowBorder` thickness.
pub const STAGE_BORDER: f64 = 1.0;
/// Fit-to-window leaves 24 px on each side.
pub const FIT_PADDING: f64 = 48.0;
/// Zoom flyout slider: 10–800 %, step 5, initially 100 (never synced back from the zoom).
pub const SLIDER_MIN: f64 = 10.0;
pub const SLIDER_MAX: f64 = 800.0;
pub const SLIDER_STEP: f64 = 5.0;
/// Upgrade to a full-resolution decode once the preview would be magnified by more than 5 %.
pub const FULL_RES_TOLERANCE: f64 = 1.05;

pub fn clamp_zoom(z: f64) -> f64 {
    if z.is_nan() { 1.0 } else { z.clamp(ZOOM_MIN, ZOOM_MAX) }
}

/// Legacy `ApplyFitToWindow`: available area is at least 200 × 150, never above 100 %.
pub fn fit_zoom(img_w: u32, img_h: u32, viewport_w: f64, viewport_h: f64) -> f64 {
    if img_w == 0 || img_h == 0 {
        return 1.0;
    }
    let avail_w = (viewport_w - FIT_PADDING).max(200.0);
    let avail_h = (viewport_h - FIT_PADDING).max(150.0);
    let scale = (avail_w / img_w as f64).min(avail_h / img_h as f64).min(1.0);
    clamp_zoom(scale)
}

/// `(int)Math.Round(zoom * 100)` (midpoint to even).
pub fn zoom_percent(z: f64) -> i64 {
    (z * 100.0).round_ties_even() as i64
}

/// Zoom indicator text, e.g. `100%`.
pub fn zoom_text(z: f64) -> String {
    format!("{}%", zoom_percent(z))
}

/// Legacy `UpdateStatusBarText`. `position` is the 1-based index (0 when the file is not in the
/// list, as the legacy `CurrentIndex + 1` gave); `total` is shown as at least 1.
#[allow(clippy::too_many_arguments)]
pub fn status_text(position: usize, total: usize, width: u32, height: u32, bytes: u64, zoom: f64, suffix: &str, nf: &NumberFormat) -> String {
    format!(
        "{position} / {}  •  {width} × {height} px  •  {}  •  {}%{suffix}",
        total.max(1),
        format_file_size(bytes, nf),
        zoom_percent(zoom)
    )
}

/// Window and title-bar text: `photo.jpg - PViewer`, or `PViewer` without an image.
pub fn title_text(file_name: Option<&str>) -> String {
    match file_name {
        Some(name) if !name.is_empty() => format!("{name} - PViewer"),
        _ => "PViewer".to_string(),
    }
}

/// Multi-frame pill: `Frame 2 / 5` for animations, `Page 2 / 5` otherwise.
pub fn frame_label(animated: bool, index: usize, count: usize) -> String {
    format!("{} {} / {}", if animated { "Frame" } else { "Page" }, index + 1, count)
}

/// Legacy `GetViewportDecodeSize`: the viewport in physical pixels (ceil), falling back to the
/// window size and then to 1280 × 740.
pub fn decode_box(viewport: (f64, f64), window: (f64, f64), scale: f64) -> (u32, u32) {
    let pick = |v: f64, w: f64, d: f64| if v > 0.0 { v } else if w > 0.0 { w } else { d };
    let w = pick(viewport.0, window.0, 1280.0);
    let h = pick(viewport.1, window.1, 740.0);
    let s = if scale > 0.0 { scale } else { 1.0 };
    ((w * s).ceil() as u32, (h * s).ceil() as u32)
}

/// Legacy `MaybeUpgradeToFullResolution` condition.
pub fn needs_full_resolution(image_max_edge: u32, preview_max_edge: u32, zoom: f64, scale: f64) -> bool {
    image_max_edge > preview_max_edge && image_max_edge as f64 * zoom * scale > preview_max_edge as f64 * FULL_RES_TOLERANCE
}

/// Scroll extent of the stage (image + border + margin) along one axis.
pub fn stage_extent(image_px: u32, zoom: f64) -> f64 {
    image_px as f64 * zoom + 2.0 * (STAGE_BORDER + STAGE_MARGIN)
}

/// Clamps a scroll offset to `0 ..= extent - viewport`.
pub fn clamp_offset(offset: f64, extent: f64, viewport: f64) -> f64 {
    offset.clamp(0.0, (extent - viewport).max(0.0))
}

/// Where the stage's outer edge sits inside the viewport: centered when it fits, else scrolled.
pub fn stage_origin(extent: f64, viewport: f64, offset: f64) -> f64 {
    if extent <= viewport { ((viewport - extent) / 2.0).floor() } else { -clamp_offset(offset, extent, viewport) }
}

/// Scroll position of the image stage plus the zoom state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewState {
    pub zoom: f64,
    pub fit: bool,
    pub offset_x: f64,
    pub offset_y: f64,
}

impl Default for ViewState {
    fn default() -> Self {
        ViewState { zoom: 1.0, fit: true, offset_x: 0.0, offset_y: 0.0 }
    }
}

impl ViewState {
    /// Fit mode: recomputed on every viewport resize.
    pub fn fit_to(&mut self, img: (u32, u32), viewport: (f64, f64)) {
        if img.0 == 0 || img.1 == 0 {
            return;
        }
        self.fit = true;
        self.zoom = fit_zoom(img.0, img.1, viewport.0, viewport.1);
        self.clamp(img, viewport);
    }

    /// Explicit zoom (buttons, wheel, slider, 100 %): the scroll offsets stay where they are,
    /// as the legacy ScrollViewer kept them, clamped to the new extent.
    pub fn set_zoom(&mut self, zoom: f64, img: (u32, u32), viewport: (f64, f64)) {
        self.fit = false;
        self.zoom = clamp_zoom(zoom);
        self.clamp(img, viewport);
    }

    /// Default zoom after an image is shown (`DefaultZoom` setting).
    pub fn reset(&mut self, fit_to_window: bool, img: (u32, u32), viewport: (f64, f64)) {
        self.offset_x = 0.0;
        self.offset_y = 0.0;
        if fit_to_window { self.fit_to(img, viewport) } else { self.set_zoom(1.0, img, viewport) }
    }

    /// Double-click: fit ↔ 100 %.
    pub fn toggle_fit_actual(&mut self, img: (u32, u32), viewport: (f64, f64)) {
        if self.fit { self.set_zoom(1.0, img, viewport) } else { self.fit_to(img, viewport) }
    }

    pub fn wheel(&mut self, delta_up: bool, img: (u32, u32), viewport: (f64, f64)) {
        let z = if delta_up { self.zoom * ZOOM_WHEEL_STEP } else { self.zoom / ZOOM_WHEEL_STEP };
        self.set_zoom(z, img, viewport);
    }

    /// Drag-to-pan from the offsets captured at mouse-down.
    pub fn pan_from(&mut self, start: (f64, f64), dx: f64, dy: f64, img: (u32, u32), viewport: (f64, f64)) {
        self.offset_x = start.0 - dx;
        self.offset_y = start.1 - dy;
        self.clamp(img, viewport);
    }

    pub fn clamp(&mut self, img: (u32, u32), viewport: (f64, f64)) {
        self.offset_x = clamp_offset(self.offset_x, stage_extent(img.0, self.zoom), viewport.0);
        self.offset_y = clamp_offset(self.offset_y, stage_extent(img.1, self.zoom), viewport.1);
    }

    /// Top-left and size of the drawn image in physical pixels, rounded the way WinUI's layout
    /// rounding placed it: the centering offset, the 20 px margin and the 1 px border are each
    /// rounded to whole device pixels (measured: 640 × 380 at 100 % in a 1262 px wide viewport at
    /// 125 % starts at x = 231).
    pub fn image_rect_px(&self, img: (u32, u32), viewport: (f64, f64), scale: f64) -> (f64, f64, f64, f64) {
        let inset = (STAGE_MARGIN * scale).round() + (STAGE_BORDER * scale).round();
        let axis = |px: u32, viewport: f64, offset: f64| {
            let extent = stage_extent(px, self.zoom);
            let origin = if extent <= viewport { (viewport - extent) / 2.0 } else { -clamp_offset(offset, extent, viewport) };
            (origin * scale).round() + inset
        };
        (
            axis(img.0, viewport.0, self.offset_x),
            axis(img.1, viewport.1, self.offset_y),
            (img.0 as f64 * self.zoom * scale).round(),
            (img.1 as f64 * self.zoom * scale).round(),
        )
    }

    /// Top-left of the drawn image (inside border and margin) relative to the viewport.
    pub fn image_origin(&self, img: (u32, u32), viewport: (f64, f64)) -> (f64, f64) {
        let inset = STAGE_MARGIN + STAGE_BORDER;
        (
            stage_origin(stage_extent(img.0, self.zoom), viewport.0, self.offset_x) + inset,
            stage_origin(stage_extent(img.1, self.zoom), viewport.1, self.offset_y) + inset,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_zoom_cases() {
        assert_eq!(fit_zoom(640, 380, 1262.0, 656.0), 1.0);
        let z = fit_zoom(4000, 3000, 1262.0, 656.0);
        assert!((z - (656.0 - 48.0) / 3000.0).abs() < 1e-12, "{z}");
        assert_eq!(fit_zoom(100, 100, 120.0, 120.0), 1.0, "available area is at least 200 × 150");
        assert_eq!(fit_zoom(100_000, 10, 1262.0, 656.0), ZOOM_MIN, "clamped");
        assert_eq!(fit_zoom(0, 10, 1262.0, 656.0), 1.0);
    }

    #[test]
    fn zoom_percent_ties_even() {
        assert_eq!(zoom_percent(1.0), 100);
        assert_eq!(zoom_percent(0.005), 0);
        assert_eq!(zoom_percent(0.015), 2);
        assert_eq!(zoom_percent(0.025), 2);
        assert_eq!(zoom_percent(1.25 * 1.25), 156);
        assert_eq!(zoom_text(0.2026666), "20%");
    }

    #[test]
    fn status_text_matches_screenshot() {
        let nf = NumberFormat::en_us();
        assert_eq!(status_text(1, 2, 640, 380, 49971, 1.0, "", &nf), "1 / 2  •  640 × 380 px  •  48.8 KB  •  100%");
        assert_eq!(
            status_text(3, 0, 320, 240, 2048, 0.5, " • JPEG 4:2:0 (MCU 16×16)", &nf),
            "3 / 1  •  320 × 240 px  •  2.0 KB  •  50% • JPEG 4:2:0 (MCU 16×16)"
        );
    }

    #[test]
    fn title_text_cases() {
        assert_eq!(title_text(Some("sample-capture.png")), "sample-capture.png - PViewer");
        assert_eq!(title_text(None), "PViewer");
        assert_eq!(title_text(Some("")), "PViewer");
    }

    #[test]
    fn frame_labels() {
        assert_eq!(frame_label(true, 0, 3), "Frame 1 / 3");
        assert_eq!(frame_label(false, 1, 2), "Page 2 / 2");
    }

    #[test]
    fn decode_box_uses_physical_pixels() {
        assert_eq!(decode_box((1262.0, 656.0), (1262.0, 730.0), 1.25), (1578, 820));
        assert_eq!(decode_box((0.0, 0.0), (1262.0, 730.0), 1.0), (1262, 730));
        assert_eq!(decode_box((0.0, 0.0), (0.0, 0.0), 1.0), (1280, 740));
    }

    #[test]
    fn full_resolution_upgrade_threshold() {
        assert!(!needs_full_resolution(4000, 1578, 0.2, 1.25), "fit view is covered by the preview");
        assert!(needs_full_resolution(4000, 1578, 1.0, 1.25));
        assert!(!needs_full_resolution(1500, 1578, 4.0, 1.25), "the preview is already full size");
        assert!(!needs_full_resolution(4000, 1578, 1578.0 * 1.05 / 4000.0 / 1.25, 1.25));
    }

    #[test]
    fn stage_centers_or_scrolls() {
        // 640 × 380 at 100 % in a 1262 × 656 viewport: centered.
        let v = ViewState::default();
        let (x, y) = v.image_origin((640, 380), (1262.0, 656.0));
        assert_eq!((x, y), (((1262.0 - 682.0) / 2.0f64).floor() + 21.0, ((656.0 - 422.0) / 2.0f64).floor() + 21.0));
        // Larger than the viewport: offsets clamp to the extent.
        let mut v = ViewState::default();
        v.set_zoom(1.0, (4000, 3000), (1262.0, 656.0));
        v.pan_from((0.0, 0.0), -10_000.0, -10_000.0, (4000, 3000), (1262.0, 656.0));
        assert_eq!((v.offset_x, v.offset_y), (4042.0 - 1262.0, 3042.0 - 656.0));
        assert_eq!(v.image_origin((4000, 3000), (1262.0, 656.0)), (-(4042.0 - 1262.0) + 21.0, -(3042.0 - 656.0) + 21.0));
    }

    #[test]
    fn image_rect_matches_legacy_layout_rounding() {
        // Legacy screenshot at 125 %: viewport 1262 × 636 px, image border at x 230, image 231–1030,
        // image rows from 174 − 94 = 80 (the legacy edge is anti-aliased at 79.5).
        let v = ViewState::default();
        let (x, y, w, h) = v.image_rect_px((640, 380), (1262.0 / 1.25, 636.0 / 1.25), 1.25);
        assert_eq!((x, y, w, h), (231.0, 80.0, 800.0, 475.0));
        // Scrolled: the offset moves the image, still on whole pixels.
        let mut v = ViewState::default();
        v.set_zoom(1.0, (4000, 3000), (1000.0, 600.0));
        v.pan_from((0.0, 0.0), -100.3, -50.0, (4000, 3000), (1000.0, 600.0));
        let (x, y, _, _) = v.image_rect_px((4000, 3000), (1000.0, 600.0), 1.25);
        assert_eq!((x, y), (-125.0 + 26.0, -63.0 + 26.0));
    }

    #[test]
    fn wheel_keeps_offsets_and_clamps() {
        let img = (4000, 3000);
        let vp = (1262.0, 656.0);
        let mut v = ViewState::default();
        v.set_zoom(1.0, img, vp);
        v.pan_from((0.0, 0.0), -500.0, -400.0, img, vp);
        v.wheel(true, img, vp);
        assert!((v.zoom - 1.15).abs() < 1e-12);
        assert_eq!((v.offset_x, v.offset_y), (500.0, 400.0));
        for _ in 0..40 {
            v.wheel(false, img, vp);
        }
        assert_eq!(v.zoom, ZOOM_MIN);
        assert_eq!((v.offset_x, v.offset_y), (0.0, 0.0), "content fits again");
        assert!(!v.fit);
    }

    #[test]
    fn double_click_toggles_fit_and_actual() {
        let img = (4000, 3000);
        let vp = (1262.0, 656.0);
        let mut v = ViewState::default();
        v.reset(true, img, vp);
        assert!(v.fit && v.zoom < 1.0);
        v.toggle_fit_actual(img, vp);
        assert!(!v.fit && v.zoom == 1.0);
        v.toggle_fit_actual(img, vp);
        assert!(v.fit && v.zoom < 1.0);
        v.reset(false, img, vp);
        assert!(!v.fit && v.zoom == 1.0, "DefaultZoom = ActualSize");
    }
}
