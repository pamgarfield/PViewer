//! Image editing, crop overlay, resize dialog, batch convert/rename, Save As / Save Lossless,
//! Undo/Redo, and unsaved-changes confirmation wired into [`Controller`].

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use ::image::RgbaImage;
use slint::ComponentHandle;

use pviewer::app::keymap::Arrow;
use pviewer::app::view;
use pviewer::image::batch::{self, BatchJobOptions};
use pviewer::image::decoder::Frame;
use pviewer::image::isobmff_crop;
use pviewer::image::lossless_jpeg;
use pviewer::image::processor::{ImageProcessor, ResampleFilterMode};
use pviewer::platform::windows as win;

use super::{Controller, with_controller};

#[derive(Clone, Debug)]
pub(super) struct CropDrag {
    pub handle: String,
    pub start_screen: (f64, f64),
    pub start_rect: (f64, f64, f64, f64),
}

#[derive(Default)]
pub(super) struct CropSession {
    pub active: bool,
    /// Selection rectangle in image pixel coordinates `(x, y, w, h)`.
    pub rect: (f64, f64, f64, f64),
    /// Aspect ratio (`w / h`) when locked, or `None` for Free.
    pub aspect: Option<f64>,
    pub aspect_index: i32,
    pub mcu_snap: bool,
    pub drag: Option<CropDrag>,
}

#[derive(Clone)]
pub(super) enum PendingLeave {
    Close,
    LoadPath { path: PathBuf, reset_listing: bool },
}

impl Controller {
    // ------------------------------------------------------------------ processor sync

    pub(super) fn reset_processor(&self) {
        self.processor.borrow_mut().clear();
        self.exit_crop_mode();
        self.sync_edit_ui();
    }

    pub(super) fn sync_edit_ui(&self) {
        let ui = self.ui();
        let proc = self.processor.borrow();
        ui.set_can_undo(proc.can_undo());
        ui.set_can_redo(proc.can_redo());
        let modified = proc.is_modified();
        drop(proc);

        if let Some(shown) = self.state.borrow().shown.as_ref() {
            let name = super::file_name(&shown.image.path);
            let title = if modified {
                format!("*{name} - PViewer")
            } else {
                view::title_text(Some(&name))
            };
            ui.set_title_text(title.into());
        }
    }

    /// Ensures `self.processor` holds the full-resolution pixels of the currently shown image.
    pub(super) fn ensure_processor_loaded(&self) -> Result<(), String> {
        if self.processor.borrow().is_loaded() {
            return Ok(());
        }
        let (path, is_preview, frame_rgba) = {
            let st = self.state.borrow();
            let Some(shown) = st.shown.as_ref() else {
                return Err("No image is currently loaded.".into());
            };
            let rgba = shown.image.frames.get(shown.frame).map(|f| f.image.clone());
            (shown.image.path.clone(), shown.image.is_preview, rgba)
        };

        let mut proc = self.processor.borrow_mut();
        if is_preview {
            proc.load_path(&path).map_err(|e| e.to_string())?;
        } else if let Some(rgba) = frame_rgba {
            proc.load_rgba_arc(rgba, Some(path));
        } else {
            proc.load_path(&path).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Pushes an edited full-resolution RGBA image into `State::shown` and refreshes UI/status/info.
    pub(super) fn apply_edited_image(&self, rgba: Arc<RgbaImage>, status_note: Option<&str>) {
        self.stop_animation();
        let (w, h) = rgba.dimensions();
        let fit = self.store.borrow().current.default_zoom == pviewer::config::DefaultZoom::FitToWindow;
        let fit_box = fit.then(|| self.decode_box());
        let (slint_img, display_max_edge, _) = super::display_image_for_box(&rgba, fit_box);
        let jpeg_info = self.processor.borrow().mcu_info().cloned();

        let viewport = self.viewport();
        {
            let mut st = self.state.borrow_mut();
            if let Some(shown) = st.shown.as_mut() {
                let mut updated = (*shown.image).clone();
                updated.width = w;
                updated.height = h;
                updated.is_preview = false;
                updated.frames = vec![Frame { image: rgba.clone(), delay_ms: 0 }];
                shown.image = Arc::new(updated);
                shown.frame = 0;
                shown.frames = vec![Some(slint_img.clone())];
                shown.jpeg = jpeg_info;
                shown.full_res_requested = true;
                shown.display_max_edge = display_max_edge;
                st.view.reset(fit, (w, h), viewport);
                st.pan = None;
            }
        }

        let ui = self.ui();
        ui.set_image(slint_img);
        ui.set_frame_pill_visible(false);
        self.apply_view(false);
        self.sync_edit_ui();
        self.update_status();
        if let Some(msg) = status_note {
            ui.set_status_text(msg.into());
        }
        if self.state.borrow().info_visible {
            self.update_info_pane();
        }
        if self.store.borrow().current.auto_copy_to_clipboard {
            let copy_img = (*rgba).clone();
            let _ = std::thread::Builder::new().name("pviewer-autocopy".into()).spawn(move || {
                if let Err(e) = win::copy_image_to_clipboard(&copy_img) {
                    tracing::warn!("Auto-copy after edit failed: {e}");
                }
            });
        }
    }

    // ------------------------------------------------------------------ single-step edits

    pub(super) fn run_edit(
        &self,
        label: &str,
        op: impl FnOnce(&mut ImageProcessor) -> Result<Arc<RgbaImage>, pviewer::image::processor::ProcessError>,
    ) {
        if self.state.borrow().shown.is_none() {
            return;
        }
        if self.crop.borrow().active {
            self.exit_crop_mode();
        }
        if let Err(e) = self.ensure_processor_loaded() {
            tracing::error!("{label} failed: {e}");
            self.ui().set_status_text(format!("{label} failed: {e}").into());
            return;
        }
        let res = op(&mut self.processor.borrow_mut());
        match res {
            Ok(rgba) => {
                let lossless_tag = if self.processor.borrow().has_lossless_jpeg_bytes() {
                    format!("{label} (lossless JPEG)")
                } else {
                    label.to_string()
                };
                self.apply_edited_image(rgba, Some(&lossless_tag));
            }
            Err(e) => {
                tracing::error!("{label} failed: {e}");
                self.ui().set_status_text(format!("{label} failed: {e}").into());
            }
        }
    }

    pub(super) fn edit_undo(&self) {
        if self.crop.borrow().active {
            self.exit_crop_mode();
        }
        let next = self.processor.borrow_mut().undo();
        if let Some(rgba) = next {
            self.apply_edited_image(rgba, Some("Undo"));
        }
    }

    pub(super) fn edit_redo(&self) {
        if self.crop.borrow().active {
            self.exit_crop_mode();
        }
        let next = self.processor.borrow_mut().redo();
        if let Some(rgba) = next {
            self.apply_edited_image(rgba, Some("Redo"));
        }
    }

    /// Applies CLI edit switches (`/crop`, `/rotate_l`, `/rotate_r`, `/hflip`, `/vflip`, `/resize`, `/gray`)
    /// after the launch image has been shown.
    pub(super) fn apply_launch_cli_edits(&self) {
        let o = &self.options;
        let any = o.crop_rect.is_some()
            || o.rotate_left
            || o.rotate_right
            || o.flip_horizontal
            || o.flip_vertical
            || o.resize.is_some()
            || o.grayscale;
        if !any || self.state.borrow().shown.is_none() {
            return;
        }
        if let Err(e) = self.ensure_processor_loaded() {
            tracing::error!("CLI edit load failed: {e}");
            return;
        }
        let res = {
            let mut proc = self.processor.borrow_mut();
            crate::apply_cli_edits(&mut proc, o).map(|edited| (edited, proc.current_rgba()))
        };
        match res {
            Ok((true, Some(rgba))) => self.apply_edited_image(rgba, None),
            Ok(_) => {}
            Err(e) => tracing::error!("CLI edit failed: {e}"),
        }
    }

    // ------------------------------------------------------------------ crop mode

    pub(super) fn toggle_crop_mode(&self) {
        if self.crop.borrow().active {
            self.exit_crop_mode();
        } else {
            self.enter_crop_mode();
        }
    }

    pub(super) fn enter_crop_mode(&self) {
        let Some((iw, ih, path, shown_jpeg)) = self
            .state
            .borrow()
            .shown
            .as_ref()
            .map(|s| (s.image.width, s.image.height, s.image.path.clone(), s.jpeg.is_some()))
        else {
            return;
        };
        if iw == 0 || ih == 0 {
            return;
        }
        // Avoid decoding a 35+ MB full-res buffer just to show the crop overlay; compute lossless
        // capability from existing metadata and load `ImageProcessor` lazily on Apply / Save Lossless.
        let (jpeg_lossless, is_modified) = {
            let proc = self.processor.borrow();
            let jpeg = if proc.is_loaded() { proc.is_lossless_jpeg_capable() } else { shown_jpeg };
            (jpeg, proc.is_modified())
        };
        let lossless_avail = jpeg_lossless || (!is_modified && isobmff_crop::is_isobmff_extension(&path));

        // Start with centered 80% selection (matches legacy UX).
        let margin_x = (iw as f64 * 0.1).floor();
        let margin_y = (ih as f64 * 0.1).floor();
        let cw = (iw as f64 - 2.0 * margin_x).max(1.0);
        let ch = (ih as f64 - 2.0 * margin_y).max(1.0);

        {
            let mut c = self.crop.borrow_mut();
            c.active = true;
            c.rect = (margin_x, margin_y, cw, ch);
            c.aspect = None;
            c.aspect_index = 0;
            c.mcu_snap = jpeg_lossless;
            c.drag = None;
        }
        let ui = self.ui();
        ui.set_menu_open(false);
        ui.set_zoom_flyout_open(false);
        ui.set_crop_lossless_available(lossless_avail);
        ui.set_crop_aspect_index(0);
        ui.set_crop_active(true);
        self.sync_crop_overlay();
    }

    pub(super) fn exit_crop_mode(&self) {
        let mut c = self.crop.borrow_mut();
        if !c.active {
            return;
        }
        c.active = false;
        c.drag = None;
        drop(c);
        self.ui().set_crop_active(false);
    }

    pub(super) fn sync_crop_overlay(&self) {
        let c = self.crop.borrow();
        if !c.active {
            return;
        }
        let Some((iw, ih)) = self.state.borrow().shown.as_ref().map(|s| (s.image.width as f64, s.image.height as f64)) else {
            return;
        };
        if iw <= 0.0 || ih <= 0.0 {
            return;
        }

        let (mut rx, mut ry, mut rw, mut rh) = c.rect;
        let mcu_info = self
            .processor
            .borrow()
            .mcu_info()
            .cloned()
            .or_else(|| self.state.borrow().shown.as_ref().and_then(|s| s.jpeg.clone()));
        if c.mcu_snap
            && let Some(ref info) = mcu_info {
                let (sx, sy, sw, sh) = lossless_jpeg::snap_crop_rect_to_mcu(
                    rx.round().max(0.0) as u32,
                    ry.round().max(0.0) as u32,
                    rw.round().max(1.0) as u32,
                    rh.round().max(1.0) as u32,
                    iw as u32,
                    ih as u32,
                    info.mcu_width,
                    info.mcu_height,
                    false,
                );
                rx = sx as f64;
                ry = sy as f64;
                rw = sw as f64;
                rh = sh as f64;
            }

        let ui = self.ui();
        let ix = ui.get_image_x() as f64;
        let iy = ui.get_image_y() as f64;
        let disp_w = ui.get_image_w() as f64;
        let disp_h = ui.get_image_h() as f64;
        let scale_x = disp_w / iw;
        let scale_y = disp_h / ih;

        ui.set_crop_x((ix + rx * scale_x) as f32);
        ui.set_crop_y((iy + ry * scale_y) as f32);
        ui.set_crop_w((rw * scale_x).max(4.0) as f32);
        ui.set_crop_h((rh * scale_y).max(4.0) as f32);
        ui.set_crop_mcu_snap(c.mcu_snap);

        let info_text = if c.mcu_snap {
            if let Some(ref info) = mcu_info {
                format!("{}×{} • MCU {}×{}", rw.round() as u32, rh.round() as u32, info.mcu_width, info.mcu_height)
            } else {
                format!("{}×{}", rw.round() as u32, rh.round() as u32)
            }
        } else {
            format!("{}×{}", rw.round() as u32, rh.round() as u32)
        };
        ui.set_crop_info_text(info_text.into());
    }

    pub(super) fn on_crop_drag_start(&self, handle: &str, sx: f64, sy: f64) {
        let mut c = self.crop.borrow_mut();
        if !c.active {
            return;
        }
        let start_rect = c.rect;
        c.drag = Some(CropDrag { handle: handle.to_string(), start_screen: (sx, sy), start_rect });
    }

    pub(super) fn on_crop_drag_move(&self, sx: f64, sy: f64) {
        let Some((iw, ih)) = self.state.borrow().shown.as_ref().map(|s| (s.image.width as f64, s.image.height as f64)) else {
            return;
        };
        let ui = self.ui();
        let disp_w = ui.get_image_w() as f64;
        let disp_h = ui.get_image_h() as f64;
        if disp_w <= 0.0 || disp_h <= 0.0 {
            return;
        }
        let inv_x = iw / disp_w;
        let inv_y = ih / disp_h;

        {
            let mut c = self.crop.borrow_mut();
            let Some(drag) = c.drag.clone() else { return };
            let dx = (sx - drag.start_screen.0) * inv_x;
            let dy = (sy - drag.start_screen.1) * inv_y;
            let (ox, oy, ow, oh) = drag.start_rect;
            let min_sz = 16.0f64.min(iw).min(ih);

            let (mut nx, mut ny, mut nw, mut nh) = match drag.handle.as_str() {
                "move" => {
                    let x = (ox + dx).clamp(0.0, (iw - ow).max(0.0));
                    let y = (oy + dy).clamp(0.0, (ih - oh).max(0.0));
                    (x, y, ow, oh)
                }
                "br" => {
                    let w = (ow + dx).clamp(min_sz, iw - ox);
                    let h = (oh + dy).clamp(min_sz, ih - oy);
                    (ox, oy, w, h)
                }
                "tl" => {
                    let right = ox + ow;
                    let bottom = oy + oh;
                    let x = (ox + dx).clamp(0.0, right - min_sz);
                    let y = (oy + dy).clamp(0.0, bottom - min_sz);
                    (x, y, right - x, bottom - y)
                }
                "tr" => {
                    let bottom = oy + oh;
                    let y = (oy + dy).clamp(0.0, bottom - min_sz);
                    let w = (ow + dx).clamp(min_sz, iw - ox);
                    (ox, y, w, bottom - y)
                }
                "bl" => {
                    let right = ox + ow;
                    let x = (ox + dx).clamp(0.0, right - min_sz);
                    let h = (oh + dy).clamp(min_sz, ih - oy);
                    (x, oy, right - x, h)
                }
                _ => (ox, oy, ow, oh),
            };

            if drag.handle != "move"
                && let Some(ratio) = c.aspect {
                    nh = (nw / ratio).clamp(min_sz, ih - ny);
                    nw = (nh * ratio).clamp(min_sz, iw - nx);
                }
            nx = nx.clamp(0.0, (iw - min_sz).max(0.0));
            ny = ny.clamp(0.0, (ih - min_sz).max(0.0));
            nw = nw.clamp(min_sz, iw - nx);
            nh = nh.clamp(min_sz, ih - ny);
            c.rect = (nx, ny, nw, nh);
        }
        self.sync_crop_overlay();
    }

    pub(super) fn on_crop_drag_end(&self) {
        self.crop.borrow_mut().drag = None;
    }

    pub(super) fn set_crop_aspect(&self, index: i32) {
        let Some((iw, ih)) = self.state.borrow().shown.as_ref().map(|s| (s.image.width as f64, s.image.height as f64)) else {
            return;
        };
        let ratio = match index {
            1 => Some(iw / ih.max(1.0)),
            2 => Some(1.0),
            3 => Some(4.0 / 3.0),
            4 => Some(16.0 / 9.0),
            5 => Some(3.0 / 2.0),
            _ => None,
        };
        {
            let mut c = self.crop.borrow_mut();
            c.aspect_index = index;
            c.aspect = ratio;
            if let Some(r) = ratio {
                let (x, y, w, h) = c.rect;
                let cx = x + w / 2.0;
                let cy = y + h / 2.0;
                let mut nw = w;
                let mut nh = nw / r;
                if nh > ih {
                    nh = ih;
                    nw = nh * r;
                }
                if nw > iw {
                    nw = iw;
                    nh = nw / r;
                }
                let nx = (cx - nw / 2.0).clamp(0.0, (iw - nw).max(0.0));
                let ny = (cy - nh / 2.0).clamp(0.0, (ih - nh).max(0.0));
                c.rect = (nx, ny, nw.max(1.0), nh.max(1.0));
            }
        }
        self.ui().set_crop_aspect_index(index);
        self.sync_crop_overlay();
    }

    pub(super) fn swap_crop_aspect(&self) {
        let Some((iw, ih)) = self.state.borrow().shown.as_ref().map(|s| (s.image.width as f64, s.image.height as f64)) else {
            return;
        };
        {
            let mut c = self.crop.borrow_mut();
            if !c.active {
                return;
            }
            if let Some(r) = c.aspect {
                c.aspect = Some(1.0 / r);
            }
            let (x, y, w, h) = c.rect;
            let cx = x + w / 2.0;
            let cy = y + h / 2.0;
            let nw = h.min(iw);
            let nh = w.min(ih);
            let nx = (cx - nw / 2.0).clamp(0.0, (iw - nw).max(0.0));
            let ny = (cy - nh / 2.0).clamp(0.0, (ih - nh).max(0.0));
            c.rect = (nx, ny, nw.max(1.0), nh.max(1.0));
        }
        self.sync_crop_overlay();
    }

    pub(super) fn reset_crop(&self) {
        let Some((iw, ih)) = self.state.borrow().shown.as_ref().map(|s| (s.image.width as f64, s.image.height as f64)) else {
            return;
        };
        {
            let mut c = self.crop.borrow_mut();
            if !c.active {
                return;
            }
            c.rect = (0.0, 0.0, iw, ih);
            c.aspect = None;
            c.aspect_index = 0;
        }
        self.ui().set_crop_aspect_index(0);
        self.sync_crop_overlay();
    }

    pub(super) fn toggle_crop_mcu_snap(&self) {
        {
            let mut c = self.crop.borrow_mut();
            if !c.active {
                return;
            }
            c.mcu_snap = !c.mcu_snap;
        }
        self.sync_crop_overlay();
    }

    pub(super) fn nudge_crop(&self, direction: Arrow, large: bool) {
        let Some((iw, ih)) = self.state.borrow().shown.as_ref().map(|s| (s.image.width as f64, s.image.height as f64)) else {
            return;
        };
        let step = if large { 16.0 } else { 1.0 };
        {
            let mut c = self.crop.borrow_mut();
            if !c.active {
                return;
            }
            let (mut x, mut y, w, h) = c.rect;
            match direction {
                Arrow::Left => x = (x - step).max(0.0),
                Arrow::Right => x = (x + step).min((iw - w).max(0.0)),
                Arrow::Up => y = (y - step).max(0.0),
                Arrow::Down => y = (y + step).min((ih - h).max(0.0)),
            }
            c.rect = (x, y, w, h);
        }
        self.sync_crop_overlay();
    }

    pub(super) fn apply_crop(&self) {
        let (x, y, w, h, snap) = {
            let c = self.crop.borrow();
            if !c.active {
                return;
            }
            (
                c.rect.0.round().max(0.0) as u32,
                c.rect.1.round().max(0.0) as u32,
                c.rect.2.round().max(1.0) as u32,
                c.rect.3.round().max(1.0) as u32,
                c.mcu_snap,
            )
        };
        self.exit_crop_mode();
        self.run_edit("Crop", |p| p.crop(x, y, w, h, snap));
    }

    pub(super) fn on_crop_action(self: &Rc<Self>, act: &str) {
        match act {
            "apply" => self.apply_crop(),
            "cancel" => self.exit_crop_mode(),
            "reset" => self.reset_crop(),
            "swap" => self.swap_crop_aspect(),
            "toggle-mcu" => self.toggle_crop_mcu_snap(),
            "save-lossless" => self.save_lossless_dialog(),
            _ => {}
        }
    }

    // ------------------------------------------------------------------ resize dialog

    pub(super) fn open_resize_dialog(&self) {
        let Some((w, h)) = self.state.borrow().shown.as_ref().map(|s| (s.image.width, s.image.height)) else {
            return;
        };
        let ui = self.ui();
        ui.set_menu_open(false);
        ui.set_zoom_flyout_open(false);
        ui.set_resize_width_text(w.to_string().into());
        ui.set_resize_height_text(h.to_string().into());
        ui.set_resize_keep_aspect(true);
        ui.set_resize_filter_index(0);
        ui.set_resize_open(true);
    }

    pub(super) fn on_resize_accepted(&self, w_text: &str, h_text: &str, keep_aspect: bool, filter_idx: i32) {
        let Ok(w) = w_text.trim().parse::<u32>() else {
            self.ui().set_status_text("Resize: invalid width".into());
            return;
        };
        let Ok(h) = h_text.trim().parse::<u32>() else {
            self.ui().set_status_text("Resize: invalid height".into());
            return;
        };
        if w == 0 || h == 0 || w > 32768 || h > 32768 {
            self.ui().set_status_text("Resize: dimensions must be 1..32768".into());
            return;
        }
        let filter = ResampleFilterMode::from_index(filter_idx);
        self.run_edit(&format!("Resized to {w}×{h}"), |p| p.resize(w, h, keep_aspect, filter));
    }

    // ------------------------------------------------------------------ save as & save lossless

    pub(super) fn save_as_dialog(self: &Rc<Self>) {
        let Some(path) = self.current_path() else { return };
        if let Err(e) = self.ensure_processor_loaded() {
            self.ui().set_status_text(format!("Save failed: {e}").into());
            return;
        }
        let default_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "image.png".into());
        let mut dialog = rfd::AsyncFileDialog::new()
            .set_file_name(&default_name)
            .add_filter("PNG Image", &["png"])
            .add_filter("JPEG Image", &["jpg", "jpeg"])
            .add_filter("WebP Image", &["webp"])
            .add_filter("BMP Image", &["bmp"])
            .add_filter("TIFF Image", &["tif", "tiff"])
            .add_filter("GIF Image", &["gif"])
            .add_filter("ICO Icon", &["ico"])
            .add_filter("QOI Image", &["qoi"])
            .add_filter("TGA Image", &["tga"]);
        if let Some(parent) = path.parent() {
            dialog = dialog.set_directory(parent);
        }
        let quality = self.store.borrow().current.jpeg_quality.clamp(1, 100) as u8;
        let _ = slint::spawn_local(async move {
            let Some(handle) = dialog.save_file().await else { return };
            let out_path = handle.path().to_path_buf();
            with_controller(|c| {
                match c.processor.borrow_mut().save_to_file(&out_path, quality) {
                    Ok(()) => {
                        c.sync_edit_ui();
                        c.ui().set_status_text(format!("Saved: {}", super::file_name(&out_path)).into());
                        c.finish_pending_leave_if_any();
                    }
                    Err(e) => {
                        tracing::error!("Save failed: {e}");
                        c.ui().set_status_text(format!("Save failed: {e}").into());
                    }
                }
            });
        });
    }

    pub(super) fn save_lossless_dialog(self: &Rc<Self>) {
        let Some(path) = self.current_path() else { return };
        if let Err(e) = self.ensure_processor_loaded() {
            self.ui().set_status_text(format!("Lossless save failed: {e}").into());
            return;
        }
        let crop_rect = {
            let c = self.crop.borrow();
            if c.active {
                Some((
                    (
                        c.rect.0.round().max(0.0) as u32,
                        c.rect.1.round().max(0.0) as u32,
                        c.rect.2.round().max(1.0) as u32,
                        c.rect.3.round().max(1.0) as u32,
                    ),
                    c.mcu_snap,
                ))
            } else {
                None
            }
        };

        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("image");
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("jpg");
        let suggested = format!("{stem}_lossless.{ext}");
        let mut dialog = rfd::AsyncFileDialog::new()
            .set_file_name(&suggested)
            .add_filter("Lossless Image", &[ext]);
        if let Some(parent) = path.parent() {
            dialog = dialog.set_directory(parent);
        }
        let _ = slint::spawn_local(async move {
            let Some(handle) = dialog.save_file().await else { return };
            let out_path = handle.path().to_path_buf();
            with_controller(|c| {
                let (rect, snap) = match crop_rect {
                    Some((r, s)) => (Some(r), s),
                    None => (None, true),
                };
                match c.processor.borrow_mut().save_lossless_copy(&out_path, rect, snap) {
                    Ok(msg) => {
                        c.ui().set_status_text(msg.into());
                    }
                    Err(e) => {
                        tracing::warn!("Lossless save failed: {e}");
                        c.ui().set_status_text(format!("{e}").into());
                    }
                }
            });
        });
    }

    // ------------------------------------------------------------------ batch dialog

    pub(super) fn open_batch_dialog(&self) {
        let files = self.nav.borrow().files().to_vec();
        let default_dir = self
            .current_path()
            .and_then(|p| p.parent().map(|d| d.join("PViewer_Batch")))
            .unwrap_or_else(|| PathBuf::from("PViewer_Batch"));
        let ui = self.ui();
        ui.set_menu_open(false);
        ui.set_zoom_flyout_open(false);
        ui.set_batch_file_count_text(format!("{} image(s) in current folder", files.len()).into());
        ui.set_batch_output_dir(default_dir.to_string_lossy().into_owned().into());
        ui.set_batch_status_text("".into());
        ui.set_batch_open(true);
    }

    pub(super) fn on_batch_pick_output_dir(&self) {
        let cur = self.ui().get_batch_output_dir().to_string();
        let mut dialog = rfd::AsyncFileDialog::new();
        let cur_path = PathBuf::from(&cur);
        if cur_path.is_dir() {
            dialog = dialog.set_directory(&cur_path);
        } else if let Some(parent) = cur_path.parent().filter(|p| p.is_dir()) {
            dialog = dialog.set_directory(parent);
        }
        let _ = slint::spawn_local(async move {
            let Some(dir) = dialog.pick_folder().await else { return };
            let s = dir.path().to_string_lossy().into_owned();
            with_controller(|c| c.ui().set_batch_output_dir(s.into()));
        });
    }

    pub(super) fn on_batch_run(&self) {
        let files = self.nav.borrow().files().to_vec();
        if files.is_empty() {
            self.ui().set_batch_status_text("No images in current folder.".into());
            return;
        }
        let ui = self.ui();
        let out_dir = PathBuf::from(ui.get_batch_output_dir().to_string().trim());
        if out_dir.as_os_str().is_empty() {
            ui.set_batch_status_text("Please choose an output folder.".into());
            return;
        }
        let pattern = ui.get_batch_pattern().to_string();
        let start_index = ui.get_batch_start_index().to_string().trim().parse::<i32>().unwrap_or(1);
        let target_extension = match ui.get_batch_format_index() {
            1 => Some(".png".into()),
            2 => Some(".jpg".into()),
            3 => Some(".webp".into()),
            4 => Some(".bmp".into()),
            5 => Some(".tif".into()),
            _ => None,
        };
        let rw = ui.get_batch_resize_w().to_string().trim().parse::<u32>().ok().filter(|&v| v > 0);
        let rh = ui.get_batch_resize_h().to_string().trim().parse::<u32>().ok().filter(|&v| v > 0);
        let resize_to = match (rw, rh) {
            (Some(w), Some(h)) => Some((w, h)),
            (Some(w), None) => Some((w, w)),
            (None, Some(h)) => Some((h, h)),
            (None, None) => None,
        };
        let keep_aspect_ratio = ui.get_batch_keep_aspect();
        let jpeg_quality = self.store.borrow().current.jpeg_quality.clamp(1, 100) as u8;

        let opts = BatchJobOptions {
            input_files: files,
            output_directory: out_dir,
            name_pattern: pattern,
            start_index,
            step: 1,
            target_extension,
            jpeg_quality,
            resize_to,
            keep_aspect_ratio,
        };

        ui.set_batch_status_text("Running batch...".into());
        let _ = std::thread::Builder::new().name("pviewer-batch".into()).spawn(move || {
            let res = batch::execute_batch(&opts);
            let msg = if res.failed_count == 0 {
                format!("Done: {} file(s) saved.", res.succeeded_count)
            } else {
                format!("Done: {} succeeded, {} failed.", res.succeeded_count, res.failed_count)
            };
            let _ = slint::invoke_from_event_loop(move || {
                with_controller(|c| {
                    c.ui().set_batch_status_text(msg.clone().into());
                    c.ui().set_status_text(msg.into());
                });
            });
        });
    }

    // ------------------------------------------------------------------ ask-to-save guard

    /// Returns `true` if the caller may proceed immediately, or `false` if the unsaved-changes
    /// prompt was opened and will resume `leave` once the user decides.
    pub(super) fn guard_unsaved(&self, leave: PendingLeave) -> bool {
        if !self.processor.borrow().is_modified() || !self.store.borrow().current.ask_to_save_edited {
            return true;
        }
        *self.pending_leave.borrow_mut() = Some(leave);
        self.ui().set_save_prompt_open(true);
        false
    }

    pub(super) fn on_save_prompt_choice(self: &Rc<Self>, choice: &str) {
        match choice {
            "save" => self.save_as_dialog(),
            "discard" => {
                self.processor.borrow_mut().clear();
                self.sync_edit_ui();
                self.finish_pending_leave_if_any();
            }
            _ => {
                *self.pending_leave.borrow_mut() = None;
            }
        }
    }

    pub(super) fn finish_pending_leave_if_any(self: &Rc<Self>) {
        let Some(leave) = self.pending_leave.borrow_mut().take() else { return };
        match leave {
            PendingLeave::Close => {
                if let Err(e) = self.ui().hide() {
                    tracing::error!("The window could not be closed: {e}");
                }
            }
            PendingLeave::LoadPath { path, reset_listing } => {
                self.load_path_unchecked(path, reset_listing, false);
            }
        }
    }
}
