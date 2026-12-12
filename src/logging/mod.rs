//! Structured logging (counterpart of `AppLogger.cs`).
//!
//! Same files and line format as the Serilog setup of the .NET app: one file per day
//! (`pviewer-20261211.log`), `pviewer-20261211_001.log` when another PViewer process holds the
//! day's file, the 7 newest kept, and lines like
//! `2026-12-11 01:31:06.327 +07:00 [INF] Image shown in 66 ms (preview): <.jpg file>`.
//! File paths are replaced by [`describe_file`] unless `PVIEWER_LOG_PATHS=1` (PRD §10).

use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use chrono::{DateTime, FixedOffset, Local, NaiveDate};
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::layer::{Context, Layer, SubscriberExt};

/// Log files kept, like Serilog's `retainedFileCountLimit: 7`.
pub const RETAINED_LOG_FILES: usize = 7;

const FILE_SHARE_READ: u32 = 0x0000_0001;
const ERROR_SHARING_VIOLATION: i32 = 32;
const ERROR_LOCK_VIOLATION: i32 = 33;

/// Keeps the log file open; flushes it when dropped at exit.
pub struct LogGuard {
    state: Arc<Mutex<LogState>>,
}

impl Drop for LogGuard {
    fn drop(&mut self) {
        if let Ok(mut state) = self.state.lock()
            && let Some(file) = state.file.as_mut()
        {
            let _ = file.flush();
        }
    }
}

struct LogState {
    dir: PathBuf,
    date: NaiveDate,
    file: Option<File>,
    /// Closed by [`release_log_file`]; the next line opens the day's file again.
    released: bool,
}

impl LogState {
    fn write_line(&mut self, date: NaiveDate, line: &str) {
        if date != self.date || self.released {
            self.date = date;
            self.released = false;
            self.file = open_log_file(&self.dir, date).ok().map(|(f, _)| f);
            let _ = prune_old_logs(&self.dir, RETAINED_LOG_FILES);
        }
        if let Some(file) = self.file.as_mut() {
            let _ = file.write_all(format!("{line}\r\n").as_bytes());
        }
    }

    fn release(&mut self) {
        if let Some(mut file) = self.file.take() {
            let _ = file.flush();
        }
        self.released = true;
    }
}

/// The logger [`init`] installed, for [`release_log_file`].
static LOG_STATE: OnceLock<Arc<Mutex<LogState>>> = OnceLock::new();

/// Closes today's log file, which is locked while open, so "Clear logs and cache" can delete it.
/// The next log line opens the day's file again (a new one when it was deleted). A line another
/// thread logs before the deletion reopens it early; that file is then skipped as in use.
pub fn release_log_file() {
    if let Some(state) = LOG_STATE.get()
        && let Ok(mut state) = state.lock()
    {
        state.release();
    }
}

struct FileLayer {
    state: Arc<Mutex<LogState>>,
}

impl<S: Subscriber> Layer<S> for FileLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let mut visitor = FieldVisitor::default();
        event.record(&mut visitor);
        let now = Local::now();
        let line = format_line(now.fixed_offset(), *event.metadata().level(), &render_fields(&visitor.message, &visitor.fields));
        if let Ok(mut state) = self.state.lock() {
            state.write_line(now.date_naive(), &line);
        }
    }
}

#[derive(Default)]
struct FieldVisitor {
    message: String,
    fields: Vec<(&'static str, String)>,
}

impl Visit for FieldVisitor {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message = value.to_string();
        } else {
            self.fields.push((field.name(), value.to_string()));
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.message = format!("{value:?}");
        } else {
            self.fields.push((field.name(), format!("{value:?}")));
        }
    }
}

/// `message key=value ...` for events that carry fields besides the message.
fn render_fields(message: &str, fields: &[(&str, String)]) -> String {
    let mut out = message.to_string();
    for (key, value) in fields {
        let _ = write!(out, " {key}={value}");
    }
    out
}

/// Installs the global logger writing into `dir` (normally `%LOCALAPPDATA%\PViewer\logs`).
/// `PVIEWER_LOG_LEVEL=debug` adds debug lines; the default is information and above.
pub fn init(dir: &Path) -> io::Result<LogGuard> {
    let today = Local::now().date_naive();
    let (file, _) = open_log_file(dir, today)?;
    let _ = prune_old_logs(dir, RETAINED_LOG_FILES);
    let state = Arc::new(Mutex::new(LogState { dir: dir.to_path_buf(), date: today, file: Some(file), released: false }));
    let _ = LOG_STATE.set(state.clone());
    let level = match std::env::var("PVIEWER_LOG_LEVEL").unwrap_or_default().to_ascii_lowercase().as_str() {
        "trace" => LevelFilter::TRACE,
        "debug" => LevelFilter::DEBUG,
        "warn" => LevelFilter::WARN,
        "error" => LevelFilter::ERROR,
        _ => LevelFilter::INFO,
    };
    let subscriber = tracing_subscriber::registry().with(FileLayer { state: state.clone() }.with_filter(level));
    tracing::subscriber::set_global_default(subscriber).map_err(io::Error::other)?;
    Ok(LogGuard { state })
}

/// Logs panics (the window app has no console) before the default handler runs. A panic
/// inside [`catch_panic`] is handled by its caller and logged as a warning.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if panic_is_caught() {
            // Recovered by `catch_panic`: the log line is enough (no stderr report or backtrace).
            tracing::warn!("Caught panic: {}", describe_panic(info));
            return;
        }
        tracing::error!("Panic: {}", describe_panic(info));
        previous(info);
    }));
}

/// A panic on one line: `message at file:line:column`, with [`short_source_path`] applied.
pub fn describe_panic(info: &std::panic::PanicHookInfo<'_>) -> String {
    let payload = info.payload();
    let message = payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("(no message)");
    match info.location() {
        Some(at) => format!("{message} at {}:{}:{}", short_source_path(at.file()), at.line(), at.column()),
        None => message.to_string(),
    }
}

/// Panic locations inside dependencies are absolute paths on the build machine
/// (`C:\Users\<name>\.cargo\registry\src\<index>\rawler-0.8.0\src\pixarray.rs`); this keeps the
/// part from the crate folder on, so logs carry no user folder names. Other absolute paths
/// (code a build script generated, such as the Slint UI) keep only the file name; PViewer's own
/// sources are already relative.
pub fn short_source_path(file: &str) -> &str {
    for marker in [r"registry\src\", "registry/src/", r"git\checkouts\", "git/checkouts/"] {
        if let Some(start) = file.find(marker) {
            let rest = &file[start + marker.len()..];
            // Skip the registry index (or checkout) folder.
            if let Some(end) = rest.find(['\\', '/']) {
                return &rest[end + 1..];
            }
        }
    }
    let absolute = file.starts_with(r"\\") || file.as_bytes().get(1) == Some(&b':');
    if absolute { file.rsplit(['\\', '/']).next().unwrap_or(file) } else { file }
}

thread_local! {
    static CATCHING: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// [`catch_panic`] calls running on any thread.
static CATCHING_ANYWHERE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Runs `f` and turns a panic into `Err`: for decoder libraries that can panic on unusual
/// files. The panic hooks see [`panic_is_caught`] and do not report it as a crash.
pub fn catch_panic<T>(f: impl FnOnce() -> T) -> std::thread::Result<T> {
    use std::sync::atomic::Ordering;
    struct Leave;
    impl Drop for Leave {
        fn drop(&mut self) {
            CATCHING.with(|c| c.set(c.get() - 1));
            CATCHING_ANYWHERE.fetch_sub(1, Ordering::SeqCst);
        }
    }
    CATCHING.with(|c| c.set(c.get() + 1));
    CATCHING_ANYWHERE.fetch_add(1, Ordering::SeqCst);
    let _leave = Leave;
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
}

/// A panic now is handled by a [`catch_panic`] caller: the current thread is inside one, or it
/// is a rayon thread while one runs. Decoders (rawler, EXR) run parallel loops on rayon's pool;
/// rayon re-raises such a panic on the thread that started the loop. Only decoders use rayon.
pub fn panic_is_caught() -> bool {
    CATCHING.with(|c| c.get() > 0)
        || (rayon::current_thread_index().is_some() && CATCHING_ANYWHERE.load(std::sync::atomic::Ordering::SeqCst) > 0)
}

/// `pviewer-20261211.log`, or `pviewer-20261211_001.log` for `seq` 1.
pub fn log_file_name(date: NaiveDate, seq: u32) -> String {
    let day = date.format("%Y%m%d");
    if seq == 0 { format!("pviewer-{day}.log") } else { format!("pviewer-{day}_{seq:03}.log") }
}

/// Opens the day's file for appending, readable but not writable by other processes. When
/// another process already writes it, the next free `_NNN` name is used, as Serilog does.
pub fn open_log_file(dir: &Path, date: NaiveDate) -> io::Result<(File, PathBuf)> {
    fs::create_dir_all(dir)?;
    let mut last_error = None;
    for seq in 0..32 {
        let path = dir.join(log_file_name(date, seq));
        match OpenOptions::new().append(true).create(true).share_mode(FILE_SHARE_READ).open(&path) {
            Ok(file) => return Ok((file, path)),
            Err(e) if matches!(e.raw_os_error(), Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)) => {
                last_error = Some(e);
            }
            Err(e) => return Err(e),
        }
    }
    Err(last_error.unwrap_or_else(|| io::Error::other("no free log file name")))
}

/// Deletes all but the `keep` newest `pviewer-YYYYMMDD[_NNN].log` files. Other files are left alone.
pub fn prune_old_logs(dir: &Path, keep: usize) -> io::Result<()> {
    let mut logs: Vec<String> = fs::read_dir(dir)?
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| is_log_file_name(name))
        .collect();
    logs.sort_unstable_by(|a, b| b.cmp(a));
    for old in logs.iter().skip(keep) {
        let _ = fs::remove_file(dir.join(old));
    }
    Ok(())
}

fn is_log_file_name(name: &str) -> bool {
    let Some(stem) = name.strip_prefix("pviewer-").and_then(|s| s.strip_suffix(".log")) else {
        return false;
    };
    let (day, seq) = stem.split_once('_').unwrap_or((stem, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    day.len() == 8 && digits(day) && (seq.is_empty() || (seq.len() >= 3 && digits(seq)))
}

/// .NET's round-trip format (`DateTime.Now.ToString("O")`, as in the legacy crash log):
/// `2026-12-11T23:28:39.1234567+07:00`. chrono has no 7-digit fraction specifier.
pub fn round_trip_timestamp(ts: &DateTime<FixedOffset>) -> String {
    let ticks = (ts.timestamp_subsec_nanos() / 100).min(9_999_999);
    format!("{}.{ticks:07}{}", ts.format("%Y-%m-%dT%H:%M:%S"), ts.format("%:z"))
}

/// One log line without the line break, in Serilog's default file format.
pub fn format_line(ts: DateTime<FixedOffset>, level: Level, msg: &str) -> String {
    format!("{} [{}] {}", ts.format("%Y-%m-%d %H:%M:%S%.3f %:z"), level_tag(level), msg)
}

fn level_tag(level: Level) -> &'static str {
    match level {
        Level::ERROR => "ERR",
        Level::WARN => "WRN",
        Level::INFO => "INF",
        Level::DEBUG => "DBG",
        Level::TRACE => "VRB",
    }
}

/// How a file appears in the log: `<.jpg file>`, or the full path when `PVIEWER_LOG_PATHS=1`.
pub fn describe_file(path: &Path) -> String {
    static SHOW_PATHS: OnceLock<bool> = OnceLock::new();
    if *SHOW_PATHS.get_or_init(|| std::env::var_os("PVIEWER_LOG_PATHS").is_some_and(|v| v == "1")) {
        return path.display().to_string();
    }
    match path.extension().and_then(|e| e.to_str()).filter(|e| !e.is_empty()) {
        Some(ext) => format!("<.{} file>", ext.to_ascii_lowercase()),
        None => "<file>".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{NaiveDate, TimeZone};
    use std::fs;
    use std::path::Path;

    #[test]
    fn panics_inside_catch_panic_are_marked_as_caught() {
        assert!(!panic_is_caught());
        let outer = catch_panic(|| {
            assert!(panic_is_caught());
            let inner = catch_panic(|| panic!("decoder failure"));
            assert!(inner.is_err());
            assert!(panic_is_caught(), "still inside the outer catch_panic");
            7
        });
        assert_eq!(outer.ok(), Some(7));
        assert!(!panic_is_caught());
    }

    #[test]
    fn rayon_threads_working_for_a_catch_panic_count_as_caught() {
        // rawler and the EXR decoder run parallel loops; a panic there is reported on a rayon
        // thread and re-raised inside the decoder's catch_panic.
        use rayon::prelude::*;
        let seen = Mutex::new(Vec::new());
        let result = catch_panic(|| {
            (0..64).into_par_iter().for_each(|_| {
                if rayon::current_thread_index().is_some() {
                    seen.lock().unwrap().push(panic_is_caught());
                }
            });
        });
        assert!(result.is_ok());
        let seen = seen.into_inner().unwrap();
        assert!(!seen.is_empty(), "no work ran on a rayon thread");
        assert!(seen.iter().all(|&caught| caught), "{seen:?}");
    }

    #[test]
    fn panic_locations_in_dependencies_lose_the_build_machine_path() {
        assert_eq!(
            short_source_path(r"C:\Users\someone\.cargo\registry\src\index.crates.io-1949cf8c6b5b557f\rawler-0.8.0\src\pixarray.rs"),
            r"rawler-0.8.0\src\pixarray.rs"
        );
        assert_eq!(
            short_source_path("/home/someone/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/png-0.18.0/src/decoder/mod.rs"),
            "png-0.18.0/src/decoder/mod.rs"
        );
        assert_eq!(short_source_path(r"C:\Users\someone\.cargo\git\checkouts\slint-0123abcd\5f1e2d3\internal\core\lib.rs"), r"5f1e2d3\internal\core\lib.rs");
        // Code generated into a build script's OUT_DIR (the Slint UI), or any other absolute path.
        assert_eq!(short_source_path(r"C:\Users\someone\Documents\Rewrite PViewer\target\release\build\pviewer\0123abcd\out\app_window.rs"), "app_window.rs");
        assert_eq!(short_source_path(r"\\server\builds\pviewer\src\main.rs"), "main.rs");
        // PViewer's own files are already relative, and std paths carry no user data.
        assert_eq!(short_source_path(r"src\image\decoder.rs"), r"src\image\decoder.rs");
        assert_eq!(short_source_path("/rustc/0123abcd/library/core/src/slice/index.rs"), "/rustc/0123abcd/library/core/src/slice/index.rs");
    }

    #[test]
    fn round_trip_timestamp_matches_dotnet_o_format() {
        let t = FixedOffset::east_opt(7 * 3600).unwrap().with_ymd_and_hms(2026, 12, 11, 23, 28, 39).unwrap() + chrono::Duration::nanoseconds(123_456_789);
        assert_eq!(round_trip_timestamp(&t), "2026-12-11T23:28:39.1234567+07:00");
        let utc = FixedOffset::west_opt(0).unwrap().with_ymd_and_hms(2026, 1, 2, 3, 4, 5).unwrap();
        assert_eq!(round_trip_timestamp(&utc), "2026-01-02T03:04:05.0000000+00:00");
    }

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 11).unwrap()
    }

    #[test]
    fn file_names() {
        assert_eq!(log_file_name(day(), 0), "pviewer-20261211.log");
        assert_eq!(log_file_name(day(), 1), "pviewer-20261211_001.log");
        assert_eq!(log_file_name(day(), 12), "pviewer-20261211_012.log");
    }

    #[test]
    fn line_format_matches_serilog() {
        let tz = chrono::FixedOffset::east_opt(7 * 3600).unwrap();
        let ts = tz.with_ymd_and_hms(2026, 12, 11, 1, 31, 6).unwrap() + chrono::Duration::milliseconds(327);
        assert_eq!(format_line(ts, tracing::Level::INFO, "x"), "2026-12-11 01:31:06.327 +07:00 [INF] x");
        assert!(format_line(ts, tracing::Level::WARN, "x").contains(" [WRN] "));
        assert!(format_line(ts, tracing::Level::ERROR, "x").contains(" [ERR] "));
        assert!(format_line(ts, tracing::Level::DEBUG, "x").contains(" [DBG] "));
        let utc = chrono::FixedOffset::east_opt(0).unwrap();
        let ts = utc.with_ymd_and_hms(2026, 1, 2, 3, 4, 5).unwrap();
        assert_eq!(format_line(ts, tracing::Level::INFO, "y"), "2026-01-02 03:04:05.000 +00:00 [INF] y");
    }

    #[test]
    fn second_writer_gets_a_suffixed_file() {
        let dir = tempfile::tempdir().unwrap();
        let (_first, p1) = open_log_file(dir.path(), day()).unwrap();
        let (_second, p2) = open_log_file(dir.path(), day()).unwrap();
        assert!(p1.ends_with("pviewer-20261211.log"));
        assert!(p2.ends_with("pviewer-20261211_001.log"));
        assert!(fs::read_to_string(&p1).is_ok(), "other processes can still read the open log");
    }

    #[test]
    fn appends_to_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("pviewer-20261211.log"), "old\r\n").unwrap();
        let (mut file, path) = open_log_file(dir.path(), day()).unwrap();
        std::io::Write::write_all(&mut file, b"new\r\n").unwrap();
        drop(file);
        assert_eq!(fs::read_to_string(path).unwrap(), "old\r\nnew\r\n");
    }

    #[test]
    fn a_released_log_can_be_deleted_and_the_next_line_starts_it_again() {
        let dir = tempfile::tempdir().unwrap();
        let (file, path) = open_log_file(dir.path(), day()).unwrap();
        let mut state = LogState { dir: dir.path().to_path_buf(), date: day(), file: Some(file), released: false };
        state.write_line(day(), "before");
        assert!(fs::remove_file(&path).is_err(), "the open log is locked");

        state.release();
        fs::remove_file(&path).unwrap();
        state.write_line(day(), "after");
        drop(state);
        assert_eq!(fs::read_to_string(&path).unwrap(), "after\r\n");
    }

    #[test]
    fn prune_keeps_seven_newest_and_ignores_other_files() {
        let dir = tempfile::tempdir().unwrap();
        let names = [
            "pviewer-20261201.log",
            "pviewer-20261202.log",
            "pviewer-20261203.log",
            "pviewer-20261204.log",
            "pviewer-20261205.log",
            "pviewer-20261205_001.log",
            "pviewer-20261206.log",
            "pviewer-20261207.log",
            "pviewer-20261208.log",
            "pviewer-20261209.log",
        ];
        for n in names {
            fs::write(dir.path().join(n), "x").unwrap();
        }
        for other in ["unhandled.txt", "install-20261101-101010.log", "pviewer-notes.log"] {
            fs::write(dir.path().join(other), "x").unwrap();
        }
        prune_old_logs(dir.path(), 7).unwrap();
        let mut left: Vec<String> =
            fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(
            left,
            [
                "install-20261101-101010.log",
                "pviewer-20261204.log",
                "pviewer-20261205.log",
                "pviewer-20261205_001.log",
                "pviewer-20261206.log",
                "pviewer-20261207.log",
                "pviewer-20261208.log",
                "pviewer-20261209.log",
                "pviewer-notes.log",
                "unhandled.txt",
            ]
        );
    }

    #[test]
    fn describe_file_hides_path() {
        let d = describe_file(Path::new(r"C:\Users\someone\Pictures\Liburan Bali 🌴\IMG 01.JPG"));
        assert_eq!(d, "<.jpg file>");
        assert_eq!(describe_file(Path::new(r"C:\x\noext")), "<file>");
    }

    #[test]
    fn message_fields_are_flattened() {
        assert_eq!(render_fields("Image shown", &[("ms", "66".to_string())]), "Image shown ms=66");
        assert_eq!(render_fields("plain", &[]), "plain");
    }
}
