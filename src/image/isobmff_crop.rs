//! Metadata-level lossless cropping for ISO Base Media File Format (ISOBMFF) containers
//! used by HEIF/HEIC (`.heic`, `.heif`) and AVIF (`.avif`).
//!
//! Injects or updates the `'clap'` (Clean Aperture Box) property without touching the
//! coded bitstream.

use std::path::Path;

const FTYP: &[u8; 4] = b"ftyp";
const META: &[u8; 4] = b"meta";
const IPRP: &[u8; 4] = b"iprp";
const IPCO: &[u8; 4] = b"ipco";
const CLAP: &[u8; 4] = b"clap";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IsoBmffCropResult {
    pub file_bytes: Vec<u8>,
    pub clean_width: u32,
    pub clean_height: u32,
    pub horiz_offset: i32,
    pub vert_offset: i32,
    pub format_name: &'static str,
}

pub fn is_isobmff_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ["heic", "heif", "avif"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

pub fn is_isobmff_bytes(data: &[u8]) -> bool {
    data.len() >= 12 && &data[4..8] == FTYP
}

/// Builds a standard 40-byte ISOBMFF Clean Aperture Box (`'clap'`).
pub fn build_clap_box(clean_w: u32, clean_h: u32, horiz_off: i32, vert_off: i32) -> [u8; 40] {
    let mut b = [0u8; 40];
    b[0..4].copy_from_slice(&40u32.to_be_bytes());
    b[4..8].copy_from_slice(CLAP);
    b[8..12].copy_from_slice(&clean_w.max(1).to_be_bytes());
    b[12..16].copy_from_slice(&1u32.to_be_bytes());
    b[16..20].copy_from_slice(&clean_h.max(1).to_be_bytes());
    b[20..24].copy_from_slice(&1u32.to_be_bytes());
    b[24..28].copy_from_slice(&horiz_off.to_be_bytes());
    b[28..32].copy_from_slice(&1u32.to_be_bytes());
    b[32..36].copy_from_slice(&vert_off.to_be_bytes());
    b[36..40].copy_from_slice(&1u32.to_be_bytes());
    b
}

/// Injects or updates a `'clap'` box inside `meta -> iprp -> ipco`.
/// Returns `None` if the container structure is not a standard ISOBMFF layout.
pub fn try_crop_isobmff(
    source_bytes: &[u8],
    crop_x: u32,
    crop_y: u32,
    crop_w: u32,
    crop_h: u32,
    orig_w: u32,
    orig_h: u32,
) -> Option<IsoBmffCropResult> {
    if !is_isobmff_bytes(source_bytes) || orig_w == 0 || orig_h == 0 {
        return None;
    }

    let clean_w = crop_w.clamp(1, orig_w);
    let clean_h = crop_h.clamp(1, orig_h);
    let horiz_off = ((crop_x as f64 + clean_w as f64 / 2.0) - (orig_w as f64 / 2.0)).round() as i32;
    let vert_off = ((crop_y as f64 + clean_h as f64 / 2.0) - (orig_h as f64 / 2.0)).round() as i32;
    let clap_box = build_clap_box(clean_w, clean_h, horiz_off, vert_off);

    let meta_off = find_box_offset(source_bytes, META, 0, source_bytes.len())?;
    let meta_size = read_u32_be(source_bytes, meta_off)? as usize;
    if meta_size <= 12 || meta_off.checked_add(meta_size)? > source_bytes.len() {
        return None;
    }
    // `meta` is a FullBox (4-byte version+flags after 8-byte header), so children start at +12,
    // though some files omit it; search from +12 first, then +8 for legacy compatibility.
    let iprp_off = find_box_offset(source_bytes, IPRP, meta_off + 12, meta_off + meta_size)
        .or_else(|| find_box_offset(source_bytes, IPRP, meta_off + 8, meta_off + meta_size))?;
    let iprp_size = read_u32_be(source_bytes, iprp_off)? as usize;
    if iprp_size <= 8 || iprp_off.checked_add(iprp_size)? > source_bytes.len() {
        return None;
    }

    let ipco_off = find_box_offset(source_bytes, IPCO, iprp_off + 8, iprp_off + iprp_size)?;
    let ipco_size = read_u32_be(source_bytes, ipco_off)? as usize;
    if ipco_size < 8 || ipco_off.checked_add(ipco_size)? > source_bytes.len() {
        return None;
    }

    let existing_clap = find_box_offset(source_bytes, CLAP, ipco_off + 8, ipco_off + ipco_size);
    let mut new_bytes;

    if let Some(clap_off) = existing_clap {
        if clap_off + 40 > source_bytes.len() {
            return None;
        }
        new_bytes = source_bytes.to_vec();
        new_bytes[clap_off..clap_off + 40].copy_from_slice(&clap_box);
    } else {
        let insert_pos = ipco_off + ipco_size;
        new_bytes = Vec::with_capacity(source_bytes.len() + clap_box.len());
        new_bytes.extend_from_slice(&source_bytes[..insert_pos]);
        new_bytes.extend_from_slice(&clap_box);
        new_bytes.extend_from_slice(&source_bytes[insert_pos..]);

        let add = clap_box.len() as u32;
        write_u32_be(&mut new_bytes, ipco_off, (ipco_size as u32).checked_add(add)?);
        write_u32_be(&mut new_bytes, iprp_off, (iprp_size as u32).checked_add(add)?);
        write_u32_be(&mut new_bytes, meta_off, (meta_size as u32).checked_add(add)?);
    }

    let format_name = if source_bytes.get(8..12) == Some(b"avif") { "AVIF" } else { "HEIC" };
    Some(IsoBmffCropResult {
        file_bytes: new_bytes,
        clean_width: clean_w,
        clean_height: clean_h,
        horiz_offset: horiz_off,
        vert_offset: vert_off,
        format_name,
    })
}

fn read_u32_be(data: &[u8], off: usize) -> Option<u32> {
    let s = data.get(off..off + 4)?;
    Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

fn write_u32_be(data: &mut [u8], off: usize, val: u32) {
    data[off..off + 4].copy_from_slice(&val.to_be_bytes());
}

fn find_box_offset(data: &[u8], fourcc: &[u8; 4], start: usize, end: usize) -> Option<usize> {
    let mut pos = start;
    while pos + 8 <= end && pos + 8 <= data.len() {
        let mut size = read_u32_be(data, pos)? as usize;
        if size == 0 {
            size = end - pos;
        }
        if size < 8 || pos.checked_add(size)? > data.len() {
            break;
        }
        if &data[pos + 4..pos + 8] == fourcc {
            return Some(pos);
        }
        pos += size;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_isobmff(brand: &[u8; 4]) -> Vec<u8> {
        let mut out = Vec::new();
        // ftyp (16 bytes)
        out.extend_from_slice(&16u32.to_be_bytes());
        out.extend_from_slice(b"ftyp");
        out.extend_from_slice(brand);
        out.extend_from_slice(&0u32.to_be_bytes());
        // meta (FullBox: 12 header + iprp (8 header + ipco (8 header))) = 28 bytes
        out.extend_from_slice(&28u32.to_be_bytes());
        out.extend_from_slice(b"meta");
        out.extend_from_slice(&0u32.to_be_bytes()); // version+flags
        out.extend_from_slice(&16u32.to_be_bytes());
        out.extend_from_slice(b"iprp");
        out.extend_from_slice(&8u32.to_be_bytes());
        out.extend_from_slice(b"ipco");
        out
    }

    #[test]
    fn injects_and_updates_clap_box() {
        let src = minimal_isobmff(b"avif");
        let r1 = try_crop_isobmff(&src, 10, 20, 100, 80, 200, 200).unwrap();
        assert_eq!(r1.format_name, "AVIF");
        assert_eq!((r1.clean_width, r1.clean_height), (100, 80));
        assert_eq!(r1.file_bytes.len(), src.len() + 40);

        let r2 = try_crop_isobmff(&r1.file_bytes, 0, 0, 50, 50, 200, 200).unwrap();
        assert_eq!(r2.file_bytes.len(), r1.file_bytes.len(), "existing clap updated in-place");
        assert_eq!((r2.clean_width, r2.clean_height), (50, 50));
    }
}
