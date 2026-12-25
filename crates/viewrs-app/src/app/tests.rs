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

fn frame(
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
    assert!(app.canvas.percent().unwrap() > normal);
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

#[test]
fn first_frame_drop_supersedes_cli_and_opens_the_first_valid_path_after_paint() {
    #[derive(Debug)]
    struct File(PathBuf);
    impl egui::DroppedFile for File {
        fn path(&self) -> &std::path::Path {
            &self.0
        }
        fn bytes(&self) -> Result<Vec<u8>, String> {
            panic!("native drops must only supply paths")
        }
    }

    let album = Album::new();
    let cli = album.image("1.pbm");
    let dropped = album.image("2.pbm");
    let missing = album.0.join("missing.pbm");
    let ctx = egui::Context::default();
    let mut app = Viewrs::new(AppConfig::default(), true, vec![cli], ctx.clone(), 8192).unwrap();
    let input = egui::RawInput {
        dropped_files: vec![
            std::sync::Arc::new(File(missing.clone())),
            std::sync::Arc::new(File(dropped.clone())),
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

fn loaded_app(ctx: &egui::Context, album: &Album) -> Viewrs {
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
use worker::{EditRequest, Job};

fn annotated_state() -> DocumentState {
    let mut state = DocumentState {
        pixels: RgbaBuffer::new(
            ImageSize {
                width: 3,
                height: 1,
            },
            (0..12).collect(),
        )
        .unwrap(),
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
    let wrong = RgbaBuffer::new_filled(
        ImageSize {
            width: 1,
            height: 1,
        },
        [0; 4],
    )
    .unwrap();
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

fn edited_app(ctx: &egui::Context, album: &Album) -> Viewrs {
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
        Some(PendingAction::Navigate(InputKey::PageDown))
    ));
    assert!(!app.viewer.loading());
    assert!(!app.editable());
    frame(&ctx, &mut app, Some(InputKey::Escape), false);
    assert!(app.pending.is_none());
    assert!(app.dirty());
    app.request(&ctx, PendingAction::Open(vec![album.0.join("missing")]));
    assert!(matches!(app.pending, Some(PendingAction::Open(_))));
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
    assert!(!app.dirty());
}
