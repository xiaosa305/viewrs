use std::{error::Error, sync::Barrier, thread};

use viewrs_core::ImageSize;

use super::*;

type TestResult = Result<(), Box<dyn Error>>;
const ORIGINAL: &[u8] = b"original\0bytes";

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "viewrs-save-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir)?;
        let fixture = Self(dir.join("原图.png"));
        fs::write(&fixture.0, ORIGINAL)?;
        Ok(fixture)
    }

    fn verify(&self, expected: &[u8]) -> io::Result<()> {
        assert_eq!(fs::read(&self.0)?, expected);
        let entries = fs::read_dir(self.0.parent().unwrap())?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<io::Result<Vec<_>>>()?;
        assert_eq!(entries, std::slice::from_ref(&self.0));
        Ok(())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(self.0.parent().unwrap()).unwrap();
    }
}

fn sample() -> RgbaBuffer {
    RgbaBuffer::new_filled(
        ImageSize {
            width: 3,
            height: 2,
        },
        [230, 100, 40, 127],
    )
    .unwrap()
}

#[test]
fn saves_new_and_replaces_existing_with_reported_bytes() -> TestResult {
    let fixture = Fixture::new()?;
    let options = ExportOptions::default();
    let cancel = CancelToken::new();
    let expected = encode_to_bytes(&sample(), &options, &cancel)?;
    for existing in [true, false] {
        if !existing {
            fs::remove_file(&fixture.0)?;
        }
        let outcome = export_to_path(&sample(), &fixture.0, &options, &cancel)?;
        assert_eq!(outcome, expected.outcome);
        assert_eq!(outcome.bytes_written, expected.bytes.len());
        fixture.verify(&expected.bytes)?;
    }
    Ok(())
}

struct CancelAfterWrite<'a> {
    file: &'a mut File,
    cancel: &'a CancelToken,
    written: usize,
}

impl Write for CancelAfterWrite<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.file.write_all(bytes)?;
        self.written += bytes.len();
        self.cancel.cancel();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[test]
fn cancellation_before_during_and_after_writes_keeps_original() -> TestResult {
    let fixture = Fixture::new()?;
    let target = &fixture.0;
    let cancel = CancelToken::new();
    cancel.cancel();
    assert!(matches!(
        export_to_path(&sample(), target, &ExportOptions::default(), &cancel),
        Err(EncodeError::Cancelled)
    ));
    fixture.verify(ORIGINAL)?;

    let cancel = CancelToken::new();
    let result = atomic_save(target, &cancel, replace, |file| {
        let mut writer = CancelAfterWrite {
            file,
            cancel: &cancel,
            written: 0,
        };
        let result = write_chunks(&mut writer, &vec![42; CHUNK_BYTES * 2], target, &cancel);
        assert_eq!(writer.written, CHUNK_BYTES);
        result
    });
    assert!(matches!(result, Err(EncodeError::Cancelled)));
    fixture.verify(ORIGINAL)?;

    let cancel = CancelToken::new();
    let result = atomic_save(target, &cancel, replace, |file| {
        write_chunks(file, b"complete", target, &cancel)?;
        cancel.cancel();
        Ok(())
    });
    assert!(matches!(result, Err(EncodeError::Cancelled)));
    fixture.verify(ORIGINAL)?;
    Ok(())
}

#[test]
fn partial_write_failure_keeps_original() -> TestResult {
    let fixture = Fixture::new()?;
    let target = &fixture.0;
    let result = atomic_save(target, &CancelToken::new(), replace, |file| {
        file.write_all(b"partial")
            .map_err(|err| io_error(target, err))?;
        Err(io_error(target, io::Error::from(ErrorKind::StorageFull)))
    });
    assert!(
        matches!(result, Err(EncodeError::Io { source, .. }) if source.kind() == ErrorKind::StorageFull)
    );
    fixture.verify(ORIGINAL)?;
    Ok(())
}

#[test]
fn readonly_is_checked_before_writing_and_again_before_replacement() -> TestResult {
    let fixture = Fixture::new()?;
    let target = &fixture.0;
    let original = fs::metadata(target)?.permissions();
    let mut readonly = original.clone();
    readonly.set_readonly(true);
    fs::set_permissions(target, readonly.clone())?;
    let mut called = false;
    let result = atomic_save(target, &CancelToken::new(), replace, |_| {
        called = true;
        Ok(())
    });
    fs::set_permissions(target, original.clone())?;
    assert!(!called);
    assert!(
        matches!(result, Err(EncodeError::Io { source, .. }) if source.kind() == ErrorKind::PermissionDenied)
    );
    fixture.verify(ORIGINAL)?;

    let result = atomic_save(target, &CancelToken::new(), replace, |file| {
        file.write_all(b"updated")
            .map_err(|err| io_error(target, err))?;
        fs::set_permissions(target, readonly).map_err(|err| io_error(target, err))
    });
    fs::set_permissions(target, original)?;
    assert!(
        matches!(result, Err(EncodeError::Io { source, .. }) if source.kind() == ErrorKind::PermissionDenied)
    );
    fixture.verify(ORIGINAL)?;
    Ok(())
}

#[cfg(windows)]
#[test]
fn exclusive_handle_prevents_replacement_without_leaking_temp() -> TestResult {
    use std::os::windows::fs::OpenOptionsExt;

    let fixture = Fixture::new()?;
    let lock = File::options().read(true).share_mode(0).open(&fixture.0)?;
    let result = export_to_path(
        &sample(),
        &fixture.0,
        &ExportOptions::default(),
        &CancelToken::new(),
    );
    drop(lock);
    // Windows 文件系统可返回拒绝访问或共享冲突。
    assert!(
        matches!(result, Err(EncodeError::Io { source, .. }) if matches!(source.raw_os_error(), Some(5 | 32)))
    );
    fixture.verify(ORIGINAL)?;
    Ok(())
}

#[test]
fn existing_temporary_names_are_never_overwritten_or_cleaned_up() -> TestResult {
    let fixture = Fixture::new()?;
    let first = NEXT_TEMP_ID.load(Ordering::Relaxed);
    let mut occupied = Vec::new();
    for id in first..first + 16 {
        let path = fixture
            .0
            .with_file_name(format!(".{}-{id}.viewrs.tmp", std::process::id()));
        File::create_new(&path)?.write_all(b"other export")?;
        occupied.push(path);
    }
    let cancel = CancelToken::new();
    let result = atomic_save(&fixture.0, &cancel, replace, |_| {
        cancel.cancel();
        Ok(())
    });
    assert!(matches!(result, Err(EncodeError::Cancelled)));
    for path in occupied {
        assert_eq!(fs::read(&path)?, b"other export");
        fs::remove_file(path)?;
    }
    fixture.verify(ORIGINAL)?;
    Ok(())
}

#[test]
fn simultaneous_saves_publish_one_complete_file() -> TestResult {
    let fixture = Fixture::new()?;
    let target = &fixture.0;
    let barrier = Barrier::new(4);
    let payloads: Vec<_> = (0..4).map(|i| vec![i; CHUNK_BYTES + i as usize]).collect();
    thread::scope(|scope| {
        let workers: Vec<_> = payloads
            .iter()
            .map(|payload| {
                scope.spawn(|| {
                    let cancel = CancelToken::new();
                    barrier.wait();
                    atomic_save(target, &cancel, replace, |file| {
                        write_chunks(file, payload, target, &cancel)
                    })
                })
            })
            .collect();
        for worker in workers {
            worker.join().unwrap().unwrap();
        }
    });
    let result = fs::read(target)?;
    assert!(payloads.contains(&result));
    fixture.verify(&result)?;
    Ok(())
}

#[test]
fn cancelled_commit_cleans_staging_and_published_commit_stays_successful() -> TestResult {
    let fixture = Fixture::new()?;
    for publish in [false, true] {
        let cancel = CancelToken::new();
        let options = ExportOptions::default();
        let result =
            export_to_path_with_commit(&sample(), &fixture.0, &options, &cancel, |temp, target| {
                assert!(temp.is_file());
                if publish {
                    replace(temp, target)?;
                }
                cancel.cancel();
                if publish {
                    Ok(())
                } else {
                    Err(ErrorKind::Interrupted.into())
                }
            });
        assert_eq!(result.is_ok(), publish);
        if publish {
            fixture.verify(&encode_to_bytes(&sample(), &options, &CancelToken::new())?.bytes)?;
        } else {
            fixture.verify(ORIGINAL)?;
        }
    }
    Ok(())
}
