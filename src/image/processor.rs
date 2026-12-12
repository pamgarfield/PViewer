//! Image editing, undo/redo history, resizing, color adjustments, and saving.
//!
//! Mirrors legacy `ImageProcessingService`:
//! - Lossless DCT-domain crop/rotate/flip when backed by a JPEG stream (zero re-encoding).
//! - Pixel-domain operations with SIMD `fast_image_resize` for resize and 20-step undo/redo.
//! - Format-aware saving (lossless JPEG passthrough, PNG, JPEG with quality, WebP lossless,
//!   BMP, TIFF, GIF, ICO, TGA, QOI, PNM).

use std::fs::File;
use std::io::{BufWriter, Cursor};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ::image::{DynamicImage, ImageFormat, RgbaImage};
use fast_image_resize as fir;
use rayon::prelude::*;
use thiserror::Error;

use crate::image::decoder::{self, DecodeError};
use crate::image::isobmff_crop;
use crate::image::jpeg_info::{self, JpegMcuInfo};
use crate::image::lossless_jpeg::{self, LosslessCropResult, LosslessTransform};

const MAX_HISTORY: usize = 20;
/// Maximum RAM kept across the undo + redo stacks (96 MiB); at least one undo step is always retained.
/// Reversible geometric edits (rotate/flip) store 0 pixel bytes, and destructive snapshots are QOI-compressed.
const MAX_HISTORY_BYTES: usize = 96 * 1024 * 1024;
/// Images smaller than this threshold stay uncompressed in undo snapshots to skip QOI overhead.
const QOI_COMPRESS_THRESHOLD_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResampleFilterMode {
    Lanczos,
    Bicubic,
    Bilinear,
    NearestNeighbor,
}

impl ResampleFilterMode {
    pub fn from_index(index: i32) -> Self {
        match index {
            1 => Self::Bicubic,
            2 => Self::Bilinear,
            3 => Self::NearestNeighbor,
            _ => Self::Lanczos,
        }
    }

    fn to_fir(self) -> fir::ResizeAlg {
        match self {
            Self::Lanczos => fir::ResizeAlg::Convolution(fir::FilterType::Lanczos3),
            Self::Bicubic => fir::ResizeAlg::Convolution(fir::FilterType::CatmullRom),
            Self::Bilinear => fir::ResizeAlg::Convolution(fir::FilterType::Bilinear),
            Self::NearestNeighbor => fir::ResizeAlg::Nearest,
        }
    }
}

#[derive(Debug, Error)]
pub enum ProcessError {
    #[error("No image is currently loaded.")]
    NoImage,
    #[error("Decode failed: {0}")]
    Decode(#[from] DecodeError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Encoding failed: {0}")]
    Encode(String),
    #[error("Lossless operation failed: {0}")]
    Lossless(String),
}

#[derive(Clone)]
enum SnapshotPixels {
    Raw(Arc<RgbaImage>),
    Qoi(Vec<u8>),
}

impl SnapshotPixels {
    fn from_rgba(rgba: &Arc<RgbaImage>) -> Self {
        if rgba.as_raw().len() < QOI_COMPRESS_THRESHOLD_BYTES {
            return Self::Raw(rgba.clone());
        }
        let mut buf = Vec::with_capacity(rgba.as_raw().len() / 3);
        if rgba.write_to(&mut Cursor::new(&mut buf), ImageFormat::Qoi).is_ok() && buf.len() < rgba.as_raw().len() {
            Self::Qoi(buf)
        } else {
            Self::Raw(rgba.clone())
        }
    }

    fn to_rgba(&self) -> Option<Arc<RgbaImage>> {
        match self {
            Self::Raw(img) => Some(img.clone()),
            Self::Qoi(bytes) => ::image::load_from_memory_with_format(bytes, ImageFormat::Qoi)
                .ok()
                .map(|d| Arc::new(d.into_rgba8())),
        }
    }

    fn approx_bytes(&self) -> usize {
        match self {
            Self::Raw(img) => img.as_raw().len(),
            Self::Qoi(bytes) => bytes.len(),
        }
    }
}

#[derive(Clone)]
enum HistoryEntry {
    /// Full (QOI-compressed) pixel snapshot for destructive ops (Crop, Resize, Grayscale, Auto-adjust).
    Snapshot {
        pixels: SnapshotPixels,
        jpeg_bytes: Option<Arc<Vec<u8>>>,
        mcu_info: Option<JpegMcuInfo>,
        last_lossless: Option<LosslessCropResult>,
    },
    /// Zero-pixel-byte reversible geometric op (Rotate 90° CW/CCW/180°, Flip H/V).
    Reversible {
        /// Transform to apply to the current image to reconstruct the target state.
        transform: LosslessTransform,
        jpeg_bytes: Option<Arc<Vec<u8>>>,
        mcu_info: Option<JpegMcuInfo>,
        last_lossless: Option<LosslessCropResult>,
    },
}

impl HistoryEntry {
    fn approx_bytes(&self) -> usize {
        match self {
            Self::Snapshot { pixels, jpeg_bytes, last_lossless, .. } => {
                pixels.approx_bytes()
                    + jpeg_bytes.as_ref().map_or(0, |b| b.len())
                    + last_lossless.as_ref().map_or(0, |r| r.jpeg_bytes.len())
            }
            Self::Reversible { jpeg_bytes, last_lossless, .. } => {
                jpeg_bytes.as_ref().map_or(0, |b| b.len())
                    + last_lossless.as_ref().map_or(0, |r| r.jpeg_bytes.len())
            }
        }
    }
}

fn invert_transform(mode: LosslessTransform) -> LosslessTransform {
    match mode {
        LosslessTransform::Rotate90Cw => LosslessTransform::Rotate90Ccw,
        LosslessTransform::Rotate90Ccw => LosslessTransform::Rotate90Cw,
        LosslessTransform::Rotate180 => LosslessTransform::Rotate180,
        LosslessTransform::FlipHorizontal => LosslessTransform::FlipHorizontal,
        LosslessTransform::FlipVertical => LosslessTransform::FlipVertical,
    }
}

fn apply_rgba_transform(img: &RgbaImage, mode: LosslessTransform) -> RgbaImage {
    match mode {
        LosslessTransform::Rotate90Cw => fast_rotate90(img),
        LosslessTransform::Rotate90Ccw => fast_rotate270(img),
        LosslessTransform::Rotate180 => fast_rotate180(img),
        LosslessTransform::FlipHorizontal => fast_flip_horizontal(img),
        LosslessTransform::FlipVertical => fast_flip_vertical(img),
    }
}

/// Cache-tiled (32×32) parallel 90° clockwise rotation (~10–20× faster than `imageops::rotate90`
/// on multi-megapixel photos by avoiding stride cache thrashing).
fn fast_rotate90(img: &RgbaImage) -> RgbaImage {
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w == 0 || h == 0 {
        return img.clone();
    }
    let src = img.as_raw();
    let (nw, nh) = (h, w);
    let mut dst = vec![0u8; nw * nh * 4];
    const TILE: usize = 32;
    let row_bytes = nw * 4;

    dst.par_chunks_mut(row_bytes * TILE).enumerate().for_each(|(strip, dst_strip)| {
        let dy0 = strip * TILE;
        let dy1 = (dy0 + TILE).min(nh);
        for dx0 in (0..nw).step_by(TILE) {
            let dx1 = (dx0 + TILE).min(nw);
            for dy in dy0..dy1 {
                let dst_row = (dy - dy0) * row_bytes;
                for dx in dx0..dx1 {
                    // dst(dx, dy) = src(dy, h - 1 - dx)
                    let sy = h - 1 - dx;
                    let si = (sy * w + dy) * 4;
                    let di = dst_row + dx * 4;
                    dst_strip[di..di + 4].copy_from_slice(&src[si..si + 4]);
                }
            }
        }
    });
    RgbaImage::from_raw(nw as u32, nh as u32, dst).expect("exact rotate90 buffer size")
}

/// Cache-tiled (32×32) parallel 90° counter-clockwise rotation.
fn fast_rotate270(img: &RgbaImage) -> RgbaImage {
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w == 0 || h == 0 {
        return img.clone();
    }
    let src = img.as_raw();
    let (nw, nh) = (h, w);
    let mut dst = vec![0u8; nw * nh * 4];
    const TILE: usize = 32;
    let row_bytes = nw * 4;

    dst.par_chunks_mut(row_bytes * TILE).enumerate().for_each(|(strip, dst_strip)| {
        let dy0 = strip * TILE;
        let dy1 = (dy0 + TILE).min(nh);
        for dx0 in (0..nw).step_by(TILE) {
            let dx1 = (dx0 + TILE).min(nw);
            for dy in dy0..dy1 {
                let dst_row = (dy - dy0) * row_bytes;
                let sx = w - 1 - dy;
                for dx in dx0..dx1 {
                    // dst(dx, dy) = src(w - 1 - dy, dx)
                    let si = (dx * w + sx) * 4;
                    let di = dst_row + dx * 4;
                    dst_strip[di..di + 4].copy_from_slice(&src[si..si + 4]);
                }
            }
        }
    });
    RgbaImage::from_raw(nw as u32, nh as u32, dst).expect("exact rotate270 buffer size")
}

fn fast_rotate180(img: &RgbaImage) -> RgbaImage {
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w == 0 || h == 0 {
        return img.clone();
    }
    let src = img.as_raw();
    let row_bytes = w * 4;
    let mut dst = vec![0u8; row_bytes * h];
    dst.par_chunks_exact_mut(row_bytes).enumerate().for_each(|(dy, dst_row)| {
        let sy = h - 1 - dy;
        let src_row = &src[sy * row_bytes..(sy + 1) * row_bytes];
        for dx in 0..w {
            let sx = (w - 1 - dx) * 4;
            let di = dx * 4;
            dst_row[di..di + 4].copy_from_slice(&src_row[sx..sx + 4]);
        }
    });
    RgbaImage::from_raw(w as u32, h as u32, dst).expect("exact rotate180 buffer size")
}

fn fast_flip_horizontal(img: &RgbaImage) -> RgbaImage {
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w == 0 || h == 0 {
        return img.clone();
    }
    let src = img.as_raw();
    let row_bytes = w * 4;
    let mut dst = vec![0u8; row_bytes * h];
    dst.par_chunks_exact_mut(row_bytes).enumerate().for_each(|(y, dst_row)| {
        let src_row = &src[y * row_bytes..(y + 1) * row_bytes];
        for dx in 0..w {
            let sx = (w - 1 - dx) * 4;
            let di = dx * 4;
            dst_row[di..di + 4].copy_from_slice(&src_row[sx..sx + 4]);
        }
    });
    RgbaImage::from_raw(w as u32, h as u32, dst).expect("exact flip_h buffer size")
}

fn fast_flip_vertical(img: &RgbaImage) -> RgbaImage {
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w == 0 || h == 0 {
        return img.clone();
    }
    let src = img.as_raw();
    let row_bytes = w * 4;
    let mut dst = vec![0u8; row_bytes * h];
    dst.par_chunks_exact_mut(row_bytes).enumerate().for_each(|(y, dst_row)| {
        let sy = h - 1 - y;
        dst_row.copy_from_slice(&src[sy * row_bytes..(sy + 1) * row_bytes]);
    });
    RgbaImage::from_raw(w as u32, h as u32, dst).expect("exact flip_v buffer size")
}

fn expected_transform_dims((w, h): (u32, u32), mode: LosslessTransform) -> (u32, u32) {
    match mode {
        LosslessTransform::Rotate90Cw | LosslessTransform::Rotate90Ccw => (h, w),
        LosslessTransform::Rotate180 | LosslessTransform::FlipHorizontal | LosslessTransform::FlipVertical => (w, h),
    }
}

/// Stateful editor for the currently open image.
pub struct ImageProcessor {
    undo_stack: Vec<HistoryEntry>,
    redo_stack: Vec<HistoryEntry>,
    rgba: Option<Arc<RgbaImage>>,
    jpeg_bytes: Option<Arc<Vec<u8>>>,
    mcu_info: Option<JpegMcuInfo>,
    source_path: Option<PathBuf>,
    last_lossless: Option<LosslessCropResult>,
    is_modified: bool,
}

impl Default for ImageProcessor {
    fn default() -> Self {
        Self::new()
    }
}

impl ImageProcessor {
    pub fn new() -> Self {
        Self {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            rgba: None,
            jpeg_bytes: None,
            mcu_info: None,
            source_path: None,
            last_lossless: None,
            is_modified: false,
        }
    }

    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.rgba = None;
        self.jpeg_bytes = None;
        self.mcu_info = None;
        self.source_path = None;
        self.last_lossless = None;
        self.is_modified = false;
    }

    /// Loads an already-decoded full-resolution RGBA image (and optionally attaches the source
    /// path so lossless JPEG operations can read the original JPEG bitstream on demand).
    pub fn load_rgba(&mut self, rgba: RgbaImage, source_path: Option<PathBuf>) {
        self.load_rgba_arc(Arc::new(rgba), source_path);
    }

    /// Zero-copy counterpart of [`Self::load_rgba`] when the caller already holds an `Arc<RgbaImage>`.
    pub fn load_rgba_arc(&mut self, rgba: Arc<RgbaImage>, source_path: Option<PathBuf>) {
        self.clear();
        self.mcu_info = source_path.as_deref().and_then(jpeg_info::inspect_file);
        self.source_path = source_path;
        self.rgba = Some(rgba);
    }

    /// Total approximate memory held across the undo and redo stacks.
    pub fn history_bytes(&self) -> usize {
        self.undo_stack.iter().map(HistoryEntry::approx_bytes).sum::<usize>()
            + self.redo_stack.iter().map(HistoryEntry::approx_bytes).sum::<usize>()
    }

    /// Loads a file at full resolution from disk.
    pub fn load_path(&mut self, path: &Path) -> Result<Arc<RgbaImage>, ProcessError> {
        let opts = decoder::DecodeOptions { max_frames: 1, ..Default::default() };
        let decoded = decoder::decode_file(path, &opts)?;
        let rgba = decoded.frames.into_iter().next().ok_or(ProcessError::NoImage)?.image;
        self.clear();
        self.mcu_info = jpeg_info::inspect_file(path);
        self.source_path = Some(path.to_path_buf());
        self.rgba = Some(rgba.clone());
        Ok(rgba)
    }

    pub fn is_loaded(&self) -> bool {
        self.rgba.is_some()
    }

    pub fn is_modified(&self) -> bool {
        self.is_modified
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn current_rgba(&self) -> Option<Arc<RgbaImage>> {
        self.rgba.clone()
    }

    pub fn current_dimensions(&self) -> Option<(u32, u32)> {
        self.rgba.as_ref().map(|r| r.dimensions())
    }

    pub fn mcu_info(&self) -> Option<&JpegMcuInfo> {
        self.mcu_info.as_ref()
    }

    pub fn last_lossless_result(&self) -> Option<&LosslessCropResult> {
        self.last_lossless.as_ref()
    }

    pub fn is_lossless_jpeg_capable(&self) -> bool {
        self.jpeg_bytes.is_some() || (!self.is_modified && self.mcu_info.is_some() && self.source_path.is_some())
    }

    pub fn has_lossless_jpeg_bytes(&self) -> bool {
        self.jpeg_bytes.is_some()
    }

    fn ensure_lossless_jpeg_loaded(&mut self) -> bool {
        if self.jpeg_bytes.is_some() {
            return true;
        }
        if self.is_modified {
            return false;
        }
        let Some(path) = self.source_path.as_deref() else { return false };
        if !jpeg_info::is_jpeg_extension(path) {
            return false;
        }
        if let Ok(bytes) = std::fs::read(path)
            && let Some(info) = jpeg_info::inspect_header(&bytes) {
                self.jpeg_bytes = Some(Arc::new(bytes));
                self.mcu_info = Some(info);
                return true;
            }
        false
    }

    fn capture_snapshot(&self) -> Option<HistoryEntry> {
        Some(HistoryEntry::Snapshot {
            pixels: SnapshotPixels::from_rgba(self.rgba.as_ref()?),
            jpeg_bytes: self.jpeg_bytes.clone(),
            mcu_info: self.mcu_info.clone(),
            last_lossless: self.last_lossless.clone(),
        })
    }

    fn capture_reversible(&self, transform: LosslessTransform) -> HistoryEntry {
        HistoryEntry::Reversible {
            transform,
            jpeg_bytes: self.jpeg_bytes.clone(),
            mcu_info: self.mcu_info.clone(),
            last_lossless: self.last_lossless.clone(),
        }
    }

    fn trim_history(&mut self) {
        while self.undo_stack.len() > MAX_HISTORY {
            self.undo_stack.remove(0);
        }
        while self.redo_stack.len() > MAX_HISTORY {
            self.redo_stack.remove(0);
        }
        let mut total_bytes = self.history_bytes();
        // Drop oldest redo entries first when over budget, then oldest undo entries (keeping >= 1 undo).
        while !self.redo_stack.is_empty() && total_bytes > MAX_HISTORY_BYTES {
            let removed = self.redo_stack.remove(0);
            total_bytes = total_bytes.saturating_sub(removed.approx_bytes());
        }
        while self.undo_stack.len() > 1 && total_bytes > MAX_HISTORY_BYTES {
            let removed = self.undo_stack.remove(0);
            total_bytes = total_bytes.saturating_sub(removed.approx_bytes());
        }
    }

    fn push_undo_entry(&mut self, entry: HistoryEntry) {
        self.undo_stack.push(entry);
        self.redo_stack.clear();
        self.trim_history();
    }

    fn push_undo(&mut self) {
        let Some(entry) = self.capture_snapshot() else { return };
        self.push_undo_entry(entry);
    }

    fn apply_pixel_op(&mut self, op: impl FnOnce(&RgbaImage) -> RgbaImage) -> Result<Arc<RgbaImage>, ProcessError> {
        let cur = self.rgba.clone().ok_or(ProcessError::NoImage)?;
        self.push_undo();
        let next = Arc::new(op(&cur));
        self.rgba = Some(next.clone());
        self.jpeg_bytes = None;
        self.mcu_info = None;
        self.last_lossless = None;
        self.is_modified = true;
        Ok(next)
    }

    fn apply_lossless_or_pixel(
        &mut self,
        mode: LosslessTransform,
        fallback: impl FnOnce(&RgbaImage) -> RgbaImage,
    ) -> Result<Arc<RgbaImage>, ProcessError> {
        let cur = self.rgba.clone().ok_or(ProcessError::NoImage)?;
        if self.ensure_lossless_jpeg_loaded()
            && let Some(ref jb) = self.jpeg_bytes
                && let Ok(res) = lossless_jpeg::transform_lossless(jb, mode)
                    && let Ok(decoded) = ::image::load_from_memory(&res.jpeg_bytes) {
                        let next_rgba = Arc::new(decoded.to_rgba8());
                        // If JPEG lossless transform did not trim edge MCU blocks, undo is strictly reversible.
                        if next_rgba.dimensions() == expected_transform_dims(cur.dimensions(), mode) {
                            let rev = self.capture_reversible(invert_transform(mode));
                            self.push_undo_entry(rev);
                        } else {
                            self.push_undo();
                        }
                        let next_info = jpeg_info::inspect_header(&res.jpeg_bytes);
                        self.jpeg_bytes = Some(Arc::new(res.jpeg_bytes.clone()));
                        self.mcu_info = next_info;
                        self.last_lossless = Some(res);
                        self.rgba = Some(next_rgba.clone());
                        self.is_modified = true;
                        return Ok(next_rgba);
                    }
        // Pure pixel-domain rotate/flip is 100% lossless & reversible: 0 pixel bytes in undo history!
        let rev = self.capture_reversible(invert_transform(mode));
        self.push_undo_entry(rev);
        let next = Arc::new(fallback(&cur));
        self.rgba = Some(next.clone());
        self.jpeg_bytes = None;
        self.mcu_info = None;
        self.last_lossless = None;
        self.is_modified = true;
        Ok(next)
    }

    pub fn rotate_left(&mut self) -> Result<Arc<RgbaImage>, ProcessError> {
        self.apply_lossless_or_pixel(LosslessTransform::Rotate90Ccw, fast_rotate270)
    }

    pub fn rotate_right(&mut self) -> Result<Arc<RgbaImage>, ProcessError> {
        self.apply_lossless_or_pixel(LosslessTransform::Rotate90Cw, fast_rotate90)
    }

    pub fn flip_horizontal(&mut self) -> Result<Arc<RgbaImage>, ProcessError> {
        self.apply_lossless_or_pixel(LosslessTransform::FlipHorizontal, fast_flip_horizontal)
    }

    pub fn flip_vertical(&mut self) -> Result<Arc<RgbaImage>, ProcessError> {
        self.apply_lossless_or_pixel(LosslessTransform::FlipVertical, fast_flip_vertical)
    }

    pub fn convert_to_grayscale(&mut self) -> Result<Arc<RgbaImage>, ProcessError> {
        self.apply_pixel_op(grayscale_rgba)
    }

    pub fn auto_adjust(&mut self) -> Result<Arc<RgbaImage>, ProcessError> {
        self.apply_pixel_op(auto_adjust_rgba)
    }

    pub fn crop(&mut self, x: u32, y: u32, width: u32, height: u32, snap_to_mcu: bool) -> Result<Arc<RgbaImage>, ProcessError> {
        if self.ensure_lossless_jpeg_loaded()
            && let Some(ref jb) = self.jpeg_bytes
                && let Ok(res) = lossless_jpeg::crop_lossless(jb, x, y, width, height, snap_to_mcu)
                    && let Ok(decoded) = ::image::load_from_memory(&res.jpeg_bytes) {
                        self.push_undo();
                        let next_rgba = Arc::new(decoded.to_rgba8());
                        let next_info = jpeg_info::inspect_header(&res.jpeg_bytes);
                        self.jpeg_bytes = Some(Arc::new(res.jpeg_bytes.clone()));
                        self.mcu_info = next_info;
                        self.last_lossless = Some(res);
                        self.rgba = Some(next_rgba.clone());
                        self.is_modified = true;
                        return Ok(next_rgba);
                    }
        self.apply_pixel_op(|img| crop_rgba(img, x, y, width, height))
    }

    pub fn resize(
        &mut self,
        width: u32,
        height: u32,
        keep_aspect_ratio: bool,
        filter: ResampleFilterMode,
    ) -> Result<Arc<RgbaImage>, ProcessError> {
        self.apply_pixel_op(|img| resize_rgba(img, width, height, keep_aspect_ratio, filter))
    }

    fn apply_history_step(&mut self, entry: HistoryEntry) -> Option<(HistoryEntry, Arc<RgbaImage>)> {
        let cur = self.rgba.as_ref()?;
        match entry {
            HistoryEntry::Snapshot { pixels, jpeg_bytes, mcu_info, last_lossless } => {
                let restored = pixels.to_rgba()?;
                let opposite = self.capture_snapshot()?;
                self.rgba = Some(restored.clone());
                self.jpeg_bytes = jpeg_bytes;
                self.mcu_info = mcu_info;
                self.last_lossless = last_lossless;
                Some((opposite, restored))
            }
            HistoryEntry::Reversible { transform, jpeg_bytes, mcu_info, last_lossless } => {
                let opposite = self.capture_reversible(invert_transform(transform));
                let restored = Arc::new(apply_rgba_transform(cur, transform));
                self.rgba = Some(restored.clone());
                self.jpeg_bytes = jpeg_bytes;
                self.mcu_info = mcu_info;
                self.last_lossless = last_lossless;
                Some((opposite, restored))
            }
        }
    }

    pub fn undo(&mut self) -> Option<Arc<RgbaImage>> {
        let prev = self.undo_stack.pop()?;
        let (redo_entry, restored) = self.apply_history_step(prev)?;
        self.redo_stack.push(redo_entry);
        self.trim_history();
        self.is_modified = !self.undo_stack.is_empty();
        Some(restored)
    }

    pub fn redo(&mut self) -> Option<Arc<RgbaImage>> {
        let next = self.redo_stack.pop()?;
        let (undo_entry, restored) = self.apply_history_step(next)?;
        self.undo_stack.push(undo_entry);
        self.trim_history();
        self.is_modified = true;
        Some(restored)
    }

    /// Saves the current image to `output_path`.
    /// When the output is JPEG and lossless JPEG bytes are available, writes them directly
    /// with zero re-encoding.
    pub fn save_to_file(&mut self, output_path: &Path, jpeg_quality: u8) -> Result<(), ProcessError> {
        if self.rgba.is_none() {
            return Err(ProcessError::NoImage);
        }
        if let Some(parent) = output_path.parent()
            && !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }

        if jpeg_info::is_jpeg_extension(output_path) && self.ensure_lossless_jpeg_loaded()
            && let Some(ref jb) = self.jpeg_bytes {
                std::fs::write(output_path, jb.as_slice())?;
                self.is_modified = false;
                return Ok(());
            }

        let rgba = self.rgba.as_ref().ok_or(ProcessError::NoImage)?;
        encode_rgba_to_file(rgba, output_path, jpeg_quality)?;
        self.is_modified = false;
        Ok(())
    }

    /// Saves a lossless copy (either JPEG DCT-cropped/transformed or ISOBMFF `clap` cropped).
    pub fn save_lossless_copy(
        &mut self,
        output_path: &Path,
        crop_rect: Option<(u32, u32, u32, u32)>,
        snap_to_mcu: bool,
    ) -> Result<String, ProcessError> {
        if let Some(parent) = output_path.parent()
            && !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }

        // 1. Lossless JPEG path
        if self.ensure_lossless_jpeg_loaded()
            && let Some(ref jb) = self.jpeg_bytes {
                if let Some((x, y, w, h)) = crop_rect {
                    let res = lossless_jpeg::crop_lossless(jb, x, y, w, h, snap_to_mcu)
                        .map_err(|e| ProcessError::Lossless(e.0))?;
                    std::fs::write(output_path, &res.jpeg_bytes)?;
                    return Ok(format!(
                        "Saved lossless JPEG ({}×{}, MCU {}×{})",
                        res.actual_width, res.actual_height, res.mcu_width, res.mcu_height
                    ));
                }
                std::fs::write(output_path, jb.as_slice())?;
                return Ok("Saved lossless JPEG copy".into());
            }

        // 2. ISOBMFF (HEIC/AVIF) lossless `clap` crop path
        if let (Some(src_path), Some((x, y, w, h)), Some((orig_w, orig_h))) =
            (self.source_path.as_deref(), crop_rect, self.current_dimensions())
            && isobmff_crop::is_isobmff_extension(src_path) && !self.is_modified
                && let Ok(src_bytes) = std::fs::read(src_path)
                    && let Some(res) = isobmff_crop::try_crop_isobmff(&src_bytes, x, y, w, h, orig_w, orig_h) {
                        std::fs::write(output_path, &res.file_bytes)?;
                        return Ok(format!(
                            "Saved lossless {} ({}×{}, clap)",
                            res.format_name, res.clean_width, res.clean_height
                        ));
                    }

        Err(ProcessError::Lossless(
            "Current image does not support lossless bitstream save (use Save as instead).".into(),
        ))
    }
}

// ---------------------------------------------------------------------------
// Pixel-domain helpers (used by ImageProcessor, BatchOperationService, /convert)
// ---------------------------------------------------------------------------

pub fn crop_rgba(img: &RgbaImage, x: u32, y: u32, width: u32, height: u32) -> RgbaImage {
    let (iw, ih) = img.dimensions();
    if iw == 0 || ih == 0 {
        return img.clone();
    }
    let cx = x.min(iw - 1);
    let cy = y.min(ih - 1);
    let cw = width.clamp(1, iw - cx);
    let ch = height.clamp(1, ih - cy);
    ::image::imageops::crop_imm(img, cx, cy, cw, ch).to_image()
}

pub fn resize_rgba(
    img: &RgbaImage,
    target_w: u32,
    target_h: u32,
    keep_aspect_ratio: bool,
    filter: ResampleFilterMode,
) -> RgbaImage {
    let (sw, sh) = img.dimensions();
    if sw == 0 || sh == 0 {
        return img.clone();
    }
    let tw = target_w.max(1);
    let th = target_h.max(1);
    let (dw, dh) = if keep_aspect_ratio {
        let scale = (tw as f64 / sw as f64).min(th as f64 / sh as f64);
        (((sw as f64 * scale).round() as u32).max(1), ((sh as f64 * scale).round() as u32).max(1))
    } else {
        (tw, th)
    };
    if (dw, dh) == (sw, sh) {
        return img.clone();
    }

    let Ok(src) = fir::images::ImageRef::new(sw, sh, img.as_raw(), fir::PixelType::U8x4) else {
        return img.clone();
    };
    let mut dst = fir::images::Image::new(dw, dh, fir::PixelType::U8x4);
    let mut resizer = fir::Resizer::new();
    let opts = fir::ResizeOptions::new().resize_alg(filter.to_fir());
    if resizer.resize(&src, &mut dst, Some(&opts)).is_ok()
        && let Some(out) = RgbaImage::from_raw(dw, dh, dst.into_vec()) {
            return out;
        }
    ::image::imageops::resize(img, dw, dh, ::image::imageops::FilterType::Lanczos3)
}

pub fn grayscale_rgba(img: &RgbaImage) -> RgbaImage {
    let mut out = img.clone();
    for p in out.pixels_mut() {
        // Rec. 709 luma
        let y = (0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32).round().clamp(0.0, 255.0) as u8;
        p[0] = y;
        p[1] = y;
        p[2] = y;
    }
    out
}

/// Auto-level (min/max contrast stretch per channel) + Auto-gamma (bring mean towards 0.5).
pub fn auto_adjust_rgba(img: &RgbaImage) -> RgbaImage {
    let mut min_c = [255u8; 3];
    let mut max_c = [0u8; 3];
    for p in img.pixels() {
        for c in 0..3 {
            if p[c] < min_c[c] { min_c[c] = p[c]; }
            if p[c] > max_c[c] { max_c[c] = p[c]; }
        }
    }

    let mut out = img.clone();
    let mut sum = [0f64; 3];
    let count = (img.width() as u64 * img.height() as u64).max(1) as f64;

    // 1. Auto-level
    for p in out.pixels_mut() {
        for c in 0..3 {
            let range = max_c[c].saturating_sub(min_c[c]);
            let v = if range > 0 {
                ((p[c] - min_c[c]) as f64 / range as f64 * 255.0).round().clamp(0.0, 255.0) as u8
            } else {
                p[c]
            };
            p[c] = v;
            sum[c] += v as f64 / 255.0;
        }
    }

    // 2. Auto-gamma (matches ImageMagick AutoGamma: gamma = ln(mean) / ln(0.5))
    let mut luts = [[0u8; 256]; 3];
    for c in 0..3 {
        let mean = (sum[c] / count).clamp(0.01, 0.99);
        let gamma = (mean.ln() / 0.5f64.ln()).clamp(0.25, 4.0);
        for (i, slot) in luts[c].iter_mut().enumerate() {
            let norm = i as f64 / 255.0;
            *slot = (norm.powf(1.0 / gamma) * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    for p in out.pixels_mut() {
        p[0] = luts[0][p[0] as usize];
        p[1] = luts[1][p[1] as usize];
        p[2] = luts[2][p[2] as usize];
    }
    out
}

/// Encodes an RGBA image to `output_path`, choosing the format from the file extension.
pub fn encode_rgba_to_file(rgba: &RgbaImage, output_path: &Path, jpeg_quality: u8) -> Result<(), ProcessError> {
    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    let ext = output_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|| "png".into());

    let file = File::create(output_path)?;
    let mut writer = BufWriter::new(file);

    match ext.as_str() {
        "jpg" | "jpeg" | "jpe" | "jfif" => {
            let rgb = DynamicImage::ImageRgba8(rgba.clone()).to_rgb8();
            let mut enc = ::image::codecs::jpeg::JpegEncoder::new_with_quality(&mut writer, jpeg_quality.clamp(1, 100));
            enc.encode_image(&rgb).map_err(|e| ProcessError::Encode(e.to_string()))?;
        }
        "png" => {
            rgba.write_to(&mut writer, ImageFormat::Png).map_err(|e| ProcessError::Encode(e.to_string()))?;
        }
        "webp" => {
            rgba.write_to(&mut writer, ImageFormat::WebP).map_err(|e| ProcessError::Encode(e.to_string()))?;
        }
        "bmp" | "dib" => {
            rgba.write_to(&mut writer, ImageFormat::Bmp).map_err(|e| ProcessError::Encode(e.to_string()))?;
        }
        "tif" | "tiff" => {
            rgba.write_to(&mut writer, ImageFormat::Tiff).map_err(|e| ProcessError::Encode(e.to_string()))?;
        }
        "gif" => {
            rgba.write_to(&mut writer, ImageFormat::Gif).map_err(|e| ProcessError::Encode(e.to_string()))?;
        }
        "ico" => {
            let icon = if rgba.width() > 256 || rgba.height() > 256 {
                resize_rgba(rgba, 256, 256, true, ResampleFilterMode::Lanczos)
            } else {
                rgba.clone()
            };
            icon.write_to(&mut writer, ImageFormat::Ico).map_err(|e| ProcessError::Encode(e.to_string()))?;
        }
        "tga" => {
            rgba.write_to(&mut writer, ImageFormat::Tga).map_err(|e| ProcessError::Encode(e.to_string()))?;
        }
        "qoi" => {
            rgba.write_to(&mut writer, ImageFormat::Qoi).map_err(|e| ProcessError::Encode(e.to_string()))?;
        }
        "pbm" | "pgm" | "ppm" => {
            let rgb = DynamicImage::ImageRgba8(rgba.clone()).to_rgb8();
            rgb.write_to(&mut writer, ImageFormat::Pnm).map_err(|e| ProcessError::Encode(e.to_string()))?;
        }
        _ => {
            rgba.write_to(&mut writer, ImageFormat::Png).map_err(|e| ProcessError::Encode(e.to_string()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_rgba(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_fn(w, h, |x, y| ::image::Rgba([(x * 4) as u8, (y * 6) as u8, 128, 255]))
    }

    #[test]
    fn rotate_flip_crop_resize_grayscale_auto_adjust_and_undo_redo() {
        let mut proc = ImageProcessor::new();
        proc.load_rgba(sample_rgba(40, 20), None);
        assert!(!proc.can_undo());
        assert!(!proc.is_modified());

        let r = proc.rotate_right().unwrap();
        assert_eq!(r.dimensions(), (20, 40));
        assert!(proc.can_undo());
        assert!(proc.is_modified());

        let r = proc.rotate_left().unwrap();
        assert_eq!(r.dimensions(), (40, 20));

        let _ = proc.flip_horizontal().unwrap();
        let _ = proc.flip_vertical().unwrap();
        let c = proc.crop(5, 5, 20, 10, false).unwrap();
        assert_eq!(c.dimensions(), (20, 10));

        let rs = proc.resize(10, 10, true, ResampleFilterMode::Lanczos).unwrap();
        assert_eq!(rs.dimensions(), (10, 5));

        let g = proc.convert_to_grayscale().unwrap();
        assert_eq!(g.get_pixel(0, 0)[0], g.get_pixel(0, 0)[1]);
        assert_eq!(g.get_pixel(0, 0)[1], g.get_pixel(0, 0)[2]);

        let _ = proc.auto_adjust().unwrap();

        let u = proc.undo().unwrap();
        assert_eq!(u.dimensions(), (10, 5));
        assert!(proc.can_redo());
        let rd = proc.redo().unwrap();
        assert_eq!(rd.dimensions(), (10, 5));
    }

    #[test]
    fn reversible_rotate_and_flip_use_zero_undo_bytes_and_round_trip() {
        let mut proc = ImageProcessor::new();
        let orig = sample_rgba(512, 384); // 768 KiB raw RGBA
        proc.load_rgba(orig.clone(), None);

        for _ in 0..5 {
            proc.rotate_right().unwrap();
        }
        proc.flip_horizontal().unwrap();
        proc.flip_vertical().unwrap();
        proc.rotate_left().unwrap();

        assert_eq!(proc.history_bytes(), 0, "reversible ops must store 0 pixel bytes");
        assert!(proc.can_undo());

        // Undo all 8 steps back to exact original pixels.
        for _ in 0..8 {
            proc.undo().unwrap();
        }
        assert!(!proc.can_undo());
        assert!(!proc.is_modified());
        assert_eq!(proc.history_bytes(), 0, "redo stack of reversible ops also stores 0 bytes");
        assert_eq!(proc.current_rgba().unwrap().as_raw(), orig.as_raw());

        // Redo all 8 steps and verify round-trip.
        for _ in 0..8 {
            proc.redo().unwrap();
        }
        assert!(proc.is_modified());
        assert_eq!(proc.history_bytes(), 0);
    }

    #[test]
    fn destructive_undo_compresses_large_snapshots_with_qoi() {
        let mut proc = ImageProcessor::new();
        // 512×512 smooth gradient = 1 MiB raw RGBA, compresses heavily with QOI.
        let orig = sample_rgba(512, 512);
        let raw_bytes = orig.as_raw().len();
        proc.load_rgba(orig.clone(), None);

        proc.convert_to_grayscale().unwrap();
        assert!(
            proc.history_bytes() < raw_bytes * 6 / 10,
            "expected QOI compression: {} vs raw {}",
            proc.history_bytes(),
            raw_bytes
        );

        let restored = proc.undo().unwrap();
        assert_eq!(restored.as_raw(), orig.as_raw(), "QOI undo must be bit-exact");
    }

    #[test]
    fn fast_parallel_transforms_match_imageops_exactly() {
        // Odd non-tile-multiple dimensions to catch boundary off-by-one bugs.
        let src = sample_rgba(73, 51);
        assert_eq!(fast_rotate90(&src).as_raw(), ::image::imageops::rotate90(&src).as_raw());
        assert_eq!(fast_rotate270(&src).as_raw(), ::image::imageops::rotate270(&src).as_raw());
        assert_eq!(fast_rotate180(&src).as_raw(), ::image::imageops::rotate180(&src).as_raw());
        assert_eq!(fast_flip_horizontal(&src).as_raw(), ::image::imageops::flip_horizontal(&src).as_raw());
        assert_eq!(fast_flip_vertical(&src).as_raw(), ::image::imageops::flip_vertical(&src).as_raw());
    }

    #[test]
    fn save_to_multiple_formats() {
        let dir = tempfile::tempdir().unwrap();
        let mut proc = ImageProcessor::new();
        proc.load_rgba(sample_rgba(32, 24), None);

        for ext in ["png", "jpg", "webp", "bmp", "tif", "gif", "ico", "qoi"] {
            let p = dir.path().join(format!("out.{ext}"));
            proc.save_to_file(&p, 85).unwrap();
            let decoded = ::image::open(&p).unwrap();
            assert_eq!((decoded.width(), decoded.height()), (32, 24));
        }
    }
}
