use std::time::Instant;

use super::*;
use crate::app::{persistence::Persistence, tests::Album};
use viewrs_core::{AppConfig, BindableAction, KeyChord};

fn loaded(ctx: &egui::Context, album: &Album, names: &[&str]) -> Viewrs {
    for name in names {
        album.image(name);
    }
    let mut app = Viewrs::new(AppConfig::default(), false, vec![], ctx.clone(), 8192).unwrap();
    app.viewer.open(vec![album.0.clone()]);
    settle(&mut app, ctx);
    assert_eq!(app.slide_position().unwrap().0, 0);
    app
}

fn settle(app: &mut Viewrs, ctx: &egui::Context) {
    let end = Instant::now() + Duration::from_secs(5);
    while app.viewer.loading() || app.busy() {
        app.poll_workspace(ctx);
        assert!(Instant::now() < end);
        std::thread::yield_now();
    }
}

fn seconds(time: u64) -> Duration {
    Duration::from_secs(time)
}

#[test]
fn delayed_frame_advances_once_and_last_slide_stops_after_decode() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded(&ctx, &album, &["1.pbm", "2.pbm", "3.pbm"]);
    app.config.slideshow_loop = false;
    app.restart_slide_timer(Duration::ZERO, false);
    app.tick_slideshow(&ctx, seconds(40));
    let request = app.viewer.active_decode.unwrap();
    app.tick_slideshow(&ctx, seconds(70));
    assert_eq!(app.viewer.active_decode, Some(request));
    settle(&mut app, &ctx);
    app.tick_slideshow(&ctx, seconds(70));
    assert_eq!(app.slide_position(), Some((1, 3)));
    assert_eq!(
        app.slideshow.state.as_ref().unwrap().next_deadline(),
        Some(seconds(73))
    );
    app.tick_slideshow(&ctx, seconds(73));
    assert!(app.viewer.loading());
    settle(&mut app, &ctx);
    app.tick_slideshow(&ctx, seconds(74));
    assert_eq!(app.slide_position(), Some((2, 3)));
    assert!(app.slideshow.state.is_none());
}

#[test]
fn entering_pixel_editor_selects_crop_and_pauses_playback() {
    use crate::app::tests::{click_tool, frame};
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded(&ctx, &album, &["1.pbm", "2.pbm"]);
    frame(&ctx, &mut app, None, false);
    click_tool(&ctx, &mut app, Key::Slideshow);
    click_tool(&ctx, &mut app, Key::EditTools);
    assert!(app.editing_pixels && app.pixel.active() && app.pixel.card_title() == Key::Crop);
    app.tick_slideshow(&ctx, seconds(20));
    assert!(app.slideshow.state.as_ref().unwrap().is_paused());
    assert!(!app.viewer.loading());
}

#[test]
fn blocked_slides_keep_their_remainder_and_require_manual_resume() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded(&ctx, &album, &["1.pbm", "2.pbm"]);
    for blocked in 0..3 {
        app.restart_slide_timer(Duration::ZERO, false);
        app.settings.open = blocked == 0;
        app.annotating = blocked == 1;
        app.pending = (blocked == 2).then_some(PendingAction::Close);
        app.tick_slideshow(&ctx, seconds(1));
        app.settings.open = false;
        app.annotating = false;
        app.pending = None;
        app.tick_slideshow(&ctx, seconds(20));
        assert!(!app.viewer.loading());
        assert!(app.slideshow.state.as_ref().unwrap().is_paused());
        app.toggle_slideshow(&ctx);
        assert_eq!(
            app.slideshow.state.as_ref().unwrap().next_deadline(),
            Some(now(&ctx) + seconds(2))
        );
    }
    app.viewer.current_image.as_mut().unwrap().directory = None;
    app.tick_slideshow(&ctx, seconds(30));
    assert!(app.slideshow.state.is_none());
}

#[test]
fn failed_final_slide_pauses_on_the_current_image_with_an_error() {
    let ctx = egui::Context::default();
    let album = Album::new();
    std::fs::write(album.0.join("2.png"), b"invalid").unwrap();
    let mut app = loaded(&ctx, &album, &["1.pbm"]);
    app.config.slideshow_loop = false;
    app.restart_slide_timer(Duration::ZERO, false);
    let texture = app.session().unwrap().texture.id();
    app.tick_slideshow(&ctx, seconds(3));
    settle(&mut app, &ctx);
    app.tick_slideshow(&ctx, seconds(4));
    assert_eq!(app.session().unwrap().texture.id(), texture);
    assert_eq!(app.slide_position(), Some((0, 2)));
    assert!(app.viewer.error.is_some());
    assert!(app.slideshow.state.as_ref().unwrap().is_paused());
    app.tick_slideshow(&ctx, seconds(60));
    assert!(!app.viewer.loading());
}

#[test]
fn space_precedes_custom_compare_and_escape_keeps_fullscreen() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded(&ctx, &album, &["1.pbm", "2.pbm"]);
    app.config
        .input
        .rebind(
            BindableAction::Compare,
            KeyChord {
                key: viewrs_core::Key::Space,
                ctrl: false,
                shift: false,
                alt: false,
            },
        )
        .unwrap();
    app.fullscreen = true;
    app.toggle_slideshow(&ctx);
    for key in [InputKey::Space, InputKey::Escape] {
        let mut input = egui::RawInput::default();
        input.events.push(egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        ctx.run_ui(input, |ui| app.show(ui)).textures_delta.clear();
        assert!(!app.comparing && app.fullscreen);
        if key == InputKey::Space {
            assert!(app.slideshow.state.as_ref().unwrap().is_paused());
        }
    }
    assert!(app.slideshow.state.is_none());
}

#[test]
fn stopping_only_cancels_the_slides_own_request() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded(&ctx, &album, &["1.pbm", "2.pbm", "3.pbm"]);
    app.restart_slide_timer(Duration::ZERO, false);
    app.tick_slideshow(&ctx, seconds(3));
    app.stop_slideshow();
    assert!(!app.viewer.loading());
    app.restart_slide_timer(Duration::ZERO, false);
    app.tick_slideshow(&ctx, seconds(3));
    app.request(&ctx, PendingAction::Select(2));
    let manual = app.viewer.active_decode.unwrap();
    app.stop_slideshow();
    assert_eq!(app.viewer.active_decode, Some(manual));
    settle(&mut app, &ctx);
    assert_eq!(app.slide_position(), Some((2, 3)));
}

#[test]
fn moving_to_an_existing_tab_stops_playback_without_a_duplicate_tab() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded(&ctx, &album, &["1.pbm", "2.pbm"]);
    let first = app.viewer.tabs.active().unwrap();
    app.request(&ctx, PendingAction::NewTab(album.0.join("2.pbm")));
    settle(&mut app, &ctx);
    let second = app.viewer.tabs.active().unwrap();
    assert_ne!(first, second);
    app.restart_slide_timer(Duration::ZERO, false);
    app.tick_slideshow(&ctx, seconds(3));
    settle(&mut app, &ctx);
    assert_eq!(app.viewer.tabs.active(), Some(first));
    assert_eq!(app.viewer.tabs.entries().len(), 2);
    assert!(app.slideshow.state.is_none());
}

#[test]
fn interval_and_loop_survive_configuration_round_trip() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded(&ctx, &album, &["1.pbm", "2.pbm"]);
    let path = album.0.join("config.json");
    let mut persistence = Persistence::start(move || Ok(path));
    app.config = persistence.wait_initial();
    app.attach_persistence(persistence);
    app.set_slide_config(SlideshowConfig::new(42, false), Duration::ZERO);
    drop(app.persistence.take());
    let path = album.0.join("config.json");
    let mut restored = Persistence::start(move || Ok(path));
    app.config = restored.wait_initial();
    assert_eq!(app.slide_config(), SlideshowConfig::new(42, false));
}

#[test]
fn slide_requests_respect_unsaved_edits_and_do_not_retry_after_cancel() {
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded(&ctx, &album, &["1.pbm", "2.pbm"]);
    app.edit(
        &ctx,
        crate::app::EditRequest::Flip(viewrs_edit::FlipAxis::Horizontal),
    );
    let end = Instant::now() + seconds(5);
    while app.busy() {
        app.poll_job(&ctx);
        assert!(Instant::now() < end);
        std::thread::yield_now();
    }
    assert!(app.dirty());
    app.restart_slide_timer(Duration::ZERO, false);
    app.tick_slideshow(&ctx, seconds(3));
    assert!(matches!(app.pending, Some(PendingAction::Select(1))));
    assert!(app.slideshow.state.as_ref().unwrap().is_paused());
    app.pending = None;
    app.tick_slideshow(&ctx, seconds(10));
    assert!(!app.viewer.loading());
    assert!(app.dirty());
    assert_eq!(app.slide_position(), Some((0, 2)));
}

#[test]
fn slideshow_icons_and_settings_work_windowed_and_fullscreen_in_both_languages() {
    use crate::app::tests::{canvas_input, click_tool};
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded(&ctx, &album, &["1.pbm", "2.pbm"]);
    app.has_chinese = true;
    let screen = egui::Rect::from_min_size(Default::default(), egui::vec2(880., 560.));
    for language in [viewrs_core::Language::ZhCn, viewrs_core::Language::EnUs] {
        app.config.language = language;
        for fullscreen in [false, true] {
            app.fullscreen = fullscreen;
            let mut frame = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ui| app.show(ui),
            );
            frame.textures_delta.clear();
            click_tool(&ctx, &mut app, Key::Slideshow);
            assert!(!app.slideshow.state.as_ref().unwrap().is_paused());
            click_tool(&ctx, &mut app, Key::Pause);
            assert!(app.slideshow.state.as_ref().unwrap().is_paused());
            click_tool(&ctx, &mut app, Key::More);
            canvas_input(&ctx, &mut app, vec![]);
            let output = canvas_input(&ctx, &mut app, vec![]);
            for key in [Key::StopSlideshow, Key::SlideInterval, Key::SlideLoop] {
                let label = text(language, key);
                assert!(output.shapes.iter().any(|shape| {
                    matches!(&shape.shape, egui::Shape::Text(t) if t.galley.text() == label && shape.clip_rect.intersect(screen).contains_rect(t.visual_bounding_rect()))
                }), "{label}, fullscreen={fullscreen}");
            }
            click_tool(&ctx, &mut app, Key::StopSlideshow);
            assert!(app.slideshow.state.is_none());
        }
    }
}

#[test]
fn small_window_slideshow_can_start_from_the_overflow_menu() {
    use crate::app::tests::click_tool;
    let ctx = egui::Context::default();
    let album = Album::new();
    let mut app = loaded(&ctx, &album, &["1.pbm", "2.pbm"]);
    let screen = egui::Rect::from_min_size(Default::default(), egui::vec2(320., 240.));
    let mut frame = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ui| app.show(ui),
    );
    frame.textures_delta.clear();
    click_tool(&ctx, &mut app, Key::More);
    click_tool(&ctx, &mut app, Key::Slideshow);
    assert!(!egui::Popup::is_any_open(&ctx));
    assert!(!app.slideshow.state.as_ref().unwrap().is_paused());
}
