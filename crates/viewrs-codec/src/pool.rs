use std::{
    collections::{HashMap, VecDeque},
    fs,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread::{self, JoinHandle},
};

use crate::{
    CacheStats, CancelToken, DecodeError, DecodeLimits, DecodeRequestId, DecodedImage, FileStamp,
    ImageCache, cancel::check_cancelled, decode_path,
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

struct Job {
    request_id: DecodeRequestId,
    path: PathBuf,
    cancel: CancelToken,
}

struct State {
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
        self.enqueue(path, CancelToken::new(), true)
    }

    pub fn submit(&self, path: PathBuf, cancel: CancelToken) -> DecodeRequestId {
        self.enqueue(path, cancel, false)
    }

    fn enqueue(&self, path: PathBuf, cancel: CancelToken, current: bool) -> DecodeRequestId {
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
                    shared.post(DecodeEvent::Cancelled {
                        request_id: job.request_id,
                        path: job.path.clone(),
                    });
                    notify = true;
                    false
                } else {
                    true
                }
            });
        }
        if state.stopped {
            shared.post(DecodeEvent::Failed {
                request_id,
                path,
                error: DecodeError::PoolShutDown,
            });
            notify = true;
        } else {
            state.pending.push_back(Job {
                request_id,
                path,
                cancel,
            });
            shared.work.notify_one();
        }
        drop(state);
        if notify {
            shared.wake();
        }
        request_id
    }

    pub fn active_request_id(&self) -> Option<DecodeRequestId> {
        lock(&self.shared.state).active.as_ref().map(|(id, _)| *id)
    }

    pub fn try_recv(&self) -> Option<DecodeEvent> {
        lock(&self.shared.results).0.pop_front()
    }

    pub fn recv(&self) -> Option<DecodeEvent> {
        let mut results = lock(&self.shared.results);
        while results.0.is_empty() && !results.1 {
            results = self
                .shared
                .available
                .wait(results)
                .unwrap_or_else(PoisonError::into_inner);
        }
        results.0.pop_front()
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
            shared.post(DecodeEvent::Cancelled {
                request_id: job.request_id,
                path: job.path,
            });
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

struct Outcome {
    image: Arc<DecodedImage>,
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

    fn close_if_finished(&self, state: &State) {
        if state.stopped && state.running.is_empty() {
            lock(&self.results).1 = true;
            self.available.notify_all();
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
                request_id,
                path,
                cancel,
            } = job;
            // 将最后一次取消检查、缓存提交和结果投递与切图、关闭串行化。
            let mut state = lock(&self.state);
            state.running.remove(&request_id);
            let event = match check_cancelled(&cancel).and(result) {
                Err(DecodeError::Cancelled) => DecodeEvent::Cancelled { request_id, path },
                Err(error) => DecodeEvent::Failed {
                    request_id,
                    path,
                    error,
                },
                Ok(Outcome {
                    image,
                    from_cache,
                    stamp,
                }) => {
                    if !from_cache && stamp.is_some() {
                        state.cache.insert(path.clone(), stamp, image.clone());
                    }
                    DecodeEvent::Ready {
                        request_id,
                        path,
                        image,
                        from_cache,
                    }
                }
            };
            self.post(event);
            self.close_if_finished(&state);
            drop(state);
            self.wake();
        }
    }

    fn decode(&self, job: &Job) -> Result<Outcome, DecodeError> {
        check_cancelled(&job.cancel)?;
        let stamp = file_stamp(&job.path);
        check_cancelled(&job.cancel)?;
        if let Some(image) = lock(&self.state).cache.get(&job.path, stamp) {
            return Ok(Outcome {
                image,
                from_cache: true,
                stamp,
            });
        }
        let image = Arc::new(decode_path(&job.path, &self.config.limits, &job.cancel)?);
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
            image,
            from_cache: false,
            stamp,
        })
    }
}

#[cfg(test)]
mod tests;
