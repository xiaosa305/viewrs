use crate::ui::{icons::Icon, theme::GlassTheme, widgets::icon_button};
mod resize;
#[cfg(test)]
mod tests;

use eframe::egui::{self, Color32, Event, Pos2, Rect, Stroke};
use viewrs_core::{ImagePoint, ImageSize, Language, PixelRect, ScreenPoint, ViewportTransform};
use viewrs_edit::{AspectRatio, FlipAxis, PixelRegion, QuarterTurn, constrain_crop};

use super::worker::EditRequest;
use crate::i18n::{Key, text};
use resize::Resize;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Browse,
    Crop,
    Mosaic,
    Blur,
}

#[derive(Clone, Copy, PartialEq)]
struct Brush {
    enabled: bool,
    radius: u32,
}

impl Default for Brush {
    fn default() -> Self {
        Self {
            enabled: false,
            radius: 12,
        }
    }
}

struct Drag {
    start: ImagePoint,
    handle: Option<(PixelRect, i8, i8)>,
    original: Option<PixelRect>,
}

pub(super) struct PixelTools {
    tool: Tool,
    aspect: AspectRatio,
    resize: Option<Resize>,
    resize_applying: bool,
    card: bool,
    selection: Option<PixelRect>,
    drag: Option<Drag>,
    mosaic_brush: Brush,
    blur_brush: Brush,
    points: Vec<ImagePoint>,
    block_size: u32,
    blur_radius: u32,
}

impl Default for PixelTools {
    fn default() -> Self {
        Self {
            tool: Tool::Browse,
            aspect: AspectRatio::Free,
            resize: None,
            resize_applying: false,
            card: false,
            selection: None,
            drag: None,
            mosaic_brush: Default::default(),
            blur_brush: Default::default(),
            points: Vec::new(),
            block_size: 12,
            blur_radius: 6,
        }
    }
}

impl PixelTools {
    pub fn active(&self) -> bool {
        self.tool != Tool::Browse
    }

    pub fn modal(&self) -> bool {
        self.resize.is_some() && !self.resize_applying
    }

    pub fn sync_resize(&mut self, size: ImageSize) {
        if self.modal() {
            self.resize = Some(Resize::new(size));
        }
    }

    pub fn cancel_drag(&mut self) {
        if let Some(drag) = self.drag.take() {
            self.selection = drag.original;
            self.points.clear();
        }
    }

    fn clear_selection(&mut self) {
        self.drag = None;
        self.selection = None;
        self.points.clear();
    }

    pub fn start_crop(&mut self) {
        if self.tool != Tool::Crop {
            self.clear_selection();
            self.tool = Tool::Crop;
        }
        self.card = true;
    }

    pub fn card_open(&self) -> bool {
        self.card && self.active() && !self.modal()
    }

    pub fn close_card(&mut self) {
        self.card = false;
    }

    pub fn card_title(&self) -> Key {
        match self.tool {
            Tool::Browse => Key::Browse,
            Tool::Crop => Key::Crop,
            Tool::Mosaic => Key::Mosaic,
            Tool::Blur => Key::Blur,
        }
    }

    pub fn can_reset(&self) -> bool {
        let defaults = Self::default();
        self.drag.is_some()
            || self.selection.is_some()
            || match self.tool {
                Tool::Browse => false,
                Tool::Crop => self.aspect != defaults.aspect,
                Tool::Mosaic => {
                    self.mosaic_brush != defaults.mosaic_brush
                        || self.block_size != defaults.block_size
                }
                Tool::Blur => {
                    self.blur_brush != defaults.blur_brush
                        || self.blur_radius != defaults.blur_radius
                }
            }
    }

    pub fn reset(&mut self) {
        let defaults = Self::default();
        self.clear_selection();
        match self.tool {
            Tool::Browse => {}
            Tool::Crop => self.aspect = defaults.aspect,
            Tool::Mosaic => {
                self.mosaic_brush = defaults.mosaic_brush;
                self.block_size = defaults.block_size;
            }
            Tool::Blur => {
                self.blur_brush = defaults.blur_brush;
                self.blur_radius = defaults.blur_radius;
            }
        }
    }

    pub fn confirm(&self, size: ImageSize) -> Result<Option<EditRequest>, Key> {
        if self.tool == Tool::Crop && self.selection.is_some() {
            let crop = self.crop(size).ok_or(Key::InvalidCrop)?;
            return Ok(Some(EditRequest::Crop(crop)));
        }
        Ok(None)
    }

    pub fn rail(
        &mut self,
        ui: &mut egui::Ui,
        lang: Language,
        size: ImageSize,
    ) -> Option<EditRequest> {
        let theme = GlassTheme::from_ui(ui);
        let button = |ui: &mut egui::Ui, icon, key, active| {
            icon_button(ui, &theme, icon, active, text(lang, key), None).clicked()
        };
        if button(ui, Icon::Crop, Key::Crop, self.tool == Tool::Crop) {
            if self.tool == Tool::Crop && self.card {
                self.close_card();
            } else {
                self.start_crop();
            }
        }
        let mut action = None;
        for (icon, key, request) in [
            (
                Icon::RotateLeft,
                Key::RotateLeft,
                EditRequest::Rotate(QuarterTurn::Ccw90),
            ),
            (
                Icon::RotateRight,
                Key::RotateRight,
                EditRequest::Rotate(QuarterTurn::Cw90),
            ),
            (
                Icon::FlipHorizontal,
                Key::FlipHorizontal,
                EditRequest::Flip(FlipAxis::Horizontal),
            ),
            (
                Icon::FlipVertical,
                Key::FlipVertical,
                EditRequest::Flip(FlipAxis::Vertical),
            ),
        ] {
            if button(ui, icon, key, false) {
                action = Some(request);
            }
        }
        let (rect, _) = ui.allocate_exact_size(egui::vec2(24., 12.), egui::Sense::hover());
        ui.painter().hline(
            rect.x_range(),
            rect.center().y,
            ui.visuals().widgets.noninteractive.bg_stroke,
        );
        for (tool, icon, key) in [
            (Tool::Mosaic, Icon::Mosaic, Key::Mosaic),
            (Tool::Blur, Icon::Blur, Key::Blur),
        ] {
            if button(ui, icon, key, self.tool == tool) {
                if self.tool == tool {
                    self.card = !self.card;
                } else {
                    self.clear_selection();
                    self.tool = tool;
                    self.card = true;
                }
            }
        }
        if button(ui, Icon::Resize, Key::Resize, self.modal()) {
            self.resize = Some(Resize::new(size));
        }
        action
    }

    pub fn parameters(&mut self, ui: &mut egui::Ui, lang: Language, size: ImageSize) {
        let label = |key| text(lang, key);
        if self.tool == Tool::Crop {
            use AspectRatio::*;
            let name = |aspect| match aspect {
                Free => label(Key::Free).to_owned(),
                Original => label(Key::Original).to_owned(),
                Ratio(w, h) => format!("{w}:{h}"),
            };
            ui.label(label(Key::Ratio));
            egui::ComboBox::from_id_salt("crop-ratio")
                .width(76.0)
                .selected_text(name(self.aspect))
                .show_ui(ui, |ui| {
                    for aspect in [
                        Free,
                        Original,
                        Ratio(1, 1),
                        Ratio(4, 3),
                        Ratio(16, 9),
                        Ratio(3, 2),
                    ] {
                        ui.selectable_value(&mut self.aspect, aspect, name(aspect));
                    }
                });
            if let Some(rect) = self.crop(size) {
                ui.label(format!("{} x {}", rect.width, rect.height));
            }
        } else {
            let (key, amount, min, brush) = if self.tool == Tool::Mosaic {
                (
                    Key::BlockSize,
                    &mut self.block_size,
                    2,
                    &mut self.mosaic_brush,
                )
            } else {
                (
                    Key::BlurRadius,
                    &mut self.blur_radius,
                    1,
                    &mut self.blur_brush,
                )
            };
            ui.horizontal(|ui| {
                ui.selectable_value(&mut brush.enabled, false, label(Key::Rectangle));
                ui.selectable_value(&mut brush.enabled, true, label(Key::Brush));
            });
            let name = ui.label(label(key));
            ui.add(egui::DragValue::new(amount).range(min..=256))
                .labelled_by(name.id);
            if brush.enabled {
                let name = ui.label(label(Key::BrushRadius));
                ui.add(egui::DragValue::new(&mut brush.radius).range(1..=512))
                    .labelled_by(name.id);
            }
        }
    }

    pub fn restore_resize(&mut self) {
        self.resize_applying = false;
    }

    pub fn dialog(
        &mut self,
        ctx: &egui::Context,
        lang: Language,
        size: ImageSize,
        max_dimension: u32,
    ) -> Option<EditRequest> {
        let (close, request) = self.resize.as_mut()?.show(ctx, lang, size, max_dimension);
        if request.is_some() {
            self.resize_applying = true;
        } else if close {
            self.resize = None;
        }
        request
    }

    fn crop(&self, size: ImageSize) -> Option<PixelRect> {
        constrain_crop(self.selection?, size, self.aspect).ok()
    }

    pub fn cancel(&mut self) {
        self.clear_selection();
        self.tool = Tool::Browse;
        self.close_card();
    }

    fn brush_radius(&self) -> Option<u32> {
        let brush = match self.tool {
            Tool::Mosaic => self.mosaic_brush,
            Tool::Blur => self.blur_brush,
            _ => return None,
        };
        brush.enabled.then_some(brush.radius)
    }

    fn handle_at(
        &self,
        point: ImagePoint,
        size: ImageSize,
        scale: f64,
    ) -> Option<(PixelRect, i8, i8)> {
        if self.tool == Tool::Crop
            && let Some(rect) = self.crop(size)
        {
            handles(rect)
                .filter_map(|(p, x, y)| {
                    let distance = (p.x - point.x).hypot(p.y - point.y) * scale;
                    (distance <= 8.0).then_some((distance, x, y))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, x, y)| (rect, x, y))
        } else {
            None
        }
    }

    fn begin(&mut self, point: ImagePoint, size: ImageSize, scale: f64) {
        let handle = self.handle_at(point, size, scale);
        if handle.is_none()
            && (point.x < 0.0
                || point.y < 0.0
                || point.x >= size.width.into()
                || point.y >= size.height.into())
        {
            return;
        }
        let original = self.selection;
        if handle.is_none() {
            self.clear_selection();
        }
        self.drag = Some(Drag {
            start: point,
            original,
            handle,
        });
        self.extend(point, size);
    }

    fn extend(&mut self, point: ImagePoint, size: ImageSize) {
        let Some(drag) = &self.drag else { return };
        if self.brush_radius().is_some() {
            if self.points.last() != Some(&point) {
                self.points.push(point);
            }
            return;
        }
        let point = if drag.handle.is_some() {
            point
        } else {
            ImagePoint {
                x: point.x.clamp(0.0, size.width.into()),
                y: point.y.clamp(0.0, size.height.into()),
            }
        };
        let (a, b) = if let Some((rect, x, y)) = drag.handle {
            let mut a = ImagePoint {
                x: rect.x.into(),
                y: rect.y.into(),
            };
            let mut b = ImagePoint {
                x: (rect.x + rect.width).into(),
                y: (rect.y + rect.height).into(),
            };
            let dx = (point.x - drag.start.x).round();
            let dy = (point.y - drag.start.y).round();
            if (x == 0 || dx == 0.0) && (y == 0 || dy == 0.0) {
                self.selection = drag.original;
                return;
            }
            if x < 0 {
                a.x = (a.x + dx).clamp(0.0, b.x - 1.0);
            }
            if x > 0 {
                b.x = (b.x + dx).clamp(a.x + 1.0, size.width.into());
            }
            if y < 0 {
                a.y = (a.y + dy).clamp(0.0, b.y - 1.0);
            }
            if y > 0 {
                b.y = (b.y + dy).clamp(a.y + 1.0, size.height.into());
            }
            if self.aspect != AspectRatio::Free {
                // 单边拖动时为另一轴留出对称扩展空间，比例仍由 constrain_crop 决定。
                if x == 0 {
                    let room = a.x.min(f64::from(size.width) - b.x);
                    a.x -= room;
                    b.x += room;
                }
                if y == 0 {
                    let room = a.y.min(f64::from(size.height) - b.y);
                    a.y -= room;
                    b.y += room;
                }
            }
            (a, b)
        } else {
            (drag.start, point)
        };
        let x = a.x.min(b.x).floor() as u32;
        let y = a.y.min(b.y).floor() as u32;
        self.selection = (a.x != b.x && a.y != b.y).then_some(PixelRect {
            x,
            y,
            width: a.x.max(b.x).ceil() as u32 - x,
            height: a.y.max(b.y).ceil() as u32 - y,
        });
    }

    fn finish(&mut self) -> Option<EditRequest> {
        self.drag.take()?;
        if self.tool == Tool::Crop {
            return None;
        }
        let region = if let Some(radius) = self.brush_radius() {
            PixelRegion::BrushStroke {
                points: std::mem::take(&mut self.points),
                radius: radius.into(),
            }
        } else {
            PixelRegion::Rect(self.selection.take()?)
        };
        match self.tool {
            Tool::Mosaic => Some(EditRequest::Mosaic(region, self.block_size)),
            Tool::Blur => Some(EditRequest::Blur(region, self.blur_radius)),
            _ => None,
        }
    }

    pub fn paint(
        &mut self,
        ui: &egui::Ui,
        canvas: Rect,
        transform: ViewportTransform,
        size: ImageSize,
    ) -> Option<EditRequest> {
        let to_image = |pos: Pos2| {
            let local = pos - canvas.min;
            transform.screen_to_image(ScreenPoint {
                x: local.x.into(),
                y: local.y.into(),
            })
        };
        if ui.ctx().current_pass_index() == 0 {
            let request = ui.input(|input| {
                for event in &input.events {
                    match *event {
                        Event::PointerButton {
                            button: egui::PointerButton::Primary,
                            pos,
                            pressed,
                            ..
                        } => {
                            let Some(point) = to_image(pos) else { continue };
                            if pressed {
                                if canvas.contains(pos)
                                    || (canvas.expand(6.).contains(pos)
                                        && self.handle_at(point, size, transform.scale()).is_some())
                                {
                                    self.begin(point, size, transform.scale());
                                }
                            } else {
                                self.extend(point, size);
                                if let Some(request) = self.finish() {
                                    return Some(request);
                                }
                            }
                        }
                        Event::PointerMoved(pos) => {
                            if let Some(point) = to_image(pos) {
                                self.extend(point, size);
                            }
                        }
                        Event::PointerGone | Event::WindowFocused(false) => self.cancel_drag(),
                        _ => {}
                    }
                }
                None
            });
            if request.is_some() {
                return request;
            }
        }
        let bounds = transform.image_bounds_in_screen(size)?;
        let screen = |point: ScreenPoint| canvas.min + egui::vec2(point.x as f32, point.y as f32);
        let project = |point| transform.image_to_screen(point).map(screen);
        let area = Rect::from_min_max(screen(bounds.min), screen(bounds.max));
        let painter = ui.painter_at(canvas.intersect(area));
        let accent = Color32::from_rgb(55, 175, 255);
        let fill = accent.gamma_multiply(0.35);
        if let Some(radius) = self.brush_radius() {
            let points = self
                .points
                .iter()
                .copied()
                .filter_map(project)
                .collect::<Vec<_>>();
            let radius = (f64::from(radius) * transform.scale()) as f32;
            if let Some(&last) = points.last() {
                painter.circle_filled(last, radius, fill);
                painter.add(egui::Shape::line(points, Stroke::new(radius * 2.0, fill)));
            }
        } else {
            let rect = if self.tool == Tool::Crop {
                self.crop(size)?
            } else {
                self.selection?
            };
            let min = project(ImagePoint {
                x: rect.x.into(),
                y: rect.y.into(),
            })?;
            let max = project(ImagePoint {
                x: (rect.x + rect.width).into(),
                y: (rect.y + rect.height).into(),
            })?;
            let bounds = Rect::from_min_max(min, max);
            painter.rect(
                bounds,
                0,
                fill,
                Stroke::new(1.5, accent),
                egui::StrokeKind::Inside,
            );
            if self.tool == Tool::Crop {
                let painter = ui
                    .ctx()
                    .layer_painter(ui.layer_id())
                    .with_clip_rect(canvas.expand(5.));
                for (point, _, _) in handles(rect) {
                    painter.circle(
                        project(point)?,
                        4.0,
                        Color32::WHITE,
                        Stroke::new(1.5, accent),
                    );
                }
            }
        }
        None
    }
}

fn handles(rect: PixelRect) -> impl Iterator<Item = (ImagePoint, i8, i8)> {
    [
        (-1, -1),
        (0, -1),
        (1, -1),
        (1, 0),
        (1, 1),
        (0, 1),
        (-1, 1),
        (-1, 0),
    ]
    .into_iter()
    .map(move |(x, y)| {
        (
            ImagePoint {
                x: f64::from(rect.x) + f64::from(x + 1) * f64::from(rect.width) / 2.0,
                y: f64::from(rect.y) + f64::from(y + 1) * f64::from(rect.height) / 2.0,
            },
            x,
            y,
        )
    })
}
