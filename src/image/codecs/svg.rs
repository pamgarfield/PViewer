//! SVG via `resvg`, rendered on transparent at 144 DPI (1.5× the CSS pixel size), like the
//! legacy Magick settings. Previews are rendered directly at the requested size, so they stay
//! sharp. System fonts are loaded once, and only when a document actually uses text.

use std::sync::{Arc, LazyLock};

use ::image::RgbaImage;
use resvg::{tiny_skia, usvg};

use super::{Ctx, Decoded, check_dimensions, corrupt};
use crate::image::decoder::DecodeError;

/// 144 DPI / 96 DPI.
pub(crate) const SVG_SCALE: f32 = 1.5;

static FONTDB: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
    let mut db = usvg::fontdb::Database::new();
    db.load_system_fonts();
    Arc::new(db)
});

pub(crate) fn decode(ctx: &Ctx, data: &[u8]) -> Result<Decoded, DecodeError> {
    let options = usvg::Options {
        fontdb: FONTDB.clone(),
        // usvg reads `<image href>` strings as file paths. A document must not make PViewer read
        // other files or contact a server (a UNC path such as \\host\share\x.png): only images
        // embedded as data URLs are drawn.
        image_href_resolver: usvg::ImageHrefResolver { resolve_string: Box::new(|_, _| None), ..Default::default() },
        ..Default::default()
    };
    let tree = usvg::Tree::from_data(data, &options).map_err(corrupt)?;
    let size = tree.size();
    let full_w = (size.width() * SVG_SCALE).round().max(1.0);
    let full_h = (size.height() * SVG_SCALE).round().max(1.0);
    if full_w > u32::MAX as f32 || full_h > u32::MAX as f32 {
        return Err(DecodeError::TooLarge { width: u32::MAX, height: u32::MAX });
    }
    let (full_w, full_h) = (full_w as u32, full_h as u32);
    check_dimensions(full_w, full_h)?;
    ctx.check_cancel()?;

    let (w, h) = ctx.target_size(full_w, full_h, false);
    let mut pixmap = tiny_skia::Pixmap::new(w, h).ok_or_else(|| DecodeError::Corrupt("Invalid SVG size.".into()))?;
    let transform = tiny_skia::Transform::from_scale(w as f32 / size.width(), h as f32 / size.height());
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    ctx.check_cancel()?;

    let mut rgba = Vec::with_capacity(w as usize * h as usize * 4);
    for px in pixmap.pixels() {
        let c = px.demultiply();
        rgba.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    let img = RgbaImage::from_raw(w, h, rgba).ok_or_else(|| DecodeError::Corrupt("SVG render failed.".into()))?;
    Ok(Decoded::single(img, full_w, full_h, 32, (144.0, 144.0)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::decoder::CancelToken;

    fn render(svg: &str) -> RgbaImage {
        let cancel = CancelToken::new();
        let ctx = Ctx { max_size: None, max_frames: 1, cancel: &cancel };
        decode(&ctx, svg.as_bytes()).unwrap().frames.remove(0).0
    }

    fn base64(data: &[u8]) -> String {
        const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in data.chunks(3) {
            let n = chunk.iter().enumerate().fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
            for i in 0..4 {
                out.push(if i <= chunk.len() { ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
            }
        }
        out
    }

    fn red_png() -> Vec<u8> {
        let mut png = std::io::Cursor::new(Vec::new());
        RgbaImage::from_pixel(4, 4, ::image::Rgba([255, 0, 0, 255])).write_to(&mut png, ::image::ImageFormat::Png).unwrap();
        png.into_inner()
    }

    #[test]
    fn images_referenced_by_path_are_not_loaded() {
        // An `href` path can also name a network share (\\server\share\x.png), which Windows would contact.
        let dir = tempfile::tempdir().unwrap();
        let red = dir.path().join("red.png");
        std::fs::write(&red, red_png()).unwrap();
        let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><image href="{}" width="4" height="4"/></svg>"#, red.display());
        assert!(render(&svg).pixels().all(|p| p[3] == 0), "the image file was loaded");
    }

    #[test]
    fn images_embedded_as_data_urls_are_drawn() {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><image href="data:image/png;base64,{}" width="4" height="4"/></svg>"#,
            base64(&red_png())
        );
        let img = render(&svg);
        let center = img.get_pixel(img.width() / 2, img.height() / 2);
        assert_eq!(center.0, [255, 0, 0, 255]);
    }
}
