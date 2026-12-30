use super::*;
use crate::{
    media::tests::{gif, make_apng},
    tests::{Sample, animated_webp, encode, tagged},
};
use image::{ImageFormat as Format, Rgba, RgbaImage};
use std::time::Duration;
#[test]
fn rejects_empty_target() {
    assert!(matches!(
        decode_thumbnail_path(
            Path::new("unused"),
            0,
            &Default::default(),
            &CancelToken::new()
        ),
        Err(DecodeError::InvalidDimensions)
    ));
}

fn thumbnail(ext: &str, bytes: &[u8], edge: u32, limits: DecodeLimits) -> RgbaBuffer {
    let file = Sample::new(ext, bytes);
    decode_thumbnail_path(&file.0, edge, &limits, &CancelToken::new()).unwrap()
}

#[test]
fn all_static_formats_shrink_without_upscaling() {
    for (ext, format) in [
        ("jpg", Format::Jpeg),
        ("png", Format::Png),
        ("bmp", Format::Bmp),
        ("tiff", Format::Tiff),
        ("ico", Format::Ico),
        ("tga", Format::Tga),
        ("qoi", Format::Qoi),
        ("gif", Format::Gif),
        ("webp", Format::WebP),
    ] {
        let image = RgbaImage::from_pixel(6, 4, Rgba([255, 0, 0, 255]));
        let bytes = encode(image.into(), format);
        let thumb = thumbnail(ext, &bytes, 3, Default::default());
        assert_eq!(
            thumb.size(),
            ImageSize {
                width: 3,
                height: 2
            },
            "{format:?}"
        );
        assert!(
            thumb
                .as_bytes()
                .as_chunks::<4>()
                .0
                .iter()
                .all(|c| c[0] >= 250 && c[1] < 5 && c[2] < 5 && c[3] == 255)
        );
    }
    let pnm = b"P1\n2 1\n0 1\n";
    assert_eq!(
        thumbnail("pnm", pnm, 8, Default::default()).as_bytes(),
        [255, 255, 255, 255, 0, 0, 0, 255]
    );
    for (ext, bytes) in [("avif", crate::avif::SAMPLE), ("jxl", crate::jxl::SAMPLE)] {
        let thumb = thumbnail(ext, bytes, 1, Default::default());
        assert_eq!(
            thumb.size(),
            ImageSize {
                width: 1,
                height: 1
            }
        );
        assert!(thumb.as_bytes()[0] > 230 && thumb.as_bytes()[3] == 255);
    }
}

#[test]
fn svg_renders_directly_at_target_size_and_obeys_limits() {
    let bytes=br#"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="500"><rect width="1000" height="500" fill="white" fill-opacity=".5"/></svg>"#;
    let limits = DecodeLimits {
        max_alloc_bytes: 200,
        ..Default::default()
    };
    let output = thumbnail("svg", bytes, 10, limits);
    assert_eq!(
        output.size(),
        ImageSize {
            width: 10,
            height: 5
        }
    );
    assert_eq!(output.as_bytes(), [255, 255, 255, 128].repeat(50));
    let file = Sample::new("svg", bytes);
    assert!(matches!(
        decode_thumbnail_path(&file.0, 11, &limits, &CancelToken::new()),
        Err(DecodeError::LimitExceeded)
    ));
    let token = CancelToken::new();
    token.cancel();
    assert!(matches!(
        decode_thumbnail_path(&file.0, 10, &limits, &token),
        Err(DecodeError::Cancelled)
    ));
}

#[test]
fn uses_first_animation_frame_even_when_apng_has_a_separate_poster() {
    let red = RgbaImage::from_pixel(3, 2, Rgba([255, 0, 0, 255]));
    let blue = RgbaImage::from_pixel(3, 2, Rgba([0, 0, 255, 255]));
    let apng = make_apng((3, 2), 0, &[], true);
    let limits = DecodeLimits {
        max_animation_frames: 1,
        ..Default::default()
    };
    let poster = crate::decode_bytes(&apng, None, &limits, &CancelToken::new()).unwrap();
    assert_eq!(poster.rgba8(), [0, 255, 0, 255].repeat(6));
    for (ext, bytes) in [
        ("png", apng),
        ("gif", gif((3, 2), None, 2)),
        ("webp", animated_webp(&red, &blue, 0)),
    ] {
        let output = thumbnail(ext, &bytes, 2, limits);
        assert_eq!(
            output.size(),
            ImageSize {
                width: 2,
                height: 1
            }
        );
        assert_eq!(output.as_bytes(), [255, 0, 0, 255].repeat(2));
    }
}

#[test]
fn applies_exif_once_before_scaling_and_averages_visible_colors() {
    let bytes = tagged(Format::Png, Some(6));
    let output = thumbnail("png", &bytes, 2, Default::default());
    assert_eq!(
        output.size(),
        ImageSize {
            width: 1,
            height: 2
        }
    );
    assert_eq!(output.as_bytes(), [70, 70, 70, 255, 130, 130, 130, 255]);
    let mixed = RgbaImage::from_raw(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 0]).unwrap();
    assert_eq!(
        thumbnail(
            "png",
            &encode(mixed.into(), Format::Png),
            1,
            Default::default()
        )
        .as_bytes(),
        [255, 0, 0, 128]
    );
}

#[test]
fn worker_isolates_bad_missing_and_oversized_jobs() {
    let limits = DecodeLimits {
        max_width: 2,
        ..Default::default()
    };
    let pool = ThumbnailPool::new(ThumbnailPoolConfig {
        limits,
        ..Default::default()
    })
    .unwrap();
    let invalid = Sample::new("png", b"broken");
    let large = Sample::new("pbm", b"P1\n3 1\n1 1 1\n");
    let valid = Sample::new("pbm", b"P1\n2 1\n1 1\n");
    let ids = [
        invalid.0.clone(),
        invalid.0.with_extension("missing"),
        large.0.clone(),
        valid.0.clone(),
    ]
    .map(|path| pool.submit(path, 1, CancelToken::new()).unwrap());
    for (i, id) in ids.into_iter().enumerate() {
        let event = pool.recv().unwrap();
        assert_eq!(id, event.request_id);
        match i {
            0 => assert!(matches!(event.result, Err(DecodeError::DecodeFailed(_)))),
            1 => assert!(matches!(event.result, Err(DecodeError::Io { .. }))),
            2 => assert!(matches!(event.result, Err(DecodeError::LimitExceeded))),
            _ => assert_eq!(event.result.unwrap().as_bytes(), [0, 0, 0, 255]),
        }
    }
    assert_eq!(pool.cache_stats().current_bytes, 4);
}

#[test]
fn preview_survives_file_removal_and_does_not_promote_or_cross_cache_keys() {
    let file = Sample::new("pbm", b"P1\n2 1\n0 0\n");
    let path = file.0.clone();
    let other = Sample::new("pbm", b"P1\n1 1\n1\n");
    let (release, resume) = std::sync::mpsc::channel();
    let resume = Mutex::new(resume);
    let pool = ThumbnailPool::new_with_on_event(
        ThumbnailPoolConfig {
            cache_max_bytes: 12,
            ..Default::default()
        },
        Some(Arc::new(move || {
            let _ = lock(&resume).recv_timeout(Duration::from_secs(5));
        })),
    )
    .unwrap();
    pool.submit(path.clone(), 1, CancelToken::new()).unwrap();
    let first = pool.recv().unwrap().result.unwrap();
    // Pause after publishing the second result to rule out incidental lock contention.
    release.send(()).unwrap();
    pool.submit(path.clone(), 2, CancelToken::new()).unwrap();
    let second = pool.recv().unwrap().result.unwrap();
    drop(file);
    assert!(Arc::ptr_eq(&first, &pool.peek_cached(&path, 1).unwrap()));
    assert!(pool.peek_cached(&path, 3).is_none());
    assert!(pool.peek_cached(&other.0, 1).is_none());
    pool.set_decode_options(DecodeOptions { icc_enabled: false });
    assert!(pool.peek_cached(&path, 1).is_none());
    pool.set_decode_options(DecodeOptions::default());
    let busy = lock(&pool.shared.state);
    assert!(pool.peek_cached(&path, 1).is_none());
    drop(busy);
    release.send(()).unwrap();

    pool.submit(other.0.clone(), 1, CancelToken::new()).unwrap();
    pool.recv().unwrap().result.unwrap();
    assert!(pool.peek_cached(&path, 1).is_none());
    assert!(Arc::ptr_eq(&second, &pool.peek_cached(&path, 2).unwrap()));
    release.send(()).unwrap();
}

#[test]
fn independent_lru_keys_include_edge_and_stamp() {
    let pool = ThumbnailPool::new(ThumbnailPoolConfig {
        cache_max_bytes: 12,
        ..Default::default()
    })
    .unwrap();
    let sample = Sample::new("pbm", b"P1\n3 1\n0 0 0\n");
    let other = Sample::new("pbm", b"P1\n2 1\n1 1\n");
    let fetch = |file: &Sample, edge, hit| {
        pool.submit(file.0.clone(), edge, CancelToken::new())
            .unwrap();
        let event = pool.recv().unwrap();
        assert_eq!(event.from_cache, hit);
        let pixels = event.result.unwrap();
        assert!(pool.cache_stats().current_bytes <= 12);
        pixels
    };
    let a = fetch(&sample, 1, false);
    fetch(&sample, 2, false);
    assert_eq!(pool.cache_stats().current_bytes, 12);
    assert!(Arc::ptr_eq(&a, &fetch(&sample, 1, true)));
    fetch(&other, 2, false);
    fetch(&sample, 1, true);
    fetch(&sample, 2, false);
    fs::write(&sample.0, b"P1\n2 1\n1 1\n").unwrap();
    assert_eq!(
        fetch(&sample, 2, false).as_bytes(),
        [0, 0, 0, 255].repeat(2)
    );
}

#[test]
fn unconsumed_results_bound_submissions_and_late_cancellation_wins() {
    let pool = ThumbnailPool::new(Default::default()).unwrap();
    let file = Sample::new("pbm", b"P1\n1 1\n1\n");
    let token = CancelToken::new();
    for _ in 0..MAX_IN_FLIGHT {
        pool.submit(file.0.clone(), 1, token.clone()).unwrap();
    }
    let (state, wait) = pool
        .shared
        .available
        .wait_timeout_while(lock(&pool.shared.state), Duration::from_secs(5), |state| {
            state.results.len() != MAX_IN_FLIGHT
        })
        .unwrap();
    assert!(!wait.timed_out());
    drop(state);
    assert_eq!(
        pool.submit(file.0.clone(), 1, token.clone()),
        Err(ThumbnailSubmitError::Full)
    );
    token.cancel();
    assert!(matches!(
        pool.try_recv().unwrap().result,
        Err(DecodeError::Cancelled)
    ));
    pool.submit(file.0.clone(), 1, token).unwrap();
    pool.shutdown();
    for _ in 0..MAX_IN_FLIGHT {
        assert!(matches!(
            pool.recv().unwrap().result,
            Err(DecodeError::Cancelled)
        ));
    }
    assert!(pool.recv().is_none());
    assert_eq!(
        pool.submit(file.0.clone(), 1, CancelToken::new()),
        Err(ThumbnailSubmitError::ShutDown)
    );
    pool.shutdown();
}

#[test]
fn drop_joins_worker_with_pending_jobs() {
    let pool = ThumbnailPool::new(Default::default()).unwrap();
    let weak = Arc::downgrade(&pool.shared);
    let file = Sample::new("pbm", b"P1\n1 1\n1\n");
    for _ in 0..MAX_IN_FLIGHT {
        pool.submit(file.0.clone(), 1, CancelToken::new()).unwrap();
    }
    drop(pool);
    assert!(weak.upgrade().is_none());
}

#[test]
fn callback_can_collect_published_result_and_stop_worker() {
    let sample = Sample::new("pbm", b"P1\n1 1\n0\n");
    let weak = Arc::new(Mutex::new(std::sync::Weak::<ThumbnailPool>::new()));
    let callback_pool = weak.clone();
    let (send, receive) = std::sync::mpsc::channel();
    let pool = Arc::new(
        ThumbnailPool::new_with_on_event(
            Default::default(),
            Some(Arc::new(move || {
                let pool = lock(&callback_pool).upgrade().unwrap();
                let event = pool.try_recv();
                pool.shutdown();
                send.send(event).unwrap();
            })),
        )
        .unwrap(),
    );
    *lock(&weak) = Arc::downgrade(&pool);
    let id = pool
        .submit(sample.0.clone(), 1, CancelToken::new())
        .unwrap();
    let event = receive
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap();
    assert_eq!(event.request_id, id);
    assert!(event.result.is_ok());
    pool.shutdown();
    assert!(pool.recv().is_none());
}

#[test]
fn thumbnail_cache_keeps_icc_modes_separate() {
    let file = Sample::new("png", &crate::icc::tests::icc_png());
    let pool = ThumbnailPool::new(Default::default()).unwrap();
    for (icc_enabled, hit) in [(true, false), (false, false), (true, true), (false, true)] {
        pool.set_decode_options(DecodeOptions { icc_enabled });
        pool.submit(file.0.clone(), 1, CancelToken::new()).unwrap();
        let event = pool.recv().unwrap();
        assert_eq!(event.from_cache, hit);
        assert_eq!(
            event.result.unwrap().as_bytes() == [180, 90, 60, 127],
            !icc_enabled
        );
    }
    assert_eq!(pool.cache_stats().current_bytes, 8);
}
