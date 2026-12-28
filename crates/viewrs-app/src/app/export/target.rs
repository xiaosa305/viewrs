use std::{
    fs, io,
    path::{Path, PathBuf},
};
use viewrs_codec::{ExportFormat, ExportOptions};

#[derive(Debug)]
pub(in crate::app) struct ExportRequest {
    pub path: PathBuf,
    pub options: ExportOptions,
    pub(in crate::app) original: bool,
    approved: Option<(PathBuf, ExportFormat)>,
}

impl ExportRequest {
    pub fn new(path: PathBuf, options: ExportOptions) -> Self {
        Self {
            path,
            options,
            original: false,
            approved: None,
        }
    }

    pub(super) fn approve(&mut self) {
        self.approved = Some((self.path.clone(), self.options.format));
    }
}

fn normalized(path: &Path) -> io::Result<(PathBuf, bool)> {
    match fs::canonicalize(path) {
        Ok(full) => {
            if !fs::metadata(&full)?.is_file() {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            Ok((full, true))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            match fs::symlink_metadata(path) {
                Ok(_) => return Err(error),
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(err),
            }
            let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
            let parent = path
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            let parent = fs::canonicalize(parent)?;
            if !fs::metadata(&parent)?.is_dir() {
                return Err(io::ErrorKind::NotADirectory.into());
            }
            Ok((parent.join(name), false))
        }
        Err(error) => Err(error),
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
            || a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

// 仅由工作线程在合成前和编码前核对。返回 true 时交还原请求，等待显式确认。
pub(in crate::app) fn check_target(source: &Path, request: &mut ExportRequest) -> io::Result<bool> {
    let (source, _) = normalized(source)?;
    let (target, exists) = normalized(&request.path)?;
    let original = same_path(&source, &target);
    if let Some((approved, format)) = &request.approved
        && (target != *approved
            || request.options.format != *format
            || original != request.original)
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    request.path = target;
    request.original = original;
    Ok((original || exists) && request.approved.is_none())
}
