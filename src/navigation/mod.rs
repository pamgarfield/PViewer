//! Folder navigation (counterpart of `FolderNavigationService.cs`).
//!
//! The list holds the supported files of one folder (hidden files included, sub-folders not),
//! sorted the way Explorer sorts names (`StrCmpLogicalW`), by date or by size with the name as
//! tie-breaker. Descending order reverses the whole comparison, tie-breaker included. The list
//! is a snapshot: files deleted on disk stay listed until the next load, and opening one simply
//! reports the error, exactly like the legacy app.

use std::cmp::Ordering;
use std::ffi::OsStr;
use std::fs;
use std::os::windows::fs::FileTypeExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::config::SortOrder;
use crate::image::registry;
use crate::platform::windows::{str_cmp_logical, str_cmp_logical_wide, to_wide};

/// Explorer's natural name order (Win32 `StrCmpLogicalW`).
pub fn compare_logical(a: &OsStr, b: &OsStr) -> Ordering {
    str_cmp_logical(a, b)
}

/// Position in the current folder and the moves the toolbar and keyboard make.
#[derive(Debug, Clone)]
pub struct FolderNavigator {
    /// Wrap from the last image to the first and back ("Loop folder navigation").
    pub loop_navigation: bool,
    files: Vec<PathBuf>,
    index: Option<usize>,
    sort: SortOrder,
    ascending: bool,
}

impl Default for FolderNavigator {
    fn default() -> Self {
        Self::new()
    }
}

struct Entry {
    path: PathBuf,
    wide_name: Vec<u16>,
    modified: Option<SystemTime>,
    size: u64,
}

impl FolderNavigator {
    pub fn new() -> Self {
        FolderNavigator { loop_navigation: true, files: Vec::new(), index: None, sort: SortOrder::Name, ascending: true }
    }

    pub fn sort_order(&self) -> SortOrder {
        self.sort
    }

    pub fn ascending(&self) -> bool {
        self.ascending
    }

    /// Lists the folder of `file` and selects it. A file whose extension is not supported (or
    /// that the listing missed) is put first so it can still be shown.
    pub fn load_from_file(&mut self, file: &Path, sort: SortOrder, ascending: bool) {
        self.sort = sort;
        self.ascending = ascending;
        let full = std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf());
        match full.parent().filter(|d| !d.as_os_str().is_empty() && d.is_dir()) {
            Some(dir) => {
                let dir = dir.to_path_buf();
                self.load_dir(&dir, Some(&full));
            }
            None => {
                self.files = if full.is_file() { vec![full] } else { Vec::new() };
                self.index = if self.files.is_empty() { None } else { Some(0) };
            }
        }
    }

    /// Lists `dir` and selects its first image.
    pub fn load_from_directory(&mut self, dir: &Path, sort: SortOrder, ascending: bool) {
        self.sort = sort;
        self.ascending = ascending;
        if !dir.is_dir() {
            self.files.clear();
            self.index = None;
            return;
        }
        let full = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
        self.load_dir(&full, None);
    }

    /// Re-lists the folder in a new order, keeping the current image selected.
    pub fn change_sort(&mut self, sort: SortOrder, ascending: bool) {
        let current = self.current().map(Path::to_path_buf);
        self.sort = sort;
        self.ascending = ascending;
        let Some(dir) = self.files.first().and_then(|f| f.parent()).map(Path::to_path_buf) else {
            return;
        };
        if !dir.as_os_str().is_empty() && dir.is_dir() {
            self.load_dir(&dir, current.as_deref());
        }
    }

    fn load_dir(&mut self, dir: &Path, selected: Option<&Path>) {
        let mut entries: Vec<Entry> = match fs::read_dir(dir) {
            Ok(listing) => listing
                .filter_map(Result::ok)
                .filter_map(|e| {
                    let file_type = e.file_type().ok()?;
                    if !(file_type.is_file() || file_type.is_symlink_file()) {
                        return None;
                    }
                    let name = e.file_name();
                    if !registry::is_supported_path(Path::new(&name)) {
                        return None;
                    }
                    let meta = e.metadata().ok();
                    Some(Entry {
                        path: e.path(),
                        wide_name: to_wide(&name),
                        modified: meta.as_ref().and_then(|m| m.modified().ok()),
                        size: meta.map_or(0, |m| m.len()),
                    })
                })
                .collect(),
            Err(e) => {
                tracing::warn!("Folder listing failed: {e}");
                Vec::new()
            }
        };

        let (sort, ascending) = (self.sort, self.ascending);
        entries.sort_by(|a, b| {
            let primary = match sort {
                SortOrder::DateModified => a.modified.cmp(&b.modified),
                SortOrder::FileSize => a.size.cmp(&b.size),
                SortOrder::Name => Ordering::Equal,
            };
            let cmp = primary.then_with(|| str_cmp_logical_wide(&a.wide_name, &b.wide_name));
            if ascending { cmp } else { cmp.reverse() }
        });
        self.files = entries.into_iter().map(|e| e.path).collect();

        self.index = match selected {
            Some(sel) => match self.files.iter().position(|f| same_path_ignore_case(f, sel)) {
                Some(i) => Some(i),
                None if sel.is_file() => {
                    self.files.insert(0, sel.to_path_buf());
                    Some(0)
                }
                None => None,
            },
            None if self.files.is_empty() => None,
            None => Some(0),
        };
    }

    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub fn current_index(&self) -> Option<usize> {
        self.index
    }

    pub fn current(&self) -> Option<&Path> {
        self.index.and_then(|i| self.files.get(i)).map(PathBuf::as_path)
    }

    fn current_owned(&self) -> Option<PathBuf> {
        self.current().map(Path::to_path_buf)
    }

    /// Next image; at the end wraps to the first when looping, otherwise stays.
    pub fn move_next(&mut self) -> Option<PathBuf> {
        if self.files.is_empty() {
            return None;
        }
        let next = self.index.map_or(0, |i| i + 1);
        if next < self.files.len() {
            self.index = Some(next);
        } else if self.loop_navigation {
            self.index = Some(0);
        }
        self.current_owned()
    }

    /// Previous image; at the start wraps to the last when looping, otherwise stays.
    pub fn move_previous(&mut self) -> Option<PathBuf> {
        if self.files.is_empty() {
            return None;
        }
        match self.index {
            Some(i) if i >= 1 => self.index = Some(i - 1),
            _ if self.loop_navigation => self.index = Some(self.files.len() - 1),
            _ => {}
        }
        self.current_owned()
    }

    pub fn move_first(&mut self) -> Option<PathBuf> {
        if self.files.is_empty() {
            return None;
        }
        self.index = Some(0);
        self.current_owned()
    }

    pub fn move_last(&mut self) -> Option<PathBuf> {
        if self.files.is_empty() {
            return None;
        }
        self.index = Some(self.files.len() - 1);
        self.current_owned()
    }

    /// Selects `index` (filmstrip click). Out of range → `None`, selection unchanged.
    pub fn move_to_index(&mut self, index: usize) -> Option<PathBuf> {
        if index >= self.files.len() {
            return None;
        }
        self.index = Some(index);
        self.current_owned()
    }

    /// Drops the current entry (after Delete) and selects the one that took its place, or the
    /// new last one. `None` when the folder is now empty.
    pub fn remove_current_and_advance(&mut self) -> Option<PathBuf> {
        let i = self.index.filter(|&i| i < self.files.len())?;
        self.files.remove(i);
        if self.files.is_empty() {
            self.index = None;
            return None;
        }
        self.index = Some(i.min(self.files.len() - 1));
        self.current_owned()
    }

    /// Indexes worth decoding ahead: next, then previous (wrapping), without duplicates.
    pub fn prefetch_indices(&self) -> Vec<usize> {
        let n = self.files.len();
        let Some(i) = self.index.filter(|_| n > 1) else {
            return Vec::new();
        };
        let (next, prev) = ((i + 1) % n, (i + n - 1) % n);
        if next == prev { vec![next] } else { vec![next, prev] }
    }
}

/// `string.Equals(a, b, OrdinalIgnoreCase)` for paths.
pub(crate) fn same_path_ignore_case(a: &Path, b: &Path) -> bool {
    let (a, b) = (a.as_os_str().to_string_lossy(), b.as_os_str().to_string_lossy());
    a.eq_ignore_ascii_case(&b) || ((!a.is_ascii() || !b.is_ascii()) && a.to_lowercase() == b.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SortOrder;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, SystemTime};

    fn make(dir: &Path, name: &str, size: usize) -> PathBuf {
        let p = dir.join(name);
        fs::write(&p, vec![0u8; size]).unwrap();
        p
    }

    fn names(nav: &FolderNavigator) -> Vec<String> {
        nav.files().iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect()
    }

    fn legacy_samples(dir: &Path) -> PathBuf {
        let names = [
            "sample_01.jpg",
            "sample_02.png",
            "sample_03.webp",
            "sample_04.bmp",
            "sample_05.ico",
            "sample_06_anim.gif",
            "sample_07_multipage.tif",
            "sample_08.tga",
        ];
        for (i, n) in names.iter().enumerate() {
            make(dir, n, 100 + i * 10);
        }
        make(dir, "notes.txt", 5);
        fs::create_dir(dir.join("folder.jpg")).unwrap();
        dir.join("sample_01.jpg")
    }

    #[test]
    fn natural_sort_and_cycle() {
        let dir = tempfile::tempdir().unwrap();
        let first = legacy_samples(dir.path());
        let mut nav = FolderNavigator::new();
        nav.load_from_file(&first, SortOrder::Name, true);
        assert_eq!(nav.len(), 8, "unsupported files and folders are skipped: {:?}", names(&nav));
        assert_eq!(nav.current_index(), Some(0));
        assert_eq!(nav.current(), Some(first.as_path()));

        let next = nav.move_next().unwrap();
        assert_eq!(nav.current_index(), Some(1));
        assert!(next.ends_with("sample_02.png"));
        let prev = nav.move_previous().unwrap();
        assert_eq!(nav.current_index(), Some(0));
        assert!(prev.ends_with("sample_01.jpg"));
        assert!(nav.move_previous().is_some());
        assert_eq!(nav.current_index(), Some(7), "wraps backwards");
        assert!(nav.move_next().unwrap().ends_with("sample_01.jpg"), "wraps forwards");

        nav.change_sort(SortOrder::FileSize, false);
        assert_eq!(nav.len(), 8);
        assert_eq!(names(&nav)[0], "sample_08.tga");
        assert!(nav.current().unwrap().ends_with("sample_01.jpg"), "selection survives a re-sort");
        assert_eq!(nav.current_index(), Some(7));
    }

    #[test]
    fn natural_order_like_explorer() {
        let dir = tempfile::tempdir().unwrap();
        for n in ["img10.jpg", "img2.jpg", "IMG1.png", "img2a.jpg"] {
            make(dir.path(), n, 1);
        }
        let mut nav = FolderNavigator::new();
        nav.load_from_directory(dir.path(), SortOrder::Name, true);
        assert_eq!(names(&nav), ["IMG1.png", "img2.jpg", "img2a.jpg", "img10.jpg"]);
        nav.load_from_directory(dir.path(), SortOrder::Name, false);
        assert_eq!(names(&nav), ["img10.jpg", "img2a.jpg", "img2.jpg", "IMG1.png"]);
        assert_eq!(nav.current_index(), Some(0));
    }

    #[test]
    fn loop_off_stays_at_ends() {
        let dir = tempfile::tempdir().unwrap();
        let a = make(dir.path(), "a.jpg", 1);
        let b = make(dir.path(), "b.jpg", 1);
        let mut nav = FolderNavigator::new();
        nav.loop_navigation = false;
        nav.load_from_file(&b, SortOrder::Name, true);
        assert_eq!(nav.move_next(), Some(b.clone()));
        assert_eq!(nav.current_index(), Some(1));
        nav.move_first();
        assert_eq!(nav.move_previous(), Some(a));
        assert_eq!(nav.current_index(), Some(0));
        assert_eq!(nav.move_last(), Some(b));
    }

    #[test]
    fn unsupported_selected_file_inserted_first() {
        let dir = tempfile::tempdir().unwrap();
        make(dir.path(), "a.jpg", 1);
        let notes = make(dir.path(), "notes.xyz", 1);
        let mut nav = FolderNavigator::new();
        nav.load_from_file(&notes, SortOrder::Name, true);
        assert_eq!(nav.len(), 2);
        assert_eq!(nav.current_index(), Some(0));
        assert_eq!(nav.current(), Some(notes.as_path()));
    }

    #[test]
    fn selected_file_matches_case_insensitively() {
        let dir = tempfile::tempdir().unwrap();
        make(dir.path(), "a.jpg", 1);
        make(dir.path(), "Photo.JPG", 1);
        let mut nav = FolderNavigator::new();
        nav.load_from_file(&dir.path().join("photo.jpg"), SortOrder::Name, true);
        assert_eq!(nav.len(), 2, "no duplicate entry");
        assert_eq!(nav.current_index(), Some(1));
    }

    #[test]
    fn missing_selected_file_leaves_no_current() {
        let dir = tempfile::tempdir().unwrap();
        make(dir.path(), "a.jpg", 1);
        let mut nav = FolderNavigator::new();
        nav.load_from_file(&dir.path().join("gone.jpg"), SortOrder::Name, true);
        assert_eq!(nav.len(), 1);
        assert_eq!(nav.current_index(), None);
        assert_eq!(nav.current(), None);
        assert!(nav.move_next().unwrap().ends_with("a.jpg"));
    }

    #[test]
    fn missing_folder_gives_empty_list() {
        let dir = tempfile::tempdir().unwrap();
        let mut nav = FolderNavigator::new();
        nav.load_from_file(&dir.path().join("nope").join("x.jpg"), SortOrder::Name, true);
        assert!(nav.is_empty());
        assert_eq!(nav.move_next(), None);
        assert_eq!(nav.move_previous(), None);
        assert_eq!(nav.remove_current_and_advance(), None);
        nav.load_from_directory(&dir.path().join("nope"), SortOrder::Name, true);
        assert!(nav.is_empty());
        assert!(nav.prefetch_indices().is_empty());
    }

    #[test]
    fn remove_last_moves_to_previous() {
        let dir = tempfile::tempdir().unwrap();
        make(dir.path(), "a.jpg", 1);
        make(dir.path(), "b.jpg", 1);
        let c = make(dir.path(), "c.jpg", 1);
        let mut nav = FolderNavigator::new();
        nav.load_from_file(&c, SortOrder::Name, true);
        assert!(nav.remove_current_and_advance().unwrap().ends_with("b.jpg"));
        assert_eq!(nav.current_index(), Some(1));
        nav.move_first();
        assert!(nav.remove_current_and_advance().unwrap().ends_with("b.jpg"), "removing the first shows the next");
        assert_eq!(nav.len(), 1);
    }

    #[test]
    fn remove_only_item_gives_none() {
        let dir = tempfile::tempdir().unwrap();
        let a = make(dir.path(), "a.jpg", 1);
        let mut nav = FolderNavigator::new();
        nav.load_from_file(&a, SortOrder::Name, true);
        assert_eq!(nav.remove_current_and_advance(), None);
        assert!(nav.is_empty());
        assert_eq!(nav.current_index(), None);
    }

    #[test]
    fn ties_break_by_name_and_descending_reverses_everything() {
        let dir = tempfile::tempdir().unwrap();
        for n in ["b.jpg", "a.jpg", "c.jpg"] {
            make(dir.path(), n, 10);
        }
        make(dir.path(), "big.jpg", 50);
        let mut nav = FolderNavigator::new();
        nav.load_from_directory(dir.path(), SortOrder::FileSize, true);
        assert_eq!(names(&nav), ["a.jpg", "b.jpg", "c.jpg", "big.jpg"]);
        nav.change_sort(SortOrder::FileSize, false);
        assert_eq!(names(&nav), ["big.jpg", "c.jpg", "b.jpg", "a.jpg"]);
    }

    #[test]
    fn date_modified_sort() {
        let dir = tempfile::tempdir().unwrap();
        let base = SystemTime::now() - Duration::from_secs(3600);
        for (n, offset) in [("new.jpg", 30), ("old.jpg", 10), ("mid.jpg", 20)] {
            let p = make(dir.path(), n, 1);
            fs::File::options().write(true).open(&p).unwrap().set_modified(base + Duration::from_secs(offset)).unwrap();
        }
        let mut nav = FolderNavigator::new();
        nav.load_from_directory(dir.path(), SortOrder::DateModified, true);
        assert_eq!(names(&nav), ["old.jpg", "mid.jpg", "new.jpg"]);
        nav.change_sort(SortOrder::DateModified, false);
        assert_eq!(names(&nav), ["new.jpg", "mid.jpg", "old.jpg"]);
    }

    #[test]
    fn move_to_index_bounds() {
        let dir = tempfile::tempdir().unwrap();
        let a = make(dir.path(), "a.jpg", 1);
        make(dir.path(), "b.jpg", 1);
        let mut nav = FolderNavigator::new();
        nav.load_from_file(&a, SortOrder::Name, true);
        assert!(nav.move_to_index(1).unwrap().ends_with("b.jpg"));
        assert_eq!(nav.move_to_index(2), None);
        assert_eq!(nav.current_index(), Some(1), "an out-of-range index changes nothing");
    }

    #[test]
    fn prefetch_neighbours() {
        let dir = tempfile::tempdir().unwrap();
        let a = make(dir.path(), "a.jpg", 1);
        make(dir.path(), "b.jpg", 1);
        make(dir.path(), "c.jpg", 1);
        let mut nav = FolderNavigator::new();
        nav.load_from_file(&a, SortOrder::Name, true);
        assert_eq!(nav.prefetch_indices(), vec![1, 2]);
        nav.move_next();
        assert_eq!(nav.prefetch_indices(), vec![2, 0]);
        let mut two = FolderNavigator::new();
        two.load_from_directory(dir.path(), SortOrder::Name, true);
        two.remove_current_and_advance();
        assert_eq!(two.prefetch_indices(), vec![1], "two files: one neighbour");
        two.remove_current_and_advance();
        assert!(two.prefetch_indices().is_empty());
    }

    #[test]
    fn externally_deleted_file_does_not_panic() {
        let dir = tempfile::tempdir().unwrap();
        let a = make(dir.path(), "a.jpg", 1);
        let b = make(dir.path(), "b.jpg", 1);
        let mut nav = FolderNavigator::new();
        nav.load_from_file(&a, SortOrder::Name, true);
        fs::remove_file(&b).unwrap();
        assert_eq!(nav.move_next(), Some(b), "the stale entry is returned; loading it reports the error");
        fs::remove_file(&a).unwrap();
        nav.change_sort(SortOrder::Name, false);
        assert!(nav.is_empty());
        assert_eq!(nav.move_next(), None);
    }

    #[test]
    fn unicode_and_long_paths() {
        let dir = tempfile::tempdir().unwrap();
        let mut folder = dir.path().join("Liburan Bali 🌴");
        while folder.as_os_str().len() < 280 {
            folder = folder.join("folder dengan nama yang cukup panjang");
        }
        fs::create_dir_all(&folder).unwrap();
        let photo = make(&folder, "IMG 01 é.jpg", 1);
        make(&folder, "IMG 02 ü.png", 1);
        assert!(photo.as_os_str().len() > 260);
        let mut nav = FolderNavigator::new();
        nav.load_from_file(&photo, SortOrder::Name, true);
        assert_eq!(nav.len(), 2);
        assert_eq!(nav.current(), Some(photo.as_path()));
        assert!(nav.move_next().unwrap().ends_with("IMG 02 ü.png"));
    }

    #[test]
    #[cfg_attr(debug_assertions, ignore = "timing is only meaningful in release builds")]
    fn five_thousand_files_under_200ms() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..5000 {
            fs::write(dir.path().join(format!("IMG_{i}.jpg")), b"").unwrap();
        }
        let start = std::time::Instant::now();
        let mut nav = FolderNavigator::new();
        nav.load_from_file(&dir.path().join("IMG_2500.jpg"), SortOrder::Name, true);
        let elapsed = start.elapsed();
        assert_eq!(nav.len(), 5000);
        assert_eq!(names(&nav)[10], "IMG_10.jpg");
        assert!(elapsed < Duration::from_millis(200), "took {elapsed:?}");
    }
}
