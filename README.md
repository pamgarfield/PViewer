# PViewer

A fast, lightweight, native Windows image viewer and editor built with **Rust** and **Slint**, designed with a clean Fluent Design UI and zero GPU driver overhead.

## Download

Grab the latest Windows 64-bit installer (**`PViewer-1.0.0-Setup.exe`**) from [**GitHub Releases**](https://github.com/pamgarfield/PViewer/releases/latest).

<p align="center">
  <img src="docs/screenshots/preview.gif" alt="PViewer Preview" width="840" />
</p>

## Screenshots

| Dark Mode | Light Mode |
| :---: | :---: |
| ![PViewer Dark Mode](docs/screenshots/dark-mode.png) | ![PViewer Light Mode](docs/screenshots/light-mode.png) |

| Info Panel (EXIF & Histogram) | Interactive Crop Mode |
| :---: | :---: |
| ![PViewer Info Panel](docs/screenshots/info-panel.png) | ![PViewer Crop Mode](docs/screenshots/crop-mode.png) |

<details open>
<summary><strong>Settings (Fluent Design)</strong></summary>
<p align="center">
  <img src="docs/screenshots/settings.png" alt="PViewer Settings" width="760" />
</p>
</details>

## Highlights

- **Fast startup & instant folder stepping:** ~10–18 ms cold open on typical images, **0–2 ms** prefetched folder navigation, and **0 VRAM** usage via Slint's pure-Rust CPU software renderer.
- **Tiny footprint:** **10.4 MB** Windows installer (`~29.8 MB` installed: `PViewer.exe` + native HEIF/AVIF decoders) and **~39 MB** steady RAM with a 12 MP photo open.
- **42 image formats out of the box** (no Microsoft Store codec extensions required):
  - Standard & web: `JPG/JPEG/JPE/JFIF`, `PNG`, `GIF` (animated), `WebP` (static & animated), `BMP/DIB/RLE`, `ICO/CUR`, `TIFF` (multi-page), `SVG`, `QOI`, `TGA`, `PCX`, `DDS`, `PBM/PGM/PPM`
  - Next-gen & HDR: `HEIC`, `HEIF`, `AVIF` (`libheif` + `dav1d` + `libde265`), `JXL` (`jxl-oxide`), `JP2/J2K` (`hayro-jpeg2000`), `EXR`, `HDR`, `PSD`
  - Camera RAW (`rawler`): `CR2`, `CR3`, `NEF`, `NRW`, `ARW`, `DNG`, `ORF`, `RW2`, `PEF`, `RAF`, `RAW`
- **Built-in image editing & batch tools (pure Rust):**
  - **Lossless JPEG** DCT/MCU-domain crop, 90°/180°/270° rotate, and horizontal/vertical flip (zero re-encoding, preserves quantization tables & metadata)
  - **ISOBMFF lossless crop** (`clap` box) for HEIC/AVIF
  - Interactive **Crop** overlay (aspect presets, swap, MCU grid snap, arrow-key nudging)
  - SIMD **Resize** (`fast_image_resize`: Lanczos, Bicubic, Bilinear, Nearest)
  - **Grayscale** (Rec. 709) & **Auto-adjust** (AutoLevel + AutoGamma)
  - 20-step **Undo / Redo** with a 256 MB RAM budget
  - **Save As** (`PNG`, `JPG`, `WebP`, `BMP`, `TIFF`, `GIF`, `ICO`, `QOI`, `TGA`) and **Save Lossless Copy**
  - Multi-threaded **Batch Convert / Rename** (`rayon`, with `$N`, `$W`, `$H`, `###` name patterns and optional resize)
  - **Headless CLI `/convert`** + edit switches (`/rotate_l`, `/rotate_r`, `/hflip`, `/vflip`, `/crop=`, `/resize=`, `/gray`)
- **Privacy first:** No telemetry, no network requests, no file paths written to logs by default, optional *Remember recent files* toggle, and one-click *Clear logs and cache*.

## Performance

Measured on Windows 10 x64 (`i7-10870H`, 16 GB RAM, 125% scaling). Full benchmark details in [`tests/performance/results.md`](tests/performance/results.md).

| Metric | PViewer |
|---|---:|
| Windows installer (`Setup.exe`) | **10.4 MB** |
| Installed footprint | **29.8 MB** (9 files) |
| Steady RAM (12 MP JPG open) | **39.0 MB** (0 VRAM) |
| Folder navigation (prefetched) | **0–2 ms** (median 1 ms) |
| HEIC cold open | **18 ms** |
| PNG 1080p cold open | **93 ms** |
| JPG 12 MP cold open | **182 ms** |
| WebP 12 MP (lossless) cold open | **421 ms** |
| Reliability (20 open/close cycles) | **20/20 clean** |

## Keyboard Shortcuts

| Action | Shortcut |
|---|---|
| Open / Save As / Save Lossless | `Ctrl+O` / `Ctrl+S` / `S` (in Crop) |
| Previous / Next image | `Left` / `Right` / `Space` / `Backspace` |
| Zoom In / Out / Fit / 100% | `+` / `-` / `F` / `1` / Mouse Wheel / Double-click |
| Rotate Left / Right / Flip H / Flip V | `L` / `R` / `H` / `V` |
| Crop / Resize / Grayscale / Auto-adjust | `C` / `Ctrl+R` / `Ctrl+G` / `Shift+A` |
| Undo / Redo | `Ctrl+Z` / `Ctrl+Y` |
| Batch Convert / Rename | `B` |
| Info Panel / Filmstrip / Fullscreen / Slideshow | `I` / `T` / `F11` (or `Enter`) / `W` |
| Rename / Delete to Recycle Bin / Copy | `F2` / `Del` / `Ctrl+C` |

## Building from Source (Windows x64)

### Prerequisites

- Rust **1.88+** (`x86_64-pc-windows-msvc` toolchain)
- Visual Studio Build Tools (MSVC C++ linker)
- Optional (for HEIC/HEIF/AVIF decoding): place `libheif.dll`, `dav1d.dll`, `libde265.dll` in `vendor/native/x64/` (see [`vendor/native/README.md`](vendor/native/README.md))

### Build & Test

```powershell
# Run unit tests
cargo test --lib

# Run integration tests (launches PViewer.exe in an isolated temp data directory)
cargo test --test integration

# Build optimized release binary (target\release\PViewer.exe)
cargo build --release --bin PViewer
```

### Install & Package on Windows

```powershell
# Build the Windows Setup installer (dist\PViewer-1.0.0-Setup.exe, requires Inno Setup 6)
powershell -NoProfile -ExecutionPolicy Bypass -File .\installer\Package-Release.ps1

# Or install directly via PowerShell (registers Start Menu shortcut & 42 file associations)
powershell -NoProfile -ExecutionPolicy Bypass -File .\installer\Install-PViewer.ps1

# Verify all 410 Windows registration checks
powershell -NoProfile -ExecutionPolicy Bypass -File .\installer\Test-PViewerRegistration.ps1
```

## Documentation

- [`docs/architecture.md`](docs/architecture.md) — Module layout, rendering, editing pipeline, and tests
- [`docs/format-support.md`](docs/format-support.md) — Supported formats and codec details
- [`docs/windows-integration.md`](docs/windows-integration.md) — Installer, registry keys, and VC++ runtime handling

## License

Copyright © 2026 [pamgarfield](https://github.com/pamgarfield).  
Licensed under the **GNU General Public License v3.0** (`GPL-3.0-only`). See [`LICENSE`](LICENSE) for details.  
Made with [Slint](https://slint.dev).
