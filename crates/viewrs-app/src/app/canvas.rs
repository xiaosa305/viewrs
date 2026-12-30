use eframe::egui::{self, Color32, MouseWheelUnit, Pos2, Rect, Vec2};
use viewrs_core::{
    FitMode, ImageSize, ScreenPoint, ScreenVec, ViewportSize, ViewportTransform, WheelBehavior,
    ZoomLimits,
};

use super::document::EditSession;
use crate::i18n::Key;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Background {
    #[default]
    Checkerboard,
    Black,
    White,
}

impl Background {
    pub fn cycle(&mut self) {
        *self = match self {
            Self::Checkerboard => Self::Black,
            Self::Black => Self::White,
            Self::White => Self::Checkerboard,
        };
    }

    pub fn label(self) -> Key {
        match self {
            Self::Checkerboard => Key::Checkerboard,
            Self::Black => Key::Black,
            Self::White => Key::White,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Fit,
    Free,
}

#[derive(Clone, Copy)]
pub(super) enum Action {
    Fit,
    Actual,
    Zoom(f64),
}

pub(super) struct View {
    pub transform: ViewportTransform,
    mode: Mode,
    viewport: ViewportSize,
    ppp: f64,
    drag: Option<Drag>,
}

struct Drag {
    last: Pos2,
    started: bool,
}

impl View {
    pub(super) fn fit(image: ImageSize, viewport: ViewportSize, ppp: f64) -> Option<Self> {
        let limits = ZoomLimits::default();
        let mut transform =
            ViewportTransform::fit(image, viewport, FitMode::ShrinkToFit, limits).ok()?;
        if transform.scale() * ppp > 1.0 {
            transform = ViewportTransform::actual_size(image, viewport, ppp, limits).ok()?;
        }
        Some(Self {
            transform,
            mode: Mode::Fit,
            viewport,
            ppp,
            drag: None,
        })
    }

    pub(super) fn resize(&mut self, image: ImageSize, viewport: ViewportSize, ppp: f64) {
        if self.viewport == viewport && self.ppp == ppp {
            return;
        }
        match self.mode {
            Mode::Fit => {
                if let Some(fit) = Self::fit(image, viewport, ppp) {
                    *self = fit;
                }
            }
            Mode::Free => {
                self.transform
                    .keep_center_on_resize(self.viewport, viewport);
                self.transform.clamp_pan(image, viewport);
                self.viewport = viewport;
                self.ppp = ppp;
            }
        }
    }

    fn zoom(&mut self, image: ImageSize, anchor: Vec2, factor: f64) {
        let anchor = ScreenPoint {
            x: anchor.x.into(),
            y: anchor.y.into(),
        };
        if self.transform.zoom_at(anchor, factor) {
            self.transform.clamp_pan(image, self.viewport);
            self.mode = Mode::Free;
        }
    }

    fn pan_to(&mut self, image: ImageSize, pos: Pos2, click_dist: f32) {
        let Some(drag) = &mut self.drag else {
            return;
        };
        let delta = pos - drag.last;
        if !drag.started && delta.length() <= click_dist {
            return;
        }
        drag.started = true;
        drag.last = pos;
        let before = self.transform;
        self.transform.pan_by(ScreenVec {
            x: delta.x.into(),
            y: delta.y.into(),
        });
        self.transform.clamp_pan(image, self.viewport);
        if before != self.transform {
            self.mode = Mode::Free;
        }
    }

    pub(super) fn sync(&mut self, transform: ViewportTransform) {
        self.transform = transform;
        self.mode = Mode::Free;
    }

    pub(super) fn interact(
        &mut self,
        response: &egui::Response,
        image: ImageSize,
        mut action: Option<Action>,
        pan: bool,
        wheel: Option<WheelBehavior>,
    ) -> Option<egui::Key> {
        let canvas = response.rect;
        let center = canvas.size() * 0.5;
        if !response.enabled() {
            self.drag = None;
            return None;
        }
        if !pan {
            self.drag = None;
        }
        if pan && response.double_clicked() {
            action = Some(if self.mode == Mode::Fit {
                Action::Actual
            } else {
                Action::Fit
            });
        }
        match action {
            Some(Action::Fit) => {
                if let Some(fit) = Self::fit(image, self.viewport, self.ppp) {
                    *self = fit;
                }
            }
            Some(Action::Actual) => {
                if let Ok(actual) = ViewportTransform::actual_size(
                    image,
                    self.viewport,
                    self.ppp,
                    ZoomLimits::default(),
                ) {
                    self.transform = actual;
                    self.mode = Mode::Free;
                }
            }
            Some(Action::Zoom(factor)) => self.zoom(image, center, factor),
            None => {}
        }

        if response.ctx.current_pass_index() != 0 {
            return None;
        }
        let click_dist = response
            .ctx
            .options(|options| options.input_options.max_click_dist);
        let mut navigate = None;
        response.ctx.input(|input| {
            let anchor = input
                .pointer
                .hover_pos()
                .filter(|&pos| canvas.contains(pos))
                .map_or(center, |pos| pos - canvas.min);
            for event in &input.events {
                // 抬起帧的 dragged() 为 false，按原始事件顺序保留同帧完成的拖动和最后一段位移。
                match *event {
                    egui::Event::PointerButton {
                        button: egui::PointerButton::Primary,
                        pos,
                        pressed,
                        ..
                    } => {
                        if !pan {
                            continue;
                        }
                        if pressed {
                            self.drag = canvas.contains(pos).then_some(Drag {
                                last: pos,
                                started: false,
                            });
                        } else {
                            self.pan_to(image, pos, click_dist);
                            self.drag = None;
                        }
                    }
                    egui::Event::PointerMoved(pos) => self.pan_to(image, pos, click_dist),
                    egui::Event::PointerGone | egui::Event::WindowFocused(false) => {
                        self.drag = None
                    }
                    egui::Event::MouseWheel { unit, delta, .. } => {
                        if input
                            .pointer
                            .hover_pos()
                            .is_some_and(|pos| !canvas.contains(pos))
                        {
                            continue;
                        }
                        match wheel {
                            Some(WheelBehavior::Zoom) => {}
                            Some(WheelBehavior::Navigate) => {
                                if delta.y != 0. {
                                    navigate = Some(if delta.y > 0. {
                                        egui::Key::ArrowLeft
                                    } else {
                                        egui::Key::ArrowRight
                                    });
                                }
                                continue;
                            }
                            None => continue,
                        }
                        let steps = f64::from(delta.y)
                            * match unit {
                                MouseWheelUnit::Line => 1.0,
                                MouseWheelUnit::Point => 1.0 / 40.0,
                                MouseWheelUnit::Page => 4.0,
                            };
                        self.zoom(image, anchor, 1.2_f64.powf(steps));
                    }
                    _ => {}
                }
            }
        });
        navigate
    }
}

pub(super) enum Frame<'a> {
    Document(&'a EditSession),
    Preview(&'a egui::TextureHandle),
}

#[derive(Default)]
pub(super) struct Canvas {
    pub background: Background,
    pub view: Option<View>,
    checker: Option<egui::TextureHandle>,
    pub color_preview: Option<egui::TextureHandle>,
}

impl Canvas {
    pub(super) fn release_checker(&mut self) {
        self.checker = None;
    }

    pub fn rebase(&mut self, old: ImageSize, new: ImageSize) {
        if old == new {
            return;
        }
        if let Some(view) = &mut self.view {
            let ratio = if old.width >= old.height {
                f64::from(old.width) / f64::from(new.width)
            } else {
                f64::from(old.height) / f64::from(new.height)
            };
            let offset = view.transform.offset();
            view.transform.zoom_at(
                ScreenPoint {
                    x: offset.x,
                    y: offset.y,
                },
                ratio,
            );
            view.transform.clamp_pan(new, view.viewport);
            view.mode = Mode::Free;
        }
    }

    pub fn paint(
        &mut self,
        ui: &mut egui::Ui,
        image: Option<Frame<'_>>,
        action: Option<Action>,
        pan: bool,
        compare: bool,
        wheel: Option<WheelBehavior>,
    ) -> (egui::Response, Option<egui::Key>) {
        let mut navigate = None;
        let (response, painter) =
            ui.allocate_painter(ui.available_size(), egui::Sense::click_and_drag());
        let canvas = response.rect;
        let fill = match self.background {
            Background::Checkerboard => Color32::from_gray(30),
            Background::Black => Color32::BLACK,
            Background::White => Color32::WHITE,
        };
        painter.rect_filled(canvas, 0, fill);
        let Some(image) = image.filter(|_| canvas.is_positive()) else {
            return (response, None);
        };
        let viewport = ViewportSize {
            width: canvas.width().into(),
            height: canvas.height().into(),
        };
        let ppp = ui.ctx().pixels_per_point().into();
        let (size, texture, transform) = match image {
            Frame::Preview(texture) => {
                let mut size = texture.resolution_vec2();
                let scale = (canvas.width() / size.x).min(canvas.height() / size.y);
                size *= scale;
                let rect = Rect::from_center_size(canvas.center(), size);
                if let Some(view) = self.view.as_mut() {
                    view.drag = None;
                }
                Self::paint_texture(
                    self.background,
                    &mut self.checker,
                    ui,
                    &painter,
                    texture,
                    rect,
                );
                if wheel == Some(WheelBehavior::Navigate)
                    && response.enabled()
                    && ui.ctx().current_pass_index() == 0
                {
                    navigate = ui.input(|input| {
                        if input
                            .pointer
                            .hover_pos()
                            .is_some_and(|pos| !canvas.contains(pos))
                        {
                            return None;
                        }
                        input.events.iter().rev().find_map(|event| match event {
                            egui::Event::MouseWheel { delta, .. } if delta.y != 0. => {
                                Some(if delta.y > 0. {
                                    egui::Key::ArrowLeft
                                } else {
                                    egui::Key::ArrowRight
                                })
                            }
                            _ => None,
                        })
                    });
                }
                return (response, navigate);
            }
            Frame::Document(image) => {
                if self.view.is_none() {
                    self.view = View::fit(image.size, viewport, ppp);
                }
                let Some(view) = &mut self.view else {
                    return (response, None);
                };
                view.resize(image.size, viewport, ppp);
                if compare {
                    view.drag = None;
                    let size = if image.texture.id() == image.original.id() {
                        image.size
                    } else {
                        image.source.size()
                    };
                    let transform = if image.size == size {
                        view.transform
                    } else {
                        let Some(original) = View::fit(size, viewport, ppp) else {
                            return (response, None);
                        };
                        original.transform
                    };
                    (size, &image.original, transform)
                } else {
                    navigate = view.interact(&response, image.size, action, pan, wheel);
                    (
                        image.size,
                        self.color_preview.as_ref().unwrap_or(&image.texture),
                        view.transform,
                    )
                }
            }
        };
        if let Some(bounds) = transform.image_bounds_in_screen(size) {
            let absolute = |p: ScreenPoint| canvas.min + egui::vec2(p.x as f32, p.y as f32);
            let rect = Rect::from_min_max(absolute(bounds.min), absolute(bounds.max));
            Self::paint_texture(
                self.background,
                &mut self.checker,
                ui,
                &painter,
                texture,
                rect,
            );
        }
        (response, navigate)
    }

    fn paint_texture(
        background: Background,
        checker: &mut Option<egui::TextureHandle>,
        ui: &egui::Ui,
        painter: &egui::Painter,
        texture: &egui::TextureHandle,
        rect: Rect,
    ) {
        if background == Background::Checkerboard {
            let checker = checker.get_or_insert_with(|| {
                let a = Color32::from_gray(82);
                let b = Color32::from_gray(106);
                ui.ctx().load_texture(
                    "checker",
                    egui::ColorImage::new([2, 2], vec![a, b, b, a]),
                    egui::TextureOptions::NEAREST_REPEAT,
                )
            });
            painter.image(
                checker.id(),
                rect,
                Rect::from_min_size(Pos2::ZERO, rect.size() / 20.0),
                Color32::WHITE,
            );
        }
        painter.image(
            texture.id(),
            rect,
            Rect::from_min_size(Pos2::ZERO, Vec2::splat(1.0)),
            Color32::WHITE,
        );
    }

    pub fn percent(&self) -> Option<f64> {
        self.view
            .as_ref()
            .map(|view| view.transform.scale() * view.ppp * 100.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drag(frames: Vec<Vec<egui::Event>>) -> ScreenVec {
        let ctx = egui::Context::default();
        let viewport = ViewportSize {
            width: 640.0,
            height: 480.0,
        };
        let image = ImageSize {
            width: 1280,
            height: 960,
        };
        let mut view = View::fit(image, viewport, 1.0).unwrap();
        view.zoom(image, egui::vec2(320.0, 240.0), 2.0);
        let before = view.transform.offset();
        for events in std::iter::once(vec![]).chain(frames) {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(640.0, 480.0))),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let (response, _) =
                    ui.allocate_painter(ui.available_size(), egui::Sense::click_and_drag());
                view.interact(&response, image, None, true, Some(WheelBehavior::Zoom));
            });
            output.textures_delta.clear();
        }
        let after = view.transform.offset();
        ScreenVec {
            x: after.x - before.x,
            y: after.y - before.y,
        }
    }

    fn button(pos: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }

    #[test]
    fn drag_includes_movement_on_release() {
        use egui::{Event::PointerMoved, pos2};
        let start = pos2(100.0, 100.0);
        let middle = pos2(140.0, 130.0);
        let end = pos2(190.0, 160.0);
        let delta = drag(vec![
            vec![PointerMoved(start), button(start, true)],
            vec![PointerMoved(middle)],
            vec![PointerMoved(end), button(end, false)],
        ]);
        assert_eq!(delta, ScreenVec { x: 90.0, y: 60.0 });
    }

    #[test]
    fn fast_drag_in_one_frame_only_starts_inside_canvas() {
        use egui::{Event::PointerMoved, pos2};
        let end = pos2(190.0, 160.0);
        let gesture = |start| {
            drag(vec![vec![
                PointerMoved(start),
                button(start, true),
                PointerMoved(end),
                button(end, false),
            ]])
        };
        assert_eq!(gesture(pos2(100.0, 100.0)), ScreenVec { x: 90.0, y: 60.0 });
        assert_eq!(gesture(pos2(100.0, -10.0)), ScreenVec { x: 0.0, y: 0.0 });
    }

    #[test]
    fn hidpi_fit_caps_small_images_without_limiting_manual_zoom() {
        let viewport = ViewportSize {
            width: 640.0,
            height: 480.0,
        };
        let image = ImageSize {
            width: 100,
            height: 80,
        };
        for ppp in [1.0, 1.25, 1.5, 2.0] {
            let mut view = View::fit(image, viewport, ppp).unwrap();
            let bounds = view.transform.image_bounds_in_screen(image).unwrap();
            assert!(((bounds.max.x - bounds.min.x) * ppp - 100.0).abs() < 1e-9);
            view.zoom(image, egui::vec2(320.0, 240.0), 2.0);
            assert!((view.transform.scale() * ppp - 2.0).abs() < 1e-9);
        }
    }

    #[test]
    fn svg_freeze_and_resume_preserve_panned_bounds() {
        let intrinsic = ImageSize {
            width: 1000,
            height: 1000,
        };
        let bitmap = ImageSize {
            width: 4000,
            height: 4000,
        };
        let viewport = ViewportSize {
            width: 1000.,
            height: 1000.,
        };
        let mut view = View::fit(intrinsic, viewport, 1.).unwrap();
        view.zoom(intrinsic, egui::vec2(500., 300.), 4.);
        let bounds = view.transform.image_bounds_in_screen(intrinsic);
        let mut canvas = Canvas {
            view: Some(view),
            ..Default::default()
        };
        for (old, new) in [(intrinsic, bitmap), (bitmap, intrinsic)] {
            canvas.rebase(old, new);
            assert_eq!(
                canvas
                    .view
                    .as_ref()
                    .unwrap()
                    .transform
                    .image_bounds_in_screen(new),
                bounds
            );
        }
    }

    #[test]
    fn zoom_preserves_pointer_and_free_resize_preserves_center() {
        let viewport = ViewportSize {
            width: 640.0,
            height: 480.0,
        };
        let image = ImageSize {
            width: 2560,
            height: 1920,
        };
        let mut view = View::fit(image, viewport, 1.5).unwrap();
        let anchor = ScreenPoint { x: 90.0, y: 110.0 };
        let original = view.transform.screen_to_image(anchor);
        view.zoom(image, egui::vec2(90.0, 110.0), 2.0);
        assert_eq!(view.transform.screen_to_image(anchor), original);
        let center = view
            .transform
            .screen_to_image(ScreenPoint { x: 320.0, y: 240.0 });
        view.resize(
            image,
            ViewportSize {
                width: 540.0,
                height: 400.0,
            },
            1.5,
        );
        assert_eq!(
            view.transform
                .screen_to_image(ScreenPoint { x: 270.0, y: 200.0 }),
            center
        );
    }
}
