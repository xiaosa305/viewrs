use std::{
    sync::{Barrier, Weak, mpsc},
    time::Duration,
};

use super::*;
use crate::tests::Sample;

const WAIT: Duration = Duration::from_secs(5);
const WHITE: &[u8] = b"P1\n1 1\n0\n";

fn config() -> DecodePoolConfig {
    DecodePoolConfig {
        worker_count: 0,
        ..Default::default()
    }
}

fn pause_after_decode(pool: &DecodePool) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
    let (started, entered) = mpsc::channel();
    let (release, resume) = mpsc::channel();
    let resume = Mutex::new(resume);
    *lock(&pool.shared.after_decode) = Some(Arc::new(move || {
        started.send(()).unwrap();
        lock(&resume).recv_timeout(WAIT).unwrap();
    }));
    (entered, release)
}

#[test]
fn current_media_overtakes_queued_preloads_without_reordering_them() {
    let file = Sample::new("pbm", WHITE);
    let pool = DecodePool::new(config()).unwrap();
    let (entered, release) = pause_after_decode(&pool);
    let running = pool.submit_media(file.0.clone(), CancelToken::new());
    entered.recv_timeout(WAIT).unwrap();
    let first = pool.submit_media(file.0.clone(), CancelToken::new());
    let second = pool.submit_media(file.0.clone(), CancelToken::new());
    let current = pool.request_current_media(file.0.clone());
    *lock(&pool.shared.after_decode) = None;
    release.send(()).unwrap();
    for id in [running, current, first, second] {
        assert!(matches!(
            pool.recv_media(),
            Some(MediaDecodeEvent::Ready { request_id, .. }) if request_id == id
        ));
    }
}

#[test]
fn media_hint_requires_matching_kind_and_icc_and_worker_rechecks_stamp() {
    let file = Sample::new("pbm", WHITE);
    let poster = Sample::new("pbm", WHITE);
    let pool = DecodePool::new(config()).unwrap();
    pool.submit(poster.0.clone(), CancelToken::new());
    assert!(matches!(pool.recv(), Some(DecodeEvent::Ready { .. })));
    pool.submit_media(file.0.clone(), CancelToken::new());
    assert!(matches!(
        pool.recv_media(),
        Some(MediaDecodeEvent::Ready { .. })
    ));

    // Keep the worker away from the mutex while checking the nonblocking hint.
    let blocker = Sample::new("pbm", WHITE);
    let (entered, release) = pause_after_decode(&pool);
    pool.submit(blocker.0.clone(), CancelToken::new());
    entered.recv_timeout(WAIT).unwrap();
    fs::write(&file.0, b"P1\n2 1\n1 1\n").unwrap();
    assert!(!pool.has_cached_media(&poster.0));
    assert!(pool.has_cached_media(&file.0));
    let busy = lock(&pool.shared.state);
    assert!(!pool.has_cached_media(&file.0));
    drop(busy);
    pool.set_decode_options(DecodeOptions { icc_enabled: false });
    assert!(!pool.has_cached_media(&file.0));
    pool.set_decode_options(DecodeOptions::default());
    pool.request_current_media(file.0.clone());
    *lock(&pool.shared.after_decode) = None;
    release.send(()).unwrap();
    let Some(MediaDecodeEvent::Ready {
        media,
        from_cache: false,
        ..
    }) = pool.recv_media()
    else {
        panic!("a changed file must be decoded again");
    };
    assert!(matches!(media.as_ref(), DecodedMedia::Static(image) if image.width() == 2));
}

#[test]
fn quick_switch_skips_pending_and_filters_late_and_general_events() {
    let first = Sample::new("pbm", WHITE);
    let latest = Sample::new("pbm", b"P1\n1 1\n1\n");
    let (send, wake) = mpsc::channel();
    let pool = DecodePool::new(DecodePoolConfig {
        on_event: Some(Arc::new(move || send.send(()).unwrap())),
        ..config()
    })
    .unwrap();
    let (entered, release) = pause_after_decode(&pool);
    let old = pool.request_current(first.0.clone());
    entered.recv_timeout(WAIT).unwrap();
    let queued = pool.request_current(first.0.clone());
    let current = pool.request_current(latest.0.clone());
    assert!(old < queued && queued < current);
    assert!(
        matches!(pool.try_recv(), Some(DecodeEvent::Cancelled { request_id, .. }) if request_id == queued)
    );
    assert!(
        lock(&pool.shared.state)
            .pending
            .iter()
            .all(|job| job.request_id != queued)
    );
    let cancelled = CancelToken::new();
    cancelled.cancel();
    pool.submit(first.0.clone(), cancelled);
    assert_eq!(pool.active_request_id(), Some(current));
    *lock(&pool.shared.after_decode) = None;
    release.send(()).unwrap();
    for _ in 0..4 {
        wake.recv_timeout(WAIT).unwrap();
    }
    assert!(
        matches!(pool.try_recv_current(), Some(DecodeEvent::Ready { request_id, image, .. })
        if request_id == current && image.rgba8() == [0,0,0,255])
    );
    assert!(pool.try_recv_current().is_none());
    assert!(pool.try_recv().is_none());
    assert_eq!(pool.cache_stats().entry_count, 1);
}

#[test]
fn callback_sees_published_events_and_file_changes_invalidate_cache() {
    let sample = Sample::new("pbm", WHITE);
    let weak = Arc::new(Mutex::new(Weak::<DecodePool>::new()));
    let callback_pool = weak.clone();
    let (send, receive) = mpsc::channel();
    let pool = Arc::new(
        DecodePool::new(DecodePoolConfig {
            on_event: Some(Arc::new(move || {
                let pool = lock(&callback_pool).upgrade().unwrap();
                send.send(pool.try_recv_current()).unwrap();
            })),
            ..config()
        })
        .unwrap(),
    );
    *lock(&weak) = Arc::downgrade(&pool);
    for (hit, width) in [(false, 1), (true, 1), (false, 2)] {
        if width == 2 {
            fs::write(&sample.0, b"P1\n2 1\n1 1\n").unwrap();
        }
        let id = pool.request_current(sample.0.clone());
        assert!(matches!(receive.recv_timeout(WAIT).unwrap(),
            Some(DecodeEvent::Ready { request_id, from_cache, image, .. })
            if request_id == id && from_cache == hit && image.width() == width));
    }
    assert_eq!(pool.cache_stats().current_bytes, 8);
    let id = pool.request_current(sample.0.with_extension("missing"));
    assert!(matches!(receive.recv_timeout(WAIT).unwrap(),
        Some(DecodeEvent::Failed { request_id, error: DecodeError::Io { path: Some(_), .. }, .. }) if request_id == id));
    pool.set_cache_max_bytes(0);
    assert_eq!(pool.cache_stats().entry_count, 0);
}

#[test]
fn changed_during_decode_or_cancelled_never_enters_cache() {
    let sample = Sample::new("pbm", WHITE);
    let pool = DecodePool::new(config()).unwrap();
    let token = CancelToken::new();
    token.cancel();
    let id = pool.submit(sample.0.clone(), token);
    assert!(
        matches!(pool.recv(), Some(DecodeEvent::Cancelled { request_id, .. }) if request_id == id)
    );
    assert_eq!(pool.cache_stats().current_bytes, 0);
    let (entered, release) = pause_after_decode(&pool);
    pool.submit(sample.0.clone(), CancelToken::new());
    entered.recv_timeout(WAIT).unwrap();
    fs::write(&sample.0, b"P1\n2 1\n0 0\n").unwrap();
    release.send(()).unwrap();
    assert!(matches!(
        pool.recv(),
        Some(DecodeEvent::Ready {
            from_cache: false,
            ..
        })
    ));
    assert_eq!(pool.cache_stats().current_bytes, 0);
}

#[test]
fn shutdown_unblocks_receiver_and_later_rejections_are_readable() {
    let pool = Arc::new(DecodePool::new(config()).unwrap());
    let reader = pool.clone();
    let (send, receive) = mpsc::channel();
    let thread = thread::spawn(move || send.send(reader.recv()).unwrap());
    pool.shutdown();
    assert!(receive.recv_timeout(WAIT).unwrap().is_none());
    thread.join().unwrap();
    let first = pool.submit("a".into(), CancelToken::new());
    let second = pool.request_current("b".into());
    assert!(first < second);
    for id in [first, second] {
        assert!(
            matches!(pool.recv(), Some(DecodeEvent::Failed {request_id,error:DecodeError::PoolShutDown,..}) if request_id == id)
        );
    }
    assert!(pool.recv().is_none());
    assert!(lock(&pool.workers).is_empty());
}

#[test]
fn drop_cancels_queued_and_running_then_joins() {
    let sample = Sample::new("pbm", WHITE);
    let (send, events) = mpsc::channel();
    let pool = DecodePool::new(DecodePoolConfig {
        on_event: Some(Arc::new(move || send.send(()).unwrap())),
        ..config()
    })
    .unwrap();
    let (entered, release) = pause_after_decode(&pool);
    let running = CancelToken::new();
    let queued = CancelToken::new();
    pool.submit(sample.0.clone(), running.clone());
    entered.recv_timeout(WAIT).unwrap();
    pool.submit(sample.0.clone(), queued.clone());
    let weak = Arc::downgrade(&pool.shared);
    let (done, finished) = mpsc::channel();
    let dropping = thread::spawn(move || {
        drop(pool);
        done.send(()).unwrap();
    });
    events.recv_timeout(WAIT).unwrap();
    assert!(running.is_cancelled() && queued.is_cancelled());
    release.send(()).unwrap();
    finished.recv_timeout(WAIT).unwrap();
    dropping.join().unwrap();
    assert!(weak.upgrade().is_none());
}

#[test]
fn concurrent_callback_shutdown_avoids_self_and_mutual_join() {
    let sample = Sample::new("pbm", WHITE);
    let weak = Arc::new(Mutex::new(Weak::<DecodePool>::new()));
    let callback_pool = weak.clone();
    let barrier = Barrier::new(2);
    let (send, receive) = mpsc::channel();
    let pool = Arc::new(
        DecodePool::new(DecodePoolConfig {
            worker_count: 2,
            on_event: Some(Arc::new(move || {
                let pool = lock(&callback_pool).upgrade().unwrap();
                let result = pool.try_recv();
                barrier.wait();
                pool.shutdown();
                send.send(result).unwrap();
            })),
            ..config()
        })
        .unwrap(),
    );
    *lock(&weak) = Arc::downgrade(&pool);
    for _ in 0..2 {
        pool.submit(sample.0.clone(), CancelToken::new());
    }
    for _ in 0..2 {
        assert!(matches!(
            receive.recv_timeout(WAIT).unwrap(),
            Some(DecodeEvent::Ready { .. })
        ));
    }
    assert!(pool.recv().is_none());
    assert_eq!(lock(&pool.workers).len(), 2);
    pool.shutdown();
    assert!(lock(&pool.workers).is_empty());
}

#[test]
fn concurrent_external_shutdown_waits_for_worker_exit() {
    let sample = Sample::new("pbm", WHITE);
    let pool = Arc::new(DecodePool::new(config()).unwrap());
    let (entered, release) = pause_after_decode(&pool);
    pool.request_current(sample.0.clone());
    entered.recv_timeout(WAIT).unwrap();
    let (done, finished) = mpsc::channel();
    let mut closers = Vec::new();
    for _ in 0..2 {
        let pool = pool.clone();
        let done = done.clone();
        closers.push(thread::spawn(move || {
            pool.shutdown();
            done.send(lock(&pool.shared.results).1).unwrap();
        }));
    }
    // 确认回收线程已取得句柄锁并等待被钩子拦住的工作线程。
    let deadline = std::time::Instant::now() + WAIT;
    while pool.workers.try_lock().is_ok() {
        assert!(std::time::Instant::now() < deadline);
        thread::yield_now();
    }
    assert!(finished.try_recv().is_err());
    release.send(()).unwrap();
    for closer in closers {
        assert!(finished.recv_timeout(WAIT).unwrap());
        closer.join().unwrap();
    }
    assert!(matches!(pool.recv(), Some(DecodeEvent::Cancelled { .. })));
    assert!(pool.recv().is_none());
}

#[test]
fn media_uses_full_animation_cache_and_separate_events() {
    let file = Sample::new("gif", &crate::media::tests::gif((3, 2), None, 2));
    let pool = DecodePool::new(config()).unwrap();
    let first = pool.submit(file.0.clone(), CancelToken::new());
    let preload = pool.submit_media(file.0.clone(), CancelToken::new());
    let Some(MediaDecodeEvent::Ready {
        request_id,
        media,
        from_cache: false,
        ..
    }) = pool.recv_media()
    else {
        panic!("first-frame cache must not satisfy media requests")
    };
    assert_eq!(preload, request_id);
    assert!(matches!(media.as_ref(), DecodedMedia::Animated(a) if a.frames.len()==2));
    assert!(
        matches!(pool.try_recv(), Some(DecodeEvent::Ready {request_id, ..}) if request_id == first)
    );
    let id = pool.request_current_media(file.0.clone());
    let event = pool.recv_media().unwrap();
    assert_eq!(event.request_id(), id);
    assert!(
        matches!(event, MediaDecodeEvent::Ready {media: hit, from_cache:true, ..} if Arc::ptr_eq(&hit, &media))
    );
    assert_eq!(pool.cache_stats().current_bytes, media.byte_size());
}

#[test]
fn switching_and_cancelling_current_routes_both_queued_and_running_media() {
    let file = Sample::new("pbm", WHITE);
    let pool = DecodePool::new(config()).unwrap();
    let (entered, release) = pause_after_decode(&pool);
    let running = pool.request_current_media(file.0.clone());
    entered.recv_timeout(WAIT).unwrap();
    let queued = pool.request_current_media(file.0.clone());
    let image = pool.request_current(file.0.clone());
    assert_eq!(pool.active_request_id(), Some(image));
    assert!(
        matches!(pool.try_recv_media(),Some(MediaDecodeEvent::Cancelled {request_id,..}) if request_id==queued)
    );
    let latest = pool.request_current_media(file.0.clone());
    assert!(
        matches!(pool.try_recv(),Some(DecodeEvent::Cancelled {request_id,..}) if request_id==image)
    );
    pool.cancel_current();
    assert_eq!(pool.active_request_id(), None);
    release.send(()).unwrap();
    for id in [running, latest] {
        assert!(
            matches!(pool.recv_media(),Some(MediaDecodeEvent::Cancelled {request_id,..}) if request_id==id)
        );
    }
    assert_eq!(pool.cache_stats().entry_count, 0);
}

#[test]
fn media_shutdown_wakes_receiver_and_routes_rejections() {
    let pool = Arc::new(DecodePool::new(config()).unwrap());
    let reader = pool.clone();
    let (send, receive) = mpsc::channel();
    let thread = thread::spawn(move || send.send(reader.recv_media()).unwrap());
    pool.shutdown();
    assert!(receive.recv_timeout(WAIT).unwrap().is_none());
    thread.join().unwrap();
    let id = pool.submit_media("missing".into(), CancelToken::new());
    assert!(
        matches!(pool.recv_media(), Some(MediaDecodeEvent::Failed {request_id,error:DecodeError::PoolShutDown,..}) if request_id==id)
    );
    assert!(pool.recv_media().is_none());
    assert!(pool.recv().is_none());
}

#[test]
fn running_and_pending_images_keep_their_icc_mode() {
    let file = Sample::new("png", &crate::icc::tests::icc_png());
    for first in [true, false] {
        let pool = DecodePool::new(config()).unwrap();
        let (entered, release) = pause_after_decode(&pool);
        pool.set_decode_options(DecodeOptions { icc_enabled: first });
        pool.submit(file.0.clone(), CancelToken::new());
        entered.recv_timeout(WAIT).unwrap();
        pool.submit(file.0.clone(), CancelToken::new());
        pool.set_decode_options(DecodeOptions {
            icc_enabled: !first,
        });
        pool.submit(file.0.clone(), CancelToken::new());
        *lock(&pool.shared.after_decode) = None;
        release.send(()).unwrap();

        let receive = |enabled: bool, hit: bool| {
            let Some(DecodeEvent::Ready {
                image, from_cache, ..
            }) = pool.recv()
            else {
                panic!("expected a decoded image");
            };
            assert_eq!(from_cache, hit);
            assert_eq!(
                image.icc_status() == crate::ColorProfileStatus::ConvertedToSrgb,
                enabled
            );
            assert_eq!(image.rgba8() == [180, 90, 60, 127], !enabled);
        };
        receive(first, false);
        receive(first, true);
        receive(!first, false);
        pool.set_decode_options(DecodeOptions { icc_enabled: first });
        pool.request_current(file.0.clone());
        receive(first, true);
        assert_eq!(pool.cache_stats().current_bytes, 8);
    }
}

#[test]
fn media_and_static_cache_entries_share_the_budget_across_icc_modes() {
    let file = Sample::new("png", &crate::icc::tests::icc_png());
    let pool = DecodePool::new(config()).unwrap();
    for (icc_enabled, hit) in [(false, false), (true, false), (false, true), (true, true)] {
        pool.set_decode_options(DecodeOptions { icc_enabled });
        pool.request_current_media(file.0.clone());
        let Some(MediaDecodeEvent::Ready {
            media, from_cache, ..
        }) = pool.recv_media()
        else {
            panic!("expected decoded media");
        };
        let DecodedMedia::Static(image) = media.as_ref() else {
            panic!("expected static PNG");
        };
        assert_eq!(from_cache, hit);
        assert_eq!(image.rgba8() == [180, 90, 60, 127], !icc_enabled);
    }
    pool.set_cache_max_bytes(4);
    let stamp = file_stamp(&file.0);
    let cache = &mut lock(&pool.shared.state).cache;
    assert_eq!(cache.stats().current_bytes, 4);
    assert!(
        cache
            .get_with_options(&file.0, stamp, DecodeOptions { icc_enabled: false })
            .is_none()
    );
    assert_eq!(
        cache.get(&file.0, stamp).unwrap().icc_status(),
        crate::ColorProfileStatus::ConvertedToSrgb
    );
}
