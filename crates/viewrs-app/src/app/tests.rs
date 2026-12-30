use std::{
    fs,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

use super::*;

pub(super) struct Album(pub PathBuf);

impl Album {
    pub fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "viewrs-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    pub fn image(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, b"P1\n1 1\n0\n").unwrap();
        path
    }
}

impl Drop for Album {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

pub(super) fn frame(
    ctx: &egui::Context,
    app: &mut Viewrs,
    key: Option<InputKey>,
    fullscreen: bool,
) -> Vec<ViewportCommand> {
    let mut input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            Default::default(),
            egui::vec2(880.0, 560.0),
        )),
        ..Default::default()
    };
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .fullscreen = Some(fullscreen);
    if let Some(key) = key {
        for pressed in [true, false] {
            input.events.push(egui::Event::Key {
                key,
                pressed,
                physical_key: None,
                repeat: false,
                modifiers: Default::default(),
            });
        }
    }
    let mut output = ctx.run_ui(input, |ui| app.show(ui));
    output.textures_delta.clear();
    output
        .viewport_output
        .remove(&egui::ViewportId::ROOT)
        .unwrap()
        .commands
}

#[test]
fn first_frame_defers_paths_across_passes_then_syncs_the_title_and_fits_fullscreen() {
    let album = Album::new();
    let path = album.0.join("图2.pbm");
    let mut bytes = b"P4\n8 1000\n".to_vec();
    bytes.resize(bytes.len() + 1000, 0);
    fs::write(&path, bytes).unwrap();
    let ctx = egui::Context::default();
    let mut app = Viewrs::new(AppConfig::default(), true, vec![path], ctx.clone(), 8192).unwrap();
    let mut passes = 0;
    let mut output = ctx.run_ui(Default::default(), |ui| {
        passes += 1;
        app.show(ui);
        if passes == 1 {
            ctx.request_discard("test");
        }
        assert_eq!(app.paths.len(), 1);
        assert!(!app.viewer.loading());
    });
    output.textures_delta.clear();
    assert!(passes >= 2);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !app.last_title.contains("(1/1)") {
        frame(&ctx, &mut app, None, false);
        assert!(Instant::now() < deadline, "{:?}", app.viewer.error);
        std::thread::yield_now();
    }
    assert_eq!(app.last_title, "图2.pbm (1/1) - viewrs 图片查看器");
    app.switch_language();
    let commands = frame(&ctx, &mut app, None, false);
    assert!(commands.iter().any(|cmd|matches!(cmd,ViewportCommand::Title(title) if title=="图2.pbm (1/1) - viewrs Image Viewer")));
    let commands = frame(&ctx, &mut app, Some(InputKey::Escape), false);
    assert!(!commands.iter().any(|cmd| matches!(
        cmd,
        ViewportCommand::Title(_) | ViewportCommand::Fullscreen(_) | ViewportCommand::Close
    )));
    let normal = app.canvas.percent().unwrap();
    let commands = frame(&ctx, &mut app, Some(InputKey::F11), false);
    assert!(
        commands
            .iter()
            .any(|cmd| matches!(cmd, ViewportCommand::Fullscreen(true)))
    );
    assert!(app.fullscreen);
    assert_eq!(app.canvas.percent(), Some(normal));
    assert_eq!(app.canvas_rect, ctx.content_rect());
    let commands = frame(&ctx, &mut app, Some(InputKey::Escape), true);
    assert!(
        commands
            .iter()
            .any(|cmd| matches!(cmd, ViewportCommand::Fullscreen(false)))
    );
    assert_eq!(app.canvas.percent(), Some(normal));
    frame(&ctx, &mut app, None, true);
    assert!(app.fullscreen);
    frame(&ctx, &mut app, None, false);
    assert!(!app.fullscreen);
    eframe::App::on_exit(&mut app);
    assert!(app.viewer.current_image.is_none());
}

#[test]
fn keyboard_cycles_background_and_window_level() {
    let ctx = egui::Context::default();
    let mut app = Viewrs::new(
        AppConfig {
            language: Language::EnUs,
            ..Default::default()
        },
        false,
        vec![],
        ctx.clone(),
        8192,
    )
    .unwrap();
    assert_eq!(app.canvas.background, Background::Checkerboard);
    for expected in [
        Background::Black,
        Background::White,
        Background::Checkerboard,
    ] {
        frame(&ctx, &mut app, Some(InputKey::B), false);
        assert_eq!(app.canvas.background, expected);
    }
    for level in [WindowLevel::AlwaysOnTop, WindowLevel::Normal] {
        let commands = frame(&ctx, &mut app, Some(InputKey::T), false);
        assert!(
            commands
                .iter()
                .any(|cmd| matches!(cmd,ViewportCommand::WindowLevel(actual) if *actual==level))
        );
    }
}

#[derive(Debug)]
struct Dropped(PathBuf);
impl egui::DroppedFile for Dropped {
    fn path(&self) -> &std::path::Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        panic!("native drops must only supply paths")
    }
}

#[test]
fn first_frame_drop_supersedes_cli_and_opens_the_first_valid_path_after_paint() {
    let album = Album::new();
    let cli = album.image("1.pbm");
    let dropped = album.image("2.pbm");
    let missing = album.0.join("missing.pbm");
    let ctx = egui::Context::default();
    let mut app = Viewrs::new(AppConfig::default(), true, vec![cli], ctx.clone(), 8192).unwrap();
    let input = egui::RawInput {
        dropped_files: vec![
            std::sync::Arc::new(Dropped(missing.clone())),
            std::sync::Arc::new(Dropped(dropped.clone())),
        ],
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.show(ui));
    output.textures_delta.clear();
    assert_eq!(app.paths, [missing, dropped.clone()]);
    assert!(!app.viewer.loading());
    assert!(app.viewer.current_image.is_none());

    let deadline = Instant::now() + Duration::from_secs(5);
    while app.last_title != "2.pbm (2/2) - viewrs 图片查看器" {
        frame(&ctx, &mut app, None, false);
        assert!(
            Instant::now() < deadline,
            "{} {:?}",
            app.last_title,
            app.viewer.error
        );
        std::thread::yield_now();
    }
    assert!(app.viewer.current_image.is_some());
    assert!(app.paths.is_empty());

    let hover = egui::RawInput {
        hovered_files: vec![egui::HoveredFile {
            path: Some(dropped),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut output = ctx.run_ui(hover, |ui| app.show(ui));
    output.textures_delta.clear();
    let prompt = text(app.config.language, Key::Drop);
    assert!(output.shapes.iter().any(
        |shape| matches!(&shape.shape, egui::Shape::Text(label) if label.galley.text()==prompt)
    ));
    eframe::App::on_exit(&mut app);
}

pub(super) fn settle_workspace(ctx: &egui::Context, app: &mut Viewrs) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while app.viewer.loading() || app.busy() || !app.workspace.queued.is_empty() {
        frame(ctx, app, None, false);
        assert!(Instant::now() < deadline, "{:?}", app.viewer.error);
        std::thread::yield_now();
    }
}

pub(super) fn loaded_app(ctx: &egui::Context, album: &Album) -> Viewrs {
    let first = album.image("1.pbm");
    album.image("2.pbm");
    let mut app = Viewrs::new(AppConfig::default(), true, vec![first], ctx.clone(), 8192).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !app.last_title.contains("(1/2)") {
        frame(ctx, &mut app, None, false);
        assert!(Instant::now() < deadline, "{:?}", app.viewer.error);
        std::thread::yield_now();
    }
    app
}

fn press(key: InputKey, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        modifiers,
        physical_key: None,
        pressed: true,
        repeat: false,
    }
}

#[test]
fn replayed_key_and_wheel_events_only_apply_on_the_first_pass() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded_app(&ctx, &album);
    let events = vec![
        press(InputKey::B, egui::Modifiers::NONE),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 1.0),
            source: egui::MouseWheelSource::Wheel,
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        },
    ];
    let mut passes = 0;
    let mut output = ctx.run_ui(
        egui::RawInput {
            events: events.clone(),
            ..Default::default()
        },
        |ui| {
            if passes > 0 {
                // RawInput::take 会移走事件，这里显式模拟同帧后续布局再次收到相同输入。
                ctx.input_mut(|input| input.events.clone_from(&events));
            }
            app.show(ui);
            passes += 1;
            if passes == 1 {
                ctx.request_discard("test");
            }
        },
    );
    output.textures_delta.clear();
    assert!(passes >= 2);
    assert_eq!(
        (app.canvas.background, app.canvas.percent()),
        (Background::Black, Some(120.0))
    );
    eframe::App::on_exit(&mut app);
}

#[test]
fn modified_shortcuts_ignore_alt_and_only_allow_control_or_command_zoom() {
    use egui::Modifiers;
    let ctx = egui::Context::default();
    ctx.options_mut(|options| options.zoom_with_keyboard = false);
    let album = Album::new();
    let mut app = loaded_app(&ctx, &album);
    let original = app.last_title.clone();
    let send = |app: &mut Viewrs, events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| app.show(ui),
        );
        output.textures_delta.clear();
    };
    send(
        &mut app,
        vec![
            press(InputKey::B, Modifiers::ALT),
            press(InputKey::T, Modifiers::CTRL),
            press(InputKey::ArrowRight, Modifiers::COMMAND),
            press(InputKey::Equals, Modifiers::CTRL | Modifiers::ALT),
        ],
    );
    assert_eq!(app.canvas.background, Background::Checkerboard);
    assert!(!app.on_top);
    assert!(!app.viewer.loading());
    assert_eq!(app.last_title, original);
    assert_eq!(app.canvas.percent(), Some(100.0));
    send(
        &mut app,
        vec![press(InputKey::Plus, Modifiers::CTRL | Modifiers::SHIFT)],
    );
    assert_eq!(app.canvas.percent(), Some(120.0));
    send(&mut app, vec![press(InputKey::Num0, Modifiers::COMMAND)]);
    assert_eq!(app.canvas.percent(), Some(100.0));
    eframe::App::on_exit(&mut app);
}

#[test]
fn escape_first_exits_fullscreen_then_dismisses_only_an_image_error() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded_app(&ctx, &album);
    app.viewer.error = Some(Key::Missing);
    frame(&ctx, &mut app, Some(InputKey::Escape), true);
    assert!(!app.fullscreen);
    assert_eq!(app.viewer.error, Some(Key::Missing));
    let commands = frame(&ctx, &mut app, Some(InputKey::Escape), false);
    assert!(app.viewer.error.is_none());
    assert!(
        !commands
            .iter()
            .any(|cmd| matches!(cmd, ViewportCommand::Close))
    );
    app.viewer.current_image = None;
    app.viewer.error = Some(Key::NoImages);
    frame(&ctx, &mut app, Some(InputKey::Escape), false);
    assert_eq!(app.viewer.error, Some(Key::NoImages));
    eframe::App::on_exit(&mut app);
}

use document::{DocumentCommand, DocumentState};
use viewrs_annotate::{AnnotateCommand, AnnotationKind};
use viewrs_core::{
    CancelToken, Command, CommandStack, ImagePoint, ImageSize, PixelRect, RgbaBuffer,
};

fn annotated_state() -> DocumentState {
    let mut state = DocumentState {
        budget: Default::default(),
        cancel: CancelToken::new(),
        pixels: RgbaBuffer::new(
            ImageSize {
                width: 3,
                height: 1,
            },
            (0..12).collect(),
        )
        .unwrap()
        .into(),
        annotations: Default::default(),
    };
    state
        .annotations
        .add(
            AnnotationKind::Callout {
                center: ImagePoint { x: 2.5, y: 0.5 },
                radius: 0.1,
                number: 1,
            },
            Default::default(),
        )
        .unwrap();
    state
}

#[test]
fn geometry_transitions_are_atomic_and_saved_revision_tracks_both_layers() {
    let mut state = annotated_state();
    let original = state.pixels.clone();
    let previous = state.annotations.clone();
    let mut command = EditRequest::Crop(PixelRect {
        x: 1,
        y: 0,
        width: 2,
        height: 1,
    })
    .prepare(&state, &CancelToken::new())
    .unwrap();
    let wrong = std::sync::Arc::new(
        RgbaBuffer::new_filled(
            ImageSize {
                width: 1,
                height: 1,
            },
            [0; 4],
        )
        .unwrap(),
    );
    state.pixels = wrong.clone();
    assert!(command.apply(&mut state).is_err());
    assert_eq!(state.annotations, previous);
    assert_eq!(state.pixels, wrong);
    state.pixels = original.clone();
    let mut history = CommandStack::default();
    history.execute(command, &mut state).unwrap();
    assert!(history.is_dirty());
    assert_eq!(history.undo_len(), 1);
    assert!(history.current_bytes() > original.byte_size());
    assert_eq!(state.pixels.as_bytes(), &original.as_bytes()[4..]);
    let moved = state.annotations.clone();
    assert_ne!(moved, previous);
    history.mark_saved();
    let cropped = std::mem::replace(&mut state.pixels, wrong.clone());
    assert!(history.undo(&mut state).is_err());
    assert_eq!(state.pixels, wrong);
    assert_eq!(state.annotations, moved);
    assert!(!history.is_dirty());
    state.pixels = cropped.clone();
    assert!(history.undo(&mut state).unwrap());
    assert!(history.is_dirty());
    assert_eq!(state.annotations, previous);
    assert_eq!(state.pixels, original);
    assert!(history.redo(&mut state).unwrap());
    assert!(!history.is_dirty());
    assert_eq!(state.annotations, moved);
    assert_eq!(state.pixels, cropped);

    for width in [2.0, 3.0] {
        let mut item = state.annotations.annotations()[0].clone();
        item.style.stroke_width = width;
        history
            .execute(
                DocumentCommand::Annotate(AnnotateCommand::update(item, Some(1))),
                &mut state,
            )
            .unwrap();
    }
    assert_eq!(history.undo_len(), 2);
    assert!(history.undo(&mut state).unwrap());
    assert!(!history.is_dirty());
    assert_eq!(state.annotations, moved);
}

fn settle_job(ctx: &egui::Context, app: &mut Viewrs) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.busy() {
        frame(ctx, app, None, false);
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
}

pub(super) fn edited_app(ctx: &egui::Context, album: &Album) -> Viewrs {
    let mut app = loaded_app(ctx, album);
    let image = app.viewer.current_image.as_mut().unwrap();
    assert!(image.session.working.is_none());
    image
        .session
        .start(
            ctx,
            Job::Edit(EditRequest::Flip(viewrs_edit::FlipAxis::Horizontal)),
        )
        .unwrap();
    settle_job(ctx, &mut app);
    assert!(app.dirty());
    assert!(app.last_title.starts_with('*'));
    app
}

#[test]
fn keyboard_history_round_trip_and_pending_navigation() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = edited_app(&ctx, &album);
    let ctrl = egui::Modifiers::CTRL;
    for (key, mods, dirty) in [
        (InputKey::Z, ctrl, false),
        (InputKey::Y, ctrl, true),
        (InputKey::Z, ctrl, false),
        (InputKey::Z, ctrl | egui::Modifiers::SHIFT, true),
    ] {
        let input = egui::RawInput {
            events: vec![
                press(key, mods),
                egui::Event::Key {
                    key,
                    modifiers: mods,
                    physical_key: None,
                    pressed: false,
                    repeat: false,
                },
            ],
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.show(ui));
        output.textures_delta.clear();
        settle_job(&ctx, &mut app);
        assert_eq!(app.dirty(), dirty);
    }
    frame(&ctx, &mut app, Some(InputKey::Home), false);
    assert!(app.pending.is_none());
    frame(&ctx, &mut app, Some(InputKey::PageDown), false);
    assert!(matches!(
        app.pending,
        Some(PendingAction::Keyboard(InputKey::PageDown, false))
    ));
    assert!(!app.viewer.loading());
    assert!(!app.editable());
    frame(&ctx, &mut app, Some(InputKey::Escape), false);
    assert!(app.pending.is_none());
    assert!(app.dirty());
    app.request(&ctx, PendingAction::Open(vec![album.0.join("missing")]));
    settle_workspace(&ctx, &mut app);
    assert!(matches!(app.pending, Some(PendingAction::Replace(_))));
    app.discard_pending(&ctx);
    assert!(!app.editable());
    let session = app.session().unwrap();
    assert!(session.working.is_none());
    assert_eq!(session.texture.id(), session.original.id());
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.viewer.loading() {
        frame(&ctx, &mut app, None, false);
        assert!(Instant::now() < deadline);
    }
    assert_eq!(app.viewer.error, Some(Key::Missing));
    assert!(!app.dirty());
    assert!(app.editable());
}

#[test]
fn ipc_focus_and_ordered_opens_respect_inline_text_and_pending_guard() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = annotation_app(&ctx, &album);
    start_text(&ctx, &mut app);
    let mut mock = eframe::Frame::_new_kittest();
    app.instance.enqueue(Vec::new()).unwrap();
    let logic = ctx.run_logic(&egui::RawInput::default(), |ctx| {
        eframe::App::logic(&mut app, ctx, &mut mock)
    });
    let commands = &logic.viewport_commands[&egui::ViewportId::ROOT];
    assert!(commands.contains(&ViewportCommand::Minimized(false)));
    assert!(commands.contains(&ViewportCommand::Focus));
    app.poll_instance(&ctx);
    assert!(app.annotation.editing() && app.pending.is_none());
    app.config.external_open_mode = viewrs_core::ExternalOpenMode::ReplaceCurrent;
    let first = vec![album.image("3.pbm")];
    let second = vec![album.0.join("2.pbm")];
    app.instance.enqueue(first.clone()).unwrap();
    app.instance.enqueue(second.clone()).unwrap();
    let mut output = ctx.run_ui(
        egui::RawInput {
            events: vec![egui::Event::Paste("Y".into())],
            ..Default::default()
        },
        |ui| {
            eframe::App::logic(&mut app, ui.ctx(), &mut mock);
            app.show(ui);
        },
    );
    output.textures_delta.clear();
    settle_workspace(&ctx, &mut app);
    assert!(app.dirty() && !app.viewer.loading());
    let items = app.session().unwrap().annotations().unwrap().annotations();
    assert!(matches!(&items[0].kind, AnnotationKind::TextBox{text,..} if text=="Bt+01Y"));
    app.poll_instance(&ctx);
    assert!(matches!(&app.pending, Some(PendingAction::Replace(paths)) if paths == &first));
    app.pending = None;
    app.poll_instance(&ctx);
    settle_workspace(&ctx, &mut app);
    assert!(matches!(&app.pending, Some(PendingAction::Replace(paths)) if paths == &second));
}

#[test]
fn ipc_close_preserves_accepted_requests_and_rejects_late_arrivals() {
    let ctx = egui::Context::default();
    let mut app = Viewrs::new(Default::default(), false, vec![], ctx.clone(), 8192).unwrap();
    let mut mock = eframe::Frame::_new_kittest();
    let mut input = egui::RawInput::default();
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .events
        .push(egui::ViewportEvent::Close);
    app.instance.enqueue(vec!["a.png".into()]).unwrap();
    let logic = ctx.run_logic(&input, |ctx| eframe::App::logic(&mut app, ctx, &mut mock));
    assert!(
        logic.viewport_commands[&egui::ViewportId::ROOT].contains(&ViewportCommand::CancelClose)
    );
    app.pending = Some(PendingAction::Close);
    let logic = ctx.run_logic(&Default::default(), |ctx| app.resume_pending(ctx));
    assert!(
        !logic
            .viewport_commands
            .values()
            .flatten()
            .any(|c| *c == ViewportCommand::Close)
    );
    assert!(app.instance.next_paths().is_some());
    let _ = ctx.run_logic(&input, |ctx| eframe::App::logic(&mut app, ctx, &mut mock));
    assert!(app.instance.enqueue(vec!["b.png".into()]).is_err());
}

#[test]
fn dirty_close_is_vetoed_and_resumes_only_after_discard() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = edited_app(&ctx, &album);
    let mut input = egui::RawInput::default();
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .events
        .push(egui::ViewportEvent::Close);
    let mut mock = eframe::Frame::_new_kittest();
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .minimized = Some(true);
    let logic = ctx.run_logic(&input, |ctx| eframe::App::logic(&mut app, ctx, &mut mock));
    let commands = &logic.viewport_commands[&egui::ViewportId::ROOT];
    assert!(commands.contains(&ViewportCommand::CancelClose));
    assert!(commands.contains(&ViewportCommand::Minimized(false)));
    assert!(matches!(app.pending, Some(PendingAction::Close)));
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .minimized = Some(false);
    let mut output = ctx.run_ui(input, |ui| {
        eframe::App::logic(&mut app, ui.ctx(), &mut mock);
        app.show(ui);
    });
    output.textures_delta.clear();
    assert!(
        output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .iter()
            .any(|command| matches!(command, ViewportCommand::CancelClose))
    );
    assert!(matches!(app.pending, Some(PendingAction::Close)));
    assert!(app.dirty());
    let mut output = ctx.run_ui(Default::default(), |ui| app.discard_pending(ui.ctx()));
    output.textures_delta.clear();
    assert!(
        output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .iter()
            .any(|command| matches!(command, ViewportCommand::Close))
    );
    assert!(app.instance.enqueue(Vec::new()).is_err());
    assert!(!app.dirty());
}

#[test]
fn geometry_jobs_transform_annotations_atomically_and_allow_retry_after_cancellation() {
    use viewrs_edit::{FlipAxis, QuarterTurn, ResampleFilter};
    let mut base = annotated_state();
    let mut item = base.annotations.annotations()[0].clone();
    if let AnnotationKind::Callout { center, .. } = &mut item.kind {
        center.y = 0.25;
    }
    AnnotateCommand::update(item, None)
        .apply(&mut base.annotations)
        .unwrap();
    let mut history = CommandStack::default();
    let initial = base.annotations.clone();
    let original = base.pixels.clone();
    for (request, x, y) in [
        (EditRequest::Rotate(QuarterTurn::Cw90), 0.75, 2.5),
        (EditRequest::Rotate(QuarterTurn::Ccw90), 0.25, 0.5),
        (EditRequest::Flip(FlipAxis::Horizontal), 0.5, 0.25),
        (EditRequest::Flip(FlipAxis::Vertical), 2.5, 0.75),
        (
            EditRequest::Resize(
                ImageSize {
                    width: 6,
                    height: 4,
                },
                ResampleFilter::Nearest,
            ),
            5.0,
            1.0,
        ),
    ] {
        let command = request.prepare(&base, &CancelToken::new()).unwrap();
        history.execute(command, &mut base).unwrap();
        let after = base.pixels.clone();
        let transformed = base.annotations.clone();
        assert!(
            matches!(transformed.annotations()[0].kind,AnnotationKind::Callout{center,..} if center==ImagePoint{x,y})
        );
        base.cancel.cancel();
        assert_eq!(history.undo(&mut base), Err(Key::Cancelled));
        assert_eq!(base.annotations, transformed);
        assert_eq!(base.pixels, after);
        base.cancel = CancelToken::new();
        assert!(history.undo(&mut base).unwrap());
        assert_eq!(base.annotations, initial);
        assert_eq!(base.pixels, original);
        base.cancel.cancel();
        assert_eq!(history.redo(&mut base), Err(Key::Cancelled));
        assert_eq!(base.annotations, initial);
        assert_eq!(base.pixels, original);
        base.cancel = CancelToken::new();
        assert!(history.redo(&mut base).unwrap());
        assert_eq!(base.annotations, transformed);
        assert_eq!(base.pixels, after);
        assert!(history.undo(&mut base).unwrap());
    }
}

#[test]
fn local_edits_support_brush_and_rectangle_and_leave_annotations_unchanged() {
    use viewrs_edit::PixelRegion;
    let mut state = annotated_state();
    state.pixels = RgbaBuffer::new(
        ImageSize {
            width: 3,
            height: 1,
        },
        vec![0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 255],
    )
    .unwrap()
    .into();
    let original = state.pixels.clone();
    let annotations = state.annotations.clone();
    for region in [
        PixelRegion::Rect(PixelRect {
            x: 0,
            y: 0,
            width: 3,
            height: 1,
        }),
        PixelRegion::BrushStroke {
            points: vec![ImagePoint { x: 1.5, y: 0.5 }],
            radius: 3.0,
        },
    ] {
        for request in [
            EditRequest::Mosaic(region.clone(), 3),
            EditRequest::Blur(region.clone(), 1),
        ] {
            let mut command = request.prepare(&state, &CancelToken::new()).unwrap();
            state.cancel.cancel();
            assert_eq!(command.apply(&mut state), Err(Key::Cancelled));
            assert_eq!(state.pixels, original);
            state.cancel = CancelToken::new();
            command.apply(&mut state).unwrap();
            assert_ne!(state.pixels, original);
            assert_eq!(state.annotations, annotations);
            command.undo(&mut state).unwrap();
            assert_eq!(state.pixels, original);
        }
    }
}

fn icon_center(ctx: &egui::Context, app: &Viewrs, key: Key) -> egui::Pos2 {
    let label = text(app.language(), key);
    let id = ctx
        .data(|data| data.get_temp::<egui::Id>(egui::Id::unique(("icon-button", label))))
        .unwrap_or_else(|| panic!("missing {key:?}"));
    let response = ctx
        .read_response(id)
        .unwrap_or_else(|| panic!("missing response {key:?}"));
    assert!(response.interact_rect.is_positive(), "{key:?}");
    response.interact_rect.center()
}

fn chrome_pointer(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    }
}

#[test]
fn chrome_buttons_change_window_and_guard_unsaved_close() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = edited_app(&ctx, &album);
    for (key, maximized, fullscreen, command) in [
        (
            Key::Minimize,
            false,
            false,
            ViewportCommand::Minimized(true),
        ),
        (
            Key::Maximize,
            false,
            false,
            ViewportCommand::Maximized(true),
        ),
        (Key::Restore, true, false, ViewportCommand::Maximized(false)),
        (
            Key::ExitFullscreen,
            false,
            true,
            ViewportCommand::Fullscreen(false),
        ),
        (Key::Close, false, true, ViewportCommand::Close),
    ] {
        let mut input = egui::RawInput::default();
        let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
        viewport.maximized = Some(maximized);
        viewport.fullscreen = Some(fullscreen);
        let mut output = ctx.run_ui(input.clone(), |ui| app.show(ui));
        output.textures_delta.clear();
        let id = ctx
            .data(|d| {
                d.get_temp::<egui::Id>(egui::Id::unique((
                    "window-button",
                    text(app.language(), key),
                )))
            })
            .unwrap();
        let pos = ctx.read_response(id).unwrap().interact_rect.center();
        assert!(chrome::controls_rect(ctx.content_rect()).contains(pos));
        input.events = vec![
            egui::Event::PointerMoved(pos),
            chrome_pointer(pos, true),
            chrome_pointer(pos, false),
        ];
        let mut output = ctx.run_ui(input, |ui| app.show(ui));
        output.textures_delta.clear();
        let commands = &output.viewport_output[&egui::ViewportId::ROOT].commands;
        if key == Key::Close {
            assert!(matches!(app.pending, Some(PendingAction::Close)));
            assert!(app.dirty());
            assert!(!commands.contains(&command));
        } else {
            assert!(commands.contains(&command), "{key:?} {commands:?}");
        }
    }
}

fn tool_position(ctx: &egui::Context, app: &mut Viewrs, key: Key) -> egui::Pos2 {
    if matches!(key, Key::RotateRight | Key::Resize | Key::Crop) && !app.editing_pixels {
        click_tool(ctx, app, Key::EditTools);
    }
    if matches!(
        key,
        Key::Settings | Key::Batch | Key::StarsOnly | Key::FileMenu | Key::StopSlideshow
    ) && !egui::Popup::is_any_open(ctx)
        && !(app.showing_gallery() && key == Key::StarsOnly)
    {
        click_tool(ctx, app, Key::More);
    }
    let label = text(app.language(), key);
    canvas_input(ctx, app, vec![]);
    let output = canvas_input(ctx, app, vec![]);
    if app.in_editor()
        && let Some(id) =
            ctx.data(|data| data.get_temp::<egui::Id>(egui::Id::unique(("icon-button", label))))
        && let Some(rail) = ctx.read_response(egui::Id::unique("edit-rail"))
    {
        for _ in 0..42 {
            let Some(response) = ctx.read_response(id) else {
                break;
            };
            if response.layer_id != rail.layer_id
                || response.interact_rect.contains(response.rect.center())
            {
                break;
            }
            let mut event = wheel_event();
            if let egui::Event::MouseWheel {
                unit,
                delta,
                source,
                ..
            } = &mut event
            {
                *source = egui::MouseWheelSource::Trackpad;
                *unit = egui::MouseWheelUnit::Point;
                delta.y = if response.rect.center().y > rail.rect.center().y {
                    -28.
                } else {
                    28.
                };
            }
            canvas_input(
                ctx,
                app,
                vec![egui::Event::PointerMoved(rail.rect.center()), event],
            );
            canvas_input(ctx, app, vec![]);
            canvas_input(ctx, app, vec![]);
        }
    }
    if matches!(
        key,
        Key::Crop
            | Key::Rectangle
            | Key::RoundedRect
            | Key::Line
            | Key::Ellipse
            | Key::Arrow
            | Key::Callout
            | Key::Freehand
            | Key::Highlighter
            | Key::TextBox
            | Key::Select
            | Key::EditTools
            | Key::AnnotationTools
            | Key::ColorTools
            | Key::Picker
            | Key::Reset
            | Key::FinishEdit
            | Key::Mosaic
            | Key::Blur
    ) {
        return icon_center(ctx, app, key);
    }
    if let Some(pos) = output
        .shapes
        .iter()
        .rev()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(t)
                if t.galley.text() == label
                    && shape.clip_rect.contains(t.visual_bounding_rect().center()) =>
            {
                Some(t.visual_bounding_rect().center())
            }
            _ => None,
        })
    {
        return pos;
    }
    icon_center(ctx, app, key)
}

pub(super) fn click_tool(ctx: &egui::Context, app: &mut Viewrs, key: Key) {
    let pos = tool_position(ctx, app, key);
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let mut output = ctx.run_ui(
        egui::RawInput {
            events: vec![egui::Event::PointerMoved(pos), button(true), button(false)],
            ..Default::default()
        },
        |ui| app.show(ui),
    );
    output.textures_delta.clear();
}

#[test]
fn pixel_toolbar_clicks_submit_once_and_resize_modal_blocks_shortcuts() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded_app(&ctx, &album);
    app.switch_language();
    click_tool(&ctx, &mut app, Key::RotateRight);
    settle_job(&ctx, &mut app);
    assert_eq!(
        app.session()
            .unwrap()
            .working
            .as_ref()
            .unwrap()
            .history
            .undo_len(),
        1
    );
    click_tool(&ctx, &mut app, Key::Resize);
    assert!(app.pixel.modal());
    let before = app.canvas.percent();
    for key in [
        InputKey::ArrowRight,
        InputKey::B,
        InputKey::Plus,
        InputKey::T,
    ] {
        frame(&ctx, &mut app, Some(key), false);
    }
    assert!(app.pending.is_none());
    assert!(!app.on_top);
    assert_eq!(app.canvas.background, Background::Checkerboard);
    assert_eq!(app.canvas.percent(), before);
    frame(&ctx, &mut app, Some(InputKey::Escape), false);
    assert!(!app.pixel.modal());
    app.edit(
        &ctx,
        EditRequest::Resize(
            ImageSize {
                width: 8193,
                height: 1,
            },
            viewrs_edit::ResampleFilter::Nearest,
        ),
    );
    assert_eq!(app.viewer.error, Some(Key::InvalidSize));
    assert!(!app.busy());
    frame(&ctx, &mut app, None, false);
    click_tool(&ctx, &mut app, Key::Crop);
    assert!(app.pixel.active());
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                Default::default(),
                egui::vec2(320.0, 240.0),
            )),
            ..Default::default()
        },
        |ui| app.show(ui),
    );
    output.textures_delta.clear();
    let texture = app.session().unwrap().texture.id();
    assert!(output.shapes.iter().any(|shape|matches!(&shape.shape,egui::Shape::Mesh(mesh) if mesh.texture_id==texture && shape.clip_rect.height()>100.0)));
    frame(&ctx, &mut app, Some(InputKey::Escape), false);
    assert!(!app.pixel.active());
}

pub(super) fn canvas_input(
    ctx: &egui::Context,
    app: &mut Viewrs,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    let mut out = ctx.run_ui(
        egui::RawInput {
            events,
            ..Default::default()
        },
        |ui| app.show(ui),
    );
    out.textures_delta.clear();
    out
}

fn draw_gesture(ctx: &egui::Context, app: &mut Viewrs, start: egui::Pos2, end: egui::Pos2) {
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: egui::Modifiers::NONE,
    };
    canvas_input(
        ctx,
        app,
        vec![
            egui::Event::PointerMoved(start),
            button(start, true),
            egui::Event::PointerMoved(end),
            button(end, false),
        ],
    );
}

pub(super) fn annotation_app(ctx: &egui::Context, album: &Album) -> Viewrs {
    let mut app = loaded_app(ctx, album);
    app.switch_language();
    click_tool(ctx, &mut app, Key::AnnotationTools);
    settle_job(ctx, &mut app);
    assert!(app.annotating);
    assert!(!app.dirty());
    let session = app.session().unwrap();
    assert_eq!(session.texture.id(), session.original.id());
    assert!(session.working.is_some());
    app.edit(
        ctx,
        EditRequest::Resize(
            ImageSize {
                width: 320,
                height: 240,
            },
            viewrs_edit::ResampleFilter::Nearest,
        ),
    );
    settle_job(ctx, &mut app);
    app
}

fn start_text(ctx: &egui::Context, app: &mut Viewrs) {
    click_tool(ctx, app, Key::TextBox);
    assert_eq!(
        app.annotation.card_title(),
        Key::TextBox,
        "{:?}",
        app.islands
    );
    let center = app.canvas_rect.center();
    draw_gesture(
        ctx,
        app,
        center - egui::vec2(85.0, 36.0),
        center + egui::vec2(85.0, 36.0),
    );
    assert!(app.annotation.editing());
    frame(ctx, app, None, false);
    canvas_input(ctx, app, vec![egui::Event::Text("Bt+01".into())]);
}

#[test]
fn chrome_fullscreen_close_consumes_inline_input_and_preserves_failed_drafts() {
    for reject in [false, true] {
        let ctx = egui::Context::default();
        let album = Album::new();
        let mut app = annotation_app(&ctx, &album);
        start_text(&ctx, &mut app);
        frame(&ctx, &mut app, None, true);
        if reject {
            let work = app
                .viewer
                .current_image
                .as_mut()
                .unwrap()
                .session
                .working
                .as_mut()
                .unwrap();
            work.history
                .set_limits(viewrs_core::HistoryLimits::new(16, None));
            work.history.mark_saved();
        }
        let pos = icon_center(&ctx, &app, Key::Close);
        assert!(app.fullscreen && chrome::controls_rect(ctx.content_rect()).contains(pos));
        let out = canvas_input(
            &ctx,
            &mut app,
            vec![
                egui::Event::Paste("final".repeat(10)),
                egui::Event::PointerMoved(pos),
                chrome_pointer(pos, true),
                chrome_pointer(pos, false),
            ],
        );
        assert!(
            !out.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .contains(&ViewportCommand::Close)
        );
        if reject {
            assert!(app.annotation.editing() && app.pending.is_none());
            assert_eq!(app.viewer.error, Some(Key::EditBudgetExceeded));
        } else {
            assert!(matches!(app.pending, Some(PendingAction::Close)));
            assert!(app.session().unwrap().annotations().unwrap().annotations().iter().any(
                |item|matches!(&item.kind, AnnotationKind::TextBox{text,..} if text==&format!("Bt+01{}", "final".repeat(10)))));
        }
    }
}

#[test]
fn annotation_text_focus_blocks_viewer_and_commits_before_switch_or_close() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = annotation_app(&ctx, &album);
    start_text(&ctx, &mut app);
    let zoom = app.canvas.percent();
    canvas_input(
        &ctx,
        &mut app,
        vec![
            press(InputKey::B, egui::Modifiers::NONE),
            press(InputKey::T, egui::Modifiers::NONE),
            press(InputKey::ArrowRight, egui::Modifiers::NONE),
            press(InputKey::Plus, egui::Modifiers::NONE),
            egui::Event::Copy,
            press(InputKey::C, egui::Modifiers::CTRL),
            press(InputKey::S, egui::Modifiers::CTRL),
        ],
    );
    assert_eq!(app.canvas.percent(), zoom);
    assert_eq!(app.canvas.background, Background::Checkerboard);
    assert!(!app.on_top && !app.busy() && app.pending.is_none() && app.export.is_none());
    assert!(app.annotation.editing());
    let edit_id = ctx.memory(|m| m.focused()).unwrap();
    assert!(egui::TextEdit::load_state(&ctx, edit_id).is_some());
    let pos = tool_position(&ctx, &mut app, Key::EditTools);
    canvas_input(
        &ctx,
        &mut app,
        vec![
            egui::Event::Text("X".into()),
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            },
        ],
    );
    assert!(!app.annotation.editing());
    assert!(!ctx.memory(|m| m.has_focus(edit_id)));
    assert!(egui::TextEdit::load_state(&ctx, edit_id).is_none());
    canvas_input(
        &ctx,
        &mut app,
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        }],
    );
    assert!(!app.annotating && !app.annotation.editing());
    let has_text = |app: &Viewrs| {
        app.session()
            .unwrap()
            .annotations()
            .unwrap()
            .annotations()
            .iter()
            .all(|item| matches!(&item.kind,AnnotationKind::TextBox{text,..} if text=="Bt+01X"))
    };
    assert!(has_text(&app));
    click_tool(&ctx, &mut app, Key::AnnotationTools);
    start_text(&ctx, &mut app);
    let mut input = egui::RawInput::default();
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .events
        .push(egui::ViewportEvent::Close);
    let mut mock = eframe::Frame::_new_kittest();
    input.events.push(egui::Event::Text("X".into()));
    let edit_id = ctx.memory(|m| m.focused()).unwrap();
    let logic = ctx.run_logic(&input, |ctx| eframe::App::logic(&mut app, ctx, &mut mock));
    assert!(
        logic.viewport_commands[&egui::ViewportId::ROOT].contains(&ViewportCommand::CancelClose)
    );
    assert!(app.pending.is_none() && app.annotation.editing());
    let mut output = ctx.run_ui(input, |ui| app.show(ui));
    output.textures_delta.clear();
    assert!(matches!(app.pending, Some(PendingAction::Close)));
    assert!(!app.annotation.editing());
    assert!(egui::TextEdit::load_state(&ctx, edit_id).is_none());
    assert_eq!(
        app.session()
            .unwrap()
            .annotations()
            .unwrap()
            .annotations()
            .len(),
        2
    );
    assert!(has_text(&app));
}

#[test]
fn preview_draws_in_document_order_and_preserves_selection_layout_and_busy_snapshot() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = annotation_app(&ctx, &album);
    let original = app.canvas_rect;
    for tool in [
        Key::Rectangle,
        Key::RoundedRect,
        Key::Ellipse,
        Key::Line,
        Key::Arrow,
        Key::Freehand,
        Key::Highlighter,
        Key::Callout,
    ] {
        click_tool(&ctx, &mut app, tool);
        let center = app.canvas_rect.center();
        draw_gesture(
            &ctx,
            &mut app,
            center - egui::vec2(65.0, 35.0),
            center + egui::vec2(65.0, 35.0),
        );
    }
    let doc = app.session().unwrap().annotations().unwrap();
    assert_eq!(doc.annotations().len(), 8);
    assert_eq!(doc.next_callout_number(), 2);
    click_tool(&ctx, &mut app, Key::Select);
    let point = app.canvas_rect.center() - egui::vec2(65.0, 35.0);
    draw_gesture(&ctx, &mut app, point, point);
    assert!(app.annotation.selected().is_some());
    let output = canvas_input(&ctx, &mut app, vec![]);
    assert_eq!(app.canvas_rect, original);
    let shapes = &output.shapes;
    let tag=shapes.iter().position(|shape| {
        matches!(&shape.shape,egui::Shape::Text(t) if t.galley.text()=="1" && app.canvas_rect.contains(t.pos))
    }).unwrap();
    assert!(
        shapes[..tag]
            .iter()
            .any(|shape| matches!(&shape.shape, egui::Shape::Ellipse(_)))
    );
    assert!(
        shapes[tag + 1..]
            .iter()
            .any(|shape| matches!(&shape.shape,egui::Shape::Circle(circle) if circle.radius==4.0))
    );
    app.history(&ctx, false);
    assert!(app.busy());
    assert_eq!(
        app.session()
            .unwrap()
            .annotations()
            .unwrap()
            .annotations()
            .len(),
        8
    );
    settle_job(&ctx, &mut app);
    assert_eq!(
        app.session()
            .unwrap()
            .annotations()
            .unwrap()
            .next_callout_number(),
        1
    );
    app.history(&ctx, true);
    settle_job(&ctx, &mut app);
    assert_eq!(
        app.session()
            .unwrap()
            .annotations()
            .unwrap()
            .next_callout_number(),
        2
    );
}

#[test]
fn inline_text_is_committed_before_focus_loss_and_dropped_file_guard() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = annotation_app(&ctx, &album);
    start_text(&ctx, &mut app);
    let mut out = ctx.run_ui(
        egui::RawInput {
            focused: false,
            events: vec![egui::Event::WindowFocused(false)],
            ..Default::default()
        },
        |ui| app.show(ui),
    );
    out.textures_delta.clear();
    assert!(!app.annotation.editing());
    frame(&ctx, &mut app, None, false);
    start_text(&ctx, &mut app);
    let edit_id = ctx.memory(|m| m.focused()).unwrap();
    let mut out = ctx.run_ui(
        egui::RawInput {
            events: vec![egui::Event::Paste("Y".into())],
            dropped_files: vec![std::sync::Arc::new(Dropped(album.0.join("2.pbm")))],
            ..Default::default()
        },
        |ui| app.show(ui),
    );
    out.textures_delta.clear();
    assert!(egui::TextEdit::load_state(&ctx, edit_id).is_none());
    settle_workspace(&ctx, &mut app);
    assert!(matches!(app.pending, Some(PendingAction::Replace(_))));
    assert!(!app.annotation.editing() && !app.viewer.loading());
    let items = app.session().unwrap().annotations().unwrap().annotations();
    assert_eq!(items.len(), 2);
    for (item, expected) in items.iter().zip(["Bt+01", "Bt+01Y"]) {
        assert!(matches!(&item.kind, AnnotationKind::TextBox{text,..} if text==expected));
    }
}

#[test]
fn document_and_viewer_controls_fit_default_window_in_both_languages() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded_app(&ctx, &album);
    for language in [Language::ZhCn, Language::EnUs] {
        app.config.language = language;
        frame(&ctx, &mut app, None, false);
        canvas_input(&ctx, &mut app, vec![]);
        let screen = ctx.content_rect();
        for key in [
            Key::Export,
            Key::Copy,
            Key::Inspector,
            Key::Gallery,
            Key::CompareView,
            Key::Slideshow,
            Key::Fit,
            Key::Fullscreen,
            Key::More,
            Key::Star,
            Key::Filmstrip,
            Key::ZoomIn,
            Key::ZoomOut,
            Key::Previous,
            Key::Next,
        ] {
            assert!(screen.contains(icon_center(&ctx, &app, key)), "{key:?}");
        }
        click_tool(&ctx, &mut app, Key::EditTools);
        frame(&ctx, &mut app, None, false);
        for key in [Key::Compare, Key::Undo, Key::Redo] {
            assert!(screen.contains(icon_center(&ctx, &app, key)), "{key:?}");
        }
        click_tool(&ctx, &mut app, Key::FinishEdit);
        click_tool(&ctx, &mut app, Key::More);
        for key in [Key::OnTop, Key::SwitchLanguage] {
            assert!(
                screen.contains(tool_position(&ctx, &mut app, key)),
                "{key:?}"
            );
        }
        frame(&ctx, &mut app, Some(InputKey::Escape), false);
    }
}

#[test]
fn held_comparison_uses_original_texture_without_annotations_and_restores_view() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = annotation_app(&ctx, &album);
    click_tool(&ctx, &mut app, Key::Callout);
    let center = app.canvas_rect.center();
    draw_gesture(&ctx, &mut app, center, center);
    frame(&ctx, &mut app, Some(InputKey::Plus), false);
    let before = app.canvas.view.as_ref().unwrap().transform;
    let original = app.session().unwrap().original.id();
    let edited = app.session().unwrap().texture.id();
    assert_ne!(original, edited);
    let render = |app: &mut Viewrs, events, compare: bool| {
        let out = canvas_input(&ctx, app, events);
        assert_eq!(app.comparing, compare);
        for (id, visible) in [(original, compare), (edited, !compare)] {
            assert_eq!(
                out.shapes
                    .iter()
                    .any(|s| matches!(&s.shape,egui::Shape::Mesh(mesh) if mesh.texture_id==id)),
                visible
            );
        }
        assert_eq!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="1" && app.canvas_rect.contains(t.pos))),!compare);
    };
    let key = InputKey::Backslash;
    render(&mut app, vec![press(key, egui::Modifiers::NONE)], true);
    render(&mut app, vec![], true);
    render(
        &mut app,
        vec![egui::Event::Key {
            key,
            pressed: false,
            physical_key: None,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
        false,
    );
    let pos = tool_position(&ctx, &mut app, Key::Compare);
    let button = |pressed| egui::Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: egui::Modifiers::NONE,
    };
    render(
        &mut app,
        vec![egui::Event::PointerMoved(pos), button(true)],
        true,
    );
    render(&mut app, vec![button(false)], false);
    assert_eq!(app.canvas.view.as_ref().unwrap().transform, before);
}

#[test]
fn edit_annotate_copy_and_save_as_round_trip_preserves_the_open_source_and_history() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = annotation_app(&ctx, &album);
    let source = album.0.join("1.pbm");
    let input = fs::read(&source).unwrap();
    let original = app.session().unwrap().original.id();
    click_tool(&ctx, &mut app, Key::Callout);
    let center = app.canvas_rect.center();
    draw_gesture(&ctx, &mut app, center, center);
    for event in [egui::Event::Copy, press(InputKey::C, egui::Modifiers::CTRL)] {
        canvas_input(&ctx, &mut app, vec![event]);
        settle_job(&ctx, &mut app);
        assert_eq!(app.notice.map(|n| n.0), Some(Key::Copied));
        assert!(app.dirty());
        app.notice = None;
    }
    canvas_input(
        &ctx,
        &mut app,
        vec![press(InputKey::S, egui::Modifiers::CTRL)],
    );
    assert!(app.export.is_some());
    canvas_input(
        &ctx,
        &mut app,
        vec![
            egui::Event::Copy,
            press(InputKey::Backslash, egui::Modifiers::NONE),
            press(InputKey::B, egui::Modifiers::NONE),
            press(InputKey::ArrowRight, egui::Modifiers::NONE),
        ],
    );
    assert!(!app.comparing && !app.busy() && app.pending.is_none());
    assert_eq!(app.canvas.background, Background::Checkerboard);
    click_tool(&ctx, &mut app, Key::Export);
    settle_job(&ctx, &mut app);
    assert_eq!(app.notice.map(|n| n.0), Some(Key::ExifStripped));
    assert!(!app.dirty() && app.export.is_none());
    assert_eq!(fs::read(&source).unwrap(), input);
    assert_eq!(app.viewer.current_image.as_ref().unwrap().path, source);
    assert_eq!(app.session().unwrap().original.id(), original);
    let path = album.0.join("1-edited.png");
    let decoded =
        viewrs_codec::decode_path(&path, &Default::default(), &CancelToken::new()).unwrap();
    let work = app.session().unwrap().working.as_ref().unwrap();
    assert_eq!(decoded.size(), work.state.pixels.size());
    assert_ne!(decoded.as_rgba_buffer(), work.state.pixels.as_ref());
    let expected = viewrs_annotate::composite_annotations(
        &work.state.pixels,
        &work.state.annotations,
        &crate::platform::annotation_fonts(&ctx).raster,
        &CancelToken::new(),
    )
    .unwrap();
    assert_eq!(decoded.as_rgba_buffer(), &expected);
    assert_eq!(fs::read_dir(&album.0).unwrap().count(), 3);
    canvas_input(
        &ctx,
        &mut app,
        vec![egui::Event::Key {
            key: InputKey::Backslash,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(!app.comparing);
    app.history(&ctx, false);
    settle_job(&ctx, &mut app);
    assert!(app.dirty());
    app.history(&ctx, true);
    settle_job(&ctx, &mut app);
    assert!(!app.dirty());
}

#[test]
fn unsaved_navigation_retries_after_cancel_and_failure_only_continues_on_success() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = edited_app(&ctx, &album);
    app.switch_language();
    frame(&ctx, &mut app, Some(InputKey::ArrowRight), false);
    for attempt in 0..3 {
        frame(&ctx, &mut app, None, false);
        assert!(matches!(app.pending, Some(PendingAction::Keyboard(..))));
        assert!(app.dirty() && !app.viewer.loading());
        click_tool(&ctx, &mut app, Key::Save);
        frame(&ctx, &mut app, None, false);
        assert!(app.export.is_some());
        if attempt == 0 {
            click_tool(&ctx, &mut app, Key::Cancel);
        } else {
            if attempt == 1 {
                app.export
                    .as_mut()
                    .unwrap()
                    .picked(Some(album.0.join("missing/failed.png")));
            }
            click_tool(&ctx, &mut app, Key::Export);
            settle_job(&ctx, &mut app);
            if attempt == 1 {
                assert_eq!(app.viewer.error, Some(Key::InvalidPath));
            }
        }
        assert!(app.export.is_none());
    }
    assert!(app.pending.is_none() && album.0.join("1-edited.png").is_file());
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.viewer.loading() {
        frame(&ctx, &mut app, None, false);
        assert!(Instant::now() < deadline);
    }
    assert_eq!(
        app.viewer.current_image.as_ref().unwrap().path,
        album.0.join("2.pbm")
    );
    assert!(!app.dirty());
}

#[test]
fn confirmed_overwrite_keeps_opening_reference_and_reversible_working_document() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let source = album.0.join("source.png");
    let pixels = RgbaBuffer::new(
        ImageSize {
            width: 2,
            height: 1,
        },
        vec![255, 0, 0, 255, 0, 0, 255, 255],
    )
    .unwrap();
    viewrs_codec::export_to_path(&pixels, &source, &Default::default(), &CancelToken::new())
        .unwrap();
    let initial = fs::read(&source).unwrap();
    let mut app = Viewrs::new(
        AppConfig {
            language: Language::EnUs,
            ..Default::default()
        },
        false,
        vec![source.clone()],
        ctx.clone(),
        8192,
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !app.editable() {
        frame(&ctx, &mut app, None, false);
        assert!(Instant::now() < deadline);
    }
    let original = app.session().unwrap().original.id();
    app.edit(&ctx, EditRequest::Flip(viewrs_edit::FlipAxis::Horizontal));
    settle_job(&ctx, &mut app);
    click_tool(&ctx, &mut app, Key::Export);
    frame(&ctx, &mut app, None, false);
    click_tool(&ctx, &mut app, Key::OverwriteSource);
    settle_job(&ctx, &mut app);
    assert!(app.export.is_some() && app.dirty());
    assert_eq!(fs::read(&source).unwrap(), initial);
    frame(&ctx, &mut app, None, false);
    click_tool(&ctx, &mut app, Key::Replace);
    settle_job(&ctx, &mut app);
    assert!(!app.dirty() && app.export.is_none());
    let session = app.session().unwrap();
    assert_eq!(session.source.as_rgba_buffer().unwrap(), &pixels);
    assert_eq!(session.original.id(), original);
    assert!(session.can_undo());
    let saved =
        viewrs_codec::decode_path(&source, &Default::default(), &CancelToken::new()).unwrap();
    assert_ne!(saved.as_rgba_buffer(), &pixels);
    assert_eq!(
        saved.as_rgba_buffer(),
        session.working.as_ref().unwrap().state.pixels.as_ref()
    );
    app.history(&ctx, false);
    settle_job(&ctx, &mut app);
    assert!(app.dirty());
    assert_eq!(
        app.session()
            .unwrap()
            .working
            .as_ref()
            .unwrap()
            .state
            .pixels
            .as_ref(),
        &pixels
    );
}

#[test]
fn close_during_resize_can_save_the_dirty_image_before_exiting() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = edited_app(&ctx, &album);
    app.switch_language();
    click_tool(&ctx, &mut app, Key::Resize);
    assert!(app.pixel.modal() && app.dirty());
    let mut input = egui::RawInput::default();
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .events
        .push(egui::ViewportEvent::Close);
    let mut mock = eframe::Frame::_new_kittest();
    let mut output = ctx.run_ui(input, |ui| {
        eframe::App::logic(&mut app, ui.ctx(), &mut mock);
        app.show(ui);
    });
    output.textures_delta.clear();
    assert!(
        output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .contains(&ViewportCommand::CancelClose)
    );
    assert!(!app.pixel.modal() && matches!(app.pending, Some(PendingAction::Close)));
    frame(&ctx, &mut app, None, false);
    click_tool(&ctx, &mut app, Key::Save);
    frame(&ctx, &mut app, None, false);
    assert!(app.export.is_some() && app.dirty());
    click_tool(&ctx, &mut app, Key::Export);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let commands = frame(&ctx, &mut app, None, false);
        if commands.contains(&ViewportCommand::Close) {
            break;
        }
        assert!(app.busy() && Instant::now() < deadline);
    }
    assert!(!app.dirty() && app.pending.is_none());
    assert!(album.0.join("1-edited.png").is_file());
}

pub(super) fn loaded_media(ctx: &egui::Context, path: PathBuf) -> Viewrs {
    let mut app = Viewrs::new(AppConfig::default(), true, vec![path], ctx.clone(), 8192).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.session().is_none() || app.viewer.loading() {
        frame(ctx, &mut app, None, false);
        assert!(Instant::now() < deadline, "{:?}", app.viewer.error);
    }
    app
}

#[test]
fn animated_frame_is_frozen_for_annotation_and_protected_on_export_then_released() {
    let album = Album::new();
    let path = album.0.join("anim.gif");
    let mut gif = b"GIF89a\x01\0\x01\0\x80\0\0\xff\0\0\0\0\xff".to_vec();
    for code in [0x44, 0x4c] {
        gif.extend_from_slice(b"\x21\xf9\x04\0\xff\0\0\0\x2c\0\0\0\0\x01\0\x01\0\0\x02\x02");
        gif.extend([code, 1, 0]);
    }
    gif.push(0x3b);
    fs::write(&path, &gif).unwrap();
    let ctx = egui::Context::default();
    let mut app = loaded_media(&ctx, path.clone());
    assert!(app.session().unwrap().source.animated());
    app.filmstrip.expanded = true;
    app.success(&ctx, Key::Copied);
    for _ in 0..3 {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(320., 240.),
                )),
                ..Default::default()
            },
            |ui| app.show(ui),
        );
        output.textures_delta.clear();
        let bounds = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.text() == text(app.language(), Key::Copied) => {
                    Some(t.visual_bounding_rect())
                }
                _ => None,
            })
            .unwrap();
        assert!(
            app.islands.iter().all(|r| !r.intersects(bounds)),
            "{bounds:?} {:?}",
            app.islands
        );
    }
    app.filmstrip.expanded = false;
    frame(&ctx, &mut app, None, false);
    click_tool(&ctx, &mut app, Key::NextFrame);
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.session().unwrap().source.frame != 1 {
        frame(&ctx, &mut app, None, false);
        assert!(Instant::now() < deadline);
    }
    app.set_annotating(&ctx, true);
    settle_job(&ctx, &mut app);
    assert!(app.viewer.current_image.as_ref().unwrap().frozen);
    assert_eq!(
        app.session()
            .unwrap()
            .working
            .as_ref()
            .unwrap()
            .state
            .pixels
            .as_bytes(),
        &[0, 0, 255, 255]
    );
    app.set_annotating(&ctx, false);
    frame(&ctx, &mut app, None, false);
    assert!(!app.viewer.current_image.as_ref().unwrap().frozen);
    let animated_tab = app.viewer.tabs.active().unwrap();
    let frame_id = app.session().unwrap().texture.id();
    let weak = std::sync::Arc::downgrade(&app.session().unwrap().source);
    app.request(&ctx, PendingAction::NewTab(album.image("other.pbm")));
    settle_workspace(&ctx, &mut app);
    assert!(weak.upgrade().is_none() && ctx.tex_manager().read().meta(frame_id).is_none());
    app.request(&ctx, PendingAction::Activate(animated_tab));
    settle_workspace(&ctx, &mut app);
    assert_eq!(app.session().unwrap().source.frame, 1);
    let alias = album.0.join(".").join("anim.gif");
    app.viewer
        .current_image
        .as_mut()
        .unwrap()
        .session
        .start(
            &ctx,
            Job::Export {
                source: path.clone(),
                request: export::ExportRequest::new(alias, Default::default()),
                fonts: Default::default(),
            },
        )
        .unwrap();
    settle_job(&ctx, &mut app);
    assert_eq!(app.viewer.error, Some(Key::AnimationProtected));
    assert_eq!(fs::read(&path).unwrap(), gif);
    let old = std::sync::Arc::downgrade(&app.session().unwrap().source);
    app.request(&ctx, PendingAction::Open(vec![album.image("still.pbm")]));
    while app.viewer.loading() {
        frame(&ctx, &mut app, None, false);
        assert!(Instant::now() < deadline);
    }
    assert!(old.upgrade().is_none());
    assert!(!app.session().unwrap().source.animated());
    app.viewer.shutdown();
}

#[test]
fn svg_edit_skips_debounce_and_uses_latest_bitmap_until_after_undo() {
    let album = Album::new();
    let path = album.0.join("drawing.svg");
    fs::write(&path,br#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20"/></svg>"#).unwrap();
    let ctx = egui::Context::default();
    let mut app = loaded_media(&ctx, path);
    frame(&ctx, &mut app, Some(InputKey::Plus), false);
    assert!(app.needs_snapshot(&ctx));
    app.open_export(&ctx);
    assert!(app.snapshot_action.is_some());
    app.cancel_snapshot();
    assert!(app.export.is_none());
    app.edit(&ctx, EditRequest::Rotate(viewrs_edit::QuarterTurn::Cw90));
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.snapshot_action.is_some() || app.busy() {
        frame(&ctx, &mut app, None, false);
        assert!(Instant::now() < deadline);
    }
    let session = app.session().unwrap();
    assert_eq!(
        session.source.size(),
        viewrs_core::ImageSize {
            width: 48,
            height: 24
        }
    );
    assert_eq!(
        session.size,
        viewrs_core::ImageSize {
            width: 24,
            height: 48
        }
    );
    app.history(&ctx, false);
    settle_job(&ctx, &mut app);
    frame(&ctx, &mut app, Some(InputKey::Plus), false);
    assert!(app.viewer.current_image.as_ref().unwrap().frozen);
    assert!(app.session().unwrap().can_redo());
    assert!(!app.needs_snapshot(&ctx));
    app.viewer.shutdown();
}

#[test]
fn themes_follow_system_from_first_frame_without_overwriting_language_preference() {
    use viewrs_core::ThemeMode;
    let ctx = egui::Context::default();
    let mut app = Viewrs::new(AppConfig::default(), false, vec![], ctx.clone(), 8192).unwrap();
    for (mode, system_theme, dark) in [
        (ThemeMode::Light, None, false),
        (ThemeMode::Dark, Some(egui::Theme::Light), true),
        (ThemeMode::System, Some(egui::Theme::Light), false),
        (ThemeMode::System, None, true),
    ] {
        app.config.theme = mode;
        let mut output = ctx.run_ui(
            egui::RawInput {
                system_theme,
                ..Default::default()
            },
            |ui| {
                app.show(ui);
                assert_eq!(ui.visuals().dark_mode, dark);
            },
        );
        output.textures_delta.clear();
        assert_eq!(app.language(), Language::EnUs);
        assert_eq!(app.config.language, Language::ZhCn);
    }
}

#[test]
fn remapped_copy_compare_and_background_respect_modals_and_releases() {
    use viewrs_core::BindableAction;
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded_app(&ctx, &album);
    let none = egui::Modifiers::NONE;
    for (action, key, mods) in [
        (BindableAction::Copy, InputKey::K, none),
        (
            BindableAction::CycleBackground,
            InputKey::C,
            egui::Modifiers::CTRL,
        ),
        (BindableAction::Compare, InputKey::Q, none),
    ] {
        app.config
            .input
            .rebind(action, settings::chord(key, mods).unwrap())
            .unwrap();
    }
    frame(&ctx, &mut app, Some(InputKey::B), false);
    assert_eq!(app.canvas.background, Background::Checkerboard);
    canvas_input(&ctx, &mut app, vec![egui::Event::Copy]);
    assert_eq!(app.canvas.background, Background::Black);
    assert!(!app.busy());
    canvas_input(&ctx, &mut app, vec![press(InputKey::Q, none)]);
    assert!(app.comparing);
    frame(&ctx, &mut app, Some(InputKey::Q), false);
    assert!(!app.comparing);
    app.settings.open = true;
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                Default::default(),
                egui::vec2(320., 240.),
            )),
            events: vec![egui::Event::Copy, press(InputKey::K, none)],
            ..Default::default()
        },
        |ui| app.show(ui),
    );
    output.textures_delta.clear();
    assert_eq!(app.canvas.background, Background::Black);
    assert!(!app.busy());
    assert!(app.settings.open);
}

fn wheel_event() -> egui::Event {
    egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0., -1.),
        source: egui::MouseWheelSource::Wheel,
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
    }
}

#[test]
fn wheel_navigation_uses_unsaved_guard_only_over_canvas() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = edited_app(&ctx, &album);
    app.config.input.wheel = viewrs_core::WheelBehavior::Navigate;
    let before = app.canvas.percent();
    canvas_input(
        &ctx,
        &mut app,
        vec![
            egui::Event::PointerMoved(egui::pos2(40., 34.)),
            wheel_event(),
        ],
    );
    assert!(app.pending.is_none());
    let center = app.canvas_rect.center();
    canvas_input(
        &ctx,
        &mut app,
        vec![egui::Event::PointerMoved(center), wheel_event()],
    );
    assert!(matches!(
        app.pending,
        Some(PendingAction::Navigate(InputKey::ArrowRight))
    ));
    assert_eq!(app.canvas.percent(), before);
    assert!(app.dirty());
}

#[test]
fn filmstrip_click_waits_for_discard_and_preserves_directory_generation() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = edited_app(&ctx, &album);
    assert!(!app.filmstrip.expanded);
    click_tool(&ctx, &mut app, Key::Filmstrip);
    assert!(app.filmstrip.expanded);
    frame(&ctx, &mut app, None, false);
    frame(&ctx, &mut app, None, false);
    let generation = app.viewer.directory_gen;
    let strip = ctx
        .read_response(egui::Id::unique("filmstrip"))
        .unwrap()
        .rect;
    let pos = egui::pos2(strip.left() + 116., strip.center().y);
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    canvas_input(
        &ctx,
        &mut app,
        vec![egui::Event::PointerMoved(pos), button(true), button(false)],
    );
    assert!(matches!(app.pending, Some(PendingAction::Select(1))));
    assert!(app.dirty());
    assert_eq!(app.viewer.directory().unwrap().current_index(), Some(0));
    app.discard_pending(&ctx);
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.viewer.loading() {
        frame(&ctx, &mut app, None, false);
        assert!(Instant::now() < deadline);
    }
    assert_eq!(app.viewer.directory().unwrap().current_index(), Some(1));
    assert_eq!(app.viewer.directory_gen, generation);
    assert!(!app.dirty());
    app.request(&ctx, PendingAction::Select(usize::MAX));
    assert!(!app.viewer.loading());
}

#[test]
fn settings_capture_uses_escape_before_closing_and_binds_without_firing_global_actions() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded_app(&ctx, &album);
    click_tool(&ctx, &mut app, Key::Settings);
    assert!(app.settings.open);
    frame(&ctx, &mut app, None, false);
    click_tool(&ctx, &mut app, Key::ShortcutArrowLeft);
    frame(&ctx, &mut app, Some(InputKey::Escape), false);
    assert!(app.settings.open);
    click_tool(&ctx, &mut app, Key::ShortcutArrowLeft);
    canvas_input(
        &ctx,
        &mut app,
        vec![
            press(InputKey::ControlLeft, egui::Modifiers::CTRL),
            press(InputKey::G, egui::Modifiers::CTRL),
        ],
    );
    assert_eq!(
        app.config
            .input
            .action_for(settings::chord(InputKey::G, egui::Modifiers::CTRL).unwrap()),
        Some(viewrs_core::BindableAction::Previous)
    );
    assert!(!app.viewer.loading());
    frame(&ctx, &mut app, Some(InputKey::Escape), false);
    assert!(!app.settings.open);
}

#[test]
fn preview_is_transient_and_apply_and_undo_preserve_committed_snapshots() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded_app(&ctx, &album);
    let source = app.session().unwrap().committed();
    click_tool(&ctx, &mut app, Key::ColorTools);
    click_tool(&ctx, &mut app, Key::Cool);
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.canvas.color_preview.is_none() {
        frame(&ctx, &mut app, None, false);
        assert!(Instant::now() < deadline);
    }
    assert!(!app.dirty());
    assert!(source.same(&app.session().unwrap().committed()));
    frame(&ctx, &mut app, Some(InputKey::Escape), false);
    assert!(app.canvas.color_preview.is_none() && !app.color.open);
    app.begin_color(&ctx);
    app.apply_color(&ctx);
    assert!(!app.busy() && !app.dirty());
    app.begin_color(&ctx);
    app.color.adjustment.sliders.exposure = -1.;
    app.apply_color(&ctx);
    settle_job(&ctx, &mut app);
    let edited = app.session().unwrap().committed();
    assert!(app.dirty() && app.last_title.starts_with('*'));
    assert_eq!(edited.pixels().unwrap().as_bytes(), &[128, 128, 128, 255]);
    app.history(&ctx, false);
    settle_job(&ctx, &mut app);
    assert!(!app.dirty());
    assert_eq!(
        app.session().unwrap().committed().pixels().unwrap(),
        source.pixels().unwrap()
    );
    assert_eq!(edited.pixels().unwrap().as_bytes(), &[128, 128, 128, 255]);
    app.history(&ctx, true);
    settle_job(&ctx, &mut app);
    assert_eq!(
        app.session().unwrap().committed().pixels().unwrap(),
        edited.pixels().unwrap()
    );
}

#[test]
fn applying_preset_before_navigation_still_requires_unsaved_decision() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded_app(&ctx, &album);
    app.begin_color(&ctx);
    app.color.adjustment.sliders.brightness = -10.;
    click_tool(&ctx, &mut app, Key::Sepia);
    assert!(app.color.adjustment.sliders.is_identity());
    app.request(&ctx, PendingAction::Select(1));
    assert!(app.color.modal() && app.pending.is_none());
    assert!(!app.viewer.loading());
    frame(&ctx, &mut app, None, false);
    click_tool(&ctx, &mut app, Key::Apply);
    settle_job(&ctx, &mut app);
    assert!(!app.color.open && app.dirty());
    assert!(matches!(app.pending, Some(PendingAction::Select(1))));
    assert_eq!(app.viewer.directory().unwrap().current_index(), Some(0));
    assert_eq!(
        app.session()
            .unwrap()
            .working
            .as_ref()
            .unwrap()
            .history
            .undo_len(),
        1
    );
    assert_eq!(
        app.session()
            .unwrap()
            .committed()
            .pixels()
            .unwrap()
            .as_bytes(),
        &[255, 255, 239, 255]
    );
}

#[test]
fn color_guard_protects_copy_export_mode_changes_and_minimized_close() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded_app(&ctx, &album);
    app.begin_color(&ctx);
    app.color.adjustment.sliders.sharpen = 20.;
    app.copy_image(&ctx);
    assert!(app.color.modal() && !app.busy());
    frame(&ctx, &mut app, None, false);
    frame(&ctx, &mut app, Some(InputKey::Escape), false);
    assert!(app.color.open && !app.color.modal());
    app.open_export(&ctx);
    assert!(app.color.modal() && app.export.is_none());
    frame(&ctx, &mut app, None, false);
    click_tool(&ctx, &mut app, Key::Discard);
    assert!(app.export.is_some() && !app.color.open);
    app.export = None;
    app.begin_color(&ctx);
    app.color.adjustment.sliders.tint = 20.;
    app.set_annotating(&ctx, true);
    assert!(app.color.modal() && !app.annotating);
    app.color.pending = None;
    let mut input = egui::RawInput::default();
    let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
    viewport.minimized = Some(true);
    viewport.events.push(egui::ViewportEvent::Close);
    let mut mock = eframe::Frame::_new_kittest();
    let logic = ctx.run_logic(&input, |ctx| eframe::App::logic(&mut app, ctx, &mut mock));
    assert!(
        logic.viewport_commands[&egui::ViewportId::ROOT].contains(&ViewportCommand::CancelClose)
    );
    assert!(matches!(
        app.color.pending,
        Some(color::AfterColor::Guard(PendingAction::Close))
    ));
    assert!(app.pending.is_none());
}

fn photo_with_exif(album: &Album) -> PathBuf {
    let path = album.0.join("photo.png");
    let pixels = RgbaBuffer::new_filled(
        ImageSize {
            width: 3,
            height: 2,
        },
        [17, 29, 31, 255],
    )
    .unwrap();
    let raw = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x01\0\0\0\0\0\0\0";
    let options = viewrs_codec::ExportOptions {
        exif_policy: viewrs_codec::ExifPolicy::PreserveNormalized,
        raw_exif: Some(raw.to_vec()),
        ..Default::default()
    };
    let outcome =
        viewrs_codec::export_to_path(&pixels, &path, &options, &CancelToken::new()).unwrap();
    assert!(outcome.exif_preserved);
    path
}

#[test]
fn remove_exif_copy_and_confirmed_overwrite_keep_edits_and_prevent_restoring_old_exif() {
    let album = Album::new();
    let path = photo_with_exif(&album);
    let ctx = egui::Context::default();
    let mut app = loaded_media(&ctx, path.clone());
    let original = app.session().unwrap().original.id();
    let original_file = fs::read(&path).unwrap();
    let has_exif = |path: &std::path::Path| {
        viewrs_codec::decode_path(path, &Default::default(), &CancelToken::new())
            .unwrap()
            .raw_exif()
            .is_some()
    };
    assert!(has_exif(&path));
    app.edit(&ctx, EditRequest::Rotate(viewrs_edit::QuarterTurn::Cw90));
    settle_job(&ctx, &mut app);
    app.inspector.open = true;
    let click_strip_exif = |app: &mut Viewrs| {
        // The histogram expands above the button when its background task finishes.
        let deadline = Instant::now() + Duration::from_secs(5);
        let channel = text(app.language(), Key::RedChannel);
        loop {
            let output = canvas_input(&ctx, app, Vec::new());
            if output.shapes.iter().any(
                |shape| matches!(&shape.shape, egui::Shape::Text(t) if t.galley.text() == channel),
            ) {
                break;
            }
            assert!(Instant::now() < deadline, "histogram did not appear");
            std::thread::yield_now();
        }
        click_tool(&ctx, app, Key::StripExif);
    };
    click_strip_exif(&mut app);
    assert!(app.export.as_ref().unwrap().strip_only);
    frame(&ctx, &mut app, None, false);
    click_tool(&ctx, &mut app, Key::Export);
    settle_job(&ctx, &mut app);
    assert_eq!(app.notice.map(|n| n.0), Some(Key::ExifStripped));
    assert_eq!(fs::read(&path).unwrap(), original_file);
    assert!(!has_exif(&album.0.join("photo-edited.png")));
    assert!(!app.session().unwrap().exif_removed);
    click_strip_exif(&mut app);
    frame(&ctx, &mut app, None, false);
    click_tool(&ctx, &mut app, Key::OverwriteSource);
    settle_job(&ctx, &mut app);
    assert!(app.export.is_some());
    assert_eq!(fs::read(&path).unwrap(), original_file);
    frame(&ctx, &mut app, None, false);
    frame(&ctx, &mut app, Some(InputKey::Enter), false);
    assert!(!app.session().unwrap().exif_removed);
    assert_eq!(fs::read(&path).unwrap(), original_file);
    frame(&ctx, &mut app, None, false);
    click_tool(&ctx, &mut app, Key::OverwriteSource);
    settle_job(&ctx, &mut app);
    frame(&ctx, &mut app, None, false);
    click_tool(&ctx, &mut app, Key::Replace);
    settle_job(&ctx, &mut app);
    assert!(app.session().unwrap().exif_removed);
    assert!(!has_exif(&path));
    assert_eq!(app.session().unwrap().original.id(), original);
    assert!(app.session().unwrap().can_undo());
    assert_eq!(app.notice.map(|n| n.0), Some(Key::ExifStripped));
    let out = canvas_input(&ctx, &mut app, Vec::new());
    assert!(out.shapes.iter().any(|shape|matches!(&shape.shape,egui::Shape::Text(t) if t.galley.text()==text(app.language(),Key::ExifMissing))));
    app.history(&ctx, false);
    settle_job(&ctx, &mut app);
    assert!(app.session().unwrap().can_redo());
    let next = album.0.join("next.png");
    let mut request = export::ExportRequest::new(next.clone(), Default::default());
    request.options.exif_policy = viewrs_codec::ExifPolicy::PreserveNormalized;
    app.viewer
        .current_image
        .as_mut()
        .unwrap()
        .session
        .start(
            &ctx,
            Job::Export {
                source: path,
                request,
                fonts: Default::default(),
            },
        )
        .unwrap();
    settle_job(&ctx, &mut app);
    assert!(!has_exif(&next));
}

#[test]
fn strip_exif_waits_for_color_guard_and_failed_output_keeps_source_metadata() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let path = photo_with_exif(&album);
    let original = fs::read(&path).unwrap();
    let mut app = loaded_media(&ctx, path.clone());
    app.begin_color(&ctx);
    app.color.adjustment.sliders.exposure = -1.;
    app.export_with_policy(&ctx, true);
    assert!(app.color.modal() && app.export.is_none());
    app.apply_color(&ctx);
    settle_job(&ctx, &mut app);
    assert!(app.dirty());
    let dialog = app.export.as_mut().unwrap();
    assert!(dialog.strip_only);
    dialog.picked(Some(album.0.join("missing").join("copy.png")));
    frame(&ctx, &mut app, None, false);
    click_tool(&ctx, &mut app, Key::Export);
    settle_job(&ctx, &mut app);
    assert_eq!(app.viewer.error, Some(Key::InvalidPath));
    assert!(!app.session().unwrap().exif_removed);
    assert!(app.dirty());
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn compact_hidpi_panels_leave_a_canvas_and_inspector_wheel_does_not_zoom() {
    let album = Album::new();
    let ctx = egui::Context::default();
    let mut app = loaded_media(&ctx, photo_with_exif(&album));
    app.inspector.open = true;
    app.filmstrip.expanded = true;
    app.begin_color(&ctx);
    let screen = egui::Rect::from_min_size(Default::default(), egui::vec2(320., 240.));
    for language in [Language::ZhCn, Language::EnUs] {
        app.config.language = language;
        for dpi in [1., 1.25, 1.5, 2.] {
            let render = |app: &mut Viewrs, events| {
                let mut input = egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(dpi);
                let mut output = ctx.run_ui(input, |ui| app.show(ui));
                output.textures_delta.clear();
                assert_eq!(output.pixels_per_point, dpi);
                output
            };
            render(&mut app, vec![]);
            let out = render(&mut app, vec![]);
            let canvas = app.canvas_rect;
            assert!(
                screen.contains_rect(canvas) && canvas.height() >= 32. && canvas.width() > 100.,
                "{canvas:?}"
            );
            let texture = app.session().unwrap().texture.id();
            assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Mesh(mesh) if mesh.texture_id==texture && canvas.contains_rect(s.clip_rect))));
            let scale = app.canvas.percent();
            let pos = ctx
                .read_response(egui::Id::unique("parameter-card"))
                .unwrap()
                .rect
                .center();
            assert!(canvas.contains(pos));
            render(
                &mut app,
                vec![egui::Event::PointerMoved(pos), wheel_event()],
            );
            assert_eq!(app.canvas.percent(), scale);
        }
    }
}

#[test]
fn tabs_release_textures_and_unedited_media_and_preserve_history() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = edited_app(&ctx, &album);
    let first = app.viewer.tabs.active().unwrap();
    let session = app.session().unwrap();
    let ids = [session.texture.id(), session.original.id()];
    assert_ne!(ids[0], ids[1]);
    app.request(&ctx, PendingAction::NewTab(album.0.join("2.pbm")));
    settle_workspace(&ctx, &mut app);
    let second = app.viewer.tabs.active().unwrap();
    assert_ne!(first, second);
    assert_eq!(app.viewer.tabs.dirty_tabs().next().unwrap().id, first);
    assert!(
        ids.iter()
            .all(|id| ctx.tex_manager().read().meta(*id).is_none())
    );
    let clean = std::sync::Arc::downgrade(&app.session().unwrap().source);
    let id = app.session().unwrap().texture.id();
    canvas_input(
        &ctx,
        &mut app,
        vec![press(InputKey::Tab, egui::Modifiers::CTRL)],
    );
    canvas_input(
        &ctx,
        &mut app,
        vec![egui::Event::Key {
            key: InputKey::Tab,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: egui::Modifiers::CTRL,
        }],
    );
    assert!(clean.upgrade().is_none());
    assert!(ctx.tex_manager().read().meta(id).is_none());
    settle_workspace(&ctx, &mut app);
    assert_eq!(app.viewer.tabs.active(), Some(first));
    assert!(app.dirty() && app.session().unwrap().can_undo());
    app.switch_language();
    app.open_export(&ctx);
    frame(&ctx, &mut app, None, false);
    click_tool(&ctx, &mut app, Key::Export);
    settle_job(&ctx, &mut app);
    assert!(!app.dirty());
    let persisted = std::sync::Arc::downgrade(&app.session().unwrap().source);
    app.request(&ctx, PendingAction::Activate(second));
    settle_workspace(&ctx, &mut app);
    canvas_input(
        &ctx,
        &mut app,
        vec![press(
            InputKey::Tab,
            egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
        )],
    );
    settle_workspace(&ctx, &mut app);
    assert!(std::sync::Arc::ptr_eq(
        &persisted.upgrade().unwrap(),
        &app.session().unwrap().source
    ));
    app.history(&ctx, false);
    settle_job(&ctx, &mut app);
    assert!(app.dirty() && app.session().unwrap().can_redo());
}

#[test]
fn tabs_close_single_dirty_then_last_clean_keeps_window() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = edited_app(&ctx, &album);
    let id = app.viewer.tabs.active().unwrap();
    app.switch_language();
    canvas_input(
        &ctx,
        &mut app,
        vec![press(InputKey::W, egui::Modifiers::CTRL)],
    );
    assert!(matches!(app.pending,Some(PendingAction::CloseTab(target)) if target==id));
    click_tool(&ctx, &mut app, Key::Cancel);
    assert!(app.dirty() && app.pending.is_none());
    app.request(&ctx, PendingAction::CloseTab(id));
    click_tool(&ctx, &mut app, Key::Discard);
    assert!(app.viewer.tabs.entries().is_empty() && app.session().is_none());
    assert!(app.instance.enqueue(vec![]).is_ok());
}

#[test]
fn tabs_minimized_window_close_resumes_each_dirty_document_and_can_cancel() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = edited_app(&ctx, &album);
    app.switch_language();
    let first = app.viewer.tabs.active().unwrap();
    app.request(&ctx, PendingAction::NewTab(album.0.join("2.pbm")));
    settle_workspace(&ctx, &mut app);
    app.edit(&ctx, EditRequest::Flip(viewrs_edit::FlipAxis::Horizontal));
    settle_job(&ctx, &mut app);
    app.request(&ctx, PendingAction::NewTab(album.image("3.pbm")));
    settle_workspace(&ctx, &mut app);
    assert_eq!(app.viewer.tabs.dirty_tabs().count(), 2);
    let mut mock = eframe::Frame::_new_kittest();
    let mut input = egui::RawInput::default();
    let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
    viewport.events.push(egui::ViewportEvent::Close);
    viewport.minimized = Some(true);
    let logic = ctx.run_logic(&input, |ctx| eframe::App::logic(&mut app, ctx, &mut mock));
    assert!(
        logic.viewport_commands[&egui::ViewportId::ROOT].contains(&ViewportCommand::CancelClose)
    );
    assert!(matches!(app.pending, Some(PendingAction::Close)));
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .minimized = Some(false);
    let mut output = ctx.run_ui(input, |ui| {
        eframe::App::logic(&mut app, ui.ctx(), &mut mock);
        app.show(ui);
    });
    output.textures_delta.clear();
    settle_workspace(&ctx, &mut app);
    assert_eq!(app.viewer.tabs.active(), Some(first));
    assert!(app.dirty());
    click_tool(&ctx, &mut app, Key::Save);
    frame(&ctx, &mut app, None, false);
    click_tool(&ctx, &mut app, Key::Export);
    settle_workspace(&ctx, &mut app);
    assert!(album.0.join("1-edited.png").is_file());
    assert!(app.dirty() && matches!(app.pending, Some(PendingAction::Close)));
    assert_ne!(app.viewer.tabs.active(), Some(first));
    click_tool(&ctx, &mut app, Key::Cancel);
    assert!(app.pending.is_none() && app.dirty());
    app.request(&ctx, PendingAction::Close);
    let mut out = ctx.run_ui(Default::default(), |ui| app.discard_pending(ui.ctx()));
    out.textures_delta.clear();
    assert!(
        out.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .contains(&ViewportCommand::Close)
    );
    assert_eq!(app.viewer.tabs.dirty_tabs().count(), 0);
}

#[test]
fn tabs_ipc_orders_paths_reuses_existing_and_reports_limit() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded_app(&ctx, &album);
    let first = app.viewer.tabs.active().unwrap();
    let enqueue = |app: &mut Viewrs, paths: Vec<PathBuf>| {
        app.instance.enqueue(paths).unwrap();
        assert!(app.instance.take_focus());
        app.poll_instance(&ctx);
        settle_workspace(&ctx, app);
    };
    let second = album.0.join("2.pbm");
    let third = album.image("3.pbm");
    enqueue(
        &mut app,
        vec![
            second.clone(),
            third.clone(),
            album.0.join(".").join("1.pbm"),
        ],
    );
    assert_eq!(app.viewer.tabs.entries().len(), 3);
    assert_eq!(app.viewer.tabs.entries()[1].path, second);
    assert_eq!(app.viewer.tabs.entries()[2].path, third);
    assert_eq!(app.viewer.tabs.active(), Some(first));
    app.config.external_open_mode = viewrs_core::ExternalOpenMode::ReplaceCurrent;
    let fourth = album.image("4.pbm");
    enqueue(
        &mut app,
        vec![album.0.join("missing"), fourth.clone(), third.clone()],
    );
    assert_eq!(app.viewer.tabs.entries().len(), 3);
    assert_eq!(app.viewer.tabs.entries()[0].path, fourth);
    app.config.external_open_mode = viewrs_core::ExternalOpenMode::NewTab;
    enqueue(
        &mut app,
        (5..=18).map(|i| album.image(&format!("{i}.pbm"))).collect(),
    );
    assert_eq!(app.viewer.tabs.entries().len(), viewrs_core::MAX_TABS);
    assert_eq!(app.viewer.error, Some(Key::TabLimit));
    enqueue(&mut app, vec![third.clone()]);
    assert_eq!(app.viewer.current_image.as_ref().unwrap().path, third);
}

#[test]
fn failed_inline_commit_keeps_draft_and_blocks_close_output_and_tab_changes() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = annotation_app(&ctx, &album);
    start_text(&ctx, &mut app);
    let id = app.viewer.tabs.active().unwrap();
    let edit_id = ctx.memory(|m| m.focused()).unwrap();
    let work = app
        .viewer
        .current_image
        .as_mut()
        .unwrap()
        .session
        .working
        .as_mut()
        .unwrap();
    work.history
        .set_limits(viewrs_core::HistoryLimits::new(16, None));
    work.history.mark_saved();
    let before = work.history.stats();
    let extra = "0123456789".repeat(10);
    let mut input = egui::RawInput::default();
    input.events.push(egui::Event::Paste(extra.clone()));
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .events
        .push(egui::ViewportEvent::Close);
    let mut mock = eframe::Frame::_new_kittest();
    let mut output = ctx.run_ui(input, |ui| {
        eframe::App::logic(&mut app, ui.ctx(), &mut mock);
        app.show(ui);
    });
    let commands = &output.viewport_output[&egui::ViewportId::ROOT].commands;
    assert!(
        commands.contains(&ViewportCommand::CancelClose)
            && !commands.contains(&ViewportCommand::Close)
    );
    output.textures_delta.clear();
    assert!(app.annotation.editing() && !app.dirty() && app.pending.is_none());
    assert_eq!(app.viewer.error, Some(Key::EditBudgetExceeded));
    assert!(ctx.memory(|m| m.has_focus(edit_id)));
    app.request(&ctx, PendingAction::NewTab(album.0.join("2.pbm")));
    app.request(&ctx, PendingAction::CloseTab(id));
    app.request(&ctx, PendingAction::Select(1));
    app.open_export(&ctx);
    app.copy_image(&ctx);
    app.history(&ctx, false);
    app.begin_color(&ctx);
    app.toggle_picker(&ctx);
    assert!(app.pending.is_none() && app.export.is_none() && !app.viewer.loading() && !app.busy());
    assert!(
        app.annotation.editing() && app.annotating && !app.color.open && !app.inspector.picking
    );
    assert_eq!(app.viewer.tabs.active(), Some(id));
    let second = album.0.join("2.pbm");
    let third = album.image("3.pbm");
    app.instance
        .enqueue(vec![second.clone(), third.clone()])
        .unwrap();
    assert!(app.instance.take_focus());
    frame(&ctx, &mut app, None, false);
    assert!(app.instance.has_paths());
    let work = app
        .viewer
        .current_image
        .as_mut()
        .unwrap()
        .session
        .working
        .as_mut()
        .unwrap();
    assert_eq!(work.history.stats(), before);
    work.history.set_limits(Default::default());
    frame(&ctx, &mut app, None, false);
    assert!(app.annotation.editing() && app.instance.has_paths());
    assert!(app.commit_text(&ctx));
    assert!(app.dirty() && !app.annotation.editing());
    let items = app.session().unwrap().annotations().unwrap().annotations();
    assert!(
        matches!(&items[0].kind,AnnotationKind::TextBox{text,..} if text==&format!("Bt+01{extra}"))
    );
    frame(&ctx, &mut app, None, false);
    settle_workspace(&ctx, &mut app);
    assert!(!app.instance.has_paths());
    assert_eq!(app.viewer.tabs.entries()[1].path, second);
    assert_eq!(app.viewer.tabs.entries()[2].path, third);
}

#[test]
fn dirty_drop_resolves_directory_and_invalid_prefix_before_replacement_guard() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = edited_app(&ctx, &album);
    let first = app.viewer.tabs.active().unwrap();
    let first_path = album.0.join("1.pbm");
    let second_path = album.0.join("2.pbm");
    let drop_files = |app: &mut Viewrs, paths: Vec<PathBuf>| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                dropped_files: paths
                    .into_iter()
                    .map(|path| std::sync::Arc::new(Dropped(path)) as _)
                    .collect(),
                ..Default::default()
            },
            |ui| app.show(ui),
        );
        output.textures_delta.clear();
        settle_workspace(&ctx, app);
    };
    drop_files(&mut app, vec![album.0.clone()]);
    assert!(app.dirty() && app.pending.is_none());
    assert_eq!(app.viewer.tabs.active(), Some(first));
    app.request(&ctx, PendingAction::NewTab(second_path.clone()));
    settle_workspace(&ctx, &mut app);
    let second = app.viewer.tabs.active().unwrap();
    app.edit(&ctx, EditRequest::Flip(viewrs_edit::FlipAxis::Horizontal));
    settle_job(&ctx, &mut app);
    drop_files(&mut app, vec![album.0.join("missing"), first_path]);
    assert_eq!(app.viewer.tabs.active(), Some(first));
    assert!(app.dirty() && app.pending.is_none());
    assert_eq!(app.viewer.tabs.dirty_tabs().count(), 2);
    drop_files(&mut app, vec![second_path]);
    assert_eq!(app.viewer.tabs.active(), Some(second));
    assert!(app.dirty() && app.pending.is_none());
    drop_files(&mut app, vec![album.0.clone()]);
    assert_eq!(app.viewer.tabs.active(), Some(first));
    assert!(app.dirty() && app.pending.is_none());
    drop_files(&mut app, vec![album.image("3.pbm")]);
    assert!(matches!(app.pending, Some(PendingAction::Replace(_))));
    assert!(app.dirty());
}

#[test]
fn icc_settings_persist_and_reload_the_filtered_view_without_reusing_old_media() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let path = album.0.join("1.jpg");
    let pixels = RgbaBuffer::new_filled(
        ImageSize {
            width: 2,
            height: 2,
        },
        [30, 40, 60, 255],
    )
    .unwrap();
    let options = viewrs_codec::ExportOptions {
        format: viewrs_codec::ExportFormat::Jpeg { quality: 90 },
        ..Default::default()
    };
    viewrs_codec::export_to_path(&pixels, &path, &options, &CancelToken::new()).unwrap();
    let mut jpeg = fs::read(&path).unwrap();
    // Single APP2 segment containing an invalid ICC payload.
    jpeg.splice(2..2, *b"\xff\xe2\0\x16ICC_PROFILE\0\x01\x01broken");
    fs::write(&path, jpeg).unwrap();
    album.image("2.pbm");
    let config_file = album.0.join("config.json");
    let config = AppConfig {
        icc_enabled: false,
        language: Language::EnUs,
        ..Default::default()
    };
    fs::write(&config_file, config.to_json_pretty().unwrap()).unwrap();
    let target = config_file.clone();
    let p = persistence::Persistence::start(move || Ok(target));
    let mut app = Viewrs::new(
        Default::default(),
        true,
        vec![path.clone()],
        ctx.clone(),
        8192,
    )
    .unwrap();
    app.attach_persistence(p);
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.session().is_none() || app.viewer.loading() {
        frame(&ctx, &mut app, None, false);
        assert!(Instant::now() < deadline);
    }
    assert!(!app.config.icc_enabled);
    assert_eq!(
        app.viewer.current_image.as_ref().unwrap().profile_label(),
        Key::IccOff
    );
    app.stars.data.toggle(&path).unwrap();
    app.refresh_filter(&ctx, false);
    let original = app.session().unwrap().source.media.clone();
    let id = app.viewer.tabs.active();
    frame(&ctx, &mut app, Some(InputKey::Plus), false);
    let zoom = app.canvas.percent();
    click_tool(&ctx, &mut app, Key::Settings);
    frame(&ctx, &mut app, None, false);
    click_tool(&ctx, &mut app, Key::IccEnabled);
    assert!(app.config.icc_enabled && app.viewer.loading());
    settle_workspace(&ctx, &mut app);
    frame(&ctx, &mut app, None, false);
    assert_eq!(app.viewer.tabs.active(), id);
    assert_eq!(app.canvas.percent(), zoom);
    assert!(app.star_filter());
    let dir = app.viewer.directory().unwrap();
    assert_eq!(dir.current(), Some(path.as_path()));
    assert_eq!(dir.len(), 1);
    assert!(!std::sync::Arc::ptr_eq(
        &original,
        &app.session().unwrap().source.media
    ));
    assert_eq!(
        app.viewer.current_image.as_ref().unwrap().profile_label(),
        Key::IccInvalid
    );
    drop(app);
    let persisted = AppConfig::from_json_str(&fs::read_to_string(config_file).unwrap()).unwrap();
    assert!(persisted.icc_enabled);
}

#[test]
fn saved_and_undone_edits_retain_their_original_icc_mode_across_tab_changes() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = edited_app(&ctx, &album);
    let edited = app.viewer.tabs.active().unwrap();
    let source = app.session().unwrap().source.clone();
    app.viewer
        .current_image
        .as_mut()
        .unwrap()
        .session
        .working
        .as_mut()
        .unwrap()
        .history
        .mark_saved();
    assert!(!app.dirty() && app.session().unwrap().can_undo());
    app.config.icc_enabled = false;
    app.sync_icc(&ctx);
    assert_eq!(
        app.viewer.current_image.as_ref().unwrap().profile_label(),
        Key::IccNone
    );
    assert!(std::sync::Arc::ptr_eq(
        &source,
        &app.session().unwrap().source
    ));
    app.history(&ctx, false);
    settle_workspace(&ctx, &mut app);
    assert!(app.session().unwrap().can_redo());
    app.request(&ctx, PendingAction::NewTab(album.0.join("2.pbm")));
    settle_workspace(&ctx, &mut app);
    assert_eq!(
        app.viewer.current_image.as_ref().unwrap().profile_label(),
        Key::IccOff
    );
    for enabled in [true, false] {
        app.config.icc_enabled = enabled;
        app.sync_icc(&ctx);
        settle_workspace(&ctx, &mut app);
    }
    app.request(&ctx, PendingAction::Activate(edited));
    settle_workspace(&ctx, &mut app);
    assert!(std::sync::Arc::ptr_eq(
        &source,
        &app.session().unwrap().source
    ));
    assert_eq!(
        app.viewer.current_image.as_ref().unwrap().profile_label(),
        Key::IccNone
    );
    assert!(app.session().unwrap().can_redo());
    app.history(&ctx, true);
    settle_workspace(&ctx, &mut app);
    assert!(!app.dirty() && app.session().unwrap().can_undo());
}

#[test]
fn chrome_edges_and_drag_commands() {
    use crate::ui::chrome::{drag_rect, resize_at};
    use egui::Event::PointerMoved;
    use egui::{ResizeDirection::*, pos2};
    let ctx = egui::Context::default();
    let mut app = Viewrs::new(AppConfig::default(), true, vec![], ctx.clone(), 8192).unwrap();
    frame(&ctx, &mut app, None, false);
    let screen = ctx.content_rect();
    let drag = drag_rect(screen, 120., 500.);
    assert!(!drag.contains(pos2(119., 25.)) && !drag.contains(pos2(501., 25.)));
    assert!(drag.contains(pos2(200., 25.)) && !drag.contains(pos2(200., 51.)));
    assert_eq!(resize_at(screen, pos2(6., 6.)), None);
    let mut send = |maximized, fullscreen, events| {
        let mut input = egui::RawInput {
            events,
            ..Default::default()
        };
        let vp = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
        vp.maximized = Some(maximized);
        vp.fullscreen = Some(fullscreen);
        let mut out = ctx.run_ui(input, |ui| app.show(ui));
        out.textures_delta.clear();
        out.viewport_output
            .remove(&egui::ViewportId::ROOT)
            .unwrap()
            .commands
    };
    send(false, false, vec![]);
    let p = pos2(340., 30.);
    send(false, false, vec![PointerMoved(p), chrome_pointer(p, true)]);
    let moved = pos2(380., 30.);
    assert!(send(false, false, vec![PointerMoved(moved)]).contains(&ViewportCommand::StartDrag));
    send(false, false, vec![chrome_pointer(moved, false)]);
    let click = vec![
        PointerMoved(p),
        chrome_pointer(p, true),
        chrome_pointer(p, false),
    ];
    send(false, false, click.clone());
    assert!(send(false, false, click).contains(&ViewportCommand::Maximized(true)));
    for (x, y, direction) in [
        (1., 1., NorthWest),
        (879., 1., NorthEast),
        (1., 559., SouthWest),
        (879., 559., SouthEast),
        (5., 80., West),
        (875., 80., East),
        (40., 5., North),
        (40., 555., South),
    ] {
        let p = pos2(x, y);
        for (max, full) in [(false, false), (true, false), (false, true)] {
            let commands = send(
                max,
                full,
                vec![
                    PointerMoved(p),
                    chrome_pointer(p, true),
                    chrome_pointer(p, false),
                ],
            );
            assert_eq!(
                commands.contains(&ViewportCommand::BeginResize(direction)),
                !max && !full
            );
        }
    }
}

#[test]
fn floating_navigation_and_tabs_stay_inside_compact_canvas() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded_app(&ctx, &album);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320., 240.));
    for tabs in [1, 2] {
        if tabs == 2 {
            app.request(&ctx, PendingAction::NewTab(album.0.join("2.pbm")));
            settle_workspace(&ctx, &mut app);
        }
        for dpi in [1., 1.25, 1.5, 2.] {
            for _ in 0..3 {
                let mut input = egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(dpi);
                let mut output = ctx.run_ui(input, |ui| app.show(ui));
                output.textures_delta.clear();
            }
            assert_eq!(app.canvas_rect, screen);
            assert_eq!(app.islands.len(), 4);
            for (i, rect) in app.islands.iter().enumerate() {
                assert!(
                    screen.contains_rect(*rect),
                    "{tabs} {dpi} {:?}",
                    app.islands
                );
                assert!(
                    !app.islands[..i].iter().any(|other| other.intersects(*rect)),
                    "{tabs} {dpi} {:?}",
                    app.islands
                );
            }
            for key in [
                Key::More,
                Key::Previous,
                Key::Next,
                Key::ZoomOut,
                Key::ZoomIn,
                Key::Minimize,
                Key::Close,
            ] {
                assert!(screen.contains(icon_center(&ctx, &app, key)), "{key:?}");
            }
            if tabs == 2 {
                assert!(app.islands[1].contains(icon_center(&ctx, &app, Key::NewTab)));
            }
        }
        click_tool(&ctx, &mut app, Key::More);
        assert!(egui::Popup::is_any_open(&ctx));
        let pos = tool_position(&ctx, &mut app, Key::Gallery);
        assert!(screen.contains(pos));
        frame(&ctx, &mut app, Some(InputKey::Escape), false);
    }
}

#[test]
fn floating_controls_hide_together_and_wake_without_changing_canvas() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded_app(&ctx, &album);
    app.filmstrip.expanded = true;
    let screen = ctx.content_rect();
    let start = ctx.input(|i| i.time) + 1.;
    let render = |app: &mut Viewrs, seconds: f64, events| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                events,
                time: Some(start + seconds),
                ..Default::default()
            },
            |ui| app.show(ui),
        );
        out.textures_delta.clear();
        assert_eq!(
            app.canvas_rect,
            if app.in_editor() {
                editor::safe_canvas(screen)
            } else {
                screen
            }
        );
    };
    let moved = egui::Event::PointerMoved;
    render(&mut app, 0., vec![moved(screen.center())]);
    render(&mut app, 2.5, vec![]);
    assert_eq!(app.islands.len(), 5);
    render(&mut app, 2.73, vec![]);
    assert!(app.islands.is_empty());
    render(
        &mut app,
        3.,
        vec![moved(screen.right_top() - egui::vec2(2., -2.))],
    );
    render(&mut app, 3.13, vec![]);
    assert_eq!(app.islands.len(), 5);
    render(&mut app, 6., vec![]);
    assert_eq!(app.islands.len(), 5);
    let nav = icon_center(&ctx, &app, Key::ZoomIn);
    render(&mut app, 6.2, vec![moved(nav)]);
    render(&mut app, 8.99, vec![]);
    assert_eq!(app.islands.len(), 5);
    render(&mut app, 9., vec![moved(screen.center())]);
    render(&mut app, 12., vec![]);
    assert!(app.islands.is_empty());
    render(
        &mut app,
        12.1,
        vec![press(InputKey::B, egui::Modifiers::NONE)],
    );
    render(&mut app, 12.23, vec![]);
    assert_eq!(app.islands.len(), 5);
    render(&mut app, 15., vec![]);
    assert!(app.islands.is_empty());
    render(&mut app, 15.1, vec![egui::Event::WindowFocused(false)]);
    render(&mut app, 15.23, vec![]);
    assert_eq!(app.islands.len(), 5);
    app.inspector.picking = true;
    render(&mut app, 22., vec![]);
    assert!(!app.islands.is_empty());
    app.inspector.picking = false;
    app.settings.open = true;
    render(&mut app, 26., vec![]);
    assert!(!app.islands.is_empty());
}

#[test]
fn compact_menu_fit_and_actual_size_apply_while_canvas_events_are_blocked() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let path = album.0.join("long.pbm");
    let mut bytes = b"P4\n8 960\n".to_vec();
    bytes.resize(bytes.len() + 960, 0);
    fs::write(&path, bytes).unwrap();
    let mut app = loaded_media(&ctx, path);
    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(320., 240.),
            )),
            ..Default::default()
        },
        |ui| app.show(ui),
    );
    out.textures_delta.clear();
    assert_eq!(app.canvas.percent(), Some(25.));
    for (key, percent) in [(Key::Actual, 100.), (Key::Fit, 25.)] {
        click_tool(&ctx, &mut app, Key::More);
        click_tool(&ctx, &mut app, key);
        assert_eq!(app.canvas.percent(), Some(percent), "{key:?}");
        assert!(!egui::Popup::is_any_open(&ctx));
    }
}

#[test]
fn failed_tab_keeps_switch_close_and_add_accessible() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded_app(&ctx, &album);
    let first = app.viewer.tabs.active().unwrap();
    app.request(&ctx, PendingAction::NewTab(album.0.join("2.pbm")));
    settle_workspace(&ctx, &mut app);
    let healthy = app.viewer.tabs.active();
    fs::remove_file(album.0.join("1.pbm")).unwrap();
    app.request(&ctx, PendingAction::Activate(first));
    settle_workspace(&ctx, &mut app);
    assert!(app.viewer.current_image.is_none() && app.viewer.error.is_some());
    let out = canvas_input(&ctx, &mut app, vec![]);
    let pos = out
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == "2.pbm" => {
                Some(t.visual_bounding_rect().center())
            }
            _ => None,
        })
        .unwrap();
    for key in [Key::NewTab, Key::CloseTab] {
        assert!(ctx.content_rect().contains(icon_center(&ctx, &app, key)));
    }
    canvas_input(
        &ctx,
        &mut app,
        vec![
            egui::Event::PointerMoved(pos),
            chrome_pointer(pos, true),
            chrome_pointer(pos, false),
        ],
    );
    settle_workspace(&ctx, &mut app);
    assert_eq!(app.viewer.tabs.active(), healthy);
    assert!(app.session().is_some());
}

#[test]
fn editor_reset_keeps_inline_draft_until_confirm_and_never_discards_history() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = annotation_app(&ctx, &album);
    start_text(&ctx, &mut app);
    let before = app
        .session()
        .unwrap()
        .working
        .as_ref()
        .unwrap()
        .history
        .stats();
    click_tool(&ctx, &mut app, Key::Reset);
    assert!(app.annotation.editing());
    assert_eq!(
        before,
        app.session()
            .unwrap()
            .working
            .as_ref()
            .unwrap()
            .history
            .stats()
    );
    let pos = icon_center(&ctx, &app, Key::FinishEdit);
    canvas_input(
        &ctx,
        &mut app,
        vec![
            egui::Event::Text("Final".into()),
            egui::Event::PointerMoved(pos),
            chrome_pointer(pos, true),
            chrome_pointer(pos, false),
        ],
    );
    assert!(!app.in_editor() && app.dirty());
    let doc = app.session().unwrap().annotations().unwrap();
    assert!(
        matches!(&doc.annotations()[0].kind,AnnotationKind::TextBox{text,..} if text=="Bt+01Final")
    );
}

#[test]
fn editor_crop_reset_failure_and_confirmation_preserve_selection_and_saved_file() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = annotation_app(&ctx, &album);
    let path = album.0.join("1.pbm");
    let original = fs::read(&path).unwrap();
    click_tool(&ctx, &mut app, Key::EditTools);
    assert!(app.editing_pixels && app.pixel.active() && app.pixel.card_open());
    click_tool(&ctx, &mut app, Key::HidePanel);
    assert!(!app.pixel.card_open());
    let size = app.session().unwrap().size;
    let center = app.canvas_rect.center();
    let select = |app: &mut Viewrs| {
        draw_gesture(
            &ctx,
            app,
            center - egui::vec2(62., 33.),
            center + egui::vec2(62., 33.),
        )
    };
    select(&mut app);
    assert!(app.pixel.confirm(size).unwrap().is_some());
    let before = app
        .session()
        .unwrap()
        .working
        .as_ref()
        .unwrap()
        .history
        .stats();
    click_tool(&ctx, &mut app, Key::Reset);
    assert!(app.pixel.confirm(size).unwrap().is_none());
    assert_eq!(
        before,
        app.session()
            .unwrap()
            .working
            .as_ref()
            .unwrap()
            .history
            .stats()
    );
    select(&mut app);
    let work = app
        .viewer
        .current_image
        .as_mut()
        .unwrap()
        .session
        .working
        .as_mut()
        .unwrap();
    work.history
        .set_limits(viewrs_core::HistoryLimits::new(16, None));
    click_tool(&ctx, &mut app, Key::FinishEdit);
    settle_job(&ctx, &mut app);
    assert_eq!(app.viewer.error, Some(Key::EditBudgetExceeded));
    assert!(app.editing_pixels && app.pixel.confirm(size).unwrap().is_some());
    let work = app
        .viewer
        .current_image
        .as_mut()
        .unwrap()
        .session
        .working
        .as_mut()
        .unwrap();
    work.history.set_limits(Default::default());
    click_tool(&ctx, &mut app, Key::FinishEdit);
    settle_job(&ctx, &mut app);
    assert!(!app.in_editor() && app.dirty());
    assert_ne!(app.session().unwrap().size, size);
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn editor_rail_modes_cards_and_reset_leave_no_canvas_drift() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded_app(&ctx, &album);
    frame(&ctx, &mut app, Some(InputKey::Plus), false);
    let before = app.canvas.view.as_ref().unwrap().transform;
    for _ in 0..2 {
        click_tool(&ctx, &mut app, Key::EditTools);
        frame(&ctx, &mut app, None, false);
        let rail = ctx
            .read_response(egui::Id::unique("edit-rail"))
            .unwrap()
            .rect;
        assert_eq!(rail.width(), 52.);
        assert_eq!(rail.right(), ctx.content_rect().right() - 14.);
        assert_eq!(rail.center().y, ctx.content_rect().center().y);
        assert!(!rail.intersects(app.canvas_rect));
        assert!(rail.contains(icon_center(&ctx, &app, Key::FinishEdit)));
        click_tool(&ctx, &mut app, Key::Crop);
        assert!(!app.pixel.card_open() && app.pixel.active());
        click_tool(&ctx, &mut app, Key::Inspector);
        assert!(app.inspector.open);
        click_tool(&ctx, &mut app, Key::Mosaic);
        assert!(!app.inspector.open);
        assert!(app.pixel.card_open() && app.pixel.card_title() == Key::Mosaic);
        click_tool(&ctx, &mut app, Key::AnnotationTools);
        settle_job(&ctx, &mut app);
        assert!(app.annotating);
        click_tool(&ctx, &mut app, Key::ColorTools);
        assert!(app.color.open && app.parameter_open);
        click_tool(&ctx, &mut app, Key::Cool);
        assert!(app.color.adjustment.changed());
        click_tool(&ctx, &mut app, Key::Reset);
        assert!(!app.color.adjustment.changed() && app.canvas.color_preview.is_none());
        click_tool(&ctx, &mut app, Key::Picker);
        assert!(app.inspector.picking && app.parameter_open);
        click_tool(&ctx, &mut app, Key::HidePanel);
        assert!(app.inspector.picking && !app.parameter_open);
        click_tool(&ctx, &mut app, Key::Picker);
        assert!(app.inspector.picking && app.parameter_open);
        click_tool(&ctx, &mut app, Key::FinishEdit);
        frame(&ctx, &mut app, None, false);
        assert_eq!(app.canvas_rect, ctx.content_rect());
        assert_eq!(app.canvas.view.as_ref().unwrap().transform, before);
        assert!(!app.dirty());
    }
}

#[test]
fn editor_short_rail_scrolls_to_bottom_and_back_without_zoom_or_navigation() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded_app(&ctx, &album);
    click_tool(&ctx, &mut app, Key::EditTools);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320., 240.));
    for _ in 0..3 {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| app.show(ui),
        );
        out.textures_delta.clear();
    }
    assert!(!app.pixel.card_open());
    let zoom = app.canvas.percent();
    let page = app.viewer.displayed_position();
    for key in [Key::Fit, Key::Actual, Key::ZoomIn, Key::ZoomOut] {
        assert!(screen.contains(icon_center(&ctx, &app, key)));
    }
    let rail = ctx
        .read_response(egui::Id::unique("edit-rail"))
        .unwrap()
        .rect;
    for key in [Key::FinishEdit, Key::EditTools] {
        assert!(rail.contains(tool_position(&ctx, &mut app, key)));
    }
    assert_eq!(zoom, app.canvas.percent());
    assert_eq!(page, app.viewer.displayed_position());
    click_tool(&ctx, &mut app, Key::FinishEdit);
    assert!(!app.in_editor());
}

#[test]
fn editor_confirm_failed_inline_commit_preserves_the_same_frame_input() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = annotation_app(&ctx, &album);
    start_text(&ctx, &mut app);
    let pos = icon_center(&ctx, &app, Key::FinishEdit);
    let work = app
        .viewer
        .current_image
        .as_mut()
        .unwrap()
        .session
        .working
        .as_mut()
        .unwrap();
    work.history
        .set_limits(viewrs_core::HistoryLimits::new(16, None));
    let extra = "finishing".repeat(12);
    canvas_input(
        &ctx,
        &mut app,
        vec![
            egui::Event::Text(extra.clone()),
            egui::Event::PointerMoved(pos),
            chrome_pointer(pos, true),
            chrome_pointer(pos, false),
        ],
    );
    assert!(app.annotation.editing() && app.annotating);
    assert_eq!(app.viewer.error, Some(Key::EditBudgetExceeded));
    let work = app
        .viewer
        .current_image
        .as_mut()
        .unwrap()
        .session
        .working
        .as_mut()
        .unwrap();
    work.history.set_limits(Default::default());
    click_tool(&ctx, &mut app, Key::FinishEdit);
    assert!(!app.in_editor());
    let doc = app.session().unwrap().annotations().unwrap();
    assert!(
        matches!(&doc.annotations()[0].kind,AnnotationKind::TextBox{text,..} if text==&format!("Bt+01{extra}"))
    );
}

fn right_click(ctx: &egui::Context, app: &mut Viewrs, pos: egui::Pos2) {
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    canvas_input(
        ctx,
        app,
        vec![egui::Event::PointerMoved(pos), button(true), button(false)],
    );
}

fn click_menu_label(ctx: &egui::Context, app: &mut Viewrs, key: Key) {
    let label = text(app.language(), key);
    canvas_input(ctx, app, vec![]);
    let out = canvas_input(ctx, app, vec![]);
    let pos = out
        .shapes
        .iter()
        .rev()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(t)
                if t.galley.text() == label
                    && shape.clip_rect.contains(t.visual_bounding_rect().center()) =>
            {
                Some(t.visual_bounding_rect().center())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing menu item {key:?}"));
    canvas_input(
        ctx,
        app,
        vec![
            egui::Event::PointerMoved(pos),
            chrome_pointer(pos, true),
            chrome_pointer(pos, false),
        ],
    );
}

fn choose_canvas(ctx: &egui::Context, app: &mut Viewrs, key: Key) {
    canvas_input(ctx, app, vec![]);
    right_click(ctx, app, app.canvas_rect.center());
    let id = egui::Id::unique("canvas-menu");
    assert!(egui::Popup::is_id_open(ctx, id), "open {key:?}");
    click_menu_label(ctx, app, key);
    assert!(!egui::Popup::is_id_open(ctx, id), "close {key:?}");
}

#[test]
fn canvas_menu_isolates_islands_routes_image_operations_and_tracks_shortcuts() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded_app(&ctx, &album);
    app.switch_language();
    frame(&ctx, &mut app, None, false);
    let pos = icon_center(&ctx, &app, Key::ZoomIn);
    right_click(&ctx, &mut app, pos);
    assert!(!egui::Popup::is_any_open(&ctx));
    app.config
        .input
        .rebind(
            viewrs_core::BindableAction::ActualSize,
            settings::chord(InputKey::K, egui::Modifiers::CTRL).unwrap(),
        )
        .unwrap();
    frame(&ctx, &mut app, Some(InputKey::Plus), false);
    let previous = app.canvas.percent().unwrap();
    right_click(&ctx, &mut app, ctx.content_rect().center());
    let out = canvas_input(&ctx, &mut app, vec![]);
    assert!(
        out.shapes
            .iter()
            .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="Ctrl+K"))
    );
    assert!(egui::Popup::is_any_open(&ctx));
    let texture = app.session().unwrap().texture.id();
    assert!(out.shapes.iter().any(|shape|matches!(&shape.shape,egui::Shape::Mesh(mesh) if mesh.texture_id==texture && mesh.vertices.iter().all(|v|v.color==egui::Color32::WHITE))));
    assert!(out.shapes.iter().any(|shape|matches!(&shape.shape,egui::Shape::Text(t) if t.galley.text()==text(app.language(),Key::Inspector) && shape.clip_rect.contains_rect(t.visual_bounding_rect()))));
    canvas_input(
        &ctx,
        &mut app,
        vec![wheel_event(), press(InputKey::B, egui::Modifiers::NONE)],
    );
    assert_eq!(app.canvas.background, Background::Checkerboard);
    assert_eq!(app.canvas.percent(), Some(previous));
    click_menu_label(&ctx, &mut app, Key::Actual);
    assert_eq!(app.canvas.percent(), Some(100.));
    choose_canvas(&ctx, &mut app, Key::RotateRight);
    settle_job(&ctx, &mut app);
    assert!(app.dirty());
    assert_eq!(
        app.session()
            .unwrap()
            .working
            .as_ref()
            .unwrap()
            .history
            .undo_len(),
        1
    );
    choose_canvas(&ctx, &mut app, Key::Export);
    assert!(app.export.is_some());
    right_click(&ctx, &mut app, ctx.content_rect().center());
    assert!(!egui::Popup::is_id_open(
        &ctx,
        egui::Id::unique("canvas-menu")
    ));
}

#[test]
fn edit_menu_original_preview_is_reversible_and_blocks_changes() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = edited_app(&ctx, &album);
    click_tool(&ctx, &mut app, Key::EditTools);
    choose_canvas(&ctx, &mut app, Key::Compare);
    frame(&ctx, &mut app, Some(InputKey::Enter), false);
    assert!(app.original_pinned && app.comparing && !app.busy());
    let old = app
        .session()
        .unwrap()
        .working
        .as_ref()
        .unwrap()
        .history
        .stats();
    click_tool(&ctx, &mut app, Key::Undo);
    frame(&ctx, &mut app, None, false);
    assert!(!app.busy() && app.original_pinned);
    assert_eq!(
        app.session()
            .unwrap()
            .working
            .as_ref()
            .unwrap()
            .history
            .stats(),
        old
    );
    choose_canvas(&ctx, &mut app, Key::Compare);
    assert!(!app.comparing);
    choose_canvas(&ctx, &mut app, Key::Compare);
    frame(&ctx, &mut app, Some(InputKey::Escape), false);
    assert!(!app.comparing && app.pixel.active());
    choose_canvas(&ctx, &mut app, Key::Compare);
    canvas_input(&ctx, &mut app, vec![egui::Event::WindowFocused(false)]);
    assert!(!app.original_pinned);
    choose_canvas(&ctx, &mut app, Key::Compare);
    click_tool(&ctx, &mut app, Key::ColorTools);
    assert!(!app.original_pinned && app.color.open);
    choose_canvas(&ctx, &mut app, Key::Undo);
    settle_job(&ctx, &mut app);
    assert!(!app.dirty());
}

#[cfg(windows)]
#[test]
fn canvas_file_actions_go_through_unsaved_guard_before_touching_disk() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = edited_app(&ctx, &album);
    let path = album.0.join("1.pbm");
    let original = fs::read(&path).unwrap();
    for key in [Key::FileRename, Key::FileTrash] {
        choose_canvas(&ctx, &mut app, key);
        settle_workspace(&ctx, &mut app);
        assert!(matches!(app.pending, Some(PendingAction::File(..))));
        assert!(app.dirty() && app.file_dialog.is_none());
        assert_eq!(fs::read(&path).unwrap(), original);
        click_tool(&ctx, &mut app, Key::Cancel);
    }
}

#[test]
fn compact_more_menu_reaches_last_options_without_canvas_zoom() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded_app(&ctx, &album);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320., 240.));
    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ui| app.show(ui),
    );
    out.textures_delta.clear();
    click_tool(&ctx, &mut app, Key::More);
    canvas_input(&ctx, &mut app, vec![]);
    let more = ctx
        .data(|d| {
            d.get_temp::<egui::Id>(egui::Id::unique((
                "icon-button",
                text(app.language(), Key::More),
            )))
        })
        .unwrap();
    let id = egui::Popup::default_response_id(&ctx.read_response(more).unwrap());
    let rect = ctx.read_response(id).unwrap().rect;
    assert!(screen.contains_rect(rect), "{rect:?}");
    let zoom = app.canvas.percent();
    for _ in 0..12 {
        canvas_input(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(rect.center()), wheel_event()],
        );
    }
    for _ in 0..20 {
        canvas_input(&ctx, &mut app, vec![]);
    }
    assert_eq!(app.canvas.percent(), zoom);
    click_menu_label(&ctx, &mut app, Key::Settings);
    assert!(app.settings.open);
}

#[test]
fn held_original_button_blocks_same_frame_and_following_history_and_crop_keys() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = annotation_app(&ctx, &album);
    click_tool(&ctx, &mut app, Key::EditTools);
    let center = app.canvas_rect.center();
    draw_gesture(
        &ctx,
        &mut app,
        center - egui::vec2(58., 35.),
        center + egui::vec2(58., 35.),
    );
    let size = app.session().unwrap().size;
    assert!(app.pixel.confirm(size).unwrap().is_some());
    let history = app
        .session()
        .unwrap()
        .working
        .as_ref()
        .unwrap()
        .history
        .stats();
    let eye = tool_position(&ctx, &mut app, Key::Compare);
    canvas_input(
        &ctx,
        &mut app,
        vec![
            egui::Event::PointerMoved(eye),
            chrome_pointer(eye, true),
            press(InputKey::Z, egui::Modifiers::CTRL),
        ],
    );
    assert!(app.comparing && !app.busy());
    for (key, mods) in [
        (InputKey::Enter, egui::Modifiers::NONE),
        (InputKey::Z, egui::Modifiers::CTRL),
    ] {
        canvas_input(&ctx, &mut app, vec![press(key, mods)]);
        assert!(app.comparing && !app.busy());
    }
    canvas_input(&ctx, &mut app, vec![chrome_pointer(eye, false)]);
    assert!(!app.comparing && !app.busy());
    assert!(app.pixel.confirm(size).unwrap().is_some());
    assert_eq!(
        app.session()
            .unwrap()
            .working
            .as_ref()
            .unwrap()
            .history
            .stats(),
        history
    );
}

#[test]
fn overflow_background_choices_are_explicit_and_canvas_menu_is_scrollable() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded_app(&ctx, &album);
    for background in [
        Background::Black,
        Background::White,
        Background::Checkerboard,
    ] {
        click_tool(&ctx, &mut app, Key::More);
        click_menu_label(&ctx, &mut app, Key::Background);
        click_menu_label(&ctx, &mut app, background.label());
        assert_eq!(app.canvas.background, background);
        assert!(!egui::Popup::is_any_open(&ctx));
    }
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320., 240.));
    for _ in 0..3 {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| app.show(ui),
        );
        out.textures_delta.clear();
    }
    right_click(&ctx, &mut app, screen.center());
    canvas_input(&ctx, &mut app, vec![]);
    let rect = ctx
        .read_response(egui::Id::unique("canvas-menu"))
        .unwrap()
        .rect;
    assert!(screen.contains_rect(rect), "{rect:?}");
    for _ in 0..12 {
        canvas_input(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(rect.center()), wheel_event()],
        );
    }
    for _ in 0..20 {
        canvas_input(&ctx, &mut app, vec![]);
    }
    click_menu_label(&ctx, &mut app, Key::Inspector);
    assert!(app.inspector.open);
}
