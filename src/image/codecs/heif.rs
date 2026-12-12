//! HEIC/HEIF/AVIF through `libheif.dll` (with libde265 for HEVC and dav1d for AV1), loaded at
//! run time. Without the DLLs the viewer still starts and these files show the normal error
//! state ("libheif is not available").
//!
//! Search order: the exe folder, then `vendor\native\x64` next to the exe's parents (dev
//! builds), then the source tree's `vendor\native\x64` (tests).

use std::ffi::{CStr, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use ::image::RgbaImage;
use libloading::os::windows::{LOAD_WITH_ALTERED_SEARCH_PATH, Library, Symbol};

use super::{Ctx, Decoded, check_dimensions, finish_frame};
use crate::image::decoder::DecodeError;

#[repr(C)]
#[derive(Clone, Copy)]
struct HeifError {
    code: c_int,
    subcode: c_int,
    message: *const c_char,
}

const HEIF_COLORSPACE_RGB: c_int = 1;
const HEIF_CHROMA_INTERLEAVED_RGBA: c_int = 11;
const HEIF_CHANNEL_INTERLEAVED: c_int = 10;

type FnInit = unsafe extern "C" fn(*mut c_void) -> HeifError;
type FnContextAlloc = unsafe extern "C" fn() -> *mut c_void;
type FnContextFree = unsafe extern "C" fn(*mut c_void);
type FnReadFromMemory = unsafe extern "C" fn(*mut c_void, *const c_void, usize, *const c_void) -> HeifError;
type FnPrimaryHandle = unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> HeifError;
type FnHandleRelease = unsafe extern "C" fn(*mut c_void);
type FnHandleInt = unsafe extern "C" fn(*const c_void) -> c_int;
type FnDecodeImage = unsafe extern "C" fn(*const c_void, *mut *mut c_void, c_int, c_int, *const c_void) -> HeifError;
type FnImageRelease = unsafe extern "C" fn(*const c_void);
type FnGetPlane = unsafe extern "C" fn(*const c_void, c_int, *mut c_int) -> *const u8;
type FnImageDim = unsafe extern "C" fn(*const c_void, c_int) -> c_int;
type FnVersion = unsafe extern "C" fn() -> *const c_char;
type FnThumbCount = unsafe extern "C" fn(*const c_void) -> c_int;
type FnThumbIds = unsafe extern "C" fn(*const c_void, *mut u32, c_int) -> c_int;
type FnGetThumb = unsafe extern "C" fn(*const c_void, u32, *mut *mut c_void) -> HeifError;

struct LibHeif {
    _lib: Library,
    context_alloc: FnContextAlloc,
    context_free: FnContextFree,
    read_from_memory: FnReadFromMemory,
    primary_handle: FnPrimaryHandle,
    handle_release: FnHandleRelease,
    handle_width: FnHandleInt,
    handle_height: FnHandleInt,
    handle_luma_bits: FnHandleInt,
    decode_image: FnDecodeImage,
    image_release: FnImageRelease,
    get_plane: FnGetPlane,
    image_width: FnImageDim,
    image_height: FnImageDim,
    version: FnVersion,
}

// SAFETY: libheif's C API is thread-safe for separate contexts, and the struct only holds
// function pointers plus the library handle that keeps them valid.
unsafe impl Send for LibHeif {}
unsafe impl Sync for LibHeif {}

static LIBHEIF: OnceLock<Option<LibHeif>> = OnceLock::new();

/// PViewer's own folder, as installed. Never parent folders: they could hold a planted DLL
/// (any user can create `C:\vendor\...`).
fn candidate_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf)).into_iter().collect();
    // Started by cargo (`cargo run`, tests and the PViewer.exe processes they launch): cargo sets
    // CARGO_MANIFEST_DIR at run time, so the repository's prebuilt DLLs are used.
    if let Some(root) = std::env::var_os("CARGO_MANIFEST_DIR") {
        dirs.push(PathBuf::from(root).join("vendor").join("native").join("x64"));
    }
    dirs
}

fn load() -> Option<LibHeif> {
    for dir in candidate_dirs() {
        let path = dir.join("libheif.dll");
        if !path.is_file() {
            continue;
        }
        // SAFETY: loading a DLL runs its initialisers; libheif and its codec DLLs are trusted
        // files shipped next to the app. LOAD_WITH_ALTERED_SEARCH_PATH makes Windows resolve
        // libde265.dll and dav1d.dll from the same folder.
        let lib = match unsafe { Library::load_with_flags(&path, LOAD_WITH_ALTERED_SEARCH_PATH) } {
            Ok(lib) => lib,
            Err(e) => {
                tracing::warn!("libheif.dll found but could not be loaded: {e}");
                continue;
            }
        };
        match bind(lib) {
            Ok(heif) => {
                // SAFETY: heif_init accepts NULL parameters; heif_get_version returns a static string.
                unsafe {
                    let init: Option<Symbol<FnInit>> = heif.lib_symbol(b"heif_init\0");
                    if let Some(init) = init {
                        init(std::ptr::null_mut());
                    }
                    let version = CStr::from_ptr((heif.version)()).to_string_lossy().into_owned();
                    tracing::info!("libheif {version} loaded");
                }
                return Some(heif);
            }
            Err(e) => tracing::warn!("libheif.dll is missing functions: {e}"),
        }
    }
    tracing::warn!("libheif.dll not found; HEIC/HEIF/AVIF files cannot be opened");
    None
}

impl LibHeif {
    /// Optional symbol lookup on the already-loaded library.
    unsafe fn lib_symbol<T>(&self, name: &[u8]) -> Option<Symbol<T>> {
        // SAFETY: the caller supplies the correct function type for `name`.
        unsafe { self._lib.get(name).ok() }
    }
}

fn bind(lib: Library) -> Result<LibHeif, libloading::Error> {
    // SAFETY: each symbol is looked up with the signature declared in libheif's heif.h
    // (stable C API since 1.x); the pointers stay valid while `_lib` is alive.
    unsafe {
        macro_rules! sym {
            ($name:literal) => {
                *lib.get(concat!($name, "\0").as_bytes())?
            };
        }
        Ok(LibHeif {
            context_alloc: sym!("heif_context_alloc"),
            context_free: sym!("heif_context_free"),
            read_from_memory: sym!("heif_context_read_from_memory_without_copy"),
            primary_handle: sym!("heif_context_get_primary_image_handle"),
            handle_release: sym!("heif_image_handle_release"),
            handle_width: sym!("heif_image_handle_get_width"),
            handle_height: sym!("heif_image_handle_get_height"),
            handle_luma_bits: sym!("heif_image_handle_get_luma_bits_per_pixel"),
            decode_image: sym!("heif_decode_image"),
            image_release: sym!("heif_image_release"),
            get_plane: sym!("heif_image_get_plane_readonly"),
            image_width: sym!("heif_image_get_width"),
            image_height: sym!("heif_image_get_height"),
            version: sym!("heif_get_version"),
            _lib: lib,
        })
    }
}

fn check(err: HeifError) -> Result<(), DecodeError> {
    if err.code == 0 {
        return Ok(());
    }
    let message = if err.message.is_null() {
        format!("libheif error {}", err.code)
    } else {
        // SAFETY: libheif error messages are static NUL-terminated strings.
        unsafe { CStr::from_ptr(err.message) }.to_string_lossy().into_owned()
    };
    Err(DecodeError::Corrupt(message))
}

/// Frees libheif objects on every exit path.
struct Guard<'a> {
    heif: &'a LibHeif,
    ctx: *mut c_void,
    handle: *mut c_void,
    thumb_handle: *mut c_void,
    image: *mut c_void,
}

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        // SAFETY: each pointer was returned by the matching libheif allocator and is released once.
        unsafe {
            if !self.image.is_null() {
                (self.heif.image_release)(self.image);
            }
            if !self.thumb_handle.is_null() {
                (self.heif.handle_release)(self.thumb_handle);
            }
            if !self.handle.is_null() {
                (self.heif.handle_release)(self.handle);
            }
            if !self.ctx.is_null() {
                (self.heif.context_free)(self.ctx);
            }
        }
    }
}

/// Picks an embedded HEIF thumbnail handle when a small preview/filmstrip thumbnail (`<= 256 px`)
/// is requested and an embedded thumbnail is at least as large as the target box, avoiding a full
/// 35+ MB decode.
unsafe fn try_embedded_thumbnail(heif: &LibHeif, primary: *mut c_void, max_size: Option<(u32, u32)>) -> *mut c_void {
    let Some((mw, mh)) = max_size else { return std::ptr::null_mut() };
    if mw.max(mh) > 256 {
        return std::ptr::null_mut();
    }
    unsafe {
        let (Some(count_fn), Some(ids_fn), Some(get_fn)) = (
            heif.lib_symbol::<FnThumbCount>(b"heif_image_handle_get_number_of_thumbnails\0"),
            heif.lib_symbol::<FnThumbIds>(b"heif_image_handle_get_list_of_thumbnail_IDs\0"),
            heif.lib_symbol::<FnGetThumb>(b"heif_image_handle_get_thumbnail\0"),
        ) else {
            return std::ptr::null_mut();
        };
        let count = count_fn(primary);
        if count <= 0 {
            return std::ptr::null_mut();
        }
        let mut ids = vec![0u32; count.min(8) as usize];
        let got = ids_fn(primary, ids.as_mut_ptr(), ids.len() as c_int);
        for &id in ids.iter().take(got.max(0) as usize) {
            let mut th: *mut c_void = std::ptr::null_mut();
            if get_fn(primary, id, &mut th).code == 0 && !th.is_null() {
                let tw = u32::try_from((heif.handle_width)(th)).unwrap_or(0);
                let th_h = u32::try_from((heif.handle_height)(th)).unwrap_or(0);
                if tw >= mw.min(64) && th_h >= mh.min(64) {
                    return th;
                }
                (heif.handle_release)(th);
            }
        }
        std::ptr::null_mut()
    }
}

/// `true` when libheif and its codec DLLs could be loaded.
pub fn available() -> bool {
    LIBHEIF.get_or_init(load).is_some()
}

pub(crate) fn decode(ctx: &Ctx, data: &[u8]) -> Result<Decoded, DecodeError> {
    let heif = LIBHEIF.get_or_init(load).as_ref().ok_or(DecodeError::NativeLibraryMissing("libheif"))?;
    // SAFETY: all calls follow libheif's documented ownership rules; `data` outlives the
    // context because the context is freed by `guard` before this function returns.
    unsafe {
        let mut guard = Guard {
            heif,
            ctx: (heif.context_alloc)(),
            handle: std::ptr::null_mut(),
            thumb_handle: std::ptr::null_mut(),
            image: std::ptr::null_mut(),
        };
        if guard.ctx.is_null() {
            return Err(DecodeError::Corrupt("libheif could not allocate a context.".into()));
        }
        check((heif.read_from_memory)(guard.ctx, data.as_ptr().cast(), data.len(), std::ptr::null()))?;
        check((heif.primary_handle)(guard.ctx, &mut guard.handle))?;
        let full_width = u32::try_from((heif.handle_width)(guard.handle)).unwrap_or(0);
        let full_height = u32::try_from((heif.handle_height)(guard.handle)).unwrap_or(0);
        check_dimensions(full_width, full_height)?;
        let bits = (heif.handle_luma_bits)(guard.handle);
        ctx.check_cancel()?;

        guard.thumb_handle = try_embedded_thumbnail(heif, guard.handle, ctx.max_size);
        let decode_handle = if !guard.thumb_handle.is_null() { guard.thumb_handle } else { guard.handle };

        check((heif.decode_image)(decode_handle, &mut guard.image, HEIF_COLORSPACE_RGB, HEIF_CHROMA_INTERLEAVED_RGBA, std::ptr::null()))?;
        ctx.check_cancel()?;
        let w = usize::try_from((heif.image_width)(guard.image, HEIF_CHANNEL_INTERLEAVED)).unwrap_or(0);
        let h = usize::try_from((heif.image_height)(guard.image, HEIF_CHANNEL_INTERLEAVED)).unwrap_or(0);
        let mut stride: c_int = 0;
        let plane = (heif.get_plane)(guard.image, HEIF_CHANNEL_INTERLEAVED, &mut stride);
        let stride = usize::try_from(stride).unwrap_or(0);
        if plane.is_null() || w == 0 || h == 0 || stride < w * 4 {
            return Err(DecodeError::Corrupt("libheif returned no pixels.".into()));
        }
        let mut rgba = Vec::with_capacity(w * h * 4);
        for row in 0..h {
            rgba.extend_from_slice(std::slice::from_raw_parts(plane.add(row * stride), w * 4));
        }
        let used_thumb = !guard.thumb_handle.is_null();
        drop(guard);
        let img = RgbaImage::from_raw(w as u32, h as u32, rgba).ok_or_else(|| DecodeError::Corrupt("Bad HEIF buffer.".into()))?;
        // libheif applies the irot/imir transforms, so the decoded size is the display size.
        let (width, height) = if used_thumb { (full_width, full_height) } else { img.dimensions() };
        let frame = finish_frame(ctx, img, 1, false);
        Ok(Decoded::single(frame, width, height, if bits > 8 { 64 } else { 32 }, (96.0, 96.0)))
    }
}
