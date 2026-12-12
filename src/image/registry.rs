//! Supported formats and magic-byte sniffing (counterpart of `SupportedFormats.cs`).
//!
//! Decoders are chosen from the file content first (magic bytes), so a PNG renamed to `.jpg`
//! still opens. The extension only refines TIFF-based camera RAW files and covers the two
//! formats that have no usable signature in their first bytes (TGA, and SVG files whose root
//! element starts beyond the sniff window).

use std::path::Path;

/// The 42 extensions PViewer opens and registers, in the legacy order.
pub const EXTENSIONS: [&str; 42] = [
    ".jpg", ".jpeg", ".jpe", ".jfif", ".png", ".gif", ".bmp", ".dib", ".rle", ".tif", ".tiff", ".webp", ".ico", ".cur",
    ".heic", ".heif", ".avif", ".jxl", ".psd", ".tga", ".pcx", ".dds", ".svg", ".cr2", ".cr3", ".nef", ".nrw", ".arw",
    ".dng", ".orf", ".rw2", ".pef", ".raf", ".raw", ".jp2", ".j2k", ".pbm", ".pgm", ".ppm", ".qoi", ".exr", ".hdr",
];

/// Number of leading file bytes [`sniff`] and [`detect`] need to see.
pub const HEADER_LEN: usize = 512;

/// Camera RAW flavours, named after their extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RawKind {
    Cr2,
    Cr3,
    Nef,
    Nrw,
    Arw,
    Dng,
    Orf,
    Rw2,
    Pef,
    Raf,
    Raw,
}

impl RawKind {
    /// Upper-case name used in the info pane, e.g. `"NEF"`.
    pub fn name(self) -> &'static str {
        match self {
            RawKind::Cr2 => "CR2",
            RawKind::Cr3 => "CR3",
            RawKind::Nef => "NEF",
            RawKind::Nrw => "NRW",
            RawKind::Arw => "ARW",
            RawKind::Dng => "DNG",
            RawKind::Orf => "ORF",
            RawKind::Rw2 => "RW2",
            RawKind::Pef => "PEF",
            RawKind::Raf => "RAF",
            RawKind::Raw => "RAW",
        }
    }

    fn from_extension(ext: &str) -> Option<RawKind> {
        Some(match ext {
            "cr2" => RawKind::Cr2,
            "cr3" => RawKind::Cr3,
            "nef" => RawKind::Nef,
            "nrw" => RawKind::Nrw,
            "arw" => RawKind::Arw,
            "dng" => RawKind::Dng,
            "orf" => RawKind::Orf,
            "rw2" => RawKind::Rw2,
            "pef" => RawKind::Pef,
            "raf" => RawKind::Raf,
            "raw" => RawKind::Raw,
            _ => return None,
        })
    }
}

/// Container/codec families PViewer can decode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageFormat {
    Jpeg,
    Png,
    Gif,
    Bmp,
    Tiff,
    WebP,
    Ico,
    Cur,
    Heif,
    Avif,
    Jxl,
    Psd,
    Tga,
    Pcx,
    Dds,
    Svg,
    Raw(RawKind),
    Jp2,
    J2k,
    Pnm,
    Qoi,
    Exr,
    Hdr,
}

impl ImageFormat {
    /// Name shown when the file has no (supported) extension to name it after.
    pub fn default_name(self) -> &'static str {
        match self {
            ImageFormat::Jpeg => "JPEG",
            ImageFormat::Png => "PNG",
            ImageFormat::Gif => "GIF",
            ImageFormat::Bmp => "BMP",
            ImageFormat::Tiff => "TIFF",
            ImageFormat::WebP => "WEBP",
            ImageFormat::Ico => "ICO",
            ImageFormat::Cur => "CUR",
            ImageFormat::Heif => "HEIC",
            ImageFormat::Avif => "AVIF",
            ImageFormat::Jxl => "JXL",
            ImageFormat::Psd => "PSD",
            ImageFormat::Tga => "TGA",
            ImageFormat::Pcx => "PCX",
            ImageFormat::Dds => "DDS",
            ImageFormat::Svg => "SVG",
            ImageFormat::Raw(kind) => kind.name(),
            ImageFormat::Jp2 => "JP2",
            ImageFormat::J2k => "J2K",
            ImageFormat::Pnm => "PNM",
            ImageFormat::Qoi => "QOI",
            ImageFormat::Exr => "EXR",
            ImageFormat::Hdr => "HDR",
        }
    }
}

/// `true` for a supported extension (`".JPG"`) or a path ending in one. Case-insensitive.
pub fn is_supported(path_or_extension: &str) -> bool {
    if path_or_extension.trim().is_empty() {
        return false;
    }
    let bare_extension = path_or_extension.starts_with('.') && !path_or_extension[1..].contains(['.', '\\', '/']);
    if bare_extension {
        is_supported_extension(&path_or_extension[1..])
    } else {
        is_supported_path(Path::new(path_or_extension))
    }
}

/// `true` when the path's extension is one of [`EXTENSIONS`]. Case-insensitive.
pub fn is_supported_path(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(is_supported_extension)
}

/// Extension without the dot, e.g. `"jpg"`.
fn is_supported_extension(ext: &str) -> bool {
    EXTENSIONS.iter().any(|e| e[1..].eq_ignore_ascii_case(ext))
}

/// Lower-case extension (without the dot) when it is one of the supported ones.
fn supported_extension_lower(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?;
    is_supported_extension(ext).then(|| ext.to_ascii_lowercase())
}

/// Identifies the format from the first bytes of a file ([`HEADER_LEN`] is enough).
pub fn sniff(header: &[u8]) -> Option<ImageFormat> {
    let h = header;
    let at = |offset: usize, magic: &[u8]| h.get(offset..offset + magic.len()) == Some(magic);
    let u16_le = |offset: usize| h.get(offset..offset + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32_le = |offset: usize| h.get(offset..offset + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));

    if at(0, &[0xFF, 0xD8, 0xFF]) {
        return Some(ImageFormat::Jpeg);
    }
    if at(0, &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some(ImageFormat::Png);
    }
    if at(0, b"GIF87a") || at(0, b"GIF89a") {
        return Some(ImageFormat::Gif);
    }
    if at(0, b"BM") && matches!(u32_le(14), Some(12 | 40 | 52 | 56 | 64 | 108 | 124)) {
        return Some(ImageFormat::Bmp);
    }
    if at(0, b"II*\0") || at(0, b"MM\0*") || at(0, b"II+\0") || at(0, b"MM\0+") {
        if at(8, b"CR\x02") {
            return Some(ImageFormat::Raw(RawKind::Cr2));
        }
        return Some(ImageFormat::Tiff);
    }
    if at(0, b"IIRO") || at(0, b"IIRS") || at(0, b"MMOR") {
        return Some(ImageFormat::Raw(RawKind::Orf));
    }
    if at(0, b"IIU\0") {
        return Some(ImageFormat::Raw(RawKind::Rw2));
    }
    if at(0, b"FUJIFILMCCD-RAW") {
        return Some(ImageFormat::Raw(RawKind::Raf));
    }
    if at(0, b"RIFF") && at(8, b"WEBP") {
        return Some(ImageFormat::WebP);
    }
    if (at(0, &[0, 0, 1, 0]) || at(0, &[0, 0, 2, 0])) && matches!(u16_le(4), Some(1..=255)) && h.get(9) == Some(&0) {
        return Some(if h[2] == 1 { ImageFormat::Ico } else { ImageFormat::Cur });
    }
    if at(4, b"ftyp") {
        return sniff_iso_bmff(h);
    }
    if at(0, &[0xFF, 0x0A]) || at(0, &[0, 0, 0, 0x0C, b'J', b'X', b'L', b' ', 0x0D, 0x0A, 0x87, 0x0A]) {
        return Some(ImageFormat::Jxl);
    }
    if at(0, &[0, 0, 0, 0x0C, b'j', b'P', b' ', b' ', 0x0D, 0x0A, 0x87, 0x0A]) {
        return Some(ImageFormat::Jp2);
    }
    if at(0, &[0xFF, 0x4F, 0xFF, 0x51]) {
        return Some(ImageFormat::J2k);
    }
    if at(0, b"8BPS") && (at(4, &[0, 1]) || at(4, &[0, 2])) {
        return Some(ImageFormat::Psd);
    }
    if h.len() >= 4 && h[0] == 0x0A && matches!(h[1], 0 | 2..=5) && h[2] == 1 && matches!(h[3], 1 | 2 | 4 | 8) {
        return Some(ImageFormat::Pcx);
    }
    if at(0, b"DDS ") && u32_le(4) == Some(124) {
        return Some(ImageFormat::Dds);
    }
    if h.len() >= 3 && h[0] == b'P' && (b'1'..=b'6').contains(&h[1]) && h[2].is_ascii_whitespace() {
        return Some(ImageFormat::Pnm);
    }
    if at(0, b"qoif") {
        return Some(ImageFormat::Qoi);
    }
    if at(0, &[0x76, 0x2F, 0x31, 0x01]) {
        return Some(ImageFormat::Exr);
    }
    if at(0, b"#?RADIANCE") || at(0, b"#?RGBE") {
        return Some(ImageFormat::Hdr);
    }
    if svg_root_follows_prolog(h) == Some(true) {
        return Some(ImageFormat::Svg);
    }
    None
}

/// HEIF/AVIF/CR3 are ISO base media files; the `ftyp` brands say which one.
fn sniff_iso_bmff(h: &[u8]) -> Option<ImageFormat> {
    let box_size = u32::from_be_bytes(h.get(0..4)?.try_into().ok()?) as usize;
    let major: [u8; 4] = h.get(8..12)?.try_into().ok()?;
    let end = box_size.clamp(16, h.len().max(16)).min(h.len());
    let compatible: Vec<[u8; 4]> =
        h.get(16..end).unwrap_or(&[]).as_chunks::<4>().0.to_vec();

    const HEIF_BRANDS: [&[u8; 4]; 8] = [b"heic", b"heix", b"heim", b"heis", b"hevc", b"hevx", b"hevm", b"hevs"];
    const AVIF_BRANDS: [&[u8; 4]; 2] = [b"avif", b"avis"];
    let is_heif = |b: &[u8; 4]| HEIF_BRANDS.contains(&b);
    let is_avif = |b: &[u8; 4]| AVIF_BRANDS.contains(&b);

    if &major == b"crx " {
        return Some(ImageFormat::Raw(RawKind::Cr3));
    }
    if is_avif(&major) {
        return Some(ImageFormat::Avif);
    }
    if is_heif(&major) {
        return Some(ImageFormat::Heif);
    }
    if compatible.iter().any(|b| b == b"crx ") {
        return Some(ImageFormat::Raw(RawKind::Cr3));
    }
    if compatible.iter().any(is_avif) {
        return Some(ImageFormat::Avif);
    }
    if compatible.iter().any(is_heif) || &major == b"mif1" || &major == b"msf1" {
        return Some(ImageFormat::Heif);
    }
    None
}

/// Skips a BOM, whitespace, the XML declaration, comments, processing instructions and a
/// DOCTYPE, then reports whether the first element is `<svg`. `None` means the window ended
/// while still inside that prolog, so the answer is unknown.
fn svg_root_follows_prolog(h: &[u8]) -> Option<bool> {
    let mut s = h.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(h);
    loop {
        let start = s.iter().position(|b| !b.is_ascii_whitespace())?;
        s = &s[start..];
        if s.starts_with(b"<?") {
            s = &s[find(s, b"?>")? + 2..];
        } else if s.starts_with(b"<!--") {
            s = &s[find(&s[4..], b"-->")? + 4 + 3..];
        } else if s.starts_with(b"<!DOCTYPE") || s.starts_with(b"<!doctype") {
            let close = match (find(s, b"["), find(s, b">")) {
                (Some(bracket), Some(gt)) if bracket < gt => find(&s[bracket..], b"]>")? + bracket + 2,
                (_, Some(gt)) => gt + 1,
                _ => return None,
            };
            s = &s[close..];
        } else if s.starts_with(b"<svg") {
            return Some(s.get(4).is_none_or(|&b| b.is_ascii_whitespace() || b == b'>' || b == b'/'));
        } else {
            return Some(false);
        }
    }
}

/// An unfinished prolog at the end of the window: the file may still turn out to be SVG.
fn looks_like_svg_prolog(h: &[u8]) -> bool {
    let body = h.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(h);
    let trimmed = body.iter().position(|b| !b.is_ascii_whitespace()).map_or(&[][..], |i| &body[i..]);
    trimmed.starts_with(b"<") && svg_root_follows_prolog(h).is_none()
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Picks the decoder: the content's magic bytes win; the extension only refines TIFF-based
/// RAW files and covers formats without a signature.
pub fn detect(path: &Path, header: &[u8]) -> Option<ImageFormat> {
    let ext = supported_extension_lower(path);
    let raw_kind = ext.as_deref().and_then(RawKind::from_extension);
    match sniff(header) {
        Some(ImageFormat::Tiff) => Some(raw_kind.map_or(ImageFormat::Tiff, ImageFormat::Raw)),
        Some(ImageFormat::Raw(RawKind::Rw2)) if raw_kind == Some(RawKind::Raw) => Some(ImageFormat::Raw(RawKind::Raw)),
        Some(found) => Some(found),
        None => match ext.as_deref() {
            Some("tga") => Some(ImageFormat::Tga),
            Some("svg") if looks_like_svg_prolog(header) => Some(ImageFormat::Svg),
            _ => None,
        },
    }
}

/// Format label for the info pane. Like the legacy viewer it follows the file extension
/// (`JPG`/`JPE`/`JFIF` read as `JPEG`) and falls back to the decoded format's name.
pub fn format_name(path: &Path, format: ImageFormat) -> String {
    match supported_extension_lower(path) {
        Some(ext) => match ext.as_str() {
            "jpg" | "jpe" | "jfif" => "JPEG".to_string(),
            _ => ext.to_ascii_uppercase(),
        },
        None => format.default_name().to_string(),
    }
}

/// Filters for the Open dialog: (label, extensions without dots). The first entry is the default.
pub fn open_dialog_filters() -> Vec<(String, Vec<String>)> {
    let group = |label: &str, exts: &[&str]| (label.to_string(), exts.iter().map(|e| e.to_string()).collect());
    let all: Vec<&str> = EXTENSIONS.iter().map(|e| &e[1..]).collect();
    vec![
        group("All Supported Images", &all),
        group("JPEG", &["jpg", "jpeg"]),
        group("PNG", &["png"]),
        group("WebP", &["webp"]),
        group("GIF", &["gif"]),
        group("TIFF", &["tif", "tiff"]),
        group("BMP", &["bmp"]),
        group("HEIC/AVIF/JXL", &["heic", "avif", "jxl"]),
        group("Camera RAW", &["cr2", "cr3", "nef", "arw", "dng"]),
        group("All Files", &["*"]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn extensions_match_legacy_order() {
        let expected = [
            ".jpg", ".jpeg", ".jpe", ".jfif", ".png", ".gif", ".bmp", ".dib", ".rle", ".tif", ".tiff", ".webp", ".ico",
            ".cur", ".heic", ".heif", ".avif", ".jxl", ".psd", ".tga", ".pcx", ".dds", ".svg", ".cr2", ".cr3", ".nef",
            ".nrw", ".arw", ".dng", ".orf", ".rw2", ".pef", ".raf", ".raw", ".jp2", ".j2k", ".pbm", ".pgm", ".ppm",
            ".qoi", ".exr", ".hdr",
        ];
        assert_eq!(EXTENSIONS, expected);
    }

    #[test]
    fn is_supported_cases() {
        assert!(is_supported(".JPG"));
        assert!(is_supported(".jpg"));
        assert!(is_supported("C:\\a\\photo.HEIC"));
        assert!(is_supported("C:\\Foto\\Liburan Bali 🌴\\IMG 01.jxl"));
        assert!(!is_supported("x.txt"));
        assert!(!is_supported(""));
        assert!(!is_supported("   "));
        assert!(!is_supported("noext"));
        assert!(!is_supported("archive.jpg.zip"));
        assert!(is_supported_path(Path::new("D:\\pics\\a.Cr3")));
    }

    fn with_tail(head: &[u8]) -> Vec<u8> {
        let mut v = head.to_vec();
        v.resize(HEADER_LEN.max(head.len()), 0);
        v
    }

    fn ftyp(major: &[u8; 4], compatible: &[&[u8; 4]]) -> Vec<u8> {
        let size = 16 + 4 * compatible.len();
        let mut v = Vec::new();
        v.extend_from_slice(&(size as u32).to_be_bytes());
        v.extend_from_slice(b"ftyp");
        v.extend_from_slice(major);
        v.extend_from_slice(&[0, 0, 0, 0]);
        for c in compatible {
            v.extend_from_slice(*c);
        }
        with_tail(&v)
    }

    #[test]
    fn sniff_signatures() {
        use ImageFormat::*;
        assert_eq!(sniff(&with_tail(&[0xFF, 0xD8, 0xFF, 0xE0])), Some(Jpeg));
        assert_eq!(sniff(&with_tail(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])), Some(Png));
        assert_eq!(sniff(&with_tail(b"GIF89a")), Some(Gif));
        assert_eq!(sniff(&with_tail(b"GIF87a")), Some(Gif));
        let mut bmp = with_tail(b"BM");
        bmp[14] = 40; // BITMAPINFOHEADER size
        assert_eq!(sniff(&bmp), Some(Bmp));
        assert_eq!(sniff(&with_tail(b"BM this is text")), None);
        assert_eq!(sniff(&with_tail(b"II*\0\x08\0\0\0")), Some(Tiff));
        assert_eq!(sniff(&with_tail(b"MM\0*\0\0\0\x08")), Some(Tiff));
        assert_eq!(sniff(&with_tail(b"RIFF\x10\0\0\0WEBPVP8 ")), Some(WebP));
        assert_eq!(sniff(&with_tail(b"RIFF\x10\0\0\0WAVEfmt ")), None);
        assert_eq!(sniff(&with_tail(&[0, 0, 1, 0, 1, 0, 16, 16, 0, 0])), Some(Ico));
        assert_eq!(sniff(&with_tail(&[0, 0, 2, 0, 1, 0, 32, 32, 0, 0])), Some(Cur));
        assert_eq!(sniff(&with_tail(&[0, 0, 1, 0, 0, 0])), None, "zero images is not an icon");
        assert_eq!(sniff(&ftyp(b"heic", &[b"mif1", b"heic"])), Some(Heif));
        assert_eq!(sniff(&ftyp(b"heix", &[])), Some(Heif));
        assert_eq!(sniff(&ftyp(b"mif1", &[b"heic"])), Some(Heif));
        assert_eq!(sniff(&ftyp(b"mif1", &[b"avif"])), Some(Avif));
        assert_eq!(sniff(&ftyp(b"avif", &[b"mif1"])), Some(Avif));
        assert_eq!(sniff(&ftyp(b"avis", &[])), Some(Avif));
        assert_eq!(sniff(&ftyp(b"crx ", &[b"isom"])), Some(Raw(RawKind::Cr3)));
        assert_eq!(sniff(&ftyp(b"isom", &[b"mp41"])), None, "an MP4 video is not an image");
        assert_eq!(sniff(&with_tail(&[0xFF, 0x0A, 0xFA])), Some(Jxl));
        assert_eq!(sniff(&with_tail(&[0, 0, 0, 0x0C, b'J', b'X', b'L', b' ', 0x0D, 0x0A, 0x87, 0x0A])), Some(Jxl));
        assert_eq!(sniff(&with_tail(b"8BPS\0\x01")), Some(Psd));
        assert_eq!(sniff(&with_tail(&[0x0A, 5, 1, 8])), Some(Pcx));
        assert_eq!(sniff(&with_tail(b"DDS \x7C\0\0\0")), Some(Dds));
        assert_eq!(sniff(&with_tail(b"<svg xmlns=\"http://www.w3.org/2000/svg\"")), Some(Svg));
        assert_eq!(sniff(&with_tail(b"\xEF\xBB\xBF<?xml version=\"1.0\"?>\n<!-- c -->\n<svg width=\"2\">")), Some(Svg));
        assert_eq!(sniff(&with_tail(b"<html><body>not svg</body></html>")), None);
        assert_eq!(sniff(&with_tail(b"IIRO\x08\0\0\0")), Some(Raw(RawKind::Orf)));
        assert_eq!(sniff(&with_tail(b"IIRS\x08\0\0\0")), Some(Raw(RawKind::Orf)));
        assert_eq!(sniff(&with_tail(b"MMOR\0\0\0\x08")), Some(Raw(RawKind::Orf)));
        assert_eq!(sniff(&with_tail(b"IIU\0\x18\0\0\0")), Some(Raw(RawKind::Rw2)));
        assert_eq!(sniff(&with_tail(b"FUJIFILMCCD-RAW 0201")), Some(Raw(RawKind::Raf)));
        assert_eq!(sniff(&with_tail(b"II*\0\x10\0\0\0CR\x02\0")), Some(Raw(RawKind::Cr2)));
        assert_eq!(sniff(&with_tail(&[0, 0, 0, 0x0C, 0x6A, 0x50, 0x20, 0x20, 0x0D, 0x0A, 0x87, 0x0A])), Some(Jp2));
        assert_eq!(sniff(&with_tail(&[0xFF, 0x4F, 0xFF, 0x51])), Some(J2k));
        for p in [b"P1\n", b"P2\n", b"P3 ", b"P4\n", b"P5\r", b"P6\n"] {
            assert_eq!(sniff(&with_tail(p)), Some(Pnm), "{:?}", p);
        }
        assert_eq!(sniff(&with_tail(b"P7\n")), None);
        assert_eq!(sniff(&with_tail(b"qoif")), Some(Qoi));
        assert_eq!(sniff(&with_tail(&[0x76, 0x2F, 0x31, 0x01])), Some(Exr));
        assert_eq!(sniff(&with_tail(b"#?RADIANCE\n")), Some(Hdr));
        assert_eq!(sniff(&with_tail(b"#?RGBE\n")), Some(Hdr));
        assert_eq!(sniff(&[]), None);
        assert_eq!(sniff(&[0xFF]), None);
        assert_eq!(sniff(&with_tail(b"just some text")), None);
    }

    #[test]
    fn detect_prefers_magic() {
        let png = with_tail(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        assert_eq!(detect(Path::new("C:\\x\\photo.jpg"), &png), Some(ImageFormat::Png));
        assert_eq!(detect(Path::new("C:\\x\\noext"), &png), Some(ImageFormat::Png));
    }

    #[test]
    fn detect_tiff_raw_by_extension() {
        let tiff = with_tail(b"II*\0\x08\0\0\0");
        assert_eq!(detect(Path::new("a.nef"), &tiff), Some(ImageFormat::Raw(RawKind::Nef)));
        assert_eq!(detect(Path::new("a.NRW"), &tiff), Some(ImageFormat::Raw(RawKind::Nrw)));
        assert_eq!(detect(Path::new("a.arw"), &tiff), Some(ImageFormat::Raw(RawKind::Arw)));
        assert_eq!(detect(Path::new("a.dng"), &tiff), Some(ImageFormat::Raw(RawKind::Dng)));
        assert_eq!(detect(Path::new("a.pef"), &tiff), Some(ImageFormat::Raw(RawKind::Pef)));
        assert_eq!(detect(Path::new("a.tif"), &tiff), Some(ImageFormat::Tiff));
        assert_eq!(detect(Path::new("a.jpg"), &tiff), Some(ImageFormat::Tiff));
        let cr2 = with_tail(b"II*\0\x10\0\0\0CR\x02\0");
        assert_eq!(detect(Path::new("renamed.tif"), &cr2), Some(ImageFormat::Raw(RawKind::Cr2)));
        let rw = with_tail(b"IIU\0\x18\0\0\0");
        assert_eq!(detect(Path::new("P1000001.RAW"), &rw), Some(ImageFormat::Raw(RawKind::Raw)));
        assert_eq!(detect(Path::new("P1000001.rw2"), &rw), Some(ImageFormat::Raw(RawKind::Rw2)));
    }

    #[test]
    fn detect_extension_fallback_only_for_formats_without_magic() {
        let unknown = with_tail(&[0x00, 0x00, 0x02, 0x00, 0x00, 0x00]);
        assert_eq!(detect(Path::new("a.tga"), &unknown), Some(ImageFormat::Tga));
        assert_eq!(detect(Path::new("a.png"), &unknown), None);
        assert_eq!(detect(Path::new("a.jpg"), &with_tail(b"garbage!")), None);
        // An SVG whose <svg> tag starts after the sniff window is still accepted by extension.
        let mut long_svg = b"<?xml version=\"1.0\"?>\n<!--".to_vec();
        long_svg.extend(std::iter::repeat_n(b' ', HEADER_LEN));
        assert_eq!(detect(Path::new("a.svg"), &long_svg[..HEADER_LEN]), Some(ImageFormat::Svg));
        assert_eq!(detect(Path::new("a.svg"), &with_tail(b"\x00\x01binary")), None);
    }

    #[test]
    fn format_name_cases() {
        assert_eq!(format_name(Path::new("a.jpe"), ImageFormat::Jpeg), "JPEG");
        assert_eq!(format_name(Path::new("a.JFIF"), ImageFormat::Jpeg), "JPEG");
        assert_eq!(format_name(Path::new("a.jpg"), ImageFormat::Jpeg), "JPEG");
        assert_eq!(format_name(Path::new("a.tiff"), ImageFormat::Tiff), "TIFF");
        assert_eq!(format_name(Path::new("a.png"), ImageFormat::Png), "PNG");
        assert_eq!(format_name(Path::new("a.cr3"), ImageFormat::Raw(RawKind::Cr3)), "CR3");
        // Like the legacy WIC path, the name follows the extension even when the content differs.
        assert_eq!(format_name(Path::new("photo.jpg"), ImageFormat::Png), "JPEG");
        assert_eq!(format_name(Path::new("noext"), ImageFormat::Png), "PNG");
        assert_eq!(format_name(Path::new("noext"), ImageFormat::Raw(RawKind::Nef)), "NEF");
    }

    #[test]
    fn open_dialog_filter_lists_all_extensions() {
        let filters = open_dialog_filters();
        assert_eq!(filters[0].0, "All Supported Images");
        assert_eq!(filters[0].1.len(), 42);
        assert_eq!(filters[0].1[0], "jpg");
        assert!(filters[0].1.iter().all(|e| !e.starts_with('.')));
    }
}
