use crate::{
    CacheStats, CancelToken, DecodeError, DecodeLimits, DecodeOptions, DecodeRequestId, FileStamp,
    ImageCache, ImageFormat,
    cancel::check_cancelled,
    decode::{detect_format, guarded_decode, read_input},
};
use std::{
    collections::VecDeque,
    fs,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread::{self, JoinHandle},
};
use viewrs_core::{ImageSize, RgbaBuffer};

pub fn decode_thumbnail_path(
    path: &Path,
    max_edge: u32,
    limits: &DecodeLimits,
    cancel: &CancelToken,
) -> Result<RgbaBuffer, DecodeError> {
    decode_thumbnail_path_with_options(path, max_edge, limits, DecodeOptions::default(), cancel)
}

pub fn decode_thumbnail_path_with_options(
    path: &Path,
    max_edge: u32,
    limits: &DecodeLimits,
    options: DecodeOptions,
    cancel: &CancelToken,
) -> Result<RgbaBuffer, DecodeError> {
    check_cancelled(cancel)?;
    if max_edge == 0 {
        return Err(DecodeError::InvalidDimensions);
    }
    let (bytes, hint) = read_input(path, limits, cancel)?;
    let format = detect_format(&bytes, hint, limits, cancel)?;
    if format == ImageFormat::Svg {
        return crate::svg::thumbnail(&bytes, max_edge, limits, cancel);
    }
    let source =
        guarded_decode(|| crate::media::first_frame(&bytes, format, limits, options, cancel))?;
    check_cancelled(cancel)?;
    let target = target_size(source.size(), max_edge);
    if target == source.size() {
        return Ok(source);
    }
    downsample(&source, target, cancel)
}

pub(crate) fn target_size(size: ImageSize, max_edge: u32) -> ImageSize {
    let long = u64::from(size.width.max(size.height));
    if long <= u64::from(max_edge) {
        return size;
    }
    let scale =
        |side: u32| ((u64::from(side) * u64::from(max_edge) + long / 2) / long).max(1) as u32;
    ImageSize {
        width: scale(size.width),
        height: scale(size.height),
    }
}

// Average in premultiplied space to keep transparent pixels from tinting the thumbnail.
fn downsample(
    source: &RgbaBuffer,
    target: ImageSize,
    cancel: &CancelToken,
) -> Result<RgbaBuffer, DecodeError> {
    let mut output =
        RgbaBuffer::new_filled(target, [0; 4]).map_err(|_| DecodeError::LimitExceeded)?;
    let pixels = source.as_bytes().as_chunks::<4>().0;
    let stride = source.width() as usize;
    let edge = |pos: usize, original: u32, scaled: u32| {
        (pos as u64 * u64::from(original) / u64::from(scaled)) as usize
    };
    for (y, row) in output
        .as_bytes_mut()
        .chunks_mut(target.width as usize * 4)
        .enumerate()
    {
        check_cancelled(cancel)?;
        let top = edge(y, source.height(), target.height);
        let bottom = edge(y + 1, source.height(), target.height);
        for (x, out) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let left = edge(x, source.width(), target.width);
            let right = edge(x + 1, source.width(), target.width);
            let mut rgb = [0u128; 3];
            let mut alpha = 0u128;
            for sy in top..bottom {
                check_cancelled(cancel)?;
                for pixel in &pixels[sy * stride + left..sy * stride + right] {
                    let a = u128::from(pixel[3]);
                    alpha += a;
                    for c in 0..3 {
                        rgb[c] += u128::from(pixel[c]) * a;
                    }
                }
            }
            let count = ((right - left) * (bottom - top)) as u128;
            out[3] = ((alpha + count / 2) / count) as u8;
            if out[3] > 0 {
                for c in 0..3 {
                    out[c] = ((rgb[c] + alpha / 2) / alpha) as u8;
                }
            }
        }
    }
    check_cancelled(cancel)?;
    Ok(output)
}

pub struct ThumbnailPoolConfig {
    pub limits: DecodeLimits,
    pub cache_max_bytes: usize,
}

impl Default for ThumbnailPoolConfig {
    fn default() -> Self {
        Self {
            limits: DecodeLimits::default(),
            cache_max_bytes: 64 * 1024 * 1024,
        }
    }
}

#[derive(Debug)]
pub struct ThumbnailEvent {
    pub request_id: DecodeRequestId,
    pub path: PathBuf,
    pub max_edge: u32,
    pub result: Result<Arc<RgbaBuffer>, DecodeError>,
    pub from_cache: bool,
}

#[derive(Debug, Eq, PartialEq)]
pub enum ThumbnailSubmitError {
    Full,
    ShutDown,
}

struct Job {
    options: DecodeOptions,
    id: DecodeRequestId,
    path: PathBuf,
    max_edge: u32,
    cancel: CancelToken,
}

const MAX_IN_FLIGHT: usize = 64;

struct State {
    options: DecodeOptions,
    last_id: u64,
    stopped: bool,
    pending: VecDeque<Job>,
    running: Option<CancelToken>,
    results: VecDeque<(CancelToken, ThumbnailEvent)>,
    cache: ImageCache,
}

impl State {
    fn pop_event(&mut self) -> Option<ThumbnailEvent> {
        let (token, mut event) = self.results.pop_front()?;
        if token.is_cancelled() {
            event.result = Err(DecodeError::Cancelled);
            event.from_cache = false;
        }
        Some(event)
    }
}

struct Shared {
    state: Mutex<State>,
    work: Condvar,
    available: Condvar,
    limits: DecodeLimits,
}

pub struct ThumbnailPool {
    shared: Arc<Shared>,
    worker_id: thread::ThreadId,
    worker: Mutex<Option<JoinHandle<()>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl ThumbnailPool {
    pub fn new(config: ThumbnailPoolConfig) -> Result<Self, DecodeError> {
        Self::new_with_on_event(config, None)
    }

    /// Called after each event is queued, outside the pool lock.
    pub fn new_with_on_event(
        config: ThumbnailPoolConfig,
        on_event: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Result<Self, DecodeError> {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                options: DecodeOptions::default(),
                last_id: 0,
                stopped: false,
                pending: VecDeque::new(),
                running: None,
                results: VecDeque::new(),
                cache: ImageCache::new(config.cache_max_bytes),
            }),
            work: Condvar::new(),
            available: Condvar::new(),
            limits: config.limits,
        });
        let tasks = shared.clone();
        let worker = thread::Builder::new()
            .name("viewrs-thumbnail".into())
            .spawn(move || tasks.run(on_event))
            .map_err(|source| DecodeError::Io { path: None, source })?;
        Ok(Self {
            shared,
            worker_id: worker.thread().id(),
            worker: Mutex::new(Some(worker)),
        })
    }

    /// At most 64 requests can be pending, running or awaiting collection in total.
    pub fn submit(
        &self,
        path: PathBuf,
        max_edge: u32,
        cancel: CancelToken,
    ) -> Result<DecodeRequestId, ThumbnailSubmitError> {
        let mut state = lock(&self.shared.state);
        if state.stopped {
            return Err(ThumbnailSubmitError::ShutDown);
        }
        if state.pending.len() + state.results.len() + usize::from(state.running.is_some())
            >= MAX_IN_FLIGHT
        {
            return Err(ThumbnailSubmitError::Full);
        }
        state.last_id += 1;
        let id = DecodeRequestId(state.last_id);
        let options = state.options;
        state.pending.push_back(Job {
            options,
            id,
            path,
            max_edge,
            cancel,
        });
        self.shared.work.notify_one();
        Ok(id)
    }

    pub fn try_recv(&self) -> Option<ThumbnailEvent> {
        lock(&self.shared.state).pop_event()
    }

    pub fn recv(&self) -> Option<ThumbnailEvent> {
        let mut state = lock(&self.shared.state);
        while state.results.is_empty()
            && (!state.stopped || state.running.is_some() || !state.pending.is_empty())
        {
            state = self
                .shared
                .available
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        state.pop_event()
    }

    /// 仅影响后续提交的任务。已提交的任务仍按原选项解码和缓存。
    pub fn set_decode_options(&self, options: DecodeOptions) {
        lock(&self.shared.state).options = options;
    }

    /// 仅供切图过渡。锁忙时立即返回 None，不检查磁盘上的文件是否已变化。
    pub fn peek_cached(&self, path: &Path, max_edge: u32) -> Option<Arc<RgbaBuffer>> {
        let key = thumbnail_key(path, max_edge);
        let state = self.shared.state.try_lock().ok()?;
        if state.stopped {
            return None;
        }
        state.cache.peek_thumbnail(&key, state.options)
    }

    pub fn cache_stats(&self) -> CacheStats {
        lock(&self.shared.state).cache.stats()
    }

    pub fn shutdown(&self) {
        {
            let mut state = lock(&self.shared.state);
            state.stopped = true;
            if let Some(token) = &state.running {
                token.cancel();
            }
            for job in &state.pending {
                job.cancel.cancel();
            }
        }
        self.shared.work.notify_all();
        self.shared.available.notify_all();
        if self.worker_id == thread::current().id() {
            return;
        }
        let mut worker = lock(&self.worker);
        if let Some(handle) = worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for ThumbnailPool {
    fn drop(&mut self) {
        self.shutdown();
    }
}

// The extra component is an in-memory cache key only, never a filesystem path.
fn thumbnail_key(path: &Path, max_edge: u32) -> PathBuf {
    path.join(max_edge.to_string())
}

fn stamp(path: &Path) -> Option<FileStamp> {
    FileStamp::from_metadata(&fs::metadata(path).ok()?)
}

impl Shared {
    fn next(&self) -> Option<Job> {
        let mut state = lock(&self.state);
        while state.pending.is_empty() && !state.stopped {
            state = self
                .work
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        let job = state.pending.pop_front()?;
        state.running = Some(job.cancel.clone());
        Some(job)
    }

    fn run(&self, on_event: Option<Arc<dyn Fn() + Send + Sync>>) {
        while let Some(job) = self.next() {
            let key = thumbnail_key(&job.path, job.max_edge);
            let mut from_cache = false;
            let mut verified = None;
            let result = check_cancelled(&job.cancel).and_then(|_| {
                let before = stamp(&job.path);
                if let Some(image) =
                    lock(&self.state)
                        .cache
                        .get_thumbnail(&key, before, job.options)
                {
                    from_cache = true;
                    return Ok(image);
                }
                let image = guarded_decode(|| {
                    decode_thumbnail_path_with_options(
                        &job.path,
                        job.max_edge,
                        &self.limits,
                        job.options,
                        &job.cancel,
                    )
                })?;
                check_cancelled(&job.cancel)?;
                verified = before.filter(|&value| Some(value) == stamp(&job.path));
                Ok(Arc::new(image))
            });
            let mut state = lock(&self.state);
            state.running = None;
            let result = check_cancelled(&job.cancel).and(result);
            if let Ok(image) = &result
                && verified.is_some()
            {
                state
                    .cache
                    .insert_thumbnail(key, verified, image.clone(), job.options);
            }
            let event = ThumbnailEvent {
                request_id: job.id,
                path: job.path,
                max_edge: job.max_edge,
                result,
                from_cache,
            };
            state.results.push_back((job.cancel, event));
            drop(state);
            self.available.notify_all();
            if let Some(callback) = &on_event {
                let _ = catch_unwind(AssertUnwindSafe(|| callback()));
            }
            thread::yield_now();
        }
    }
}

#[cfg(test)]
mod tests;
