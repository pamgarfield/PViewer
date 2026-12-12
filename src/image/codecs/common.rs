//! Formats decoded with the `image` crate: JPEG, PNG, GIF, BMP/DIB/RLE, TIFF (all pages),
//! WebP, ICO/CUR (all entries), TGA, DDS, PNM, QOI, EXR and HDR.

use std::borrow::Cow;
use std::io::Cursor;

use ::image::codecs::bmp::BmpDecoder;
use ::image::codecs::dds::DdsDecoder;
use ::image::codecs::gif::GifDecoder;
use ::image::codecs::hdr::HdrDecoder;
use ::image::codecs::ico::IcoDecoder;
use ::image::codecs::jpeg::JpegDecoder;
use ::image::codecs::openexr::OpenExrDecoder;
use ::image::codecs::png::PngDecoder;
use ::image::codecs::pnm::PnmDecoder;
use ::image::codecs::qoi::QoiDecoder;
use ::image::codecs::tga::TgaDecoder;
use ::image::codecs::tiff::TiffDecoder;
use ::image::codecs::webp::WebPDecoder;
use ::image::{AnimationDecoder, DynamicImage, ImageDecoder, RgbaImage};

use super::{
    Ctx, Decoded, apply_orientation, bit_depth_for, check_dimensions, exif_value, finish_frame, from_image_error,
    image_limits, oriented_dims, resize_rgb, tidy_dpi, to_display_rgba,
};
use crate::image::decoder::DecodeError;
use crate::image::registry::ImageFormat;

const DEFAULT_DPI: (f64, f64) = (96.0, 96.0);

pub(crate) fn decode(ctx: &Ctx, format: ImageFormat, data: &[u8]) -> Result<Decoded, DecodeError> {
    let header = |e| from_image_error(e, 0, 0);
    match format {
        // Formats the legacy app opened through WIC report 32 bits per pixel, like WIC did.
        ImageFormat::Jpeg => decode_still(ctx, JpegDecoder::new(Cursor::new(data)).map_err(header)?, Some(32), jpeg_dpi(data)),
        ImageFormat::Png => decode_still(ctx, PngDecoder::new(Cursor::new(data)).map_err(header)?, Some(32), png_dpi(data)),
        ImageFormat::Bmp => decode_still(ctx, BmpDecoder::new(Cursor::new(data)).map_err(header)?, Some(32), bmp_dpi(data)),
        ImageFormat::Gif => decode_gif(ctx, data),
        ImageFormat::Tiff => decode_tiff(ctx, data),
        ImageFormat::WebP => decode_webp(ctx, data),
        ImageFormat::Ico | ImageFormat::Cur => decode_ico(ctx, data),
        ImageFormat::Tga => decode_still(ctx, TgaDecoder::new(Cursor::new(data)).map_err(header)?, Some(32), DEFAULT_DPI),
        ImageFormat::Dds => decode_still(ctx, DdsDecoder::new(Cursor::new(data)).map_err(header)?, Some(32), DEFAULT_DPI),
        ImageFormat::Pnm => decode_still(ctx, PnmDecoder::new(Cursor::new(data)).map_err(header)?, None, DEFAULT_DPI),
        ImageFormat::Qoi => decode_still(ctx, QoiDecoder::new(Cursor::new(data)).map_err(header)?, Some(32), DEFAULT_DPI),
        ImageFormat::Exr => decode_still(ctx, OpenExrDecoder::new(Cursor::new(data)).map_err(header)?, Some(64), DEFAULT_DPI),
        ImageFormat::Hdr => {
            let fixed: Cow<[u8]> = match data.strip_prefix(b"#?RGBE") {
                Some(rest) => Cow::Owned([b"#?RADIANCE".as_slice(), rest].concat()),
                None => Cow::Borrowed(data),
            };
            decode_still(ctx, HdrDecoder::new(Cursor::new(fixed.as_ref())).map_err(header)?, Some(64), DEFAULT_DPI)
        }
        other => Err(DecodeError::Unsupported(format!("{other:?}"))),
    }
}

/// One still image through an `image` decoder: size check, limits, EXIF orientation, scaling.
pub(crate) fn decode_still<D: ImageDecoder>(
    ctx: &Ctx,
    decoder: D,
    bit_depth: Option<u32>,
    dpi: (f64, f64),
) -> Result<Decoded, DecodeError> {
    let (img, w, h, orientation, color) = read_still_image(ctx, decoder)?;
    let frame = display_frame(ctx, img, orientation);
    let (fw, fh) = oriented_dims(w, h, orientation);
    Ok(Decoded::single(frame, fw, fh, bit_depth.unwrap_or_else(|| bit_depth_for(color)), dpi))
}

/// [`finish_frame`] for a decoded still image. RGB images (JPEG, most PNGs) are scaled before
/// they get an alpha channel, so a big one is never held at full size as RGB and RGBA at once
/// (a 300 MP PNG needed 2.1 GB for that).
fn display_frame(ctx: &Ctx, img: DynamicImage, orientation: u8) -> RgbaImage {
    let DynamicImage::ImageRgb8(rgb) = img else {
        return finish_frame(ctx, to_display_rgba(img), orientation, false);
    };
    let (ow, oh) = oriented_dims(rgb.width(), rgb.height(), orientation);
    let (tw, th) = ctx.target_size(ow, oh, false);
    let (sw, sh) = oriented_dims(tw, th, orientation); // back to stored orientation
    let rgba = DynamicImage::ImageRgb8(resize_rgb(rgb, sw, sh)).into_rgba8();
    apply_orientation(rgba, orientation)
}

fn read_still<D: ImageDecoder>(ctx: &Ctx, decoder: D) -> Result<(RgbaImage, u32, u32, u8, ::image::ColorType), DecodeError> {
    let (img, w, h, orientation, color) = read_still_image(ctx, decoder)?;
    Ok((to_display_rgba(img), w, h, orientation, color))
}

fn read_still_image<D: ImageDecoder>(
    ctx: &Ctx,
    mut decoder: D,
) -> Result<(DynamicImage, u32, u32, u8, ::image::ColorType), DecodeError> {
    let (w, h) = decoder.dimensions();
    check_dimensions(w, h)?;
    decoder.set_limits(image_limits()).map_err(|e| from_image_error(e, w, h))?;
    let orientation = decoder.orientation().map(exif_value).unwrap_or(1);
    let color = decoder.color_type();
    ctx.check_cancel()?;
    let img = DynamicImage::from_decoder(decoder).map_err(|e| from_image_error(e, w, h))?;
    ctx.check_cancel()?;
    Ok((img, w, h, orientation, color))
}

/// Animated GIF: frames are composed onto the logical screen (coalesced) and each delay is at
/// least 20 ms, the legacy `max(20, centiseconds × 10)` rule.
fn decode_gif(ctx: &Ctx, data: &[u8]) -> Result<Decoded, DecodeError> {
    let mut decoder = GifDecoder::new(Cursor::new(data)).map_err(|e| from_image_error(e, 0, 0))?;
    let (w, h) = decoder.dimensions();
    check_dimensions(w, h)?;
    decoder.set_limits(image_limits()).map_err(|e| from_image_error(e, w, h))?;
    let frames = collect_frames(ctx, decoder.into_frames(), w, h)?;
    let animated = frames.len() > 1;
    Ok(Decoded { frames, width: w, height: h, bit_depth: 32, dpi: DEFAULT_DPI, animated })
}

/// Animated WebP opens as pages (Frame 1 / N), as in the legacy app.
fn decode_webp(ctx: &Ctx, data: &[u8]) -> Result<Decoded, DecodeError> {
    let decoder = WebPDecoder::new(Cursor::new(data)).map_err(|e| from_image_error(e, 0, 0))?;
    if !decoder.has_animation() {
        return decode_still(ctx, decoder, Some(32), DEFAULT_DPI);
    }
    let (w, h) = decoder.dimensions();
    check_dimensions(w, h)?;
    let frames = collect_frames(ctx, decoder.into_frames(), w, h)?;
    Ok(Decoded { frames, width: w, height: h, bit_depth: 32, dpi: DEFAULT_DPI, animated: false })
}

/// Scales frames as they arrive; the first one waits until it is known whether more follow,
/// because only multi-frame images get the 4096 px cap.
fn collect_frames(ctx: &Ctx, frames: ::image::Frames<'_>, w: u32, h: u32) -> Result<Vec<(RgbaImage, u32)>, DecodeError> {
    let mut out = Vec::new();
    let mut first: Option<(RgbaImage, u32)> = None;
    for frame in frames {
        ctx.check_cancel()?;
        let frame = match frame {
            Ok(f) => f,
            Err(e) if first.is_none() && out.is_empty() => return Err(from_image_error(e, w, h)),
            Err(e) => {
                tracing::warn!("Animation truncated after a damaged frame: {e}");
                break;
            }
        };
        let (num, den) = frame.delay().numer_denom_ms();
        let delay = num.checked_div(den).unwrap_or(0).max(20);
        let buffer = frame.into_buffer();
        if let Some((img, d)) = first.take() {
            out.push((finish_frame(ctx, img, 1, true), d));
        }
        if out.is_empty() {
            first = Some((buffer, delay));
        } else {
            out.push((finish_frame(ctx, buffer, 1, true), delay));
        }
        if out.len() + usize::from(first.is_some()) >= ctx.max_frames {
            break;
        }
    }
    if let Some((img, d)) = first {
        out.push((finish_frame(ctx, img, 1, false), d));
    }
    if out.is_empty() {
        return Err(DecodeError::Corrupt("No image frames were found.".into()));
    }
    Ok(out)
}

/// TIFF with every page of the main IFD chain. Each page is decoded by pointing a copy of the
/// header at that page's IFD, so all of the `image` crate's colour handling applies to it.
fn decode_tiff(ctx: &Ctx, data: &[u8]) -> Result<Decoded, DecodeError> {
    let offsets = tiff_ifd_offsets(data, ctx.max_frames.max(1));
    let multi = offsets.len() > 1;
    let dpi = exif_dpi(data).unwrap_or(DEFAULT_DPI);
    let mut frames = Vec::new();
    let (mut width, mut height, mut bit_depth) = (0, 0, 32);
    for (page, &offset) in offsets.iter().enumerate() {
        ctx.check_cancel()?;
        let bytes: Cow<[u8]> = if page == 0 { Cow::Borrowed(data) } else { Cow::Owned(point_header_at_ifd(data, offset)) };
        let decoded = TiffDecoder::new(Cursor::new(bytes.as_ref()))
            .map_err(|e| from_image_error(e, 0, 0))
            .and_then(|d| read_still(ctx, d));
        match decoded {
            Ok((img, w, h, orientation, color)) => {
                if page == 0 {
                    (width, height) = oriented_dims(w, h, orientation);
                    // Single pages went through WIC (always 32); multi-page files through Magick.
                    bit_depth = if multi { bit_depth_for(color) } else { 32 };
                }
                frames.push((finish_frame(ctx, img, orientation, multi), 0));
            }
            Err(e) if page == 0 => return Err(e),
            Err(DecodeError::Cancelled) => return Err(DecodeError::Cancelled),
            Err(e) => {
                tracing::warn!("TIFF page {} could not be decoded: {e}", page + 1);
                break;
            }
        }
    }
    Ok(Decoded { frames, width, height, bit_depth, dpi, animated: false })
}

/// Offsets of the IFDs in the main chain (classic TIFF and BigTIFF), at most `limit`.
fn tiff_ifd_offsets(data: &[u8], limit: usize) -> Vec<u64> {
    let little = data.starts_with(b"II");
    let u16_at = |o: usize| data.get(o..o + 2).map(|b| if little { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) });
    let u32_at = |o: usize| {
        data.get(o..o + 4).map(|b| {
            let a = [b[0], b[1], b[2], b[3]];
            if little { u32::from_le_bytes(a) } else { u32::from_be_bytes(a) }
        })
    };
    let u64_at = |o: usize| {
        data.get(o..o + 8).map(|b| {
            let a: [u8; 8] = b.try_into().unwrap_or([0; 8]);
            if little { u64::from_le_bytes(a) } else { u64::from_be_bytes(a) }
        })
    };
    let big = u16_at(2) == Some(43);
    let mut next = if big { u64_at(8) } else { u32_at(4).map(u64::from) }.unwrap_or(0);
    let mut offsets = Vec::new();
    while next != 0 && offsets.len() < limit && !offsets.contains(&next) {
        let Ok(at) = usize::try_from(next) else { break };
        offsets.push(next);
        let following = if big {
            u64_at(at).and_then(|n| usize::try_from(n).ok()).and_then(|n| n.checked_mul(20)).and_then(|n| u64_at(at + 8 + n))
        } else {
            u16_at(at).and_then(|n| u32_at(at + 2 + usize::from(n) * 12)).map(u64::from)
        };
        next = following.unwrap_or(0);
    }
    if offsets.is_empty() {
        offsets.push(0); // let the decoder report what is wrong
    }
    offsets
}

fn point_header_at_ifd(data: &[u8], offset: u64) -> Vec<u8> {
    let mut copy = data.to_vec();
    let little = data.starts_with(b"II");
    let big = copy.get(2..4) == Some(if little { &[43, 0][..] } else { &[0, 43][..] });
    if big {
        let bytes = if little { offset.to_le_bytes() } else { offset.to_be_bytes() };
        if let Some(slot) = copy.get_mut(8..16) {
            slot.copy_from_slice(&bytes);
        }
    } else if let Ok(o) = u32::try_from(offset) {
        let bytes = if little { o.to_le_bytes() } else { o.to_be_bytes() };
        if let Some(slot) = copy.get_mut(4..8) {
            slot.copy_from_slice(&bytes);
        }
    }
    copy
}

/// ICO/CUR with every entry as a page, in directory order (the legacy Magick behaviour).
/// Each entry is wrapped into a one-entry icon so the `image` decoder handles PNG and BMP
/// entries, AND masks included.
fn decode_ico(ctx: &Ctx, data: &[u8]) -> Result<Decoded, DecodeError> {
    let count = data.get(4..6).map_or(0, |b| usize::from(u16::from_le_bytes([b[0], b[1]])));
    let mut images = Vec::new();
    let mut last_error = None;
    for i in 0..count.min(ctx.max_frames) {
        ctx.check_cancel()?;
        let Some(entry) = data.get(6 + i * 16..6 + i * 16 + 16) else { break };
        let size = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
        let offset = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
        let Some(payload) = offset.checked_add(size).and_then(|end| data.get(offset..end)) else {
            last_error = Some(DecodeError::Corrupt("An icon entry points outside the file.".into()));
            continue;
        };
        let mut single = Vec::with_capacity(22 + payload.len());
        single.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
        single.extend_from_slice(&entry[..12]);
        single.extend_from_slice(&22u32.to_le_bytes());
        single.extend_from_slice(payload);
        match IcoDecoder::new(Cursor::new(single)).map_err(|e| from_image_error(e, 0, 0)).and_then(|d| read_still(ctx, d)) {
            Ok((img, ..)) => images.push(img),
            Err(DecodeError::Cancelled) => return Err(DecodeError::Cancelled),
            Err(e) => last_error = Some(e),
        }
    }
    let Some(first) = images.first() else {
        return Err(last_error.unwrap_or_else(|| DecodeError::Corrupt("The icon has no images.".into())));
    };
    let (width, height) = first.dimensions();
    let multi = images.len() > 1;
    let frames = images.into_iter().map(|img| (finish_frame(ctx, img, 1, multi), 0)).collect();
    Ok(Decoded { frames, width, height, bit_depth: 32, dpi: DEFAULT_DPI, animated: false })
}

/// JFIF density, else EXIF resolution, else 96.
pub(crate) fn jpeg_dpi(data: &[u8]) -> (f64, f64) {
    let mut i = 2;
    while i + 4 <= data.len() && data[i] == 0xFF {
        let marker = data[i + 1];
        if marker == 0xD8 || (0xD0..=0xD7).contains(&marker) || marker == 0x01 {
            i += 2;
            continue;
        }
        if marker == 0xDA || marker == 0xD9 {
            break;
        }
        let len = usize::from(u16::from_be_bytes([data[i + 2], data[i + 3]]));
        if marker == 0xE0 && data.get(i + 4..i + 9) == Some(b"JFIF\0") && i + 18 <= data.len() {
            let units = data[i + 11];
            let x = f64::from(u16::from_be_bytes([data[i + 12], data[i + 13]]));
            let y = f64::from(u16::from_be_bytes([data[i + 14], data[i + 15]]));
            if x > 0.0 && y > 0.0 {
                match units {
                    1 => return (tidy_dpi(x), tidy_dpi(y)),
                    2 => return (tidy_dpi(x * 2.54), tidy_dpi(y * 2.54)),
                    _ => {}
                }
            }
        }
        i += 2 + len;
    }
    exif_dpi(data).unwrap_or(DEFAULT_DPI)
}

/// X/YResolution + ResolutionUnit from EXIF (JPEG, TIFF, PNG, WebP containers).
pub(crate) fn exif_dpi(data: &[u8]) -> Option<(f64, f64)> {
    let exif = exif::Reader::new().read_from_container(&mut Cursor::new(data)).ok()?;
    let rational = |tag| match exif.get_field(tag, exif::In::PRIMARY).map(|f| &f.value) {
        Some(exif::Value::Rational(v)) if !v.is_empty() && v[0].denom != 0 => Some(v[0].to_f64()),
        _ => None,
    };
    let unit = exif.get_field(exif::Tag::ResolutionUnit, exif::In::PRIMARY).and_then(|f| f.value.get_uint(0)).unwrap_or(2);
    let factor = match unit {
        2 => 1.0,
        3 => 2.54,
        _ => return None,
    };
    let x = rational(exif::Tag::XResolution)?;
    let y = rational(exif::Tag::YResolution).unwrap_or(x);
    (x > 0.0 && y > 0.0).then(|| (tidy_dpi(x * factor), tidy_dpi(y * factor)))
}

/// `pHYs` in pixels per metre, rounded to whole DPI like WIC.
fn png_dpi(data: &[u8]) -> (f64, f64) {
    let mut i = 8;
    while i + 12 <= data.len() {
        let len = u32::from_be_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]) as usize;
        let kind = &data[i + 4..i + 8];
        if kind == b"IDAT" {
            break;
        }
        if kind == b"pHYs" && len >= 9 && i + 17 <= data.len() {
            let x = f64::from(u32::from_be_bytes([data[i + 8], data[i + 9], data[i + 10], data[i + 11]]));
            let y = f64::from(u32::from_be_bytes([data[i + 12], data[i + 13], data[i + 14], data[i + 15]]));
            if data[i + 16] == 1 && x > 0.0 && y > 0.0 {
                return ((x * 0.0254).round(), (y * 0.0254).round());
            }
            break;
        }
        i = i.saturating_add(12).saturating_add(len);
    }
    DEFAULT_DPI
}

/// `biXPelsPerMeter` / `biYPelsPerMeter`, rounded to whole DPI like WIC.
fn bmp_dpi(data: &[u8]) -> (f64, f64) {
    let read = |o: usize| data.get(o..o + 4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    match (read(38), read(42)) {
        (Some(x), Some(y)) if x > 0 && y > 0 => ((f64::from(x) * 0.0254).round(), (f64::from(y) * 0.0254).round()),
        _ => DEFAULT_DPI,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_images_scaled_before_the_alpha_channel_match_the_rgba_path() {
        let mut seed = 0x9E37_79B9_u32;
        let rgb = ::image::RgbImage::from_fn(401, 301, |x, y| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            ::image::Rgb([(x % 256) as u8, (y % 256) as u8, (seed & 0xFF) as u8])
        });
        let cancel = crate::image::decoder::CancelToken::default();
        for max_size in [None, Some((150, 150)), Some((401, 100))] {
            let ctx = Ctx { max_size, max_frames: 1, cancel: &cancel };
            for orientation in [1, 6] {
                let expected = finish_frame(&ctx, to_display_rgba(DynamicImage::ImageRgb8(rgb.clone())), orientation, false);
                let actual = display_frame(&ctx, DynamicImage::ImageRgb8(rgb.clone()), orientation);
                assert_eq!(actual.dimensions(), expected.dimensions(), "{max_size:?} orientation {orientation}");
                assert!(actual == expected, "{max_size:?} orientation {orientation}: pixels differ");
            }
        }
    }

    #[test]
    fn png_phys_rounds_like_wic() {
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        png.extend_from_slice(&9u32.to_be_bytes());
        png.extend_from_slice(b"pHYs");
        png.extend_from_slice(&3779u32.to_be_bytes());
        png.extend_from_slice(&3779u32.to_be_bytes());
        png.push(1);
        png.extend_from_slice(&[0, 0, 0, 0]);
        assert_eq!(png_dpi(&png), (96.0, 96.0));
    }

    #[test]
    fn jfif_density() {
        let mut jpg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
        jpg.extend_from_slice(b"JFIF\0");
        jpg.extend_from_slice(&[1, 1, 1, 0, 72, 0, 72, 0, 0]);
        jpg.extend_from_slice(&[0xFF, 0xD9]);
        assert_eq!(jpeg_dpi(&jpg), (72.0, 72.0));
    }

    #[test]
    fn ifd_chain_walk_stops_on_cycles() {
        // II*\0, first IFD at 8; IFD with 0 entries whose "next" points back to 8.
        let data = [b'I', b'I', 42, 0, 8, 0, 0, 0, 0, 0, 8, 0, 0, 0];
        assert_eq!(tiff_ifd_offsets(&data, 64), vec![8]);
    }
}
