//! Performance and reliability against the PRD targets (see docs/performance-baseline.md).
//!
//! Run on demand with an optimised build (it launches PViewer.exe about 65 times):
//!
//! ```text
//! cargo test --release --test performance -- --ignored --nocapture
//! ```
//!
//! Writes `tests/performance/results.md`. Every launch uses a throw-away data directory
//! (`PVIEWER_DATA_DIR`); the test images are generated into a temporary folder.

use std::ffi::c_void;
use std::fmt::Write as _;
use std::fs;
use std::io::BufWriter;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

const RUNS: usize = 5;
const RELIABILITY_CYCLES: usize = 20;
const TIMEOUT: Duration = Duration::from_secs(120);
/// PRD: working set about 110 MB or less (legacy: 130.5 MB with a standard image).
const RAM_TARGET_MB: f64 = 110.0;
/// Images stepped through per navigation launch.
const NAV_FILES: usize = 6;
/// PRD §8 folder navigation: "1–3 ms", to be matched or bettered (median of the steps).
const NAV_TARGET_MS: u64 = 3;
/// PRD §8 install size of the legacy app (`C:\Program Files\PViewer`), to be undercut.
const LEGACY_INSTALL_MB: f64 = 233.0;

#[repr(C)]
#[derive(Default)]
struct ProcessMemoryCounters {
    cb: u32,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn K32GetProcessMemoryInfo(process: *mut c_void, counters: *mut ProcessMemoryCounters, cb: u32) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn EnumWindows(callback: unsafe extern "system" fn(*mut c_void, isize) -> i32, lparam: isize) -> i32;
    fn GetWindowThreadProcessId(hwnd: *mut c_void, pid: *mut u32) -> u32;
    fn GetClassNameW(hwnd: *mut c_void, name: *mut u16, max: i32) -> i32;
    fn PostMessageW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> i32;
}

const WM_CLOSE: u32 = 0x0010;
const WM_KEYDOWN: u32 = 0x0100;
const WM_KEYUP: u32 = 0x0101;
const VK_RIGHT: usize = 0x27;
/// Right arrow: scan code 0x4D, extended key; key up also sets the previous-state and transition bits.
const RIGHT_DOWN: isize = 0x014D_0001;
const RIGHT_UP: isize = 0xC14D_0001_u32 as isize;
/// Time for the neighbours of the shown image to be prefetched before the next key press.
const PREFETCH_SETTLE: Duration = Duration::from_millis(1000);

/// The PViewer window of process `pid` (winit's window class), once it exists.
fn main_window(pid: u32) -> Option<*mut c_void> {
    struct Search {
        pid: u32,
        found: *mut c_void,
    }
    unsafe extern "system" fn visit(hwnd: *mut c_void, search: isize) -> i32 {
        // SAFETY: `search` is the `Search` that main_window passes to EnumWindows, alive during it.
        let search = unsafe { &mut *(search as *mut Search) };
        let (mut pid, mut class) = (0, [0u16; 32]);
        // SAFETY: queries on a handle EnumWindows passed; both out-buffers are locals.
        let len = unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
            GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32)
        };
        if pid == search.pid && String::from_utf16_lossy(&class[..len.max(0) as usize]) == "Window Class" {
            search.found = hwnd;
            return 0;
        }
        1
    }
    let mut search = Search { pid, found: std::ptr::null_mut() };
    // SAFETY: `visit` runs only during this call, while `search` is alive.
    unsafe { EnumWindows(visit, (&raw mut search) as isize) };
    (!search.found.is_null()).then_some(search.found)
}

/// Kills the PViewer process if a check gives up on it.
struct KillOnDrop(std::process::Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

/// (working set, peak working set) in MB of a process whose handle is still open (it may have exited).
fn working_set_mb(handle: *mut c_void) -> (f64, f64) {
    let mut c = ProcessMemoryCounters { cb: size_of::<ProcessMemoryCounters>() as u32, ..Default::default() };
    // SAFETY: `handle` belongs to a `Child` that is still alive (not dropped); `c` is sized by `cb`.
    let ok = unsafe { K32GetProcessMemoryInfo(handle, &mut c, c.cb) } != 0;
    let mb = |bytes: usize| bytes as f64 / (1024.0 * 1024.0);
    if ok { (mb(c.working_set_size), mb(c.peak_working_set_size)) } else { (f64::NAN, f64::NAN) }
}

struct Launch {
    exit_code: Option<i32>,
    shown_ms: Option<u64>,
    peak_mb: f64,
    /// Working set about 250 ms before the automatic exit: the image is shown and the app idle.
    steady_mb: f64,
    errors: bool,
    crash_log: bool,
}

/// Opens `file` in PViewer.exe with `/auto-exit` and reads the outcome back from its log.
fn launch(file: &Path) -> Launch {
    let data = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_PViewer"))
        .arg(file)
        .arg("/auto-exit")
        .env("PVIEWER_DATA_DIR", data.path())
        .env_remove("PVIEWER_LOG_LEVEL")
        .env_remove("PVIEWER_LOG_PATHS")
        .spawn()
        .expect("PViewer.exe could not be started");
    let deadline = Instant::now() + TIMEOUT;
    let mut samples: Vec<(Instant, f64)> = Vec::new();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("PViewer.exe did not exit within {TIMEOUT:?}");
        }
        samples.push((Instant::now(), working_set_mb(child.as_raw_handle()).0));
        std::thread::sleep(Duration::from_millis(20));
    };
    let exited = Instant::now();
    let peak_mb = working_set_mb(child.as_raw_handle()).1;
    let steady_mb = samples.iter().rev().find(|(t, _)| exited.duration_since(*t) >= Duration::from_millis(250)).map_or(f64::NAN, |s| s.1);
    let log = read_logs(data.path());
    Launch {
        exit_code: status.code(),
        shown_ms: shown_ms(&log),
        peak_mb,
        steady_mb,
        errors: log.contains("[ERR]"),
        crash_log: data.path().join("logs").join("unhandled.txt").exists(),
    }
}

/// The text of every log file in data directory `data` (readable while PViewer writes it).
fn read_logs(data: &Path) -> String {
    let mut log = String::new();
    for entry in fs::read_dir(data.join("logs")).into_iter().flatten().flatten() {
        if entry.path().extension().is_some_and(|e| e == "log") {
            log.push_str(&fs::read_to_string(entry.path()).unwrap_or_default());
        }
    }
    log
}

/// `Image shown in 49 ms (full): <.png file>` → 49.
fn shown_ms(log: &str) -> Option<u64> {
    let rest = &log[log.find("Image shown in ")? + "Image shown in ".len()..];
    rest[..rest.find(" ms")?].trim().parse().ok()
}

/// Every `Image shown` time of `log`, in order.
fn shown_times(log: &str) -> Vec<u64> {
    log.lines().filter_map(shown_ms).collect()
}

/// Waits until the log in `data` has `count` `Image shown` lines; false when PViewer exited or
/// [`TIMEOUT`] passed first.
fn wait_for_shown(child: &mut std::process::Child, data: &Path, count: usize) -> bool {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if shown_times(&read_logs(data)).len() >= count {
            return true;
        }
        if Instant::now() > deadline || child.try_wait().ok().flatten().is_some() {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

struct Navigation {
    /// `Image shown` times of the steps (the first image excluded).
    steps_ms: Vec<u64>,
    /// Every step shown, exit code 0 after WM_CLOSE, no `[ERR]` line and no crash log.
    clean: bool,
}

/// Folder navigation (PRD §8; legacy 1–3 ms, its `Image shown` times for prefetched neighbours):
/// opens the first of `files`, then presses Right once per further file, each time after the
/// neighbours had time to be prefetched, as when stepping through a folder.
fn navigate(files: &[PathBuf]) -> Navigation {
    let data = tempfile::tempdir().unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_PViewer"))
        .arg(&files[0])
        .env("PVIEWER_DATA_DIR", data.path())
        .env_remove("PVIEWER_LOG_LEVEL")
        .env_remove("PVIEWER_LOG_PATHS")
        .spawn()
        .expect("PViewer.exe could not be started");
    let mut child = KillOnDrop(child);
    let mut reached = wait_for_shown(&mut child.0, data.path(), 1);
    let window = if reached { main_window(child.0.id()) } else { None };
    if let Some(hwnd) = window {
        for step in 1..files.len() {
            std::thread::sleep(PREFETCH_SETTLE);
            // SAFETY: posting to a window of the child process; a stale handle makes the call fail.
            unsafe {
                PostMessageW(hwnd, WM_KEYDOWN, VK_RIGHT, RIGHT_DOWN);
                PostMessageW(hwnd, WM_KEYUP, VK_RIGHT, RIGHT_UP);
            }
            reached = wait_for_shown(&mut child.0, data.path(), step + 1);
            if !reached {
                break;
            }
        }
        // SAFETY: as above.
        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
    }
    let deadline = Instant::now() + TIMEOUT;
    let status = loop {
        match child.0.try_wait().unwrap() {
            Some(status) => break Some(status),
            None if Instant::now() > deadline => break None,
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let log = read_logs(data.path());
    let clean = reached
        && window.is_some()
        && status.and_then(|s| s.code()) == Some(0)
        && !log.contains("[ERR]")
        && !data.path().join("logs").join("unhandled.txt").exists();
    Navigation { steps_ms: shown_times(&log).into_iter().skip(1).collect(), clean }
}

/// The files installer\Install-PViewer.ps1 copies, without the Visual C++ runtime it adds only
/// when the installed one is older than the build's (or with `-AppLocalVcRuntime`).
fn installed_files() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = vec![PathBuf::from(env!("CARGO_BIN_EXE_PViewer")), root.join(r"assets\icons\PViewer.ico"), root.join(r"installer\Uninstall-PViewer.ps1")];
    for (dir, dlls_only) in [(r"vendor\native\x64", true), (r"vendor\native\licenses", false)] {
        let mut found: Vec<PathBuf> = fs::read_dir(root.join(dir))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && (!dlls_only || p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dll"))))
            .collect();
        found.sort();
        files.extend(found);
    }
    files
}

fn median(values: &mut [u64]) -> u64 {
    values.sort_unstable();
    values[values.len() / 2]
}

/// A 12 MP photo-like test image: smooth gradients with a little noise.
fn photo(width: u32, height: u32) -> image::RgbImage {
    let mut seed = 0x2545_F491_u32;
    image::RgbImage::from_fn(width, height, |x, y| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let n = (seed & 15) as i32 - 8;
        let r = (x * 255 / width) as i32 + n;
        let g = (y * 255 / height) as i32 + n;
        let b = (((x + y) / 7) % 256) as i32 + n;
        image::Rgb([r.clamp(0, 255) as u8, g.clamp(0, 255) as u8, b.clamp(0, 255) as u8])
    })
}

struct Case {
    label: String,
    file: PathBuf,
    /// Upper bound for the median "Image shown" time, from the legacy measurements.
    target_ms: Option<u64>,
    note: &'static str,
}

fn corpus(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("format_compatibility").join("samples").join(name)
}

#[test]
#[ignore = "launches PViewer.exe about 65 times; run with --release -- --ignored --nocapture"]
fn performance_and_reliability_against_the_prd_targets() {
    let work = tempfile::tempdir().unwrap();
    // One folder per image: the viewer prefetches folder neighbours, which would add their
    // decoding to the memory of the case being measured.
    let folder = |name: &str| {
        let dir = work.path().join(name);
        fs::create_dir(&dir).unwrap();
        dir
    };
    let img = photo(4000, 3000);
    let jpg = folder("jpg").join("photo-12mp.jpg");
    image::codecs::jpeg::JpegEncoder::new_with_quality(BufWriter::new(fs::File::create(&jpg).unwrap()), 90).encode_image(&img).unwrap();
    let png = folder("png").join("photo-12mp.png");
    img.save(&png).unwrap();
    let webp = folder("webp").join("photo-12mp.webp");
    image::codecs::webp::WebPEncoder::new_lossless(BufWriter::new(fs::File::create(&webp).unwrap())).encode(img.as_raw(), 4000, 3000, image::ExtendedColorType::Rgb8).unwrap();
    drop(img);
    let screen_png = folder("screen").join("screenshot-1080p.png");
    photo(1920, 1080).save(&screen_png).unwrap();
    let nav = folder("nav");
    let nav_files: Vec<PathBuf> = (1..=NAV_FILES)
        .map(|i| {
            let file = nav.join(format!("photo-{i:02}.jpg"));
            fs::copy(&jpg, &file).unwrap();
            file
        })
        .collect();

    let mut cases = vec![
        Case { label: "JPG 4000×3000".into(), file: jpg.clone(), target_ms: Some(250), note: "legacy WIC JPG/JPEG: 69–247 ms" },
        Case { label: "PNG 1920×1080".into(), file: screen_png, target_ms: Some(250), note: "legacy WIC PNG: 57–187 ms" },
        Case { label: "PNG 4000×3000".into(), file: png, target_ms: None, note: "no legacy measurement at this size" },
        Case { label: "WebP 4000×3000 (lossless)".into(), file: webp, target_ms: Some(3300), note: "legacy Magick fallback: 3,285 ms" },
        Case { label: "HEIC (corpus sample)".into(), file: corpus("sample_heic.heic"), target_ms: Some(6600), note: "legacy Magick fallback: 6,602 ms; small sample" },
    ];
    for (name, label) in [("large/huge_20000x15000.png", "PNG 20000×15000 (stress)"), ("raw/sample_cr2.cr2", "CR2 (RAW)"), ("raw/sample_raf.raf", "RAF (RAW, rawler panics, recovered)")] {
        let file = corpus(name);
        if file.exists() {
            cases.push(Case { label: label.into(), file, target_ms: None, note: "informative" });
        }
    }

    let mut report = String::new();
    writeln!(report, "# Performance results").unwrap();
    writeln!(report).unwrap();
    writeln!(report, "Generated by `cargo test --release --test performance -- --ignored --nocapture` ({}).", chrono::Local::now().format("%Y-%m-%d %H:%M")).unwrap();
    writeln!(report, "Same machine as the legacy baseline (docs/performance-baseline.md), 125 % scaling, cold launches.").unwrap();
    writeln!(report, "\"Shown\" is the `Image shown in N ms` log line (same definition as the legacy log), median of {RUNS} launches.").unwrap();
    writeln!(report, "\"Steady WS\" is the working set ~250 ms before the automatic exit (image shown, idle; median); \"Peak WS\" the highest working set of the process.").unwrap();
    writeln!(report).unwrap();
    writeln!(report, "| Case | Shown median (ms) | Min–max (ms) | Target (ms) | Steady WS (MB) | Peak WS (MB) | Result | Note |").unwrap();
    writeln!(report, "|---|---:|---:|---:|---:|---:|---|---|").unwrap();

    let mut failures = Vec::new();
    let (mut standard_steady_mb, mut standard_peak_mb) = (0.0, 0.0);
    for case in &cases {
        let launches: Vec<Launch> = (0..RUNS).map(|_| launch(&case.file)).collect();
        let mut shown: Vec<u64> = launches.iter().filter_map(|l| l.shown_ms).collect();
        // A failed measurement is NaN; f64::max would hide it (and report 0.0 if all failed).
        let peak = launches.iter().map(|l| l.peak_mb).filter(|v| v.is_finite()).reduce(f64::max).unwrap_or(f64::NAN);
        let mut steady: Vec<f64> = launches.iter().map(|l| l.steady_mb).filter(|v| v.is_finite()).collect();
        steady.sort_by(f64::total_cmp);
        let steady = steady.get(steady.len() / 2).copied().unwrap_or(f64::NAN);
        if case.file == jpg {
            (standard_steady_mb, standard_peak_mb) = (steady, peak);
        }
        let ok = launches.iter().all(|l| l.exit_code == Some(0) && !l.crash_log && !l.errors) && shown.len() == RUNS;
        let (med, range) = if shown.is_empty() {
            (None, "–".to_string())
        } else {
            let (min, max) = (*shown.iter().min().unwrap(), *shown.iter().max().unwrap());
            (Some(median(&mut shown)), format!("{min}–{max}"))
        };
        let within = match (med, case.target_ms) {
            (Some(m), Some(t)) => m <= t,
            (_, None) => true,
            (None, Some(_)) => false,
        };
        if !ok {
            failures.push(format!("{}: a launch failed, crashed, logged an error or showed nothing", case.label));
        } else if !within {
            failures.push(format!("{}: median {} ms is over the {} ms target", case.label, med.unwrap_or(0), case.target_ms.unwrap_or(0)));
        }
        let result = if !ok { "FAIL" } else if !within { "SLOW" } else { "PASS" };
        let target = case.target_ms.map_or("–".to_string(), |t| format!("≤ {t}"));
        let med = med.map_or("–".to_string(), |m| m.to_string());
        writeln!(report, "| {} | {med} | {range} | {target} | {steady:.1} | {peak:.1} | {result} | {} |", case.label, case.note).unwrap();
        println!("{}: median {med} ms ({range}), steady {steady:.1} MB, peak {peak:.1} MB, {result}", case.label);
    }

    // PRD §8: "RAM saat dibuka ±110 MB", to be lowered: the working set with an image open.
    let ram_ok = standard_steady_mb <= RAM_TARGET_MB;
    if !ram_ok {
        failures.push(format!("working set with the 12 MP JPG open is {standard_steady_mb:.1} MB (target ≤ {RAM_TARGET_MB} MB)"));
    }

    let navigations: Vec<Navigation> = (0..RUNS).map(|_| navigate(&nav_files)).collect();
    let mut steps: Vec<u64> = navigations.iter().flat_map(|n| n.steps_ms.iter().copied()).collect();
    let step_count = steps.len();
    let nav_clean = navigations.iter().all(|n| n.clean) && step_count == RUNS * (NAV_FILES - 1);
    let (nav_median, nav_range) = match (steps.iter().min().copied(), steps.iter().max().copied()) {
        (Some(min), Some(max)) => (Some(median(&mut steps)), format!("{min}–{max}")),
        _ => (None, "–".to_string()),
    };
    let nav_within = nav_median.is_some_and(|m| m <= NAV_TARGET_MS);
    if !nav_clean {
        failures.push("folder navigation: a launch failed, crashed, logged an error or a step showed nothing".to_string());
    } else if !nav_within {
        failures.push(format!("folder navigation: median {} ms is over the {NAV_TARGET_MS} ms target", nav_median.unwrap_or(0)));
    }
    let nav_result = if !nav_clean { "FAIL" } else if !nav_within { "SLOW" } else { "PASS" };
    let nav_median = nav_median.map_or("–".to_string(), |m| m.to_string());
    println!("Folder navigation: {step_count} steps, median {nav_median} ms ({nav_range}), {nav_result}");

    let installed: Vec<(PathBuf, u64)> = installed_files()
        .into_iter()
        .map(|p| {
            let len = fs::metadata(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())).len();
            (p, len)
        })
        .collect();
    let mb = |bytes: u64| bytes as f64 / (1024.0 * 1024.0);
    let install_total: u64 = installed.iter().map(|(_, len)| len).sum();
    let install_dlls: u64 = installed.iter().filter(|(p, _)| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dll"))).map(|(_, len)| len).sum();
    let install_exe = installed[0].1;
    let install_ok = mb(install_total) < LEGACY_INSTALL_MB;
    if !install_ok {
        failures.push(format!("install size {:.1} MB is not below the legacy {LEGACY_INSTALL_MB} MB", mb(install_total)));
    }

    let started = Instant::now();
    let cycles: Vec<Launch> = (0..RELIABILITY_CYCLES).map(|_| launch(&jpg)).collect();
    let clean = cycles.iter().filter(|l| l.exit_code == Some(0) && !l.crash_log && !l.errors && l.shown_ms.is_some()).count();
    if clean != RELIABILITY_CYCLES {
        failures.push(format!("reliability: {clean} of {RELIABILITY_CYCLES} open/close cycles were clean"));
    }

    writeln!(report).unwrap();
    writeln!(report, "## Folder navigation").unwrap();
    writeln!(report).unwrap();
    writeln!(
        report,
        "Right arrow through {NAV_FILES} copies of the 12 MP JPG, each press one second after the previous image appeared (its neighbours prefetched), {RUNS} launches. \
         \"Shown\" as above; the legacy log's prefetched neighbours took 1–3 ms (median 2 ms)."
    )
    .unwrap();
    writeln!(report).unwrap();
    writeln!(report, "| Steps | Shown median (ms) | Min–max (ms) | Target (ms) | Result |").unwrap();
    writeln!(report, "|---:|---:|---:|---:|---|").unwrap();
    writeln!(report, "| {step_count} | {nav_median} | {nav_range} | ≤ {NAV_TARGET_MS} | {nav_result} |").unwrap();
    writeln!(report).unwrap();
    writeln!(report, "## Install size").unwrap();
    writeln!(report).unwrap();
    writeln!(
        report,
        "Files `installer\\Install-PViewer.ps1` copies: **{:.1} MB** (PViewer.exe {:.1} MB, HEIF/AVIF DLLs {:.1} MB, icon, uninstaller and licence texts {:.2} MB); \
         legacy ±{LEGACY_INSTALL_MB} MB (PRD: smaller is the aim) – {}. The three Visual C++ runtime DLLs (about 0.7 MB) are added only when the installed runtime \
         is older than the build's, or with `-AppLocalVcRuntime`.",
        mb(install_total),
        mb(install_exe),
        mb(install_dlls),
        mb(install_total - install_exe - install_dlls),
        if install_ok { "PASS" } else { "FAIL" }
    )
    .unwrap();
    writeln!(report).unwrap();
    writeln!(report, "## Memory").unwrap();
    writeln!(report).unwrap();
    writeln!(
        report,
        "Working set with the 12 MP JPG open: **{standard_steady_mb:.1} MB** (PRD target: lower than the legacy ±{RAM_TARGET_MB} MB) – {}. Peak while decoding: {standard_peak_mb:.1} MB.",
        if ram_ok { "PASS" } else { "FAIL" }
    )
    .unwrap();
    writeln!(report).unwrap();
    writeln!(report, "## Reliability").unwrap();
    writeln!(report).unwrap();
    writeln!(
        report,
        "{RELIABILITY_CYCLES} open/close cycles with the 12 MP JPG in {:.1} s: **{clean}/{RELIABILITY_CYCLES} clean** (exit code 0, image shown, no `[ERR]` line, no `logs\\unhandled.txt`).",
        started.elapsed().as_secs_f64()
    )
    .unwrap();
    let results = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("performance").join("results.md");
    fs::write(&results, report).unwrap();
    println!("Wrote {}", results.display());

    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
