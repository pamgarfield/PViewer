//! Background decoding: worker threads, generations, prefetch and full-resolution upgrades.
//!
//! Every user navigation bumps the generation. A `Show` request cancels queued and running
//! work of older generations, except a job already decoding the very same image (a prefetch
//! of the next file is adopted instead of being thrown away). Results of stale generations are
//! never delivered. Prefetches only fill the cache.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::image::cache::{CacheKey, ImageCache};
use crate::image::decoder::{CancelToken, DecodeError, DecodeOptions, DecodedImage, decode_file};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadKind {
    /// The image the user asked for.
    Show,
    /// A neighbour decoded ahead of time.
    Prefetch,
    /// The shown image again at full resolution (zoomed in past the preview).
    FullResolution,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadRequest {
    pub path: PathBuf,
    pub generation: u64,
    pub kind: LoadKind,
    /// Display box in physical pixels; `None` = full resolution.
    pub max_size: Option<(u32, u32)>,
}

#[derive(Debug)]
pub struct LoadResult {
    pub request: LoadRequest,
    pub outcome: Result<Arc<DecodedImage>, DecodeError>,
    /// Time from when a worker picked the job up to the result.
    pub elapsed: Duration,
    pub from_cache: bool,
}

struct Job {
    path: PathBuf,
    max_size: Option<(u32, u32)>,
    cancel: CancelToken,
    /// Generation that asked for it (or adopted it).
    generation: AtomicU64,
    /// `Some(kind)` when the result must be delivered.
    deliver: Mutex<Option<LoadKind>>,
}

impl Job {
    fn same_target(&self, path: &PathBuf, max_size: Option<(u32, u32)>) -> bool {
        self.max_size == max_size && self.path == *path && !self.cancel.is_cancelled()
    }
}

#[derive(Default)]
struct Queues {
    high: VecDeque<Arc<Job>>,
    low: VecDeque<Arc<Job>>,
    running: Vec<Arc<Job>>,
}

impl Queues {
    fn all(&self) -> impl Iterator<Item = &Arc<Job>> {
        self.high.iter().chain(self.low.iter()).chain(self.running.iter())
    }
}

struct Shared {
    queues: Mutex<Queues>,
    wake: Condvar,
    cache: Mutex<ImageCache>,
    generation: AtomicU64,
    shutdown: AtomicBool,
    on_result: Box<dyn Fn(LoadResult) + Send + Sync>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub struct Loader {
    shared: Arc<Shared>,
}

impl Loader {
    /// Starts `threads` workers. `on_result` runs on a worker thread.
    pub fn new(threads: usize, cache_bytes: usize, on_result: impl Fn(LoadResult) + Send + Sync + 'static) -> Self {
        let shared = Arc::new(Shared {
            queues: Mutex::new(Queues::default()),
            wake: Condvar::new(),
            cache: Mutex::new(ImageCache::new(cache_bytes)),
            generation: AtomicU64::new(0),
            shutdown: AtomicBool::new(false),
            on_result: Box::new(on_result),
        });
        for i in 0..threads.max(1) {
            let shared = shared.clone();
            let _ = std::thread::Builder::new().name(format!("pviewer-decode-{i}")).spawn(move || worker(shared));
        }
        Loader { shared }
    }

    pub fn current_generation(&self) -> u64 {
        self.shared.generation.load(Ordering::SeqCst)
    }

    /// Queues a request; see the module docs for cancellation and adoption rules.
    pub fn request(&self, req: LoadRequest) {
        let mut q = lock(&self.shared.queues);
        match req.kind {
            LoadKind::Show | LoadKind::FullResolution => {
                if req.kind == LoadKind::Show {
                    self.shared.generation.fetch_max(req.generation, Ordering::SeqCst);
                }
                let adopted = q.all().find(|j| j.same_target(&req.path, req.max_size)).cloned();
                for job in q.all() {
                    let is_adopted = adopted.as_ref().is_some_and(|a| Arc::ptr_eq(a, job));
                    if !is_adopted && job.generation.load(Ordering::SeqCst) < req.generation {
                        job.cancel.cancel();
                    }
                }
                q.high.retain(|j| !j.cancel.is_cancelled());
                q.low.retain(|j| !j.cancel.is_cancelled());
                match adopted {
                    Some(job) => {
                        job.generation.store(req.generation, Ordering::SeqCst);
                        *lock(&job.deliver) = Some(req.kind);
                        if let Some(pos) = q.low.iter().position(|j| Arc::ptr_eq(j, &job)) {
                            q.low.remove(pos);
                            q.high.push_front(job);
                        }
                    }
                    None => q.high.push_back(Arc::new(Job {
                        path: req.path,
                        max_size: req.max_size,
                        cancel: CancelToken::new(),
                        generation: AtomicU64::new(req.generation),
                        deliver: Mutex::new(Some(req.kind)),
                    })),
                }
            }
            LoadKind::Prefetch => {
                if q.all().any(|j| j.same_target(&req.path, req.max_size)) || self.is_cached(&req.path, req.max_size) {
                    return;
                }
                q.low.push_back(Arc::new(Job {
                    path: req.path,
                    max_size: req.max_size,
                    cancel: CancelToken::new(),
                    generation: AtomicU64::new(req.generation),
                    deliver: Mutex::new(None),
                }));
            }
        }
        drop(q);
        self.shared.wake.notify_all();
    }

    /// `true` when this file at this size is in the cache.
    pub fn is_cached(&self, path: &std::path::Path, max_size: Option<(u32, u32)>) -> bool {
        CacheKey::for_file(path, max_size).is_ok_and(|k| lock(&self.shared.cache).contains(&k))
    }

    /// Cached image, if any (used when re-showing without a decode).
    pub fn cached(&self, path: &std::path::Path, max_size: Option<(u32, u32)>) -> Option<Arc<DecodedImage>> {
        let key = CacheKey::for_file(path, max_size).ok()?;
        lock(&self.shared.cache).get(&key)
    }

    pub fn clear_cache(&self) {
        lock(&self.shared.cache).clear();
    }

    pub fn cache_used_bytes(&self) -> usize {
        lock(&self.shared.cache).used_bytes()
    }

    /// Cancels everything queued or running (e.g. before the window closes).
    pub fn cancel_all(&self) {
        let mut q = lock(&self.shared.queues);
        for job in q.all() {
            job.cancel.cancel();
        }
        q.high.clear();
        q.low.clear();
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        self.cancel_all();
        self.shared.shutdown.store(true, Ordering::SeqCst);
        self.shared.wake.notify_all();
    }
}

fn worker(shared: Arc<Shared>) {
    loop {
        let job = {
            let mut q = lock(&shared.queues);
            loop {
                if shared.shutdown.load(Ordering::SeqCst) {
                    return;
                }
                if let Some(job) = q.high.pop_front().or_else(|| q.low.pop_front()) {
                    q.running.push(job.clone());
                    break job;
                }
                q = shared.wake.wait(q).unwrap_or_else(|p| p.into_inner());
            }
        };
        let done = run_job(&shared, &job);
        let (kind, generation) = finish(&shared, &job);
        let (Some(done), Some(kind)) = (done, kind) else { continue };
        let stale = generation < shared.generation.load(Ordering::SeqCst);
        if job.cancel.is_cancelled() || stale || matches!(done.outcome, Err(DecodeError::Cancelled)) {
            continue;
        }
        (shared.on_result)(LoadResult {
            request: LoadRequest { path: job.path.clone(), generation, kind, max_size: job.max_size },
            outcome: done.outcome,
            elapsed: done.elapsed,
            from_cache: done.from_cache,
        });
    }
}

struct JobOutput {
    outcome: Result<Arc<DecodedImage>, DecodeError>,
    elapsed: Duration,
    from_cache: bool,
}

/// Full-resolution decodes larger than this are not pinned in the persistent LRU cache;
/// the cache is dedicated to viewport-sized previews for instant folder stepping.
const MAX_CACHEABLE_FULL_RES_BYTES: usize = 8 * 1024 * 1024;

/// Decodes the image (or takes it from the cache) and caches it. `None` when the job was
/// cancelled before it started.
fn run_job(shared: &Shared, job: &Job) -> Option<JobOutput> {
    if job.cancel.is_cancelled() {
        return None;
    }
    let start = Instant::now();
    let key = CacheKey::for_file(&job.path, job.max_size).ok();
    let cached = key.as_ref().and_then(|k| lock(&shared.cache).get(k));
    let from_cache = cached.is_some();
    let outcome = match cached {
        Some(img) => Ok(img),
        None => {
            let opts = DecodeOptions { max_size: job.max_size, cancel: job.cancel.clone(), ..Default::default() };
            decode_file(&job.path, &opts).map(Arc::new)
        }
    };
    if let (Ok(img), Some(k), false) = (&outcome, key, from_cache)
        && (job.max_size.is_some() || img.byte_size() <= MAX_CACHEABLE_FULL_RES_BYTES)
    {
        lock(&shared.cache).insert(k, img.clone());
    }
    Some(JobOutput { outcome, elapsed: start.elapsed(), from_cache })
}

/// Takes a finished job out of `running` and reads what to deliver (and for which
/// generation). [`Loader::request`] adopts running jobs under the same queue lock, so a request
/// either adopts the job before this point, and the job delivers it, or no longer finds the
/// job and queues its own, which the cache then serves.
fn finish(shared: &Shared, job: &Arc<Job>) -> (Option<LoadKind>, u64) {
    let mut q = lock(&shared.queues);
    q.running.retain(|j| !Arc::ptr_eq(j, job));
    (*lock(&job.deliver), job.generation.load(Ordering::SeqCst))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::sync::mpsc;

    fn png(dir: &Path, name: &str, w: u32, h: u32) -> PathBuf {
        let p = dir.join(name);
        ::image::RgbaImage::from_fn(w, h, |x, y| ::image::Rgba([(x % 251) as u8, (y % 241) as u8, 7, 255])).save(&p).unwrap();
        p
    }

    fn loader(threads: usize) -> (Loader, mpsc::Receiver<LoadResult>) {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        (Loader::new(threads, 64 << 20, move |r| lock(&tx).send(r).unwrap()), rx)
    }

    fn show(path: &Path, generation: u64) -> LoadRequest {
        LoadRequest { path: path.to_path_buf(), generation, kind: LoadKind::Show, max_size: Some((200, 200)) }
    }

    #[test]
    fn show_delivers_preview() {
        let dir = tempfile::tempdir().unwrap();
        let a = png(dir.path(), "a.png", 400, 300);
        let (loader, rx) = loader(2);
        loader.request(show(&a, 1));
        let r = rx.recv_timeout(Duration::from_secs(20)).unwrap();
        assert_eq!(r.request.generation, 1);
        assert_eq!(r.request.kind, LoadKind::Show);
        let img = r.outcome.unwrap();
        assert_eq!(img.frames[0].image.dimensions(), (200, 150));
        assert!(!r.from_cache);
    }

    #[test]
    fn stale_generation_results_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let busy = png(dir.path(), "busy.png", 3000, 3000);
        let a = png(dir.path(), "a.png", 50, 50);
        let b = png(dir.path(), "b.png", 60, 60);
        let (loader, rx) = loader(1);
        // Keep the single worker busy so both shows are still queued.
        loader.request(LoadRequest { path: busy, generation: 0, kind: LoadKind::Prefetch, max_size: None });
        loader.request(show(&a, 1));
        loader.request(show(&b, 2));
        let r = rx.recv_timeout(Duration::from_secs(30)).unwrap();
        assert_eq!(r.request.generation, 2);
        assert!(r.request.path.ends_with("b.png"));
        assert!(rx.recv_timeout(Duration::from_millis(500)).is_err(), "generation 1 must not be delivered");
    }

    #[test]
    fn prefetch_hit_is_served_from_cache() {
        let dir = tempfile::tempdir().unwrap();
        let a = png(dir.path(), "a.png", 400, 300);
        let (loader, rx) = loader(1);
        loader.request(LoadRequest { path: a.clone(), generation: 1, kind: LoadKind::Prefetch, max_size: Some((200, 200)) });
        let deadline = Instant::now() + Duration::from_secs(20);
        while !loader.is_cached(&a, Some((200, 200))) {
            assert!(Instant::now() < deadline, "prefetch never finished");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(rx.try_recv().is_err(), "prefetch results are not delivered");
        loader.request(show(&a, 2));
        let r = rx.recv_timeout(Duration::from_secs(20)).unwrap();
        assert!(r.from_cache);
        assert_eq!(r.request.generation, 2);
    }

    #[test]
    fn show_adopts_running_prefetch_of_same_image() {
        let dir = tempfile::tempdir().unwrap();
        let big = png(dir.path(), "big.png", 2500, 2500);
        let (loader, rx) = loader(1);
        loader.request(LoadRequest { path: big.clone(), generation: 1, kind: LoadKind::Prefetch, max_size: Some((200, 200)) });
        std::thread::sleep(Duration::from_millis(30));
        loader.request(show(&big, 2));
        let r = rx.recv_timeout(Duration::from_secs(30)).unwrap();
        assert_eq!(r.request.generation, 2);
        assert!(r.outcome.is_ok());
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err(), "decoded and delivered once");
    }

    /// A prefetch job a worker is running (the worker itself is not involved).
    fn running_prefetch(loader: &Loader, path: &Path) -> Arc<Job> {
        let job = Arc::new(Job {
            path: path.to_path_buf(),
            max_size: Some((200, 200)),
            cancel: CancelToken::new(),
            generation: AtomicU64::new(1),
            deliver: Mutex::new(None),
        });
        lock(&loader.shared.queues).running.push(job.clone());
        job
    }

    #[test]
    fn a_show_adopted_before_the_job_finishes_is_delivered_by_it() {
        let dir = tempfile::tempdir().unwrap();
        let a = png(dir.path(), "a.png", 40, 30);
        let (loader, _rx) = loader(1);
        let job = running_prefetch(&loader, &a);
        loader.request(show(&a, 2));
        assert_eq!(finish(&loader.shared, &job), (Some(LoadKind::Show), 2));
    }

    #[test]
    fn a_show_after_the_job_finished_is_not_attached_to_it() {
        // The worker has taken the prefetch's delivery (none); a show adopting the job now
        // would never be delivered, so it must get a job of its own.
        let dir = tempfile::tempdir().unwrap();
        let a = png(dir.path(), "a.png", 40, 30);
        let (loader, rx) = loader(1);
        let job = running_prefetch(&loader, &a);
        assert_eq!(finish(&loader.shared, &job), (None, 1));
        loader.request(show(&a, 2));
        let r = rx.recv_timeout(Duration::from_secs(20)).expect("the show was never delivered");
        assert_eq!(r.request.generation, 2);
    }

    #[test]
    fn errors_are_delivered_for_show() {
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("bad.jpg");
        std::fs::write(&bad, b"not an image").unwrap();
        let (loader, rx) = loader(1);
        loader.request(show(&bad, 1));
        let r = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(r.outcome.is_err());
    }
}
