use super::worker::{Job, Watermark};
use crate::{
    app::file_ops::{Stamp, checked_parent},
    i18n::Key,
    platform::{FileId, FileIdentity, Platform, System},
};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};
use viewrs_codec::{ExportOptions, ExportOutcome, export_to_path_with_commit};
use viewrs_core::RgbaBuffer;
use viewrs_core::{BatchConflictPolicy, BatchTargetError, CancelToken, path_key};

const MAX_PROTECTED_HANDLES: usize = 4096;

#[derive(Default)]
struct Protected {
    paths: HashSet<PathBuf>,
    ids: HashSet<FileId>,
    blocked: Option<Key>,
    directories: HashSet<PathBuf>,
    identities: HashMap<PathBuf, FileId>,
}

impl Protected {
    fn add(&mut self, path: &Path, overwrite: bool) {
        self.paths.insert(path_key(path));
        if overwrite && self.blocked.is_none() && !self.identities.contains_key(path) {
            for dir in path.ancestors().skip(1) {
                if !self.directories.insert(dir.to_owned()) {
                    break;
                }
            }
            if self.directories.len() + self.identities.len() >= MAX_PROTECTED_HANDLES {
                self.blocked = Some(Key::BatchLockLimit);
                return;
            }
            match protected_input(path) {
                Ok((_, id)) => {
                    self.ids.insert(id);
                    self.identities.insert(path.to_owned(), id);
                }
                Err(_) => self.blocked = Some(Key::BatchProtected),
            }
        }
    }
}

fn protected_input(path: &Path) -> Result<(File, FileId), Key> {
    checked_parent(path)?;
    let file = System::protected_reader(path).map_err(|_| Key::BatchProtected)?;
    let info = file.metadata().map_err(|_| Key::BatchProtected)?;
    if !info.is_file() || System::reparse(&info) {
        return Err(Key::BatchProtected);
    }
    let id = System::file_identity(&file)
        .map_err(|_| Key::BatchProtected)?
        .id;
    Ok((file, id))
}

fn pin_directory(dir: &Path) -> Result<File, Key> {
    let handle = System::pin_directory(dir).map_err(|_| Key::UnsafePath)?;
    let meta = handle.metadata().map_err(|_| Key::FileFailed)?;
    if !meta.is_dir() || System::reparse(&meta) {
        return Err(Key::UnsafePath);
    }
    Ok(handle)
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
struct Snapshot {
    stamp: Stamp,
    identity: FileIdentity,
}

fn snapshot(path: &Path) -> Result<Option<Snapshot>, Key> {
    match fs::symlink_metadata(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(Key::FileFailed),
        Ok(info) if info.permissions().readonly() => return Err(Key::UnsafePath),
        Ok(info) => {
            Stamp::from_metadata(info)?;
        }
    }
    let file = System::protected_reader(path).map_err(|_| Key::UnsafePath)?;
    let stamp = Stamp::from_metadata(file.metadata().map_err(|_| Key::FileFailed)?)?;
    let identity = System::file_identity(&file).map_err(|_| Key::UnsafePath)?;
    if identity.links != 1 {
        return Err(Key::UnsafePath);
    }
    Ok(Some(Snapshot { stamp, identity }))
}

pub(super) struct Target {
    path: PathBuf,
    previous: Option<Snapshot>,
    source_id: Option<FileId>,
}

pub(super) struct Plan {
    pub targets: Vec<Result<Option<Target>, Key>>,
    pub overwrites: Vec<PathBuf>,
    directories: HashSet<PathBuf>,
    identities: HashMap<PathBuf, FileId>,
}

impl Plan {
    // Reopen after confirmation. Keep both the files and their directory
    // chains stable until the last replacement has finished.
    pub(super) fn lock_inputs(&self, cancel: &CancelToken) -> Result<Vec<File>, Key> {
        let mut pins = Vec::new();
        if self.overwrites.is_empty() {
            return Ok(pins);
        }
        for dir in &self.directories {
            if cancel.is_cancelled() {
                return Err(Key::Cancelled);
            }
            pins.push(pin_directory(dir)?);
        }
        for (path, expected) in &self.identities {
            if cancel.is_cancelled() {
                return Err(Key::Cancelled);
            }
            let (file, id) = protected_input(path)?;
            if id != *expected {
                return Err(Key::BatchProtected);
            }
            pins.push(file);
        }
        Ok(pins)
    }
}

pub(super) fn plan(job: &Job, cancel: &CancelToken) -> Result<Plan, Key> {
    let output = job.spec.output_dir.as_deref().ok_or(Key::UnsafePath)?;
    // Validate the directory before inspecting candidates, including when
    // it will only be created after confirmation.
    match fs::symlink_metadata(output) {
        Ok(_) => {
            checked_parent(&output.join("viewrs.tmp"))?;
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            checked_parent(output)?;
        }
        Err(_) => return Err(Key::FileFailed),
    }
    let mut protected = Protected::default();
    let watermark = match &job.watermark {
        Some(Watermark::Image(path)) => Some(path),
        _ => None,
    };
    for path in job.inputs.iter().chain(&job.open_paths).chain(watermark) {
        if cancel.is_cancelled() {
            return Err(Key::Cancelled);
        }
        protected.add(path, job.spec.conflict == BatchConflictPolicy::Overwrite);
    }
    let mut reserved = HashSet::new();
    let mut plan = Plan {
        targets: Vec::with_capacity(job.inputs.len()),
        overwrites: Vec::new(),
        identities: protected.identities,
        directories: protected.directories,
    };
    for source in &job.inputs {
        if cancel.is_cancelled() {
            return Err(Key::Cancelled);
        }
        let target = (|| {
            let name = source.with_extension(job.extension);
            let name = name
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or(Key::InvalidName)?;
            let path = job
                .spec
                .resolve_target_indexed(source, name, &protected.paths, &reserved, |path, _| {
                    if cancel.is_cancelled() {
                        return Err(BatchTargetError::InvalidPath);
                    }
                    match fs::symlink_metadata(path) {
                        Ok(_) => Ok(true),
                        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
                        Err(_) => Err(BatchTargetError::InvalidPath),
                    }
                })
                .map_err(|error| match error {
                    BatchTargetError::InvalidName => Key::InvalidName,
                    BatchTargetError::InvalidPath => Key::UnsafePath,
                    BatchTargetError::ProtectedInput => Key::BatchProtected,
                    BatchTargetError::ReservedTarget => Key::FileConflict,
                })?;
            let Some(path) = path else {
                return Ok(None);
            };
            let previous = snapshot(&path)?;
            let source_id = if let Some(old) = previous {
                if job.spec.conflict != BatchConflictPolicy::Overwrite {
                    return Err(Key::FileChanged);
                }
                if let Some(error) = protected.blocked {
                    return Err(error);
                }
                if protected.ids.contains(&old.identity.id) {
                    return Err(Key::BatchProtected);
                }
                let id = *plan.identities.get(source).ok_or(Key::BatchProtected)?;
                plan.overwrites.push(path.clone());
                Some(id)
            } else {
                None
            };
            reserved.insert(path_key(&path));
            Ok(Some(Target {
                path,
                previous,
                source_id,
            }))
        })();
        plan.targets.push(target);
    }
    Ok(plan)
}

impl Target {
    pub(super) fn check_source(&self, source: &Path, locked: bool) -> Result<(), Key> {
        if let Some(id) = self.source_id
            && (!locked || protected_input(source)?.1 != id)
        {
            return Err(Key::BatchProtected);
        }
        Ok(())
    }

    fn recheck(&self, source: &Path) -> Result<(), Key> {
        self.check_source(source, true)?;
        checked_parent(&self.path)?;
        if snapshot(&self.path)? != self.previous {
            return Err(Key::FileChanged);
        }
        Ok(())
    }

    pub(super) fn save(
        &self,
        source: &Path,
        image: &RgbaBuffer,
        options: &ExportOptions,
        cancel: &CancelToken,
    ) -> Result<ExportOutcome, Key> {
        let output = self.path.parent().ok_or(Key::UnsafePath)?;
        if cancel.is_cancelled() {
            return Err(Key::Cancelled);
        }
        if !output.try_exists().map_err(|_| Key::FileFailed)? {
            checked_parent(output)?;
            fs::create_dir(output).map_err(|_| Key::FileFailed)?;
        }
        self.recheck(source)?;
        // Deny directory deletion/renaming until publication or cleanup.
        let _pins = output
            .ancestors()
            .map(pin_directory)
            .collect::<Result<Vec<_>, Key>>()?;
        let mut failure = Key::ExportFailed;
        export_to_path_with_commit(image, &self.path, options, cancel, |temp, target| {
            self.recheck(source).map_err(|error| {
                failure = error;
                io::Error::from(io::ErrorKind::PermissionDenied)
            })?;
            if cancel.is_cancelled() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            if self.previous.is_some() {
                fs::rename(temp, target)
            } else {
                System::move_no_replace(temp, target)
            }
        })
        .map_err(|_| failure)
    }
}
