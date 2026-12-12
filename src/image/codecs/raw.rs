//! Camera RAW via `rawler`. Previews use the largest embedded JPEG (fast, camera colours);
//! when it is too small for the request, or for full-resolution requests, the sensor data is
//! developed (demosaic, white balance, sRGB). The reported size is the developed image size.
//!
//! `rawler` can panic on unusual files (e.g. Fujifilm SuperCCD), so every stage runs behind
//! `logging::catch_panic`, and Fujifilm files fall back to the JPEG stored in the RAF header.

use ::image::RgbaImage;
use rawler::decoders::{Decoder, RawDecodeParams};
use rawler::imgop::develop::RawDevelop;
use rawler::rawsource::RawSource;

use super::{Ctx, Decoded, check_dimensions, finish_frame, oriented_dims, to_display_rgba};
use crate::image::decoder::DecodeError;
use crate::image::registry::ImageFormat;

/// Runs a `rawler` stage; a panic becomes `None`.
fn guarded<T>(stage: &str, f: impl FnOnce() -> T) -> Option<T> {
    match crate::logging::catch_panic(f) {
        Ok(v) => Some(v),
        Err(_) => {
            tracing::warn!("Camera RAW: rawler failed while reading the {stage}");
            None
        }
    }
}

pub(crate) fn decode(ctx: &Ctx, data: &[u8]) -> Result<Decoded, DecodeError> {
    match decode_with_rawler(ctx, data) {
        Err(DecodeError::Cancelled) => Err(DecodeError::Cancelled),
        Err(e) => match raf_embedded_jpeg(data) {
            Some(jpeg) => {
                tracing::info!("Camera RAW: showing the JPEG embedded in the RAF file ({e})");
                let mut decoded = super::common::decode(ctx, ImageFormat::Jpeg, jpeg)?;
                decoded.bit_depth = 64;
                Ok(decoded)
            }
            None => Err(e),
        },
        ok => ok,
    }
}

fn decode_with_rawler(ctx: &Ctx, data: &[u8]) -> Result<Decoded, DecodeError> {
    let src = RawSource::new_from_slice(data);
    let decoder = guarded("header", || rawler::get_decoder(&src))
        .ok_or_else(|| DecodeError::Corrupt("Camera RAW: unreadable header.".into()))?
        .map_err(|e| DecodeError::Unsupported(format!("Camera RAW: {e}")))?;
    let params = RawDecodeParams::default();
    let orientation = guarded("metadata", || decoder.raw_metadata(&src, &params))
        .and_then(Result::ok)
        .and_then(|m| m.exif.orientation)
        .and_then(|o| u8::try_from(o).ok())
        .filter(|o| (1..=8).contains(o))
        .unwrap_or(1);
    let sensor_dims = guarded("image size", || decoder.raw_image(&src, &params, true))
        .and_then(Result::ok)
        .map(|raw| {
            let area = raw.crop_area.or(raw.active_area);
            let (w, h) = area.map_or((raw.width, raw.height), |r| (r.d.w, r.d.h));
            (u32::try_from(w).unwrap_or(0), u32::try_from(h).unwrap_or(0))
        })
        .filter(|&(w, h)| w > 0 && h > 0);
    // Refuse a size the viewer cannot hold before rawler allocates the sensor data.
    if let Some((w, h)) = sensor_dims {
        check_dimensions(w, h)?;
    }
    ctx.check_cancel()?;

    let preview = ctx.max_size.and_then(|_| embedded_preview(decoder.as_ref(), &src, &params));
    let big_enough = |p: &RgbaImage| {
        let (pw, ph) = oriented_dims(p.width(), p.height(), orientation);
        let full = sensor_dims.map(|(w, h)| oriented_dims(w, h, orientation)).unwrap_or((pw, ph));
        let (tw, th) = ctx.target_size(full.0, full.1, false);
        // 60 % of the display size is fine for the first paint; zooming in develops the sensor data.
        f64::from(pw) >= f64::from(tw) * 0.6 && f64::from(ph) >= f64::from(th) * 0.6
    };

    let image = match preview {
        Some(p) if big_enough(&p) => p,
        small_preview => {
            ctx.check_cancel()?;
            match develop(&src, &params) {
                Ok(developed) => developed,
                // A small preview beats an error.
                Err(e) => small_preview.ok_or(e)?,
            }
        }
    };
    let (stored_w, stored_h) = sensor_dims.unwrap_or(image.dimensions());
    check_dimensions(stored_w, stored_h)?;
    let (width, height) = oriented_dims(stored_w, stored_h, orientation);
    let frame = finish_frame(ctx, image, orientation, false);
    Ok(Decoded::single(frame, width, height, 64, (96.0, 96.0)))
}

fn develop(src: &RawSource, params: &RawDecodeParams) -> Result<RgbaImage, DecodeError> {
    let damaged = |e: String| DecodeError::Corrupt(format!("Camera RAW: {e}"));
    let raw = guarded("sensor data", || rawler::decode(src, params))
        .ok_or_else(|| damaged("the sensor data is damaged or unsupported".into()))?
        .map_err(|e| damaged(e.to_string()))?;
    let developed = guarded("development", || RawDevelop::default().develop_intermediate(&raw).map(|i| i.to_dynamic_image()))
        .ok_or_else(|| damaged("development failed".into()))?
        .map_err(|e| damaged(e.to_string()))?
        .ok_or_else(|| damaged("development failed".into()))?;
    Ok(to_display_rgba(developed))
}

/// Largest embedded JPEG: the full-size preview, else the medium one, else the thumbnail.
fn embedded_preview(decoder: &dyn Decoder, src: &RawSource, params: &RawDecodeParams) -> Option<RgbaImage> {
    let full = || guarded("preview", || decoder.full_image(src, params)).and_then(Result::ok).flatten();
    let medium = || guarded("preview", || decoder.preview_image(src, params)).and_then(Result::ok).flatten();
    let thumb = || guarded("thumbnail", || decoder.thumbnail_image(src, params)).and_then(Result::ok).flatten();
    full().or_else(medium).or_else(thumb).map(to_display_rgba)
}

/// RAF header: JPEG offset and length at bytes 84 and 88 (big-endian).
pub(crate) fn raf_embedded_jpeg(data: &[u8]) -> Option<&[u8]> {
    if !data.starts_with(b"FUJIFILMCCD-RAW") {
        return None;
    }
    let read = |o: usize| data.get(o..o + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let (offset, len) = (read(84)?, read(88)?);
    let jpeg = data.get(offset..offset.checked_add(len)?)?;
    jpeg.starts_with(&[0xFF, 0xD8]).then_some(jpeg)
}
