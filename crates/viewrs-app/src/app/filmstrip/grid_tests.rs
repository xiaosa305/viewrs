use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};

use super::*;
use crate::app::{gallery::Gallery, tests::Album};

#[test]
fn two_thousand_files_queue_only_visible_and_two_rows_on_either_side() {
    let dir = DirectoryIndex::from_paths(
        (0..2000).map(|i| PathBuf::from(format!("missing/{i}.png"))),
        None,
    );
    let ctx = egui::Context::default();
    let mut strip = Filmstrip::new(ctx.clone()).unwrap();
    strip.update_grid(&ctx, &dir, 1, 400..416, 4);
    let mut indices: Vec<_> = strip.pending.values().map(|(index, _)| *index).collect();
    indices.sort_unstable();
    assert_eq!(indices, (392..424).collect::<Vec<_>>());
    let old: Vec<_> = strip
        .pending
        .values()
        .map(|(_, cancel)| cancel.clone())
        .collect();
    strip.update_grid(&ctx, &dir, 1, 1600..1616, 4);
    assert!(old.iter().all(CancelToken::is_cancelled));
    assert_eq!(strip.pending.len(), 32);
    assert!(
        strip
            .pending
            .values()
            .all(|(index, _)| (1592..1624).contains(index))
    );
    let next: Vec<_> = strip
        .pending
        .values()
        .map(|(_, cancel)| cancel.clone())
        .collect();
    strip.update_grid(&ctx, &dir, 2, 1600..1616, 4);
    assert!(next.iter().all(CancelToken::is_cancelled));
    assert!(strip.failed.is_empty());
    let current: Vec<_> = strip
        .pending
        .values()
        .map(|(_, cancel)| cancel.clone())
        .collect();
    let mut gallery = Gallery::default();
    gallery.open = true;
    gallery.close(&mut strip);
    assert!(!gallery.open && strip.pending.is_empty());
    assert!(current.iter().all(CancelToken::is_cancelled));
}

#[test]
fn real_grid_requests_are_bounded_and_release_gpu_handles_on_change_and_exit() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut bytes = b"P4\n320 1\n".to_vec();
    bytes.resize(bytes.len() + 40, 0);
    let dir = DirectoryIndex::from_paths(
        (0..208).map(|i| {
            let path = album.0.join(format!("{i}.pbm"));
            fs::write(&path, &bytes).unwrap();
            path
        }),
        None,
    );
    let mut strip = Filmstrip::new(ctx.clone()).unwrap();
    assert_eq!(strip.pool.cache_stats().max_bytes, 64 * 1024 * 1024);
    let deadline = Instant::now() + Duration::from_secs(10);
    strip.update_grid(&ctx, &dir, 1, 32..128, 16);
    assert_eq!(strip.pending.len(), 64);
    for first in [0, 48] {
        loop {
            strip.update_grid(&ctx, &dir, 1, (first + 32)..(first + 128), 16);
            assert!(strip.pending.len() <= 64);
            assert!(strip.textures.0.len() <= GRID_TEXTURE_CAPACITY);
            assert!(strip.failed.is_empty());
            if (first..first + 160).all(|i| strip.texture(i).is_some()) {
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(strip.texture(first).unwrap().resolution(), [256, 1]);
        assert_eq!(strip.textures.0.len(), GRID_TEXTURE_CAPACITY);
    }
    assert!(strip.texture(0).is_none());
    let previous: Vec<_> = strip.textures.0.iter().map(|(_, t)| t.id()).collect();
    strip.update_grid(&ctx, &dir, 2, 0..4, 4);
    assert!(
        previous
            .iter()
            .all(|id| ctx.tex_manager().read().meta(*id).is_none())
    );
    while strip.texture(0).is_none() {
        strip.update_grid(&ctx, &dir, 2, 0..4, 4);
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    let id = strip.texture(0).unwrap().id();
    Gallery::default().close(&mut strip);
    assert!(ctx.tex_manager().read().meta(id).is_none());
    assert!(strip.pending.is_empty() && strip.textures.0.is_empty());
}

#[test]
fn switching_and_closing_tabs_releases_the_live_grid() {
    use crate::app::{
        PendingAction,
        tests::{frame, loaded_app, settle_workspace},
    };

    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded_app(&ctx, &album);
    let first = app.viewer.tabs.active().unwrap();
    app.request(&ctx, PendingAction::NewTab(album.0.join("2.pbm")));
    settle_workspace(&ctx, &mut app);
    let second = app.viewer.tabs.active().unwrap();
    assert_ne!(first, second);
    for action in [
        PendingAction::Activate(first),
        PendingAction::CloseTab(first),
    ] {
        app.gallery.open = true;
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.filmstrip.texture(0).is_none() {
            frame(&ctx, &mut app, None, false);
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        let id = app.filmstrip.texture(0).unwrap().id();
        app.request(&ctx, action);
        assert!(!app.gallery.open);
        assert!(app.filmstrip.pending.is_empty() && app.filmstrip.textures.0.is_empty());
        assert!(ctx.tex_manager().read().meta(id).is_none());
        settle_workspace(&ctx, &mut app);
    }
    assert_eq!(app.viewer.tabs.active(), Some(second));
}

#[test]
fn icc_change_drops_grid_work_and_replacement_pool_inherits_the_mode() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let path = album.image("1.pbm");
    let dir = DirectoryIndex::from_paths([path.clone()], Some(&path));
    let mut app = crate::app::tests::loaded_media(&ctx, path.clone());
    let read = |strip: &Filmstrip| {
        let request = strip
            .pool
            .submit(path.clone(), 256, CancelToken::new())
            .unwrap();
        loop {
            let event = strip.pool.recv().unwrap();
            if event.request_id == request {
                assert!(event.result.is_ok());
                return event.from_cache;
            }
        }
    };
    assert!(!read(&app.filmstrip));
    app.filmstrip.update_grid(&ctx, &dir, 1, 0..1, 1);
    let token = app.filmstrip.pending.values().next().unwrap().1.clone();
    let old = app.session().unwrap().source.media.clone();
    let texture = app.session().unwrap().texture.id();
    app.config.icc_enabled = false;
    app.sync_icc(&ctx);
    assert!(token.is_cancelled() && app.filmstrip.pending.is_empty());
    assert!(app.session().is_none() && app.viewer.loading());
    assert!(ctx.tex_manager().read().meta(texture).is_none());
    crate::app::tests::settle_workspace(&ctx, &mut app);
    assert!(!Arc::ptr_eq(&old, &app.session().unwrap().source.media));
    assert_eq!(
        app.viewer.current_image.as_ref().unwrap().profile_label(),
        Key::IccOff
    );

    assert!(!read(&app.filmstrip));
    assert!(read(&app.filmstrip));
    app.filmstrip
        .pool
        .set_decode_options(DecodeOptions::default());
    assert!(read(&app.filmstrip));
    app.filmstrip.reset_pool(&ctx).unwrap();
    crate::app::tests::settle_workspace(&ctx, &mut app);
    assert!(!read(&app.filmstrip));
    app.filmstrip
        .pool
        .set_decode_options(DecodeOptions::default());
    assert!(!read(&app.filmstrip));
}
