//! Batch conversion and renaming (mirrors legacy `BatchOperationService`).

use std::path::{Path, PathBuf};

use rayon::prelude::*;

use crate::image::decoder;
use crate::image::processor::{self, ResampleFilterMode};

#[derive(Debug, Clone)]
pub struct BatchJobOptions {
    pub input_files: Vec<PathBuf>,
    pub output_directory: PathBuf,
    /// Pattern tokens: `$N` (original stem), `$W` (width), `$H` (height), `###` (zero-padded counter).
    pub name_pattern: String,
    pub start_index: i32,
    pub step: i32,
    /// Target extension (e.g. `".png"`, `"jpg"`), or `None` to keep each file's extension.
    pub target_extension: Option<String>,
    pub jpeg_quality: u8,
    pub resize_to: Option<(u32, u32)>,
    pub keep_aspect_ratio: bool,
}

impl Default for BatchJobOptions {
    fn default() -> Self {
        Self {
            input_files: Vec::new(),
            output_directory: PathBuf::new(),
            name_pattern: "$N".into(),
            start_index: 1,
            step: 1,
            target_extension: None,
            jpeg_quality: 85,
            resize_to: None,
            keep_aspect_ratio: true,
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct BatchJobResult {
    pub succeeded_count: usize,
    pub failed_count: usize,
    pub output_files: Vec<PathBuf>,
    pub errors: Vec<String>,
}

pub fn execute_batch(options: &BatchJobOptions) -> BatchJobResult {
    let mut result = BatchJobResult::default();
    if let Err(e) = std::fs::create_dir_all(&options.output_directory) {
        result.failed_count = options.input_files.len();
        result.errors.push(format!("Cannot create output directory: {e}"));
        return result;
    }

    let outcomes: Vec<Result<PathBuf, String>> = options
        .input_files
        .par_iter()
        .enumerate()
        .map(|(idx, src_path)| {
            let counter = options.start_index.saturating_add((idx as i32).saturating_mul(options.step));
            process_one(src_path, options, counter)
        })
        .collect();

    for outcome in outcomes {
        match outcome {
            Ok(out_path) => {
                result.succeeded_count += 1;
                result.output_files.push(out_path);
            }
            Err(msg) => {
                result.failed_count += 1;
                result.errors.push(msg);
            }
        }
    }
    result
}

fn process_one(src_path: &Path, options: &BatchJobOptions, counter: i32) -> Result<PathBuf, String> {
    if !src_path.exists() {
        return Err(format!("File not found: {}", src_path.display()));
    }
    let opts = decoder::DecodeOptions { max_frames: 1, ..Default::default() };
    let decoded = decoder::decode_file(src_path, &opts).map_err(|e| format!("{}: {e}", file_name(src_path)))?;
    let mut rgba = (*decoded
        .frames
        .into_iter()
        .next()
        .ok_or_else(|| format!("{}: empty image", file_name(src_path)))?
        .image)
        .clone();

    if let Some((rw, rh)) = options.resize_to {
        rgba = processor::resize_rgba(&rgba, rw, rh, options.keep_aspect_ratio, ResampleFilterMode::Lanczos);
    }

    let orig_name = src_path.file_stem().and_then(|s| s.to_str()).unwrap_or("image");
    let ext = match options.target_extension.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(e) => {
            let trimmed = e.trim_start_matches('.');
            format!(".{}", trimmed.to_ascii_lowercase())
        }
        None => src_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{}", e.to_ascii_lowercase()))
            .unwrap_or_else(|| ".png".into()),
    };

    let base_name = format_batch_name(&options.name_pattern, orig_name, counter, rgba.width(), rgba.height());
    let out_path = options.output_directory.join(format!("{base_name}{ext}"));
    processor::encode_rgba_to_file(&rgba, &out_path, options.jpeg_quality)
        .map_err(|e| format!("{}: {e}", file_name(src_path)))?;
    Ok(out_path)
}

fn file_name(p: &Path) -> String {
    p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string()
}

pub fn format_batch_name(pattern: &str, original_name: &str, number: i32, width: u32, height: u32) -> String {
    let pat = if pattern.trim().is_empty() { "$N" } else { pattern };
    let mut formatted = replace_ci(pat, "$N", original_name);
    formatted = replace_ci(&formatted, "$W", &width.to_string());
    formatted = replace_ci(&formatted, "$H", &height.to_string());

    if let Some(hash_start) = formatted.find('#') {
        let hash_end = formatted[hash_start..]
            .find(|c| c != '#')
            .map(|i| hash_start + i)
            .unwrap_or(formatted.len());
        let digits = hash_end - hash_start;
        let num_str = format!("{number:0digits$}");
        formatted.replace_range(hash_start..hash_end, &num_str);
    }
    formatted
}

fn replace_ci(input: &str, needle: &str, replacement: &str) -> String {
    let lower_in = input.to_ascii_lowercase();
    let lower_needle = needle.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut pos = 0;
    while let Some(idx) = lower_in[pos..].find(&lower_needle) {
        out.push_str(&input[pos..pos + idx]);
        out.push_str(replacement);
        pos += idx + needle.len();
    }
    out.push_str(&input[pos..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_tokens_and_counter() {
        assert_eq!(format_batch_name("$N_###_$Wx$H", "photo", 7, 1920, 1080), "photo_007_1920x1080");
        assert_eq!(format_batch_name("", "pic", 1, 100, 100), "pic");
        assert_eq!(format_batch_name("$n-##", "IMG", 12, 10, 10), "IMG-12");
    }

    #[test]
    fn batch_converts_and_resizes() {
        let dir = tempfile::tempdir().unwrap();
        let src = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/format_compatibility/samples/sample_01.jpg");
        let opts = BatchJobOptions {
            input_files: vec![src],
            output_directory: dir.path().to_path_buf(),
            name_pattern: "out_###_$Wx$H".into(),
            start_index: 1,
            step: 1,
            target_extension: Some(".png".into()),
            jpeg_quality: 90,
            resize_to: Some((160, 120)),
            keep_aspect_ratio: true,
        };
        let res = execute_batch(&opts);
        assert_eq!(res.succeeded_count, 1);
        assert_eq!(res.failed_count, 0);
        assert!(res.output_files[0].ends_with("out_001_160x120.png"));
        let img = ::image::open(&res.output_files[0]).unwrap();
        assert_eq!((img.width(), img.height()), (160, 120));
    }
}
