use eframe::egui::{self, Color32};
use viewrs_annotate::AnnotationStyle;
use viewrs_core::Language;

use super::{AnnotateCommand, AnnotationDocument, AnnotationTools, Kind, Tool};
use crate::i18n::{Key, text};

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Properties {
    pub style: AnnotationStyle,
    pub corner: f64,
    pub font: f64,
    pub radius: f64,
}

const RED: [u8; 4] = [230, 49, 52, 255];
const YELLOW: [u8; 4] = [255, 218, 0, 255];

impl Default for Properties {
    fn default() -> Self {
        Self {
            style: AnnotationStyle {
                stroke: RED,
                stroke_width: 3.0,
                ..Default::default()
            },
            corner: 10.0,
            font: 20.0,
            radius: 16.0,
        }
    }
}

impl AnnotationTools {
    pub fn toolbar(&mut self, ui: &mut egui::Ui, lang: Language) {
        for (tool, key) in [
            (Tool::Select, Key::Select),
            (Tool::Rectangle, Key::Rectangle),
            (Tool::RoundedRect, Key::RoundedRect),
            (Tool::Ellipse, Key::Ellipse),
            (Tool::Line, Key::Line),
            (Tool::Arrow, Key::Arrow),
            (Tool::Freehand, Key::Freehand),
            (Tool::Highlighter, Key::Highlighter),
            (Tool::TextBox, Key::TextBox),
            (Tool::Callout, Key::Callout),
        ] {
            if ui
                .selectable_value(&mut self.tool, tool, text(lang, key))
                .changed()
            {
                self.selected = None;
                self.cancel_drag();
                self.properties = Properties::default();
                if tool == Tool::Highlighter {
                    self.properties.style.stroke = YELLOW;
                    self.properties.style.stroke_width = 16.0;
                }
            }
        }
    }

    pub fn parameters(
        &mut self,
        ui: &mut egui::Ui,
        lang: Language,
        doc: &AnnotationDocument,
    ) -> Option<AnnotateCommand> {
        if ui.ctx().current_pass_index() == 0 {
            self.property_group = ui.input(|input| {
                if input.pointer.primary_pressed() {
                    Some(super::next_group())
                } else if input.pointer.primary_down() || input.pointer.primary_released() {
                    self.property_group
                } else {
                    None
                }
            });
        }
        let Some(item) = self.item(doc) else {
            if self.tool != Tool::Select {
                self.properties.show(ui, lang, self.tool, 512.0);
            } else {
                ui.allocate_space(egui::vec2(1.0, ui.spacing().interact_size.y));
            }
            return None;
        };
        let mut props = Properties {
            style: item.style,
            ..Default::default()
        };
        let mut max_corner = 512.0;
        let tool = match &item.kind {
            Kind::Rect(_) => Tool::Rectangle,
            Kind::Ellipse(_) => Tool::Ellipse,
            Kind::Line { .. } => Tool::Line,
            Kind::Arrow { .. } => Tool::Arrow,
            Kind::Freehand { .. } => Tool::Freehand,
            Kind::Highlighter { .. } => Tool::Highlighter,
            Kind::RoundedRect {
                rect,
                corner_radius,
            } => {
                props.corner = *corner_radius;
                max_corner = (rect.max.x - rect.min.x).min(rect.max.y - rect.min.y) / 2.0;
                Tool::RoundedRect
            }
            Kind::TextBox { font_size, .. } => {
                props.font = *font_size;
                Tool::TextBox
            }
            Kind::Callout { radius, .. } => {
                props.radius = *radius;
                Tool::Callout
            }
        };
        let before = props;
        props.show(ui, lang, tool, max_corner);
        if props != before {
            let mut next = item.clone();
            next.style = props.style;
            match &mut next.kind {
                Kind::RoundedRect { corner_radius, .. } => *corner_radius = props.corner,
                Kind::TextBox { font_size, .. } => *font_size = props.font,
                Kind::Callout { radius, .. } => *radius = props.radius,
                _ => {}
            }
            return Some(AnnotateCommand::update(next, self.property_group));
        }
        ui.separator();
        let index = doc.annotations().iter().position(|a| a.id == item.id)?;
        let top = doc.annotations().len() - 1;
        for (key, to) in [
            (Key::LayerUp, (index + 1).min(top)),
            (Key::LayerDown, index.saturating_sub(1)),
            (Key::LayerTop, top),
            (Key::LayerBottom, 0),
        ] {
            if ui
                .add_enabled(to != index, egui::Button::new(text(lang, key)))
                .clicked()
            {
                return Some(AnnotateCommand::reorder(item.id, to));
            }
        }
        ui.button(text(lang, Key::Delete))
            .clicked()
            .then(|| AnnotateCommand::remove(item.id))
    }
}

impl Properties {
    fn show(&mut self, ui: &mut egui::Ui, lang: Language, tool: Tool, max_corner: f64) {
        let label = |key| text(lang, key);
        let stroke = ui.label(label(Key::Stroke));
        for (color, key) in [
            (RED, Key::Red),
            (YELLOW, Key::Yellow),
            ([36, 122, 245, 255], Key::Blue),
            ([0, 0, 0, 255], Key::Black),
            ([255; 4], Key::White),
        ] {
            let [r, g, b, _] = color;
            if ui
                .add(
                    egui::Button::new("")
                        .min_size(egui::Vec2::splat(16.0))
                        .fill(Color32::from_rgb(r, g, b)),
                )
                .on_hover_text(label(key))
                .clicked()
            {
                self.style.stroke = color;
            }
        }
        let mut color = self.style.stroke;
        if ui
            .color_edit_button_srgba_unmultiplied(&mut color)
            .labelled_by(stroke.id)
            .changed()
        {
            self.style.stroke = color;
        }
        if matches!(
            tool,
            Tool::Rectangle | Tool::RoundedRect | Tool::Ellipse | Tool::TextBox | Tool::Callout
        ) {
            let mut enabled = self.style.fill.is_some();
            let toggle = ui.checkbox(&mut enabled, label(Key::Fill));
            if toggle.changed() {
                self.style.fill = enabled.then_some([255, 255, 255, 255]);
            }
            if let Some(fill) = &mut self.style.fill {
                let mut color = *fill;
                if ui
                    .color_edit_button_srgba_unmultiplied(&mut color)
                    .labelled_by(toggle.id)
                    .changed()
                {
                    *fill = color;
                }
            }
        }
        let mut number = |key, value: &mut f64, max: f64| {
            let name = ui.label(label(key));
            ui.add(
                egui::DragValue::new(value)
                    .speed(0.25)
                    .range(0.1_f64.min(max)..=max)
                    .clamp_existing_to_range(false),
            )
            .labelled_by(name.id);
        };
        if tool != Tool::TextBox {
            number(Key::StrokeWidth, &mut self.style.stroke_width, 512.0);
        }
        match tool {
            Tool::TextBox => number(Key::FontSize, &mut self.font, 1024.0),
            Tool::RoundedRect => number(Key::CornerRadius, &mut self.corner, max_corner),
            Tool::Callout => number(Key::CalloutRadius, &mut self.radius, 1024.0),
            _ => {}
        }
        let opacity = ui.label(label(Key::Opacity));
        let mut percent = self.style.opacity * 100.0;
        if ui
            .add(
                egui::DragValue::new(&mut percent)
                    .range(0.0..=100.0)
                    .suffix("%"),
            )
            .labelled_by(opacity.id)
            .changed()
        {
            self.style.opacity = percent / 100.0;
        }
    }
}
