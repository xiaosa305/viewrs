use super::*;
use crate::app::{
    InputKey, ViewportCommand,
    tests::{Album, click_tool, edited_app, frame, loaded_app},
};
#[cfg(windows)]
use std::fs;
use std::time::Instant;

fn finish(ctx: &egui::Context, app: &mut Viewrs) {
    let deadline = Instant::now() + Duration::from_secs(6);
    while app.batch.as_ref().unwrap().task.is_some() {
        frame(ctx, app, None, false);
        assert!(Instant::now() < deadline);
        thread::yield_now();
    }
}

#[cfg(windows)]
#[test]
fn batch_overwrite_defaults_to_cancel_and_reports_streamed_failures() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded_app(&ctx, &album);
    app.switch_language();
    let output = album.0.join("viewrs-output");
    fs::create_dir(&output).unwrap();
    let target = output.join("1.png");
    fs::write(&target, b"previous").unwrap();
    click_tool(&ctx, &mut app, Key::Batch);
    frame(&ctx, &mut app, None, false);
    click_tool(&ctx, &mut app, Key::BatchOverwrite);
    click_tool(&ctx, &mut app, Key::BatchStart);
    finish(&ctx, &mut app);
    assert!(
        matches!(&app.batch.as_ref().unwrap().page,Page::Confirm{plan,..} if plan.overwrite_paths()==std::slice::from_ref(&target))
    );
    frame(&ctx, &mut app, Some(InputKey::Enter), false);
    assert!(matches!(app.batch.as_ref().unwrap().page, Page::Settings));
    assert_eq!(fs::read(&target).unwrap(), b"previous");
    fs::write(album.0.join("2.pbm"), b"invalid").unwrap();
    frame(&ctx, &mut app, None, false);
    click_tool(&ctx, &mut app, Key::BatchStart);
    finish(&ctx, &mut app);
    frame(&ctx, &mut app, None, false);
    click_tool(&ctx, &mut app, Key::BatchOverwrite);
    finish(&ctx, &mut app);
    let dialog = app.batch.as_ref().unwrap();
    assert!(matches!(dialog.page, Page::Finished(Key::BatchFinished)));
    let progress = dialog.progress.lock().unwrap();
    assert_eq!(
        (
            progress.done,
            progress.skipped,
            progress.errors.len(),
            progress.total
        ),
        (1, 0, 1, 2)
    );
    assert_eq!(progress.errors[0].0, album.0.join("2.pbm"));
    assert!(fs::read(&target).unwrap().starts_with(b"\x89PNG"));
}

#[test]
fn batch_selection_uses_gallery_and_starred_indexes_and_blocks_viewer_commands() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded_app(&ctx, &album);
    app.switch_language();
    app.config.icc_enabled = false;
    click_tool(&ctx, &mut app, Key::Gallery);
    frame(&ctx, &mut app, None, false);
    app.gallery.selected = Some(1);
    click_tool(&ctx, &mut app, Key::Batch);
    frame(&ctx, &mut app, None, false);
    click_tool(&ctx, &mut app, Key::BatchSelected);
    let job = app.batch.as_ref().unwrap().form.job(&ctx, &app).unwrap();
    assert_eq!(job.inputs, [album.0.join("2.pbm")]);
    assert_eq!(job.open_paths, [album.0.join("1.pbm")]);
    assert_eq!(job.spec.output_dir, Some(album.0.join("viewrs-output")));
    assert_eq!(job.spec.conflict, BatchConflictPolicy::RenameSuffix);
    assert!(!job.icc_enabled);
    frame(&ctx, &mut app, Some(InputKey::Enter), false);
    app.open_export(&ctx);
    app.begin_file(&ctx, Some(1), crate::app::file_host::Operation::Trash);
    app.request(&ctx, PendingAction::Select(1));
    assert!(
        app.showing_gallery() && !app.files.busy() && app.pending.is_none() && app.export.is_none()
    );
    click_tool(&ctx, &mut app, Key::Cancel);
    assert!(app.batch.is_none());
    app.leave_gallery(&ctx);
    app.stars.data.toggle(&album.0.join("1.pbm")).unwrap();
    app.refresh_filter(&ctx, false);
    frame(&ctx, &mut app, None, false);
    click_tool(&ctx, &mut app, Key::Batch);
    frame(&ctx, &mut app, None, false);
    let inputs = |app: &Viewrs| {
        app.batch
            .as_ref()
            .unwrap()
            .form
            .job(&ctx, app)
            .unwrap()
            .inputs
    };
    assert_eq!(inputs(&app), [album.0.join("1.pbm")]);
    click_tool(&ctx, &mut app, Key::BatchDirectory);
    assert_eq!(inputs(&app).len(), 2);
    frame(&ctx, &mut app, Some(InputKey::ArrowRight), false);
    assert!(!app.viewer.loading());
}

#[test]
fn close_cancels_and_reaps_before_resuming_the_dirty_guard() {
    for minimized in [true, false] {
        let ctx = egui::Context::default();
        let album = Album::new();
        let mut app = edited_app(&ctx, &album);
        app.switch_language();
        click_tool(&ctx, &mut app, Key::Batch);
        let (send, receive) = std::sync::mpsc::channel();
        app.batch
            .as_mut()
            .unwrap()
            .spawn(&ctx, false, move |cancel, _| {
                receive.recv_timeout(Duration::from_secs(5)).unwrap();
                assert!(cancel.is_cancelled());
                Ok(Outcome::Finished)
            });
        let mut mock = eframe::Frame::_new_kittest();
        let mut input = egui::RawInput::default();
        let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
        viewport.minimized = Some(minimized);
        viewport.events.push(egui::ViewportEvent::Close);
        let result = ctx.run_logic(&input, |ctx| eframe::App::logic(&mut app, ctx, &mut mock));
        let commands = &result.viewport_commands[&egui::ViewportId::ROOT];
        assert!(commands.contains(&ViewportCommand::CancelClose));
        assert!(!commands.contains(&ViewportCommand::Close));
        assert_eq!(
            commands.contains(&ViewportCommand::Minimized(false)),
            minimized
        );
        assert!(app.pending.is_none());
        assert!(
            app.batch
                .as_ref()
                .unwrap()
                .task
                .as_ref()
                .unwrap()
                .cancel
                .is_cancelled()
        );
        send.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.batch.is_some() {
            let _ = ctx.run_logic(&Default::default(), |ctx| {
                eframe::App::logic(&mut app, ctx, &mut mock)
            });
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        assert!(app.dirty() && matches!(app.pending, Some(PendingAction::Close)));
    }
}

#[test]
fn invalid_watermark_returns_to_settings_and_small_window_keeps_actions_visible() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded_app(&ctx, &album);
    app.switch_language();
    click_tool(&ctx, &mut app, Key::Batch);
    frame(&ctx, &mut app, None, false);
    click_tool(&ctx, &mut app, Key::BatchImage);
    app.batch.as_mut().unwrap().form.image = Some(album.0.join("missing.png"));
    frame(&ctx, &mut app, None, false);
    click_tool(&ctx, &mut app, Key::BatchStart);
    finish(&ctx, &mut app);
    let dialog = app.batch.as_ref().unwrap();
    assert_eq!(dialog.error, Some(Key::BatchWatermarkFailed));
    assert!(matches!(dialog.page, Page::Settings));
    assert!(!album.0.join("viewrs-output").exists());
    let rect = egui::Rect::from_min_size(Default::default(), egui::vec2(320., 240.));
    let draw = |app: &mut Viewrs| {
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ui| app.show(ui),
        )
    };
    draw(&mut app).textures_delta.clear();
    let mut result = draw(&mut app);
    result.textures_delta.clear();
    for key in [Key::BatchStart, Key::Cancel] {
        assert!(result.shapes.iter().any(|shape|matches!(&shape.shape,egui::Shape::Text(t)
            if t.galley.text()==text(Language::EnUs,key) && rect.contains_rect(t.visual_bounding_rect()))),"{key:?}");
    }
}

#[test]
fn long_preview_is_virtualized() {
    let ctx = egui::Context::default();
    let paths: Vec<_> = (0..50_000)
        .map(|i| PathBuf::from(format!("image{i}.png")))
        .collect();
    let mut result = ctx.run_ui(Default::default(), |ui| path_list(ui, &paths, 108.));
    result.textures_delta.clear();
    let count = result
        .shapes
        .iter()
        .filter(|shape| matches!(shape.shape, egui::Shape::Text(_)))
        .count();
    assert!((1..20).contains(&count));
}

#[test]
fn exif_warning_is_visible_and_counted_as_one_success() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded_app(&ctx, &album);
    app.switch_language();
    click_tool(&ctx, &mut app, Key::Batch);
    let dialog = app.batch.as_mut().unwrap();
    dialog.page = Page::Finished(Key::BatchFinished);
    {
        let mut p = dialog.progress.lock().unwrap();
        p.total = 2;
        p.record(&album.0.join("1.pbm"), Item::Warning(Key::ExifUnsupported));
        p.record(&album.0.join("2.pbm"), Item::Failed(Key::DecodeError));
        assert_eq!(
            (p.done, p.errors.len(), p.warnings.len(), p.processed()),
            (1, 1, 1, 2)
        );
    }
    frame(&ctx, &mut app, None, false);
    let mut result = ctx.run_ui(Default::default(), |ui| app.show(ui));
    result.textures_delta.clear();
    for (name, key) in [("1.pbm", Key::ExifUnsupported), ("2.pbm", Key::DecodeError)] {
        assert!(result.shapes.iter().any(|shape|matches!(&shape.shape,egui::Shape::Text(t)
            if t.galley.text().contains(name) && t.galley.text().contains(text(Language::EnUs,key)))),"{key:?}");
    }
}
