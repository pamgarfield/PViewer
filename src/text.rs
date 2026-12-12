//! Number formatting that reproduces what the .NET app printed with the user's culture.
//!
//! Checked against .NET 8 output (`double.ToString()`, `"F1"`, `"N0"`, `Math.Round`, custom
//! `"0.0"` / `"0.#"` formats) with a small oracle program run on the legacy assemblies.

use std::sync::OnceLock;

/// Decimal and group separators plus .NET-style group sizes (`NumberGroupSizes`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NumberFormat {
    pub decimal: String,
    pub group: String,
    /// Digits per group from the right; the last size repeats unless it is 0.
    pub group_sizes: Vec<usize>,
}

impl NumberFormat {
    pub fn en_us() -> Self {
        NumberFormat { decimal: ".".into(), group: ",".into(), group_sizes: vec![3] }
    }

    /// The user's regional format (Windows `LOCALE_NAME_USER_DEFAULT`, user overrides included).
    pub fn current() -> &'static NumberFormat {
        static CURRENT: OnceLock<NumberFormat> = OnceLock::new();
        CURRENT.get_or_init(|| {
            crate::platform::windows::user_number_format()
                .map(|(decimal, group, grouping)| NumberFormat {
                    decimal,
                    group,
                    group_sizes: parse_win32_grouping(&grouping),
                })
                .unwrap_or_else(NumberFormat::en_us)
        })
    }
}

/// Win32 `LOCALE_SGROUPING` ("3;0", "3;2;0", "3") to .NET `NumberGroupSizes`.
pub fn parse_win32_grouping(s: &str) -> Vec<usize> {
    let mut sizes: Vec<usize> = s.split(';').filter_map(|p| p.trim().parse().ok()).collect();
    if sizes.len() > 1 && sizes.last() == Some(&0) {
        sizes.pop();
    } else if !sizes.is_empty() && sizes != [0] {
        sizes.push(0);
    }
    sizes
}

fn group_digits(digits: &str, nf: &NumberFormat) -> String {
    let n = digits.len();
    let mut cuts = Vec::new(); // separator positions counted from the right
    if let Some(&first) = nf.group_sizes.first()
        && first > 0
    {
        let (mut idx, mut count) = (0, first);
        while n > count {
            cuts.push(n - count);
            if idx + 1 < nf.group_sizes.len() {
                idx += 1;
            }
            let size = nf.group_sizes[idx];
            if size == 0 {
                break;
            }
            count += size;
        }
    }
    let mut out = String::with_capacity(n + cuts.len() * nf.group.len());
    for (i, ch) in digits.chars().enumerate() {
        if cuts.contains(&i) {
            out.push_str(&nf.group);
        }
        out.push(ch);
    }
    out
}

/// `{n:N0}`: `1234567` → `1,234,567`.
pub fn format_count(n: u64, nf: &NumberFormat) -> String {
    group_digits(&n.to_string(), nf)
}

fn localize(s: String, nf: &NumberFormat) -> String {
    if nf.decimal == "." { s } else { s.replacen('.', &nf.decimal, 1) }
}

/// Legacy `FormatFileSize`: bytes, then KB with one decimal, MB and GB with two.
/// .NET's `"F1"`/`"F2"` round the exact binary value half-to-even, like Rust's `{:.1}`.
pub fn format_file_size(bytes: u64, nf: &NumberFormat) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let kb = bytes as f64 / 1024.0;
    if kb < 1024.0 {
        return localize(format!("{kb:.1} KB"), nf);
    }
    let mb = kb / 1024.0;
    if mb < 1024.0 {
        return localize(format!("{mb:.2} MB"), nf);
    }
    localize(format!("{:.2} GB", mb / 1024.0), nf)
}

/// `Math.Round(value, digits)` (midpoint to even, same steps as .NET Core).
pub fn round_digits(value: f64, digits: i32) -> f64 {
    if value.abs() >= 1e16 {
        return value;
    }
    let p = 10f64.powi(digits);
    (value * p).round_ties_even() / p
}

/// `double.ToString()`: shortest round-trip digits, exponent form outside 1e-4 ..< 1e15.
pub fn dotnet_double(value: f64, nf: &NumberFormat) -> String {
    if value.is_nan() {
        return "NaN".into();
    }
    if value.is_infinite() {
        return if value > 0.0 { "∞".into() } else { "-∞".into() };
    }
    if value == 0.0 {
        return if value.is_sign_negative() { "-0".into() } else { "0".into() };
    }
    // Rust's `{:e}` gives the same shortest digits as .NET: "1.2345e17" → "1.2345E+17".
    let s = format!("{value:e}");
    let (mantissa, e) = s.split_once('e').unwrap_or((&s, "0"));
    let e: i32 = e.parse().unwrap_or(0);
    // "G" rules: fixed-point when -5 < exponent < 15.
    if (-4..15).contains(&e) {
        return localize(format!("{value}"), nf);
    }
    let sign = if e < 0 { '-' } else { '+' };
    localize(format!("{mantissa}E{sign}{:02}", e.abs()), nf)
}

/// Custom numeric formats `"0.0"` (`keep_zeros`) and `"0.#"` with `decimals` places:
/// .NET takes 15 significant digits, then rounds half away from zero.
pub fn dotnet_custom_fixed(value: f64, decimals: usize, keep_zeros: bool, nf: &NumberFormat) -> String {
    if !value.is_finite() {
        return dotnet_double(value, nf);
    }
    let s = format!("{:.14e}", value.abs());
    let (mantissa, e) = s.split_once('e').unwrap_or((&s, "0"));
    let e: i32 = e.parse().unwrap_or(0);
    let digits: Vec<u8> = mantissa.bytes().filter(u8::is_ascii_digit).map(|b| b - b'0').collect();
    // Value = 0.d1d2d3… × 10^(e+1). Integer digits = e+1 (may be ≤ 0).
    let int_len = e + 1;
    let keep = (int_len + decimals as i32).max(0) as usize;
    let mut kept: Vec<u8> = digits.iter().copied().take(keep).collect();
    kept.resize(keep, 0);
    let round_up = digits.get(keep).is_some_and(|&d| d >= 5);
    let mut int_len = int_len;
    if round_up {
        let mut i = kept.len();
        loop {
            if i == 0 {
                kept.insert(0, 1);
                int_len += 1;
                break;
            }
            i -= 1;
            if kept[i] == 9 {
                kept[i] = 0;
            } else {
                kept[i] += 1;
                break;
            }
        }
    }
    // Left-pad so there is at least one integer digit.
    let mut all = kept;
    let int_digits = int_len.max(0) as usize;
    if int_len < 1 {
        let pad = (1 - int_len) as usize;
        let mut padded = vec![0u8; pad];
        padded.extend(all);
        all = padded;
    }
    let split = int_digits.max(1);
    let int_part: String = all[..split].iter().map(|d| (b'0' + d) as char).collect();
    let int_part = int_part.trim_start_matches('0');
    let int_part = if int_part.is_empty() { "0" } else { int_part };
    let mut frac: String = all[split..].iter().map(|d| (b'0' + d) as char).collect();
    frac.truncate(decimals);
    while frac.len() < decimals {
        frac.push('0');
    }
    if !keep_zeros {
        while frac.ends_with('0') {
            frac.pop();
        }
    }
    let negative = value < 0.0 && (int_part != "0" || frac.chars().any(|c| c != '0'));
    let mut out = String::new();
    if negative {
        out.push('-');
    }
    out.push_str(int_part);
    if !frac.is_empty() {
        out.push_str(&nf.decimal);
        out.push_str(&frac);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn us() -> NumberFormat {
        NumberFormat::en_us()
    }

    #[test]
    fn file_size_format() {
        // Expected strings printed by the legacy FormatFileSize under .NET 8, en-US.
        let cases: &[(u64, &str)] = &[
            (0, "0 B"),
            (1023, "1023 B"),
            (1024, "1.0 KB"),
            (1280, "1.2 KB"),
            (1331, "1.3 KB"),
            (49971, "48.8 KB"),
            (52428, "51.2 KB"),
            (1048575, "1024.0 KB"),
            (1048576, "1.00 MB"),
            (1053818, "1.00 MB"),
            (5000000, "4.77 MB"),
            (1073741823, "1024.00 MB"),
            (1073741824, "1.00 GB"),
            (3221225472, "3.00 GB"),
            (1078984704, "1.00 GB"),
        ];
        for &(bytes, want) in cases {
            assert_eq!(format_file_size(bytes, &us()), want, "{bytes}");
        }
    }

    #[test]
    fn localized_separators() {
        let id = NumberFormat { decimal: ",".into(), group: ".".into(), group_sizes: vec![3] };
        assert_eq!(format_file_size(49971, &id), "48,8 KB");
        assert_eq!(format_count(49971, &id), "49.971");
        assert_eq!(dotnet_double(0.24, &id), "0,24");
    }

    #[test]
    fn count_format() {
        assert_eq!(format_count(0, &us()), "0");
        assert_eq!(format_count(999, &us()), "999");
        assert_eq!(format_count(1000, &us()), "1,000");
        assert_eq!(format_count(1234567, &us()), "1,234,567");
        let hi = NumberFormat { group_sizes: vec![3, 2], ..us() };
        assert_eq!(format_count(1234567, &hi), "12,34,567");
        let once = NumberFormat { group_sizes: vec![3, 0], ..us() };
        assert_eq!(format_count(1234567, &once), "1234,567");
    }

    #[test]
    fn win32_grouping() {
        assert_eq!(parse_win32_grouping("3;0"), vec![3]);
        assert_eq!(parse_win32_grouping("3;2;0"), vec![3, 2]);
        assert_eq!(parse_win32_grouping("3"), vec![3, 0]);
        assert_eq!(parse_win32_grouping("0"), vec![0]);
    }

    #[test]
    fn round_like_math_round() {
        // Oracle: Math.Round(x, 2) for megapixels and Math.Round(x, 1) for DPI.
        let mp = |w: u32, h: u32| round_digits(w as f64 * h as f64 / 1e6, 2);
        assert_eq!(mp(640, 380), 0.24);
        assert_eq!(mp(1, 1), 0.0);
        assert_eq!(mp(1225, 1000), 1.23);
        assert_eq!(mp(3504, 2336), 8.19);
        assert_eq!(mp(25, 1000), 0.02);
        assert_eq!(mp(35, 1000), 0.04);
        assert_eq!(mp(125, 100), 0.01);
        assert_eq!(round_digits(37.795, 1), 37.8);
        assert_eq!(round_digits(72.25, 1), 72.2);
        assert_eq!(round_digits(72.35, 1), 72.4);
        assert_eq!(round_digits(3779.0 * 0.0254, 1), 96.0);
    }

    #[test]
    fn dpi_prints_like_csharp_double() {
        assert_eq!(dotnet_double(96.0, &us()), "96");
        assert_eq!(dotnet_double(72.5, &us()), "72.5");
        assert_eq!(dotnet_double(12.0, &us()), "12");
        assert_eq!(dotnet_double(0.24, &us()), "0.24");
        assert_eq!(dotnet_double(0.0, &us()), "0");
        assert_eq!(dotnet_double(0.0001, &us()), "0.0001");
        assert_eq!(dotnet_double(0.00001, &us()), "1E-05");
        assert_eq!(dotnet_double(1e15, &us()), "1E+15");
        assert_eq!(dotnet_double(123456789012345680.0, &us()), "1.2345678901234568E+17");
    }

    #[test]
    fn custom_formats() {
        // "0.0" (f-number) and "0.#" (focal length), checked against MetadataExtractor output.
        assert_eq!(dotnet_custom_fixed(2.8, 1, true, &us()), "2.8");
        assert_eq!(dotnet_custom_fixed(25.0, 1, true, &us()), "25.0");
        assert_eq!(dotnet_custom_fixed(6.3, 1, true, &us()), "6.3");
        assert_eq!(dotnet_custom_fixed(2.25, 1, true, &us()), "2.3");
        assert_eq!(dotnet_custom_fixed(9.96, 1, true, &us()), "10.0");
        assert_eq!(dotnet_custom_fixed(0.04, 1, true, &us()), "0.0");
        assert_eq!(dotnet_custom_fixed(4.2, 1, false, &us()), "4.2");
        assert_eq!(dotnet_custom_fixed(75.0, 1, false, &us()), "75");
        assert_eq!(dotnet_custom_fixed(17.7, 1, false, &us()), "17.7");
        assert_eq!(dotnet_custom_fixed(4.35, 1, false, &us()), "4.4");
        assert_eq!(dotnet_custom_fixed(0.96, 1, false, &us()), "1");
        assert_eq!(dotnet_custom_fixed(1234.5, 1, false, &us()), "1234.5");
    }
}
