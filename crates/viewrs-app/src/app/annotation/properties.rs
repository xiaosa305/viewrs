use crate::ui::{
    icons::Icon,
    theme::GlassTheme,
    widgets::{delayed_tooltip, icon_button},
};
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

impl Properties {
    fn for_tool(tool: Tool) -> Self {
        let mut defaults = Self::default();
        if tool == Tool::Highlighter {
            defaults.style.stroke = YELLOW;
            defaults.style.stroke_width = 16.;
        }
        defaults
    }
}

impl Tool {
    fn button(self) -> (Icon, Key) {
        match self {
            Self::Select => (Icon::Select, Key::Select),
            Self::Rectangle => (Icon::Rectangle, Key::Rectangle),
            Self::RoundedRect => (Icon::RoundedRect, Key::RoundedRect),
            Self::Ellipse => (Icon::Ellipse, Key::Ellipse),
            Self::Line => (Icon::Line, Key::Line),
            Self::Arrow => (Icon::Arrow, Key::Arrow),
            Self::Freehand => (Icon::Freehand, Key::Freehand),
            Self::Highlighter => (Icon::Highlighter, Key::Highlighter),
            Self::TextBox => (Icon::TextBox, Key::TextBox),
            Self::Callout => (Icon::Callout, Key::Callout),
        }
    }
}

impl AnnotationTools {
    pub fn card_open(&self) -> bool {
        self.card && !self.editing() && (self.tool != Tool::Select || self.selected.is_some())
    }

    pub fn close_card(&mut self) {
        self.card = false;
        self.property_group = None;
    }

    pub fn card_title(&self) -> Key {
        if self.tool == Tool::Select {
            Key::AnnotationTools
        } else {
            self.tool.button().1
        }
    }

    pub fn can_reset(&self) -> bool {
        !self.editing()
            && (self.drag.is_some()
                || self.selected.is_some()
                || (self.tool != Tool::Select
                    && self.properties != Properties::for_tool(self.tool)))
    }

    pub fn reset(&mut self) {
        if self.editing() {
            return;
        }
        self.cancel_drag();
        self.selected = None;
        self.property_group = None;
        self.properties = Properties::for_tool(self.tool);
    }

    pub fn rail(&mut self, ui: &mut egui::Ui, lang: Language) {
        let theme = GlassTheme::from_ui(ui);
        for tool in [
            Tool::Select,
            Tool::Rectangle,
            Tool::RoundedRect,
            Tool::Ellipse,
            Tool::Line,
            Tool::Arrow,
            Tool::Freehand,
            Tool::Highlighter,
            Tool::TextBox,
            Tool::Callout,
        ] {
            let (icon, key) = tool.button();
            let active = self.tool == tool;
            if icon_button(ui, &theme, icon, active, text(lang, key), None).clicked()
                && !self.editing()
            {
                if active {
                    self.card = !self.card;
                } else {
                    self.tool = tool;
                    self.reset();
                    self.card = true;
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
        let theme = GlassTheme::from_ui(ui);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.;
            for (icon, key, to) in [
                (Icon::LayerUp, Key::LayerUp, (index + 1).min(top)),
                (Icon::LayerDown, Key::LayerDown, index.saturating_sub(1)),
                (Icon::LayerTop, Key::LayerTop, top),
                (Icon::LayerBottom, Key::LayerBottom, 0),
            ] {
                if ui
                    .add_enabled_ui(to != index, |ui| {
                        icon_button(ui, &theme, icon, false, text(lang, key), None)
                    })
                    .inner
                    .clicked()
                {
                    return Some(AnnotateCommand::reorder(item.id, to));
                }
            }
            icon_button(
                ui,
                &theme,
                Icon::Delete,
                false,
                text(lang, Key::Delete),
                None,
            )
            .clicked()
            .then(|| AnnotateCommand::remove(item.id))
        })
        .inner
    }
}

impl Properties {
    fn show(&mut self, ui: &mut egui::Ui, lang: Language, tool: Tool, max_corner: f64) {
        let label = |key| text(lang, key);
        let theme = GlassTheme::from_ui(ui);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            let stroke = ui.label(label(Key::Stroke));
            for (color, key) in [
                (RED, Key::Red),
                (YELLOW, Key::Yellow),
                ([36, 122, 245, 255], Key::Blue),
                ([0, 0, 0, 255], Key::Black),
                ([255; 4], Key::White),
            ] {
                let [r, g, b, _] = color;
                let swatch = ui.add(
                    egui::Button::new("")
                        .min_size(egui::Vec2::splat(16.))
                        .fill(Color32::from_rgb(r, g, b)),
                );
                swatch.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::Role::Button,
                        swatch.enabled(),
                        self.style.stroke == color,
                        label(key),
                    )
                });
                delayed_tooltip(&swatch, &theme, label(key), None);
                if swatch.clicked() {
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
        });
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
            ui.horizontal(|ui| {
                let name = ui.label(label(key));
                ui.add(
                    egui::DragValue::new(value)
                        .speed(0.25)
                        .range(0.1_f64.min(max)..=max)
                        .clamp_existing_to_range(false),
                )
                .labelled_by(name.id);
            });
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
        ui.horizontal(|ui| {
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
        });
    }
}
