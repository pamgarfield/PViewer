#![cfg_attr(not(test), windows_subsystem = "windows")]
//! PViewer.exe: command line, logging, crash log, headless /convert, then the window.

mod controller;
mod ui;

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use pviewer::cli::CliOptions;
use pviewer::image::processor::{ImageProcessor, ResampleFilterMode};

fn main() -> ExitCode {
    let options = pviewer::cli::parse(std::env::args_os().skip(1));

    let logs = pviewer::config::logs_dir();
    let _ = std::fs::create_dir_all(&logs);
    // Without a log file the viewer still works; there is just nothing to read afterwards.
    let log_guard = pviewer::logging::init(&logs).ok();
    pviewer::logging::install_panic_hook();
    install_crash_log(logs.join("unhandled.txt"));
    tracing::info!("PViewer {} started", env!("CARGO_PKG_VERSION"));

    if let Some(ref output_path) = options.convert_output_path {
        let code = run_headless_convert(&options, Path::new(output_path));
        tracing::info!("PViewer closed");
        drop(log_guard);
        return code;
    }

    let code = match controller::run(options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("The window could not be created: {e}");
            ExitCode::FAILURE
        }
    };
    tracing::info!("PViewer closed");
    drop(log_guard);
    code
}

/// Headless `/convert=<out>` pipeline: loads `options.file_path`, applies any CLI edits
/// (`/crop`, `/rotate_l`, `/rotate_r`, `/hflip`, `/vflip`, `/resize`, `/gray`), and writes
/// the output file.
fn run_headless_convert(options: &CliOptions, output_path: &Path) -> ExitCode {
    let Some(ref src) = options.file_path else {
        tracing::error!("Headless /convert requires an input file path.");
        return ExitCode::FAILURE;
    };
    let src_path = Path::new(src);
    let store = pviewer::config::SettingsStore::open_default();
    let quality = store.current.jpeg_quality.clamp(1, 100) as u8;

    let mut proc = ImageProcessor::new();
    if let Err(e) = proc.load_path(src_path) {
        tracing::error!("Headless /convert load failed: {e}");
        return ExitCode::FAILURE;
    }

    if let Err(e) = apply_cli_edits(&mut proc, options) {
        tracing::error!("Headless /convert edit failed: {e}");
        return ExitCode::FAILURE;
    }

    if let Err(e) = proc.save_to_file(output_path, quality) {
        tracing::error!("Headless /convert save failed: {e}");
        return ExitCode::FAILURE;
    }

    tracing::info!("Headless /convert succeeded.");
    ExitCode::SUCCESS
}

pub(crate) fn apply_cli_edits(
    proc: &mut ImageProcessor,
    options: &CliOptions,
) -> Result<bool, pviewer::image::processor::ProcessError> {
    let mut edited = false;
    if let Some((x, y, w, h)) = options.crop_rect {
        proc.crop(x, y, w, h, options.lossless_jpeg_crop)?;
        edited = true;
    }
    if options.rotate_left {
        proc.rotate_left()?;
        edited = true;
    }
    if options.rotate_right {
        proc.rotate_right()?;
        edited = true;
    }
    if options.flip_horizontal {
        proc.flip_horizontal()?;
        edited = true;
    }
    if options.flip_vertical {
        proc.flip_vertical()?;
        edited = true;
    }
    if let Some((w, h)) = options.resize {
        proc.resize(w, h, true, ResampleFilterMode::Lanczos)?;
        edited = true;
    }
    if options.grayscale {
        proc.convert_to_grayscale()?;
        edited = true;
    }
    Ok(edited)
}

/// Legacy `WriteCrashLog`: `[{DateTime.Now:O}] {details}` and a blank line, appended to
/// `logs\unhandled.txt`, before the default panic handling runs.
fn install_crash_log(file: PathBuf) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if pviewer::logging::panic_is_caught() {
            previous(info);
            return;
        }
        let stamp = pviewer::logging::round_trip_timestamp(&chrono::Local::now().fixed_offset());
        let backtrace = std::backtrace::Backtrace::force_capture();
        let mut text = String::new();
        let message = pviewer::logging::describe_panic(info);
        let _ = std::fmt::Write::write_fmt(&mut text, format_args!("[{stamp}] {message}\r\n{backtrace}\r\n\r\n"));
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&file) {
            let _ = f.write_all(text.as_bytes());
        }
        previous(info);
    }));
}
