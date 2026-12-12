//! XAML line metrics for the installed Segoe UI.
//!
//! WinUI lays Segoe UI out in a line box 1.2 em high with the baseline about 0.94 em below its
//! top. Slint takes the box from the font's `hhea` table instead: 1.33 em, baseline at 1.08 em.
//! Every label therefore came out taller and 1 to 6 px lower than in the legacy app. Measured on
//! the reference screenshots: twelve-pixel lines with `Spacing="6"` repeat every 20.4 DIP
//! (12 x 1.2 + 6); the baselines of single-line labels in boxes of known size put the ascent
//! between 0.9 and 0.98 em, 0.94 on average.
//!
//! [`with_xaml_line_metrics`] rewrites the `hhea` ascender, descender and line gap of a font
//! held in memory, so that a copy read from `%WINDIR%\Fonts` at start-up lays out like XAML
//! text. The controller registers those copies under a private family name. Nothing is
//! written to disk and no font ships with PViewer. The effect is that of CSS `ascent-override`.

use std::path::PathBuf;

/// XAML's ascent and descent for Segoe UI, in em.
pub const XAML_ASCENT_EM: f32 = 0.94;
pub const XAML_DESCENT_EM: f32 = 0.26;

/// Segoe UI faces the UI uses: Regular, Semibold (`FontWeight="SemiBold"`) and Bold.
pub const SEGOE_UI_FACES: [&str; 3] = ["segoeui.ttf", "seguisb.ttf", "segoeuib.ttf"];

/// Full path of an installed font file: the Windows font folder, then the per-user fonts.
pub fn installed_font_path(file: &str) -> Option<PathBuf> {
    let system = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows")).join("Fonts").join(file);
    if system.is_file() {
        return Some(system);
    }
    let user = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Microsoft\Windows\Fonts").join(file);
    user.is_file().then_some(user)
}

/// Sets the `hhea` ascender, descender and line gap of the TrueType/OpenType font in `data` to
/// the XAML values. Fonts that use their OS/2 typographic metrics (`USE_TYPO_METRICS`), font
/// collections and malformed data are left alone; the result says whether `data` was changed.
pub fn with_xaml_line_metrics(data: &mut [u8]) -> bool {
    let Some(tables) = table_directory(data) else {
        return false;
    };
    let find = |tag: &[u8; 4]| tables.iter().find(|(t, ..)| t == tag).map(|&(_, offset, length)| (offset, length));
    let (Some((head, head_len)), Some((hhea, hhea_len))) = (find(b"head"), find(b"hhea")) else {
        return false;
    };
    if head_len < 20 || hhea_len < 10 {
        return false;
    }
    if let Some((os2, os2_len)) = find(b"OS/2") {
        // fsSelection bit 7: the font asks for its typographic metrics, which skrifa then
        // prefers over hhea.
        if os2_len >= 64 && read_u16(data, os2 + 62).is_some_and(|f| f & 0x80 != 0) {
            return false;
        }
    }
    let Some(units_per_em) = read_u16(data, head + 18).filter(|&u| u > 0) else {
        return false;
    };
    let upem = f32::from(units_per_em);
    let ascender = (XAML_ASCENT_EM * upem).round() as i16;
    let descender = -(XAML_DESCENT_EM * upem).round() as i16;
    data[hhea + 4..hhea + 6].copy_from_slice(&ascender.to_be_bytes());
    data[hhea + 6..hhea + 8].copy_from_slice(&descender.to_be_bytes());
    data[hhea + 8..hhea + 10].copy_from_slice(&0i16.to_be_bytes());
    true
}

/// (tag, offset, length) of every table that lies inside `data`.
fn table_directory(data: &[u8]) -> Option<Vec<([u8; 4], usize, usize)>> {
    let version = data.get(0..4)?;
    if version != [0, 1, 0, 0] && version != b"OTTO" && version != b"true" {
        return None;
    }
    let count = usize::from(read_u16(data, 4)?);
    let mut tables = Vec::with_capacity(count);
    for i in 0..count {
        let record = data.get(12 + 16 * i..12 + 16 * (i + 1))?;
        let tag: [u8; 4] = record[0..4].try_into().ok()?;
        let offset = u32::from_be_bytes(record[8..12].try_into().ok()?) as usize;
        let length = u32::from_be_bytes(record[12..16].try_into().ok()?) as usize;
        if offset.checked_add(length).is_some_and(|end| end <= data.len()) {
            tables.push((tag, offset, length));
        }
    }
    Some(tables)
}

fn read_u16(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A font with only the tables the patch reads: head (upem 2048), hhea and OS/2.
    fn tiny_font(fs_selection: u16) -> Vec<u8> {
        let tables: [(&[u8; 4], usize); 3] = [(b"OS/2", 96), (b"head", 54), (b"hhea", 36)];
        let mut data = vec![0u8; 12 + 16 * tables.len()];
        data[0..4].copy_from_slice(&[0, 1, 0, 0]);
        data[4..6].copy_from_slice(&(tables.len() as u16).to_be_bytes());
        for (i, (tag, len)) in tables.iter().enumerate() {
            let offset = data.len();
            let record = 12 + 16 * i;
            data[record..record + 4].copy_from_slice(*tag);
            data[record + 8..record + 12].copy_from_slice(&(offset as u32).to_be_bytes());
            data[record + 12..record + 16].copy_from_slice(&(*len as u32).to_be_bytes());
            data.resize(offset + len, 0);
            match *tag {
                b"head" => data[offset + 18..offset + 20].copy_from_slice(&2048u16.to_be_bytes()),
                b"hhea" => {
                    data[offset + 4..offset + 6].copy_from_slice(&2210i16.to_be_bytes());
                    data[offset + 6..offset + 8].copy_from_slice(&(-514i16).to_be_bytes());
                }
                _ => data[offset + 62..offset + 64].copy_from_slice(&fs_selection.to_be_bytes()),
            }
        }
        data
    }

    fn hhea_metrics(data: &[u8]) -> (i16, i16, i16) {
        let tables = table_directory(data).unwrap();
        let (_, hhea, _) = tables.iter().find(|(t, ..)| t == b"hhea").copied().unwrap();
        let at = |o: usize| i16::from_be_bytes([data[hhea + o], data[hhea + o + 1]]);
        (at(4), at(6), at(8))
    }

    #[test]
    fn sets_xaml_ascent_and_descent() {
        let mut font = tiny_font(0x0040);
        assert!(with_xaml_line_metrics(&mut font));
        // 0.94 and 0.26 em of 2048 units: a 1.2 em line with the baseline at 0.94 em.
        assert_eq!(hhea_metrics(&font), (1925, -532, 0));
    }

    #[test]
    fn leaves_typo_metric_fonts_and_other_data_alone() {
        let mut typo = tiny_font(0x0080);
        let before = typo.clone();
        assert!(!with_xaml_line_metrics(&mut typo));
        assert_eq!(typo, before);

        let mut collection = b"ttcf\0\x01\0\0".to_vec();
        assert!(!with_xaml_line_metrics(&mut collection));
        assert!(!with_xaml_line_metrics(&mut []));
        let mut truncated = tiny_font(0)[..40].to_vec();
        assert!(!with_xaml_line_metrics(&mut truncated));
    }

    #[test]
    fn patches_the_installed_segoe_ui() {
        let Some(path) = installed_font_path(SEGOE_UI_FACES[0]) else {
            return; // not Windows, or Segoe UI is not installed
        };
        let mut data = std::fs::read(path).unwrap();
        assert_eq!(hhea_metrics(&data), (2210, -514, 0));
        assert!(with_xaml_line_metrics(&mut data));
        assert_eq!(hhea_metrics(&data), (1925, -532, 0));
    }
}
