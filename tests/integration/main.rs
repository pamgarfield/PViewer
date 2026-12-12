//! End-to-end tests that launch PViewer.exe.
//!
//! Every run gets a throw-away data directory (`PVIEWER_DATA_DIR`), so the user's settings,
//! recent files, logs and cache are never touched. The tests open windows briefly: the
//! automation switches (`/screenshot=`, `/auto-exit`) close them again.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(60);

/// Folder and file names that must never appear in a log (PRD §10).
const PRIVATE_FOLDER: &str = "pviewer-it-private-folder";
const PRIVATE_NAME: &str = "private-holiday-photo";

fn manifest_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn sample() -> PathBuf {
    manifest_dir().join("tests").join("ui").join("reference").join("sample-capture.png")
}

/// Runs PViewer.exe with `args`, using `data` as its data directory, and waits for it to exit.
fn run_viewer(data: &Path, args: &[OsString]) -> ExitStatus {
    let mut child = Command::new(env!("CARGO_BIN_EXE_PViewer"))
        .args(args)
        .env("PVIEWER_DATA_DIR", data)
        .env_remove("PVIEWER_LOG_PATHS")
        .env_remove("PVIEWER_LOG_LEVEL")
        .spawn()
        .expect("PViewer.exe could not be started");
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if let Some(status) = child.try_wait().expect("waiting for PViewer.exe") {
            return status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("PViewer.exe did not exit within {TIMEOUT:?}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn arg(s: impl Into<OsString>) -> OsString {
    s.into()
}

fn screenshot_arg(path: &Path) -> OsString {
    let mut a = OsString::from("/screenshot=");
    a.push(path);
    a
}

/// Everything written to `data\logs`, all files concatenated.
fn read_logs(data: &Path) -> String {
    let mut text = String::new();
    for entry in fs::read_dir(data.join("logs")).expect("logs folder") {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "log") {
            text.push_str(&fs::read_to_string(&path).unwrap());
        }
    }
    text
}

fn assert_no_crash_log(data: &Path) {
    assert!(!data.join("logs").join("unhandled.txt").exists(), "PViewer wrote logs\\unhandled.txt");
}

/// `RecentFiles` from settings.json; empty when nothing was saved yet.
fn recent_files(data: &Path) -> Vec<String> {
    let Ok(text) = fs::read_to_string(data.join("settings.json")) else { return Vec::new() };
    let json: serde_json::Value = serde_json::from_str(&text).expect("settings.json is JSON");
    json["RecentFiles"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default()
}

fn same_path(a: &str, b: &Path) -> bool {
    a.eq_ignore_ascii_case(&b.to_string_lossy())
}

fn load_rgba(path: &Path) -> image::RgbaImage {
    image::open(path).expect("the screenshot is a readable PNG").to_rgba8()
}

/// Share of pixels whose channels differ by more than 24 (as `tests/ui/compare.ps1`).
fn differing_share(a: &image::RgbaImage, b: &image::RgbaImage) -> f64 {
    assert_eq!(a.dimensions(), b.dimensions(), "screenshot sizes differ");
    let differing = a.pixels().zip(b.pixels()).filter(|(p, q)| p.0.iter().zip(q.0.iter()).any(|(x, y)| x.abs_diff(*y) > 24)).count();
    differing as f64 / (a.width() as f64 * a.height() as f64)
}

#[test]
fn opening_an_image_takes_a_screenshot_and_records_it_without_logging_its_path() {
    let data = tempfile::tempdir().unwrap();
    let pictures = tempfile::Builder::new().prefix(PRIVATE_FOLDER).tempdir().unwrap();
    let file = pictures.path().join(format!("{PRIVATE_NAME}.png"));
    fs::copy(sample(), &file).unwrap();
    let shot = data.path().join("shot.png");

    let status = run_viewer(data.path(), &[arg(&file), screenshot_arg(&shot), arg("/auto-exit")]);

    assert!(status.success(), "exit status {status}");
    let image = load_rgba(&shot);
    assert!(image.width() >= 400 && image.height() >= 300, "screenshot is only {}x{}", image.width(), image.height());

    // Remember Recent Files is on by default. Compare without printing the path.
    let recent = recent_files(data.path());
    assert!(recent.iter().any(|p| same_path(p, &file)), "the opened file is not in RecentFiles");

    let logs = read_logs(data.path());
    assert!(logs.contains("Image shown in"), "no 'Image shown' line in the log");
    assert!(logs.contains("<.png file>"), "the file is not described by its extension");
    assert!(!logs.contains(PRIVATE_FOLDER), "the log contains the folder name");
    assert!(!logs.contains(PRIVATE_NAME), "the log contains the file name");
    assert!(!logs.contains("[ERR]"), "the log contains errors");
    assert_no_crash_log(data.path());
}

#[test]
fn a_corrupt_file_leaves_the_landing_page() {
    let data = tempfile::tempdir().unwrap();
    let pictures = tempfile::tempdir().unwrap();
    let corrupt = pictures.path().join("broken.jpg");
    // A JPEG start-of-image marker followed by noise.
    let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xE0];
    bytes.extend((0..4096u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8));
    fs::write(&corrupt, bytes).unwrap();
    let landing = data.path().join("landing.png");
    let after_error = data.path().join("after-error.png");

    let status = run_viewer(data.path(), &[screenshot_arg(&landing), arg("/auto-exit")]);
    assert!(status.success(), "landing page run: exit status {status}");
    let status = run_viewer(data.path(), &[arg(&corrupt), screenshot_arg(&after_error), arg("/auto-exit")]);
    assert!(status.success(), "corrupt file run: exit status {status}");

    let share = differing_share(&load_rgba(&landing), &load_rgba(&after_error));
    assert!(share < 0.002, "{:.2} % of the pixels differ from the landing page", share * 100.0);
    let logs = read_logs(data.path());
    assert!(logs.contains("Failed to load image: <.jpg file>"), "the failed load is not logged");
    assert!(!logs.contains("broken.jpg"), "the log contains the file name");
    assert!(!recent_files(data.path()).iter().any(|p| same_path(p, &corrupt)), "a file that failed to open is in RecentFiles");
    assert_no_crash_log(data.path());
}

/// rawler 0.8 panics inside its RAF decoder on this SuperCCD sample; the RAW codec catches it
/// and shows the embedded JPEG. That must neither abort the process nor write a crash log.
#[test]
fn a_decoder_panic_is_recovered_without_a_crash_log() {
    let raf = manifest_dir().join("tests").join("format_compatibility").join("samples").join("raw").join("sample_raf.raf");
    if !raf.exists() {
        eprintln!("skipped: {} is not present (fetch-raw-samples.ps1 downloads it)", raf.display());
        return;
    }
    let data = tempfile::tempdir().unwrap();

    let status = run_viewer(data.path(), &[arg(&raf), arg("/auto-exit")]);

    assert!(status.success(), "exit status {status}");
    let logs = read_logs(data.path());
    assert!(logs.contains("Image shown in"), "the RAF file was not shown");
    assert!(!logs.contains("[ERR]"), "a caught decoder panic was logged as an error");
    let caught = logs.lines().find(|l| l.contains("[WRN] Caught panic: ")).expect("the caught panic is logged as a warning");
    assert!(caught.contains(" at rawler-"), "panic location not shortened to the crate folder: {caught}");
    assert!(!caught.contains(".cargo") && !caught.contains(r":\"), "build machine path in the log: {caught}");
    assert_no_crash_log(data.path());
}

#[test]
fn headless_conversion_converts_and_applies_edits() {
    let data = tempfile::tempdir().unwrap();
    let out = data.path().join("converted.jpg");
    let mut convert = OsString::from("/convert=");
    convert.push(&out);

    let status = run_viewer(data.path(), &[arg(sample()), arg("/rotate_r"), arg("/resize=120,120"), arg("/gray"), convert]);

    assert!(status.success(), "exit status {status}");
    assert!(out.exists(), "/convert did not write the output file");
    let img = image::open(&out).expect("converted jpeg is readable");
    assert!(img.width() <= 120 && img.height() <= 120, "unexpected dims {}x{}", img.width(), img.height());
    assert!(read_logs(data.path()).contains("Headless /convert succeeded."));
    assert_no_crash_log(data.path());
}
