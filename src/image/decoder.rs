//! Decoder dispatch (counterpart of `ImageDecoderService.cs`).
//!
//! The file content picks the codec (see [`crate::image::registry::detect`]); the codec
//! returns frames scaled for the request and oriented, plus the full-resolution facts.
//! Errors are values: a damaged file, a missing native DLL or an absurd header all end in the
//! viewer's normal error state, never in a crash.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ::image::RgbaImage;

use super::codecs::{self, Ctx, Decoded};
use super::registry::{self, HEADER_LEN, ImageFormat};

/// Largest RGBA buffer a decode may produce (1.5 GiB, e.g. 20000×15000 fits).
pub const MAX_DECODE_BYTES: u64 = 1_610_612_736;
/// Display frames are scaled to fit this edge length.
pub const MAX_TEXTURE_EDGE: u32 = 16384;

/// Shared flag a newer request sets to stop an older decode early.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

#[derive(Debug, Clone)]
pub struct DecodeOptions {
    /// Fit display frames into this box (the viewport, in physical pixels). `None` = full resolution.
    pub max_size: Option<(u32, u32)>,
    /// Frames kept for animations and multi-page files (legacy: 64).
    pub max_frames: usize,
    pub cancel: CancelToken,
}

impl Default for DecodeOptions {
    fn default() -> Self {
        DecodeOptions { max_size: None, max_frames: 64, cancel: CancelToken::new() }
    }
}

#[derive(Debug, Clone)]
pub struct Frame {
    pub image: Arc<RgbaImage>,
    /// Display time for animation frames (≥ 20 ms for GIF), 0 for stills and pages.
    pub delay_ms: u32,
}

#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub path: PathBuf,
    pub format: ImageFormat,
    /// Info-pane label, e.g. `JPEG`, `PNG`, `CR3`.
    pub format_name: String,
    /// Full-resolution size with orientation applied (what the status bar shows).
    pub width: u32,
    pub height: u32,
    pub bit_depth: u32,
    pub dpi: (f64, f64),
    pub file_size: u64,
    pub frames: Vec<Frame>,
    /// Only animated GIFs play; other multi-frame files are pages.
    pub is_animated: bool,
    /// The frames are smaller than the full resolution.
    pub is_preview: bool,
}

impl DecodedImage {
    pub fn is_multi_page(&self) -> bool {
        self.frames.len() > 1 && !self.is_animated
    }

    /// Bytes held by the frame buffers (cache accounting).
    pub fn byte_size(&self) -> usize {
        self.frames.iter().map(|f| f.image.as_raw().len()).sum()
    }

    /// Longest edge of the first frame as decoded.
    pub fn frame_max_edge(&self) -> u32 {
        self.frames.first().map_or(0, |f| f.image.width().max(f.image.height()))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    #[error("Image file not found.")]
    NotFound,
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("Unsupported image format: {0}")]
    Unsupported(String),
    #[error("{0}")]
    Corrupt(String),
    #[error("The image is too large to open ({width} × {height} px).")]
    TooLarge { width: u32, height: u32 },
    #[error("Cancelled.")]
    Cancelled,
    #[error("{0} is not available, so this format cannot be opened.")]
    NativeLibraryMissing(&'static str),
}

/// Decodes `path` for display.
pub fn decode_file(path: &Path, opts: &DecodeOptions) -> Result<DecodedImage, DecodeError> {
    if opts.cancel.is_cancelled() {
        return Err(DecodeError::Cancelled);
    }
    let data = match fs::read(path) {
        Ok(d) => d,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(DecodeError::NotFound),
        Err(e) => return Err(DecodeError::Io(e)),
    };
    if data.is_empty() {
        return Err(DecodeError::Corrupt("The file is empty.".into()));
    }
    let header = &data[..data.len().min(HEADER_LEN)];
    let format = registry::detect(path, header)
        .ok_or_else(|| DecodeError::Corrupt("The file is not a supported image or is damaged.".into()))?;
    let ctx = Ctx { max_size: opts.max_size, max_frames: opts.max_frames.max(1), cancel: &opts.cancel };
    let decoded = run_codec(&ctx, format, &data)?;
    if opts.cancel.is_cancelled() {
        return Err(DecodeError::Cancelled);
    }
    Ok(finish(path, format, data.len() as u64, decoded))
}

fn run_codec(ctx: &Ctx, format: ImageFormat, data: &[u8]) -> Result<Decoded, DecodeError> {
    // A codec bug must not take the viewer down with it.
    let result = crate::logging::catch_panic(|| match format {
        ImageFormat::Svg => codecs::svg::decode(ctx, data),
        ImageFormat::Jxl => codecs::jxl::decode(ctx, data),
        ImageFormat::Psd => codecs::psd::decode(ctx, data),
        ImageFormat::Raw(_) => codecs::raw::decode(ctx, data),
        ImageFormat::Heif | ImageFormat::Avif => codecs::heif::decode(ctx, data),
        ImageFormat::Jp2 | ImageFormat::J2k => codecs::jp2::decode(ctx, data),
        ImageFormat::Pcx => codecs::extra::decode_pcx(ctx, data),
        other => codecs::common::decode(ctx, other, data),
    });
    result.unwrap_or_else(|_| {
        // The panic hook has logged the message and location ("Caught panic: …").
        tracing::warn!("The {format:?} decoder panicked; the file is treated as damaged.");
        Err(DecodeError::Corrupt("The image data is damaged.".into()))
    })
}

fn finish(path: &Path, format: ImageFormat, file_size: u64, d: Decoded) -> DecodedImage {
    let is_preview = d.frames.first().is_some_and(|(img, _)| img.width() < d.width || img.height() < d.height);
    let format_name = match format {
        // A multi-page TIFF went through Magick in the legacy app, which always said TIFF.
        ImageFormat::Tiff if d.frames.len() > 1 => "TIFF".to_string(),
        _ => registry::format_name(path, format),
    };
    DecodedImage {
        path: std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()),
        format,
        format_name,
        width: d.width,
        height: d.height,
        bit_depth: d.bit_depth,
        dpi: d.dpi,
        file_size,
        frames: d.frames.into_iter().map(|(img, delay_ms)| Frame { image: Arc::new(img), delay_ms }).collect(),
        is_animated: d.animated,
        is_preview,
    }
}

/// First frame scaled to fit `max_edge`×`max_edge` (filmstrip).
pub fn decode_thumbnail(path: &Path, max_edge: u32) -> Result<RgbaImage, DecodeError> {
    let opts = DecodeOptions { max_size: Some((max_edge, max_edge)), max_frames: 1, cancel: CancelToken::new() };
    let decoded = decode_file(path, &opts)?;
    let frame = decoded.frames.into_iter().next().ok_or_else(|| DecodeError::Corrupt("No frames.".into()))?;
    Ok(Arc::try_unwrap(frame.image).unwrap_or_else(|shared| (*shared).clone()))
}

/// `true` when `libheif.dll` (HEIC/HEIF/AVIF) could be loaded.
pub fn heif_available() -> bool {
    codecs::heif::available()
}

/// Reads at most [`HEADER_LEN`] bytes (format probing without loading the file).
pub fn read_header(path: &Path) -> io::Result<Vec<u8>> {
    let mut buf = Vec::with_capacity(HEADER_LEN);
    fs::File::open(path)?.take(HEADER_LEN as u64).read_to_end(&mut buf)?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("format_compatibility").join("samples").join(name)
    }

    fn full(name: &str) -> DecodedImage {
        decode_file(&sample(name), &DecodeOptions::default()).unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    #[test]
    fn legacy_samples_dims_and_frames() {
        let cases = [
            ("sample_01.jpg", 320, 240, 1),
            ("sample_02.png", 256, 192, 1),
            ("sample_03.webp", 200, 150, 1),
            ("sample_04.bmp", 160, 120, 1),
            ("sample_05.ico", 64, 64, 1),
            ("sample_06_anim.gif", 120, 90, 2),
            ("sample_07_multipage.tif", 180, 140, 2),
            ("sample_08.tga", 100, 80, 1),
        ];
        for (name, w, h, frames) in cases {
            let d = full(name);
            assert_eq!((d.width, d.height, d.frames.len()), (w, h, frames), "{name}");
            assert!(!d.is_preview, "{name}");
        }
        assert!(full("sample_06_anim.gif").is_animated);
        let tif = full("sample_07_multipage.tif");
        assert!(!tif.is_animated && tif.is_multi_page());
        assert_eq!(tif.format_name, "TIFF");
        assert_eq!(full("sample_01.jpg").format_name, "JPEG");
    }

    #[test]
    fn exif_orientation_6_swaps_dims() {
        let d = full("exif_orientation_6.jpg");
        assert_eq!((d.width, d.height), (200, 300));
        assert_eq!(d.frames[0].image.dimensions(), (200, 300));
    }

    #[test]
    fn png_named_jpg_decodes() {
        let d = full("corrupt/png_named.jpg");
        assert_eq!((d.width, d.height), (256, 192));
        assert_eq!(d.format, ImageFormat::Png);
        assert_eq!(d.format_name, "JPEG", "the label follows the extension, as in the legacy app");
    }

    #[test]
    fn broken_files_are_errors_not_panics() {
        for name in ["corrupt/zero_bytes.jpg", "corrupt/garbage.png", "corrupt/text_named.bmp"] {
            assert!(decode_file(&sample(name), &DecodeOptions::default()).is_err(), "{name}");
        }
        // Half a JPEG may decode partially (grey bottom) or fail; it must not panic.
        let _ = decode_file(&sample("corrupt/truncated.jpg"), &DecodeOptions::default());
    }

    #[test]
    fn missing_file_reports_not_found() {
        let err = decode_file(Path::new(r"C:\definitely\missing\x.jpg"), &DecodeOptions::default()).unwrap_err();
        assert!(matches!(err, DecodeError::NotFound));
        assert_eq!(err.to_string(), "Image file not found.");
    }

    #[test]
    fn huge_dimensions_rejected_without_allocation() {
        let err = decode_file(&sample("corrupt/bomb_header.png"), &DecodeOptions::default()).unwrap_err();
        assert!(matches!(err, DecodeError::TooLarge { width: 100000, height: 100000 }), "{err:?}");
    }

    #[test]
    fn max_size_scales_preview() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big.png");
        ::image::RgbaImage::from_pixel(1000, 800, ::image::Rgba([10, 20, 30, 255])).save(&path).unwrap();
        let opts = DecodeOptions { max_size: Some((500, 500)), ..Default::default() };
        let d = decode_file(&path, &opts).unwrap();
        assert_eq!(d.frames[0].image.dimensions(), (500, 400));
        assert_eq!((d.width, d.height), (1000, 800));
        assert!(d.is_preview);
        assert_eq!(d.byte_size(), 500 * 400 * 4);
    }

    #[test]
    fn cancelled_before_decode() {
        let opts = DecodeOptions::default();
        opts.cancel.cancel();
        assert!(matches!(decode_file(&sample("sample_01.jpg"), &opts), Err(DecodeError::Cancelled)));
    }

    #[test]
    fn gif_delay_floor() {
        let d = full("gif_delays.gif");
        let delays: Vec<u32> = d.frames.iter().map(|f| f.delay_ms).collect();
        assert_eq!(delays, [100, 20, 500]);
        assert!(d.is_animated);
    }

    #[test]
    fn svg_is_rendered_at_1_5x() {
        let d = full("sample_svg.svg");
        assert_eq!((d.width, d.height), (300, 180));
        assert_eq!(d.frames[0].image.dimensions(), (300, 180));
        assert_eq!(d.dpi, (144.0, 144.0));
        let preview = decode_file(&sample("sample_svg.svg"), &DecodeOptions { max_size: Some((150, 150)), ..Default::default() }).unwrap();
        assert_eq!(preview.frames[0].image.dimensions(), (150, 90), "vector previews render at the requested size");
    }

    #[test]
    fn png_dpi_matches_wic_rounding() {
        let d = decode_file(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("ui").join("reference").join("sample-capture.png"),
            &DecodeOptions::default(),
        )
        .unwrap();
        assert_eq!(d.dpi, (96.0, 96.0));
        assert_eq!(d.bit_depth, 32);
        assert_eq!((d.width, d.height), (640, 380));
    }

    #[test]
    fn thumbnail_fits_box() {
        let t = decode_thumbnail(&sample("sample_01.jpg"), 152).unwrap();
        assert_eq!(t.dimensions(), (152, 114));
    }
}
