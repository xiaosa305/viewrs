use std::{
    fs::{self, File},
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use viewrs_core::RgbaBuffer;

use crate::{
    CancelToken, EncodeError, ExportOptions, ExportOutcome, encode::check_cancelled,
    encode_to_bytes,
};

const CHUNK_BYTES: usize = 64 * 1024;
static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

/// 在目标目录写入并同步临时文件。替换成功即提交，此后的取消不改变结果。
pub fn export_to_path(
    image: &RgbaBuffer,
    path: &Path,
    options: &ExportOptions,
    cancel: &CancelToken,
) -> Result<ExportOutcome, EncodeError> {
    export_to_path_with_commit(image, path, options, cancel, replace)
}

fn replace(temp: &Path, target: &Path) -> io::Result<()> {
    fs::rename(temp, target)
}

/// The callback receives a synced temporary file and the target. It must publish
/// the temporary file atomically on success and leave it for cleanup on failure.
pub fn export_to_path_with_commit(
    image: &RgbaBuffer,
    path: &Path,
    options: &ExportOptions,
    cancel: &CancelToken,
    commit: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> Result<ExportOutcome, EncodeError> {
    check_cancelled(cancel)?;
    let encoded = encode_to_bytes(image, options, cancel)?;
    atomic_save(path, cancel, commit, |file| {
        write_chunks(file, &encoded.bytes, path, cancel)
    })?;
    Ok(encoded.outcome)
}

fn io_error(path: &Path, source: io::Error) -> EncodeError {
    EncodeError::Io {
        path: path.to_owned(),
        source,
    }
}

fn check_target(path: &Path) -> Result<(), EncodeError> {
    match fs::metadata(path) {
        Ok(meta) if meta.permissions().readonly() => Err(io_error(
            path,
            io::Error::new(ErrorKind::PermissionDenied, "export target is read-only"),
        )),
        Ok(meta) if !meta.is_file() => Err(io_error(
            path,
            io::Error::new(
                ErrorKind::InvalidInput,
                "export target is not a regular file",
            ),
        )),
        Ok(_) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(io_error(path, err)),
    }
}

fn write_chunks(
    writer: &mut impl Write,
    bytes: &[u8],
    path: &Path,
    cancel: &CancelToken,
) -> Result<(), EncodeError> {
    for chunk in bytes.chunks(CHUNK_BYTES) {
        check_cancelled(cancel)?;
        writer.write_all(chunk).map_err(|err| io_error(path, err))?;
    }
    check_cancelled(cancel)
}

struct Temporary {
    path: PathBuf,
    armed: bool,
}

impl Temporary {
    fn create(target: &Path, cancel: &CancelToken) -> Result<(Self, File), EncodeError> {
        // 首字符与目标名不同，避免目标本身恰好是本次生成的临时文件名。
        let prefix = if target
            .file_name()
            .is_some_and(|name| name.as_encoded_bytes().starts_with(b"."))
        {
            "_"
        } else {
            "."
        };
        loop {
            check_cancelled(cancel)?;
            let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
            let path =
                target.with_file_name(format!("{prefix}{}-{id}.viewrs.tmp", std::process::id()));
            match File::create_new(&path) {
                Ok(file) => return Ok((Self { path, armed: true }, file)),
                Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(io_error(target, err)),
            }
        }
    }

    fn cleanup(&mut self) -> Result<(), EncodeError> {
        self.armed = false;
        match fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
            Err(err) => Err(io_error(&self.path, err)),
        }
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        if self.armed {
            // 正常失败由调用方显式处理清理错误，此处只为栈展开兜底。
            let _ = self.cleanup();
        }
    }
}

fn atomic_save(
    target: &Path,
    cancel: &CancelToken,
    commit: impl FnOnce(&Path, &Path) -> io::Result<()>,
    write: impl FnOnce(&mut File) -> Result<(), EncodeError>,
) -> Result<(), EncodeError> {
    check_cancelled(cancel)?;
    check_target(target)?;
    let (mut temp, file) = Temporary::create(target, cancel)?;
    let result = (|| {
        let mut file = file;
        check_cancelled(cancel)?;
        write(&mut file)?;
        check_cancelled(cancel)?;
        file.flush().map_err(|err| io_error(target, err))?;
        file.sync_all().map_err(|err| io_error(target, err))?;
        drop(file);
        check_cancelled(cancel)?;
        check_target(target)?;
        check_cancelled(cancel)?;
        commit(&temp.path, target).map_err(|err| io_error(target, err))
    })();
    match result {
        Ok(()) => temp.armed = false,
        Err(err) => {
            temp.cleanup()?;
            return Err(err);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
