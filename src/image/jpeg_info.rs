//! Header-only JPEG inspection (legacy `LosslessJpegService.TryInspectHeader`): size, MCU size
//! and chroma subsampling. The status bar shows ` • JPEG 4:2:0 (MCU 16×16)` for every JPEG.

use std::fs::File;
use std::io::Read;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JpegMcuInfo {
    /// Size with EXIF orientation 5–8 applied (axes swapped).
    pub width: u32,
    pub height: u32,
    pub mcu_width: u32,
    pub mcu_height: u32,
    pub components: u8,
    /// `4:2:0`, `4:2:2`, `4:4:0`, `4:4:4`, `Grayscale (8×8)` or `{h}x{v}`.
    pub subsampling: String,
    pub orientation: u8,
    pub progressive: bool,
}

impl JpegMcuInfo {
    /// Status-bar suffix of an unedited JPEG.
    pub fn status_suffix(&self) -> String {
        format!(" • JPEG {} (MCU {}×{})", self.subsampling, self.mcu_width, self.mcu_height)
    }
}

/// `.jpg`, `.jpeg`, `.jpe`, `.jfif` (case-insensitive).
pub fn is_jpeg_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ["jpg", "jpeg", "jpe", "jfif"].iter().any(|j| e.eq_ignore_ascii_case(j)))
}

/// Legacy `TryInspectFile`: JPEG extensions only; the first 64 KiB, then the whole file when the
/// APP segments are larger than that.
pub fn inspect_file(path: &Path) -> Option<JpegMcuInfo> {
    if !is_jpeg_extension(path) {
        return None;
    }
    let mut head = Vec::with_capacity(65536);
    File::open(path).ok()?.take(65536).read_to_end(&mut head).ok()?;
    inspect_header(&head).or_else(|| {
        let len = std::fs::metadata(path).ok()?.len();
        (len > head.len() as u64 && len < 512 << 20).then(|| std::fs::read(path).ok()).flatten().and_then(|all| inspect_header(&all))
    })
}

/// Walks the markers up to SOS: EXIF orientation from APP1, geometry from SOF0/1/2 (8-bit only).
pub fn inspect_header(bytes: &[u8]) -> Option<JpegMcuInfo> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut pos = 2;
    let mut orientation = 1u8;
    while pos + 1 < bytes.len() {
        if bytes[pos] != 0xFF {
            pos += 1;
            continue;
        }
        while pos < bytes.len() && bytes[pos] == 0xFF {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }
        let marker = bytes[pos];
        pos += 1;
        if marker == 0xD9 || marker == 0xDA {
            break;
        }
        if marker == 0x00 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        if pos + 2 > bytes.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        if seg_len < 2 || pos + seg_len > bytes.len() {
            break;
        }
        let payload = &bytes[pos + 2..pos + seg_len];
        match marker {
            0xE1 => {
                let o = exif_orientation(payload);
                if (1..=8).contains(&o) {
                    orientation = o as u8;
                }
            }
            0xC0..=0xC2 => return sof_info(payload, marker == 0xC2, orientation),
            _ => {}
        }
        pos += seg_len;
    }
    None
}

fn sof_info(p: &[u8], progressive: bool, orientation: u8) -> Option<JpegMcuInfo> {
    if p.len() < 6 || p[0] != 8 {
        return None;
    }
    let height = u16::from_be_bytes([p[1], p[2]]) as u32;
    let width = u16::from_be_bytes([p[3], p[4]]) as u32;
    let n = p[5] as usize;
    if !(1..=4).contains(&n) || p.len() < 6 + n * 3 {
        return None;
    }
    let (mut max_h, mut max_v, mut y_h, mut y_v) = (1u32, 1u32, 1u32, 1u32);
    for i in 0..n {
        let hv = p[6 + i * 3 + 1];
        let (h, v) = ((hv >> 4) as u32 & 0x0F, hv as u32 & 0x0F);
        if h < 1 || v < 1 {
            return None;
        }
        if i == 0 {
            (y_h, y_v) = (h, v);
        }
        max_h = max_h.max(h);
        max_v = max_v.max(v);
    }
    let (mcu_w, mcu_h) = (max_h * 8, max_v * 8);
    let subsampling = if n == 1 {
        "Grayscale (8×8)".to_string()
    } else {
        match (y_h, y_v) {
            (2, 2) => "4:2:0".into(),
            (2, 1) => "4:2:2".into(),
            (1, 2) => "4:4:0".into(),
            (1, 1) => "4:4:4".into(),
            (h, v) => format!("{h}x{v}"),
        }
    };
    let swap = matches!(orientation, 5..=8);
    Some(JpegMcuInfo {
        width: if swap { height } else { width },
        height: if swap { width } else { height },
        mcu_width: if swap { mcu_h } else { mcu_w },
        mcu_height: if swap { mcu_w } else { mcu_h },
        components: n as u8,
        subsampling,
        orientation,
        progressive,
    })
}

/// IFD0 Orientation of an APP1 `Exif\0\0` payload; 1 when absent or unreadable.
fn exif_orientation(app1: &[u8]) -> u16 {
    if app1.len() < 14 || &app1[..6] != b"Exif\0\0" {
        return 1;
    }
    let tiff = &app1[6..];
    let le = match &tiff[..2] {
        b"II" => true,
        b"MM" => false,
        _ => return 1,
    };
    let u16_at = |o: usize| tiff.get(o..o + 2).map(|b| if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) });
    let u32_at = |o: usize| {
        tiff.get(o..o + 4).map(|b| if le { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) })
    };
    let Some(ifd) = u32_at(4).map(|o| o as usize) else { return 1 };
    let Some(count) = u16_at(ifd) else { return 1 };
    let mut entry = ifd + 2;
    for _ in 0..count {
        if entry + 12 > tiff.len() {
            break;
        }
        if u16_at(entry) == Some(0x0112) {
            return u16_at(entry + 8).unwrap_or(1);
        }
        entry += 12;
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/format_compatibility/samples").join(name)
    }

    fn jpeg(sampling: &[(u8, u8)], w: u16, h: u16, exif_orientation: Option<u16>) -> Vec<u8> {
        let mut v = vec![0xFF, 0xD8];
        if let Some(o) = exif_orientation {
            let mut tiff = b"MM\0\x2A\0\0\0\x08".to_vec();
            tiff.extend_from_slice(&1u16.to_be_bytes());
            tiff.extend_from_slice(&[0x01, 0x12, 0, 3, 0, 0, 0, 1]);
            tiff.extend_from_slice(&o.to_be_bytes());
            tiff.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
            let mut app1 = b"Exif\0\0".to_vec();
            app1.extend_from_slice(&tiff);
            v.extend_from_slice(&[0xFF, 0xE1]);
            v.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
            v.extend_from_slice(&app1);
        }
        let mut sof = vec![8];
        sof.extend_from_slice(&h.to_be_bytes());
        sof.extend_from_slice(&w.to_be_bytes());
        sof.push(sampling.len() as u8);
        for (i, (hh, vv)) in sampling.iter().enumerate() {
            sof.extend_from_slice(&[i as u8 + 1, hh << 4 | vv, 0]);
        }
        v.extend_from_slice(&[0xFF, 0xC0]);
        v.extend_from_slice(&((sof.len() + 2) as u16).to_be_bytes());
        v.extend_from_slice(&sof);
        v.extend_from_slice(&[0xFF, 0xDA]);
        v
    }

    #[test]
    fn subsampling_names_and_mcu() {
        let i = inspect_header(&jpeg(&[(2, 2), (1, 1), (1, 1)], 640, 480, None)).unwrap();
        assert_eq!((i.subsampling.as_str(), i.mcu_width, i.mcu_height), ("4:2:0", 16, 16));
        assert_eq!(i.status_suffix(), " • JPEG 4:2:0 (MCU 16×16)");
        let i = inspect_header(&jpeg(&[(2, 1), (1, 1), (1, 1)], 640, 480, None)).unwrap();
        assert_eq!((i.subsampling.as_str(), i.mcu_width, i.mcu_height), ("4:2:2", 16, 8));
        let i = inspect_header(&jpeg(&[(1, 1), (1, 1), (1, 1)], 640, 480, None)).unwrap();
        assert_eq!(i.subsampling, "4:4:4");
        let i = inspect_header(&jpeg(&[(1, 1)], 640, 480, None)).unwrap();
        assert_eq!(i.subsampling, "Grayscale (8×8)");
        let i = inspect_header(&jpeg(&[(4, 1), (1, 1), (1, 1)], 640, 480, None)).unwrap();
        assert_eq!(i.subsampling, "4x1");
    }

    #[test]
    fn orientation_swaps_axes() {
        let i = inspect_header(&jpeg(&[(2, 1), (1, 1), (1, 1)], 640, 480, Some(6))).unwrap();
        assert_eq!((i.width, i.height, i.mcu_width, i.mcu_height, i.orientation), (480, 640, 8, 16, 6));
    }

    #[test]
    fn corpus_files() {
        let i = inspect_file(&sample("sample_01.jpg")).unwrap();
        assert_eq!((i.width, i.height), (320, 240));
        let o = inspect_file(&sample("exif_orientation_6.jpg")).unwrap();
        assert_eq!((o.width, o.height), (200, 300));
        assert!(inspect_file(&sample("sample_02.png")).is_none(), "PNG has no JPEG suffix");
        assert!(inspect_file(&sample("corrupt/png_named.jpg")).is_none(), "a PNG named .jpg");
        assert!(inspect_file(&sample("progressive.jpg")).unwrap().progressive);
    }
}
