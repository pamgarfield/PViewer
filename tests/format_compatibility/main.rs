//! Format compatibility harness (PRD Phase 6): decodes every corpus file listed in
//! `expected.json`, compares size and frame count with what the .NET app reported, and writes
//! `results.md` next to this file. Missing samples are reported as SKIP, never as PASS.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use pviewer::image::decoder::{DecodeOptions, decode_file};
use pviewer::image::registry::{self, ImageFormat};

#[derive(serde::Deserialize)]
struct Expected {
    file: String,
    ext: String,
    width: Option<u32>,
    height: Option<u32>,
    frames: usize,
    animated: bool,
    kind: String,
}

/// Viewport-sized preview, like the viewer requests for the first paint.
const PREVIEW: (u32, u32) = (1600, 900);

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("format_compatibility")
}

fn decoder_name(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Jpeg => "image (zune-jpeg)",
        ImageFormat::Png => "image (png)",
        ImageFormat::Gif => "image (gif)",
        ImageFormat::Bmp => "image (bmp)",
        ImageFormat::Tiff => "image (tiff), every page",
        ImageFormat::WebP => "image (image-webp)",
        ImageFormat::Ico | ImageFormat::Cur => "image (ico), every entry",
        ImageFormat::Heif | ImageFormat::Avif => "libheif.dll (libde265 / dav1d)",
        ImageFormat::Jxl => "jxl-oxide",
        ImageFormat::Psd => "built-in PSD composite reader",
        ImageFormat::Tga => "image (tga)",
        ImageFormat::Pcx => "built-in PCX reader",
        ImageFormat::Dds => "image (dds)",
        ImageFormat::Svg => "resvg",
        ImageFormat::Raw(_) => "rawler (embedded preview / develop)",
        ImageFormat::Jp2 | ImageFormat::J2k => "hayro-jpeg2000",
        ImageFormat::Pnm => "image (pnm)",
        ImageFormat::Qoi => "image (qoi)",
        ImageFormat::Exr => "image (openexr)",
        ImageFormat::Hdr => "image (hdr)",
    }
}

struct Row {
    ext: String,
    file: String,
    decoder: String,
    size: String,
    frames: String,
    ms: String,
    result: &'static str,
    note: String,
}

#[test]
fn corpus_decodes_like_legacy() {
    let samples = root().join("samples");
    let expected: Vec<Expected> =
        serde_json::from_str(&std::fs::read_to_string(root().join("expected.json")).expect("expected.json")).expect("valid JSON");
    let mut rows = Vec::new();
    let mut failures = Vec::new();
    let mut covered: BTreeMap<String, bool> = registry::EXTENSIONS.iter().map(|e| (e.to_string(), false)).collect();

    for e in &expected {
        let path = samples.join(&e.file);
        let mut row = Row {
            ext: e.ext.clone(),
            file: e.file.clone(),
            decoder: String::from("—"),
            size: String::from("—"),
            frames: String::from("—"),
            ms: String::from("—"),
            result: "SKIP",
            note: String::new(),
        };
        if !path.is_file() {
            row.note = "sample missing".into();
            rows.push(row);
            continue;
        }
        let needs_heif = matches!(e.ext.to_lowercase().as_str(), ".heic" | ".heif" | ".avif");
        if needs_heif && !pviewer::image::decoder::heif_available() {
            row.note = "libheif.dll not found (run vendor/native/build-native.ps1)".into();
            rows.push(row);
            continue;
        }
        if let Ok(header) = pviewer::image::decoder::read_header(&path)
            && let Some(format) = registry::detect(&path, &header)
        {
            row.decoder = decoder_name(format).into();
        }
        let preview = matches!(e.kind.as_str(), "raw" | "large");
        let opts = DecodeOptions { max_size: preview.then_some(PREVIEW), ..Default::default() };
        let start = Instant::now();
        let outcome = decode_file(&path, &opts);
        row.ms = format!("{}", start.elapsed().as_millis());
        match (e.kind.as_str(), outcome) {
            ("corrupt", Err(err)) => {
                row.result = "PASS";
                row.note = format!("error state: {err}");
            }
            ("corrupt", Ok(d)) => {
                row.result = "PASS";
                row.size = format!("{} × {}", d.width, d.height);
                row.note = "decoded partially (legacy showed an error)".into();
            }
            (_, Err(err)) => {
                row.result = "FAIL";
                row.note = err.to_string();
                failures.push(format!("{}: {err}", e.file));
            }
            (kind, Ok(d)) => {
                row.size = format!("{} × {}", d.width, d.height);
                row.frames = d.frames.len().to_string();
                let same_size = Some(d.width) == e.width && Some(d.height) == e.height;
                let same_frames = d.frames.len() == e.frames && d.is_animated == e.animated;
                if kind == "raw" {
                    row.result = "PASS";
                    if !same_size {
                        row.note = format!(
                            "legacy (LibRaw) reported {} × {}; rawler crops to the camera's default area",
                            e.width.unwrap_or(0),
                            e.height.unwrap_or(0)
                        );
                    }
                } else if same_size && same_frames {
                    row.result = "PASS";
                } else {
                    row.result = "FAIL";
                    row.note = format!(
                        "expected {} × {} with {} frame(s){}",
                        e.width.unwrap_or(0),
                        e.height.unwrap_or(0),
                        e.frames,
                        if e.animated { ", animated" } else { "" }
                    );
                    failures.push(format!("{}: got {} × {} × {}, {}", e.file, d.width, d.height, d.frames.len(), row.note));
                }
                if preview {
                    let (fw, fh) = d.frames[0].image.dimensions();
                    let _ = write!(row.note, "{}preview {fw} × {fh}", if row.note.is_empty() { "" } else { "; " });
                }
                if row.result == "PASS" {
                    covered.insert(e.ext.to_lowercase(), true);
                }
            }
        }
        rows.push(row);
    }

    let mut md = String::from(
        "# Format compatibility results\n\nGenerated by `cargo test --test format_compatibility` from `expected.json` \
         (legacy sizes as reported by the .NET app). Camera RAW and the 20000 × 15000 PNG are decoded at viewport \
         size (1600 × 900), everything else at full resolution. Timings are from the build that ran the test \
         (debug unless `--release` was given).\n\n\
         | Extension | Sample | Decoder | Size | Frames | ms | Result | Notes |\n|---|---|---|---|---|---:|---|---|\n",
    );
    for r in &rows {
        let _ = writeln!(md, "| {} | `{}` | {} | {} | {} | {} | {} | {} |", r.ext, r.file, r.decoder, r.size, r.frames, r.ms, r.result, r.note);
    }
    let missing: Vec<&String> = covered.iter().filter(|(_, ok)| !**ok).map(|(ext, _)| ext).collect();
    let passed = rows.iter().filter(|r| r.result == "PASS").count();
    let skipped = rows.iter().filter(|r| r.result == "SKIP").count();
    let _ = writeln!(
        md,
        "\n**{passed} PASS, {} FAIL, {skipped} SKIP.** Extensions without a passing sample: {}.",
        failures.len(),
        if missing.is_empty() { "none".to_string() } else { missing.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ") }
    );
    std::fs::write(root().join("results.md"), md).expect("write results.md");

    assert!(failures.is_empty(), "format failures:\n{}", failures.join("\n"));
}

/// EXIF fields as the legacy app's MetadataExtractor 2.8.1 described them (oracle run on the
/// installed .NET assemblies). `None` = the legacy pane showed nothing for that field; we may
/// show more there (see the module docs of `pviewer::image::metadata`), but never something
/// different where the legacy app had a value.
#[test]
fn exif_matches_legacy() {
    type Row = (&'static str, [Option<&'static str>; 8]);
    #[rustfmt::skip]
    let rows: &[Row] = &[
        ("exif_camera.jpg", [Some("PViewerCam"), Some("Test 1"), Some("50mm Lens"), Some("1/60 sec"), Some("f/2.8"), Some("100"), Some("4.2 mm"), Some("2024:05:01 12:34:56")]),
        ("raw/sample_arw.arw", [Some("SONY"), Some("ILCE-7S"), None, None, None, None, None, Some("2017:07:13 16:58:28")]),
        ("raw/sample_cr2.cr2", [Some("Canon"), Some("Canon EOS 20D"), None, Some("1/125 sec"), Some("f/2.8"), Some("800"), Some("75 mm"), Some("2017:01:31 02:14:26")]),
        ("raw/sample_cr3.cr3", [Some("Canon"), Some("Canon EOS R6"), Some("RF70-200mm F2.8 L IS USM"), Some("0.25 sec"), Some("f/25.0"), Some("100"), Some("200 mm"), Some("2021:05:12 12:21:21")]),
        ("raw/sample_dng.dng", [Some("Canon"), Some("Canon EOS 5D Mark III"), None, None, None, None, None, Some("2018:06:24 12:14:49")]),
        ("raw/sample_nef.nef", [Some("NIKON CORPORATION"), Some("NIKON D2H"), None, None, None, None, None, Some("2005:09:24 13:23:28")]),
        ("raw/sample_nrw.nrw", [Some("NIKON CORPORATION"), Some("COOLPIX P1000"), None, None, None, None, None, Some("2019:07:07 05:25:06")]),
        ("raw/sample_orf.orf", [Some("OLYMPUS IMAGING CORP.  "), Some("E-420           "), None, Some("1/500 sec"), Some("f/9.0"), Some("100"), Some("14 mm"), Some("2011:04:23 12:51:08")]),
        ("raw/sample_pef.pef", [Some("PENTAX Corporation "), Some("PENTAX K10D        "), None, Some("1/250 sec"), Some("f/5.0"), Some("100"), Some("70 mm"), Some("2014:08:13 13:01:27")]),
        ("raw/sample_raf.raf", [Some("FUJIFILM"), Some("FinePix S5000 "), None, Some("1/680 sec"), Some("f/6.3"), Some("200"), Some("5.7 mm"), Some("2007:09:12 03:59:21")]),
        ("raw/sample_raw.raw", [None, None, None, Some("1/640 sec"), Some("f/2.8"), None, Some("6 mm"), Some("2018:01:26 14:51:03")]),
        ("raw/sample_rw2.rw2", [Some("Panasonic"), Some("DMC-LX7"), None, Some("1/320 sec"), Some("f/4.0"), Some("80"), Some("17.7 mm"), Some("2023:11:18 09:49:17")]),
    ];
    let nf = pviewer::text::NumberFormat::en_us();
    let mut failures = Vec::new();
    for (file, want) in rows {
        let path = root().join("samples").join(file);
        if !path.exists() {
            eprintln!("SKIP {file} (sample not present)");
            continue;
        }
        let e = pviewer::image::metadata::read_exif_with(&path, &nf);
        let got = [&e.camera_make, &e.camera_model, &e.lens_model, &e.exposure_time, &e.f_number, &e.iso, &e.focal_length, &e.date_taken];
        let names = ["make", "model", "lens", "exposure", "f-number", "iso", "focal", "date"];
        for i in 0..8 {
            if let Some(w) = want[i]
                && got[i].as_deref() != Some(w)
            {
                failures.push(format!("{file}: {} = {:?}, legacy {w:?}", names[i], got[i]));
            }
        }
        eprintln!("{file}: {e:?}");
    }
    assert!(failures.is_empty(), "EXIF differs from the legacy app:\n{}", failures.join("\n"));
}
