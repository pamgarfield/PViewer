//! Per-format decoder implementations.
//!
//! Every codec turns the file bytes into [`Decoded`]: display frames that are already
//! oriented and scaled for the request, plus the full-resolution facts the status bar and the
//! info pane show. [`crate::image::decoder`] picks the codec and adds the file-level fields.

pub(crate) mod common;
pub(crate) mod extra;
pub(crate) mod heif;
pub(crate) mod jp2;
pub(crate) mod jxl;
pub(crate) mod psd;
pub(crate) mod raw;
pub(crate) mod svg;

use ::image::{DynamicImage, RgbImage, RgbaImage, imageops};

use super::decoder::{CancelToken, DecodeError, MAX_DECODE_BYTES, MAX_TEXTURE_EDGE};

/// Frames of multi-frame images above this many pixels are scaled to fit [`MULTI_FRAME_EDGE`],
/// as the legacy decoder did to bound memory.
pub(crate) const MULTI_FRAME_PIXEL_LIMIT: u64 = 16_000_000;
pub(crate) const MULTI_FRAME_EDGE: u32 = 4096;

/// What a codec hands back.
pub(crate) struct Decoded {
    /// `(image, delay in ms)`, oriented and scaled for display.
    pub frames: Vec<(RgbaImage, u32)>,
    /// Full-resolution size with orientation applied.
    pub width: u32,
    pub height: u32,
    pub bit_depth: u32,
    pub dpi: (f64, f64),
    pub animated: bool,
}

impl Decoded {
    pub fn single(image: RgbaImage, width: u32, height: u32, bit_depth: u32, dpi: (f64, f64)) -> Self {
        Decoded { frames: vec![(image, 0)], width, height, bit_depth, dpi, animated: false }
    }
}

/// Request parameters shared by all codecs.
pub(crate) struct Ctx<'a> {
    pub max_size: Option<(u32, u32)>,
    pub max_frames: usize,
    pub cancel: &'a CancelToken,
}

impl Ctx<'_> {
    pub fn check_cancel(&self) -> Result<(), DecodeError> {
        if self.cancel.is_cancelled() { Err(DecodeError::Cancelled) } else { Ok(()) }
    }

    /// Display size for an image of `w`×`h` (already oriented): fits the requested box and the
    /// texture limit, and the 4096 cap for big frames of multi-frame images. Never enlarges.
    pub fn target_size(&self, w: u32, h: u32, multi_frame: bool) -> (u32, u32) {
        let mut size = fit_within(w, h, MAX_TEXTURE_EDGE, MAX_TEXTURE_EDGE);
        if multi_frame && u64::from(w) * u64::from(h) > MULTI_FRAME_PIXEL_LIMIT {
            size = fit_within(size.0, size.1, MULTI_FRAME_EDGE, MULTI_FRAME_EDGE);
        }
        if let Some((mw, mh)) = self.max_size {
            size = fit_within(size.0, size.1, mw.max(1), mh.max(1));
        }
        size
    }
}

/// Largest size with the same aspect ratio that fits in `max_w`×`max_h` (never larger than the input).
pub(crate) fn fit_within(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if w == 0 || h == 0 || (w <= max_w && h <= max_h) {
        return (w, h);
    }
    let scale = (f64::from(max_w) / f64::from(w)).min(f64::from(max_h) / f64::from(h));
    let nw = ((f64::from(w) * scale).round() as u32).clamp(1, max_w);
    let nh = ((f64::from(h) * scale).round() as u32).clamp(1, max_h);
    (nw, nh)
}

/// Refuses images whose RGBA buffer would exceed [`MAX_DECODE_BYTES`] before anything is allocated.
pub(crate) fn check_dimensions(w: u32, h: u32) -> Result<(), DecodeError> {
    if w == 0 || h == 0 {
        return Err(DecodeError::Corrupt("The image has no pixels.".into()));
    }
    if u64::from(w) * u64::from(h) * 4 > MAX_DECODE_BYTES {
        return Err(DecodeError::TooLarge { width: w, height: h });
    }
    Ok(())
}

/// EXIF orientation 5–8 swaps width and height.
pub(crate) fn oriented_dims(w: u32, h: u32, orientation: u8) -> (u32, u32) {
    if (5..=8).contains(&orientation) { (h, w) } else { (w, h) }
}

/// Scales a decoded (not yet oriented) image for display, then applies the EXIF orientation.
pub(crate) fn finish_frame(ctx: &Ctx, img: RgbaImage, orientation: u8, multi_frame: bool) -> RgbaImage {
    let (ow, oh) = oriented_dims(img.width(), img.height(), orientation);
    let (tw, th) = ctx.target_size(ow, oh, multi_frame);
    let (sw, sh) = oriented_dims(tw, th, orientation); // back to stored orientation
    let scaled = resize_rgba(img, sw, sh);
    apply_orientation(scaled, orientation)
}

/// High-quality resize (Catmull-Rom, alpha-aware). Returns the input untouched when the size matches.
pub(crate) fn resize_rgba(img: RgbaImage, w: u32, h: u32) -> RgbaImage {
    if (img.width(), img.height()) == (w, h) || w == 0 || h == 0 {
        return img;
    }
    use fast_image_resize as fr;
    let Ok(src) = fr::images::ImageRef::new(img.width(), img.height(), img.as_raw(), fr::PixelType::U8x4) else {
        return imageops::resize(&img, w, h, imageops::FilterType::Triangle);
    };
    let mut dst = fr::images::Image::new(w, h, fr::PixelType::U8x4);
    let options = fr::ResizeOptions::new().resize_alg(fr::ResizeAlg::Convolution(fr::FilterType::CatmullRom));
    match fr::Resizer::new().resize(&src, &mut dst, &options) {
        Ok(()) => RgbaImage::from_raw(w, h, dst.into_vec()).unwrap_or_else(|| imageops::resize(&img, w, h, imageops::FilterType::Triangle)),
        Err(_) => imageops::resize(&img, w, h, imageops::FilterType::Triangle),
    }
}

/// [`resize_rgba`] for an image without alpha.
pub(crate) fn resize_rgb(img: RgbImage, w: u32, h: u32) -> RgbImage {
    if (img.width(), img.height()) == (w, h) || w == 0 || h == 0 {
        return img;
    }
    use fast_image_resize as fr;
    let Ok(src) = fr::images::ImageRef::new(img.width(), img.height(), img.as_raw(), fr::PixelType::U8x3) else {
        return imageops::resize(&img, w, h, imageops::FilterType::Triangle);
    };
    let mut dst = fr::images::Image::new(w, h, fr::PixelType::U8x3);
    let options = fr::ResizeOptions::new().resize_alg(fr::ResizeAlg::Convolution(fr::FilterType::CatmullRom));
    match fr::Resizer::new().resize(&src, &mut dst, &options) {
        Ok(()) => RgbImage::from_raw(w, h, dst.into_vec()).unwrap_or_else(|| imageops::resize(&img, w, h, imageops::FilterType::Triangle)),
        Err(_) => imageops::resize(&img, w, h, imageops::FilterType::Triangle),
    }
}

/// Applies an EXIF orientation value (1–8); other values leave the image as is.
pub(crate) fn apply_orientation(img: RgbaImage, orientation: u8) -> RgbaImage {
    match orientation {
        2 => imageops::flip_horizontal(&img),
        3 => imageops::rotate180(&img),
        4 => imageops::flip_vertical(&img),
        5 => imageops::flip_horizontal(&imageops::rotate90(&img)),
        6 => imageops::rotate90(&img),
        7 => imageops::flip_horizontal(&imageops::rotate270(&img)),
        8 => imageops::rotate270(&img),
        _ => img,
    }
}

/// `image::metadata::Orientation` → EXIF value.
pub(crate) fn exif_value(o: ::image::metadata::Orientation) -> u8 {
    use ::image::metadata::Orientation::*;
    match o {
        NoTransforms => 1,
        FlipHorizontal => 2,
        Rotate180 => 3,
        FlipVertical => 4,
        Rotate90FlipH => 5,
        Rotate90 => 6,
        Rotate270FlipH => 7,
        Rotate270 => 8,
    }
}

/// RGBA8 for display. Float images (EXR, HDR) are linear light: they get the sRGB curve and
/// are clipped, other types convert directly.
pub(crate) fn to_display_rgba(img: DynamicImage) -> RgbaImage {
    match img {
        DynamicImage::ImageRgba8(rgba) => rgba,
        DynamicImage::ImageRgb32F(rgb) => {
            let (w, h) = rgb.dimensions();
            let mut out = RgbaImage::new(w, h);
            for (dst, src) in out.pixels_mut().zip(rgb.pixels()) {
                *dst = ::image::Rgba([linear_to_srgb8(src[0]), linear_to_srgb8(src[1]), linear_to_srgb8(src[2]), 255]);
            }
            out
        }
        DynamicImage::ImageRgba32F(rgba) => {
            let (w, h) = rgba.dimensions();
            let mut out = RgbaImage::new(w, h);
            for (dst, src) in out.pixels_mut().zip(rgba.pixels()) {
                let a = (src[3].clamp(0.0, 1.0) * 255.0).round() as u8;
                *dst = ::image::Rgba([linear_to_srgb8(src[0]), linear_to_srgb8(src[1]), linear_to_srgb8(src[2]), a]);
            }
            out
        }
        other => other.to_rgba8(),
    }
}

fn linear_to_srgb8(v: f32) -> u8 {
    let v = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
    let s = if v <= 0.003_130_8 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0).round() as u8
}

/// Bits per pixel the legacy info pane showed: 4 channels × bits per channel.
pub(crate) fn bit_depth_for(color: ::image::ColorType) -> u32 {
    match color.bytes_per_pixel() / color.channel_count().max(1) {
        1 => 32,
        _ => 64,
    }
}

pub(crate) fn corrupt(e: impl std::fmt::Display) -> DecodeError {
    DecodeError::Corrupt(e.to_string())
}

/// Maps `image` crate errors: limit errors become `TooLarge`, unsupported features stay
/// `Unsupported`, everything else is corrupt data.
pub(crate) fn from_image_error(e: ::image::ImageError, w: u32, h: u32) -> DecodeError {
    match e {
        ::image::ImageError::Limits(_) => DecodeError::TooLarge { width: w, height: h },
        ::image::ImageError::Unsupported(u) => DecodeError::Unsupported(u.to_string()),
        ::image::ImageError::IoError(io) if io.kind() == std::io::ErrorKind::UnexpectedEof => {
            DecodeError::Corrupt("The file is truncated.".into())
        }
        other => DecodeError::Corrupt(other.to_string()),
    }
}

/// Limits passed to `image` decoders so a lying header cannot trigger a huge allocation.
pub(crate) fn image_limits() -> ::image::Limits {
    let mut limits = ::image::Limits::default();
    limits.max_alloc = Some(MAX_DECODE_BYTES + (64 << 20));
    limits.max_image_width = Some(1 << 20);
    limits.max_image_height = Some(1 << 20);
    limits
}

/// Rounds a DPI value the way WIC reported it (integers stay integers, others keep 3 decimals).
pub(crate) fn tidy_dpi(v: f64) -> f64 {
    if !v.is_finite() || v <= 0.0 {
        return 96.0;
    }
    (v * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_within_keeps_aspect_and_never_enlarges() {
        assert_eq!(fit_within(1000, 800, 500, 500), (500, 400));
        assert_eq!(fit_within(800, 1000, 500, 500), (400, 500));
        assert_eq!(fit_within(100, 50, 500, 500), (100, 50));
        assert_eq!(fit_within(20000, 15000, 1600, 900), (1200, 900));
        assert_eq!(fit_within(10000, 1, 100, 100), (100, 1));
    }

    #[test]
    fn orientation_6_rotates_clockwise() {
        let mut img = RgbaImage::new(3, 2);
        img.put_pixel(0, 0, ::image::Rgba([255, 0, 0, 255]));
        let rotated = apply_orientation(img, 6);
        assert_eq!(rotated.dimensions(), (2, 3));
        assert_eq!(rotated.get_pixel(1, 0)[0], 255, "top-left moves to top-right");
    }

    #[test]
    fn linear_float_gets_srgb_curve() {
        assert_eq!(linear_to_srgb8(0.0), 0);
        assert_eq!(linear_to_srgb8(1.0), 255);
        assert_eq!(linear_to_srgb8(0.22), 129);
        assert_eq!(linear_to_srgb8(7.5), 255);
        assert_eq!(linear_to_srgb8(f32::NAN), 0);
    }
}
