use std::{
    fs,
    time::{Duration, Instant},
};

use super::super::{
    Viewrs,
    tests::{Album, edited_app, loaded_app, settle_workspace},
};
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

fn raw_frame(
    ctx: &egui::Context,
    app: &mut Viewrs,
    time: f64,
    key: Option<(InputKey, bool)>,
) -> egui::FullOutput {
    let input = egui::RawInput {
        time: Some(time),
        screen_rect: Some(egui::Rect::from_min_size(
            Default::default(),
            egui::vec2(920., 680.),
        )),
        events: key
            .into_iter()
            .map(|(key, pressed)| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Default::default(),
            })
            .chain(
                app.inspector
                    .picking
                    .then(|| egui::Event::PointerMoved(app.canvas_rect.center())),
            )
            .collect(),
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.show(ui));
    output.textures_delta.clear();
    output
}

fn cold_album(ctx: &egui::Context, album: &Album) -> Viewrs {
    let mut app = loaded_app(ctx, album);
    app.viewer.cancel_pending();
    app.viewer.decode_pool = DecodePool::new(DecodePoolConfig {
        cache_max_bytes: 0,
        ..Default::default()
    })
    .unwrap();
    let image = app.viewer.current_image.as_mut().unwrap();
    image.directory = Some(DirectoryIndex::from_paths(
        (1..=30).map(|i| album.image(&format!("{i}.pbm"))),
        Some(&image.path),
    ));
    app
}

#[test]
fn raw_hold_advances_at_30hz_without_intermediate_decodes_then_settles() {
    for key in [InputKey::ArrowRight, InputKey::PageDown, InputKey::J] {
        let ctx = egui::Context::default();
        let album = Album::new();
        let mut app = cold_album(&ctx, &album);
        if key == InputKey::J {
            app.config
                .input
                .rebind(
                    viewrs_core::BindableAction::Next,
                    super::super::settings::chord(key, egui::Modifiers::NONE).unwrap(),
                )
                .unwrap();
        }
        let start = ctx.input(|i| i.time) + 1.;
        for tick in 0..=30 {
            let now = start + f64::from(tick) / 30.;
            let output = raw_frame(&ctx, &mut app, now, Some((key, true)));
            let expected = 1 + tick as usize * 1000 / 30 / 80;
            assert!(
                app.last_title
                    .starts_with(&format!("{}.pbm ({}/30)", expected + 1, expected + 1)),
                "{key:?} {tick} {}",
                app.last_title
            );
            if tick >= 3 {
                for label in [
                    format!("{}.pbm", expected + 1),
                    format!("{} / 30", expected + 1),
                ] {
                    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,egui::Shape::Text(t) if t.galley.text()==label)),"{label}");
                }
                assert_eq!(app.viewer.pending_position, Some(expected));
                assert!(app.viewer.active_decode.is_none());
                assert_eq!(app.viewer.decode_after, Some(frame_time(&ctx) + QUIET));
            } else {
                assert!(app.viewer.decode_after.is_none());
            }
        }
        raw_frame(&ctx, &mut app, start + 1.049, Some((key, false)));
        assert!(app.viewer.active_decode.is_none());
        assert_eq!(app.viewer.pending_position, Some(13));
        raw_frame(&ctx, &mut app, start + 1.050, None);
        assert!(app.viewer.decode_after.is_none());
        settle_workspace(&ctx, &mut app);
        assert_eq!(
            app.viewer.current_image.as_ref().unwrap().path,
            album.0.join("14.pbm")
        );
        assert_eq!(app.viewer.preload_offsets(), &[1, 2, 3, -1]);
        assert_eq!(app.viewer.preloads.len(), 4);
    }
}

#[test]
fn dirty_hold_freezes_even_for_open_tab_and_cancel_silences_repeats() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = edited_app(&ctx, &album);
    let first = app.viewer.tabs.active().unwrap();
    app.request(&ctx, PendingAction::NewTab(album.0.join("2.pbm")));
    settle_workspace(&ctx, &mut app);
    let second = app.viewer.tabs.active().unwrap();
    app.request(&ctx, PendingAction::Activate(first));
    settle_workspace(&ctx, &mut app);
    assert!(app.dirty());
    let start = ctx.input(|i| i.time) + 1.;
    let held = Some((InputKey::ArrowLeft, true));
    for tick in 0..=12 {
        raw_frame(&ctx, &mut app, start + f64::from(tick) / 30., held);
        assert_eq!(app.viewer.tabs.active(), Some(first));
        assert!(matches!(
            app.pending,
            Some(PendingAction::Keyboard(InputKey::ArrowLeft, false))
        ));
        assert!(app.viewer.pending_position.is_none() && !app.viewer.loading());
    }
    raw_frame(&ctx, &mut app, start + 0.5, Some((InputKey::Escape, true)));
    raw_frame(&ctx, &mut app, start + 0.6, held);
    assert!(app.pending.is_none() && app.dirty());
    raw_frame(
        &ctx,
        &mut app,
        start + 0.7,
        Some((InputKey::ArrowLeft, false)),
    );
    raw_frame(&ctx, &mut app, start + 0.8, held);
    let original = app.session().unwrap().original.id();
    app.discard_pending(&ctx);
    assert_eq!(app.viewer.tabs.active(), Some(second));
    assert_eq!(app.viewer.transition.as_ref().unwrap().id(), original);
    assert!(app.session().is_none());
    app.sync_title(&ctx);
    assert!(app.last_title.starts_with("2.pbm (2/2)"));
    settle_workspace(&ctx, &mut app);
    assert!(app.viewer.transition.is_none());
    assert_eq!(app.viewer.preload_offsets(), &[-1, -2, -3, 1]);
    assert_eq!(app.viewer.preloads.len(), 1);
}

#[test]
fn cold_thumbnail_is_read_only_until_raster_and_failure_keeps_original() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = cold_album(&ctx, &album);
    let original = app.session().unwrap().texture.id();
    app.toggle_picker(&ctx);
    let start = ctx.input(|i| i.time);
    raw_frame(&ctx, &mut app, start + 0.01, None);
    let canvas = app.canvas_rect;
    let control = raw_frame(&ctx, &mut app, start + 0.02, None);
    assert_eq!(
        control.platform_output.cursor_icon,
        egui::CursorIcon::Crosshair
    );
    let target = album.0.join("3.pbm");
    let mut bytes = b"P4\n512 1\n".to_vec();
    bytes.resize(bytes.len() + 64, 0);
    fs::write(&target, bytes).unwrap();
    let end = Instant::now() + Duration::from_secs(5);
    while (0..5).any(|i| app.filmstrip.texture(i).is_none()) {
        app.filmstrip.update_grid(
            &ctx,
            app.viewer.directory().unwrap(),
            app.viewer.directory_gen,
            2..3,
            1,
        );
        assert!(Instant::now() < end);
    }
    // A nonblocking cache probe can miss while the worker still holds its lock.
    while app.viewer.transition.is_none() {
        assert!(Instant::now() < end);
        std::thread::yield_now();
        app.viewer
            .keyboard_select(&ctx, &app.filmstrip, 2, InputKey::ArrowRight, true);
    }
    let preview = app.viewer.transition.as_ref().unwrap();
    assert_eq!(preview.resolution(), [256, 1]);
    let id = preview.id();
    assert_ne!(id, original);
    assert_eq!(app.session().unwrap().texture.id(), original);
    assert!(!app.editable() && app.viewer.active_decode.is_none());
    app.edit(
        &ctx,
        super::super::EditRequest::Flip(viewrs_edit::FlipAxis::Horizontal),
    );
    assert!(!app.session().unwrap().worker.busy());
    let now = ctx.input(|i| i.time);
    let output = raw_frame(&ctx, &mut app, now + 0.049, None);
    assert_eq!(app.canvas_rect, canvas);
    assert!(app.inspector.picking);
    assert_ne!(
        output.platform_output.cursor_icon,
        egui::CursorIcon::Crosshair
    );
    assert!(
        output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape,egui::Shape::Mesh(mesh) if mesh.texture_id==id))
    );
    assert!(app.viewer.active_decode.is_none());
    raw_frame(&ctx, &mut app, now + 0.050, None);
    settle_workspace(&ctx, &mut app);
    assert!(app.editable() && app.viewer.transition.is_none());
    assert_eq!(app.session().unwrap().texture.resolution(), [512, 1]);
    let original = app.session().unwrap().texture.id();
    let title = app.last_title.clone();
    fs::remove_file(album.0.join("8.pbm")).unwrap();
    app.viewer
        .keyboard_select(&ctx, &app.filmstrip, 7, InputKey::ArrowRight, true);
    assert!(app.viewer.transition.is_none());
    assert_eq!(app.session().unwrap().texture.id(), original);
    assert!(app.viewer.title("app").starts_with("8.pbm (8/30)"));
    settle_workspace(&ctx, &mut app);
    assert_eq!(app.viewer.error, Some(Key::Missing));
    assert_eq!(app.last_title, title);
    assert_eq!(app.session().unwrap().texture.id(), original);
}

#[test]
fn cached_repeat_skips_delay_and_spinner_tracks_active_request_only() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded_app(&ctx, &album);
    let end = Instant::now() + Duration::from_secs(5);
    while !app
        .viewer
        .decode_pool
        .has_cached_media(&album.0.join("2.pbm"))
    {
        std::thread::yield_now();
        assert!(Instant::now() < end);
    }
    assert_eq!(app.viewer.preload_offsets(), &[1, -1]);
    // A nonblocking cache probe can miss while the worker still holds its lock.
    while app.viewer.active_decode.is_none() {
        assert!(Instant::now() < end);
        std::thread::yield_now();
        app.viewer
            .keyboard_select(&ctx, &app.filmstrip, 1, InputKey::PageUp, true);
    }
    assert!(app.viewer.active_decode.is_some() && app.viewer.decode_after.is_none());
    let start = app.viewer.decode_started_at.unwrap();
    assert_eq!(
        app.viewer
            .indicator_delay(start + Duration::from_millis(149)),
        Some(Duration::from_millis(1))
    );
    assert_eq!(
        app.viewer
            .indicator_delay(start + Duration::from_millis(150)),
        Some(Duration::ZERO)
    );
    app.viewer.cancel_pending();
    assert_eq!(app.viewer.indicator_delay(end), None);
    assert!(app.viewer.pending_position.is_none() && app.viewer.transition.is_none());
}

#[test]
fn keyboard_tab_restore_releases_transition_on_scan_failure_or_cancel() {
    let ctx = egui::Context::default();
    let album = Album::new();
    for cancel in [false, true] {
        let mut app = loaded_app(&ctx, &album);
        let first = app.viewer.tabs.active().unwrap();
        app.request(&ctx, PendingAction::NewTab(album.0.join("2.pbm")));
        settle_workspace(&ctx, &mut app);
        app.workspace.parked.get_mut(&first).unwrap().directory = None;
        fs::remove_file(album.0.join("1.pbm")).unwrap();
        app.request(&ctx, PendingAction::Keyboard(InputKey::Home, false));
        assert!(app.viewer.reopening() && app.viewer.transition.is_some());
        if cancel {
            app.viewer.cancel_pending();
        } else {
            settle_workspace(&ctx, &mut app);
            assert_eq!(app.viewer.error, Some(Key::Missing));
        }
        assert!(!app.viewer.loading() && app.viewer.transition.is_none());
    }
}
