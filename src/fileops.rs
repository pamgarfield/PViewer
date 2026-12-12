//! File operations of the "More" menu (counterpart of `FileOperationsService.cs`).
//! Shell-specific actions (Recycle Bin, Explorer, wallpaper) live in `platform::windows`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::navigation::same_path_ignore_case;

/// .NET `Path.GetExtension(name) != ""`: a dot that is not the last character.
fn has_extension(name: &str) -> bool {
    name.rfind('.').is_some_and(|i| i + 1 < name.len())
}

fn invalid_name(name: &str) -> bool {
    name.chars().any(|c| matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || (c as u32) < 32)
        || name == "."
        || name == ".."
}

/// Legacy `RenameFile`: keeps the old extension when `new_name` has none, returns the target
/// unchanged when it equals the source (ignoring case), never overwrites an existing file.
/// Unlike the legacy `Path.Combine`, a name with path separators is refused instead of moving
/// the file elsewhere.
pub fn rename_file(path: &Path, new_name: &str) -> io::Result<PathBuf> {
    if !path.is_file() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "Source file not found."));
    }
    let new_name = new_name.trim();
    if new_name.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "New file name cannot be empty."));
    }
    if invalid_name(new_name) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "The file name is not valid."));
    }
    let path = std::path::absolute(path)?;
    let dir = path.parent().ok_or_else(|| io::Error::other("Cannot determine parent directory."))?;
    let mut name = new_name.to_string();
    if !has_extension(&name)
        && let Some(ext) = path.extension().filter(|e| !e.is_empty())
    {
        name.push('.');
        name.push_str(&ext.to_string_lossy());
    }
    let dest = dir.join(&name);
    if same_path_ignore_case(&path, &dest) {
        return Ok(dest);
    }
    crate::platform::windows::move_file_no_replace(&path, &dest)?;
    Ok(dest)
}

/// Legacy `CopyToFolder`: creates the folder, copies under the same name; the legacy UI used
/// `overwrite: true`. Copying a file onto itself is a no-op (the legacy app crashed there).
pub fn copy_to_folder(path: &Path, dir: &Path, overwrite: bool) -> io::Result<PathBuf> {
    if !path.is_file() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "Source file not found."));
    }
    fs::create_dir_all(dir)?;
    let name = path.file_name().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "No file name."))?;
    let dest = dir.join(name);
    if same_path_ignore_case(&std::path::absolute(path)?, &std::path::absolute(&dest)?) {
        return Ok(dest);
    }
    if !overwrite && dest.exists() {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, "A file with that name already exists."));
    }
    fs::copy(path, &dest)?;
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(dir: &Path, name: &str, body: &str) -> PathBuf {
        let p = dir.join(name);
        fs::write(&p, body).unwrap();
        p
    }

    #[test]
    fn rename_keeps_extension() {
        let dir = tempfile::tempdir().unwrap();
        let a = file(dir.path(), "a.jpg", "x");
        let b = rename_file(&a, "b").unwrap();
        assert_eq!(b.file_name().unwrap(), "b.jpg");
        assert!(b.exists() && !a.exists());
        let c = rename_file(&b, "c.png").unwrap();
        assert_eq!(c.file_name().unwrap(), "c.png", "an explicit extension is kept as typed");
        let d = rename_file(&c, " d. ").unwrap();
        assert_eq!(d.file_name().unwrap(), "d..png", "a trailing dot is no extension in .NET");
    }

    #[test]
    fn rename_refuses_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let a = file(dir.path(), "a.jpg", "a");
        let b = file(dir.path(), "b.jpg", "b");
        assert!(rename_file(&a, "b").is_err());
        assert!(rename_file(&a, "B.JPG").is_err(), "case-insensitive file system");
        assert_eq!(fs::read_to_string(&b).unwrap(), "b");
        assert!(a.exists());
    }

    #[test]
    fn rename_same_name_noop() {
        let dir = tempfile::tempdir().unwrap();
        let a = file(dir.path(), "a.jpg", "a");
        let same = rename_file(&a, "A").unwrap();
        assert!(same_path_ignore_case(&same, &a));
        assert!(a.exists());
    }

    #[test]
    fn rename_rejects_bad_input() {
        let dir = tempfile::tempdir().unwrap();
        let a = file(dir.path(), "a.jpg", "a");
        assert_eq!(rename_file(&a, "   ").unwrap_err().kind(), io::ErrorKind::InvalidInput);
        assert_eq!(rename_file(&a, r"..\escape").unwrap_err().kind(), io::ErrorKind::InvalidInput);
        assert_eq!(rename_file(&a, "x?y").unwrap_err().kind(), io::ErrorKind::InvalidInput);
        assert_eq!(rename_file(&dir.path().join("missing.jpg"), "b").unwrap_err().kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn copy_to_folder_creates_dir() {
        let dir = tempfile::tempdir().unwrap();
        let a = file(dir.path(), "a.jpg", "a");
        let target = dir.path().join("out").join("deeper");
        let copied = copy_to_folder(&a, &target, true).unwrap();
        assert_eq!(copied, target.join("a.jpg"));
        assert_eq!(fs::read_to_string(&copied).unwrap(), "a");
        fs::write(&a, "changed").unwrap();
        copy_to_folder(&a, &target, true).unwrap();
        assert_eq!(fs::read_to_string(&copied).unwrap(), "changed", "overwrites like the legacy UI");
        assert_eq!(copy_to_folder(&a, &target, false).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(copy_to_folder(&a, dir.path(), true).unwrap(), a, "copy onto itself is a no-op");
    }
}
