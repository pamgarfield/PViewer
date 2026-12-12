# PViewer Architecture

PViewer is a native Windows image viewer and editor built with **Rust** and **Slint**.

## Crate Layout

The package consists of a testable core library (`src/lib.rs`) and the `PViewer.exe` GUI binary (`src/main.rs`).

| Module | Role |
|---|---|
| `cli` | Command-line switches (`/fs`, `/slideshow`, `/thumbs`, `/theme=`, `/convert=`, edit flags, `/screenshot=`, `/auto-exit`, …) |
| `config` | Persistent `settings.json` and `%LOCALAPPDATA%\PViewer` data directories |
| `logging` | Daily `logs\pviewer-YYYYMMDD.log` rotation (7 files kept), panic hooks, `catch_panic` decoder isolation |
| `navigation` | Natural Explorer-order folder traversal (`StrCmpLogicalW`), previous/next stepping |
| `image::registry` | 42 supported extensions and magic-byte format detection |
| `image::decoder`, `image::codecs` | Decoder dispatch and per-format decoders (`image`, `tiff`, `resvg`, `jxl-oxide`, `rawler`, `hayro-jpeg2000`, `libheif`) |
| `image::cache` | Byte-bounded LRU cache (64 MB) keyed by file size and mtime |
| `image::metadata`, `image::jpeg_info` | EXIF extraction, RGB histogram, info pane text, JPEG MCU metadata |
| `image::processor` | SIMD resize (`fast_image_resize`), rotate, flip, crop, Rec. 709 grayscale, auto-adjust, multi-format encoding |
| `image::lossless_jpeg` | Lossless DCT/MCU-domain JPEG crop, 90°/180°/270° rotate, and flip |
| `image::isobmff_crop` | Lossless ISOBMFF `clap` box crop for HEIC/AVIF |
| `image::batch` | `rayon`-parallel batch convert and rename with pattern tokens (`$N`, `$W`, `$H`, `###`) |
| `image::acrylic` | Quarter-resolution Gaussian blur + Fluent luminosity/tint surface for flyouts |
| `app::loader` | Background decode workers, generation cancellation, neighbor prefetching, full-res zoom upgrades |
| `app::view`, `app::keymap` | Zoom/fit/pan math, status/title formatting, keyboard shortcuts |
| `fileops`, `platform` | File rename/delete/copy, Win32 shell integration, clipboard, registry, fonts, frameless window chrome |
| `controller` (binary) | Connects the Slint window, editing session/Undo stack, and async background tasks |
| `ui/*.slint` (binary) | Fluent Design main window, crop overlay, resize/batch dialogs, settings page, theme tokens |

`unsafe` is restricted to `platform` (Win32 FFI) and the dynamic `libheif.dll` loader.

## Threads & Data Flow

- The UI thread runs the Slint/winit event loop and owns the window controller.
- `app::loader` runs dedicated background decode workers. Every navigation increments a generation counter so superseded queued or running decodes are cancelled immediately; decoded results marshal back via `slint::invoke_from_event_loop`. After displaying an image, adjacent neighbors are prefetched into the LRU cache for 0–2 ms stepping.
- First paint decodes a viewport-sized preview; full-resolution decoding runs on demand when zooming in.
- Decoding memory safety: images whose RGBA buffer would exceed 1.5 GiB are rejected before allocation; RGB images are resized before adding an alpha channel; 16-bit PSDs are reduced row by row.
- Launch-file decoding begins immediately before window creation so the first frame paints with the image ready.

## Window & Rendering

- **Renderer:** Slint 1.19 with the `winit` backend and pure-Rust CPU software renderer (`renderer-software`) by default — delivering ~10–18 ms cold opens, 0 VRAM usage, and zero GPU driver initialization overhead. `PVIEWER_RENDERER` overrides the renderer at runtime.
- **Frameless Chrome:** Frameless winit window with DWM shadow and a Win32 subclass handling `WM_NCHITTEST` (`HTCAPTION` and resize borders) for native drag, Aero Snap, double-click maximize, and system menu.
- **Theme:** Resolved from `/theme=`, saved preference, or Windows system app mode, responding dynamically to `WM_SETTINGCHANGE`, `WM_THEMECHANGED`, and `WM_DWMCOLORIZATIONCOLORCHANGED`.
- **Editing & Undo:** Interactive crop overlay, non-destructive Undo/Redo stack (up to 20 steps bounded by a 256 MB RAM budget), and pure-Rust lossless JPEG / ISOBMFF exports.

## Data, Privacy & Reliability

- All application data lives in `%LOCALAPPDATA%\PViewer` (`settings.json`, `logs\`); `PVIEWER_DATA_DIR` overrides it for isolated tests.
- Logs never record personal file paths by default (files appear as `<.jpg file>` unless `PVIEWER_LOG_PATHS=1`). No network requests are ever made.
- Settings includes *Remember recent files*, *Clear recent files*, and *Clear logs and cache*.
- Third-party decoders execute inside `logging::catch_panic` so malformed files degrade cleanly into errors or embedded-JPEG fallbacks rather than crashing the viewer.

## Test Suites

| Suite | Command | Coverage |
|---|---|---|
| Unit tests | `cargo test --lib` | CLI, settings, logging, navigation, view math, keymap, formats, metadata, editing, lossless JPEG, batch, acrylic, fonts, chrome |
| Format compatibility | `cargo test --release --test format_compatibility` | Decodes the 42-format corpus (`tests/format_compatibility/results.md`) |
| Integration | `cargo test --test integration` | Launches `PViewer.exe` in an isolated temp data dir: screenshots, Recent Files, log privacy, corrupt inputs, `/convert` CLI |
| Performance | `cargo test --release --test performance -- --ignored --nocapture` | Cold open latency, folder stepping, RAM footprint, and 20-cycle reliability (`tests/performance/results.md`) |
