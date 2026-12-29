use std::{
    fs::{self, File},
    io::{self, Read, Seek},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    thread::{self, JoinHandle},
    time::{Duration, SystemTime},
};

use viewrs_core::{CancelToken, DirectoryIndex, path_key, valid_name};

use super::{Key, egui, scan};
use crate::platform::{Platform, System};

#[cfg(test)]
use super::worker::System as Shell;
#[cfg(not(test))]
use crate::platform::System as Shell;

#[derive(Debug)]
pub(super) enum Request {
    Trash(PathBuf),
    Rename(PathBuf, String),
    Move(PathBuf),
    Copy(PathBuf),
    ConfirmMove(CrossVolume),
}

#[derive(Debug)]
pub(super) enum Job {
    Preflight(Request),
    Prepare(Request, Option<Stamp>),
    Execute(Request, Option<VerifiedSource>),
}

#[derive(Debug)]
pub(super) struct VerifiedSource {
    path: PathBuf,
    stamp: Stamp,
    input: File,
}

#[derive(Debug)]
pub(super) enum Outcome {
    Checked(Request, Stamp),
    Prepared(Request, VerifiedSource),
    Trashed(PathBuf),
    Moved(PathBuf, PathBuf, Option<Result<DirectoryIndex, Key>>),
    Copied(PathBuf),
    Partial(PathBuf),
    NeedConfirmation(CrossVolume),
    Cancelled,
}

#[derive(Debug)]
pub(super) struct CrossVolume {
    pub source: PathBuf,
    pub target: PathBuf,
    input: File,
    stamp: Stamp,
}

#[derive(Default)]
pub(super) struct Worker {
    running: Option<JoinHandle<Result<Outcome, Key>>>,
}

impl Worker {
    pub fn busy(&self) -> bool {
        self.running.is_some()
    }

    pub fn start(
        &mut self,
        ctx: &egui::Context,
        job: Job,
        open_paths: Vec<PathBuf>,
    ) -> Result<(), Key> {
        if self.busy() {
            return Err(Key::Busy);
        }
        let wake = ctx.clone();
        self.running = Some(
            thread::Builder::new()
                .name("viewrs-file".into())
                .spawn(move || {
                    let result = run(job, &open_paths);
                    wake.request_repaint();
                    result
                })
                .map_err(|_| Key::FileFailed)?,
        );
        Ok(())
    }

    pub fn poll(&mut self, ctx: &egui::Context) -> Option<Result<Outcome, Key>> {
        if !self.running.as_ref()?.is_finished() {
            ctx.request_repaint_after(Duration::from_millis(40));
            return None;
        }
        Some(self.running.take()?.join().unwrap_or(Err(Key::FileFailed)))
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if let Some(task) = self.running.take() {
            let _ = task.join();
        }
    }
}

pub(super) fn rename_target(source: &Path, stem: &str) -> Result<PathBuf, Key> {
    if stem.trim().is_empty() || !valid_name(stem) {
        return Err(Key::InvalidName);
    }
    let name = match source.extension() {
        Some(extension) => format!("{stem}.{}", extension.to_str().ok_or(Key::InvalidName)?),
        None if Path::new(stem).extension().is_none() => stem.to_owned(),
        None => return Err(Key::InvalidName),
    };
    if !valid_name(&name) {
        return Err(Key::InvalidName);
    }
    Ok(source.with_file_name(name))
}

fn file_error(error: io::Error) -> Key {
    if error.kind() == io::ErrorKind::AlreadyExists {
        Key::FileConflict
    } else {
        Key::FileFailed
    }
}

pub(super) fn checked_parent(path: &Path) -> Result<&Path, Key> {
    if !path.is_absolute()
        || !System::allowed_root(path)
        || path.components().any(|part| match part {
            Component::Normal(name) => !name.to_str().is_some_and(valid_name),
            Component::Prefix(_) | Component::RootDir => false,
            _ => true,
        })
    {
        return Err(Key::UnsafePath);
    }
    let parent = path.parent().ok_or(Key::UnsafePath)?;
    // 必须先逐级检查原始路径，再做规范化，避免跳过目录联接或符号链接。
    let ancestors: Vec<_> = parent.ancestors().collect();
    for dir in ancestors.into_iter().rev() {
        let info = fs::symlink_metadata(dir).map_err(file_error)?;
        if System::reparse(&info) || !info.is_dir() {
            return Err(Key::UnsafePath);
        }
    }
    Ok(parent)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Stamp {
    created: SystemTime,
    modified: SystemTime,
    len: u64,
}

impl Stamp {
    pub(super) fn from_metadata(info: fs::Metadata) -> Result<Self, Key> {
        if System::reparse(&info) || !info.is_file() {
            return Err(Key::UnsafePath);
        }
        Ok(Self {
            created: info.created().map_err(file_error)?,
            modified: info.modified().map_err(file_error)?,
            len: info.len(),
        })
    }

    fn read(path: &Path) -> Result<Self, Key> {
        checked_parent(path)?;
        Self::from_metadata(fs::symlink_metadata(path).map_err(file_error)?)
    }

    fn recheck(self, path: &Path) -> Result<(), Key> {
        if Self::read(path)? != self {
            return Err(Key::FileChanged);
        }
        Ok(())
    }

    fn lock(self, path: &Path) -> Result<File, Key> {
        let file = System::protected_reader(path).map_err(file_error)?;
        if Self::from_metadata(file.metadata().map_err(file_error)?)? != self {
            return Err(Key::FileChanged);
        }
        self.recheck(path)?;
        Ok(file)
    }
}

// 目录索引按父目录的路径键更新，即便打开的是另一个文件也需要一致的归属。
fn check_parent_aliases(parent: &Path, open_paths: &[PathBuf]) -> Result<(), Key> {
    let resolved = fs::canonicalize(parent).map_err(file_error)?;
    let key = path_key(parent);
    for open in open_paths {
        let dir = open.parent().ok_or(Key::UnsafePath)?;
        let matched = path_key(dir) == key;
        match fs::canonicalize(dir) {
            Ok(physical) if (physical == resolved) == matched => {}
            Err(error) if !matched && error.kind() == io::ErrorKind::NotFound => {}
            _ => return Err(Key::UnsafePath),
        }
    }
    Ok(())
}

fn check_source_name(
    source: &Path,
    entries: impl Iterator<Item = io::Result<PathBuf>>,
) -> Result<(), Key> {
    let key = path_key(source);
    let mut found = false;
    for entry in entries {
        if path_key(&entry.map_err(file_error)?) == key {
            if found {
                return Err(Key::UnsafePath);
            }
            found = true;
        }
    }
    if !found {
        return Err(Key::UnsafePath);
    }
    Ok(())
}

// 标签守护按 path_key 匹配；联接别名或大小写敏感目录可能使它漏选或错选标签。
fn check_aliases(source: &Path, open_paths: &[PathBuf]) -> Result<(), Key> {
    let parent = source.parent().ok_or(Key::UnsafePath)?;
    check_parent_aliases(parent, open_paths)?;
    let entries = fs::read_dir(parent).map_err(file_error)?;
    check_source_name(source, entries.map(|entry| entry.map(|item| item.path())))?;
    let resolved = fs::canonicalize(source).map_err(file_error)?;
    let key = path_key(source);
    let resolved_key = path_key(&resolved);
    for open in open_paths {
        let matched = path_key(open) == key;
        let physical = match fs::canonicalize(open) {
            Ok(path) => path,
            Err(error) if !matched && error.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => return Err(Key::UnsafePath),
        };
        if (matched && physical != resolved) || (!matched && path_key(&physical) == resolved_key) {
            return Err(Key::UnsafePath);
        }
    }
    Ok(())
}

impl VerifiedSource {
    fn release(self, source: &Path, open_paths: &[PathBuf]) -> Result<Stamp, Key> {
        if self.path != source {
            return Err(Key::FileChanged);
        }
        check_aliases(source, open_paths)?;
        drop(self.input);
        self.stamp.recheck(source)?;
        Ok(self.stamp)
    }
}

fn vacant(target: &Path, open_paths: &[PathBuf]) -> Result<(), Key> {
    let parent = checked_parent(target)?;
    match fs::symlink_metadata(target) {
        Ok(info) if System::reparse(&info) => return Err(Key::UnsafePath),
        Ok(_) => return Err(Key::FileConflict),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(file_error(error)),
    }
    let name = target.file_name().ok_or(Key::InvalidName)?;
    check_parent_aliases(parent, open_paths)?;
    let requested = path_key(target);
    if open_paths.iter().any(|open| path_key(open) == requested) {
        return Err(Key::FileConflict);
    }
    // 大小写敏感的 Windows 目录仍执行不区分大小写的冲突检查。
    let key = path_key(Path::new(name));
    for entry in fs::read_dir(parent).map_err(file_error)? {
        if path_key(Path::new(&entry.map_err(file_error)?.file_name())) == key {
            return Err(Key::FileConflict);
        }
    }
    Ok(())
}

fn moved(source: PathBuf, target: PathBuf) -> Outcome {
    let directory = target
        .parent()
        .filter(|parent| source.parent() != Some(*parent))
        .map(|parent| scan::index(parent, Some(&target), &CancelToken::new()));
    Outcome::Moved(source, target, directory)
}

fn run(job: Job, open_paths: &[PathBuf]) -> Result<Outcome, Key> {
    match job {
        Job::Preflight(request) => {
            let stamp = Stamp::read(request.source())?;
            check_aliases(request.source(), open_paths)?;
            Ok(Outcome::Checked(request, stamp))
        }
        Job::Prepare(request, previous) => {
            let path = request.source().to_owned();
            let stamp = Stamp::read(&path)?;
            if previous.is_some_and(|old| old != stamp) {
                return Err(Key::FileChanged);
            }
            let input = stamp.lock(&path)?;
            check_aliases(&path, open_paths)?;
            Ok(Outcome::Prepared(
                request,
                VerifiedSource { path, stamp, input },
            ))
        }
        Job::Execute(request, verified) => execute(request, verified, open_paths),
    }
}

fn execute(
    request: Request,
    verified: Option<VerifiedSource>,
    open_paths: &[PathBuf],
) -> Result<Outcome, Key> {
    match request {
        Request::Trash(source) => {
            verified
                .ok_or(Key::FileChanged)?
                .release(&source, open_paths)?;
            Shell::move_to_trash(&source).map_err(file_error)?;
            Ok(Outcome::Trashed(source))
        }
        Request::Rename(source, stem) => {
            let target = rename_target(&source, &stem)?;
            vacant(&target, open_paths)?;
            verified
                .ok_or(Key::FileChanged)?
                .release(&source, open_paths)?;
            Shell::move_no_replace(&source, &target).map_err(file_error)?;
            Ok(moved(source, target))
        }
        Request::ConfirmMove(job) => {
            check_aliases(&job.source, open_paths)?;
            copy_and_verify(job, open_paths, Some(Shell::move_to_trash))
        }
        Request::Move(source) => {
            let verified = verified.ok_or(Key::FileChanged)?;
            let Some(dir) = Shell::pick_folder(source.parent()) else {
                return Ok(Outcome::Cancelled);
            };
            let target = dir.join(source.file_name().ok_or(Key::InvalidName)?);
            vacant(&target, open_paths)?;
            let stamp = verified.release(&source, open_paths)?;
            move_or_confirm(source, target, stamp, Shell::move_no_replace)
        }
        Request::Copy(source) => {
            let stamp = Stamp::read(&source)?;
            let Some(dir) = Shell::pick_folder(source.parent()) else {
                return Ok(Outcome::Cancelled);
            };
            let target = dir.join(source.file_name().ok_or(Key::InvalidName)?);
            let input = stamp.lock(&source)?;
            copy_and_verify(
                CrossVolume {
                    source,
                    target,
                    input,
                    stamp,
                },
                open_paths,
                None,
            )
        }
    }
}

fn move_or_confirm(
    source: PathBuf,
    target: PathBuf,
    stamp: Stamp,
    rename: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> Result<Outcome, Key> {
    stamp.recheck(&source)?;
    match rename(&source, &target) {
        Ok(()) => Ok(moved(source, target)),
        Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {
            let input = stamp.lock(&source)?;
            Ok(Outcome::NeedConfirmation(CrossVolume {
                source,
                target,
                input,
                stamp,
            }))
        }
        Err(error) => Err(file_error(error)),
    }
}

fn stage(target: &Path) -> Result<(PathBuf, File), Key> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    for _ in 0..32 {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = target.with_file_name(format!(".viewrs-{}-{id}.tmp", std::process::id()));
        if path_key(&path) == path_key(target) {
            continue;
        }
        match System::create_staging(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(file_error(error)),
        }
    }
    Err(Key::FileFailed)
}

fn publish(job: &mut CrossVolume, open_paths: &[PathBuf]) -> Result<(), Key> {
    vacant(&job.target, open_paths)?;
    job.stamp.recheck(&job.source)?;
    let (temp, mut output) = stage(&job.target)?;
    let created = output
        .metadata()
        .and_then(|info| info.created())
        .map_err(file_error)?;
    let result = (|| {
        let bytes = io::copy(&mut job.input, &mut output).map_err(file_error)?;
        if bytes != job.stamp.len {
            return Err(Key::FileChanged);
        }
        output.sync_all().map_err(file_error)?;
        vacant(&job.target, open_paths)?;
        job.stamp.recheck(&job.source)?;
        drop(output);
        let staged = Stamp::read(&temp)?;
        if staged.created != created || staged.len != bytes {
            return Err(Key::FileChanged);
        }
        Shell::move_no_replace(&temp, &job.target).map_err(file_error)
    })();
    if result.is_err() && Stamp::read(&temp).is_ok_and(|stamp| stamp.created == created) {
        // 仅清理由本次作业独占创建且尚未发布的临时文件。
        fs::remove_file(&temp).map_err(file_error)?;
    }
    result
}

fn verify(job: &mut CrossVolume) -> Result<File, Key> {
    let stamp = Stamp::read(&job.target)?;
    let mut target = stamp.lock(&job.target)?;
    if stamp.len != job.stamp.len {
        return Err(Key::FileChanged);
    }
    job.input.rewind().map_err(file_error)?;
    let mut source_bytes = vec![0; 64 * 1024];
    let mut target_bytes = vec![0; source_bytes.len()];
    let mut remaining = stamp.len;
    while remaining > 0 {
        let n = remaining.min(source_bytes.len() as u64) as usize;
        job.input
            .read_exact(&mut source_bytes[..n])
            .map_err(file_error)?;
        target
            .read_exact(&mut target_bytes[..n])
            .map_err(file_error)?;
        if source_bytes[..n] != target_bytes[..n] {
            return Err(Key::FileChanged);
        }
        remaining -= n as u64;
    }
    stamp.recheck(&job.target)?;
    job.stamp.recheck(&job.source)?;
    Ok(target)
}

type Recycle = fn(&Path) -> io::Result<()>;

fn copy_and_verify(
    mut job: CrossVolume,
    open_paths: &[PathBuf],
    recycle: Option<Recycle>,
) -> Result<Outcome, Key> {
    publish(&mut job, open_paths)?;
    let Ok(_target_lock) = verify(&mut job) else {
        return Ok(Outcome::Partial(job.target));
    };
    let Some(recycle) = recycle else {
        return Ok(Outcome::Copied(job.target));
    };
    if check_aliases(&job.source, open_paths).is_err() {
        return Ok(Outcome::Partial(job.target));
    }
    drop(job.input);
    if job.stamp.recheck(&job.source).is_err() || recycle(&job.source).is_err() {
        return Ok(Outcome::Partial(job.target));
    }
    Ok(moved(job.source, job.target))
}

#[cfg(test)]
mod tests;
