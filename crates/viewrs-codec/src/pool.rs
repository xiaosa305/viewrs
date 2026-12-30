use std::{
    collections::{HashMap, VecDeque},
    fs,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread::{self, JoinHandle},
};

use crate::{
    CacheStats, CancelToken, DecodeError, DecodeLimits, DecodeOptions, DecodeRequestId,
    DecodedImage, DecodedMedia, FileStamp, ImageCache, cancel::check_cancelled,
    decode_media_path_with_options, decode_path_with_options,
};

pub struct DecodePoolConfig {
    pub worker_count: usize,
    pub cache_max_bytes: usize,
    pub limits: DecodeLimits,
    /// 事件入队后调用。回调应快速返回，可用 Weak 引用解码池。
    pub on_event: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl Default for DecodePoolConfig {
    fn default() -> Self {
        Self {
            worker_count: thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(2)
                .clamp(2, 4),
            cache_max_bytes: 256 * 1024 * 1024,
            limits: DecodeLimits::default(),
            on_event: None,
        }
    }
}

#[derive(Debug)]
pub enum DecodeEvent {
    Ready {
        request_id: DecodeRequestId,
        path: PathBuf,
        image: Arc<DecodedImage>,
        from_cache: bool,
    },
    Failed {
        request_id: DecodeRequestId,
        path: PathBuf,
        error: DecodeError,
    },
    Cancelled {
        request_id: DecodeRequestId,
        path: PathBuf,
    },
}

impl DecodeEvent {
    pub fn request_id(&self) -> DecodeRequestId {
        match self {
            Self::Ready { request_id, .. }
            | Self::Failed { request_id, .. }
            | Self::Cancelled { request_id, .. } => *request_id,
        }
    }
}

#[derive(Debug)]
pub enum MediaDecodeEvent {
    Ready {
        request_id: DecodeRequestId,
        path: PathBuf,
        media: Arc<DecodedMedia>,
        from_cache: bool,
    },
    Failed {
        request_id: DecodeRequestId,
        path: PathBuf,
        error: DecodeError,
    },
    Cancelled {
        request_id: DecodeRequestId,
        path: PathBuf,
    },
}

impl MediaDecodeEvent {
    pub fn request_id(&self) -> DecodeRequestId {
        match self {
            Self::Ready { request_id, .. }
            | Self::Failed { request_id, .. }
            | Self::Cancelled { request_id, .. } => *request_id,
        }
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Image,
    Media,
}

struct Job {
    options: DecodeOptions,
    kind: Kind,
    request_id: DecodeRequestId,
    path: PathBuf,
    cancel: CancelToken,
}

struct State {
    options: DecodeOptions,
    last_id: u64,
    active: Option<(DecodeRequestId, CancelToken)>,
    pending: VecDeque<Job>,
    running: HashMap<DecodeRequestId, CancelToken>,
    cache: ImageCache,
    stopped: bool,
}

struct Shared {
    config: DecodePoolConfig,
    state: Mutex<State>,
    work: Condvar,
    // 同时访问两把锁时总是先锁 state。关闭后仍允许投递新提交的失败事件。
    results: Mutex<(VecDeque<DecodeEvent>, bool)>,
    available: Condvar,
    media_results: Mutex<(VecDeque<MediaDecodeEvent>, bool)>,
    media_available: Condvar,
    #[cfg(test)]
    after_decode: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

pub struct DecodePool {
    shared: Arc<Shared>,
    worker_ids: Vec<thread::ThreadId>,
    workers: Mutex<Vec<JoinHandle<()>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl DecodePool {
    pub fn new(config: DecodePoolConfig) -> Result<Self, DecodeError> {
        let state = State {
            options: DecodeOptions::default(),
            last_id: 0,
            active: None,
            pending: VecDeque::new(),
            running: HashMap::new(),
            cache: ImageCache::new(config.cache_max_bytes),
            stopped: false,
        };
        let mut pool = Self {
            shared: Arc::new(Shared {
                config,
                state: Mutex::new(state),
                work: Condvar::new(),
                results: Mutex::new((VecDeque::new(), false)),
                available: Condvar::new(),
                media_results: Mutex::new((VecDeque::new(), false)),
                media_available: Condvar::new(),
                #[cfg(test)]
                after_decode: Mutex::new(None),
            }),
            worker_ids: Vec::new(),
            workers: Mutex::new(Vec::new()),
        };
        for _ in 0..pool.shared.config.worker_count.max(1) {
            let shared = pool.shared.clone();
            let handle = thread::Builder::new()
                .spawn(move || shared.run())
                .map_err(|source| DecodeError::Io { path: None, source })?;
            pool.worker_ids.push(handle.thread().id());
            pool.workers
                .get_mut()
                .unwrap_or_else(PoisonError::into_inner)
                .push(handle);
        }
        Ok(pool)
    }

    pub fn request_current(&self, path: PathBuf) -> DecodeRequestId {
        self.enqueue(Kind::Image, path, CancelToken::new(), true)
    }

    pub fn submit(&self, path: PathBuf, cancel: CancelToken) -> DecodeRequestId {
        self.enqueue(Kind::Image, path, cancel, false)
    }

    /// Shares the current request slot with request_current, cancelling either kind.
    pub fn request_current_media(&self, path: PathBuf) -> DecodeRequestId {
        self.enqueue(Kind::Media, path, CancelToken::new(), true)
    }

    pub fn submit_media(&self, path: PathBuf, cancel: CancelToken) -> DecodeRequestId {
        self.enqueue(Kind::Media, path, cancel, false)
    }

    fn enqueue(
        &self,
        kind: Kind,
        path: PathBuf,
        cancel: CancelToken,
        current: bool,
    ) -> DecodeRequestId {
        let shared = &self.shared;
        let mut state = lock(&shared.state);
        state.last_id += 1;
        let request_id = DecodeRequestId(state.last_id);
        let mut notify = false;
        if current {
            if let Some((_, old)) = state.active.replace((request_id, cancel.clone())) {
                old.cancel();
            }
            state.pending.retain(|job| {
                if job.cancel.is_cancelled() {
                    shared.post_error(
                        job.kind,
                        job.request_id,
                        job.path.clone(),
                        DecodeError::Cancelled,
                    );
                    notify = true;
                    false
                } else {
                    true
                }
            });
        }
        if state.stopped {
            shared.post_error(kind, request_id, path, DecodeError::PoolShutDown);
            notify = true;
        } else {
            let job = Job {
                options: state.options,
                kind,
                request_id,
                path,
                cancel,
            };
            if current {
                state.pending.push_front(job);
            } else {
                state.pending.push_back(job);
            }
            shared.work.notify_one();
        }
        drop(state);
        if notify {
            shared.wake();
        }
        request_id
    }

    pub fn cancel_current(&self) {
        if let Some((_, token)) = lock(&self.shared.state).active.take() {
            token.cancel();
        }
    }

    pub fn active_request_id(&self) -> Option<DecodeRequestId> {
        lock(&self.shared.state).active.as_ref().map(|(id, _)| *id)
    }

    pub fn try_recv(&self) -> Option<DecodeEvent> {
        lock(&self.shared.results).0.pop_front()
    }

    pub fn recv(&self) -> Option<DecodeEvent> {
        receive(&self.shared.results, &self.shared.available)
    }

    pub fn try_recv_media(&self) -> Option<MediaDecodeEvent> {
        lock(&self.shared.media_results).0.pop_front()
    }

    pub fn recv_media(&self) -> Option<MediaDecodeEvent> {
        receive(&self.shared.media_results, &self.shared.media_available)
    }

    /// 非当前事件（包括通用请求的事件）会被丢弃。
    pub fn try_recv_current(&self) -> Option<DecodeEvent> {
        let state = lock(&self.shared.state);
        let mut results = lock(&self.shared.results);
        while let Some(event) = results.0.pop_front() {
            if state
                .active
                .as_ref()
                .is_some_and(|(id, _)| *id == event.request_id())
            {
                return Some(event);
            }
        }
        None
    }

    /// 仅影响后续提交的任务。已提交的任务仍按原选项解码和缓存。
    pub fn set_decode_options(&self, options: DecodeOptions) {
        lock(&self.shared.state).options = options;
    }

    /// 只读内存提示，锁忙时视为未命中。实际请求仍由工作线程核对文件戳。
    pub fn has_cached_media(&self, path: &Path) -> bool {
        self.shared
            .state
            .try_lock()
            .is_ok_and(|state| !state.stopped && state.cache.has_media(path, state.options))
    }

    pub fn cache_stats(&self) -> CacheStats {
        lock(&self.shared.state).cache.stats()
    }
    pub fn clear_cache(&self) {
        lock(&self.shared.state).cache.clear();
    }
    pub fn set_cache_max_bytes(&self, bytes: usize) {
        lock(&self.shared.state).cache.set_max_bytes(bytes);
    }

    /// 工作线程上的回调只发出停止信号，外部调用会等到所有线程退出。
    pub fn shutdown(&self) {
        self.stop();
        if !self.worker_ids.contains(&thread::current().id()) {
            self.join_workers();
        }
    }

    fn stop(&self) {
        let shared = &self.shared;
        let mut state = lock(&shared.state);
        state.stopped = true;
        for token in state.running.values() {
            token.cancel();
        }
        let notify = !state.pending.is_empty();
        for job in state.pending.drain(..) {
            job.cancel.cancel();
            shared.post_error(job.kind, job.request_id, job.path, DecodeError::Cancelled);
        }
        shared.close_if_finished(&state);
        drop(state);
        shared.work.notify_all();
        if notify {
            shared.wake();
        }
    }

    fn join_workers(&self) {
        // 仅用句柄锁串行等待，确保并发关闭的调用方都能看到完整的回收结果。
        let mut handles = lock(&self.workers);
        for handle in handles.drain(..) {
            if handle.thread().id() != thread::current().id() {
                let _ = handle.join();
            }
        }
    }
}

impl Drop for DecodePool {
    fn drop(&mut self) {
        self.shutdown();
        // 最后一个引用可能由回调释放，此时只等待其余线程。
        if self.worker_ids.contains(&thread::current().id()) {
            self.join_workers();
        }
    }
}

fn receive<T>(queue: &Mutex<(VecDeque<T>, bool)>, available: &Condvar) -> Option<T> {
    let mut results = lock(queue);
    while results.0.is_empty() && !results.1 {
        results = available
            .wait(results)
            .unwrap_or_else(PoisonError::into_inner);
    }
    results.0.pop_front()
}

enum Output {
    Image(Arc<DecodedImage>),
    Media(Arc<DecodedMedia>),
}

struct Outcome {
    output: Output,
    from_cache: bool,
    stamp: Option<FileStamp>,
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    FileStamp::from_metadata(&fs::metadata(path).ok()?)
}

impl Shared {
    fn post(&self, event: DecodeEvent) {
        lock(&self.results).0.push_back(event);
        self.available.notify_one();
    }

    fn post_media(&self, event: MediaDecodeEvent) {
        lock(&self.media_results).0.push_back(event);
        self.media_available.notify_one();
    }

    fn post_error(
        &self,
        kind: Kind,
        request_id: DecodeRequestId,
        path: PathBuf,
        error: DecodeError,
    ) {
        match (kind, error) {
            (Kind::Image, DecodeError::Cancelled) => {
                self.post(DecodeEvent::Cancelled { request_id, path })
            }
            (Kind::Media, DecodeError::Cancelled) => {
                self.post_media(MediaDecodeEvent::Cancelled { request_id, path })
            }
            (Kind::Image, error) => self.post(DecodeEvent::Failed {
                request_id,
                path,
                error,
            }),
            (Kind::Media, error) => self.post_media(MediaDecodeEvent::Failed {
                request_id,
                path,
                error,
            }),
        }
    }

    fn close_if_finished(&self, state: &State) {
        if state.stopped && state.running.is_empty() {
            lock(&self.results).1 = true;
            self.available.notify_all();
            lock(&self.media_results).1 = true;
            self.media_available.notify_all();
        }
    }

    fn wake(&self) {
        if let Some(callback) = &self.config.on_event {
            // 外部回调异常不能中断工作线程或 Drop。
            let _ = catch_unwind(AssertUnwindSafe(|| callback()));
        }
    }

    fn take_job(&self) -> Option<Job> {
        let mut state = lock(&self.state);
        while state.pending.is_empty() && !state.stopped {
            state = self
                .work
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        let job = state.pending.pop_front()?;
        state.running.insert(job.request_id, job.cancel.clone());
        Some(job)
    }

    fn run(&self) {
        while let Some(job) = self.take_job() {
            let result = self.decode(&job);
            let Job {
                options,
                kind,
                request_id,
                path,
                cancel,
            } = job;
            // 将最后一次取消检查、缓存提交和结果投递与切图、关闭串行化。
            let mut state = lock(&self.state);
            state.running.remove(&request_id);
            match check_cancelled(&cancel).and(result) {
                Err(error) => self.post_error(kind, request_id, path, error),
                Ok(Outcome {
                    output,
                    from_cache,
                    stamp,
                }) => match output {
                    Output::Image(image) => {
                        if !from_cache && stamp.is_some() {
                            state.cache.insert_with_options(
                                path.clone(),
                                stamp,
                                image.clone(),
                                options,
                            );
                        }
                        self.post(DecodeEvent::Ready {
                            request_id,
                            path,
                            image,
                            from_cache,
                        });
                    }
                    Output::Media(media) => {
                        if !from_cache && stamp.is_some() {
                            state.cache.insert_media_with_options(
                                path.clone(),
                                stamp,
                                media.clone(),
                                options,
                            );
                        }
                        self.post_media(MediaDecodeEvent::Ready {
                            request_id,
                            path,
                            media,
                            from_cache,
                        });
                    }
                },
            }
            self.close_if_finished(&state);
            drop(state);
            self.wake();
        }
    }

    fn decode(&self, job: &Job) -> Result<Outcome, DecodeError> {
        check_cancelled(&job.cancel)?;
        let stamp = file_stamp(&job.path);
        check_cancelled(&job.cancel)?;
        let cached = {
            let cache = &mut lock(&self.state).cache;
            match job.kind {
                Kind::Image => cache
                    .get_with_options(&job.path, stamp, job.options)
                    .map(Output::Image),
                Kind::Media => cache
                    .get_media_with_options(&job.path, stamp, job.options)
                    .map(Output::Media),
            }
        };
        if let Some(output) = cached {
            return Ok(Outcome {
                output,
                from_cache: true,
                stamp,
            });
        }
        let limits = &self.config.limits;
        let output = crate::decode::guarded_decode(|| match job.kind {
            Kind::Image => decode_path_with_options(&job.path, limits, job.options, &job.cancel)
                .map(|image| Output::Image(Arc::new(image))),
            Kind::Media => {
                decode_media_path_with_options(&job.path, limits, job.options, &job.cancel)
                    .map(|media| Output::Media(Arc::new(media)))
            }
        })?;
        #[cfg(test)]
        {
            let hook = lock(&self.after_decode).clone();
            if let Some(hook) = hook {
                hook();
            }
        }
        check_cancelled(&job.cancel)?;
        let stamp = stamp.filter(|before| Some(*before) == file_stamp(&job.path));
        Ok(Outcome {
            output,
            from_cache: false,
            stamp,
        })
    }
}

#[cfg(test)]
mod tests;
