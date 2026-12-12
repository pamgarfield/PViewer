//! Command-line parsing (counterpart of `CliParser.cs`).
//!
//! Switches start with any number of `/` or `-`, are case-insensitive, and unknown ones are
//! ignored, so IrfanView-style launch commands keep working. The first argument that is not a
//! switch is the file to open.

use std::ffi::OsString;
use std::path::PathBuf;

/// Everything the command line can ask for. Field meanings follow the legacy `CliOptions`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliOptions {
    pub file_path: Option<PathBuf>,
    pub full_screen: bool,
    pub full_screen_exit_on_esc: bool,
    pub start_slideshow: bool,
    pub slideshow_target: Option<String>,
    pub open_thumbnails: bool,
    pub convert_output_path: Option<String>,
    pub resize: Option<(u32, u32)>,
    pub crop_rect: Option<(u32, u32, u32, u32)>,
    pub lossless_jpeg_crop: bool,
    pub keep_aspect_ratio: bool,
    pub rotate_left: bool,
    pub rotate_right: bool,
    pub flip_horizontal: bool,
    pub flip_vertical: bool,
    pub grayscale: bool,
    pub jpeg_quality: Option<u8>,
    pub page_index: Option<u32>,
    pub print_and_close: bool,
    pub forced_theme: Option<String>,
    pub demo_state: Option<String>,
    pub auto_screenshot_path: Option<String>,
    pub auto_dump_uia_path: Option<String>,
    pub exit_after_automation: bool,
}

impl Default for CliOptions {
    fn default() -> Self {
        CliOptions {
            file_path: None,
            full_screen: false,
            full_screen_exit_on_esc: false,
            start_slideshow: false,
            slideshow_target: None,
            open_thumbnails: false,
            convert_output_path: None,
            resize: None,
            crop_rect: None,
            lossless_jpeg_crop: true,
            keep_aspect_ratio: true,
            rotate_left: false,
            rotate_right: false,
            flip_horizontal: false,
            flip_vertical: false,
            grayscale: false,
            jpeg_quality: None,
            page_index: None,
            print_and_close: false,
            forced_theme: None,
            demo_state: None,
            auto_screenshot_path: None,
            auto_dump_uia_path: None,
            exit_after_automation: false,
        }
    }
}

/// Parses the arguments after the program name (`std::env::args_os().skip(1)`).
pub fn parse<I: IntoIterator<Item = OsString>>(args: I) -> CliOptions {
    let mut options = CliOptions::default();
    for raw in args {
        let lossy = raw.to_string_lossy();
        let arg = lossy.trim();
        if arg.is_empty() {
            continue;
        }
        if arg.starts_with(['/', '-']) {
            apply_switch(&mut options, arg.trim_start_matches(['/', '-']));
        } else if options.file_path.is_none() {
            // A name that is not valid Unicode is kept byte-for-byte; it cannot carry quotes.
            options.file_path = Some(match raw.to_str() {
                Some(_) => PathBuf::from(unquote(arg)),
                None => PathBuf::from(raw.clone()),
            });
        }
    }
    if options.file_path.as_ref().is_some_and(|p| p.as_os_str().is_empty()) {
        options.file_path = None;
    }
    options
}

fn apply_switch(o: &mut CliOptions, norm: &str) {
    let value = |prefix: &str| -> Option<&str> {
        let head = norm.get(..prefix.len())?;
        head.eq_ignore_ascii_case(prefix).then(|| &norm[prefix.len()..])
    };
    match norm.to_ascii_lowercase().as_str() {
        "fs" => o.full_screen = true,
        "fs_exit" => {
            o.full_screen = true;
            o.full_screen_exit_on_esc = true;
        }
        "thumbs" => o.open_thumbnails = true,
        "rotate_l" => o.rotate_left = true,
        "rotate_r" => o.rotate_right = true,
        "hflip" => o.flip_horizontal = true,
        "vflip" => o.flip_vertical = true,
        "gray" => o.grayscale = true,
        "aspectratio" => o.keep_aspect_ratio = true,
        "print" => o.print_and_close = true,
        "slideshow" => o.start_slideshow = true,
        "auto-exit" => o.exit_after_automation = true,
        _ => {
            if value("print=").is_some() {
                o.print_and_close = true;
            } else if let Some(v) = value("file=") {
                o.file_path = Some(PathBuf::from(unquote(v)));
            } else if let Some(v) = value("slideshow=") {
                let target = unquote(v).to_string();
                o.start_slideshow = true;
                if o.file_path.as_ref().is_none_or(|p| p.as_os_str().is_empty()) {
                    o.file_path = Some(PathBuf::from(&target));
                }
                o.slideshow_target = Some(target);
            } else if let Some(v) = value("convert=") {
                o.convert_output_path = Some(unquote(v).to_string());
            } else if let Some(v) = value("jpgq=") {
                if let Some(q) = parse_int(v) {
                    o.jpeg_quality = Some(q.clamp(1, 100) as u8);
                }
            } else if let Some(v) = value("page=") {
                if let Some(p) = parse_int(v) {
                    o.page_index = Some(p.max(1) as u32);
                }
            } else if let Some(v) = value("resize=") {
                if let [w, h] = parse_tuple(v)[..] {
                    o.resize = Some((w.max(1) as u32, h.max(1) as u32));
                }
            } else if let Some(v) = value("crop=").or_else(|| value("jpg_crop=")) {
                if let [x, y, w, h] = parse_tuple(v)[..] {
                    o.crop_rect = Some((x.max(0) as u32, y.max(0) as u32, w.max(1) as u32, h.max(1) as u32));
                    o.lossless_jpeg_crop = true;
                }
            } else if let Some(v) = value("theme=") {
                o.forced_theme = Some(unquote(v).to_string());
            } else if let Some(v) = value("state=") {
                o.demo_state = Some(unquote(v).to_string());
            } else if let Some(v) = value("screenshot=") {
                o.auto_screenshot_path = Some(unquote(v).to_string());
            } else if let Some(v) = value("dump-uia=") {
                o.auto_dump_uia_path = Some(unquote(v).to_string());
            }
        }
    }
}

/// Like .NET `int.TryParse`: surrounding whitespace and a sign are fine, overflow is not.
fn parse_int(s: &str) -> Option<i32> {
    s.trim().parse().ok()
}

/// `(a,b,...)` → integers; any unparsable part makes the whole list empty.
fn parse_tuple(s: &str) -> Vec<i32> {
    let parts: Vec<&str> = s.trim_matches(['(', ')']).split(',').filter(|p| !p.is_empty()).collect();
    parts.iter().map(|p| parse_int(p)).collect::<Option<Vec<_>>>().unwrap_or_default()
}

fn unquote(value: &str) -> &str {
    let v = value.trim();
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') { &v[1..v.len() - 1] } else { v }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::path::PathBuf;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn defaults() {
        let o = parse(Vec::<OsString>::new());
        assert_eq!(o.file_path, None);
        assert!(o.lossless_jpeg_crop);
        assert!(o.keep_aspect_ratio);
        assert!(!o.full_screen);
        assert_eq!(o.jpeg_quality, None);
    }

    #[test]
    fn legacy_irfanview_args() {
        let o = parse(args(&[
            r"C:\Photos\vacation 01.jpg",
            "/fs",
            "/rotate_r",
            "/resize=(800,600)",
            "/jpgq=92",
            r"/convert=C:\Out\result.jpg",
        ]));
        assert_eq!(o.file_path, Some(PathBuf::from(r"C:\Photos\vacation 01.jpg")));
        assert!(o.full_screen);
        assert!(o.rotate_right);
        assert_eq!(o.resize, Some((800, 600)));
        assert_eq!(o.jpeg_quality, Some(92));
        assert_eq!(o.convert_output_path.as_deref(), Some(r"C:\Out\result.jpg"));
    }

    #[test]
    fn switch_prefixes_and_case() {
        let o = parse(args(&["-fs"]));
        assert!(o.full_screen && !o.full_screen_exit_on_esc);
        let o = parse(args(&["/FS_EXIT"]));
        assert!(o.full_screen && o.full_screen_exit_on_esc);
        let o = parse(args(&["--thumbs", "/HFLIP", "-vflip", "/gray", "/rotate_l", "/print=1", "/aspectratio"]));
        assert!(o.open_thumbnails && o.flip_horizontal && o.flip_vertical && o.grayscale && o.rotate_left);
        assert!(o.print_and_close && o.keep_aspect_ratio);
    }

    #[test]
    fn slideshow_sets_file_when_absent() {
        let o = parse(args(&[r#"/slideshow="D:\Pics""#]));
        assert!(o.start_slideshow);
        assert_eq!(o.slideshow_target.as_deref(), Some(r"D:\Pics"));
        assert_eq!(o.file_path, Some(PathBuf::from(r"D:\Pics")));

        let o = parse(args(&[r"E:\a.png", r"/slideshow=D:\Pics"]));
        assert_eq!(o.file_path, Some(PathBuf::from(r"E:\a.png")));
        assert_eq!(o.slideshow_target.as_deref(), Some(r"D:\Pics"));

        let o = parse(args(&["/slideshow"]));
        assert!(o.start_slideshow && o.slideshow_target.is_none());
    }

    #[test]
    fn file_switch_and_quotes() {
        let o = parse(args(&[r#"/file="C:\My Pics\x.jpg""#]));
        assert_eq!(o.file_path, Some(PathBuf::from(r"C:\My Pics\x.jpg")));
        let o = parse(args(&[r#""C:\q.jpg""#]));
        assert_eq!(o.file_path, Some(PathBuf::from(r"C:\q.jpg")));
    }

    #[test]
    fn clamps_like_legacy() {
        assert_eq!(parse(args(&["/jpgq=500"])).jpeg_quality, Some(100));
        assert_eq!(parse(args(&["/jpgq=0"])).jpeg_quality, Some(1));
        assert_eq!(parse(args(&["/jpgq=abc"])).jpeg_quality, None);
        assert_eq!(parse(args(&["/page=0"])).page_index, Some(1));
        assert_eq!(parse(args(&["/page=3"])).page_index, Some(3));
        assert_eq!(parse(args(&["/resize=(0,-5)"])).resize, Some((1, 1)));
        assert_eq!(parse(args(&["/resize=800x600"])).resize, None);
        let o = parse(args(&["/crop=(-3,4,0,9)"]));
        assert_eq!(o.crop_rect, Some((0, 4, 1, 9)));
        assert!(o.lossless_jpeg_crop);
        assert_eq!(parse(args(&["/jpg_crop=(1,2,3,4)"])).crop_rect, Some((1, 2, 3, 4)));
        assert_eq!(parse(args(&["/crop=(1,2,3)"])).crop_rect, None);
    }

    #[test]
    fn only_first_positional_is_the_file() {
        let o = parse(args(&[r"C:\one.jpg", r"C:\two.jpg"]));
        assert_eq!(o.file_path, Some(PathBuf::from(r"C:\one.jpg")));
    }

    #[test]
    fn unicode_and_long_paths_preserved() {
        let p = r"C:\Foto\Liburan Bali 🌴\IMG 01.jpg";
        assert_eq!(parse(args(&[p])).file_path, Some(PathBuf::from(p)));
        let long = format!(r"C:\{}\photo.jpg", "very long folder name ".repeat(14));
        assert!(long.len() > 300);
        assert_eq!(parse(args(&[&long])).file_path, Some(PathBuf::from(&long)));
    }

    #[test]
    fn blank_and_unknown_args_ignored() {
        let o = parse(args(&["", "   ", "/nonsense", "/zoom=3"]));
        assert_eq!(o, CliOptions::default());
    }

    #[test]
    fn automation_switches() {
        let o = parse(args(&[
            "/theme=dark",
            "/state=settings",
            r#"/screenshot="C:\out dir\o.png""#,
            r"/dump-uia=C:\t.json",
            "/auto-exit",
        ]));
        assert_eq!(o.forced_theme.as_deref(), Some("dark"));
        assert_eq!(o.demo_state.as_deref(), Some("settings"));
        assert_eq!(o.auto_screenshot_path.as_deref(), Some(r"C:\out dir\o.png"));
        assert_eq!(o.auto_dump_uia_path.as_deref(), Some(r"C:\t.json"));
        assert!(o.exit_after_automation);
    }
}
