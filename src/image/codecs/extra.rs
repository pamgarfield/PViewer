//! ZSoft PCX (no maintained crate covers it): 1/2/4/8 bits per pixel, 1–4 planes, RLE or raw.

use ::image::{Rgba, RgbaImage};

use super::{Ctx, Decoded, check_dimensions, finish_frame};
use crate::image::decoder::DecodeError;

pub(crate) fn decode_pcx(ctx: &Ctx, data: &[u8]) -> Result<Decoded, DecodeError> {
    if data.len() < 128 || data[0] != 0x0A {
        return Err(DecodeError::Corrupt("Not a PCX file.".into()));
    }
    let u16_at = |o: usize| u16::from_le_bytes([data[o], data[o + 1]]);
    let encoding = data[2];
    let bpp = data[3];
    let (xmin, ymin, xmax, ymax) = (u16_at(4), u16_at(6), u16_at(8), u16_at(10));
    let (hdpi, vdpi) = (u16_at(12), u16_at(14));
    let planes = data[65];
    let bytes_per_line = usize::from(u16_at(66));
    if xmax < xmin || ymax < ymin {
        return Err(DecodeError::Corrupt("PCX window is empty.".into()));
    }
    let width = u32::from(xmax - xmin) + 1;
    let height = u32::from(ymax - ymin) + 1;
    check_dimensions(width, height)?;
    let supported = matches!((bpp, planes), (8, 1) | (8, 3) | (8, 4) | (1, 1) | (1, 2) | (1, 3) | (1, 4) | (2, 1) | (4, 1));
    if !supported {
        return Err(DecodeError::Unsupported(format!("PCX with {bpp} bits × {planes} planes")));
    }
    let line_len = bytes_per_line * usize::from(planes);
    let min_line = (width as usize * usize::from(bpp)).div_ceil(8);
    if bytes_per_line < min_line {
        return Err(DecodeError::Corrupt("PCX line length is too short.".into()));
    }

    // 256-colour palette at the end of 8-bit single-plane files, else the 16-colour header palette.
    let vga_palette = (bpp == 8 && planes == 1 && data.len() >= 128 + 769 && data[data.len() - 769] == 0x0C)
        .then(|| &data[data.len() - 768..]);
    let header_palette = &data[16..64];
    let palette_color = |index: usize| -> Rgba<u8> {
        let (pal, i) = match vga_palette {
            Some(p) => (p, index.min(255)),
            None => (header_palette, index.min(15)),
        };
        Rgba([pal[i * 3], pal[i * 3 + 1], pal[i * 3 + 2], 255])
    };

    let mut img = RgbaImage::new(width, height);
    let mut src = &data[128..];
    let mut line = vec![0u8; line_len];
    for y in 0..height {
        if y % 256 == 0 {
            ctx.check_cancel()?;
        }
        if encoding == 1 {
            let mut filled = 0;
            while filled < line_len {
                let Some((&b, rest)) = src.split_first() else { break };
                src = rest;
                if b & 0xC0 == 0xC0 {
                    let count = usize::from(b & 0x3F);
                    let Some((&value, rest)) = src.split_first() else { break };
                    src = rest;
                    let end = (filled + count).min(line_len);
                    line[filled..end].fill(value);
                    filled = end;
                } else {
                    line[filled] = b;
                    filled += 1;
                }
            }
            line[filled..].fill(0);
        } else {
            let take = line_len.min(src.len());
            line[..take].copy_from_slice(&src[..take]);
            line[take..].fill(0);
            src = &src[take..];
        }
        for x in 0..width as usize {
            let plane = |p: usize| &line[p * bytes_per_line..(p + 1) * bytes_per_line];
            let bit = |p: usize| (plane(p)[x / 8] >> (7 - (x % 8))) & 1;
            let px = match (bpp, planes) {
                (8, 1) => palette_color(usize::from(line[x])),
                (8, 3) => Rgba([plane(0)[x], plane(1)[x], plane(2)[x], 255]),
                (8, 4) => Rgba([plane(0)[x], plane(1)[x], plane(2)[x], plane(3)[x]]),
                (1, 1) => {
                    let v = if bit(0) == 1 { 255 } else { 0 };
                    Rgba([v, v, v, 255])
                }
                (1, n) => {
                    let index = (0..usize::from(n)).fold(0usize, |acc, p| acc | (usize::from(bit(p)) << p));
                    palette_color(index)
                }
                (2, 1) => palette_color(usize::from((line[x / 4] >> (6 - 2 * (x % 4))) & 0b11)),
                (4, 1) => palette_color(usize::from((line[x / 2] >> (4 - 4 * (x % 2))) & 0x0F)),
                _ => unreachable!("checked above"),
            };
            img.put_pixel(x as u32, y, px);
        }
    }
    let dpi = if hdpi > 0 && vdpi > 0 { (f64::from(hdpi), f64::from(vdpi)) } else { (96.0, 96.0) };
    let frame = finish_frame(ctx, img, 1, false);
    Ok(Decoded::single(frame, width, height, 32, dpi))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::decoder::CancelToken;

    fn ctx(cancel: &CancelToken) -> Ctx<'_> {
        Ctx { max_size: None, max_frames: 64, cancel }
    }

    #[test]
    fn decodes_rle_24_bit() {
        // 2×1 image, 3 planes, bytes_per_line 2: R plane [10, 20], G [30, 40], B [50, 60] (RLE runs of 1).
        let mut data = vec![0u8; 128];
        data[0] = 0x0A;
        data[1] = 5;
        data[2] = 1;
        data[3] = 8;
        data[8] = 1; // xmax = 1
        data[65] = 3;
        data[66] = 2;
        data.extend_from_slice(&[10, 20, 30, 40, 0xC1, 50, 60]);
        let cancel = CancelToken::new();
        let decoded = decode_pcx(&ctx(&cancel), &data).unwrap();
        assert_eq!((decoded.width, decoded.height), (2, 1));
        assert_eq!(decoded.frames[0].0.get_pixel(0, 0), &Rgba([10, 30, 50, 255]));
        assert_eq!(decoded.frames[0].0.get_pixel(1, 0), &Rgba([20, 40, 60, 255]));
    }

    #[test]
    fn rejects_short_header() {
        let cancel = CancelToken::new();
        assert!(decode_pcx(&ctx(&cancel), &[0x0A, 5, 1, 8]).is_err());
    }
}
