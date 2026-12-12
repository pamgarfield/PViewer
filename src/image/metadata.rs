//! EXIF, histogram and info-pane formatting (counterpart of `ExifAndHistogramService.cs`).
//!
//! The legacy app used MetadataExtractor 2.8.1; the descriptions below reproduce its output
//! (checked with an oracle program against the installed legacy assemblies):
//! f-number `f/2.8` (`"0.0"`), exposure `1/60 sec` / `0.25 sec` (`Rational.ToSimpleString`),
//! ISO as an integer, focal length `4.2 mm` (`"0.#"`), dates as the raw EXIF string and
//! camera strings untrimmed.
//!
//! Known, intended difference: MetadataExtractor took the *first* Exif SubIFD, which for
//! NEF/NRW/ARW/DNG is the raw-data SubIFD, so the legacy pane showed no exposure values for
//! those files. We read the real Exif IFD and show them.

use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::Path;

use crate::image::decoder::DecodedImage;
use crate::text::{NumberFormat, dotnet_custom_fixed, dotnet_double, format_count, format_file_size, round_digits};

/// Bins for the info-pane histogram card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Histogram {
    pub red: [u32; 256],
    pub green: [u32; 256],
    pub blue: [u32; 256],
    pub luminance: [u32; 256],
    /// Largest bin over all four channels, at least 1.
    pub max_count: u32,
}

/// Legacy `ComputeHistogramFromBgra`: every `step`-th pixel in both directions, where
/// `step = max(1, floor(sqrt(pixels / 262144)))` (about 512 × 512 samples).
/// `premultiplied` mirrors the WIC preview buffer (premultiplied BGRA) the legacy app sampled
/// for JPEG/PNG/BMP/ICO/TIFF.
pub fn histogram_from_rgba(rgba: &[u8], width: u32, height: u32, premultiplied: bool) -> Histogram {
    let mut h = Histogram { red: [0; 256], green: [0; 256], blue: [0; 256], luminance: [0; 256], max_count: 1 };
    let (w, ht) = (width as usize, height as usize);
    if w == 0 || ht == 0 || rgba.len() < w * ht * 4 {
        return h;
    }
    let step = ((w as f64 * ht as f64 / 262_144.0).sqrt() as usize).max(1);
    for y in (0..ht).step_by(step) {
        let row = &rgba[y * w * 4..(y + 1) * w * 4];
        for px in row.as_chunks::<4>().0.iter().step_by(step) {
            let (mut r, mut g, mut b) = (px[0] as u32, px[1] as u32, px[2] as u32);
            if premultiplied && px[3] != 255 {
                let a = px[3] as u32;
                r = (r * a + 127) / 255;
                g = (g * a + 127) / 255;
                b = (b * a + 127) / 255;
            }
            let lum = ((0.299 * r as f64 + 0.587 * g as f64 + 0.114 * b as f64) as i32).clamp(0, 255) as usize;
            h.red[r as usize] += 1;
            h.green[g as usize] += 1;
            h.blue[b as usize] += 1;
            h.luminance[lum] += 1;
        }
    }
    for i in 0..256 {
        h.max_count = h.max_count.max(h.red[i]).max(h.green[i]).max(h.blue[i]).max(h.luminance[i]);
    }
    h
}

/// Path commands for the luminance polygon of `RenderHistogram` in a `width` × `height` box:
/// (0, h), then (i, h − clamp(sqrt(lum[i] / max) · (h − 6), 0, h − 2)) for each bin, then (w − 1, h).
pub fn histogram_path(hist: &Histogram, width: f32, height: f32) -> String {
    if hist.max_count == 0 {
        return String::new();
    }
    let (w, h) = (width as f64, height as f64);
    let mut out = format!("M 0 {}", num(h));
    for (i, &count) in hist.luminance.iter().enumerate() {
        let norm = (count as f64 / hist.max_count as f64).sqrt();
        let y = h - (norm * (h - 6.0)).clamp(0.0, h - 2.0);
        out.push_str(&format!(" L {i} {}", num(y)));
    }
    out.push_str(&format!(" L {} {} Z", num(w - 1.0), num(h)));
    out
}

fn num(v: f64) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" { "0".into() } else { s.to_string() }
}

/// The EXIF fields shown in the info pane, already formatted like MetadataExtractor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExifSummary {
    pub camera_make: Option<String>,
    pub camera_model: Option<String>,
    pub lens_model: Option<String>,
    pub exposure_time: Option<String>,
    pub f_number: Option<String>,
    pub iso: Option<String>,
    pub focal_length: Option<String>,
    pub date_taken: Option<String>,
}

/// The six text lines of the info pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoLines {
    pub file_name: String,
    pub dimensions: String,
    pub size: String,
    pub format: String,
    pub camera: String,
    pub exif: String,
}

/// `Math.Round(w · h / 1e6, 2)`.
pub fn megapixels(width: u32, height: u32) -> f64 {
    round_digits(width as f64 * height as f64 / 1_000_000.0, 2)
}

/// Legacy `UpdateInfoPane`. `current` is the size of the image as edited (equal to the decoded
/// size until the edit pipeline changes it); megapixels use the decoded size, as before.
pub fn info_lines(img: &DecodedImage, current: (u32, u32), exif: &ExifSummary, nf: &NumberFormat) -> InfoLines {
    let file_name = img.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mp = dotnet_double(megapixels(img.width, img.height), nf);
    let dpi = dotnet_double(round_digits(img.dpi.0, 1), nf);
    let present = |s: &Option<String>| s.as_deref().filter(|v| !v.trim().is_empty()).map(str::to_string);

    let camera: Vec<String> = [&exif.camera_make, &exif.camera_model, &exif.lens_model].into_iter().filter_map(present).collect();
    let iso = exif.iso.as_ref().map(|i| format!("ISO {i}"));
    let exposure: Vec<String> = [&exif.f_number, &exif.exposure_time, &iso, &exif.focal_length, &exif.date_taken]
        .into_iter()
        .filter_map(present)
        .collect();

    InfoLines {
        file_name,
        dimensions: format!("Dimensions: {} × {} px ({mp} MP)", current.0, current.1),
        size: format!("Size: {} ({} bytes)", format_file_size(img.file_size, nf), format_count(img.file_size, nf)),
        format: format!("Format: {} • {}-bit • {dpi} DPI", img.format_name, img.bit_depth),
        camera: if camera.is_empty() { "Camera: —".into() } else { format!("Camera: {}", camera.join(" ")) },
        exif: if exposure.is_empty() { "EXIF: —".into() } else { format!("EXIF: {}", exposure.join(" • ")) },
    }
}

// ---------------------------------------------------------------------------------------------
// EXIF reading

/// A tag value reduced to what the descriptions need.
#[derive(Debug, Clone, PartialEq)]
enum TagValue {
    Text(String),
    Rational(i64, i64),
    Int(i64),
}

const TAG_MAKE: u16 = 0x010F;
const TAG_MODEL: u16 = 0x0110;
const TAG_DATE_TIME: u16 = 0x0132;
const TAG_EXIF_IFD: u16 = 0x8769;
const TAG_EXPOSURE_TIME: u16 = 0x829A;
const TAG_F_NUMBER: u16 = 0x829D;
const TAG_ISO: u16 = 0x8827;
const TAG_DATE_TIME_ORIGINAL: u16 = 0x9003;
const TAG_FOCAL_LENGTH: u16 = 0x920A;
const TAG_LENS_MODEL: u16 = 0xA434;

const IFD0_TAGS: [u16; 3] = [TAG_MAKE, TAG_MODEL, TAG_DATE_TIME];
const EXIF_TAGS: [u16; 6] = [TAG_EXPOSURE_TIME, TAG_F_NUMBER, TAG_ISO, TAG_DATE_TIME_ORIGINAL, TAG_FOCAL_LENGTH, TAG_LENS_MODEL];

#[derive(Debug, Default)]
struct Tags {
    ifd0: Vec<(u16, TagValue)>,
    exif: Vec<(u16, TagValue)>,
}

impl Tags {
    fn ifd0(&self, tag: u16) -> Option<&TagValue> {
        self.ifd0.iter().find(|(t, _)| *t == tag).map(|(_, v)| v)
    }
    fn exif(&self, tag: u16) -> Option<&TagValue> {
        self.exif.iter().find(|(t, _)| *t == tag).map(|(_, v)| v)
    }
}

/// Reads the info-pane EXIF fields. Never fails: files without EXIF give an empty summary.
pub fn read_exif(path: &Path) -> ExifSummary {
    read_exif_with(path, NumberFormat::current())
}

/// [`read_exif`] with an explicit number format (decimal separator of `0.25 sec`, `f/2.8`).
pub fn read_exif_with(path: &Path, nf: &NumberFormat) -> ExifSummary {
    let tags = crate::logging::catch_panic(|| read_tags(path)).ok().flatten().unwrap_or_default();
    summarize(&tags, nf)
}

fn summarize(tags: &Tags, nf: &NumberFormat) -> ExifSummary {
    ExifSummary {
        camera_make: tags.ifd0(TAG_MAKE).map(|v| text_of(v, nf)),
        camera_model: tags.ifd0(TAG_MODEL).map(|v| text_of(v, nf)),
        lens_model: tags.exif(TAG_LENS_MODEL).map(|v| text_of(v, nf)),
        exposure_time: tags.exif(TAG_EXPOSURE_TIME).map(|v| format!("{} sec", text_of(v, nf))),
        f_number: tags
            .exif(TAG_F_NUMBER)
            .and_then(rational_of)
            .map(|(n, d)| format!("f/{}", dotnet_custom_fixed(to_double(n, d), 1, true, nf))),
        iso: tags.exif(TAG_ISO).and_then(int_of).map(|i| i.to_string()),
        focal_length: tags
            .exif(TAG_FOCAL_LENGTH)
            .and_then(rational_of)
            .map(|(n, d)| format!("{} mm", dotnet_custom_fixed(to_double(n, d), 1, false, nf))),
        date_taken: tags
            .exif(TAG_DATE_TIME_ORIGINAL)
            .or_else(|| tags.ifd0(TAG_DATE_TIME))
            .map(|v| text_of(v, nf)),
    }
}

/// `Directory.GetString`: strings as stored, rationals via `ToSimpleString(allowDecimal: true)`.
fn text_of(v: &TagValue, nf: &NumberFormat) -> String {
    match v {
        TagValue::Text(s) => s.clone(),
        TagValue::Int(i) => i.to_string(),
        TagValue::Rational(n, d) => rational_simple_string(*n, *d, nf),
    }
}

fn rational_of(v: &TagValue) -> Option<(i64, i64)> {
    match v {
        TagValue::Rational(n, d) => Some((*n, *d)),
        TagValue::Int(i) => Some((*i, 1)),
        TagValue::Text(_) => None,
    }
}

fn int_of(v: &TagValue) -> Option<i64> {
    match v {
        TagValue::Int(i) => Some(*i),
        TagValue::Rational(n, d) => (*d != 0).then(|| to_double(*n, *d) as i64),
        TagValue::Text(s) => s.trim().parse().ok(),
    }
}

fn to_double(n: i64, d: i64) -> f64 {
    if n == 0 { 0.0 } else { n as f64 / d as f64 }
}

/// MetadataExtractor `Rational.ToSimpleString(allowDecimal: true)`.
fn rational_simple_string(n: i64, d: i64, nf: &NumberFormat) -> String {
    if d == 0 && n != 0 {
        return format!("{n}/{d}");
    }
    let is_integer = d == 1 || (d != 0 && n % d == 0) || (d == 0 && n == 0);
    if is_integer {
        return (to_double(n, d) as i32).to_string();
    }
    if n != 1 && d % n == 0 {
        return rational_simple_string(1, d / n, nf);
    }
    let g = gcd(n, d);
    let (sn, sd) = (n / g, d / g);
    let decimal = dotnet_double(to_double(sn, sd), nf);
    if decimal.chars().count() < 5 {
        return decimal;
    }
    format!("{sn}/{sd}")
}

fn gcd(a: i64, b: i64) -> i64 {
    let (mut a, mut b) = (a.unsigned_abs(), b.unsigned_abs());
    while a != 0 && b != 0 {
        if a > b { a %= b } else { b %= a }
    }
    (if a == 0 { b } else { a }).max(1) as i64
}

fn read_tags(path: &Path) -> Option<Tags> {
    let mut file = File::open(path).ok()?;
    let mut head = [0u8; 64];
    let n = read_up_to(&mut file, &mut head)?;
    let head = &head[..n];
    file.seek(SeekFrom::Start(0)).ok()?;

    if head.starts_with(b"FUJIFILMCCD-RAW") {
        return raf_tags(&mut file);
    }
    if head.len() >= 12 && &head[4..8] == b"ftyp" && &head[8..12] == b"crx " {
        return cr3_tags(&mut file);
    }
    if head.starts_with(b"8BPS") {
        return psd_tags(&mut file);
    }
    if tiff_byte_order(head).is_some() {
        return tiff_tags(&mut file, 0, false);
    }
    container_tags(&mut BufReader::new(file))
}

fn read_up_to(r: &mut impl Read, buf: &mut [u8]) -> Option<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match r.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(k) => filled += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    Some(filled)
}

/// JPEG, PNG, WebP and HEIF/AVIF through kamadak-exif's container readers.
fn container_tags<R: std::io::BufRead + Seek>(reader: &mut R) -> Option<Tags> {
    let exif = exif::Reader::new()
        .continue_on_error(true)
        .read_from_container(reader)
        .or_else(|e| e.distill_partial_result(|_| {}))
        .ok()?;
    let mut tags = Tags::default();
    for field in exif.fields() {
        if field.ifd_num != exif::In::PRIMARY {
            continue;
        }
        let number = field.tag.number();
        let target = match field.tag.context() {
            exif::Context::Tiff if IFD0_TAGS.contains(&number) => &mut tags.ifd0,
            exif::Context::Exif if EXIF_TAGS.contains(&number) => &mut tags.exif,
            _ => continue,
        };
        if let Some(v) = convert_value(&field.value) {
            target.push((number, v));
        }
    }
    Some(tags)
}

fn convert_value(v: &exif::Value) -> Option<TagValue> {
    use exif::Value as V;
    Some(match v {
        V::Ascii(parts) => TagValue::Text(String::from_utf8_lossy(parts.first().map_or(&[][..], |p| p.as_slice())).into_owned()),
        V::Rational(r) => r.first().map(|r| TagValue::Rational(r.num as i64, r.denom as i64))?,
        V::SRational(r) => r.first().map(|r| TagValue::Rational(r.num as i64, r.denom as i64))?,
        V::Short(x) => TagValue::Int(*x.first()? as i64),
        V::Long(x) => TagValue::Int(*x.first()? as i64),
        V::Byte(x) => TagValue::Int(*x.first()? as i64),
        V::SShort(x) => TagValue::Int(*x.first()? as i64),
        V::SLong(x) => TagValue::Int(*x.first()? as i64),
        V::SByte(x) => TagValue::Int(*x.first()? as i64),
        _ => return None,
    })
}

/// `II`/`MM` plus the TIFF magic or a camera variant of it (ORF `RO`/`RS`, RW2 `U`).
fn tiff_byte_order(head: &[u8]) -> Option<bool> {
    let le = match head.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let m = head.get(2..4)?;
    let magic = if le { u16::from_le_bytes([m[0], m[1]]) } else { u16::from_be_bytes([m[0], m[1]]) };
    matches!(magic, 42 | 0x4F52 | 0x5352 | 0x55).then_some(le)
}

/// Minimal seek-based TIFF walker: IFD0 (Make, Model, DateTime) and the Exif IFD. Reads only
/// the entries it needs, so multi-hundred-megabyte TIFFs and RAWs cost a few small reads.
/// `exif_in_ifd0` is for Canon CR3 `CMT2` blocks, whose first IFD holds the Exif tags.
fn tiff_tags<R: Read + Seek>(r: &mut R, base: u64, exif_in_ifd0: bool) -> Option<Tags> {
    let mut head = [0u8; 8];
    r.seek(SeekFrom::Start(base)).ok()?;
    r.read_exact(&mut head).ok()?;
    let le = tiff_byte_order(&head)?;
    let u32_at = |b: &[u8]| if le { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) };
    let ifd0 = u32_at(&head[4..8]) as u64;
    let mut tags = Tags::default();
    let first = read_ifd(r, base, ifd0, le)?;
    if exif_in_ifd0 {
        tags.exif = pick(r, base, le, &first, &EXIF_TAGS);
        return Some(tags);
    }
    tags.ifd0 = pick(r, base, le, &first, &IFD0_TAGS);
    if let Some(entry) = first.iter().find(|e| e.tag == TAG_EXIF_IFD)
        && let Some(TagValue::Int(offset)) = entry_value(r, base, le, entry)
        && let Ok(offset) = u64::try_from(offset)
        && let Some(exif_ifd) = read_ifd(r, base, offset, le)
    {
        tags.exif = pick(r, base, le, &exif_ifd, &EXIF_TAGS);
    }
    // Panasonic RW2/RAW (magic 0x55) keep ISO in IFD0 tag 0x0017; MetadataExtractor found the
    // same value in the embedded JPEG's Exif.
    let panasonic = head[2..4] == [0x55, 0] || head[2..4] == [0, 0x55];
    if panasonic
        && tags.exif(TAG_ISO).is_none()
        && let Some(iso) = pick(r, base, le, &first, &[0x0017]).pop()
    {
        tags.exif.push((TAG_ISO, iso.1));
    }
    Some(tags)
}

struct Entry {
    tag: u16,
    kind: u16,
    count: u32,
    raw: [u8; 4],
}

fn read_ifd<R: Read + Seek>(r: &mut R, base: u64, offset: u64, le: bool) -> Option<Vec<Entry>> {
    r.seek(SeekFrom::Start(base.checked_add(offset)?)).ok()?;
    let mut n = [0u8; 2];
    r.read_exact(&mut n).ok()?;
    let count = if le { u16::from_le_bytes(n) } else { u16::from_be_bytes(n) } as usize;
    if count == 0 || count > 4096 {
        return None;
    }
    let mut buf = vec![0u8; count * 12];
    r.read_exact(&mut buf).ok()?;
    let u16_at = |b: &[u8]| if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) };
    let u32_at = |b: &[u8]| if le { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) };
    Some(
        buf.as_chunks::<12>()
            .0
            .iter()
            .map(|e| Entry { tag: u16_at(&e[0..2]), kind: u16_at(&e[2..4]), count: u32_at(&e[4..8]), raw: [e[8], e[9], e[10], e[11]] })
            .collect(),
    )
}

fn pick<R: Read + Seek>(r: &mut R, base: u64, le: bool, entries: &[Entry], wanted: &[u16]) -> Vec<(u16, TagValue)> {
    entries
        .iter()
        .filter(|e| wanted.contains(&e.tag))
        .filter_map(|e| entry_value(r, base, le, e).map(|v| (e.tag, v)))
        .collect()
}

fn entry_value<R: Read + Seek>(r: &mut R, base: u64, le: bool, e: &Entry) -> Option<TagValue> {
    let unit = match e.kind {
        1 | 2 | 6 | 7 => 1,
        3 | 8 => 2,
        4 | 9 | 13 => 4,
        5 | 10 => 8,
        _ => return None,
    };
    let len = (unit * e.count as usize).min(if e.kind == 2 { 4096 } else { 8 * 16 });
    if len == 0 {
        return (e.kind == 2).then(|| TagValue::Text(String::new()));
    }
    let data = if unit * e.count as usize <= 4 {
        e.raw[..len].to_vec()
    } else {
        let offset = if le { u32::from_le_bytes(e.raw) } else { u32::from_be_bytes(e.raw) } as u64;
        let mut buf = vec![0u8; len];
        r.seek(SeekFrom::Start(base.checked_add(offset)?)).ok()?;
        r.read_exact(&mut buf).ok()?;
        buf
    };
    let u16_at = |b: &[u8]| if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) };
    let u32_at = |b: &[u8]| if le { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) };
    Some(match e.kind {
        2 => {
            let end = data.iter().position(|&b| b == 0).unwrap_or(data.len());
            TagValue::Text(String::from_utf8_lossy(&data[..end]).into_owned())
        }
        1 | 7 => TagValue::Int(data[0] as i64),
        6 => TagValue::Int(data[0] as i8 as i64),
        3 => TagValue::Int(u16_at(&data) as i64),
        8 => TagValue::Int(u16_at(&data) as i16 as i64),
        4 | 13 => TagValue::Int(u32_at(&data) as i64),
        9 => TagValue::Int(u32_at(&data) as i32 as i64),
        5 => TagValue::Rational(u32_at(&data[0..4]) as i64, u32_at(&data[4..8]) as i64),
        10 => TagValue::Rational(u32_at(&data[0..4]) as i32 as i64, u32_at(&data[4..8]) as i32 as i64),
        _ => return None,
    })
}

/// Fujifilm RAF: the EXIF of the embedded JPEG (what MetadataExtractor reported too).
fn raf_tags(file: &mut File) -> Option<Tags> {
    let mut head = [0u8; 92];
    file.read_exact(&mut head).ok()?;
    let be = |o: usize| u32::from_be_bytes([head[o], head[o + 1], head[o + 2], head[o + 3]]) as u64;
    let (offset, len) = (be(84), be(88));
    if !(4..=64 << 20).contains(&len) {
        return None;
    }
    let mut jpeg = vec![0u8; len as usize];
    file.seek(SeekFrom::Start(offset)).ok()?;
    file.read_exact(&mut jpeg).ok()?;
    container_tags(&mut Cursor::new(jpeg))
}

/// Canon CR3: `moov/uuid(85c0b687-820f-11e0-8111-f4ce462b6a48)/CMT1` (IFD0) and `CMT2` (Exif).
fn cr3_tags(file: &mut File) -> Option<Tags> {
    const CANON: [u8; 16] = [0x85, 0xc0, 0xb6, 0x87, 0x82, 0x0f, 0x11, 0xe0, 0x81, 0x11, 0xf4, 0xce, 0x46, 0x2b, 0x6a, 0x48];
    let file_len = file.metadata().ok()?.len();
    let mut pos = 0u64;
    let moov = loop {
        let (kind, start, end) = box_at(file, pos, file_len)?;
        if &kind == b"moov" {
            if end - start > 32 << 20 {
                return None;
            }
            let mut buf = vec![0u8; (end - start) as usize];
            file.seek(SeekFrom::Start(start)).ok()?;
            file.read_exact(&mut buf).ok()?;
            break buf;
        }
        pos = end;
    };
    let mut cursor = Cursor::new(moov);
    let len = cursor.get_ref().len() as u64;
    let mut pos = 0u64;
    let canon = loop {
        let (kind, start, end) = box_at(&mut cursor, pos, len)?;
        if &kind == b"uuid" && cursor.get_ref().get(start as usize..start as usize + 16) == Some(&CANON[..]) {
            break (start + 16, end);
        }
        pos = end;
    };
    let mut tags = Tags::default();
    let mut pos = canon.0;
    while pos < canon.1 {
        let Some((kind, start, end)) = box_at(&mut cursor, pos, canon.1) else { break };
        match &kind {
            b"CMT1" => tags.ifd0 = tiff_tags(&mut cursor, start, false).map(|t| t.ifd0).unwrap_or_default(),
            b"CMT2" => tags.exif = tiff_tags(&mut cursor, start, true).map(|t| t.exif).unwrap_or_default(),
            _ => {}
        }
        pos = end;
    }
    Some(tags)
}

/// ISO-BMFF box header at `pos`: (type, payload start, box end).
fn box_at<R: Read + Seek>(r: &mut R, pos: u64, limit: u64) -> Option<([u8; 4], u64, u64)> {
    if pos.checked_add(8)? > limit {
        return None;
    }
    let mut h = [0u8; 8];
    r.seek(SeekFrom::Start(pos)).ok()?;
    r.read_exact(&mut h).ok()?;
    let size = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as u64;
    let kind = [h[4], h[5], h[6], h[7]];
    let (start, end) = match size {
        0 => (pos + 8, limit),
        1 => {
            let mut l = [0u8; 8];
            r.read_exact(&mut l).ok()?;
            (pos + 16, pos.checked_add(u64::from_be_bytes(l))?)
        }
        s => (pos + 8, pos + s),
    };
    (end >= start && end <= limit).then_some((kind, start, end))
}

/// Photoshop: image resource 0x0422 ("EXIF data 1") holds a TIFF block.
fn psd_tags(file: &mut File) -> Option<Tags> {
    let mut reader = BufReader::new(file);
    let mut head = [0u8; 26];
    reader.read_exact(&mut head).ok()?;
    let mut len4 = [0u8; 4];
    reader.read_exact(&mut len4).ok()?;
    reader.seek(SeekFrom::Current(u32::from_be_bytes(len4) as i64)).ok()?;
    reader.read_exact(&mut len4).ok()?;
    let resources_len = u32::from_be_bytes(len4) as u64;
    let start = reader.stream_position().ok()?;
    let end = start + resources_len;
    let mut pos = start;
    while pos + 12 <= end {
        reader.seek(SeekFrom::Start(pos)).ok()?;
        let mut sig = [0u8; 6];
        reader.read_exact(&mut sig).ok()?;
        if &sig[..4] != b"8BIM" {
            return None;
        }
        let id = u16::from_be_bytes([sig[4], sig[5]]);
        let mut name_len = [0u8; 1];
        reader.read_exact(&mut name_len).ok()?;
        let name_total = (1 + name_len[0] as u64 + 1) & !1;
        reader.seek(SeekFrom::Start(pos + 6 + name_total)).ok()?;
        reader.read_exact(&mut len4).ok()?;
        let size = u32::from_be_bytes(len4) as u64;
        let data_start = pos + 6 + name_total + 4;
        if id == 0x0422 {
            if size > 16 << 20 {
                return None;
            }
            let mut blob = vec![0u8; size as usize];
            reader.seek(SeekFrom::Start(data_start)).ok()?;
            reader.read_exact(&mut blob).ok()?;
            return tiff_tags(&mut Cursor::new(blob), 0, false);
        }
        pos = data_start + ((size + 1) & !1);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::decoder::Frame;
    use crate::image::registry::ImageFormat;
    use std::path::PathBuf;
    use std::sync::Arc;

    fn us() -> NumberFormat {
        NumberFormat::en_us()
    }

    #[test]
    fn damaged_tiff_and_bmff_structures_are_rejected_without_panicking() {
        use std::io::Cursor;
        // A two- or three-byte file that starts like a TIFF.
        assert_eq!(tiff_byte_order(b"II"), None);
        assert_eq!(tiff_byte_order(b"MM\0"), None);
        // An ISO-BMFF box (at offset 8) claiming a 64-bit size that runs past the end of the address space.
        let mut huge_box = vec![0u8; 8];
        huge_box.extend_from_slice(&[0, 0, 0, 1, b'f', b'r', b'e', b'e']);
        huge_box.extend_from_slice(&u64::MAX.to_be_bytes());
        assert_eq!(box_at(&mut Cursor::new(&huge_box), 8, 1 << 20), None);
        // An IFD offset that overflows when added to the TIFF block's position.
        assert!(read_ifd(&mut Cursor::new([0u8; 16]), u64::MAX - 4, 8, true).is_none());
        // A signed (SLONG) Exif IFD pointer of -8 in a TIFF block at offset 16 (as in a CR3 file).
        let mut tiff = vec![0u8; 16];
        tiff.extend_from_slice(b"II\x2a\x00\x08\x00\x00\x00");
        tiff.extend_from_slice(&1u16.to_le_bytes());
        tiff.extend_from_slice(&TAG_EXIF_IFD.to_le_bytes());
        tiff.extend_from_slice(&9u16.to_le_bytes());
        tiff.extend_from_slice(&1u32.to_le_bytes());
        tiff.extend_from_slice(&(-8i32).to_le_bytes());
        tiff.extend_from_slice(&0u32.to_le_bytes());
        let tags = tiff_tags(&mut Cursor::new(&tiff), 16, false).expect("IFD0 is readable");
        assert!(tags.exif.is_empty());
    }

    fn sample(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/format_compatibility/samples").join(name)
    }

    fn decoded(w: u32, h: u32, bytes: u64, dpi: f64) -> DecodedImage {
        DecodedImage {
            path: PathBuf::from(r"C:\pics\sample-capture.png"),
            format: ImageFormat::Png,
            format_name: "PNG".into(),
            width: w,
            height: h,
            bit_depth: 32,
            dpi: (dpi, dpi),
            file_size: bytes,
            frames: vec![Frame { image: Arc::new(::image::RgbaImage::new(1, 1)), delay_ms: 0 }],
            is_animated: false,
            is_preview: false,
        }
    }

    #[test]
    fn megapixels_round() {
        assert_eq!(megapixels(640, 380), 0.24);
        assert_eq!(megapixels(4000, 3000), 12.0);
    }

    #[test]
    fn histogram_counts_and_max() {
        let red = [255u8, 0, 0, 255].repeat(4);
        let h = histogram_from_rgba(&red, 2, 2, false);
        assert_eq!(h.red[255], 4);
        assert_eq!(h.green[0], 4);
        assert_eq!(h.blue[0], 4);
        assert_eq!(h.luminance[76], 4); // (int)(0.299 * 255) = 76
        assert_eq!(h.max_count, 4);
    }

    #[test]
    fn histogram_samples_large_images() {
        let (w, ht) = (4000u32, 4000u32);
        let px = vec![10u8; (w * ht * 4) as usize];
        let h = histogram_from_rgba(&px, w, ht, false);
        // step 7 → ceil(4000 / 7) = 572 samples per axis.
        assert_eq!(h.red[10], 572 * 572);
    }

    #[test]
    fn histogram_premultiplies_like_the_wic_preview() {
        let px = [200u8, 100, 50, 0, 200, 100, 50, 255];
        let straight = histogram_from_rgba(&px, 2, 1, false);
        let premul = histogram_from_rgba(&px, 2, 1, true);
        assert_eq!(straight.red[200], 2);
        assert_eq!((premul.red[200], premul.red[0]), (1, 1));
    }

    #[test]
    fn empty_histogram_has_max_one() {
        let h = histogram_from_rgba(&[], 0, 0, false);
        assert_eq!(h.max_count, 1);
    }

    #[test]
    fn histogram_path_shape() {
        let mut h = histogram_from_rgba(&[0, 0, 0, 255], 1, 1, false);
        h.luminance[128] = 1;
        let path = histogram_path(&h, 256.0, 96.0);
        assert!(path.starts_with("M 0 96 L 0 6 L 1 96"), "{path}");
        assert!(path.contains(" L 128 6 "));
        assert!(path.ends_with(" L 255 96 L 255 96 Z"), "{path}");
        let quarter = Histogram { max_count: 4, ..h.clone() };
        let mut quarter = quarter;
        quarter.luminance = [0; 256];
        quarter.luminance[0] = 1;
        // sqrt(1/4) · 90 = 45 → y = 51.
        assert!(histogram_path(&quarter, 256.0, 96.0).starts_with("M 0 96 L 0 51 "));
    }

    #[test]
    fn rational_descriptions() {
        let s = |n, d| rational_simple_string(n, d, &us());
        assert_eq!(s(1, 60), "1/60");
        assert_eq!(s(1, 4), "0.25");
        assert_eq!(s(1, 8), "1/8");
        assert_eq!(s(10, 300), "1/30");
        assert_eq!(s(10, 1), "10");
        assert_eq!(s(20, 10), "2");
        assert_eq!(s(13, 10), "1.3");
        assert_eq!(s(2, 3), "2/3");
        assert_eq!(s(0, 0), "0");
        assert_eq!(s(5, 0), "5/0");
    }

    #[test]
    fn exif_fixture_descriptions() {
        let e = read_exif_with(&sample("exif_camera.jpg"), &us());
        assert_eq!(e.camera_make.as_deref(), Some("PViewerCam"));
        assert_eq!(e.camera_model.as_deref(), Some("Test 1"));
        assert_eq!(e.lens_model.as_deref(), Some("50mm Lens"));
        assert_eq!(e.f_number.as_deref(), Some("f/2.8"));
        assert_eq!(e.exposure_time.as_deref(), Some("1/60 sec"));
        assert_eq!(e.iso.as_deref(), Some("100"));
        assert_eq!(e.focal_length.as_deref(), Some("4.2 mm"));
        assert_eq!(e.date_taken.as_deref(), Some("2024:05:01 12:34:56"));
    }

    #[test]
    fn files_without_exif_give_empty_summary() {
        for name in ["sample_01.jpg", "png16.png", "sample_03.webp", "sample_heic.heic", "sample_jxl.jxl", "sample_tiff.tiff", "sample_psd.psd"] {
            assert_eq!(read_exif_with(&sample(name), &us()), ExifSummary::default(), "{name}");
        }
        assert_eq!(read_exif_with(Path::new("Z:/does/not/exist.jpg"), &us()), ExifSummary::default());
    }

    #[test]
    fn tiff_walker_reads_ifd0_and_exif_ifd() {
        // Big-endian TIFF: IFD0 {Make "Cam", ExifIFD → IFD at 50}, Exif IFD {FNumber 56/10}.
        let mut t = Vec::new();
        t.extend_from_slice(b"MM\0\x2A\0\0\0\x08");
        t.extend_from_slice(&2u16.to_be_bytes());
        t.extend_from_slice(&[0x01, 0x0F, 0, 2, 0, 0, 0, 4]);
        t.extend_from_slice(b"Cam\0");
        t.extend_from_slice(&[0x87, 0x69, 0, 4, 0, 0, 0, 1]);
        t.extend_from_slice(&38u32.to_be_bytes());
        t.extend_from_slice(&0u32.to_be_bytes());
        assert_eq!(t.len(), 38);
        t.extend_from_slice(&1u16.to_be_bytes());
        t.extend_from_slice(&[0x82, 0x9D, 0, 5, 0, 0, 0, 1]);
        t.extend_from_slice(&56u32.to_be_bytes());
        t.extend_from_slice(&0u32.to_be_bytes());
        t.extend_from_slice(&56u32.to_be_bytes());
        t.extend_from_slice(&10u32.to_be_bytes());
        let tags = tiff_tags(&mut Cursor::new(t), 0, false).unwrap();
        let e = summarize(&tags, &us());
        assert_eq!(e.camera_make.as_deref(), Some("Cam"));
        assert_eq!(e.f_number.as_deref(), Some("f/5.6"));
    }

    #[test]
    fn info_lines_without_exif() {
        let img = decoded(640, 380, 49971, 96.0);
        let lines = info_lines(&img, (640, 380), &ExifSummary::default(), &us());
        assert_eq!(lines.file_name, "sample-capture.png");
        assert_eq!(lines.dimensions, "Dimensions: 640 × 380 px (0.24 MP)");
        assert_eq!(lines.size, "Size: 48.8 KB (49,971 bytes)");
        assert_eq!(lines.format, "Format: PNG • 32-bit • 96 DPI");
        assert_eq!(lines.camera, "Camera: —");
        assert_eq!(lines.exif, "EXIF: —");
    }

    #[test]
    fn info_lines_with_exif() {
        let img = decoded(264, 176, 1_234_567, 72.0);
        let exif = ExifSummary {
            camera_make: Some("OLYMPUS IMAGING CORP.  ".into()),
            camera_model: Some("E-420           ".into()),
            lens_model: Some("   ".into()),
            f_number: Some("f/9.0".into()),
            exposure_time: Some("1/500 sec".into()),
            iso: Some("100".into()),
            focal_length: Some("14 mm".into()),
            date_taken: None,
        };
        let lines = info_lines(&img, (264, 176), &exif, &us());
        assert_eq!(lines.size, "Size: 1.18 MB (1,234,567 bytes)");
        assert_eq!(lines.format, "Format: PNG • 32-bit • 72 DPI");
        assert_eq!(lines.camera, "Camera: OLYMPUS IMAGING CORP.   E-420           ");
        assert_eq!(lines.exif, "EXIF: f/9.0 • 1/500 sec • ISO 100 • 14 mm");
    }
}
