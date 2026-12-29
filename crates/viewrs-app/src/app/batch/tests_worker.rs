#![cfg(windows)]

use super::worker::*;
use crate::{app::tests::Album, i18n::Key, platform::annotation_fonts};
use std::{
    fs,
    path::{Path, PathBuf},
};
use viewrs_codec::{ExportFormat, ExportOptions, decode_path, export_to_path};
use viewrs_core::{
    BatchConflictPolicy, BatchJobSpec, BatchResizeSpec, CancelToken, ImageSize, RgbaBuffer,
    WatermarkAnchor, WatermarkSpec,
};
use viewrs_edit::ResampleFilter;

fn job(inputs: Vec<PathBuf>) -> Job {
    Job {
        inputs,
        open_paths: Vec::new(),
        spec: BatchJobSpec::default(),
        options: ExportOptions::default(),
        extension: "png",
        filter: ResampleFilter::Nearest,
        watermark: None,
        fonts: annotation_fonts(&Default::default()).raster.clone(),
        icc_enabled: true,
    }
}

fn execute(plan: Prepared) -> Vec<Item> {
    let mut items = Vec::new();
    run(plan, &CancelToken::new(), |_, item| items.push(item));
    items
}

fn start(job: Job) -> Vec<Item> {
    execute(preflight(job, &CancelToken::new()).unwrap())
}

fn text_mark(text: &str) -> Watermark {
    Watermark::Text {
        text: text.into(),
        font_size: 16.,
        color: [255, 0, 0, 255],
        size: ImageSize {
            width: 36,
            height: 22,
        },
    }
}

fn marked(source: &Path, mark: Watermark) -> Job {
    let mut task = job(vec![source.to_owned()]);
    task.spec.watermark = Some(WatermarkSpec {
        anchor: WatermarkAnchor::TopLeft,
        margin: 0,
        opacity: 1.,
    });
    task.watermark = Some(mark);
    task
}

#[test]
fn resize_text_and_image_marks_round_trip_without_changing_source() {
    let album = Album::new();
    let cancel = CancelToken::new();
    let source = album.0.join("art.png");
    let image = RgbaBuffer::new_filled(
        ImageSize {
            width: 160,
            height: 80,
        },
        [0, 0, 0, 255],
    )
    .unwrap();
    export_to_path(&image, &source, &Default::default(), &cancel).unwrap();
    let before = fs::read(&source).unwrap();
    let mark = album.image("logo.pbm");
    let output = album.0.join("viewrs-output");
    for (i, watermark) in [text_mark("A"), Watermark::Image(mark)]
        .into_iter()
        .enumerate()
    {
        let mut task = marked(&source, watermark);
        task.options.format = ExportFormat::Qoi;
        task.extension = "qoi";
        task.spec.resize = Some(BatchResizeSpec::MaxEdge(80));
        assert_eq!(start(task), [Item::Done]);
        let path = output.join(if i == 0 { "art.qoi" } else { "art_1.qoi" });
        let result = decode_path(&path, &Default::default(), &cancel).unwrap();
        assert_eq!(
            result.size(),
            ImageSize {
                width: 80,
                height: 40
            }
        );
        if i == 0 {
            assert!(
                result
                    .rgba8()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|px| px[0] > 0 && px[1] == 0)
            );
        } else {
            assert_eq!(&result.rgba8()[..4], &[255; 4]);
            assert_eq!(&result.rgba8()[4..8], &[0, 0, 0, 255]);
        }
        assert_eq!(fs::read(&source).unwrap(), before);
    }
}

#[test]
fn invalid_shared_watermarks_stop_before_output_creation() {
    let album = Album::new();
    let source = album.image("art.pbm");
    let cancel = CancelToken::new();
    let missing = marked(&source, text_mark("\u{10ffff}"));
    assert!(matches!(
        preflight(missing, &cancel),
        Err(Key::MissingGlyph)
    ));
    let path = album.0.join("large.pgm");
    fs::write(&path, b"P5\n30000 30000\n255\n").unwrap();
    let huge = marked(&source, Watermark::Image(path));
    assert!(matches!(
        preflight(huge, &cancel),
        Err(Key::BatchWatermarkFailed)
    ));
    assert!(!album.0.join("viewrs-output").exists());
}

#[test]
fn corrupt_input_continues_and_cancellation_stops_between_items() {
    let album = Album::new();
    let bad = album.0.join("bad.png");
    fs::write(&bad, b"bad").unwrap();
    let good = album.image("good.pbm");
    let later = album.image("later.pbm");
    let cancel = CancelToken::new();
    let prepared = preflight(job(vec![bad, good, later]), &cancel).unwrap();
    let mut items = Vec::new();
    run(prepared, &cancel, |_, item| {
        items.push(item);
        if items.len() == 2 {
            cancel.cancel();
        }
    });
    assert!(matches!(items.as_slice(), [Item::Failed(_), Item::Done]));
    let output = album.0.join("viewrs-output");
    assert!(output.join("good.png").is_file());
    assert_eq!(fs::read_dir(output).unwrap().count(), 1);
}

#[test]
fn overwrite_protects_all_sources_open_tabs_and_image_mark() {
    let album = Album::new();
    let source = album.image("art.pbm");
    let other = album.image("art.png");
    let before = fs::read(&other).unwrap();
    let mut open = job(vec![source.clone()]);
    open.open_paths.push(other.clone());
    for mut task in [
        job(vec![source.clone(), other.clone()]),
        open,
        marked(&source, Watermark::Image(other.clone())),
    ] {
        task.spec.output_dir = Some(album.0.clone());
        task.spec.conflict = BatchConflictPolicy::Overwrite;
        let count = task.inputs.len();
        let plan = preflight(task, &CancelToken::new()).unwrap();
        assert!(plan.overwrite_paths().is_empty());
        let outcome = execute(plan);
        assert_eq!(outcome.len(), count);
        assert!(
            outcome
                .iter()
                .all(|item| *item == Item::Failed(Key::BatchProtected))
        );
        assert_eq!(fs::read(&other).unwrap(), before);
    }
}

#[test]
fn skip_rename_and_confirmed_overwrite_revalidate_the_approved_file() {
    use BatchConflictPolicy::*;
    let album = Album::new();
    let source = album.image("art.pbm");
    let target = album.image("art.png");
    let make = |policy| {
        let mut task = job(vec![source.clone()]);
        task.spec.output_dir = Some(album.0.clone());
        task.spec.conflict = policy;
        preflight(task, &CancelToken::new()).unwrap()
    };
    let bytes = fs::read(&target).unwrap();
    assert_eq!(execute(make(Skip)), [Item::Skipped]);
    assert_eq!(execute(make(RenameSuffix)), [Item::Done]);
    assert!(album.0.join("art_1.png").exists());
    assert_eq!(fs::read(&target).unwrap(), bytes);
    let approved = make(Overwrite);
    assert_eq!(approved.overwrite_paths(), std::slice::from_ref(&target));
    assert_eq!(execute(approved), [Item::Done]);
    assert_ne!(fs::read(&target).unwrap(), bytes);
    let changed = make(Overwrite);
    fs::write(&target, b"changed").unwrap();
    assert_eq!(execute(changed), [Item::Failed(Key::FileChanged)]);
    assert_eq!(fs::read(&target).unwrap(), b"changed");
    fs::remove_file(&target).unwrap();
    let unexpected = make(Overwrite);
    assert!(unexpected.overwrite_paths().is_empty());
    fs::write(&target, b"late").unwrap();
    assert_eq!(execute(unexpected), [Item::Failed(Key::FileChanged)]);
    let writable = fs::metadata(&target).unwrap().permissions();
    let mut readonly = writable.clone();
    readonly.set_readonly(true);
    fs::set_permissions(&target, readonly).unwrap();
    let rejected = make(Overwrite);
    fs::set_permissions(&target, writable).unwrap();
    assert!(rejected.overwrite_paths().is_empty());
    assert_eq!(execute(rejected), [Item::Failed(Key::UnsafePath)]);
    let hardlinked = make(Overwrite);
    fs::hard_link(&target, album.0.join("alias.png")).unwrap();
    assert_eq!(execute(hardlinked), [Item::Failed(Key::UnsafePath)]);
    assert_eq!(execute(make(Overwrite)), [Item::Failed(Key::UnsafePath)]);
    assert_eq!(fs::read(&target).unwrap(), b"late");
}

#[test]
fn rejects_untrusted_directory_components() {
    let album = Album::new();
    let mut task = job(vec![album.image("art.pbm")]);
    task.spec.output_dir = Some(album.0.join("nested/../out"));
    assert!(preflight(task, &CancelToken::new()).is_err());
    assert!(!album.0.join("out").exists());
}

#[test]
fn invisible_downsample_fails_only_the_tiny_input() {
    let album = Album::new();
    let tiny = album.image("tiny.pbm");
    let normal = album.0.join("normal.png");
    let logo = album.0.join("logo.png");
    let cancel = CancelToken::new();
    let size = ImageSize {
        width: 64,
        height: 64,
    };
    let base = RgbaBuffer::new_filled(size, [255; 4]).unwrap();
    export_to_path(&base, &normal, &Default::default(), &cancel).unwrap();
    let mut mark = RgbaBuffer::new_filled(size, [0; 4]).unwrap();
    mark.as_bytes_mut()[..4].fill(255);
    export_to_path(&mark, &logo, &Default::default(), &cancel).unwrap();
    let mut task = marked(&tiny, Watermark::Image(logo));
    task.inputs.push(normal);
    assert_eq!(
        start(task),
        [Item::Failed(Key::BatchWatermarkFailed), Item::Done]
    );
    assert!(!album.0.join("viewrs-output/tiny.png").exists());
    assert!(album.0.join("viewrs-output/normal.png").exists());
}

#[test]
fn overwrite_rechecks_source_and_other_protected_paths_after_confirmation() {
    let album = Album::new();
    let source = album.image("art.pbm");
    let tab = album.image("tab.pbm");
    let mark = album.image("mark.pbm");
    let output = album.image("art.png");
    let before = fs::read(&output).unwrap();
    let make = || {
        let mut task = marked(&source, Watermark::Image(mark.clone()));
        task.spec.output_dir = Some(album.0.clone());
        task.spec.conflict = BatchConflictPolicy::Overwrite;
        task.open_paths.push(tab.clone());
        preflight(task, &CancelToken::new()).unwrap()
    };
    for protected in [&source, &tab, &mark] {
        let approved = make();
        assert_eq!(approved.overwrite_paths(), std::slice::from_ref(&output));
        let old = album.0.join("moved");
        fs::rename(protected, &old).unwrap();
        fs::copy(&old, protected).unwrap();
        assert_eq!(execute(approved), [Item::Failed(Key::BatchProtected)]);
        fs::remove_file(&old).unwrap();
    }
    let approved = make();
    fs::remove_file(&tab).unwrap();
    assert_eq!(execute(approved), [Item::Failed(Key::BatchProtected)]);
    let missing = make();
    assert!(missing.overwrite_paths().is_empty());
    assert_eq!(execute(missing), [Item::Failed(Key::BatchProtected)]);
    assert_eq!(fs::read(output).unwrap(), before);
}

#[test]
fn overwrite_keeps_other_inputs_locked_until_the_batch_finishes() {
    let album = Album::new();
    let first = album.image("a.pbm");
    let later = album.image("b.pbm");
    album.image("a.png");
    album.image("b.png");
    let mut task = job(vec![first, later.clone()]);
    task.spec.output_dir = Some(album.0.clone());
    task.spec.conflict = BatchConflictPolicy::Overwrite;
    let cancel = CancelToken::new();
    let approved = preflight(task, &cancel).unwrap();
    let moved = album.0.join("other.pbm");
    let mut done = 0;
    run(approved, &cancel, |_, item| {
        assert_eq!(item, Item::Done);
        assert!(fs::rename(&later, &moved).is_err());
        done += 1;
    });
    assert_eq!(done, 2);
    fs::rename(&later, &moved).unwrap();
}

#[test]
fn exif_fallback_warns_and_keeps_the_export() {
    use viewrs_codec::ExifPolicy;
    let album = Album::new();
    let source = album.0.join("src.png");
    let pixels = RgbaBuffer::new_filled(
        ImageSize {
            width: 3,
            height: 2,
        },
        [255; 4],
    )
    .unwrap();
    let options = ExportOptions {
        exif_policy: ExifPolicy::PreserveNormalized,
        raw_exif: Some(b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0".to_vec()),
        ..Default::default()
    };
    let cancel = CancelToken::new();
    assert!(
        export_to_path(&pixels, &source, &options, &cancel)
            .unwrap()
            .exif_preserved
    );
    let mut task = job(vec![source]);
    task.options.format = ExportFormat::Qoi;
    task.extension = "qoi";
    task.options.exif_policy = ExifPolicy::PreserveNormalized;
    assert_eq!(start(task), [Item::Warning(Key::ExifUnsupported)]);
    let result = decode_path(
        &album.0.join("viewrs-output/src.qoi"),
        &Default::default(),
        &cancel,
    )
    .unwrap();
    assert_eq!(result.size(), pixels.size());
    assert!(result.raw_exif().is_none());
}
