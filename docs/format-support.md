# PViewer Image Format Support Matrix

Every format is routed by **magic-byte sniffing** (`src/image/registry.rs::detect`) before decoding; the file extension only refines generic TIFF-based RAW containers and acts as a fallback for headerless formats (`.tga`) or long XML preambles (`.svg`).

> **Status column:** outcome of the format compatibility test suite (`cargo test --release --test format_compatibility`), which decodes every corpus file and records the results in `tests/format_compatibility/results.md`: **57 PASS, 0 FAIL, 0 SKIP** — every one of the 42 extensions has at least one passing sample.

---

## 42-Extension Format Compatibility Matrix

Canonical list matching `EXTENSIONS` in `src/image/registry.rs`.

| # | Extension | Category | Magic Signature (Hex / ASCII) | Legacy Decode Path | Rust Decoder | Sample File(s) | Status |
|---:|---|---|---|---|---|---|---|
| 1 | `.jpg` | JPEG | `FF D8 FF` (SOI + marker) | WIC fast path (single-frame); Magick.NET fallback / full-res | `image` 0.25 (`jpeg` / `zune-jpeg`) + `kamadak-exif` | `sample_01.jpg`, `exif_orientation_6.jpg`, `exif_camera.jpg`, `progressive.jpg`, `corrupt/zero_bytes.jpg`, `corrupt/truncated.jpg`, `corrupt/png_named.jpg` | PASS |
| 2 | `.jpeg` | JPEG | `FF D8 FF` | WIC fast path (single-frame); Magick.NET fallback / full-res | `image` 0.25 (`jpeg` / `zune-jpeg`) + `kamadak-exif` | `sample_jpeg.jpeg` | PASS |
| 3 | `.jpe` | JPEG | `FF D8 FF` | WIC fast path (single-frame); Magick.NET fallback / full-res | `image` 0.25 (`jpeg` / `zune-jpeg`) + `kamadak-exif` | `sample_jpe.jpe` | PASS |
| 4 | `.jfif` | JPEG | `FF D8 FF E0 .. 4A 46 49 46 00` (`JFIF\0`) | WIC fast path (single-frame); Magick.NET fallback / full-res | `image` 0.25 (`jpeg` / `zune-jpeg`) + `kamadak-exif` | `sample_jfif.jfif` | PASS |
| 5 | `.png` | Umum | `89 50 4E 47 0D 0A 1A 0A` (`\x89PNG\r\n\x1a\n`) | WIC fast path (single-frame); Magick.NET fallback / full-res | `image` 0.25 (`png`) | `sample_02.png`, `png16.png`, `alpha.png`, `large/huge_20000x15000.png`, `corrupt/garbage.png`, `corrupt/bomb_header.png` | PASS |
| 6 | `.gif` | Umum | `47 49 46 38 39 61` / `47 49 46 38 37 61` (`GIF89a` / `GIF87a`) | Magick.NET directly (excluded from `WicFastExtensions` to preserve coalesced animation) | `image` 0.25 (`gif`, coalesced; delay `max(20, cs*10)`) | `sample_06_anim.gif`, `gif_delays.gif` | PASS |
| 7 | `.bmp` | Umum | `42 4D` (`BM`) + valid DIB header size | WIC fast path (single-frame); Magick.NET fallback / full-res | `image` 0.25 (`bmp`) | `sample_04.bmp`, `corrupt/text_named.bmp` | PASS |
| 8 | `.dib` | Umum | `42 4D` (`BM`) + valid DIB header size | WIC fast path (single-frame); Magick.NET fallback / full-res | `image` 0.25 (`bmp`) | `sample_dib.dib` | PASS |
| 9 | `.rle` | Umum | `42 4D` (`BM`), `biBitCount=8`, `biCompression=1` (`BI_RLE8`) | Magick.NET directly (not in `WicFastExtensions`) | `image` 0.25 (`bmp`, RLE8 support) | `sample_rle.rle` | PASS |
| 10 | `.tif` | TIFF / WebP / Ikon | `49 49 2A 00` (`II*\0`) or `4D 4D 00 2A` (`MM\0*`) | WIC fast path for 1-page; Magick.NET for multi-page | `tiff` 0.11.3 / `image` 0.25 (`tiff`, multi-page) | `sample_07_multipage.tif` | PASS |
| 11 | `.tiff` | TIFF / WebP / Ikon | `49 49 2A 00` (`II*\0`) or `4D 4D 00 2A` (`MM\0*`) | WIC fast path for 1-page; Magick.NET for multi-page | `tiff` 0.11.3 / `image` 0.25 (`tiff`) | `sample_tiff.tiff` | PASS |
| 12 | `.webp` | TIFF / WebP / Ikon | `52 49 46 46 ?? ?? ?? ?? 57 45 42 50` (`RIFF....WEBP`) | In `WicFastExtensions`, fell back to Magick.NET on this laptop (no WIC WebP codec; ~3.3 s in logs) | `image` 0.25 (`webp`) | `sample_03.webp` | PASS |
| 13 | `.ico` | TIFF / WebP / Ikon | `00 00 01 00` (`idType=1`, count >= 1) | WIC fast path (1-frame); Magick.NET for multi-frame | `image` 0.25 (`ico`) | `sample_05.ico` | PASS |
| 14 | `.cur` | TIFF / WebP / Ikon | `00 00 02 00` (`idType=2`, count >= 1) | Magick.NET directly (not in `WicFastExtensions`) | Custom CUR header rewrite (`idType=2->1`) + `image` 0.25 (`ico`) | `sample_cur.cur` | PASS |
| 15 | `.heic` | Modern | ISO-BMFF `ftyp` (`heic`, `heix`, `hevc`, `hevx`, `mif1`+`heic`) | In `WicFastExtensions`, fell back to Magick.NET on this laptop (no HEVC/HEIF WIC codec; ~6.6 s in logs) | `libloading` 0.9.1 -> runtime `libheif.dll` (else `NativeLibraryMissing`) | `sample_heic.heic` | PASS |
| 16 | `.heif` | Modern | ISO-BMFF `ftyp` (`mif1`, `msf1`, `heic`, `heix`) | In `WicFastExtensions`, fell back to Magick.NET on this laptop (no HEVC/HEIF WIC codec) | `libloading` 0.9.1 -> runtime `libheif.dll` (else `NativeLibraryMissing`) | `sample_heif.heif` | PASS |
| 17 | `.avif` | Modern | ISO-BMFF `ftyp` (`avif`, `avis`, `mif1`+`avif`) | In `WicFastExtensions`, fell back to Magick.NET on this laptop (no AV1 WIC codec) | `libloading` 0.9.1 -> runtime `libheif.dll` (else `NativeLibraryMissing`) | `sample_avif.avif` | PASS |
| 18 | `.jxl` | Modern | `FF 0A` or `00 00 00 0C 4A 58 4C 20 0D 0A 87 0A` (`JXL \r\n\x87\n`) | In `WicFastExtensions`, fell back to Magick.NET on this laptop (no JXL WIC codec) | `jxl-oxide` 0.12.6 | `sample_jxl.jxl` | PASS |
| 19 | `.psd` | Desain / lainnya | `38 42 50 53` (`8BPS`) | Magick.NET directly | Custom PSD composite decoder (8/16-bit RGB/Gray/CMYK, Raw/RLE) | `sample_psd.psd`, `sample_psd16.psd` | PASS |
| 20 | `.tga` | Desain / lainnya | Extension fallback + header validation (no fixed magic; footer `TRUEVISION-XFILE.\0` optional) | Magick.NET directly | `image` 0.25 (`tga`) | `sample_08.tga` | PASS |
| 21 | `.pcx` | Desain / lainnya | `0A ?? 01` (`manufacturer=0x0A`, `encoding=1`) | Magick.NET directly | Custom PCX decoder (`src/image/codecs/extra.rs`) | `sample_pcx.pcx` | PASS |
| 22 | `.dds` | Desain / lainnya | `44 44 53 20 7C 00 00 00` (`DDS \x7c\0\0\0`) | Magick.NET directly | `image` 0.25 (`dds`, DXT1/DXT3/DXT5) | `sample_dds.dds`, `sample_dds_dxt5.dds` | PASS |
| 23 | `.svg` | Desain / lainnya | `<svg` or `<?xml ... <svg` (UTF-8 text) | Magick.NET directly (144 DPI, transparent bg) | `resvg` 0.51.0 (144 DPI = 1.5× intrinsic, external refs disabled) | `sample_svg.svg` | PASS |
| 24 | `.cr2` | RAW kamera | `49 49 2A 00 ?? ?? ?? ?? 43 52` (`II*\0....CR`) | Magick.NET directly (LibRaw delegate) | `rawler` 0.8.0 (largest JPEG preview first, else full develop) | `raw/sample_cr2.cr2` | PASS |
| 25 | `.cr3` | RAW kamera | ISO-BMFF `ftyp` (`crx `) | Magick.NET directly (LibRaw delegate) | `rawler` 0.8.0 (largest JPEG preview first, else full develop) | `raw/sample_cr3.cr3` | PASS |
| 26 | `.nef` | RAW kamera | `49 49 2A 00` / `4D 4D 00 2A` (TIFF + `.nef`) | Magick.NET directly (LibRaw delegate) | `rawler` 0.8.0 (largest JPEG preview first, else full develop) | `raw/sample_nef.nef` | PASS |
| 27 | `.nrw` | RAW kamera | `49 49 2A 00` / `4D 4D 00 2A` (TIFF + `.nrw`) | Magick.NET directly (LibRaw delegate) | `rawler` 0.8.0 (largest JPEG preview first, else full develop) | `raw/sample_nrw.nrw` | PASS |
| 28 | `.arw` | RAW kamera | `49 49 2A 00` / `4D 4D 00 2A` (TIFF + `.arw`) | Magick.NET directly (LibRaw delegate) | `rawler` 0.8.0 (largest JPEG preview first, else full develop) | `raw/sample_arw.arw` | PASS |
| 29 | `.dng` | RAW kamera | `49 49 2A 00` / `4D 4D 00 2A` (TIFF + `.dng`) | Magick.NET directly (LibRaw delegate) | `rawler` 0.8.0 (largest JPEG preview first, else full develop) | `raw/sample_dng.dng` | PASS |
| 30 | `.orf` | RAW kamera | `49 49 52 4F` / `49 49 52 53` / `4D 4D 4F 52` (`IIRO`/`IIRS`/`MMOR`) | Magick.NET directly (LibRaw delegate) | `rawler` 0.8.0 (largest JPEG preview first, else full develop) | `raw/sample_orf.orf` | PASS |
| 31 | `.rw2` | RAW kamera | `49 49 55 00` (`IIU\0`) | Magick.NET directly (LibRaw delegate) | `rawler` 0.8.0 (largest JPEG preview first, else full develop) | `raw/sample_rw2.rw2` | PASS |
| 32 | `.pef` | RAW kamera | `4D 4D 00 2A` / `49 49 2A 00` (TIFF + `.pef`) | Magick.NET directly (LibRaw delegate) | `rawler` 0.8.0 (largest JPEG preview first, else full develop) | `raw/sample_pef.pef` | PASS |
| 33 | `.raf` | RAW kamera | `46 55 4A 49 46 49 4C 4D 43 43 44 2D 52 41 57` (`FUJIFILMCCD-RAW`) | Magick.NET directly (LibRaw delegate) | `rawler` 0.8.0 (largest JPEG preview first, else full develop) | `raw/sample_raf.raf` | PASS |
| 34 | `.raw` | RAW kamera | `49 49 55 00` (`IIU\0`, Panasonic) or TIFF (`II*\0`/`MM\0*`) + `.raw` | Magick.NET directly (LibRaw delegate) | `rawler` 0.8.0 (largest JPEG preview first, else full develop) | `raw/sample_raw.raw` | PASS |
| 35 | `.jp2` | JPEG 2000 / Netpbm / HDR | `00 00 00 0C 6A 50 20 20 0D 0A 87 0A` (`\0\0\0\x0cjP  \r\n\x87\n`) | Magick.NET directly | `hayro-jpeg2000` 0.6.0 | `sample_jp2.jp2` | PASS |
| 36 | `.j2k` | JPEG 2000 / Netpbm / HDR | `FF 4F FF 51` (SOC + SIZ markers) | Magick.NET directly | `hayro-jpeg2000` 0.6.0 | `sample_j2k.j2k` | PASS |
| 37 | `.pbm` | JPEG 2000 / Netpbm / HDR | `50 31` (`P1`, ASCII) / `50 34` (`P4`, binary) | Magick.NET directly | `image` 0.25 (`pnm`) | `sample_pbm.pbm` | PASS |
| 38 | `.pgm` | JPEG 2000 / Netpbm / HDR | `50 32` (`P2`, ASCII) / `50 35` (`P5`, binary) | Magick.NET directly | `image` 0.25 (`pnm`) | `sample_pgm.pgm` | PASS |
| 39 | `.ppm` | JPEG 2000 / Netpbm / HDR | `50 33` (`P3`, ASCII) / `50 36` (`P6`, binary) | Magick.NET directly | `image` 0.25 (`pnm`) | `sample_ppm.ppm` | PASS |
| 40 | `.qoi` | JPEG 2000 / Netpbm / HDR | `71 6F 69 66` (`qoif`) | Magick.NET directly | `image` 0.25 (`qoi`) | `sample_qoi.qoi` | PASS |
| 41 | `.exr` | JPEG 2000 / Netpbm / HDR | `76 2F 31 01` | Magick.NET directly | `image` 0.25 (`exr`) + sRGB clamp tone-mapping | `sample_exr.exr` | PASS |
| 42 | `.hdr` | JPEG 2000 / Netpbm / HDR | `23 3F 52 41 44 49 41 4E 43 45` (`#?RADIANCE`) / `23 3F 52 47 42 45` (`#?RGBE`) | Magick.NET directly | `image` 0.25 (`hdr`) + sRGB clamp tone-mapping | `sample_hdr.hdr` | PASS |

---

## Known differences from the legacy app

| Case | Legacy (.NET / Magick.NET) | Rust | Why |
|---|---|---|---|
| `corrupt/truncated.jpg` | error state | the decoded part is shown | `zune-jpeg` returns the rows it could decode |
| RAW sizes (CR2, CR3, NEF, NRW, ARW, DNG, ORF, RW2, PEF, RAW) | LibRaw full sensor size, e.g. CR2 3522 × 2348 | camera default crop, e.g. CR2 3504 × 2336 | `rawler` applies the crop area stored by the camera |
| `raw/sample_raf.raf` (Fujifilm SuperCCD) | LibRaw developed 2012 × 1521 | the JPEG embedded in the RAF, 1280 × 960 | `rawler` 0.8 panics while reading this sensor layout; the RAW codec catches the panic (`logging::catch_panic`, logged as a warning, no crash log) and falls back to the embedded JPEG |
| HEIC / HEIF / AVIF | Magick.NET (bundled) | `libheif.dll` + `libde265.dll` + `dav1d.dll` next to `PViewer.exe`, loaded at run time | without the DLLs the viewer starts normally and these files show the usual error state ("libheif is not available") |
| CUR | Magick.NET | the ICO decoder after rewriting the header type (every entry becomes a page) | no separate CUR decoder exists |

---

## Cross-Check Report (Source vs. Uninstaller vs. Live Windows Registry)

Verified read-only on **2026-12-11** against:
- Legacy source: `C:\Users\pam\Documents\ORGANIZED\Projects\PViewer\src\PViewer.Core\SupportedFormats.cs`
- Legacy installer / uninstaller scripts: `C:\Users\pam\Documents\ORGANIZED\Projects\PViewer\installer\Install-PViewer.ps1` and `Uninstall-PViewer.ps1`
- Installed uninstaller: `C:\Program Files\PViewer\Uninstall-PViewer.ps1`
- Live Windows registry under `HKLM\SOFTWARE\Classes` and `HKLM\SOFTWARE\PViewer`

### Summary of Extension Set Checks

| Source / Location | Count | Diff vs. `SupportedFormats.cs` | Notes |
|---|---:|---|---|
| `SupportedFormats.cs` (`Extensions`) | 42 | Baseline | Exact 42-extension order `.jpg` .. `.hdr` |
| `LEGACY\installer\Uninstall-PViewer.ps1` | 42 | **0 mismatches** | Identical 42 extensions in identical order |
| `C:\Program Files\PViewer\Uninstall-PViewer.ps1` | 42 | **0 mismatches** | Byte-identical (equal SHA-256) to legacy repo `Uninstall-PViewer.ps1` |
| `LEGACY\installer\Install-PViewer.ps1` | 42 | **0 mismatches** | Identical 42 extensions in identical order |
| `HKLM\SOFTWARE\Classes\PViewer.*` ProgIDs | 42 | **0 mismatches** | All 42 `PViewer.<ext>` keys exist; every `DefaultIcon` is `C:\Program Files\PViewer\PViewer.ico,0` and every `shell\open\command` is `"C:\Program Files\PViewer\PViewer.exe" "%1"` |
| `HKLM\SOFTWARE\PViewer\Capabilities\FileAssociations` | 42 | **0 mismatches** | Every `.<ext>` maps to `PViewer.<ext>` |
| `HKLM\SOFTWARE\Classes\Applications\PViewer.exe\SupportedTypes` | 42 | **0 mismatches** | All 42 `.<ext>` values present |
| `HKLM\SOFTWARE\Classes\.<ext>\OpenWithProgids` | 42 | **0 mismatches** | `PViewer.<ext>` value present under all 42 extension keys |

### Behavioral & Configuration Notes Discovered During Audit

1. **WIC fast-path vs. Magick.NET fallback on this laptop:**
   - `MainWindow.xaml.cs` defines `WicFastExtensions` with 15 extensions: `.jpg`, `.jpeg`, `.jpe`, `.jfif`, `.png`, `.bmp`, `.dib`, `.ico`, `.tif`, `.tiff`, `.webp`, `.heic`, `.heif`, `.avif`, `.jxl`.
   - Querying `HKLM\SOFTWARE\Classes\CLSID\{7ED96837-96F0-4812-B211-F13C24117ED3}\Instance` (and `WOW6432Node`) on this machine shows Windows built-in codecs plus `Microsoft Raw Image Decoder` and `Microsoft Camera Raw Decoder` — **no WebP, HEIF/HEIC, AVIF, or JPEG XL WIC codecs are installed**.
   - Legacy logs in `%LOCALAPPDATA%\PViewer\logs\` (`pviewer-20261206_001.log`, `pviewer-20261211.log`) confirm `.webp` and `.heic` hit `WIC preview unavailable, falling back to Magick` (~3,285 ms for `.webp`, ~6,602 ms for `.heic`).
   - `.rle` and `.cur` are omitted from `WicFastExtensions` (always Magick.NET), and `.gif` is intentionally omitted from `WicFastExtensions` so multi-frame animations run through the coalesced Magick frame pipeline.
2. **File-open dialog sub-filters (`SupportedFormats.GetFileDialogFilter()`):**
   - The `"All Supported Images"` filter includes all 42 extensions, whereas the legacy convenience sub-filters list subsets (e.g., JPEG omits `.jpe`/`.jfif`, BMP omits `.dib`/`.rle`, HEIC/AVIF/JXL omits `.heif`, Camera RAW omits `.nrw`/`.orf`/`.rw2`/`.pef`/`.raf`/`.raw`, and design/J2K/Netpbm/HDR/ICO/CUR have no separate sub-filter). Keep the exact filter definition in Rust for legacy parity.
