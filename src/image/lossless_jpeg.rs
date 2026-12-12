//! True lossless JPEG cropping and orthogonal transformations (90°/180°/270° rotate,
//! horizontal/vertical flip) directly in the quantized DCT coefficient / MCU block domain
//! without IDCT, dequantization, RGB conversion, or re-compression (zero generation loss).

use std::collections::BTreeMap;
use std::fmt;

use crate::image::jpeg_info::{self, JpegMcuInfo};

const MARKER_PREFIX: u8 = 0xFF;
const M_SOI: u8 = 0xD8;
const M_EOI: u8 = 0xD9;
const M_SOS: u8 = 0xDA;
const M_DQT: u8 = 0xDB;
const M_DRI: u8 = 0xDD;
const M_DHT: u8 = 0xC4;
const M_SOF0: u8 = 0xC0;
const M_SOF1: u8 = 0xC1;
const M_SOF2: u8 = 0xC2;
const M_APP1: u8 = 0xE1;

const ZIGZAG_TO_NATURAL: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10,
    17, 24, 32, 25, 18, 11, 4, 5,
    12, 19, 26, 33, 40, 48, 41, 34,
    27, 20, 13, 6, 7, 14, 21, 28,
    35, 42, 49, 56, 57, 50, 43, 36,
    29, 22, 15, 23, 30, 37, 44, 51,
    58, 59, 52, 45, 38, 31, 39, 46,
    53, 60, 61, 54, 47, 55, 62, 63,
];

const NATURAL_TO_ZIGZAG: [u8; 64] = {
    let mut map = [0u8; 64];
    let mut z = 0usize;
    while z < 64 {
        map[ZIGZAG_TO_NATURAL[z] as usize] = z as u8;
        z += 1;
    }
    map
};

// Standard ITU-T T.81 Annex K Huffman tables.
const STD_DC_LUMA_BITS: [u8; 16] = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
const STD_DC_LUMA_VALS: &[u8] = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];

const STD_DC_CHROMA_BITS: [u8; 16] = [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0];
const STD_DC_CHROMA_VALS: &[u8] = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];

const STD_AC_LUMA_BITS: [u8; 16] = [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7d];
const STD_AC_LUMA_VALS: &[u8] = &[
    0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07,
    0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0,
    0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28,
    0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49,
    0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69,
    0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89,
    0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7,
    0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5,
    0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2,
    0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8,
    0xf9, 0xfa,
];

const STD_AC_CHROMA_BITS: [u8; 16] = [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77];
const STD_AC_CHROMA_VALS: &[u8] = &[
    0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71,
    0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33, 0x52, 0xf0,
    0x15, 0x62, 0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17, 0x18, 0x19, 0x1a, 0x26,
    0x27, 0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48,
    0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68,
    0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87,
    0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5,
    0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3,
    0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda,
    0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8,
    0xf9, 0xfa,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LosslessTransform {
    Rotate90Cw,
    Rotate90Ccw,
    Rotate180,
    FlipHorizontal,
    FlipVertical,
}

#[derive(Debug, Clone)]
pub struct LosslessCropResult {
    pub jpeg_bytes: Vec<u8>,
    pub actual_x: u32,
    pub actual_y: u32,
    pub actual_width: u32,
    pub actual_height: u32,
    pub mcu_width: u32,
    pub mcu_height: u32,
    pub chroma_subsampling: String,
    pub is_exact_lossless: bool,
}

#[derive(Debug, Clone)]
pub struct LosslessJpegError(pub String);

impl fmt::Display for LosslessJpegError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LosslessJpegError {}

fn err(msg: impl Into<String>) -> LosslessJpegError {
    LosslessJpegError(msg.into())
}

pub fn is_jpeg_bytes(data: &[u8]) -> bool {
    data.len() >= 4 && data[0] == MARKER_PREFIX && data[1] == M_SOI
}

/// Snaps a requested crop rectangle (in visual image pixels) to the JPEG's lossless MCU grid.
#[allow(clippy::too_many_arguments)]
pub fn snap_crop_rect_to_mcu(
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    image_width: u32,
    image_height: u32,
    mcu_width: u32,
    mcu_height: u32,
    snap_size_to_mcu: bool,
) -> (u32, u32, u32, u32) {
    let mcu_w = mcu_width.max(8);
    let mcu_h = mcu_height.max(8);
    let img_w = image_width.max(1);
    let img_h = image_height.max(1);

    let clamped_x = x.min(img_w - 1);
    let clamped_y = y.min(img_h - 1);

    let snapped_x = (clamped_x / mcu_w) * mcu_w;
    let snapped_y = (clamped_y / mcu_h) * mcu_h;

    let max_w = (img_w - snapped_x).max(1);
    let max_h = (img_h - snapped_y).max(1);

    let mut target_w = width.saturating_add(clamped_x - snapped_x).clamp(1, max_w);
    let mut target_h = height.saturating_add(clamped_y - snapped_y).clamp(1, max_h);

    if snap_size_to_mcu {
        if target_w < max_w {
            let min_w = mcu_w.min(max_w);
            target_w = ((target_w + mcu_w / 2) / mcu_w * mcu_w).clamp(min_w, max_w);
        }
        if target_h < max_h {
            let min_h = mcu_h.min(max_h);
            target_h = ((target_h + mcu_h / 2) / mcu_h * mcu_h).clamp(min_h, max_h);
        }
    }

    (snapped_x, snapped_y, target_w, target_h)
}

/// Performs a true lossless JPEG crop on DCT coefficient blocks without re-compression.
pub fn crop_lossless(
    jpeg_bytes: &[u8],
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    snap_to_mcu: bool,
) -> Result<LosslessCropResult, LosslessJpegError> {
    let mut parsed = parse_jpeg_to_dct(jpeg_bytes)?;
    if (2..=8).contains(&parsed.exif_orientation) {
        apply_exif_orientation(&mut parsed);
    }

    let img_w = parsed.width;
    let img_h = parsed.height;
    let mcu_w = parsed.mcu_width();
    let mcu_h = parsed.mcu_height();

    let (crop_x, crop_y, crop_w, crop_h) = if snap_to_mcu {
        snap_crop_rect_to_mcu(x, y, width, height, img_w, img_h, mcu_w, mcu_h, false)
    } else {
        let cx = (x.min(img_w.saturating_sub(1)) / mcu_w) * mcu_w;
        let cy = (y.min(img_h.saturating_sub(1)) / mcu_h) * mcu_h;
        let cw = width.clamp(1, img_w.saturating_sub(cx).max(1));
        let ch = height.clamp(1, img_h.saturating_sub(cy).max(1));
        (cx, cy, cw, ch)
    };

    let start_mcu_col = (crop_x / mcu_w) as usize;
    let start_mcu_row = (crop_y / mcu_h) as usize;
    let new_mcu_cols = (crop_w as usize).div_ceil(mcu_w as usize)
        .clamp(1, parsed.mcu_cols.saturating_sub(start_mcu_col).max(1));
    let new_mcu_rows = (crop_h as usize).div_ceil(mcu_h as usize)
        .clamp(1, parsed.mcu_rows.saturating_sub(start_mcu_row).max(1));

    for comp in &mut parsed.components {
        let new_bw = new_mcu_cols * comp.h;
        let new_bh = new_mcu_rows * comp.v;
        let start_bx = start_mcu_col * comp.h;
        let start_by = start_mcu_row * comp.v;

        let mut cropped = vec![[0i16; 64]; new_bh * new_bw];
        for by in 0..new_bh {
            for bx in 0..new_bw {
                let src_idx = (start_by + by) * comp.blocks_w + (start_bx + bx);
                if let Some(blk) = comp.blocks.get(src_idx) {
                    cropped[by * new_bw + bx] = *blk;
                }
            }
        }
        comp.blocks = cropped;
        comp.blocks_w = new_bw;
        comp.blocks_h = new_bh;
    }

    parsed.width = crop_w;
    parsed.height = crop_h;
    parsed.mcu_cols = new_mcu_cols;
    parsed.mcu_rows = new_mcu_rows;

    let out_bytes = encode_dct_to_jpeg(&mut parsed)?;
    let out_info = jpeg_info::inspect_header(&out_bytes);
    Ok(LosslessCropResult {
        jpeg_bytes: out_bytes,
        actual_x: crop_x,
        actual_y: crop_y,
        actual_width: crop_w,
        actual_height: crop_h,
        mcu_width: mcu_w,
        mcu_height: mcu_h,
        chroma_subsampling: out_info.map(|i| i.subsampling).unwrap_or_else(|| "4:2:0".into()),
        is_exact_lossless: true,
    })
}

/// Performs lossless orthogonal rotation or flip in the DCT domain.
pub fn transform_lossless(
    jpeg_bytes: &[u8],
    mode: LosslessTransform,
) -> Result<LosslessCropResult, LosslessJpegError> {
    let mut parsed = parse_jpeg_to_dct(jpeg_bytes)?;
    if (2..=8).contains(&parsed.exif_orientation) {
        apply_exif_orientation(&mut parsed);
    }

    apply_transform(&mut parsed, mode);
    let out_bytes = encode_dct_to_jpeg(&mut parsed)?;
    let out_info: Option<JpegMcuInfo> = jpeg_info::inspect_header(&out_bytes);
    Ok(LosslessCropResult {
        jpeg_bytes: out_bytes,
        actual_x: 0,
        actual_y: 0,
        actual_width: parsed.width,
        actual_height: parsed.height,
        mcu_width: parsed.mcu_width(),
        mcu_height: parsed.mcu_height(),
        chroma_subsampling: out_info.map(|i| i.subsampling).unwrap_or_else(|| "4:2:0".into()),
        is_exact_lossless: true,
    })
}

// ---------------------------------------------------------------------------
// Internal DCT representation, Huffman decoder & encoder
// ---------------------------------------------------------------------------

struct JpegComponent {
    id: u8,
    h: usize,
    v: usize,
    quant_table_id: u8,
    dc_table_id: u8,
    ac_table_id: u8,
    blocks_w: usize,
    blocks_h: usize,
    blocks: Vec<[i16; 64]>,
}

struct RawSegment {
    marker: u8,
    payload: Vec<u8>,
}

#[derive(Clone)]
struct HuffmanTable {
    table_class: u8,
    table_id: u8,
    bits: [u8; 16],
    vals: Vec<u8>,
    max_code: [i32; 18],
    val_offset: [i32; 18],
    ehuf_co: [u16; 256],
    ehuf_si: [u8; 256],
}

impl HuffmanTable {
    fn new(table_class: u8, table_id: u8, bits: [u8; 16], vals: Vec<u8>) -> Self {
        let mut ht = Self {
            table_class,
            table_id,
            bits,
            vals,
            max_code: [-1; 18],
            val_offset: [0; 18],
            ehuf_co: [0; 256],
            ehuf_si: [0; 256],
        };
        ht.build();
        ht
    }

    fn build(&mut self) {
        self.ehuf_co = [0; 256];
        self.ehuf_si = [0; 256];
        let mut p = 0usize;
        let mut code = 0i32;
        for l in 1..=16usize {
            let count = self.bits[l - 1] as usize;
            if count == 0 {
                self.max_code[l] = -1;
            } else {
                self.val_offset[l] = p as i32 - code;
                for _ in 0..count {
                    if p < self.vals.len() {
                        let sym = self.vals[p] as usize;
                        self.ehuf_co[sym] = code as u16;
                        self.ehuf_si[sym] = l as u8;
                    }
                    p += 1;
                    code += 1;
                }
                self.max_code[l] = code - 1;
            }
            code <<= 1;
        }
    }
}

struct ParsedJpegDct {
    width: u32,
    height: u32,
    max_h: usize,
    max_v: usize,
    mcu_cols: usize,
    mcu_rows: usize,
    exif_orientation: u8,
    components: Vec<JpegComponent>,
    preserved_segments: Vec<RawSegment>,
    quant_tables: BTreeMap<u8, Vec<u8>>,
    huffman_tables: BTreeMap<(u8, u8), HuffmanTable>,
}

impl ParsedJpegDct {
    fn mcu_width(&self) -> u32 {
        (self.max_h * 8) as u32
    }

    fn mcu_height(&self) -> u32 {
        (self.max_v * 8) as u32
    }
}

fn install_default_huffman_tables(state: &mut ParsedJpegDct) {
    add_std_table(state, 0, 0, STD_DC_LUMA_BITS, STD_DC_LUMA_VALS);
    add_std_table(state, 0, 1, STD_DC_CHROMA_BITS, STD_DC_CHROMA_VALS);
    add_std_table(state, 1, 0, STD_AC_LUMA_BITS, STD_AC_LUMA_VALS);
    add_std_table(state, 1, 1, STD_AC_CHROMA_BITS, STD_AC_CHROMA_VALS);
}

fn add_std_table(state: &mut ParsedJpegDct, tc: u8, th: u8, bits: [u8; 16], vals: &[u8]) {
    state.huffman_tables.insert((tc, th), HuffmanTable::new(tc, th, bits, vals.to_vec()));
}

fn parse_jpeg_to_dct(data: &[u8]) -> Result<ParsedJpegDct, LosslessJpegError> {
    if !is_jpeg_bytes(data) {
        return Err(err("Not a valid JPEG SOI stream."));
    }
    let mut state = ParsedJpegDct {
        width: 0,
        height: 0,
        max_h: 1,
        max_v: 1,
        mcu_cols: 0,
        mcu_rows: 0,
        exif_orientation: 1,
        components: Vec::new(),
        preserved_segments: Vec::new(),
        quant_tables: BTreeMap::new(),
        huffman_tables: BTreeMap::new(),
    };
    install_default_huffman_tables(&mut state);

    let mut restart_interval = 0usize;
    let mut sof_found = false;
    let mut pos = 2usize;

    while pos + 1 < data.len() {
        if data[pos] != MARKER_PREFIX {
            pos += 1;
            continue;
        }
        while pos < data.len() && data[pos] == MARKER_PREFIX {
            pos += 1;
        }
        if pos >= data.len() {
            break;
        }
        let marker = data[pos];
        pos += 1;
        if marker == M_EOI {
            break;
        }
        if marker == 0x00 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        if pos + 2 > data.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([data[pos], data[pos + 1]]) as usize;
        if seg_len < 2 || pos + seg_len > data.len() {
            return Err(err(format!("Truncated JPEG segment 0xFF{marker:02X}.")));
        }
        let payload = &data[pos + 2..pos + seg_len];
        pos += seg_len;

        match marker {
            0xE0..=0xEF | 0xFE => {
                if marker == M_APP1 {
                    let o = read_exif_orientation(payload);
                    if (1..=8).contains(&o) {
                        state.exif_orientation = o as u8;
                    }
                }
                state.preserved_segments.push(RawSegment { marker, payload: payload.to_vec() });
            }
            M_DQT => parse_dqt(payload, &mut state)?,
            M_DHT => parse_dht(payload, &mut state)?,
            M_DRI => {
                if payload.len() >= 2 {
                    restart_interval = u16::from_be_bytes([payload[0], payload[1]]) as usize;
                }
            }
            M_SOF0 | M_SOF1 | M_SOF2 => {
                parse_sof(payload, &mut state)?;
                sof_found = true;
            }
            M_SOS => {
                if !sof_found {
                    return Err(err("JPEG SOS encountered before SOF."));
                }
                pos = decode_sos_scan(data, pos, payload, &mut state, restart_interval)?;
            }
            0xC0..=0xCF if marker != M_DHT && marker != 0xC8 && marker != 0xCC => {
                return Err(err(format!("Unsupported JPEG frame marker 0xFF{marker:02X}.")));
            }
            _ => {}
        }
    }

    if !sof_found || state.components.is_empty() {
        return Err(err("No valid JPEG SOF frame found."));
    }
    Ok(state)
}

fn parse_dqt(payload: &[u8], state: &mut ParsedJpegDct) -> Result<(), LosslessJpegError> {
    let mut off = 0usize;
    while off < payload.len() {
        let pq_tq = payload[off];
        let pq = (pq_tq >> 4) & 0x0F;
        let tq = pq_tq & 0x0F;
        let table_bytes = if pq == 0 { 64 } else { 128 };
        if off + 1 + table_bytes > payload.len() {
            return Err(err("Invalid DQT segment length."));
        }
        state.quant_tables.insert(tq, payload[off..off + 1 + table_bytes].to_vec());
        off += 1 + table_bytes;
    }
    Ok(())
}

fn parse_dht(payload: &[u8], state: &mut ParsedJpegDct) -> Result<(), LosslessJpegError> {
    let mut off = 0usize;
    while off < payload.len() {
        if off + 17 > payload.len() {
            return Err(err("Invalid DHT header."));
        }
        let tc_th = payload[off];
        off += 1;
        let tc = (tc_th >> 4) & 0x0F;
        let th = tc_th & 0x0F;
        let mut bits = [0u8; 16];
        bits.copy_from_slice(&payload[off..off + 16]);
        off += 16;
        let count: usize = bits.iter().map(|&b| b as usize).sum();
        if off + count > payload.len() {
            return Err(err("Invalid DHT symbol count."));
        }
        let vals = payload[off..off + count].to_vec();
        off += count;
        state.huffman_tables.insert((tc, th), HuffmanTable::new(tc, th, bits, vals));
    }
    Ok(())
}

fn parse_sof(payload: &[u8], state: &mut ParsedJpegDct) -> Result<(), LosslessJpegError> {
    if payload.len() < 6 {
        return Err(err("Invalid SOF payload."));
    }
    if payload[0] != 8 {
        return Err(err(format!("Only 8-bit precision JPEG is supported (got {}).", payload[0])));
    }
    let height = u16::from_be_bytes([payload[1], payload[2]]) as u32;
    let width = u16::from_be_bytes([payload[3], payload[4]]) as u32;
    let nf = payload[5] as usize;
    if width == 0 || height == 0 || !(1..=4).contains(&nf) || payload.len() < 6 + nf * 3 {
        return Err(err("Invalid SOF dimensions or component count."));
    }

    state.width = width;
    state.height = height;
    state.components.clear();
    let mut max_h = 1usize;
    let mut max_v = 1usize;
    for i in 0..nf {
        let cid = payload[6 + i * 3];
        let hv = payload[6 + i * 3 + 1];
        let qid = payload[6 + i * 3 + 2];
        let h = ((hv >> 4) & 0x0F) as usize;
        let v = (hv & 0x0F) as usize;
        if !(1..=4).contains(&h) || !(1..=4).contains(&v) {
            return Err(err("Invalid component sampling factors."));
        }
        max_h = max_h.max(h);
        max_v = max_v.max(v);
        state.components.push(JpegComponent {
            id: cid,
            h,
            v,
            quant_table_id: qid,
            dc_table_id: if i == 0 { 0 } else { 1 },
            ac_table_id: if i == 0 { 0 } else { 1 },
            blocks_w: 0,
            blocks_h: 0,
            blocks: Vec::new(),
        });
    }

    state.max_h = max_h;
    state.max_v = max_v;
    let mcu_w = max_h * 8;
    let mcu_h = max_v * 8;
    state.mcu_cols = (width as usize).div_ceil(mcu_w);
    state.mcu_rows = (height as usize).div_ceil(mcu_h);

    for comp in &mut state.components {
        let bw = state.mcu_cols * comp.h;
        let bh = state.mcu_rows * comp.v;
        let total = bw.checked_mul(bh).ok_or_else(|| err("JPEG block count overflow."))?;
        if total > 16_000_000 {
            return Err(err("JPEG exceeds lossless block limit."));
        }
        comp.blocks_w = bw;
        comp.blocks_h = bh;
        comp.blocks = vec![[0i16; 64]; total];
    }
    Ok(())
}

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    bit_buf: u32,
    bit_count: u32,
    pending_marker: u8,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8], start_pos: usize) -> Self {
        Self { data, pos: start_pos, bit_buf: 0, bit_count: 0, pending_marker: 0 }
    }

    fn fill_bits(&mut self) {
        while self.bit_count <= 24 {
            if self.pending_marker != 0 || self.pos >= self.data.len() {
                self.bit_buf = (self.bit_buf << 8) | 0xFF;
                self.bit_count += 8;
                continue;
            }
            let b = self.data[self.pos];
            self.pos += 1;
            if b == 0xFF {
                if self.pos >= self.data.len() {
                    self.bit_buf = (self.bit_buf << 8) | 0xFF;
                    self.bit_count += 8;
                    continue;
                }
                let mut next = self.data[self.pos];
                self.pos += 1;
                if next == 0x00 {
                    self.bit_buf = (self.bit_buf << 8) | 0xFF;
                    self.bit_count += 8;
                } else {
                    while next == 0xFF && self.pos < self.data.len() {
                        next = self.data[self.pos];
                        self.pos += 1;
                    }
                    self.pending_marker = next;
                    self.bit_buf = (self.bit_buf << 8) | 0xFF;
                    self.bit_count += 8;
                }
            } else {
                self.bit_buf = (self.bit_buf << 8) | (b as u32);
                self.bit_count += 8;
            }
        }
    }

    fn read_bits(&mut self, n: u32) -> i32 {
        if n == 0 {
            return 0;
        }
        if self.bit_count < n {
            self.fill_bits();
        }
        let val = ((self.bit_buf >> (self.bit_count - n)) & ((1u32 << n) - 1)) as i32;
        self.bit_count -= n;
        val
    }

    fn receive_extend(&mut self, n: u32) -> i32 {
        if n == 0 {
            return 0;
        }
        let mut v = self.read_bits(n);
        let vt = 1i32 << (n - 1);
        if v < vt {
            v += (-1i32 << n) + 1;
        }
        v
    }

    fn decode_huffman(&mut self, ht: &HuffmanTable) -> Result<u8, LosslessJpegError> {
        if self.bit_count < 16 {
            self.fill_bits();
        }
        let mut code = 0i32;
        for l in 1..=16u32 {
            code = (code << 1) | (((self.bit_buf >> (self.bit_count - l)) & 1) as i32);
            if code <= ht.max_code[l as usize] {
                self.bit_count -= l;
                let idx = (code + ht.val_offset[l as usize]) as usize;
                return ht.vals.get(idx).copied().ok_or_else(|| err("Huffman symbol out of bounds."));
            }
        }
        Err(err("Invalid JPEG Huffman code in bitstream."))
    }

    fn consume_restart_marker(&mut self) {
        self.bit_buf = 0;
        self.bit_count = 0;
        if (0xD0..=0xD7).contains(&self.pending_marker) {
            self.pending_marker = 0;
            return;
        }
        if self.pending_marker != 0 {
            return;
        }
        while self.pos + 1 < self.data.len() && self.data[self.pos] == 0xFF {
            let m = self.data[self.pos + 1];
            if (0xD0..=0xD7).contains(&m) {
                self.pos += 2;
                return;
            }
            if m == 0xFF {
                self.pos += 1;
                continue;
            }
            break;
        }
    }

    fn advance_to_next_marker(&mut self) -> usize {
        if self.pending_marker != 0 {
            return self.pos.saturating_sub(2);
        }
        while self.pos + 1 < self.data.len() {
            if self.data[self.pos] == 0xFF
                && self.data[self.pos + 1] != 0x00
                && !(0xD0..=0xD7).contains(&self.data[self.pos + 1])
            {
                return self.pos;
            }
            self.pos += 1;
        }
        self.pos
    }
}

fn decode_sos_scan(
    data: &[u8],
    entropy_start: usize,
    sos_payload: &[u8],
    state: &mut ParsedJpegDct,
    restart_interval: usize,
) -> Result<usize, LosslessJpegError> {
    if sos_payload.is_empty() {
        return Err(err("Invalid SOS header."));
    }
    let ns = sos_payload[0] as usize;
    if !(1..=4).contains(&ns) || sos_payload.len() < 1 + ns * 2 + 3 {
        return Err(err("Invalid SOS component specification."));
    }

    let mut comp_indices = Vec::with_capacity(ns);
    let mut dc_tables = Vec::with_capacity(ns);
    let mut ac_tables = Vec::with_capacity(ns);

    for i in 0..ns {
        let cid = sos_payload[1 + i * 2];
        let td_ta = sos_payload[1 + i * 2 + 1];
        let td = (td_ta >> 4) & 0x0F;
        let ta = td_ta & 0x0F;

        let idx = state
            .components
            .iter()
            .position(|c| c.id == cid)
            .ok_or_else(|| err(format!("Unknown component ID {cid} in SOS.")))?;
        state.components[idx].dc_table_id = td;
        state.components[idx].ac_table_id = ta;
        comp_indices.push(idx);

        let dct = state
            .huffman_tables
            .get(&(0, td))
            .or_else(|| state.huffman_tables.get(&(0, 0)))
            .cloned()
            .ok_or_else(|| err("Missing DC Huffman table."))?;
        let act = state
            .huffman_tables
            .get(&(1, ta))
            .or_else(|| state.huffman_tables.get(&(1, 0)))
            .cloned()
            .ok_or_else(|| err("Missing AC Huffman table."))?;
        dc_tables.push(dct);
        ac_tables.push(act);
    }

    let meta_idx = 1 + ns * 2;
    let ss = sos_payload[meta_idx] as usize;
    let se = sos_payload[meta_idx + 1] as usize;
    let ah_al = sos_payload[meta_idx + 2];
    let ah = (ah_al >> 4) & 0x0F;
    let al = ah_al & 0x0F;

    let mut reader = BitReader::new(data, entropy_start);
    let mut prev_dc = vec![0i32; ns];
    let mut eob_run = 0i32;

    if ns == 1 && (state.components.len() > 1 || ss > 0) {
        let ci = comp_indices[0];
        let comp = &mut state.components[ci];
        let comp_px_w = (state.width as usize * comp.h).div_ceil(state.max_h);
        let comp_px_h = (state.height as usize * comp.v).div_ceil(state.max_v);
        let bw = comp.blocks_w.min(comp_px_w.div_ceil(8));
        let bh = comp.blocks_h.min(comp_px_h.div_ceil(8));

        let mut mcu_counter = 0usize;
        for by in 0..bh {
            for bx in 0..bw {
                if restart_interval > 0 && mcu_counter > 0 && mcu_counter.is_multiple_of(restart_interval) {
                    reader.consume_restart_marker();
                    prev_dc[0] = 0;
                    eob_run = 0;
                }
                let blk = &mut comp.blocks[by * comp.blocks_w + bx];
                decode_block_scan(
                    &mut reader,
                    blk,
                    &dc_tables[0],
                    &ac_tables[0],
                    &mut prev_dc[0],
                    &mut eob_run,
                    ss,
                    se,
                    ah,
                    al,
                )?;
                mcu_counter += 1;
            }
        }
    } else {
        let mut mcu_counter = 0usize;
        for mcu_row in 0..state.mcu_rows {
            for mcu_col in 0..state.mcu_cols {
                if restart_interval > 0 && mcu_counter > 0 && mcu_counter.is_multiple_of(restart_interval) {
                    reader.consume_restart_marker();
                    prev_dc.fill(0);
                    eob_run = 0;
                }
                for s in 0..ns {
                    let ci = comp_indices[s];
                    let comp = &mut state.components[ci];
                    for v in 0..comp.v {
                        for h in 0..comp.h {
                            let bx = mcu_col * comp.h + h;
                            let by = mcu_row * comp.v + v;
                            let blk = &mut comp.blocks[by * comp.blocks_w + bx];
                            decode_block_scan(
                                &mut reader,
                                blk,
                                &dc_tables[s],
                                &ac_tables[s],
                                &mut prev_dc[s],
                                &mut eob_run,
                                ss,
                                se,
                                ah,
                                al,
                            )?;
                        }
                    }
                }
                mcu_counter += 1;
            }
        }
    }

    Ok(reader.advance_to_next_marker())
}

#[allow(clippy::too_many_arguments)]
fn decode_block_scan(
    reader: &mut BitReader<'_>,
    block: &mut [i16; 64],
    dc_table: &HuffmanTable,
    ac_table: &HuffmanTable,
    prev_dc: &mut i32,
    eob_run: &mut i32,
    ss: usize,
    se: usize,
    ah: u8,
    al: u8,
) -> Result<(), LosslessJpegError> {
    if ss == 0 && se == 63 && ah == 0 {
        let s = reader.decode_huffman(dc_table)? as u32;
        if s > 15 {
            return Err(err("Invalid DC category."));
        }
        let diff = reader.receive_extend(s);
        *prev_dc = prev_dc.wrapping_add(diff);
        block[0] = (*prev_dc << al) as i16;

        let mut k = 1usize;
        while k <= 63 {
            let rs = reader.decode_huffman(ac_table)?;
            let r = ((rs >> 4) & 0x0F) as usize;
            let cat = (rs & 0x0F) as u32;
            if cat == 0 {
                if r == 15 {
                    k += 16;
                } else {
                    break;
                }
            } else {
                k += r;
                if k > 63 {
                    break;
                }
                block[k] = (reader.receive_extend(cat) << al) as i16;
                k += 1;
            }
        }
    } else if ss == 0 && se == 0 {
        if ah == 0 {
            let s = reader.decode_huffman(dc_table)? as u32;
            if s > 15 {
                return Err(err("Invalid progressive DC category."));
            }
            let diff = reader.receive_extend(s);
            *prev_dc = prev_dc.wrapping_add(diff);
            block[0] = (*prev_dc << al) as i16;
        } else {
            let bit = reader.read_bits(1);
            block[0] |= (bit << al) as i16;
        }
    } else if ah == 0 {
        if *eob_run > 0 {
            *eob_run -= 1;
            return Ok(());
        }
        let mut k = ss;
        while k <= se && k < 64 {
            let rs = reader.decode_huffman(ac_table)?;
            let r = ((rs >> 4) & 0x0F) as usize;
            let cat = (rs & 0x0F) as u32;
            if cat == 0 {
                if r == 15 {
                    k += 16;
                } else {
                    *eob_run = (1i32 << r) + reader.read_bits(r as u32) - 1;
                    break;
                }
            } else {
                k += r;
                if k > se || k >= 64 {
                    break;
                }
                block[k] = (reader.receive_extend(cat) << al) as i16;
                k += 1;
            }
        }
    } else {
        let p1 = 1i16 << al;
        let m1 = (-1i16) << al;
        let mut k = ss;
        if *eob_run == 0 {
            while k <= se && k < 64 {
                let rs = reader.decode_huffman(ac_table)?;
                let mut r = ((rs >> 4) & 0x0F) as i32;
                let cat = rs & 0x0F;
                let mut new_coeff = 0i16;
                if cat == 0 {
                    if r < 15 {
                        *eob_run = (1i32 << r) + reader.read_bits(r as u32);
                        break;
                    }
                } else if cat == 1 {
                    new_coeff = if reader.read_bits(1) != 0 { p1 } else { m1 };
                }

                loop {
                    if block[k] != 0 {
                        if reader.read_bits(1) != 0 && (block[k] & p1) == 0 {
                            block[k] = block[k].wrapping_add(if block[k] >= 0 { p1 } else { m1 });
                        }
                    } else {
                        r -= 1;
                        if r < 0 {
                            break;
                        }
                    }
                    k += 1;
                    if k > se || k >= 64 {
                        break;
                    }
                }

                if new_coeff != 0 && k <= se && k < 64 {
                    block[k] = new_coeff;
                    k += 1;
                }
            }
        }
        if *eob_run > 0 {
            while k <= se && k < 64 {
                if block[k] != 0 && reader.read_bits(1) != 0 && (block[k] & p1) == 0 {
                    block[k] = block[k].wrapping_add(if block[k] >= 0 { p1 } else { m1 });
                }
                k += 1;
            }
            *eob_run -= 1;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Lossless DCT rotation / flip & EXIF orientation normalization
// ---------------------------------------------------------------------------

fn apply_exif_orientation(state: &mut ParsedJpegDct) {
    match state.exif_orientation {
        2 => apply_transform(state, LosslessTransform::FlipHorizontal),
        3 => apply_transform(state, LosslessTransform::Rotate180),
        4 => apply_transform(state, LosslessTransform::FlipVertical),
        5 => transpose_dct(state),
        6 => apply_transform(state, LosslessTransform::Rotate90Cw),
        7 => {
            transpose_dct(state);
            apply_transform(state, LosslessTransform::Rotate180);
        }
        8 => apply_transform(state, LosslessTransform::Rotate90Ccw),
        _ => {}
    }
    state.exif_orientation = 1;
    reset_exif_orientation_in_segments(&mut state.preserved_segments);
}

fn apply_transform(state: &mut ParsedJpegDct, mode: LosslessTransform) {
    match mode {
        LosslessTransform::FlipHorizontal => flip_horizontal_dct(state),
        LosslessTransform::FlipVertical => flip_vertical_dct(state),
        LosslessTransform::Rotate180 => {
            flip_horizontal_dct(state);
            flip_vertical_dct(state);
        }
        LosslessTransform::Rotate90Cw => {
            transpose_dct(state);
            flip_horizontal_dct(state);
        }
        LosslessTransform::Rotate90Ccw => {
            transpose_dct(state);
            flip_vertical_dct(state);
        }
    }
}

fn flip_horizontal_dct(state: &mut ParsedJpegDct) {
    for comp in &mut state.components {
        let (bw, bh) = (comp.blocks_w, comp.blocks_h);
        let mut flipped = vec![[0i16; 64]; bw * bh];
        for y in 0..bh {
            for x in 0..bw {
                let src = &comp.blocks[y * bw + (bw - 1 - x)];
                let dst = &mut flipped[y * bw + x];
                for z in 0..64 {
                    let u = ZIGZAG_TO_NATURAL[z] & 7;
                    dst[z] = if (u & 1) != 0 { src[z].wrapping_neg() } else { src[z] };
                }
            }
        }
        comp.blocks = flipped;
    }
}

fn flip_vertical_dct(state: &mut ParsedJpegDct) {
    for comp in &mut state.components {
        let (bw, bh) = (comp.blocks_w, comp.blocks_h);
        let mut flipped = vec![[0i16; 64]; bw * bh];
        for y in 0..bh {
            for x in 0..bw {
                let src = &comp.blocks[(bh - 1 - y) * bw + x];
                let dst = &mut flipped[y * bw + x];
                for z in 0..64 {
                    let v = ZIGZAG_TO_NATURAL[z] >> 3;
                    dst[z] = if (v & 1) != 0 { src[z].wrapping_neg() } else { src[z] };
                }
            }
        }
        comp.blocks = flipped;
    }
}

fn transpose_dct(state: &mut ParsedJpegDct) {
    for q in state.quant_tables.values_mut() {
        let mut qt = vec![0u8; q.len()];
        qt[0] = q[0];
        let pq = (q[0] >> 4) & 0x0F;
        if pq == 0 && q.len() >= 65 {
            for z in 0..64 {
                let nat = ZIGZAG_TO_NATURAL[z] as usize;
                let (u, v) = (nat & 7, nat >> 3);
                let tz = NATURAL_TO_ZIGZAG[u * 8 + v] as usize;
                qt[1 + tz] = q[1 + z];
            }
        } else if pq != 0 && q.len() >= 129 {
            for z in 0..64 {
                let nat = ZIGZAG_TO_NATURAL[z] as usize;
                let (u, v) = (nat & 7, nat >> 3);
                let tz = NATURAL_TO_ZIGZAG[u * 8 + v] as usize;
                qt[1 + tz * 2] = q[1 + z * 2];
                qt[1 + tz * 2 + 1] = q[1 + z * 2 + 1];
            }
        }
        *q = qt;
    }

    for comp in &mut state.components {
        let (bw, bh) = (comp.blocks_w, comp.blocks_h);
        let mut trans = vec![[0i16; 64]; bw * bh];
        for y in 0..bh {
            for x in 0..bw {
                let src = &comp.blocks[y * bw + x];
                let dst = &mut trans[x * bh + y];
                for z in 0..64 {
                    let nat = ZIGZAG_TO_NATURAL[z] as usize;
                    let (u, v) = (nat & 7, nat >> 3);
                    let tz = NATURAL_TO_ZIGZAG[u * 8 + v] as usize;
                    dst[tz] = src[z];
                }
            }
        }
        comp.blocks = trans;
        std::mem::swap(&mut comp.blocks_w, &mut comp.blocks_h);
        std::mem::swap(&mut comp.h, &mut comp.v);
    }

    std::mem::swap(&mut state.width, &mut state.height);
    std::mem::swap(&mut state.max_h, &mut state.max_v);
    std::mem::swap(&mut state.mcu_cols, &mut state.mcu_rows);
}

// ---------------------------------------------------------------------------
// Lossless JPEG bitstream encoder
// ---------------------------------------------------------------------------

fn encode_dct_to_jpeg(state: &mut ParsedJpegDct) -> Result<Vec<u8>, LosslessJpegError> {
    ensure_standard_tables_cover_all_symbols(state);

    let mut out = Vec::with_capacity(65536);
    out.push(MARKER_PREFIX);
    out.push(M_SOI);

    for seg in &state.preserved_segments {
        write_marker_segment(&mut out, seg.marker, &seg.payload);
    }
    for q in state.quant_tables.values() {
        write_marker_segment(&mut out, M_DQT, q);
    }

    let nf = state.components.len();
    let mut sof = Vec::with_capacity(6 + nf * 3);
    sof.push(8);
    sof.extend_from_slice(&(state.height.clamp(1, 65535) as u16).to_be_bytes());
    sof.extend_from_slice(&(state.width.clamp(1, 65535) as u16).to_be_bytes());
    sof.push(nf as u8);
    for c in &state.components {
        sof.push(c.id);
        sof.push(((c.h as u8) << 4) | (c.v as u8));
        sof.push(c.quant_table_id);
    }
    write_marker_segment(&mut out, M_SOF0, &sof);

    for ht in state.huffman_tables.values() {
        let mut dht = Vec::with_capacity(17 + ht.vals.len());
        dht.push((ht.table_class << 4) | ht.table_id);
        dht.extend_from_slice(&ht.bits);
        dht.extend_from_slice(&ht.vals);
        write_marker_segment(&mut out, M_DHT, &dht);
    }

    let mut sos = Vec::with_capacity(4 + nf * 2);
    sos.push(nf as u8);
    for c in &state.components {
        sos.push(c.id);
        sos.push((c.dc_table_id << 4) | c.ac_table_id);
    }
    sos.push(0);
    sos.push(63);
    sos.push(0);
    write_marker_segment(&mut out, M_SOS, &sos);

    let mut bit_buf = 0u32;
    let mut bit_count = 0u32;
    let mut prev_dc = vec![0i32; nf];

    let write_bits = |out: &mut Vec<u8>, bit_buf: &mut u32, bit_count: &mut u32, val: i32, nbits: u32| {
        if nbits == 0 {
            return;
        }
        let mask = (1u32 << nbits) - 1;
        *bit_buf = (*bit_buf << nbits) | ((val as u32) & mask);
        *bit_count += nbits;
        while *bit_count >= 8 {
            *bit_count -= 8;
            let b = ((*bit_buf >> *bit_count) & 0xFF) as u8;
            out.push(b);
            if b == 0xFF {
                out.push(0x00);
            }
        }
    };

    for mcu_row in 0..state.mcu_rows {
        for mcu_col in 0..state.mcu_cols {
            for ci in 0..nf {
                let comp = &state.components[ci];
                let dc_table = &state.huffman_tables[&(0, comp.dc_table_id)];
                let ac_table = &state.huffman_tables[&(1, comp.ac_table_id)];

                for v in 0..comp.v {
                    for h in 0..comp.h {
                        let block = &comp.blocks[(mcu_row * comp.v + v) * comp.blocks_w + (mcu_col * comp.h + h)];
                        let diff = block[0] as i32 - prev_dc[ci];
                        prev_dc[ci] = block[0] as i32;
                        let dc_cat = category_of(diff.unsigned_abs());
                        let len = dc_table.ehuf_si[dc_cat as usize];
                        if len == 0 {
                            return Err(err(format!("Missing DC Huffman symbol 0x{dc_cat:02X}.")));
                        }
                        write_bits(&mut out, &mut bit_buf, &mut bit_count, dc_table.ehuf_co[dc_cat as usize] as i32, len as u32);
                        if dc_cat > 0 {
                            let dc_bits = if diff < 0 { diff - 1 } else { diff };
                            write_bits(&mut out, &mut bit_buf, &mut bit_count, dc_bits, dc_cat as u32);
                        }

                        let mut run = 0u8;
                        for &ac_i16 in &block[1..64] {
                            let ac = ac_i16 as i32;
                            if ac == 0 {
                                run += 1;
                            } else {
                                while run >= 16 {
                                    let l = ac_table.ehuf_si[0xF0];
                                    if l == 0 {
                                        return Err(err("Missing AC ZRL Huffman symbol."));
                                    }
                                    write_bits(&mut out, &mut bit_buf, &mut bit_count, ac_table.ehuf_co[0xF0] as i32, l as u32);
                                    run -= 16;
                                }
                                let ac_cat = category_of(ac.unsigned_abs());
                                let rs = (run << 4) | ac_cat;
                                let l = ac_table.ehuf_si[rs as usize];
                                if l == 0 {
                                    return Err(err(format!("Missing AC Huffman symbol 0x{rs:02X}.")));
                                }
                                write_bits(&mut out, &mut bit_buf, &mut bit_count, ac_table.ehuf_co[rs as usize] as i32, l as u32);
                                let ac_bits = if ac < 0 { ac - 1 } else { ac };
                                write_bits(&mut out, &mut bit_buf, &mut bit_count, ac_bits, ac_cat as u32);
                                run = 0;
                            }
                        }
                        if run > 0 {
                            let l = ac_table.ehuf_si[0x00];
                            if l == 0 {
                                return Err(err("Missing AC EOB Huffman symbol."));
                            }
                            write_bits(&mut out, &mut bit_buf, &mut bit_count, ac_table.ehuf_co[0x00] as i32, l as u32);
                        }
                    }
                }
            }
        }
    }

    if bit_count > 0 {
        let pad = 8 - bit_count;
        write_bits(&mut out, &mut bit_buf, &mut bit_count, (1i32 << pad) - 1, pad);
    }

    out.push(MARKER_PREFIX);
    out.push(M_EOI);
    Ok(out)
}

fn ensure_standard_tables_cover_all_symbols(state: &mut ParsedJpegDct) {
    let nf = state.components.len();
    for (ci, comp) in state.components.iter_mut().enumerate() {
        let def = if ci == 0 { 0 } else { 1 };
        if !state.huffman_tables.contains_key(&(0, comp.dc_table_id)) {
            comp.dc_table_id = def;
        }
        if !state.huffman_tables.contains_key(&(1, comp.ac_table_id)) {
            comp.ac_table_id = def;
        }
    }

    let mut prev_dc = vec![0i32; nf];
    let (mut need_dc0, mut need_dc1, mut need_ac0, mut need_ac1) = (false, false, false, false);

    for mcu_row in 0..state.mcu_rows {
        for mcu_col in 0..state.mcu_cols {
            for ci in 0..nf {
                let comp = &state.components[ci];
                let dc_table = &state.huffman_tables[&(0, comp.dc_table_id)];
                let ac_table = &state.huffman_tables[&(1, comp.ac_table_id)];
                for v in 0..comp.v {
                    for h in 0..comp.h {
                        let block = &comp.blocks[(mcu_row * comp.v + v) * comp.blocks_w + (mcu_col * comp.h + h)];
                        let diff = block[0] as i32 - prev_dc[ci];
                        prev_dc[ci] = block[0] as i32;
                        let dc_cat = category_of(diff.unsigned_abs());
                        if dc_table.ehuf_si[dc_cat as usize] == 0 {
                            if comp.dc_table_id == 0 { need_dc0 = true; } else { need_dc1 = true; }
                        }
                        let mut run = 0u8;
                        for &ac_i16 in &block[1..64] {
                            let ac = ac_i16 as i32;
                            if ac == 0 {
                                run += 1;
                            } else {
                                while run >= 16 {
                                    if ac_table.ehuf_si[0xF0] == 0 {
                                        if comp.ac_table_id == 0 { need_ac0 = true; } else { need_ac1 = true; }
                                    }
                                    run -= 16;
                                }
                                let rs = (run << 4) | category_of(ac.unsigned_abs());
                                if ac_table.ehuf_si[rs as usize] == 0 {
                                    if comp.ac_table_id == 0 { need_ac0 = true; } else { need_ac1 = true; }
                                }
                                run = 0;
                            }
                        }
                        if run > 0 && ac_table.ehuf_si[0x00] == 0 {
                            if comp.ac_table_id == 0 { need_ac0 = true; } else { need_ac1 = true; }
                        }
                    }
                }
            }
        }
    }

    if need_dc0 { add_std_table(state, 0, 0, STD_DC_LUMA_BITS, STD_DC_LUMA_VALS); }
    if need_dc1 { add_std_table(state, 0, 1, STD_DC_CHROMA_BITS, STD_DC_CHROMA_VALS); }
    if need_ac0 { add_std_table(state, 1, 0, STD_AC_LUMA_BITS, STD_AC_LUMA_VALS); }
    if need_ac1 { add_std_table(state, 1, 1, STD_AC_CHROMA_BITS, STD_AC_CHROMA_VALS); }
}

fn category_of(abs_val: u32) -> u8 {
    if abs_val == 0 { 0 } else { (32 - abs_val.leading_zeros()) as u8 }
}

fn write_marker_segment(out: &mut Vec<u8>, marker: u8, payload: &[u8]) {
    out.push(MARKER_PREFIX);
    out.push(marker);
    let len = (payload.len() + 2) as u16;
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(payload);
}

fn read_exif_orientation(app1: &[u8]) -> u16 {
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
    let u32_at = |o: usize| tiff.get(o..o + 4).map(|b| if le { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) });
    let Some(ifd) = u32_at(4).map(|o| o as usize) else { return 1 };
    let Some(count) = u16_at(ifd) else { return 1 };
    let mut entry = ifd + 2;
    for _ in 0..count {
        if entry + 12 > tiff.len() { break; }
        if u16_at(entry) == Some(0x0112) {
            return u16_at(entry + 8).unwrap_or(1);
        }
        entry += 12;
    }
    1
}

fn reset_exif_orientation_in_segments(segments: &mut [RawSegment]) {
    for seg in segments {
        if seg.marker != M_APP1 || seg.payload.len() < 14 || &seg.payload[..6] != b"Exif\0\0" {
            continue;
        }
        let tiff = &mut seg.payload[6..];
        let le = match &tiff[..2] {
            b"II" => true,
            b"MM" => false,
            _ => continue,
        };
        let u16_at = |t: &[u8], o: usize| t.get(o..o + 2).map(|b| if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) });
        let u32_at = |t: &[u8], o: usize| t.get(o..o + 4).map(|b| if le { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) });
        let Some(ifd) = u32_at(tiff, 4).map(|o| o as usize) else { continue };
        let Some(count) = u16_at(tiff, ifd) else { continue };
        let mut entry = ifd + 2;
        for _ in 0..count {
            if entry + 12 > tiff.len() { break; }
            if u16_at(tiff, entry) == Some(0x0112) {
                let one = if le { 1u16.to_le_bytes() } else { 1u16.to_be_bytes() };
                tiff[entry + 8..entry + 10].copy_from_slice(&one);
                break;
            }
            entry += 12;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn sample(name: &str) -> Vec<u8> {
        let p = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/format_compatibility/samples")
            .join(name);
        std::fs::read(p).expect("sample jpeg")
    }

    #[test]
    fn lossless_crop_and_transforms_produce_valid_decodable_jpegs() {
        let bytes = sample("sample_01.jpg");
        let cropped = crop_lossless(&bytes, 18, 20, 120, 90, true).expect("crop");
        assert_eq!(cropped.actual_x % cropped.mcu_width, 0);
        assert_eq!(cropped.actual_y % cropped.mcu_height, 0);
        let decoded = ::image::load_from_memory(&cropped.jpeg_bytes).expect("decode cropped");
        assert_eq!((decoded.width(), decoded.height()), (cropped.actual_width, cropped.actual_height));

        let rot_cw = transform_lossless(&bytes, LosslessTransform::Rotate90Cw).expect("rotate cw");
        let dec_cw = ::image::load_from_memory(&rot_cw.jpeg_bytes).expect("decode rot cw");
        assert_eq!((dec_cw.width(), dec_cw.height()), (240, 320));

        let rot_ccw = transform_lossless(&rot_cw.jpeg_bytes, LosslessTransform::Rotate90Ccw).expect("rotate ccw");
        let dec_ccw = ::image::load_from_memory(&rot_ccw.jpeg_bytes).expect("decode rot ccw");
        assert_eq!((dec_ccw.width(), dec_ccw.height()), (320, 240));

        let flip_h = transform_lossless(&bytes, LosslessTransform::FlipHorizontal).expect("flip h");
        let dec_fh = ::image::load_from_memory(&flip_h.jpeg_bytes).expect("decode flip h");
        assert_eq!((dec_fh.width(), dec_fh.height()), (320, 240));
    }

    #[test]
    fn lossless_handles_progressive_and_exif_oriented_jpegs() {
        let prog = sample("progressive.jpg");
        let cropped = crop_lossless(&prog, 16, 16, 64, 64, true).expect("crop progressive");
        let dec = ::image::load_from_memory(&cropped.jpeg_bytes).expect("decode cropped prog");
        assert_eq!((dec.width(), dec.height()), (64, 64));

        let oriented = sample("exif_orientation_6.jpg");
        let rot = transform_lossless(&oriented, LosslessTransform::FlipVertical).expect("flip oriented");
        let info = jpeg_info::inspect_header(&rot.jpeg_bytes).expect("header");
        assert_eq!(info.orientation, 1);
        let dec_o = ::image::load_from_memory(&rot.jpeg_bytes).expect("decode oriented");
        assert_eq!((dec_o.width(), dec_o.height()), (200, 300));
    }
}
