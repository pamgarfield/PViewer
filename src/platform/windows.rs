//! Win32 shell, clipboard, registry and font helpers.
//!
//! Together with the libheif loader this is the only place with `unsafe` FFI.

use std::cmp::Ordering;
use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use ::image::ImageEncoder as _;

use windows::core::PCWSTR;

/// Decimal separator, group separator and `LOCALE_SGROUPING` of the user's regional format.
pub fn user_number_format() -> Option<(String, String, String)> {
    use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_SDECIMAL, LOCALE_SGROUPING, LOCALE_STHOUSAND};
    let info = |lctype: u32| -> Option<String> {
        let mut buf = [0u16; 32];
        // SAFETY: the buffer outlives the call; a null name means LOCALE_NAME_USER_DEFAULT.
        let n = unsafe { GetLocaleInfoEx(PCWSTR::null(), lctype, Some(&mut buf)) };
        (n > 0).then(|| String::from_utf16_lossy(&buf[..(n as usize - 1).min(buf.len())]))
    };
    Some((info(LOCALE_SDECIMAL)?, info(LOCALE_STHOUSAND)?, info(LOCALE_SGROUPING)?))
}

fn wide_path(path: &Path) -> io::Result<Vec<u16>> {
    Ok(to_wide(std::path::absolute(path)?.as_os_str()))
}

/// `MoveFileExW` without `MOVEFILE_REPLACE_EXISTING` (`File.Move(src, dst, overwrite: false)`).
pub fn move_file_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    use windows::Win32::Storage::FileSystem::{MOVEFILE_COPY_ALLOWED, MoveFileExW};
    let (from, to) = (wide_path(from)?, wide_path(to)?);
    // SAFETY: both buffers are NUL-terminated and outlive the call.
    unsafe { MoveFileExW(PCWSTR(from.as_ptr()), PCWSTR(to.as_ptr()), MOVEFILE_COPY_ALLOWED) }.map_err(win_err)
}

fn win_err(e: windows::core::Error) -> io::Error {
    io::Error::from_raw_os_error(e.code().0 & 0xFFFF)
}

/// Legacy `DeleteToRecycleBin` (VB `FileSystem.DeleteFile` with `OnlyErrorDialogs` and
/// `SendToRecycleBin`): `SHFileOperationW` with `FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT`.
/// A missing file is not an error.
pub fn delete_to_recycle_bin(path: &Path) -> io::Result<()> {
    use windows::Win32::UI::Shell::{FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_SILENT, SHFILEOPSTRUCTW, SHFileOperationW};
    if !path.exists() {
        return Ok(());
    }
    let mut from = wide_path(path)?;
    from.push(0); // double-NUL-terminated list
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_SILENT.0) as u16,
        ..Default::default()
    };
    // SAFETY: `op` points at a buffer that outlives the call.
    let rc = unsafe { SHFileOperationW(&mut op) };
    if op.fAnyOperationsAborted.as_bool() {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "The delete was cancelled."));
    }
    if rc != 0 {
        return Err(io::Error::other(format!("The file could not be moved to the Recycle Bin (error {rc:#x}).")));
    }
    Ok(())
}

/// Legacy `OpenContainingFolderAndSelect`: `explorer.exe /select,"<path>"`.
pub fn open_containing_folder_and_select(path: &Path) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    if !path.exists() {
        return Ok(());
    }
    let full = std::path::absolute(path)?;
    let mut arg = std::ffi::OsString::from("/select,\"");
    arg.push(full.as_os_str());
    arg.push("\"");
    std::process::Command::new("explorer.exe").raw_arg(arg).spawn().map(drop)
}

/// Legacy `SetAsDesktopWallpaper`: `SystemParametersInfoW(SPI_SETDESKWALLPAPER, …,
/// SPIF_UPDATEINIFILE | SPIF_SENDWININICHANGE)`.
pub fn set_desktop_wallpaper(path: &Path) -> io::Result<()> {
    use windows::Win32::UI::WindowsAndMessaging::{SPI_SETDESKWALLPAPER, SPIF_SENDWININICHANGE, SPIF_UPDATEINIFILE, SystemParametersInfoW};
    if !path.is_file() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "Image file not found."));
    }
    let mut wide = wide_path(path)?;
    // SAFETY: the NUL-terminated buffer outlives the call.
    unsafe { SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, Some(wide.as_mut_ptr().cast()), SPIF_UPDATEINIFILE | SPIF_SENDWININICHANGE) }
        .map_err(win_err)
}

fn shell_execute(file: &OsStr, parameters: Option<&OsStr>) -> io::Result<()> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let file = to_wide(file);
    let params = parameters.map(to_wide);
    let verb = to_wide(OsStr::new("open"));
    // SAFETY: all strings are NUL-terminated buffers that outlive the call.
    let rc = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            params.as_ref().map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr())),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // ShellExecute returns a value greater than 32 on success.
    if rc.0 as usize > 32 { Ok(()) } else { Err(io::Error::other(format!("ShellExecute failed ({})", rc.0 as usize))) }
}

/// Opens a URI with its handler (`ms-settings:defaultapps` for "Set as default app…").
pub fn open_uri(uri: &str) -> io::Result<()> {
    shell_execute(OsStr::new(uri), None)
}

/// Legacy print: `mspaint.exe /p "<path>"` through the shell.
pub fn print_with_paint(path: &Path) -> io::Result<()> {
    let mut params = std::ffi::OsString::from("/p \"");
    params.push(path.as_os_str());
    params.push("\"");
    shell_execute(OsStr::new("mspaint.exe"), Some(&params))
}

/// Puts the image on the clipboard as `CF_DIBV5` (32-bit with alpha; Windows synthesizes
/// `CF_DIB`/`CF_BITMAP`) and as the registered `PNG` format for apps that keep transparency.
pub fn copy_image_to_clipboard(img: &::image::RgbaImage) -> io::Result<()> {
    use windows::Win32::Foundation::{HANDLE, HGLOBAL};
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData};
    use windows::Win32::Foundation::GlobalFree;
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::Win32::System::Ole::CF_DIBV5;

    let dib = dibv5_bytes(img);
    let mut png = Vec::new();
    ::image::codecs::png::PngEncoder::new_with_quality(
        &mut png,
        ::image::codecs::png::CompressionType::Fast,
        ::image::codecs::png::FilterType::Adaptive,
    )
    .write_image(img.as_raw(), img.width(), img.height(), ::image::ExtendedColorType::Rgba8)
    .map_err(io::Error::other)?;

    let to_global = |bytes: &[u8]| -> io::Result<HGLOBAL> {
        // SAFETY: the allocation is at least `bytes.len()` long and locked while we copy.
        unsafe {
            let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).map_err(win_err)?;
            let p = GlobalLock(h);
            if p.is_null() {
                let _ = GlobalFree(Some(h));
                return Err(io::Error::last_os_error());
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p.cast::<u8>(), bytes.len());
            let _ = GlobalUnlock(h);
            Ok(h)
        }
    };

    // The clipboard may be held briefly by another process.
    let mut opened = false;
    for _ in 0..10 {
        // SAFETY: plain Win32 call; closed below.
        if unsafe { OpenClipboard(None) }.is_ok() {
            opened = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    if !opened {
        return Err(io::Error::other("The clipboard is in use by another application."));
    }
    let result = (|| -> io::Result<()> {
        // SAFETY: the clipboard is open; on success the system owns the handles.
        unsafe {
            EmptyClipboard().map_err(win_err)?;
            let h = to_global(&dib)?;
            if let Err(e) = SetClipboardData(CF_DIBV5.0 as u32, Some(HANDLE(h.0))) {
                let _ = GlobalFree(Some(h));
                return Err(win_err(e));
            }
            let png_format = RegisterClipboardFormatW(windows::core::w!("PNG"));
            if png_format != 0 {
                let h = to_global(&png)?;
                if SetClipboardData(png_format, Some(HANDLE(h.0))).is_err() {
                    let _ = GlobalFree(Some(h));
                }
            }
        }
        Ok(())
    })();
    // SAFETY: we opened it above.
    let _ = unsafe { CloseClipboard() };
    result
}

/// `BITMAPV5HEADER` + bottom-up BGRA rows (straight alpha, `BI_BITFIELDS`, sRGB).
fn dibv5_bytes(img: &::image::RgbaImage) -> Vec<u8> {
    use windows::Win32::Graphics::Gdi::{BI_BITFIELDS, BITMAPV5HEADER};
    let (w, h) = img.dimensions();
    let header = BITMAPV5HEADER {
        bV5Size: std::mem::size_of::<BITMAPV5HEADER>() as u32,
        bV5Width: w as i32,
        bV5Height: h as i32,
        bV5Planes: 1,
        bV5BitCount: 32,
        bV5Compression: BI_BITFIELDS,
        bV5SizeImage: w * h * 4,
        bV5RedMask: 0x00FF_0000,
        bV5GreenMask: 0x0000_FF00,
        bV5BlueMask: 0x0000_00FF,
        bV5AlphaMask: 0xFF00_0000,
        bV5CSType: 0x7352_4742, // LCS_sRGB
        bV5Intent: 4,           // LCS_GM_IMAGES
        ..Default::default()
    };
    let mut out = Vec::with_capacity(header.bV5Size as usize + (w * h * 4) as usize);
    // SAFETY: BITMAPV5HEADER is a plain repr(C) struct.
    out.extend_from_slice(unsafe {
        std::slice::from_raw_parts((&header as *const BITMAPV5HEADER).cast::<u8>(), std::mem::size_of::<BITMAPV5HEADER>())
    });
    for row in img.as_raw().chunks_exact(w as usize * 4).rev() {
        for px in row.as_chunks::<4>().0 {
            out.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        }
    }
    out
}

fn read_hkcu(subkey: &str, value: &str, binary: bool) -> Option<Vec<u8>> {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RegGetValueW};
    let (subkey, value) = (to_wide(OsStr::new(subkey)), to_wide(OsStr::new(value)));
    let flags = if binary { RRF_RT_REG_BINARY } else { RRF_RT_REG_DWORD };
    let mut buf = [0u8; 64];
    let mut len = buf.len() as u32;
    // SAFETY: `buf`/`len` describe a valid writable buffer; strings are NUL-terminated.
    let rc = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, PCWSTR(subkey.as_ptr()), PCWSTR(value.as_ptr()), flags, None, Some(buf.as_mut_ptr().cast()), Some(&mut len))
    };
    (rc.0 == 0).then(|| buf[..len as usize].to_vec())
}

/// A `REG_DWORD` under `HKEY_CURRENT_USER`.
pub(crate) fn read_hkcu_dword(subkey: &str, value: &str) -> Option<u32> {
    read_hkcu(subkey, value, false).and_then(|b| b.get(..4).map(|d| u32::from_le_bytes([d[0], d[1], d[2], d[3]])))
}

/// `AppsUseLightTheme` (missing value = light, as Windows treats it).
pub fn system_uses_light_theme() -> bool {
    read_hkcu(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "AppsUseLightTheme", false)
        .and_then(|b| b.get(..4).map(|d| u32::from_le_bytes([d[0], d[1], d[2], d[3]])))
        .is_none_or(|v| v != 0)
}

/// The accent ramp as `0xRRGGBB`: light3, light2, light1, accent, dark1, dark2, dark3 — the
/// same values `UISettings.GetColorValue` returns (checked on this machine).
pub fn accent_palette() -> Option<[u32; 7]> {
    let raw = read_hkcu(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent", "AccentPalette", true)?;
    if raw.len() < 28 {
        return None;
    }
    let mut out = [0u32; 7];
    for (i, c) in raw.as_chunks::<4>().0.iter().take(7).enumerate() {
        out[i] = (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32;
    }
    Some(out)
}

fn windows_font_exists(file: &str) -> bool {
    let fonts = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows")).join("Fonts");
    fonts.join(file).exists()
        || std::env::var_os("LOCALAPPDATA")
            .map(|l| PathBuf::from(l).join(r"Microsoft\Windows\Fonts").join(file).exists())
            .unwrap_or(false)
}

/// WinUI's text font: Segoe UI Variable on Windows 11, Segoe UI before.
pub fn ui_font_family() -> &'static str {
    static FAMILY: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    FAMILY.get_or_init(|| if windows_font_exists("SegUIVar.ttf") { "Segoe UI Variable Text" } else { "Segoe UI" })
}

/// WinUI's `SymbolThemeFontFamily`: Segoe Fluent Icons, falling back to Segoe MDL2 Assets.
pub fn icon_font_family() -> &'static str {
    static FAMILY: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    FAMILY.get_or_init(|| if windows_font_exists("SegoeIcons.ttf") { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" })
}

/// NUL-terminated UTF-16 copy of `s` for Win32 calls.
pub fn to_wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// Explorer's "natural" order (`StrCmpLogicalW`), which the legacy app sorted folders with.
/// Both slices must be NUL-terminated; build them with [`to_wide`].
pub fn str_cmp_logical_wide(a: &[u16], b: &[u16]) -> Ordering {
    if a.last() != Some(&0) || b.last() != Some(&0) {
        let terminate = |s: &[u16]| s.iter().copied().take_while(|&c| c != 0).chain(std::iter::once(0)).collect::<Vec<_>>();
        return str_cmp_logical_wide(&terminate(a), &terminate(b));
    }
    // SAFETY: both pointers come from live, NUL-terminated UTF-16 buffers that outlive the call,
    // and StrCmpLogicalW only reads up to the terminator.
    let result = unsafe { windows::Win32::UI::Shell::StrCmpLogicalW(PCWSTR(a.as_ptr()), PCWSTR(b.as_ptr())) };
    result.cmp(&0)
}

/// [`str_cmp_logical_wide`] for two names.
pub fn str_cmp_logical(a: &OsStr, b: &OsStr) -> Ordering {
    str_cmp_logical_wide(&to_wide(a), &to_wide(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logical_compare_matches_explorer() {
        let cmp = |a: &str, b: &str| str_cmp_logical(OsStr::new(a), OsStr::new(b));
        assert_eq!(cmp("img2.jpg", "img10.jpg"), Ordering::Less);
        assert_eq!(cmp("IMG10.jpg", "img2.jpg"), Ordering::Greater);
        assert_eq!(cmp("a.jpg", "A.JPG"), Ordering::Equal);
        assert_eq!(cmp("sample_01.jpg", "sample_02.png"), Ordering::Less);
        assert_eq!(str_cmp_logical_wide(&[b'b' as u16], &[b'a' as u16]), Ordering::Greater, "unterminated input is handled");
    }

    #[test]
    fn fonts_resolve_on_this_machine() {
        let fluent = windows_font_exists("SegoeIcons.ttf");
        assert_eq!(icon_font_family(), if fluent { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" });
        assert!(ui_font_family().starts_with("Segoe UI"));
    }

    #[test]
    fn theme_and_accent_read_from_registry() {
        // Values differ per machine; only check that reading works and is well formed.
        let _ = system_uses_light_theme();
        if let Some(p) = accent_palette() {
            assert!(p.iter().all(|c| *c <= 0xFF_FFFF));
        }
    }

    #[test]
    fn dibv5_layout() {
        let img = ::image::RgbaImage::from_raw(2, 2, vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]).unwrap();
        let dib = dibv5_bytes(&img);
        assert_eq!(dib.len(), 124 + 16);
        assert_eq!(&dib[0..4], &124u32.to_le_bytes());
        // Bottom-up: the last row first, BGRA.
        assert_eq!(&dib[124..132], &[11, 10, 9, 12, 15, 14, 13, 16]);
        assert_eq!(&dib[132..140], &[3, 2, 1, 4, 7, 6, 5, 8]);
    }

    #[test]
    fn missing_files_are_not_errors_for_shell_actions() {
        let missing = Path::new(r"Z:\pviewer\definitely-missing.jpg");
        assert!(delete_to_recycle_bin(missing).is_ok());
        assert!(open_containing_folder_and_select(missing).is_ok());
        assert!(set_desktop_wallpaper(missing).is_err());
    }

    /// Puts a temp file into the user's Recycle Bin, so it only runs on request:
    /// `cargo test --lib recycle_bin -- --ignored`.
    #[test]
    #[ignore = "touches the user's Recycle Bin"]
    fn recycle_bin_delete_removes_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("pviewer-recycle-test.txt");
        std::fs::write(&p, "x").unwrap();
        delete_to_recycle_bin(&p).unwrap();
        assert!(!p.exists());
    }

    /// Replaces the user's clipboard content: `cargo test --lib clipboard -- --ignored`.
    #[test]
    #[ignore = "replaces the user's clipboard"]
    fn clipboard_copy_succeeds() {
        let img = ::image::RgbaImage::from_pixel(64, 48, ::image::Rgba([10, 20, 30, 128]));
        copy_image_to_clipboard(&img).unwrap();
    }
}
