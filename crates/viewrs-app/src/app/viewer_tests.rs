use std::{
    fs,
    time::{Duration, Instant},
};

use super::super::tests::Album;
use super::*;

fn settle(viewer: &mut Viewer, ctx: &egui::Context) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while viewer.active_decode.is_some() || viewer.scan_cancel.is_some() {
        viewer.poll(ctx);
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
}

#[test]
fn invalid_candidates_keep_texture_title_and_cursor_until_success() {
    let album = Album::new();
    let empty = Album::new();
    let missing = album.0.join("missing");
    let bad = album.0.join("bad.txt");
    fs::write(&bad, b"unsupported text").unwrap();
    let broken = album.0.join("broken.png");
    fs::write(&broken, b"broken").unwrap();
    album.image("图10.pbm");
    let first = album.image("图2.pbm");
    let ctx = egui::Context::default();
    let mut viewer = Viewer::new(ctx.clone(), 8192).unwrap();
    viewer.open(vec![missing.clone(), empty.0.clone(), first.clone()]);
    settle(&mut viewer, &ctx);
    let texture = viewer.current_image.as_ref().unwrap().session.texture.id();
    let title = viewer.title("app");
    for (paths, error) in [
        (vec![missing], Key::Missing),
        (vec![empty.0.clone()], Key::NoImages),
        (vec![bad, first.clone()], Key::Unsupported),
        (vec![broken, first], Key::DecodeError),
    ] {
        viewer.open(paths);
        settle(&mut viewer, &ctx);
        assert_eq!(viewer.error, Some(error));
        assert_eq!(viewer.title("app"), title);
        assert_eq!(
            viewer.current_image.as_ref().unwrap().session.texture.id(),
            texture
        );
    }
    viewer.navigate(InputKey::Home);
    settle(&mut viewer, &ctx);
    assert_eq!(viewer.error, Some(Key::DecodeError));
    assert_eq!(viewer.title("app"), title);
    viewer.navigate(InputKey::ArrowRight);
    settle(&mut viewer, &ctx);
    assert_eq!(viewer.error, None);
    assert_eq!(viewer.title("app"), "图10.pbm (3/3) - app");
    viewer.shutdown();
}

#[test]
fn directory_navigation_wraps_and_repeated_keys_start_from_pending_position() {
    let album = Album::new();
    for name in ["10.pbm", "2.pbm", "1.pbm"] {
        album.image(name);
    }
    let ctx = egui::Context::default();
    let mut viewer = Viewer::new(ctx.clone(), 8192).unwrap();
    viewer.open(vec![album.0.clone()]);
    settle(&mut viewer, &ctx);
    assert_eq!(viewer.title("app"), "1.pbm (1/3) - app");
    assert_eq!(viewer.preloads.len(), 2);
    let old = viewer.preloads.clone();
    viewer.navigate(InputKey::ArrowRight);
    assert!(old.iter().all(CancelToken::is_cancelled));
    viewer.navigate(InputKey::ArrowLeft);
    assert!(viewer.active_decode.is_none());
    assert!(viewer.preloads.is_empty());
    viewer.navigate(InputKey::ArrowLeft);
    settle(&mut viewer, &ctx);
    assert_eq!(viewer.title("app"), "10.pbm (3/3) - app");
    viewer.navigate(InputKey::PageDown);
    settle(&mut viewer, &ctx);
    assert_eq!(viewer.title("app"), "1.pbm (1/3) - app");
    viewer.navigate(InputKey::ArrowRight);
    viewer.navigate(InputKey::ArrowRight);
    assert_eq!(viewer.title("app"), "1.pbm (1/3) - app");
    settle(&mut viewer, &ctx);
    assert_eq!(viewer.title("app"), "10.pbm (3/3) - app");
    viewer.navigate(InputKey::PageUp);
    settle(&mut viewer, &ctx);
    assert_eq!(viewer.title("app"), "2.pbm (2/3) - app");
    viewer.shutdown();
}

#[test]
fn stale_events_are_ignored_and_preloading_waits_for_both_results() {
    let album = Album::new();
    let path = album.image("1.pbm");
    let other = album.image("2.pbm");
    let ctx = egui::Context::default();
    for index_first in [false, true] {
        let mut viewer = Viewer::new(ctx.clone(), 8192).unwrap();
        viewer.open(vec![other.clone()]);
        let old = viewer.scan_cancel.clone().unwrap();
        let old_gen = viewer.open_gen;
        viewer.handle_open(old_gen, OpenEvent::TargetFile(other.clone()));
        let stale = viewer.decode_pool.recv_media().unwrap();
        let stale_id = stale.request_id();
        viewer.open(vec![path.clone()]);
        assert!(old.is_cancelled());
        viewer.handle_open(old_gen, OpenEvent::Failed(Key::Missing, vec![]));
        assert_eq!(viewer.error, None);
        let generation = viewer.open_gen;
        viewer.handle_open(generation, OpenEvent::TargetFile(path.clone()));
        let active = viewer.active_decode.unwrap();
        for event in [
            stale,
            MediaDecodeEvent::Cancelled {
                request_id: stale_id,
                path: other.clone(),
            },
            MediaDecodeEvent::Failed {
                request_id: stale_id,
                path: other.clone(),
                error: DecodeError::UnsupportedFormat,
            },
        ] {
            viewer.handle_decode(event);
            assert_eq!(viewer.active_decode, Some(active));
            assert_eq!(viewer.error, None);
        }
        let event = loop {
            let event = viewer.decode_pool.recv_media().unwrap();
            if event.request_id() == active {
                break event;
            }
        };
        let index = || {
            OpenEvent::Neighbors(Ok(DirectoryIndex::from_paths(
                [path.clone(), other.clone()],
                Some(&path),
            )))
        };
        if index_first {
            viewer.handle_open(generation, index());
        }
        assert!(viewer.preloads.is_empty());
        viewer.handle_decode(event);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !viewer.poll_opening(&ctx) {
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        if !index_first {
            assert!(viewer.preloads.is_empty());
            viewer.handle_open(generation, index());
        }
        assert_eq!(viewer.preloads.len(), 1);
        viewer.shutdown();
    }
}

#[test]
fn single_image_is_not_redecoded_and_device_limit_rejects_oversize_images() {
    let album = Album::new();
    let path = album.image("1.pbm");
    let ctx = egui::Context::default();
    let mut viewer = Viewer::new(ctx.clone(), 1).unwrap();
    viewer.open(vec![path]);
    settle(&mut viewer, &ctx);
    assert!(viewer.preloads.is_empty());
    viewer.navigate(InputKey::End);
    viewer.navigate(InputKey::ArrowRight);
    assert_eq!(viewer.active_decode, None);
    let oversized = album.0.join("2.pbm");
    fs::write(&oversized, b"P1\n2 1\n0 0\n").unwrap();
    viewer.open(vec![oversized]);
    settle(&mut viewer, &ctx);
    assert_eq!(viewer.error, Some(Key::TooLarge));
    assert_eq!(viewer.title("app"), "1.pbm (1/1) - app");
    viewer.shutdown();
}
