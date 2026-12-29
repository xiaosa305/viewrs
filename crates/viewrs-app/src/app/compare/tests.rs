use super::*;
use crate::app::{
    PendingAction,
    tests::{
        Album, annotation_app, canvas_input, click_tool, edited_app, frame, loaded_media,
        settle_workspace,
    },
};
use std::time::{Duration, Instant};

fn settle(ctx: &egui::Context, app: &mut Viewrs) {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        frame(ctx, app, None, false);
        let slots = &app.compare.as_ref().unwrap().slots;
        assert!(slots.iter().all(|s| s.error.is_none()));
        if slots
            .iter()
            .all(|s| s.source.is_none() || s.texture.is_some())
        {
            break;
        }
        assert!(Instant::now() < end);
        std::thread::yield_now();
    }
}

#[test]
fn comparison_releases_replaced_removed_and_exited_slots_and_rejects_late_results() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let paths = ["1.pbm", "2.pbm", "3.pbm", "4.pbm"].map(|name| album.image(name));
    let mut app = loaded_media(&ctx, paths[0].clone());
    let original = app.session().unwrap().texture.id();
    app.enter_compare(&ctx);
    assert!(ctx.tex_manager().read().meta(original).is_none());
    assert!(app.session().is_none() && !app.editable());
    assert_eq!(app.compare.as_ref().unwrap().slots.len(), 2);
    app.resize_compare(&ctx, 3);
    app.resize_compare(&ctx, 4);
    let slots = &app.compare.as_ref().unwrap().slots;
    assert_eq!(
        slots
            .iter()
            .filter_map(|s| s.request)
            .collect::<std::collections::HashSet<_>>()
            .len(),
        3
    );
    let token = slots[2].cancel.clone();
    let request = slots[2].request;
    app.replace_slot(&ctx, 2, Source::File(paths[0].clone()), None);
    assert!(token.is_cancelled());
    assert_ne!(app.compare.as_ref().unwrap().slots[2].request, request);
    settle(&ctx, &mut app);
    let slots = &app.compare.as_ref().unwrap().slots;
    let ids = slots
        .iter()
        .map(|s| s.texture.as_ref().unwrap().id())
        .collect::<Vec<_>>();
    assert_eq!(ids.len(), 4);
    assert!(
        slots
            .iter()
            .all(|s| s.input.is_none() && s.response.is_none())
    );
    let removed = slots[3].cancel.clone();
    app.resize_compare(&ctx, 3);
    assert!(removed.is_cancelled() && ctx.tex_manager().read().meta(ids[3]).is_none());
    app.resize_compare(&ctx, 2);
    assert!(ctx.tex_manager().read().meta(ids[2]).is_none());
    app.replace_slot(&ctx, 1, Source::File(paths[2].clone()), None);
    assert!(ctx.tex_manager().read().meta(ids[1]).is_none());
    let pending = app.compare.as_ref().unwrap().slots[1].cancel.clone();
    app.exit_compare(&ctx);
    assert!(
        pending.is_cancelled()
            && ids
                .iter()
                .all(|id| ctx.tex_manager().read().meta(*id).is_none())
    );
    settle_workspace(&ctx, &mut app);
    assert_eq!(app.viewer.current_image.as_ref().unwrap().path, paths[0]);
}

#[test]
fn comparison_switch_and_close_restore_dirty_document_before_guard() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = edited_app(&ctx, &album);
    app.switch_language();
    let first = app.viewer.tabs.active().unwrap();
    app.request(&ctx, PendingAction::NewTab(album.0.join("2.pbm")));
    settle_workspace(&ctx, &mut app);
    click_tool(&ctx, &mut app, Key::CompareView);
    assert!(app.compare.is_some());
    app.fill_slots(&ctx, 0, true);
    settle(&ctx, &mut app);
    let old = app.compare.as_ref().unwrap().slots[1]
        .texture
        .as_ref()
        .unwrap()
        .id();
    app.request(&ctx, PendingAction::Activate(first));
    assert!(app.compare.is_none() && ctx.tex_manager().read().meta(old).is_none());
    settle_workspace(&ctx, &mut app);
    assert!(app.dirty());
    let ids = [
        app.session().unwrap().texture.id(),
        app.session().unwrap().original.id(),
    ];
    app.enter_compare(&ctx);
    assert!(
        ids.iter()
            .all(|id| ctx.tex_manager().read().meta(*id).is_none())
    );
    let mut input = egui::RawInput::default();
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .events
        .push(egui::ViewportEvent::Close);
    let mut mock = eframe::Frame::_new_kittest();
    let output = ctx.run_logic(&input, |ctx| eframe::App::logic(&mut app, ctx, &mut mock));
    assert!(
        output.viewport_commands[&egui::ViewportId::ROOT]
            .contains(&egui::ViewportCommand::CancelClose)
    );
    assert!(app.compare.is_none());
    settle_workspace(&ctx, &mut app);
    assert!(app.dirty() && matches!(app.pending, Some(PendingAction::Close)));
    click_tool(&ctx, &mut app, Key::Cancel);
    assert!(app.dirty() && app.pending.is_none());
    app.enter_compare(&ctx);
    app.request(&ctx, PendingAction::CloseTab(first));
    settle_workspace(&ctx, &mut app);
    assert!(app.dirty() && matches!(app.pending,Some(PendingAction::CloseTab(id)) if id==first));
}

#[test]
fn comparison_snapshot_uses_edited_pixels_and_keeps_empty_slots_selectable() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = annotation_app(&ctx, &album);
    app.enter_compare(&ctx);
    app.resize_compare(&ctx, 4);
    settle(&ctx, &mut app);
    let compare = app.compare.as_ref().unwrap();
    assert_eq!(
        compare.slots[0].texture.as_ref().unwrap().resolution(),
        [320, 240]
    );
    assert!(compare.slots[2].source.is_none() && compare.slots[3].source.is_none());
    let active = app.viewer.tabs.active().unwrap();
    app.replace_slot(&ctx, 3, Source::Tab(active), None);
    settle(&ctx, &mut app);
    assert_eq!(
        app.compare.as_ref().unwrap().slots[3]
            .texture
            .as_ref()
            .unwrap()
            .resolution(),
        [320, 240]
    );
}

#[test]
fn comparison_wheel_and_drag_drive_relative_pixel_and_independent_views() {
    let ctx = egui::Context::default();
    let album = Album::new();
    for (i, side) in [1024usize, 512].into_iter().enumerate() {
        let mut bytes = format!("P4\n{side} {side}\n").into_bytes();
        bytes.resize(bytes.len() + side * side / 8, 0);
        std::fs::write(album.0.join(format!("{i}.pbm")), bytes).unwrap();
    }
    let mut app = loaded_media(&ctx, album.0.join("0.pbm"));
    app.enter_compare(&ctx);
    settle(&ctx, &mut app);
    let pos = app.compare.as_ref().unwrap().slots[1].rect.center();
    let zoom = vec![
        egui::Event::PointerMoved(pos),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0., 5.),
            source: egui::MouseWheelSource::Wheel,
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        },
    ];
    canvas_input(&ctx, &mut app, zoom.clone());
    let transforms = |app: &Viewrs| {
        [0usize, 1].map(|i| {
            app.compare.as_ref().unwrap().slots[i]
                .view
                .as_ref()
                .unwrap()
                .transform
        })
    };
    let [a, b] = transforms(&app);
    assert_eq!(app.compare.as_ref().unwrap().driver, 1);
    assert!((a.scale() * 2. - b.scale()).abs() < 1e-8);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: egui::Modifiers::NONE,
    };
    canvas_input(
        &ctx,
        &mut app,
        vec![button(pos, true), button(pos + egui::vec2(30., 30.), false)],
    );
    let [c, d] = transforms(&app);
    assert!(a.offset() != c.offset() && b.offset() != d.offset());
    app.compare.as_mut().unwrap().mode = CompareSyncMode::Pixel;
    frame(&ctx, &mut app, None, false);
    let [e, f] = transforms(&app);
    assert!((e.scale() - f.scale()).abs() < 1e-8);
    app.compare.as_mut().unwrap().sync = false;
    canvas_input(&ctx, &mut app, zoom);
    let [g, h] = transforms(&app);
    assert_eq!(e, g);
    assert!(h.scale() > f.scale());
}

#[test]
fn comparison_worker_composites_unsaved_annotation_before_upload() {
    use viewrs_annotate::{AnnotateCommand, AnnotationKind};
    use viewrs_core::ImagePoint;
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = annotation_app(&ctx, &album);
    app.annotate(
        &ctx,
        AnnotateCommand::add(
            AnnotationKind::Callout {
                center: ImagePoint { x: 80., y: 80. },
                radius: 30.,
                number: 1,
            },
            Default::default(),
        ),
    );
    let work = app.session().unwrap().working.as_ref().unwrap();
    let base = super::super::workspace::color_image(&work.state.pixels);
    let expected = super::super::workspace::color_image(
        &super::super::worker::composite(
            &work.state.pixels,
            &work.state.annotations,
            &crate::platform::annotation_fonts(&ctx).raster,
            &CancelToken::new(),
        )
        .unwrap(),
    );
    assert_ne!(expected.pixels(), base.pixels());
    app.enter_compare(&ctx);
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        let mut output = ctx.run_ui(Default::default(), |ui| app.show(ui));
        let texture = app.compare.as_ref().unwrap().slots[0].texture.as_ref();
        let pixels = texture
            .and_then(|t| output.textures_delta.set.get(&t.id()))
            .and_then(|updates| updates.first())
            .map(|delta| {
                let egui::ImageData::Color(image) = &delta.image;
                image.clone()
            });
        output.textures_delta.clear();
        if let Some(pixels) = pixels {
            assert_eq!(pixels.pixels(), expected.pixels());
            break;
        }
        assert!(Instant::now() < end);
    }
}

#[test]
fn comparison_svg_is_rasterized_to_slot_and_replacement_releases_media() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let vector = album.0.join("1.svg");
    std::fs::write(&vector,br#"<svg xmlns="http://www.w3.org/2000/svg" width="30" height="20"><rect width="30" height="20"/></svg>"#).unwrap();
    let other = album.image("2.pbm");
    let mut app = loaded_media(&ctx, vector.clone());
    app.enter_compare(&ctx);
    let input = Arc::downgrade(
        app.compare.as_ref().unwrap().slots[0]
            .input
            .as_ref()
            .unwrap(),
    );
    app.replace_slot(&ctx, 1, Source::File(vector), None);
    settle(&ctx, &mut app);
    let compare = app.compare.as_ref().unwrap();
    for svg in &compare.slots {
        let [w, h] = svg.texture.as_ref().unwrap().resolution();
        assert!(
            w > 30
                && h > 20
                && w <= svg.rect.width().ceil() as usize
                && h <= svg.rect.height().ceil() as usize
        );
    }
    let id = compare.slots[0].texture.as_ref().unwrap().id();
    app.replace_slot(&ctx, 0, Source::File(other), None);
    assert!(input.upgrade().is_none() && ctx.tex_manager().read().meta(id).is_none());
}
