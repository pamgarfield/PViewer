//! WinUI in-app acrylic (`AcrylicInAppFillColorDefaultBrush`), the background of the More menu,
//! the zoom flyout and other flyouts in the legacy app.
//!
//! WinUI blurs what lies behind the flyout (Gaussian, standard deviation 30 DIP), blends a
//! luminosity colour over it in luminosity mode and the tint colour in colour mode (the
//! non-separable W3C blend modes). Its theme resources set the tint and both opacities:
//!
//! | theme | tint      | tint opacity | luminosity opacity |
//! |-------|-----------|--------------|--------------------|
//! | dark  | `#2C2C2C` | 0.15         | 0.96               |
//! | light | `#FCFCFC` | 0            | 0.85               |
//!
//! Checked against the legacy More menu over the sample image: the backdrop `#105A7B` becomes
//! `#073A50` in the dark theme, which is what this module computes.
//!
//! The blur removes all fine detail, so the work is done on a copy reduced by
//! [`DOWNSCALE`] and the result is drawn stretched back to window size.

/// Reduction applied before blurring.
pub const DOWNSCALE: u32 = 4;
/// Standard deviation of the backdrop blur in DIP.
const BLUR_SIGMA_DIP: f32 = 30.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AcrylicParams {
    pub tint: [u8; 3],
    pub tint_opacity: f32,
    pub luminosity_opacity: f32,
}

impl AcrylicParams {
    pub fn in_app(dark: bool) -> Self {
        if dark {
            AcrylicParams { tint: [0x2c, 0x2c, 0x2c], tint_opacity: 0.15, luminosity_opacity: 0.96 }
        } else {
            AcrylicParams { tint: [0xfc, 0xfc, 0xfc], tint_opacity: 0.0, luminosity_opacity: 0.85 }
        }
    }
}

/// An opaque RGBA8 image.
#[derive(Debug, Clone, PartialEq)]
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// The acrylic surface for a window whose rendered pixels (RGBA8, row-major, `width` x
/// `height`) lie behind the flyout, at [`DOWNSCALE`] times lower resolution.
pub fn in_app_acrylic(pixels: &[u8], width: u32, height: u32, scale_factor: f32, params: AcrylicParams) -> Option<Rgba> {
    if width == 0 || height == 0 || pixels.len() < (width as usize) * (height as usize) * 4 {
        return None;
    }
    let small = downscale(pixels, width, height, DOWNSCALE);
    let sigma = BLUR_SIGMA_DIP * scale_factor.max(0.5) / DOWNSCALE as f32;
    let blurred = gaussian_blur(&small, sigma);
    let mut out = Vec::with_capacity(blurred.pixels.len() / 3 * 4);
    for rgb in blurred.pixels.as_chunks::<3>().0 {
        let c = blend([rgb[0], rgb[1], rgb[2]], params);
        out.extend_from_slice(&[c[0], c[1], c[2], 255]);
    }
    Some(Rgba { width: blurred.width, height: blurred.height, pixels: out })
}

/// Luminosity layer, then colour layer, over one backdrop colour.
pub fn blend(backdrop: [u8; 3], params: AcrylicParams) -> [u8; 3] {
    let b = backdrop.map(f32::from);
    let tint = params.tint.map(f32::from);
    // WinUI quantises both colour alphas to bytes.
    let luminosity_alpha = (params.luminosity_opacity.clamp(0.0, 1.0) * 255.0).round() / 255.0;
    let tint_alpha = (params.tint_opacity.clamp(0.0, 1.0) * 255.0).round() / 255.0;
    // Luminosity mode: hue and saturation of the backdrop, luminosity of the colour.
    let lum_mode = set_lum(b, lum(tint));
    let layer = mix(b, lum_mode, luminosity_alpha);
    // Colour mode: hue and saturation of the tint, luminosity of what is below.
    let color_mode = set_lum(tint, lum(layer));
    let result = mix(layer, color_mode, tint_alpha);
    result.map(|v| v.round().clamp(0.0, 255.0) as u8)
}

fn mix(below: [f32; 3], over: [f32; 3], alpha: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| below[i] * (1.0 - alpha) + over[i] * alpha)
}

fn lum(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

fn set_lum(c: [f32; 3], l: f32) -> [f32; 3] {
    let d = l - lum(c);
    clip_color(c.map(|v| v + d))
}

fn clip_color(c: [f32; 3]) -> [f32; 3] {
    let l = lum(c);
    let n = c[0].min(c[1]).min(c[2]);
    let x = c[0].max(c[1]).max(c[2]);
    let mut out = c;
    if n < 0.0 && l - n > f32::EPSILON {
        out = out.map(|v| l + (v - l) * l / (l - n));
    }
    if x > 255.0 && x - l > f32::EPSILON {
        out = out.map(|v| l + (v - l) * (255.0 - l) / (x - l));
    }
    out
}

struct Rgb {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

/// Box-averages `factor` x `factor` blocks (partial blocks at the right and bottom edges).
fn downscale(pixels: &[u8], width: u32, height: u32, factor: u32) -> Rgb {
    let w = width.div_ceil(factor);
    let h = height.div_ceil(factor);
    let mut out = vec![0u8; (w * h * 3) as usize];
    for by in 0..h {
        for bx in 0..w {
            let (mut sum, mut n) = ([0u32; 3], 0u32);
            for y in by * factor..((by + 1) * factor).min(height) {
                for x in bx * factor..((bx + 1) * factor).min(width) {
                    let i = ((y * width + x) * 4) as usize;
                    for c in 0..3 {
                        sum[c] += u32::from(pixels[i + c]);
                    }
                    n += 1;
                }
            }
            let o = ((by * w + bx) * 3) as usize;
            for c in 0..3 {
                out[o + c] = ((sum[c] + n / 2) / n) as u8;
            }
        }
    }
    Rgb { width: w, height: h, pixels: out }
}

/// Gaussian blur approximated by three box blurs per axis; edges repeat the border pixel.
fn gaussian_blur(img: &Rgb, sigma: f32) -> Rgb {
    let mut data: Vec<f32> = img.pixels.iter().map(|&v| f32::from(v)).collect();
    let (w, h) = (img.width as usize, img.height as usize);
    if sigma >= 0.5 {
        let mut scratch = vec![0f32; data.len()];
        for radius in box_radii(sigma) {
            box_blur_pass(&data, &mut scratch, w, h, radius, true);
            box_blur_pass(&scratch, &mut data, w, h, radius, false);
        }
    }
    Rgb { width: img.width, height: img.height, pixels: data.iter().map(|&v| v.round().clamp(0.0, 255.0) as u8).collect() }
}

/// Radii of three box filters whose convolution approximates a Gaussian of `sigma`.
fn box_radii(sigma: f32) -> [usize; 3] {
    let n = 3.0f32;
    let ideal = (12.0 * sigma * sigma / n + 1.0).sqrt();
    let mut lower = ideal.floor() as i32;
    if lower % 2 == 0 {
        lower -= 1;
    }
    let lower = lower.max(1);
    let upper = lower + 2;
    let wl = lower as f32;
    let m = ((12.0 * sigma * sigma - n * wl * wl - 4.0 * n * wl - 3.0 * n) / (-4.0 * wl - 4.0)).round() as i32;
    let size = |i: i32| if i < m { lower } else { upper };
    [0, 1, 2].map(|i| ((size(i) - 1) / 2) as usize)
}

fn box_blur_pass(src: &[f32], dst: &mut [f32], w: usize, h: usize, radius: usize, horizontal: bool) {
    let (len, lines) = if horizontal { (w, h) } else { (h, w) };
    let index = |line: usize, pos: usize| if horizontal { (line * w + pos) * 3 } else { (pos * w + line) * 3 };
    let window = (2 * radius + 1) as f32;
    for line in 0..lines {
        for c in 0..3 {
            let at = |pos: isize| src[index(line, pos.clamp(0, len as isize - 1) as usize) + c];
            let mut sum: f32 = (-(radius as isize)..=radius as isize).map(at).sum();
            for pos in 0..len {
                dst[index(line, pos) + c] = sum / window;
                sum += at(pos as isize + radius as isize + 1) - at(pos as isize - radius as isize);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [u8; 3], b: [u8; 3]) -> bool {
        a.iter().zip(b).all(|(&x, y)| x.abs_diff(y) <= 1)
    }

    #[test]
    fn matches_the_legacy_menu_over_the_sample_image() {
        // Measured on tests/ui/reference/pviewer-dark-more-menu.png against the image below it.
        let out = blend([0x10, 0x5a, 0x7b], AcrylicParams::in_app(true));
        assert!(close(out, [0x07, 0x3a, 0x50]), "{out:02x?}");
    }

    #[test]
    fn plain_canvas_gives_the_flyout_colour() {
        // Over the dark canvas (#282828) acrylic is the flat #2C2C2C the legacy menu shows there.
        assert!(close(blend([0x28; 3], AcrylicParams::in_app(true)), [0x2c; 3]));
        // Light theme over the light canvas (#F9F9F9).
        let light = blend([0xf9; 3], AcrylicParams::in_app(false));
        assert!(light.iter().all(|&v| v >= 0xf9), "{light:02x?}");
    }

    #[test]
    fn surface_is_blurred_and_reduced() {
        // Left half black, right half white: the blurred surface ramps smoothly between them.
        let (w, h) = (64u32, 8u32);
        let mut px = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in w / 2..w {
                let i = ((y * w + x) * 4) as usize;
                px[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let params = AcrylicParams { tint: [0, 0, 0], tint_opacity: 0.0, luminosity_opacity: 0.0 };
        let out = in_app_acrylic(&px, w, h, 0.25, params).unwrap();
        assert_eq!((out.width, out.height), (w / DOWNSCALE, h / DOWNSCALE));
        let row: Vec<u8> = (0..out.width).map(|x| out.pixels[(x * 4) as usize]).collect();
        assert!(row.windows(2).all(|p| p[0] <= p[1]), "{row:?}");
        assert!(row[0] < 40 && row[row.len() - 1] > 215, "{row:?}");
        let mid = row[row.len() / 2 - 1];
        assert!(mid > 40 && mid < 215, "{row:?}");
        assert!(out.pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    }

    #[test]
    fn rejects_short_buffers() {
        assert!(in_app_acrylic(&[0; 12], 2, 2, 1.0, AcrylicParams::in_app(true)).is_none());
        assert!(in_app_acrylic(&[], 0, 0, 1.0, AcrylicParams::in_app(true)).is_none());
    }
}
