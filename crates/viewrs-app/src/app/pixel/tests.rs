use eframe::egui::{PointerButton, pos2, vec2};
use viewrs_core::{ViewportSize, ZoomLimits};

use super::*;

const SIZE: ImageSize = ImageSize {
    width: 200,
    height: 160,
};

fn tools(tool: Tool) -> PixelTools {
    PixelTools {
        tool,
        ..Default::default()
    }
}

#[test]
fn constrained_crop_previews_the_submitted_region_and_escape_discards_it() {
    let mut pixel = tools(Tool::Crop);
    pixel.begin(ImagePoint { x: 150.0, y: 110.0 }, SIZE, 1.0);
    pixel.extend(ImagePoint { x: 10.0, y: 10.0 }, SIZE);
    assert!(pixel.finish().is_none());
    pixel.aspect = AspectRatio::Ratio(4, 3);
    let expected = PixelRect {
        x: 13,
        y: 10,
        width: 133,
        height: 100,
    };
    assert_eq!(pixel.crop(SIZE), Some(expected));
    assert!(matches!(pixel.confirm(SIZE),Ok(Some(EditRequest::Crop(rect))) if rect==expected));
    pixel.cancel();
    assert!(!pixel.active());
    assert!(matches!(pixel.confirm(SIZE), Ok(None)));
}

#[test]
fn each_crop_handle_moves_only_its_edges() {
    let original = PixelRect {
        x: 50,
        y: 40,
        width: 100,
        height: 80,
    };
    let mut pixel = tools(Tool::Crop);
    for (point, x, y) in handles(original) {
        pixel.selection = Some(original);
        pixel.begin(point, SIZE, 2.0);
        pixel.extend(
            ImagePoint {
                x: point.x + 10.0,
                y: point.y + 10.0,
            },
            SIZE,
        );
        pixel.finish();
        let result = pixel.crop(SIZE).unwrap();
        assert_eq!(result.x, if x < 0 { 60 } else { 50 });
        assert_eq!(result.y, if y < 0 { 50 } else { 40 });
        assert_eq!(result.x + result.width, if x > 0 { 160 } else { 150 });
        assert_eq!(result.y + result.height, if y > 0 { 130 } else { 120 });
    }
}

fn paint(pixel: &mut PixelTools, events: Vec<Event>) -> Option<EditRequest> {
    let ctx = egui::Context::default();
    let transform = ViewportTransform::actual_size(
        SIZE,
        ViewportSize {
            width: 100.0,
            height: 80.0,
        },
        2.0,
        ZoomLimits::default(),
    )
    .unwrap();
    let canvas = Rect::from_min_size(pos2(10.0, 30.0), vec2(100.0, 80.0));
    let mut result = None;
    let mut output = ctx.run_ui(
        egui::RawInput {
            events,
            ..Default::default()
        },
        |ui| {
            if let Some(request) = pixel.paint(ui, canvas, transform, SIZE) {
                assert!(result.is_none());
                result = Some(request);
            }
        },
    );
    output.textures_delta.clear();
    result
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Default::default(),
    }
}

#[test]
fn mosaic_clips_fast_rectangle_to_image_and_ignores_outside_press() {
    let mut pixel = tools(Tool::Mosaic);
    let end = button(pos2(120.0, 120.0), false);
    assert!(paint(&mut pixel, vec![button(pos2(5.0, 40.0), true), end.clone()]).is_none());
    let request = paint(&mut pixel, vec![button(pos2(20.0, 40.0), true), end]);
    assert!(matches!(
        request,
        Some(EditRequest::Mosaic(
            PixelRegion::Rect(PixelRect {
                x: 20,
                y: 20,
                width: 180,
                height: 140
            }),
            12
        ))
    ));
    assert!(pixel.selection.is_none());
}

#[test]
fn brush_includes_release_and_cancels_on_focus_loss_or_escape() {
    let mut pixel = tools(Tool::Blur);
    pixel.blur_brush.enabled = true;
    let start = button(pos2(20.0, 40.0), true);
    let end = button(pos2(60.0, 80.0), false);
    let request = paint(
        &mut pixel,
        vec![
            start.clone(),
            Event::PointerMoved(pos2(35.0, 45.0)),
            end.clone(),
        ],
    );
    let Some(EditRequest::Blur(PixelRegion::BrushStroke { points, radius }, 6)) = request else {
        panic!()
    };
    assert_eq!(radius, 12.0);
    assert_eq!(
        points,
        [
            ImagePoint { x: 20.0, y: 20.0 },
            ImagePoint { x: 50.0, y: 30.0 },
            ImagePoint { x: 100.0, y: 100.0 }
        ]
    );
    assert!(
        paint(
            &mut pixel,
            vec![start.clone(), Event::WindowFocused(false), end.clone()]
        )
        .is_none()
    );
    assert!(paint(&mut pixel, vec![start]).is_none());
    pixel.cancel();
    assert!(paint(&mut pixel, vec![end]).is_none());
}

#[test]
fn ratio_handle_can_grow_and_return_to_the_exact_previous_selection() {
    let mut pixel = tools(Tool::Crop);
    pixel.selection = Some(PixelRect {
        x: 50,
        y: 40,
        width: 100,
        height: 80,
    });
    pixel.aspect = AspectRatio::Ratio(1, 1);
    let original = pixel.crop(SIZE);
    let start = ImagePoint { x: 140.0, y: 80.0 };
    pixel.begin(start, SIZE, 1.0);
    pixel.extend(ImagePoint { x: 150.0, y: 80.0 }, SIZE);
    assert_eq!(
        pixel.crop(SIZE),
        Some(PixelRect {
            x: 60,
            y: 35,
            width: 90,
            height: 90
        })
    );
    pixel.extend(start, SIZE);
    pixel.finish();
    assert_eq!(pixel.crop(SIZE), original);
}

#[test]
fn modal_interrupts_brush_before_an_unrelated_release() {
    use crate::app::{PendingAction, Viewrs, tests::Album};
    use std::time::{Duration, Instant};

    let album = Album::new();
    let ctx = egui::Context::default();
    let mut app = Viewrs::new(
        Default::default(),
        true,
        vec![album.image("a.pbm")],
        ctx.clone(),
        8192,
    )
    .unwrap();
    let frame = |app: &mut Viewrs, events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| app.show(ui),
        );
        output.textures_delta.clear();
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    while !app.editable() {
        frame(&mut app, vec![]);
        assert!(Instant::now() < deadline);
    }
    app.pixel = tools(Tool::Blur);
    app.pixel.blur_brush.enabled = true;
    app.pixel.begin(
        ImagePoint { x: 0.5, y: 0.5 },
        app.session().unwrap().size,
        1.0,
    );
    app.pending = Some(PendingAction::Navigate(egui::Key::PageDown));
    frame(&mut app, vec![button(pos2(400.0, 350.0), false)]);
    assert!(app.pixel.drag.is_none() && app.pixel.points.is_empty());
    app.pending = None;
    frame(&mut app, vec![button(pos2(20.0, 15.0), false)]);
    assert!(!app.busy());
    eframe::App::on_exit(&mut app);
}

#[test]
fn interruption_restores_completed_crop_after_handle_drag() {
    let mut pixel = tools(Tool::Crop);
    pixel.begin(ImagePoint { x: 20.0, y: 20.0 }, SIZE, 1.0);
    pixel.extend(ImagePoint { x: 80.0, y: 80.0 }, SIZE);
    pixel.finish();
    let completed = pixel.crop(SIZE);
    pixel.cancel_drag();
    assert_eq!(pixel.crop(SIZE), completed);
    pixel.begin(ImagePoint { x: 80.0, y: 80.0 }, SIZE, 1.0);
    pixel.extend(ImagePoint { x: 100.0, y: 100.0 }, SIZE);
    assert_ne!(pixel.crop(SIZE), completed);
    pixel.cancel_drag();
    assert_eq!(pixel.crop(SIZE), completed);
}

#[test]
fn brush_outside_image_does_not_trace_the_top_edge() {
    let mut pixel = tools(Tool::Blur);
    pixel.blur_brush.enabled = true;
    pixel.blur_brush.radius = 2;
    let request = paint(
        &mut pixel,
        vec![
            button(pos2(35.0, 32.5), true),
            Event::PointerMoved(pos2(35.0, 10.0)),
            button(pos2(85.0, 10.0), false),
        ],
    );
    let Some(EditRequest::Blur(region, radius)) = request else {
        panic!()
    };
    let mut buffer = viewrs_core::RgbaBuffer::new_filled(SIZE, [0, 0, 0, 255]).unwrap();
    for x in [50, 100] {
        buffer.as_bytes_mut()[x * 4] = 255;
    }
    viewrs_edit::apply_blur(
        &mut buffer,
        &region,
        radius,
        &viewrs_core::CancelToken::new(),
    )
    .unwrap();
    assert!(buffer.as_bytes()[50 * 4] < 255);
    assert_eq!(buffer.as_bytes()[100 * 4], 255);
}

#[test]
fn crop_card_keeps_selection_on_close_and_rejects_an_empty_constrained_region() {
    let mut pixel = PixelTools::default();
    pixel.start_crop();
    assert!(pixel.card_open() && !pixel.can_reset());
    assert!(matches!(pixel.confirm(SIZE), Ok(None)));
    pixel.selection = Some(PixelRect {
        x: 20,
        y: 10,
        width: 1,
        height: 8,
    });
    pixel.aspect = AspectRatio::Ratio(16, 9);
    pixel.close_card();
    assert!(!pixel.card_open() && pixel.can_reset());
    assert!(matches!(pixel.confirm(SIZE), Err(Key::InvalidCrop)));
    pixel.start_crop();
    pixel.aspect = AspectRatio::Free;
    assert!(
        matches!(pixel.confirm(SIZE),Ok(Some(EditRequest::Crop(rect))) if Some(rect)==pixel.selection)
    );
    assert!(pixel.can_reset());
    pixel.reset();
    assert!(!pixel.can_reset() && pixel.card_open());
    assert!(matches!(pixel.confirm(SIZE), Ok(None)));
}

#[test]
fn pixel_reset_only_discards_the_active_tool_parameters_and_gesture() {
    let mut pixel = tools(Tool::Mosaic);
    pixel.blur_radius = 23;
    pixel.aspect = AspectRatio::Ratio(3, 2);
    pixel.block_size = 24;
    pixel.mosaic_brush.enabled = true;
    pixel.begin(ImagePoint { x: 10., y: 10. }, SIZE, 1.);
    assert!(pixel.can_reset());
    pixel.reset();
    assert!(!pixel.can_reset() && pixel.active());
    assert!(pixel.finish().is_none());
    assert_eq!(pixel.blur_radius, 23);
    assert_eq!(pixel.aspect, AspectRatio::Ratio(3, 2));
}

#[test]
fn brush_mode_and_radius_are_independent_across_tools() {
    let mut pixel = tools(Tool::Mosaic);
    pixel.mosaic_brush = Brush {
        enabled: true,
        radius: 71,
    };
    pixel.tool = Tool::Blur;
    assert!(!pixel.can_reset());
    assert_eq!(pixel.brush_radius(), None);
    pixel.blur_brush = Brush {
        enabled: true,
        radius: 9,
    };
    pixel.reset();
    assert!(!pixel.can_reset());
    pixel.tool = Tool::Mosaic;
    assert_eq!(pixel.brush_radius(), Some(71));
    assert!(pixel.can_reset());
}

#[test]
fn full_crop_handles_render_and_accept_hits_outside_the_image_edge() {
    let ctx = egui::Context::default();
    let mut pixel = tools(Tool::Crop);
    pixel.selection = Some(PixelRect {
        x: 0,
        y: 0,
        width: 200,
        height: 160,
    });
    let canvas = Rect::from_min_size(pos2(12., 66.), vec2(200., 160.));
    let transform = ViewportTransform::actual_size(
        SIZE,
        ViewportSize {
            width: 200.,
            height: 160.,
        },
        1.,
        ZoomLimits::default(),
    )
    .unwrap();
    let mut render = |events| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                ui.set_clip_rect(canvas);
                pixel.paint(ui, canvas, transform, SIZE);
            },
        );
        out.textures_delta.clear();
        out
    };
    let out = render(vec![]);
    let mut count = 0;
    for shape in &out.shapes {
        if let egui::Shape::Circle(c) = &shape.shape
            && c.radius == 4.
        {
            count += 1;
            assert!(
                shape
                    .clip_rect
                    .contains_rect(Rect::from_center_size(c.center, vec2(9.5, 9.5)))
            );
        }
    }
    assert_eq!(count, 8);
    render(vec![
        button(canvas.left_center() - vec2(3., 0.), true),
        button(canvas.left_center() + vec2(12., 0.), false),
    ]);
    assert_eq!(pixel.crop(SIZE).unwrap().x, 15);
}
