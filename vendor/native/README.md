# Native HEIF / AVIF Decoder Libraries (`vendor/native`)

Prebuilt MSVC x64 Release DLLs for runtime HEIC/HEIF/AVIF decoding in PViewer (`src/image/codecs/heif.rs` via `libloading`). There is no compile-time or link-time dependency from `PViewer.exe` onto these libraries.

---

## 1. Build Provenance

| Setting | Value |
|---|---|
| vcpkg repository | `https://github.com/microsoft/vcpkg.git` |
| Pinned vcpkg commit | `a883d1219da1209e38c5bec577673ae309788a89` |
| Custom triplet | `x64-windows-release` (`triplets/x64-windows-release.cmake`: `x64`, dynamic CRT, dynamic library, release only) |
| Installed package spec | `libheif[core,libde265,dav1d]:x64-windows-release` |
| Build script | `vendor/native/build-native.ps1` |
| Smoke test | `vendor/native/smoke-test.ps1` |

### Why `[core,libde265,dav1d]` (Decoder-Only, No External Plugins)

- **`core` disables default features:** vcpkg's default features for `libheif` enable `hevc`, which pulls in `x265` (HEVC encoder, `GPL-2.0-or-later`). Specifying `core` excludes `x265` and produces a decoder-only build (`heif_have_encoder_for_format` returns `False` for both HEVC and AV1).
- **No `enable-plugin-loading`:** `libde265` and `dav1d` are compiled directly as built-in decoders inside `libheif.dll` (verified: no `plugins/` directory is produced). `PViewer.exe` does **not** need to configure `LIBHEIF_PLUGIN_PATH`.
- **DLL naming (`heif.dll` → `libheif.dll`):** On MSVC, `libheif`'s CMake build outputs `heif.dll`. `build-native.ps1` copies it to `vendor/native/x64/libheif.dll` so `libloading` finds `libheif.dll` directly (verified via `dumpbin /dependents` that neither `libde265.dll` nor `dav1d.dll` imports `heif.dll` by name).

---

## 2. Shipped Libraries & DLL Inventory

| Library / DLL | Version | Size (Bytes) | Size (KB) | Role | License | Direct PE Dependencies (`dumpbin /dependents`) |
|---|---|---:|---:|---|---|---|
| `libheif.dll` | `1.23.7` (`1.23.7#1`) | 1,483,264 | 1,448.5 | ISO-BMFF container & pixel conversion C API | `LGPL-3.0-or-later AND MIT` | `libde265.dll`, `dav1d.dll`, `KERNEL32.dll`, `MSVCP140.dll`, `VCRUNTIME140.dll`, `VCRUNTIME140_1.dll`, `api-ms-win-crt-*.dll` |
| `libde265.dll` | `1.1.3` | 377,344 | 368.5 | Built-in HEVC (H.265) decoder for `.heic` / `.heif` | `LGPL-3.0-only AND DOC` | `KERNEL32.dll`, `MSVCP140.dll`, `VCRUNTIME140.dll`, `VCRUNTIME140_1.dll`, `api-ms-win-crt-*.dll` |
| `dav1d.dll` | `1.5.5` (API `7.0.0`) | 1,853,952 | 1,810.5 | Built-in AV1 decoder for `.avif` | `BSD-2-Clause AND ISC` | `KERNEL32.dll`, `VCRUNTIME140.dll`, `api-ms-win-crt-*.dll` |

All three DLLs target the release MSVC CRT (`VCRUNTIME140.dll` / `MSVCP140.dll`, no debug `*d.dll` imports).

---

## 3. License Compliance (LGPL-3.0 / BSD-2-Clause / ISC)

- **License texts:** Collected automatically from vcpkg into `vendor/native/licenses/` and installed alongside the application in `<InstallDir>\licenses\`:
  - `vendor/native/licenses/libheif-LICENSE.txt` (`44,366` bytes)
  - `vendor/native/licenses/libde265-LICENSE.txt` (`50,018` bytes)
  - `vendor/native/licenses/dav1d-LICENSE.txt` (`63,866` bytes)
- **LGPL-3.0 obligations satisfied by PViewer:**
  1. **Dynamic loading / replacement:** `PViewer.exe` loads `libheif.dll` dynamically at runtime via `libloading` (`LoadLibraryW`), never statically linking `libheif` or `libde265`. Users can replace `libheif.dll`, `libde265.dll`, or `dav1d.dll` in `C:\Program Files\PViewer` with ABI-compatible custom builds.
  2. **License distribution:** Complete license notices (`licenses\*.txt`) are shipped alongside the binaries (`Install-PViewer.ps1` copies `vendor\native\licenses\*` to `C:\Program Files\PViewer\licenses\`).
  3. **Build reproducibility & source availability:** `build-native.ps1` and the pinned vcpkg commit (`a883d1219da1209e38c5bec577673ae309788a89`) reproduce the exact upstream sources (`strukturag/libheif` `v1.23.7`, `strukturag/libde265` `v1.1.3`, `videolan/dav1d` `1.5.5`).
  4. **No GPL-2.0 encoder dependency:** `x265` and `x264` are excluded via `[core,libde265,dav1d]`.

---

## 4. Rebuilding & Smoke Testing

Rebuild from scratch:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\vendor\native\build-native.ps1 -CleanBuild
```

Verify DLL loading, built-in decoder registration, and HEIC/AVIF decoding:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\vendor\native\smoke-test.ps1
```

### Latest Smoke-Test Output

```text
libheif version       : 1.23.7
HEVC decoder available: True
AV1 decoder available : True
HEVC encoder present  : False
AV1 encoder present   : False
Registered decoders   : dav1d (dav1d v7.0.0), libde265 (libde265 HEVC decoder, version 1.1.3)
Sample sample_heic.heic : PASS (451x461, stride=1808, 7080 bytes)
Sample sample_avif.avif : PASS (230x150, stride=928, 455 bytes)
SMOKE_TEST_EXIT=0
```
