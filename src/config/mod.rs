//! Settings store (counterpart of `SettingsService.cs`) and data-directory helpers.
//!
//! `settings.json` keeps the legacy shape (PascalCase keys, enums as strings, two-space
//! indentation) so the file stays readable by both apps. Loading never fails: a missing file
//! gives defaults, a field with a bad value falls back to its own default, and a file that is
//! not JSON at all is kept as `settings.json.bak` before defaults are used. Keys this version
//! does not know are written back unchanged.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

/// Written into every saved file. Files without it come from the .NET app.
pub const CURRENT_SCHEMA: u32 = 2;
/// Recent-file list length, as in the legacy app.
pub const MAX_RECENT_FILES: usize = 15;

macro_rules! string_enum {
    ($(#[$meta:meta])* $name:ident { $first:ident $(, $rest:ident)* $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
        pub enum $name {
            #[default]
            $first,
            $($rest),*
        }

        impl $name {
            /// All values in declaration order (the order .NET numbered them).
            pub const ALL: &'static [$name] = &[$name::$first $(, $name::$rest)*];

            /// The value as written to `settings.json`.
            pub fn as_str(self) -> &'static str {
                match self {
                    $name::$first => stringify!($first),
                    $($name::$rest => stringify!($rest)),*
                }
            }

            /// Like `JsonStringEnumConverter`: names are case-insensitive, numbers are indexes.
            fn from_json(value: &Value) -> Option<Self> {
                match value {
                    Value::String(s) => Self::ALL.iter().copied().find(|v| v.as_str().eq_ignore_ascii_case(s.trim())),
                    Value::Number(n) => n.as_u64().and_then(|i| Self::ALL.get(usize::try_from(i).ok()?).copied()),
                    _ => None,
                }
            }
        }
    };
}

string_enum!(
    /// App theme choice in Settings ("Use system setting" / "Dark" / "Light").
    ThemePreference { System, Dark, Light }
);
string_enum!(
    /// Zoom applied when an image opens.
    DefaultZoom { FitToWindow, ActualSize }
);
string_enum!(
    /// Folder navigation order.
    SortOrder { Name, DateModified, FileSize }
);

/// Everything in `settings.json`.
#[derive(Debug, Clone, PartialEq)]
pub struct AppSettings {
    pub schema_version: u32,
    pub theme: ThemePreference,
    pub default_zoom: DefaultZoom,
    pub jpeg_quality: i32,
    pub auto_copy_to_clipboard: bool,
    pub ask_to_save_edited: bool,
    pub loop_folder_navigation: bool,
    pub slideshow_interval_seconds: f64,
    pub sort_order: SortOrder,
    pub sort_ascending: bool,
    pub show_info_pane: bool,
    pub show_filmstrip: bool,
    /// Privacy switch (PRD §10). When off, opened files are not recorded.
    pub recent_files_enabled: bool,
    /// Full paths, newest first, at most [`MAX_RECENT_FILES`].
    pub recent_files: Vec<String>,
    /// Keys this version does not know, kept so they survive a save.
    pub extra: Map<String, Value>,
}

impl Default for AppSettings {
    fn default() -> Self {
        AppSettings {
            schema_version: CURRENT_SCHEMA,
            theme: ThemePreference::System,
            default_zoom: DefaultZoom::FitToWindow,
            jpeg_quality: 85,
            auto_copy_to_clipboard: false,
            ask_to_save_edited: true,
            loop_folder_navigation: true,
            slideshow_interval_seconds: 3.0,
            sort_order: SortOrder::Name,
            sort_ascending: true,
            show_info_pane: false,
            show_filmstrip: false,
            recent_files_enabled: true,
            recent_files: Vec::new(),
            extra: Map::new(),
        }
    }
}

impl AppSettings {
    fn from_json(mut map: Map<String, Value>) -> AppSettings {
        let d = AppSettings::default();
        let mut take = |key: &str| map.remove(key);

        let schema = take("SchemaVersion").and_then(|v| v.as_u64()).map(|v| u32::try_from(v).unwrap_or(u32::MAX));
        let theme = take("Theme").and_then(|v| ThemePreference::from_json(&v)).unwrap_or_default();
        let default_zoom = take("DefaultZoom").and_then(|v| DefaultZoom::from_json(&v)).unwrap_or_default();
        let jpeg_quality = take("JpegQuality").and_then(|v| as_i32(&v)).unwrap_or(d.jpeg_quality);
        let auto_copy_to_clipboard = bool_or(take("AutoCopyToClipboard"), d.auto_copy_to_clipboard);
        let ask_to_save_edited = bool_or(take("AskToSaveEdited"), d.ask_to_save_edited);
        let loop_folder_navigation = bool_or(take("LoopFolderNavigation"), d.loop_folder_navigation);
        let slideshow_interval_seconds = take("SlideshowIntervalSeconds")
            .and_then(|v| v.as_f64())
            .filter(|f| f.is_finite())
            .unwrap_or(d.slideshow_interval_seconds);
        let sort_order = take("SortOrder").and_then(|v| SortOrder::from_json(&v)).unwrap_or_default();
        let sort_ascending = bool_or(take("SortAscending"), d.sort_ascending);
        let show_info_pane = bool_or(take("ShowInfoPane"), d.show_info_pane);
        let show_filmstrip = bool_or(take("ShowFilmstrip"), d.show_filmstrip);
        let recent_files_enabled = bool_or(take("RecentFilesEnabled"), d.recent_files_enabled);
        let recent = take("RecentFiles");

        // PRD §10: recent files written by the .NET app are not carried over.
        let recent_files = match (schema, recent) {
            (Some(v), Some(Value::Array(items))) if v >= CURRENT_SCHEMA => items
                .into_iter()
                .filter_map(|item| match item {
                    Value::String(s) if !s.trim().is_empty() => Some(s),
                    _ => None,
                })
                .take(MAX_RECENT_FILES)
                .collect(),
            _ => Vec::new(),
        };

        AppSettings {
            schema_version: schema.unwrap_or(0).max(CURRENT_SCHEMA),
            theme,
            default_zoom,
            jpeg_quality,
            auto_copy_to_clipboard,
            ask_to_save_edited,
            loop_folder_navigation,
            slideshow_interval_seconds,
            sort_order,
            sort_ascending,
            show_info_pane,
            show_filmstrip,
            recent_files_enabled,
            recent_files,
            extra: map,
        }
    }

    fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("SchemaVersion".into(), self.schema_version.into());
        m.insert("Theme".into(), self.theme.as_str().into());
        m.insert("DefaultZoom".into(), self.default_zoom.as_str().into());
        m.insert("JpegQuality".into(), self.jpeg_quality.into());
        m.insert("AutoCopyToClipboard".into(), self.auto_copy_to_clipboard.into());
        m.insert("AskToSaveEdited".into(), self.ask_to_save_edited.into());
        m.insert("LoopFolderNavigation".into(), self.loop_folder_navigation.into());
        m.insert("SlideshowIntervalSeconds".into(), dotnet_double(self.slideshow_interval_seconds));
        m.insert("SortOrder".into(), self.sort_order.as_str().into());
        m.insert("SortAscending".into(), self.sort_ascending.into());
        m.insert("ShowInfoPane".into(), self.show_info_pane.into());
        m.insert("ShowFilmstrip".into(), self.show_filmstrip.into());
        m.insert("RecentFilesEnabled".into(), self.recent_files_enabled.into());
        m.insert("RecentFiles".into(), self.recent_files.iter().cloned().map(Value::String).collect());
        for (key, value) in &self.extra {
            if !m.contains_key(key) {
                m.insert(key.clone(), value.clone());
            }
        }
        Value::Object(m)
    }
}

fn bool_or(value: Option<Value>, default: bool) -> bool {
    value.and_then(|v| v.as_bool()).unwrap_or(default)
}

fn as_i32(value: &Value) -> Option<i32> {
    let n = value.as_i64().or_else(|| value.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64))?;
    i32::try_from(n).ok()
}

/// System.Text.Json writes `3.0` as `3`; do the same so diffs against legacy files stay small.
fn dotnet_double(value: f64) -> Value {
    if value.fract() == 0.0 && value.abs() < 9.0e15 {
        Value::from(value as i64)
    } else {
        serde_json::Number::from_f64(value).map_or(Value::from(3), Value::Number)
    }
}

/// `settings.json` on disk plus the values currently in use.
#[derive(Debug)]
pub struct SettingsStore {
    pub current: AppSettings,
    path: PathBuf,
}

impl SettingsStore {
    /// A store for `path`, holding defaults until [`SettingsStore::load`] is called.
    pub fn new(path: PathBuf) -> Self {
        SettingsStore { current: AppSettings::default(), path }
    }

    /// The store for `%LOCALAPPDATA%\PViewer\settings.json` (or `PVIEWER_DATA_DIR`), loaded.
    pub fn open_default() -> Self {
        let mut store = SettingsStore::new(settings_path());
        store.load();
        store
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reads the file. Never fails; see the module docs for the fallbacks.
    pub fn load(&mut self) -> &AppSettings {
        self.current = match fs::read(&self.path) {
            Ok(bytes) => match parse_settings(&bytes) {
                Some(settings) => settings,
                None => {
                    let backup = backup_path(&self.path);
                    match fs::write(&backup, &bytes) {
                        Ok(()) => tracing::warn!("Settings file was unreadable; defaults loaded, original kept as settings.json.bak"),
                        Err(e) => tracing::warn!("Settings file was unreadable and could not be backed up ({e}); defaults loaded"),
                    }
                    AppSettings::default()
                }
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => AppSettings::default(),
            Err(e) => {
                tracing::warn!("Settings file could not be read ({e}); defaults loaded");
                AppSettings::default()
            }
        };
        &self.current
    }

    /// Writes the current values: a temporary file first, then a rename over `settings.json`,
    /// so a crash mid-write cannot leave a half-written file behind.
    pub fn save(&self) -> io::Result<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_string_pretty(&self.current.to_json())?;
        let tmp = temp_path_for(&self.path, std::process::id());
        fs::write(&tmp, json.as_bytes())?;
        fs::rename(&tmp, &self.path).inspect_err(|_| {
            let _ = fs::remove_file(&tmp);
        })
    }

    /// Puts `path` (made absolute) at the top of the list, removing a case-insensitive
    /// duplicate, keeps 15, and saves. Does nothing while recent files are switched off.
    pub fn add_recent_file(&mut self, path: &Path) -> io::Result<()> {
        if !self.current.recent_files_enabled || path.as_os_str().is_empty() {
            return Ok(());
        }
        let full = std::path::absolute(path)?;
        let Some(full) = full.to_str() else {
            return Ok(()); // not representable in JSON text
        };
        let key = full.to_lowercase();
        self.current.recent_files.retain(|f| f.to_lowercase() != key);
        self.current.recent_files.insert(0, full.to_string());
        self.current.recent_files.truncate(MAX_RECENT_FILES);
        self.save()
    }

    /// Empties the list and saves.
    pub fn clear_recent_files(&mut self) -> io::Result<()> {
        self.current.recent_files.clear();
        self.save()
    }
}

fn parse_settings(bytes: &[u8]) -> Option<AppSettings> {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(bytes);
    match serde_json::from_slice::<Value>(bytes).ok()? {
        Value::Object(map) => Some(AppSettings::from_json(map)),
        _ => None,
    }
}

fn backup_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().map(OsString::from).unwrap_or_else(|| "settings.json".into());
    name.push(".bak");
    path.with_file_name(name)
}

/// `settings.json.<pid>.tmp`: two PViewer windows saving at once (two files opened together
/// from Explorer both update Recent files) would otherwise write into the same file, which
/// Windows lets both open, and could rename a mix of the two over `settings.json`.
fn temp_path_for(path: &Path, pid: u32) -> PathBuf {
    let mut name = path.file_name().map(OsString::from).unwrap_or_else(|| "settings.json".into());
    name.push(format!(".{pid}.tmp"));
    path.with_file_name(name)
}

/// `%LOCALAPPDATA%\PViewer`, or `PVIEWER_DATA_DIR` when set (tests and dev runs).
pub fn data_dir() -> PathBuf {
    data_dir_from(std::env::var_os("PVIEWER_DATA_DIR"), std::env::var_os("LOCALAPPDATA"))
}

fn data_dir_from(override_dir: Option<OsString>, local_app_data: Option<OsString>) -> PathBuf {
    match override_dir.filter(|d| !d.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => local_app_data.filter(|d| !d.is_empty()).map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("PViewer"),
    }
}

pub fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

pub fn logs_dir() -> PathBuf {
    data_dir().join("logs")
}

pub fn cache_dir() -> PathBuf {
    data_dir().join("cache")
}

/// "Clear logs and cache" in Settings. Returns how many files were deleted; files in use are
/// skipped, so the caller closes today's log first (`logging::release_log_file`).
pub fn clear_logs_and_cache() -> io::Result<usize> {
    clear_logs_and_cache_in(&data_dir())
}

fn clear_logs_and_cache_in(data_dir: &Path) -> io::Result<usize> {
    let mut removed = 0;
    for sub in ["logs", "cache"] {
        removed += clear_dir_contents(&data_dir.join(sub))?;
    }
    Ok(removed)
}

/// Deletes everything below `dir` but keeps `dir` itself. Missing folder → 0.
fn clear_dir_contents(dir: &Path) -> io::Result<usize> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
        if is_dir {
            removed += clear_dir_contents(&path)?;
            let _ = fs::remove_dir(&path);
        } else if fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    fn store_in(dir: &tempfile::TempDir) -> SettingsStore {
        SettingsStore::new(dir.path().join("settings.json"))
    }

    fn saved_json(dir: &tempfile::TempDir) -> serde_json::Value {
        serde_json::from_slice(&fs::read(dir.path().join("settings.json")).unwrap()).unwrap()
    }

    #[test]
    fn defaults_match_legacy() {
        let d = AppSettings::default();
        assert_eq!(d.schema_version, CURRENT_SCHEMA);
        assert_eq!(d.theme, ThemePreference::System);
        assert_eq!(d.default_zoom, DefaultZoom::FitToWindow);
        assert_eq!(d.jpeg_quality, 85);
        assert!(!d.auto_copy_to_clipboard);
        assert!(d.ask_to_save_edited);
        assert!(d.loop_folder_navigation);
        assert_eq!(d.slideshow_interval_seconds, 3.0);
        assert_eq!(d.sort_order, SortOrder::Name);
        assert!(d.sort_ascending);
        assert!(!d.show_info_pane);
        assert!(!d.show_filmstrip);
        assert!(d.recent_files_enabled);
        assert!(d.recent_files.is_empty());
        assert!(d.extra.is_empty());
    }

    #[test]
    fn roundtrip_like_legacy_test() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store_in(&dir);
        store.load();
        store.current.theme = ThemePreference::Dark;
        store.current.jpeg_quality = 93;
        store.save().unwrap();
        store.add_recent_file(Path::new(r"C:\Photos\one.jpg")).unwrap();

        let mut again = store_in(&dir);
        let loaded = again.load();
        assert_eq!(loaded.theme, ThemePreference::Dark);
        assert_eq!(loaded.jpeg_quality, 93);
        assert_eq!(loaded.recent_files, vec![r"C:\Photos\one.jpg".to_string()]);
    }

    #[test]
    fn writes_pascal_case_strings_in_legacy_order() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store_in(&dir);
        store.load();
        store.current.theme = ThemePreference::Dark;
        store.save().unwrap();
        let text = fs::read_to_string(dir.path().join("settings.json")).unwrap();
        for needle in [
            "\"SchemaVersion\": 2",
            "\"Theme\": \"Dark\"",
            "\"DefaultZoom\": \"FitToWindow\"",
            "\"SortOrder\": \"Name\"",
            "\"SlideshowIntervalSeconds\": 3,",
            "\"RecentFilesEnabled\": true",
            "\"RecentFiles\": []",
        ] {
            assert!(text.contains(needle), "missing {needle} in {text}");
        }
        let keys: Vec<String> = saved_json(&dir).as_object().unwrap().keys().cloned().collect();
        assert_eq!(
            keys,
            [
                "SchemaVersion",
                "Theme",
                "DefaultZoom",
                "JpegQuality",
                "AutoCopyToClipboard",
                "AskToSaveEdited",
                "LoopFolderNavigation",
                "SlideshowIntervalSeconds",
                "SortOrder",
                "SortAscending",
                "ShowInfoPane",
                "ShowFilmstrip",
                "RecentFilesEnabled",
                "RecentFiles",
            ]
        );
    }

    #[test]
    fn legacy_file_keeps_preferences_but_drops_recent_files() {
        let dir = tempfile::tempdir().unwrap();
        let recent: Vec<String> = (0..15).map(|i| format!("C:\\\\Pics\\\\{i}.jpg")).collect();
        let legacy = format!(
            "{{\r\n  \"Theme\": \"Light\",\r\n  \"DefaultZoom\": \"ActualSize\",\r\n  \"JpegQuality\": 70,\r\n  \
             \"AutoCopyToClipboard\": true,\r\n  \"AskToSaveEdited\": false,\r\n  \"LoopFolderNavigation\": false,\r\n  \
             \"SlideshowIntervalSeconds\": 5.5,\r\n  \"SortOrder\": \"DateModified\",\r\n  \"SortAscending\": false,\r\n  \
             \"ShowInfoPane\": true,\r\n  \"ShowFilmstrip\": true,\r\n  \"RecentFiles\": [\"{}\"]\r\n}}",
            recent.join("\", \"")
        );
        fs::write(dir.path().join("settings.json"), legacy).unwrap();
        let mut store = store_in(&dir);
        let s = store.load().clone();
        assert_eq!(s.theme, ThemePreference::Light);
        assert_eq!(s.default_zoom, DefaultZoom::ActualSize);
        assert_eq!(s.jpeg_quality, 70);
        assert!(s.auto_copy_to_clipboard && !s.ask_to_save_edited && !s.loop_folder_navigation);
        assert_eq!(s.slideshow_interval_seconds, 5.5);
        assert_eq!(s.sort_order, SortOrder::DateModified);
        assert!(!s.sort_ascending && s.show_info_pane && s.show_filmstrip);
        assert!(s.recent_files.is_empty(), "legacy recent files must not be migrated");
        assert_eq!(s.schema_version, CURRENT_SCHEMA);
        assert!(s.extra.is_empty());
    }

    #[test]
    fn enum_values_are_case_insensitive_or_numeric() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("settings.json"),
            r#"{"SchemaVersion":2,"Theme":"dark","DefaultZoom":1,"SortOrder":"FILESIZE"}"#,
        )
        .unwrap();
        let mut store = store_in(&dir);
        let s = store.load();
        assert_eq!(s.theme, ThemePreference::Dark);
        assert_eq!(s.default_zoom, DefaultZoom::ActualSize);
        assert_eq!(s.sort_order, SortOrder::FileSize);
    }

    #[test]
    fn invalid_field_falls_back_without_losing_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("settings.json"),
            r#"{"SchemaVersion":2,"Theme":"Purple","JpegQuality":"high","ShowFilmstrip":true,"RecentFiles":[1,"C:\\a.jpg"]}"#,
        )
        .unwrap();
        let mut store = store_in(&dir);
        let s = store.load();
        assert_eq!(s.theme, ThemePreference::System);
        assert_eq!(s.jpeg_quality, 85);
        assert!(s.show_filmstrip);
        assert_eq!(s.recent_files, vec![r"C:\a.jpg".to_string()]);
    }

    #[test]
    fn recent_files_cap_and_dedupe() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store_in(&dir);
        store.load();
        for i in 0..17 {
            store.add_recent_file(Path::new(&format!(r"C:\Photos\img{i:02}.jpg"))).unwrap();
        }
        assert_eq!(store.current.recent_files.len(), MAX_RECENT_FILES);
        assert_eq!(store.current.recent_files[0], r"C:\Photos\img16.jpg");
        assert_eq!(store.current.recent_files[14], r"C:\Photos\img02.jpg");

        store.add_recent_file(Path::new(r"c:\PHOTOS\IMG05.JPG")).unwrap();
        let recent = &store.current.recent_files;
        assert_eq!(recent.len(), MAX_RECENT_FILES);
        assert_eq!(recent[0], r"c:\PHOTOS\IMG05.JPG");
        assert_eq!(recent.iter().filter(|f| f.to_lowercase().ends_with("img05.jpg")).count(), 1);
        assert_eq!(store_in(&dir).load().recent_files, *recent, "every add is persisted");
    }

    #[test]
    fn relative_recent_path_is_stored_absolute() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store_in(&dir);
        store.load();
        store.add_recent_file(Path::new("relative.jpg")).unwrap();
        assert!(Path::new(&store.current.recent_files[0]).is_absolute());
    }

    #[test]
    fn recent_disabled_is_noop() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store_in(&dir);
        store.load();
        store.current.recent_files_enabled = false;
        store.add_recent_file(Path::new(r"C:\Photos\one.jpg")).unwrap();
        assert!(store.current.recent_files.is_empty());
    }

    #[test]
    fn clear_recent_files_persists() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store_in(&dir);
        store.load();
        store.add_recent_file(Path::new(r"C:\Photos\one.jpg")).unwrap();
        store.clear_recent_files().unwrap();
        assert!(store.current.recent_files.is_empty());
        assert!(store_in(&dir).load().recent_files.is_empty());
    }

    #[test]
    fn corrupt_json_gives_defaults_and_backup() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("settings.json"), "{not json").unwrap();
        let mut store = store_in(&dir);
        assert_eq!(*store.load(), AppSettings::default());
        store.save().unwrap();
        assert_eq!(fs::read(dir.path().join("settings.json.bak")).unwrap(), b"{not json");
        assert!(saved_json(&dir).is_object());
    }

    #[test]
    fn non_object_json_is_treated_as_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("settings.json"), "[1,2,3]").unwrap();
        let mut store = store_in(&dir);
        assert_eq!(*store.load(), AppSettings::default());
        assert!(dir.path().join("settings.json.bak").exists());
    }

    #[test]
    fn utf8_bom_is_accepted() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("settings.json"), "\u{FEFF}{\"SchemaVersion\":2,\"Theme\":\"Dark\"}").unwrap();
        let mut store = store_in(&dir);
        assert_eq!(store.load().theme, ThemePreference::Dark);
        assert!(!dir.path().join("settings.json.bak").exists());
    }

    #[test]
    fn unknown_keys_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("settings.json"), r#"{"SchemaVersion":2,"FutureKey":1,"Nested":{"a":[1,2]}}"#)
            .unwrap();
        let mut store = store_in(&dir);
        store.load();
        store.save().unwrap();
        let json = saved_json(&dir);
        assert_eq!(json["FutureKey"], 1);
        assert_eq!(json["Nested"]["a"][1], 2);
    }

    #[test]
    fn newer_schema_version_is_not_downgraded() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("settings.json"), r#"{"SchemaVersion":7,"RecentFiles":["C:\\a.jpg"]}"#).unwrap();
        let mut store = store_in(&dir);
        assert_eq!(store.load().recent_files.len(), 1);
        store.save().unwrap();
        assert_eq!(saved_json(&dir)["SchemaVersion"], 7);
    }

    #[test]
    fn unwritable_location_errors_not_panics() {
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("blocker");
        fs::write(&blocker, b"a file where a folder should be").unwrap();
        let mut store = SettingsStore::new(blocker.join("settings.json"));
        assert_eq!(*store.load(), AppSettings::default());
        assert!(store.save().is_err());
        assert!(store.add_recent_file(Path::new(r"C:\a.jpg")).is_err());
    }

    #[test]
    fn readonly_settings_file_save_errors_and_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut store = store_in(&dir);
        store.load();
        store.save().unwrap();
        let mut perms = fs::metadata(&path).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&path, perms.clone()).unwrap();

        store.current.jpeg_quality = 50;
        let result = store.save();

        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        fs::set_permissions(&path, perms).unwrap();
        assert!(result.is_err());
        let leftovers: Vec<_> = fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(leftovers, vec![std::ffi::OsString::from("settings.json")]);
    }

    #[test]
    fn each_process_saves_through_its_own_temporary_file() {
        let settings = Path::new(r"C:\Data\PViewer\settings.json");
        let (a, b) = (temp_path_for(settings, 100), temp_path_for(settings, 200));
        assert_ne!(a, b);
        for tmp in [a, b] {
            assert_eq!(tmp.parent(), settings.parent(), "the rename must stay in the folder");
            assert!(tmp.to_string_lossy().ends_with(".tmp"), "{}", tmp.display());
        }
    }

    #[test]
    fn data_dir_honors_env_override() {
        let local = Some(std::ffi::OsString::from(r"C:\Users\x\AppData\Local"));
        assert_eq!(data_dir_from(Some(r"D:\PViewerData".into()), local.clone()), PathBuf::from(r"D:\PViewerData"));
        assert_eq!(data_dir_from(None, local.clone()), PathBuf::from(r"C:\Users\x\AppData\Local\PViewer"));
        assert_eq!(data_dir_from(Some("".into()), local), PathBuf::from(r"C:\Users\x\AppData\Local\PViewer"));
    }

    #[test]
    fn clear_logs_and_cache_removes_files_only_inside_data_dir() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("logs");
        let cache = dir.path().join("cache");
        fs::create_dir_all(cache.join("thumbs")).unwrap();
        fs::create_dir_all(&logs).unwrap();
        fs::write(logs.join("pviewer-20261210.log"), "x").unwrap();
        fs::write(cache.join("thumbs").join("a.bin"), "x").unwrap();
        fs::write(dir.path().join("settings.json"), "{}").unwrap();

        let removed = clear_logs_and_cache_in(dir.path()).unwrap();
        assert_eq!(removed, 2);
        assert_eq!(fs::read_dir(&logs).unwrap().count(), 0);
        assert_eq!(fs::read_dir(&cache).unwrap().count(), 0);
        assert!(dir.path().join("settings.json").exists());
        assert_eq!(clear_logs_and_cache_in(&dir.path().join("missing")).unwrap(), 0);
    }
}
