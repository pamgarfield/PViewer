//! Decoded-image LRU cache, bounded by bytes.
//!
//! Keys include the file's size and modification time, so an image edited on disk is decoded
//! again, and the requested display size, so a preview never stands in for full resolution.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::SystemTime;

use super::decoder::DecodedImage;

/// Room for about ten viewport-sized previews; keeps the app well under the legacy RAM use.
pub const DEFAULT_CACHE_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
pub struct CacheKey {
    path: String,
    modified: Option<SystemTime>,
    len: u64,
    max_size: Option<(u32, u32)>,
}

impl CacheKey {
    /// Key for `path` as it is on disk now.
    pub fn for_file(path: &Path, max_size: Option<(u32, u32)>) -> io::Result<Self> {
        let meta = fs::metadata(path)?;
        let full = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        Ok(CacheKey { path: full.to_string_lossy().to_lowercase(), modified: meta.modified().ok(), len: meta.len(), max_size })
    }
}

#[derive(Debug)]
pub struct ImageCache {
    capacity: usize,
    used: usize,
    tick: u64,
    entries: HashMap<CacheKey, (Arc<DecodedImage>, u64)>,
}

impl ImageCache {
    pub fn new(capacity_bytes: usize) -> Self {
        ImageCache { capacity: capacity_bytes, used: 0, tick: 0, entries: HashMap::new() }
    }

    /// The cached image, marked as most recently used.
    pub fn get(&mut self, key: &CacheKey) -> Option<Arc<DecodedImage>> {
        self.tick += 1;
        let tick = self.tick;
        self.entries.get_mut(key).map(|(img, used)| {
            *used = tick;
            img.clone()
        })
    }

    pub fn contains(&self, key: &CacheKey) -> bool {
        self.entries.contains_key(key)
    }

    /// Stores `image`, evicting least recently used entries to stay within capacity. Images
    /// larger than the whole cache are not stored.
    pub fn insert(&mut self, key: CacheKey, image: Arc<DecodedImage>) {
        let size = image.byte_size();
        if size > self.capacity {
            return;
        }
        self.tick += 1;
        if let Some((old, _)) = self.entries.insert(key, (image, self.tick)) {
            self.used -= old.byte_size();
        }
        self.used += size;
        while self.used > self.capacity {
            let Some(oldest) = self.entries.iter().min_by_key(|(_, (_, t))| *t).map(|(k, _)| k.clone()) else { break };
            if let Some((img, _)) = self.entries.remove(&oldest) {
                self.used -= img.byte_size();
            }
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.used = 0;
    }

    pub fn used_bytes(&self) -> usize {
        self.used
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::decoder::Frame;
    use crate::image::registry::ImageFormat;
    use std::path::PathBuf;

    fn image(w: u32, h: u32) -> Arc<DecodedImage> {
        Arc::new(DecodedImage {
            path: PathBuf::from("x.png"),
            format: ImageFormat::Png,
            format_name: "PNG".into(),
            width: w,
            height: h,
            bit_depth: 32,
            dpi: (96.0, 96.0),
            file_size: 1,
            frames: vec![Frame { image: Arc::new(::image::RgbaImage::new(w, h)), delay_ms: 0 }],
            is_animated: false,
            is_preview: false,
        })
    }

    fn key(name: &str) -> CacheKey {
        CacheKey { path: name.into(), modified: None, len: 0, max_size: None }
    }

    #[test]
    fn lru_evicts_by_bytes() {
        let mut cache = ImageCache::new(3 * 400); // three 10×10 RGBA images
        for name in ["a", "b", "c", "d"] {
            cache.insert(key(name), image(10, 10));
        }
        assert_eq!(cache.len(), 3);
        assert_eq!(cache.used_bytes(), 1200);
        assert!(!cache.contains(&key("a")), "oldest evicted");
    }

    #[test]
    fn get_refreshes_recency() {
        let mut cache = ImageCache::new(2 * 400);
        cache.insert(key("a"), image(10, 10));
        cache.insert(key("b"), image(10, 10));
        assert!(cache.get(&key("a")).is_some());
        cache.insert(key("c"), image(10, 10));
        assert!(cache.contains(&key("a")));
        assert!(!cache.contains(&key("b")));
    }

    #[test]
    fn oversized_entry_not_cached() {
        let mut cache = ImageCache::new(100);
        cache.insert(key("big"), image(10, 10));
        assert!(cache.is_empty());
        assert_eq!(cache.used_bytes(), 0);
    }

    #[test]
    fn replacing_a_key_keeps_accounting_right() {
        let mut cache = ImageCache::new(10_000);
        cache.insert(key("a"), image(10, 10));
        cache.insert(key("a"), image(20, 10));
        assert_eq!(cache.used_bytes(), 800);
        cache.clear();
        assert_eq!(cache.used_bytes(), 0);
    }

    #[test]
    fn key_changes_when_file_modified() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.png");
        fs::write(&p, b"one").unwrap();
        let k1 = CacheKey::for_file(&p, None).unwrap();
        fs::write(&p, b"three").unwrap();
        let k2 = CacheKey::for_file(&p, None).unwrap();
        assert_ne!(k1, k2);
        assert_ne!(CacheKey::for_file(&p, Some((10, 10))).unwrap(), k2, "display size is part of the key");
        let upper = dir.path().join("A.PNG");
        assert_eq!(CacheKey::for_file(&upper, None).unwrap(), k2, "paths compare case-insensitively");
    }
}
