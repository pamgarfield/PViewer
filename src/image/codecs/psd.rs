//! Photoshop PSD/PSB: the flattened composite stored after the layers (what Magick showed as
//! the first frame). Bitmap, Grayscale, Indexed, RGB, CMYK, Duotone, Multichannel and Lab at
//! 1/8/16/32 bits, raw or PackBits RLE.

use ::image::{Rgba, RgbaImage};

use super::{Ctx, Decoded, check_dimensions, finish_frame};
use crate::image::decoder::DecodeError;

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], DecodeError> {
        let end = self.pos.checked_add(n).filter(|&e| e <= self.data.len()).ok_or_else(truncated)?;
        let s = &self.data[self.pos..end];
        self.pos = end;
        Ok(s)
    }
    fn u16(&mut self) -> Result<u16, DecodeError> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Result<u32, DecodeError> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn u64(&mut self) -> Result<u64, DecodeError> {
        let b = self.take(8)?;
        Ok(u64::from_be_bytes(b.try_into().map_err(|_| truncated())?))
    }
    fn skip(&mut self, n: u64) -> Result<(), DecodeError> {
        let n = usize::try_from(n).map_err(|_| truncated())?;
        self.take(n).map(|_| ())
    }
}

fn truncated() -> DecodeError {
    DecodeError::Corrupt("The PSD file is truncated.".into())
}

pub(crate) fn decode(ctx: &Ctx, data: &[u8]) -> Result<Decoded, DecodeError> {
    let mut r = Reader { data, pos: 0 };
    if r.take(4)? != b"8BPS" {
        return Err(DecodeError::Corrupt("Not a Photoshop file.".into()));
    }
    let version = r.u16()?;
    let psb = version == 2;
    r.skip(6)?;
    let channels = usize::from(r.u16()?);
    let height = r.u32()?;
    let width = r.u32()?;
    let depth = r.u16()?;
    let mode = r.u16()?;
    check_dimensions(width, height)?;
    if channels == 0 || !matches!(depth, 1 | 8 | 16 | 32) {
        return Err(DecodeError::Unsupported(format!("PSD with {channels} channels at {depth} bits")));
    }

    let color_data_len = r.u32()?;
    let palette = r.take(color_data_len as usize)?;

    let resources_len = r.u32()?;
    let resources = r.take(resources_len as usize)?;
    let dpi = resolution(resources).unwrap_or((72.0, 72.0));

    // Layer and mask section: only the layer count sign matters (negative means the first
    // extra channel is the transparency of the merged image).
    let section_len = if psb { r.u64()? } else { u64::from(r.u32()?) };
    let section_start = r.pos;
    let mut merged_alpha = false;
    if section_len >= 6 {
        let info_len = if psb { r.u64()? } else { u64::from(r.u32()?) };
        if info_len >= 2 {
            merged_alpha = (r.u16()? as i16) < 0;
        }
    }
    r.pos = section_start;
    r.skip(section_len)?;

    let compression = r.u16()?;
    let (w, rows) = (width as usize, height as usize);
    let row_bytes = (w * usize::from(depth)).div_ceil(8);
    let needed = color_channels(mode).min(channels) + usize::from(has_alpha(mode, channels, merged_alpha));
    // Each row is reduced to 8 bits as it is read, so a plane takes one byte per pixel at any
    // depth: a 32-bit CMYK file with transparency needed 20 bytes per pixel before.
    let mut planes: Vec<Vec<u8>> = Vec::with_capacity(needed);
    match compression {
        0 => {
            for _ in 0..needed {
                ctx.check_cancel()?;
                let stored = r.take(row_bytes * rows)?;
                let mut plane = vec![0u8; w * rows];
                for (out, row) in plane.chunks_exact_mut(w).zip(stored.chunks_exact(row_bytes)) {
                    narrow_row(depth, row, out);
                }
                planes.push(plane);
            }
        }
        1 => {
            let count_size = if psb { 4 } else { 2 };
            let counts_raw = r.take(channels * rows * count_size)?;
            let counts: Vec<usize> = counts_raw
                .chunks_exact(count_size)
                .map(|c| if psb { u32::from_be_bytes([c[0], c[1], c[2], c[3]]) as usize } else { usize::from(u16::from_be_bytes([c[0], c[1]])) })
                .collect();
            let mut row = vec![0u8; row_bytes];
            for ch in 0..needed {
                ctx.check_cancel()?;
                let mut plane = vec![0u8; w * rows];
                for (y, out) in plane.chunks_exact_mut(w).enumerate() {
                    let packed = r.take(counts[ch * rows + y])?;
                    row.fill(0); // what a short row leaves behind
                    unpack_bits(packed, &mut row);
                    narrow_row(depth, &row, out);
                }
                planes.push(plane);
            }
        }
        2 | 3 => return Err(DecodeError::Unsupported("ZIP-compressed PSD composite".into())),
        other => return Err(DecodeError::Corrupt(format!("Unknown PSD compression {other}."))),
    }
    ctx.check_cancel()?;

    let mut img = RgbaImage::new(width, height);
    let alpha_plane = has_alpha(mode, channels, merged_alpha).then(|| planes.last()).flatten();
    for (i, px) in img.pixels_mut().enumerate() {
        let a = alpha_plane.map_or(255, |p| p[i]);
        let c = |n: usize| planes[n.min(planes.len() - 1)][i];
        *px = match mode {
            3 => Rgba([c(0), c(1), c(2), a]),
            4 => {
                let (cy, m, ye, k) = (u16::from(c(0)), u16::from(c(1)), u16::from(c(2)), u16::from(c(3)));
                Rgba([(cy * k / 255) as u8, (m * k / 255) as u8, (ye * k / 255) as u8, a])
            }
            2 => {
                let idx = usize::from(c(0));
                if palette.len() >= 768 {
                    Rgba([palette[idx], palette[256 + idx], palette[512 + idx], 255])
                } else {
                    Rgba([c(0), c(0), c(0), 255])
                }
            }
            9 => lab_to_rgba(c(0), c(1), c(2), a),
            _ => {
                let v = c(0);
                Rgba([v, v, v, a])
            }
        };
    }
    let bit_depth = u32::from(depth) * 4;
    let frame = finish_frame(ctx, img, 1, false);
    Ok(Decoded::single(frame, width, height, bit_depth, dpi))
}

fn color_channels(mode: u16) -> usize {
    match mode {
        3 | 9 => 3,
        4 => 4,
        _ => 1,
    }
}

fn has_alpha(mode: u16, channels: usize, merged_alpha: bool) -> bool {
    merged_alpha && channels > color_channels(mode)
}

/// One row of big-endian samples at `depth` bits as 8-bit values, one per pixel: 16-bit samples
/// keep their high byte, 32-bit floats are gamma-encoded, and a set bit of a bitmap is black.
fn narrow_row(depth: u16, row: &[u8], out: &mut [u8]) {
    match depth {
        8 => out.copy_from_slice(&row[..out.len()]),
        16 => out.iter_mut().zip(row.as_chunks::<2>().0).for_each(|(o, s)| *o = s[0]),
        32 => out.iter_mut().zip(row.as_chunks::<4>().0).for_each(|(o, s)| {
            let v = f32::from_be_bytes(*s);
            *o = (v.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0).round() as u8;
        }),
        _ => out.iter_mut().enumerate().for_each(|(x, o)| *o = if (row[x / 8] >> (7 - x % 8)) & 1 == 1 { 0 } else { 255 }),
    }
}

/// PackBits: n in 0..=127 copies n+1 literal bytes, n in -127..=-1 repeats the next byte 1-n times.
fn unpack_bits(mut src: &[u8], dst: &mut [u8]) {
    let mut out = 0;
    while out < dst.len() {
        let Some((&n, rest)) = src.split_first() else { break };
        src = rest;
        let n = n as i8;
        if n >= 0 {
            let count = (n as usize + 1).min(src.len()).min(dst.len() - out);
            dst[out..out + count].copy_from_slice(&src[..count]);
            src = &src[count.min(src.len())..];
            out += count;
        } else if n != -128 {
            let Some((&value, rest)) = src.split_first() else { break };
            src = rest;
            let count = (1 - n as isize) as usize;
            let end = (out + count).min(dst.len());
            dst[out..end].fill(value);
            out = end;
        }
    }
}

/// ResolutionInfo (resource 0x03ED): fixed-point pixels per inch or per centimetre.
fn resolution(resources: &[u8]) -> Option<(f64, f64)> {
    let mut i = 0;
    while i + 12 <= resources.len() {
        if &resources[i..i + 4] != b"8BIM" {
            return None;
        }
        let id = u16::from_be_bytes([resources[i + 4], resources[i + 5]]);
        let name_len = usize::from(resources[i + 6]);
        let name_total = (1 + name_len + 1) & !1;
        let size_at = i + 6 + name_total;
        let size = u32::from_be_bytes(resources.get(size_at..size_at + 4)?.try_into().ok()?) as usize;
        let body = resources.get(size_at + 4..size_at + 4 + size)?;
        if id == 0x03ED && body.len() >= 16 {
            let fixed = |o: usize| f64::from(u32::from_be_bytes([body[o], body[o + 1], body[o + 2], body[o + 3]])) / 65536.0;
            let unit_factor = |o: usize| if u16::from_be_bytes([body[o], body[o + 1]]) == 2 { 2.54 } else { 1.0 };
            let x = fixed(0) * unit_factor(4);
            let y = fixed(8) * unit_factor(12);
            return (x > 0.0 && y > 0.0).then_some((super::tidy_dpi(x), super::tidy_dpi(y)));
        }
        i = size_at + 4 + ((size + 1) & !1);
    }
    None
}

fn lab_to_rgba(l: u8, a: u8, b: u8, alpha: u8) -> Rgba<u8> {
    let l = f64::from(l) * 100.0 / 255.0;
    let (a, b) = (f64::from(a) - 128.0, f64::from(b) - 128.0);
    let fy = (l + 16.0) / 116.0;
    let (fx, fz) = (fy + a / 500.0, fy - b / 200.0);
    let inv = |t: f64| if t > 6.0 / 29.0 { t * t * t } else { 3.0 * (6.0f64 / 29.0).powi(2) * (t - 4.0 / 29.0) };
    let (x, y, z) = (0.950_47 * inv(fx), inv(fy), 1.088_83 * inv(fz));
    let lin = [
        3.240_454_2 * x - 1.537_138_5 * y - 0.498_531_4 * z,
        -0.969_266 * x + 1.876_010_8 * y + 0.041_556 * z,
        0.055_643_4 * x - 0.204_025_9 * y + 1.057_225_2 * z,
    ];
    let srgb = |v: f64| {
        let v = v.clamp(0.0, 1.0);
        let s = if v <= 0.003_130_8 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
        (s * 255.0).round() as u8
    };
    Rgba([srgb(lin[0]), srgb(lin[1]), srgb(lin[2]), alpha])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packbits_literals_and_runs() {
        let mut out = [0u8; 6];
        unpack_bits(&[0x01, 7, 8, 0xFD, 9, 0x80], &mut out);
        assert_eq!(out, [7, 8, 9, 9, 9, 9]);
    }

    #[test]
    fn lab_white_and_black() {
        assert_eq!(lab_to_rgba(255, 128, 128, 255), Rgba([255, 255, 255, 255]));
        assert_eq!(lab_to_rgba(0, 128, 128, 255), Rgba([0, 0, 0, 255]));
    }

    use crate::image::decoder::CancelToken;

    struct Spec {
        mode: u16,
        channels: u16,
        depth: u16,
        width: u32,
        height: u32,
        /// A negative layer count: the extra channel is the composite's transparency.
        merged_alpha: bool,
    }

    /// A PSD with no colour data or resources and `planes` (one row list per channel) stored
    /// raw, or as PackBits literals when `rle` is set.
    fn psd(spec: &Spec, planes: &[Vec<Vec<u8>>], rle: bool) -> Vec<u8> {
        let mut f = b"8BPS".to_vec();
        f.extend(1u16.to_be_bytes());
        f.extend([0; 6]);
        f.extend(spec.channels.to_be_bytes());
        f.extend(spec.height.to_be_bytes());
        f.extend(spec.width.to_be_bytes());
        f.extend(spec.depth.to_be_bytes());
        f.extend(spec.mode.to_be_bytes());
        f.extend(0u32.to_be_bytes()); // colour mode data
        f.extend(0u32.to_be_bytes()); // image resources
        if spec.merged_alpha {
            f.extend(6u32.to_be_bytes());
            f.extend(2u32.to_be_bytes());
            f.extend((-1i16).to_be_bytes());
        } else {
            f.extend(0u32.to_be_bytes());
        }
        f.extend(u16::from(rle).to_be_bytes());
        if rle {
            let packed: Vec<Vec<u8>> = planes.iter().flatten().map(|row| [&[(row.len() - 1) as u8][..], row].concat()).collect();
            for row in &packed {
                f.extend((row.len() as u16).to_be_bytes());
            }
            f.extend(packed.concat());
        } else {
            f.extend(planes.iter().flatten().flatten());
        }
        f
    }

    fn decode_pixels(data: &[u8]) -> Result<Vec<[u8; 4]>, DecodeError> {
        let cancel = CancelToken::default();
        let ctx = Ctx { max_size: None, max_frames: 1, cancel: &cancel };
        let decoded = decode(&ctx, data)?;
        Ok(decoded.frames[0].0.pixels().map(|p| p.0).collect())
    }

    #[test]
    fn rgb_8_bit_raw_and_rle() {
        let spec = Spec { mode: 3, channels: 3, depth: 8, width: 2, height: 1, merged_alpha: false };
        let planes = vec![vec![vec![10, 20]], vec![vec![30, 40]], vec![vec![50, 60]]];
        for rle in [false, true] {
            assert_eq!(decode_pixels(&psd(&spec, &planes, rle)).unwrap(), [[10, 30, 50, 255], [20, 40, 60, 255]], "rle={rle}");
        }
    }

    #[test]
    fn rgb_16_bit_keeps_the_high_byte() {
        let spec = Spec { mode: 3, channels: 3, depth: 16, width: 2, height: 2, merged_alpha: false };
        let plane = |a: u8, b: u8| vec![vec![a, 0xFF, b, 0x00], vec![b, 0x01, a, 0x80]];
        let planes = vec![plane(0x12, 0xAB), plane(0x34, 0xCD), plane(0x56, 0xEF)];
        for rle in [false, true] {
            assert_eq!(
                decode_pixels(&psd(&spec, &planes, rle)).unwrap(),
                [[0x12, 0x34, 0x56, 255], [0xAB, 0xCD, 0xEF, 255], [0xAB, 0xCD, 0xEF, 255], [0x12, 0x34, 0x56, 255]],
                "rle={rle}"
            );
        }
    }

    #[test]
    fn gray_32_bit_floats_are_gamma_encoded_and_clamped() {
        let spec = Spec { mode: 1, channels: 1, depth: 32, width: 4, height: 1, merged_alpha: false };
        let row: Vec<u8> = [0.0f32, 1.0, 0.25, 2.0].iter().flat_map(|v| v.to_be_bytes()).collect();
        for rle in [false, true] {
            let pixels = decode_pixels(&psd(&spec, &[vec![row.clone()]], rle)).unwrap();
            assert_eq!(pixels, [[0, 0, 0, 255], [255, 255, 255, 255], [136, 136, 136, 255], [255, 255, 255, 255]], "rle={rle}");
        }
    }

    #[test]
    fn bitmap_set_bits_are_black() {
        let spec = Spec { mode: 0, channels: 1, depth: 1, width: 10, height: 1, merged_alpha: false };
        let planes = vec![vec![vec![0b1010_0000, 0b0100_0000]]];
        let expected: Vec<[u8; 4]> =
            [0, 255, 0, 255, 255, 255, 255, 255, 255, 0].iter().map(|&v| [v, v, v, 255]).collect();
        for rle in [false, true] {
            assert_eq!(decode_pixels(&psd(&spec, &planes, rle)).unwrap(), expected, "rle={rle}");
        }
    }

    #[test]
    fn cmyk_with_merged_alpha() {
        let spec = Spec { mode: 4, channels: 5, depth: 8, width: 2, height: 1, merged_alpha: true };
        let planes = vec![vec![vec![255, 0]], vec![vec![255, 255]], vec![vec![255, 102]], vec![vec![255, 200]], vec![vec![255, 128]]];
        for rle in [false, true] {
            assert_eq!(decode_pixels(&psd(&spec, &planes, rle)).unwrap(), [[255, 255, 255, 255], [0, 200, 80, 128]], "rle={rle}");
        }
    }

    #[test]
    fn rle_rows_missing_from_the_file_are_reported_as_truncated() {
        let spec = Spec { mode: 3, channels: 3, depth: 8, width: 2, height: 1, merged_alpha: false };
        let planes = vec![vec![vec![10, 20]], vec![vec![30, 40]], vec![vec![50, 60]]];
        let mut data = psd(&spec, &planes, true);
        data.truncate(data.len() - 2);
        assert!(matches!(decode_pixels(&data), Err(DecodeError::Corrupt(_))));
    }
}
