use super::*;

#[test]
fn rename_validates_the_whole_name_and_preserves_the_original_suffix() {
    let source = Path::new("old.copy.JpG");
    for stem in [
        "", "  ", "　", ".", "..", "name.", "name ", "a/b", r"a\b", "a:b", "a\0b", "<", ">", "\"",
        "|", "?", "*", "CON", "com1.ext", "Lpt²", "NUL .x", "AUX", "PRN", "CONIN$", "conout$",
    ] {
        assert_eq!(
            rename_target(source, stem),
            Err(Key::InvalidName),
            "{stem:?}"
        );
    }
    assert_eq!(
        rename_target(source, &"x".repeat(252)),
        Err(Key::InvalidName)
    );
    assert_eq!(
        rename_target(source, "新图.2").unwrap(),
        Path::new("新图.2.JpG")
    );
    assert_eq!(
        rename_target(Path::new("old"), "new").unwrap(),
        Path::new("new")
    );
    assert_eq!(
        rename_target(Path::new("old"), "new.jpg"),
        Err(Key::InvalidName)
    );
}

#[cfg(windows)]
mod windows {
    use super::*;
    use crate::app::tests::Album;

    #[test]
    fn source_key_must_be_unique_even_without_open_neighbors() {
        let source = Path::new("A.png");
        let entries = |names: [&str; 2]| names.map(|name| Ok(PathBuf::from(name))).into_iter();
        assert_eq!(
            check_source_name(source, entries(["a.png", "b.png"])),
            Ok(())
        );
        assert_eq!(
            check_source_name(source, entries(["A.png", "a.png"])),
            Err(Key::UnsafePath)
        );
    }

    fn setup() -> (Album, PathBuf, PathBuf) {
        let album = Album::new();
        let source = album.0.join("source.png");
        let dir = album.0.join("target");
        fs::create_dir(&dir).unwrap();
        fs::write(&source, vec![17; 140_000]).unwrap();
        (album, source, dir.join("source.png"))
    }

    fn prepared(request: Request) -> Job {
        let Outcome::Prepared(request, verified) = run(Job::Prepare(request, None), &[]).unwrap()
        else {
            panic!("expected protected source");
        };
        Job::Execute(request, Some(verified))
    }

    fn cross(source: &Path, target: &Path) -> CrossVolume {
        let outcome = move_or_confirm(
            source.to_owned(),
            target.to_owned(),
            Stamp::read(source).unwrap(),
            |_, _| Err(io::Error::from_raw_os_error(17)),
        )
        .unwrap();
        let Outcome::NeedConfirmation(plan) = outcome else {
            panic!("expected confirmation")
        };
        plan
    }

    #[test]
    fn conflicts_and_reserved_tab_paths_never_overwrite() {
        let (album, source, target) = setup();
        let name = album.image("taken.png");
        let original = fs::read(&name).unwrap();
        assert!(matches!(
            run(
                prepared(Request::Rename(source.clone(), "TAKEN".into())),
                &[]
            ),
            Err(Key::FileConflict)
        ));
        let missing = album.0.join("reserved.png");
        assert!(matches!(
            run(
                prepared(Request::Rename(source.clone(), "RESERVED".into())),
                &[missing]
            ),
            Err(Key::FileConflict)
        ));
        assert!(matches!(
            run(
                prepared(Request::Rename(source.clone(), "SOURCE".into())),
                &[]
            ),
            Err(Key::FileConflict)
        ));
        assert_eq!(fs::read(&name).unwrap(), original);
        vacant(&target, &[]).unwrap();
        fs::write(&target, b"other").unwrap();
        let error = System::move_no_replace(&source, &target).unwrap_err();
        assert_eq!(file_error(error), Key::FileConflict);
        assert_eq!(fs::read(&target).unwrap(), b"other");
        assert_eq!(fs::read(&source).unwrap().len(), 140_000);
    }

    #[test]
    fn single_worker_serializes_jobs_and_returns_a_fresh_index_for_moves() {
        let (_album, source, target) = setup();
        let ctx = egui::Context::default();
        let mut worker = Worker::default();
        worker
            .start(
                &ctx,
                prepared(Request::Rename(source.clone(), "renamed".into())),
                vec![],
            )
            .unwrap();
        assert_eq!(
            worker.start(
                &ctx,
                Job::Execute(Request::Copy(source.clone()), None),
                vec![]
            ),
            Err(Key::Busy)
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let outcome = loop {
            if let Some(result) = worker.poll(&ctx) {
                break result.unwrap();
            }
            assert!(std::time::Instant::now() < deadline);
            thread::yield_now();
        };
        let Outcome::Moved(old, renamed, None) = outcome else {
            panic!("expected rename")
        };
        assert_eq!(old, source);
        assert!(!source.exists() && renamed.exists() && !worker.busy());
        assert!(matches!(
            execute(Request::Copy(renamed.clone()), None, &[]),
            Ok(Outcome::Cancelled)
        ));
        let target = target.with_file_name("renamed.png");
        let stamp = Stamp::read(&renamed).unwrap();
        let moved = move_or_confirm(
            renamed.clone(),
            target.clone(),
            stamp,
            System::move_no_replace,
        )
        .unwrap();
        let Outcome::Moved(_, _, Some(Ok(dir))) = moved else {
            panic!("expected destination directory")
        };
        assert_eq!(dir.current(), Some(target.as_path()));
        assert!(target.exists() && !renamed.exists());
    }

    #[test]
    fn cross_volume_confirmation_cancellation_and_late_conflict_touch_neither_file() {
        let (_album, source, target) = setup();
        let plan = cross(&source, &target);
        assert!(!target.exists() && source.exists());
        assert!(fs::OpenOptions::new().write(true).open(&source).is_err());
        drop(plan);
        assert!(fs::OpenOptions::new().write(true).open(&source).is_ok());
        let plan = cross(&source, &target);
        fs::write(&target, b"late").unwrap();
        assert!(matches!(
            execute(Request::ConfirmMove(plan), None, &[]),
            Err(Key::FileConflict)
        ));
        assert_eq!(fs::read(&target).unwrap(), b"late");
        assert_eq!(fs::read(&source).unwrap().len(), 140_000);
    }

    #[test]
    fn failed_staging_cleans_only_its_private_temp_and_preserves_source() {
        let (_album, source, target) = setup();
        let mut job = cross(&source, &target);
        let other = target.with_file_name(".viewrs-other.tmp");
        fs::write(&other, b"keep").unwrap();
        job.input.seek(io::SeekFrom::End(0)).unwrap();
        assert!(matches!(
            execute(Request::ConfirmMove(job), None, &[]),
            Err(Key::FileChanged)
        ));
        assert!(!target.exists() && source.exists());
        assert_eq!(fs::read_dir(target.parent().unwrap()).unwrap().count(), 1);
        assert_eq!(fs::read(other).unwrap(), b"keep");
    }

    #[test]
    fn copy_checks_all_chunks_and_never_recycles_the_source() {
        let (_album, source, target) = setup();
        let job = cross(&source, &target);
        assert!(
            matches!(copy_and_verify(job, &[], None), Ok(Outcome::Copied(path)) if path == target)
        );
        assert_eq!(fs::read(&source).unwrap(), fs::read(&target).unwrap());
        let mut job = cross(&source, &target);
        let mut changed = fs::read(&target).unwrap();
        changed[135_000] ^= 1;
        fs::write(&target, changed).unwrap();
        assert!(matches!(verify(&mut job), Err(Key::FileChanged)));
        assert!(source.exists());
    }

    #[test]
    fn recycling_failure_after_publish_is_partial_and_preserves_both_files() {
        let (_album, source, target) = setup();
        let plan = cross(&source, &target);
        let outcome = execute(Request::ConfirmMove(plan), None, &[]).unwrap();
        assert!(matches!(outcome, Outcome::Partial(path) if path == target));
        assert_eq!(fs::read(&source).unwrap(), fs::read(&target).unwrap());
    }

    #[test]
    fn verified_cross_volume_move_calls_only_the_mock_recycler() {
        let (_album, source, target) = setup();
        let plan = cross(&source, &target);
        fn recycle(path: &Path) -> io::Result<()> {
            let target = path.parent().unwrap().join("target").join("source.png");
            assert_eq!(fs::read(path)?, fs::read(&target)?);
            assert!(fs::OpenOptions::new().write(true).open(&target).is_err());
            System::move_no_replace(path, &path.with_file_name("mock-recycled"))
        }
        let outcome = copy_and_verify(plan, &[], Some(recycle)).unwrap();
        assert!(matches!(outcome, Outcome::Moved(_, _, Some(Ok(_)))));
        assert!(
            target.exists() && !source.exists() && source.with_file_name("mock-recycled").exists()
        );
    }

    #[test]
    fn changed_or_unsafe_source_is_rejected_before_publish() {
        let (album, source, target) = setup();
        let stamp = Stamp::read(&source).unwrap();
        fs::write(&source, b"changed").unwrap();
        assert!(matches!(
            move_or_confirm(
                source.clone(),
                target.clone(),
                stamp,
                System::move_no_replace
            ),
            Err(Key::FileChanged)
        ));
        assert!(!target.exists());
        assert_eq!(Stamp::read(&album.0), Err(Key::UnsafePath));
        assert_eq!(
            Stamp::read(&album.0.join("target").join("..").join("source.png")),
            Err(Key::UnsafePath)
        );
        assert_eq!(
            Stamp::read(&album.0.join("source.png:stream")),
            Err(Key::UnsafePath)
        );
        assert_eq!(Stamp::read(Path::new(r"\\.\NUL")), Err(Key::UnsafePath));
    }

    #[test]
    fn preflight_rejects_open_aliases_and_rechecks_before_execution() {
        let (album, source, _) = setup();
        let alias = album.0.join("target").join("..").join("source.png");
        for request in [
            Request::Trash(source.clone()),
            Request::Rename(source.clone(), "new".into()),
            Request::Move(source.clone()),
        ] {
            assert!(matches!(
                run(Job::Preflight(request), std::slice::from_ref(&alias)),
                Err(Key::UnsafePath)
            ));
        }
        let job = prepared(Request::Rename(source.clone(), "late".into()));
        assert!(matches!(run(job, &[alias]), Err(Key::UnsafePath)));
        assert!(source.exists() && !album.0.join("late.png").exists());
    }

    #[test]
    fn replacement_during_guard_is_rejected_and_confirmation_holds_a_read_lock() {
        let (album, source, _) = setup();
        let Outcome::Checked(request, before) =
            run(Job::Preflight(Request::Trash(source.clone())), &[]).unwrap()
        else {
            panic!("expected preflight");
        };
        let old = album.0.join("original.png");
        System::move_no_replace(&source, &old).unwrap();
        fs::write(&source, b"replacement").unwrap();
        assert!(matches!(
            run(Job::Prepare(request, Some(before)), &[]),
            Err(Key::FileChanged)
        ));
        for request in [
            Request::Trash(source.clone()),
            Request::Rename(source.clone(), "new".into()),
            Request::Move(source.clone()),
        ] {
            let dialog = prepared(request);
            assert!(System::move_no_replace(&source, &album.0.join("swap.png")).is_err());
            assert!(fs::OpenOptions::new().write(true).open(&source).is_err());
            drop(dialog);
            assert!(fs::OpenOptions::new().write(true).open(&source).is_ok());
        }
        assert!(matches!(
            execute(Request::Rename(source.clone(), "unsafe".into()), None, &[]),
            Err(Key::FileChanged)
        ));
        assert_eq!(fs::read(&source).unwrap(), b"replacement");
    }

    #[test]
    fn open_neighbors_must_agree_on_both_source_and_destination_directories() {
        let (album, source, target) = setup();
        let neighbor = album.image("other.png");
        let destination = target.with_file_name("neighbor.png");
        fs::write(&destination, b"untouched").unwrap();
        let ordinary = [neighbor, destination];
        assert!(matches!(
            run(Job::Preflight(Request::Move(source.clone())), &ordinary),
            Ok(Outcome::Checked(..))
        ));
        assert!(vacant(&target, &ordinary).is_ok());
        assert!(vacant(&source.with_file_name("new.png"), &ordinary).is_ok());

        let alias = album.0.join("target").join("..");
        let source_alias = alias.join("other.png");
        let destination_alias = alias.join("target").join("neighbor.png");
        assert!(matches!(
            run(
                Job::Preflight(Request::Move(source.clone())),
                std::slice::from_ref(&source_alias)
            ),
            Err(Key::UnsafePath)
        ));
        let job = prepared(Request::Trash(source.clone()));
        assert!(matches!(run(job, &[source_alias]), Err(Key::UnsafePath)));
        assert_eq!(vacant(&target, &[destination_alias]), Err(Key::UnsafePath));
        assert!(source.exists() && !target.exists());
    }
}
