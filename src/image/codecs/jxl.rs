//! JPEG XL via `jxl-oxide` (pure Rust). Orientation is applied by the renderer; extra
//! keyframes (animations) become pages, as Magick listed them.

use std::io::Cursor;

use ::image::{Rgba, RgbaImage};
use jxl_oxide::{JxlImage, PixelFormat};

use super::{Ctx, Decoded, check_dimensions, corrupt, finish_frame};
use crate::image::decoder::DecodeError;

pub(crate) fn decode(ctx: &Ctx, data: &[u8]) -> Result<Decoded, DecodeError> {
    let image = JxlImage::builder().read(Cursor::new(data)).map_err(corrupt)?;
    let (width, height) = (image.width(), image.height());
    check_dimensions(width, height)?;
    let bits = image.image_header().metadata.bit_depth.bits_per_sample();
    let format = image.pixel_format();
    let keyframes = image.num_loaded_keyframes().clamp(1, ctx.max_frames.max(1));
    let multi = keyframes > 1;

    let mut frames = Vec::with_capacity(keyframes);
    for k in 0..keyframes {
        ctx.check_cancel()?;
        let render = match image.render_frame(k) {
            Ok(r) => r,
            Err(e) if k == 0 => return Err(corrupt(e)),
            Err(e) => {
                tracing::warn!("JPEG XL frame {} could not be rendered: {e}", k + 1);
                break;
            }
        };
        let mut stream = render.stream();
        let (w, h, channels) = (stream.width(), stream.height(), stream.channels() as usize);
        let mut buf = vec![0u8; w as usize * h as usize * channels];
        stream.write_to_buffer(&mut buf);
        let rgba = to_rgba(&buf, w, h, channels, format)?;
        frames.push((finish_frame(ctx, rgba, 1, multi), 0));
    }
    let bit_depth = if bits > 8 { 64 } else { 32 };
    Ok(Decoded { frames, width, height, bit_depth, dpi: (96.0, 96.0), animated: false })
}

fn to_rgba(buf: &[u8], w: u32, h: u32, channels: usize, format: PixelFormat) -> Result<RgbaImage, DecodeError> {
    let mut img = RgbaImage::new(w, h);
    for (px, s) in img.pixels_mut().zip(buf.chunks_exact(channels.max(1))) {
        *px = match (format, channels) {
            (PixelFormat::Gray, _) | (_, 1) => Rgba([s[0], s[0], s[0], 255]),
            (PixelFormat::Graya, _) | (_, 2) => Rgba([s[0], s[0], s[0], s[1]]),
            (PixelFormat::Cmyk, 4) => {
                let k = u16::from(s[3]);
                Rgba([(u16::from(s[0]) * k / 255) as u8, (u16::from(s[1]) * k / 255) as u8, (u16::from(s[2]) * k / 255) as u8, 255])
            }
            (PixelFormat::Cmyka, 5) => {
                let k = u16::from(s[3]);
                Rgba([(u16::from(s[0]) * k / 255) as u8, (u16::from(s[1]) * k / 255) as u8, (u16::from(s[2]) * k / 255) as u8, s[4]])
            }
            (_, 3) => Rgba([s[0], s[1], s[2], 255]),
            _ => Rgba([s[0], s[1], s[2], s[3]]),
        };
    }
    Ok(img)
}
