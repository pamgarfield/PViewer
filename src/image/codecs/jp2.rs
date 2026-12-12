//! JPEG 2000 (JP2 container and raw J2K codestream) via the pure-Rust `hayro-jpeg2000`.

use ::image::{Rgba, RgbaImage};
use hayro_jpeg2000::{ColorSpace, DecodeSettings, DecoderContext, Image};

use super::{Ctx, Decoded, check_dimensions, corrupt, finish_frame};
use crate::image::decoder::DecodeError;

pub(crate) fn decode(ctx: &Ctx, data: &[u8]) -> Result<Decoded, DecodeError> {
    let image = Image::new(data, &DecodeSettings::default()).map_err(|e| corrupt(format!("{e:?}")))?;
    let (width, height) = (image.width(), image.height());
    check_dimensions(width, height)?;
    let bit_depth = if image.original_bit_depth() > 8 { 64 } else { 32 };
    let has_alpha = image.has_alpha();
    let color_channels = usize::from(image.color_space().num_channels());
    let is_cmyk = matches!(image.color_space(), ColorSpace::CMYK);
    ctx.check_cancel()?;

    let mut decoder = DecoderContext::default();
    let bitmap = image.decode(&mut decoder).map_err(|e| corrupt(format!("{e:?}")))?;
    let samples = bitmap.data_u8().map_err(|_| DecodeError::Cancelled)?;
    ctx.check_cancel()?;

    let channels = color_channels + usize::from(has_alpha);
    let expected = width as usize * height as usize * channels;
    if channels == 0 || samples.len() < expected {
        return Err(DecodeError::Corrupt("JPEG 2000 data is incomplete.".into()));
    }
    let mut img = RgbaImage::new(width, height);
    for (px, s) in img.pixels_mut().zip(samples.chunks_exact(channels)) {
        let a = if has_alpha { s[channels - 1] } else { 255 };
        *px = match color_channels {
            1 | 2 => Rgba([s[0], s[0], s[0], a]),
            4 if is_cmyk => {
                let k = 255 - u16::from(s[3]);
                let ink = |c: u8| ((255 - u16::from(c)) * k / 255) as u8;
                Rgba([ink(s[0]), ink(s[1]), ink(s[2]), a])
            }
            _ => Rgba([s[0], s[1], s[2], a]),
        };
    }
    let frame = finish_frame(ctx, img, 1, false);
    Ok(Decoded::single(frame, width, height, bit_depth, (96.0, 96.0)))
}
