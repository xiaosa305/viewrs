mod properties;
#[cfg(test)]
mod tests;

use std::sync::atomic::{AtomicU64, Ordering};

use eframe::egui::{self, Event, PointerButton, Pos2, Rect};
use viewrs_annotate::{
    AnnotateCommand, Annotation, AnnotationDocument, AnnotationHandle, AnnotationId,
    AnnotationKind as Kind, apply_handle_drag, hit_test, hit_test_handle, translate,
};
use viewrs_core::{ImagePoint, ImageRect, ImageSize, ScreenPoint, ViewportTransform};

use super::preview::paint_annotation;
use properties::Properties;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tool {
    #[default]
    Select,
    Rectangle,
    RoundedRect,
    Ellipse,
    Line,
    Arrow,
    Freehand,
    Highlighter,
    TextBox,
    Callout,
}

enum Drag {
    Draw {
        start: ImagePoint,
        end: ImagePoint,
        points: Vec<ImagePoint>,
    },
    Move {
        start: ImagePoint,
        original: Annotation,
        handle: Option<AnnotationHandle>,
        group: u64,
    },
}

struct Inline {
    id: egui::Id,
    text: String,
    context: Option<egui::Context>,
    pass: Option<u64>,
}

impl Drop for Inline {
    fn drop(&mut self) {
        if let Some(ctx) = &self.context {
            ctx.memory_mut(|memory| memory.surrender_focus(self.id));
            ctx.data_mut(|data| data.remove::<egui::text_edit::TextEditState>(self.id));
        }
    }
}

#[derive(Default)]
pub(super) struct AnnotationTools {
    tool: Tool,
    card: bool,
    properties: Properties,
    property_group: Option<u64>,
    selected: Option<AnnotationId>,
    drag: Option<Drag>,
    new_text: bool,
    inline: Option<Inline>,
}

fn next_group() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl AnnotationTools {
    pub fn selected(&self) -> Option<AnnotationId> {
        self.selected
    }

    fn item<'a>(&self, doc: &'a AnnotationDocument) -> Option<&'a Annotation> {
        let id = self.selected?;
        doc.annotations().iter().find(|a| a.id == id)
    }

    pub fn editing(&self) -> bool {
        self.inline.is_some()
    }

    pub fn cancel_drag(&mut self) {
        self.drag = None;
        self.new_text = false;
    }

    pub fn applied(&mut self, doc: &AnnotationDocument) {
        if let Some(edit) = &self.inline
            && let Some(item) = self.item(doc)
            && matches!(&item.kind, Kind::TextBox { text, .. } if *text == edit.text)
        {
            self.inline = None;
        }
        if std::mem::take(&mut self.new_text)
            && let Some(item) = doc.annotations().last()
        {
            self.edit_text(item);
        }
        if self.item(doc).is_none() {
            self.selected = None;
            self.inline = None;
        }
    }

    fn edit_text(&mut self, item: &Annotation) {
        if let Kind::TextBox { text, .. } = &item.kind {
            self.tool = Tool::Select;
            self.selected = Some(item.id);
            self.inline = Some(Inline {
                id: egui::Id::unique(("inline-text", next_group())),
                text: text.clone(),
                context: None,
                pass: None,
            });
            self.drag = None;
        }
    }

    pub fn commit_text(&mut self, doc: &AnnotationDocument) -> Option<AnnotateCommand> {
        let edit = self.inline.as_ref()?;
        let mut item = self.item(doc)?.clone();
        let Kind::TextBox { text, .. } = &mut item.kind else {
            return None;
        };
        if *text == edit.text {
            self.inline = None;
            return None;
        }
        // Keep the draft until the command stack accepts the change.
        text.clone_from(&edit.text);
        Some(AnnotateCommand::update(item, None))
    }

    pub fn refocus_text(&self, ctx: &egui::Context) {
        if let Some(edit) = &self.inline {
            ctx.memory_mut(|memory| memory.request_focus(edit.id));
        }
    }

    pub fn key(&mut self, key: egui::Key, doc: &AnnotationDocument) -> Option<AnnotateCommand> {
        if self.editing() {
            return None;
        }
        match key {
            egui::Key::Delete | egui::Key::Backspace => {
                self.cancel_drag();
                Some(AnnotateCommand::remove(self.item(doc)?.id))
            }
            egui::Key::Escape => {
                self.cancel_drag();
                self.selected = None;
                self.tool = Tool::Select;
                None
            }
            _ => None,
        }
    }

    fn begin(&mut self, doc: &AnnotationDocument, point: ImagePoint, size: ImageSize, scale: f64) {
        self.drag = None;
        if self.tool == Tool::Select {
            let handle = self
                .item(doc)
                .and_then(|item| hit_test_handle(item, point, 6.0 / scale));
            if handle.is_none() {
                self.selected = hit_test(doc, point, 4.0 / scale);
                self.card = self.selected.is_some();
            }
            if let Some(item) = self.item(doc) {
                self.drag = Some(Drag::Move {
                    start: point,
                    original: item.clone(),
                    handle,
                    group: next_group(),
                });
            }
        } else if (0.0..f64::from(size.width)).contains(&point.x)
            && (0.0..f64::from(size.height)).contains(&point.y)
        {
            let points = if matches!(self.tool, Tool::Freehand | Tool::Highlighter) {
                vec![point]
            } else {
                Vec::new()
            };
            self.drag = Some(Drag::Draw {
                start: point,
                end: point,
                points,
            });
        }
    }

    fn motion(&mut self, point: ImagePoint) {
        if let Some(Drag::Draw { end, points, .. }) = &mut self.drag {
            *end = point;
            if !points.is_empty() && points.last() != Some(&point) {
                points.push(point);
            }
        }
    }

    fn moved(&self, doc: &AnnotationDocument, point: ImagePoint) -> Option<AnnotateCommand> {
        let Drag::Move {
            start,
            original,
            handle,
            group,
        } = self.drag.as_ref()?
        else {
            return None;
        };
        let current = self.item(doc)?;
        let mut next = original.clone();
        let (dx, dy) = (point.x - start.x, point.y - start.y);
        if let Some(handle) = handle {
            apply_handle_drag(
                &mut next,
                handle.kind,
                ImagePoint {
                    x: handle.point.x + dx,
                    y: handle.point.y + dy,
                },
            )
            .ok()?;
        } else {
            translate(&mut next, dx, dy).ok()?;
        }
        (next != *current).then(|| AnnotateCommand::update(next, Some(*group)))
    }

    fn shape(&self, doc: &AnnotationDocument) -> Option<Kind> {
        let Drag::Draw { start, end, points } = self.drag.as_ref()? else {
            return None;
        };
        let (start, end) = (*start, *end);
        let rect = ImageRect {
            min: ImagePoint {
                x: start.x.min(end.x),
                y: start.y.min(end.y),
            },
            max: ImagePoint {
                x: start.x.max(end.x),
                y: start.y.max(end.y),
            },
        };
        let side = (rect.max.x - rect.min.x).min(rect.max.y - rect.min.y);
        let p = &self.properties;
        match self.tool {
            Tool::Rectangle if side > 0.0 => Some(Kind::Rect(rect)),
            Tool::RoundedRect if side > 0.0 => Some(Kind::RoundedRect {
                rect,
                corner_radius: p.corner.min(side / 2.0),
            }),
            Tool::Ellipse if side > 0.0 => Some(Kind::Ellipse(rect)),
            Tool::Line if start != end => Some(Kind::Line { start, end }),
            Tool::Arrow if start != end => Some(Kind::Arrow { start, end }),
            Tool::Freehand => Some(Kind::Freehand {
                points: points.clone(),
            }),
            Tool::Highlighter => Some(Kind::Highlighter {
                points: points.clone(),
            }),
            Tool::TextBox if side > 0.0 => Some(Kind::TextBox {
                rect,
                text: String::new(),
                font_size: p.font,
            }),
            Tool::Callout => Some(Kind::Callout {
                center: start,
                radius: p.radius,
                number: doc.next_callout_number(),
            }),
            _ => None,
        }
    }

    fn release(
        &mut self,
        doc: &AnnotationDocument,
        point: ImagePoint,
        double: bool,
    ) -> Option<AnnotateCommand> {
        self.motion(point);
        let command = if let Some(kind) = self.shape(doc) {
            self.new_text = matches!(kind, Kind::TextBox { .. });
            Some(AnnotateCommand::add(kind, self.properties.style))
        } else if double
            && matches!(self.drag, Some(Drag::Move { .. }))
            && let Some(item) = self.item(doc)
            && matches!(item.kind, Kind::TextBox { .. })
        {
            self.edit_text(item);
            None
        } else {
            self.moved(doc, point)
        };
        self.drag = None;
        command
    }

    fn events(
        &mut self,
        input: &egui::InputState,
        canvas: Rect,
        transform: ViewportTransform,
        size: ImageSize,
        doc: &AnnotationDocument,
    ) -> Option<AnnotateCommand> {
        let image = |pos: Pos2| {
            let local = pos - canvas.min;
            transform.screen_to_image(ScreenPoint {
                x: local.x.into(),
                y: local.y.into(),
            })
        };
        let mut last = None;
        for event in &input.events {
            match *event {
                Event::PointerButton {
                    button: PointerButton::Primary,
                    pos,
                    pressed,
                    ..
                } => {
                    let Some(point) = image(pos) else { continue };
                    if pressed {
                        if canvas.contains(pos) {
                            self.begin(doc, point, size, transform.scale());
                            last = None;
                        }
                    } else if self.drag.is_some() {
                        return self.release(
                            doc,
                            point,
                            input.pointer.button_double_clicked(PointerButton::Primary),
                        );
                    }
                }
                Event::PointerMoved(pos) if self.drag.is_some() => {
                    if let Some(point) = image(pos) {
                        self.motion(point);
                        last = Some(point);
                    }
                }
                Event::WindowFocused(false) | Event::PointerGone => self.cancel_drag(),
                _ => {}
            }
        }
        self.moved(doc, last?)
    }

    pub fn paint(
        &mut self,
        ui: &mut egui::Ui,
        canvas: Rect,
        transform: ViewportTransform,
        size: ImageSize,
        doc: &AnnotationDocument,
    ) -> Option<AnnotateCommand> {
        if self.editing() {
            return self.editor(ui, canvas, transform, doc);
        }
        if ui.ctx().current_pass_index() == 0 {
            let command = ui.input(|input| self.events(input, canvas, transform, size, doc));
            if command.is_some() || self.editing() {
                ui.ctx().request_repaint();
                return command;
            }
        }
        if let Some(kind) = self.shape(doc) {
            let bounds = transform.image_bounds_in_screen(size)?;
            let absolute = |p: ScreenPoint| canvas.min + egui::vec2(p.x as f32, p.y as f32);
            let area = Rect::from_min_max(absolute(bounds.min), absolute(bounds.max));
            let painter = ui.painter_at(area.intersect(canvas));
            if let Kind::TextBox { rect, .. } = kind {
                let r = transform.image_rect_to_screen(rect)?;
                painter.rect_stroke(
                    Rect::from_min_max(absolute(r.min), absolute(r.max)),
                    0,
                    (1.0, egui::Color32::LIGHT_BLUE),
                    egui::StrokeKind::Inside,
                );
            } else {
                paint_annotation(&painter, canvas, transform, &kind, self.properties.style);
            }
        }
        None
    }

    pub(super) fn editor(
        &mut self,
        ui: &mut egui::Ui,
        canvas: Rect,
        transform: ViewportTransform,
        doc: &AnnotationDocument,
    ) -> Option<AnnotateCommand> {
        let item = self.item(doc)?;
        let Kind::TextBox {
            rect, font_size, ..
        } = item.kind
        else {
            return None;
        };
        let r = transform.image_rect_to_screen(rect)?;
        let top_left = canvas.min + egui::vec2(r.min.x as f32, r.min.y as f32);
        let size = egui::vec2((r.max.x - r.min.x) as f32, (r.max.y - r.min.y) as f32)
            .max(egui::vec2(100.0, 32.0))
            .min(canvas.size());
        let origin = top_left.max(canvas.min).min(canvas.max - size);
        let rect = Rect::from_min_size(origin, size);
        let edit = self.inline.as_mut()?;
        let pass = ui.ctx().cumulative_pass_nr();
        if edit.pass.replace(pass) == Some(pass) {
            return None;
        }
        let id = edit.id;
        if edit.context.is_none() {
            edit.context = Some(ui.ctx().clone());
            ui.memory_mut(|m| m.request_focus(id));
        }
        let enter = ui.ctx().current_pass_index() == 0
            && ui.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        child.set_clip_rect(rect);
        // egui 默认在点击外部时先释放焦点，导致同帧先到的文本和粘贴无法进入编辑器。
        let previous = ui.ctx().options_mut(|options| {
            std::mem::replace(
                &mut options.input_options.surrender_focus_on,
                egui::SurrenderFocusOn::Never,
            )
        });
        let response = child.place(
            rect,
            egui::TextEdit::multiline(&mut edit.text)
                .id(id)
                .font(egui::FontId::proportional(
                    (font_size * transform.scale()).clamp(10.0, 64.0) as f32,
                ))
                .desired_width(rect.width())
                .desired_rows(1),
        );
        ui.ctx()
            .options_mut(|options| options.input_options.surrender_focus_on = previous);
        if super::editor::reset_pressed(ui.ctx()) && !enter && ui.input(|input| input.focused) {
            response.request_focus();
            return None;
        }
        if enter
            || response.lost_focus()
            || response.clicked_elsewhere()
            || !ui.input(|input| input.focused)
        {
            return self.commit_text(doc);
        }
        None
    }
}
