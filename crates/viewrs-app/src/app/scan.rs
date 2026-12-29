use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    thread,
};

use viewrs_codec::CancelToken;
use viewrs_core::{
    DirectoryIndex, is_heic_extension, is_raw_extension, is_supported_image_extension,
};

use crate::i18n::Key;

pub struct Request {
    pub open_gen: u64,
    pub paths: Vec<PathBuf>,
    pub cancel: CancelToken,
}

pub enum OpenEvent {
    TargetFile(PathBuf),
    Directory(DirectoryIndex),
    Neighbors(Result<DirectoryIndex, Key>),
    Failed(Key, Vec<PathBuf>),
}

pub struct Scanner {
    requests: mpsc::Sender<Option<Request>>,
    pub events: mpsc::Receiver<(u64, OpenEvent)>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Scanner {
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> io::Result<Self> {
        let (requests, jobs) = mpsc::channel::<Option<Request>>();
        let (results, events) = mpsc::channel();
        let worker = thread::Builder::new().spawn(move || {
            while let Ok(Some(job)) = jobs.recv() {
                scan(&job, |event| {
                    if !job.cancel.is_cancelled() && results.send((job.open_gen, event)).is_ok() {
                        wake();
                    }
                });
            }
        })?;
        Ok(Self {
            requests,
            events,
            worker: Some(worker),
        })
    }

    pub fn start(&self, request: Request) -> Result<(), Key> {
        self.requests
            .send(Some(request))
            .map_err(|_| Key::ReadError)
    }

    pub fn shutdown(&mut self) {
        let _ = self.requests.send(None);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

pub fn io_message(error: io::Error) -> Key {
    if error.kind() == io::ErrorKind::NotFound {
        Key::Missing
    } else {
        Key::ReadError
    }
}

fn scan(job: &Request, mut send: impl FnMut(OpenEvent)) {
    let mut failure = None;
    for path in &job.paths {
        if job.cancel.is_cancelled() {
            return;
        }
        let Ok(absolute) = std::path::absolute(path) else {
            failure.get_or_insert(Key::ReadError);
            continue;
        };
        let path = &absolute;
        let error = match fs::metadata(path) {
            Ok(meta) if meta.is_file() => {
                send(OpenEvent::TargetFile(path.clone()));
                let parent = path.parent().unwrap_or(Path::new(""));
                send(OpenEvent::Neighbors(index(parent, Some(path), &job.cancel)));
                return;
            }
            Ok(meta) if meta.is_dir() => match index(path, None, &job.cancel) {
                Ok(directory) => {
                    send(OpenEvent::Directory(directory));
                    return;
                }
                Err(error) => error,
            },
            Ok(_) => Key::Unsupported,
            Err(error) => io_message(error),
        };
        failure.get_or_insert(error);
    }
    send(OpenEvent::Failed(
        failure.unwrap_or(Key::Missing),
        job.paths.clone(),
    ));
}

pub(super) fn supported(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            is_supported_image_extension(ext)
                || cfg!(feature = "raw") && is_raw_extension(ext)
                || cfg!(feature = "heic") && is_heic_extension(ext)
        })
}

pub(super) fn index(
    parent: &Path,
    current: Option<&Path>,
    cancel: &CancelToken,
) -> Result<DirectoryIndex, Key> {
    let root = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    let mut paths = Vec::new();
    if cancel.is_cancelled() {
        return Err(Key::ReadError);
    }
    for entry in fs::read_dir(root).map_err(io_message)? {
        if cancel.is_cancelled() {
            return Err(Key::ReadError);
        }
        let entry = entry.map_err(io_message)?;
        // 用原始父路径拼接，保证裸文件名不会因枚举时的 "./" 前缀丢失游标。
        let path = parent.join(entry.file_name());
        if !supported(&path) {
            continue;
        }
        let kind = entry.file_type().map_err(io_message)?;
        if kind.is_file() || (kind.is_symlink() && path.is_file()) {
            paths.push(path);
        }
    }
    let directory = DirectoryIndex::from_unfiltered_paths(paths, current);
    if current.is_none() && directory.is_empty() {
        Err(Key::NoImages)
    } else {
        Ok(directory)
    }
}
