mod canvas;
mod scan;
mod viewer;

use std::path::PathBuf;

use eframe::egui::{self, Color32, Key as InputKey, ViewportCommand, WindowLevel};
use viewrs_core::{AppConfig, Language};

use crate::i18n::{Key, text};
use canvas::{Action, Background, Canvas};
use viewer::Viewer;

pub struct Viewrs {
    config: AppConfig,
    has_chinese: bool,
    first_frame: Option<u64>,
    paths: Vec<PathBuf>,
    viewer: Viewer,
    canvas: Canvas,
    fullscreen: bool,
    on_top: bool,
    last_title: String,
}

impl Viewrs {
    pub fn new(
        config: AppConfig,
        has_chinese: bool,
        paths: Vec<PathBuf>,
        ctx: egui::Context,
        max_dimension: u32,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        Ok(Self {
            last_title: text(config.language, Key::Title).into(),
            config,
            has_chinese,
            paths,
            first_frame: None,
            viewer: Viewer::new(ctx, max_dimension)?,
            canvas: Canvas::default(),
            fullscreen: false,
            on_top: false,
        })
    }

    fn switch_language(&mut self) {
        self.config.language = match self.config.language {
            Language::ZhCn => Language::EnUs,
            Language::EnUs => Language::ZhCn,
        };
    }

    fn sync_title(&mut self, ctx: &egui::Context) {
        let title = self.viewer.title(text(self.config.language, Key::Title));
        if title != self.last_title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }
    }

    fn toggle_fullscreen(&mut self, ctx: &egui::Context) {
        self.fullscreen = !self.fullscreen;
        ctx.send_viewport_cmd(ViewportCommand::Fullscreen(self.fullscreen));
    }

    fn toggle_top(&mut self, ctx: &egui::Context) {
        self.on_top = !self.on_top;
        let level = if self.on_top {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        };
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(level));
    }

    fn key(
        &mut self,
        ctx: &egui::Context,
        key: InputKey,
        repeat: bool,
        modifiers: egui::Modifiers,
        action: &mut Option<Action>,
    ) {
        use InputKey::*;
        if modifiers.alt
            || ((modifiers.ctrl || modifiers.command)
                && !matches!(key, Plus | Equals | Minus | Num0 | Num1))
        {
            return;
        }
        match key {
            ArrowRight | PageDown | ArrowLeft | PageUp | Home | End => self.viewer.navigate(key),
            Plus | Equals => *action = Some(Action::Zoom(1.2)),
            Minus => *action = Some(Action::Zoom(1.0 / 1.2)),
            Num0 => *action = Some(Action::Fit),
            Num1 => *action = Some(Action::Actual),
            B if !repeat => self.canvas.background.cycle(),
            T if !repeat => self.toggle_top(ctx),
            F11 if !repeat => self.toggle_fullscreen(ctx),
            Escape if self.fullscreen => self.toggle_fullscreen(ctx),
            Escape if self.viewer.current_image.is_some() && self.viewer.error.is_some() => {
                self.viewer.error = None;
            }
            _ => {}
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, action: &mut Option<Action>) {
        let language = self.config.language;
        let label = |key| text(language, key);
        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.spacing_mut().interact_size.y = 28.0;
            ui.spacing_mut().button_padding.x = 8.0;
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.horizontal_wrapped(|ui| {
                let loaded = self.viewer.current_image.is_some();
                for (key, request) in [
                    (Key::ZoomOut, Action::Zoom(1.0 / 1.2)),
                    (Key::ZoomIn, Action::Zoom(1.2)),
                    (Key::Fit, Action::Fit),
                    (Key::Actual, Action::Actual),
                ] {
                    if ui
                        .add_enabled(loaded, egui::Button::new(label(key)))
                        .clicked()
                    {
                        *action = Some(request);
                    }
                }
                if let Some(percent) = self.canvas.percent() {
                    ui.monospace(format!("{percent:.1}%"));
                }
                ui.separator();
                if ui
                    .button(label(self.canvas.background.label()))
                    .on_hover_text(label(Key::Background))
                    .clicked()
                {
                    self.canvas.background.cycle();
                }
                if ui.button(label(Key::Fullscreen)).clicked() {
                    self.toggle_fullscreen(ui.ctx());
                }
                if ui
                    .add(egui::Button::new(label(Key::OnTop)).selected(self.on_top))
                    .clicked()
                {
                    self.toggle_top(ui.ctx());
                }
                let switch = if self.has_chinese {
                    Key::SwitchLanguage
                } else {
                    Key::DisabledSwitch
                };
                if ui
                    .add_enabled(self.has_chinese, egui::Button::new(label(switch)))
                    .clicked()
                {
                    self.switch_language();
                }
            });
        });
    }

    fn status(&self, ui: &egui::Ui, canvas: egui::Rect) {
        let label = |key| text(self.config.language, key);
        let painter = ui.painter_at(canvas);
        let foreground = if self.canvas.background == Background::White {
            Color32::BLACK
        } else {
            Color32::WHITE
        };
        let message = if self.viewer.loading() {
            Some(Key::Loading)
        } else {
            self.viewer.error
        };
        if self.viewer.current_image.is_none() {
            let center = canvas.center();
            painter.text(
                center - egui::vec2(0.0, 18.0),
                egui::Align2::CENTER_CENTER,
                label(Key::Title),
                egui::FontId::proportional(24.0),
                foreground,
            );
            let galley = painter.layout(
                label(message.unwrap_or(Key::Empty)).into(),
                egui::FontId::proportional(15.0),
                foreground,
                (canvas.width() - 24.0).max(1.0),
            );
            let rect = egui::Rect::from_center_size(center + egui::vec2(0.0, 18.0), galley.size());
            painter.galley(rect.min, galley, foreground);
            if !self.has_chinese {
                painter.text(
                    rect.center_bottom() + egui::vec2(0.0, 8.0),
                    egui::Align2::CENTER_TOP,
                    label(Key::FontUnavailable),
                    egui::FontId::proportional(13.0),
                    foreground,
                );
            }
        } else if let Some(message) = message {
            let galley = painter.layout(
                label(message).into(),
                egui::FontId::proportional(14.0),
                Color32::WHITE,
                (canvas.width() - 48.0).max(1.0),
            );
            let rect = egui::Align2::CENTER_BOTTOM.anchor_size(
                canvas.center_bottom() - egui::vec2(0.0, 20.0),
                galley.size(),
            );
            painter.rect_filled(rect.expand(8.0), 6, Color32::from_black_alpha(215));
            painter.galley(rect.min, galley, Color32::WHITE);
        }
    }

    fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let frame = ctx.cumulative_frame_nr();
        let first = *self.first_frame.get_or_insert(frame) == frame;
        if ctx.current_pass_index() == 0 {
            if let Some(fullscreen) = ctx.input(|input| input.viewport().fullscreen) {
                self.fullscreen = fullscreen;
            }
            ctx.input(|input| {
                if !input.raw.dropped_files.is_empty() {
                    self.paths = input
                        .raw
                        .dropped_files
                        .iter()
                        .map(|file| file.path().to_owned())
                        .collect();
                }
            });
        }
        if !first && !self.paths.is_empty() {
            self.viewer.open(std::mem::take(&mut self.paths));
        }
        let mut action = None;
        if ctx.current_pass_index() == 0 {
            let keys = ctx.input(|input| {
                input
                    .events
                    .iter()
                    .filter_map(|event| match event {
                        egui::Event::Key {
                            key,
                            pressed: true,
                            repeat,
                            modifiers,
                            ..
                        } => Some((*key, *repeat, *modifiers)),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            });
            for (key, repeat, modifiers) in keys {
                self.key(&ctx, key, repeat, modifiers, &mut action);
            }
        }
        if self.viewer.poll(&ctx) {
            self.canvas.view = None;
        }
        if !self.fullscreen {
            self.toolbar(ui, &mut action);
        }
        self.sync_title(&ctx);
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                let percent = self.canvas.percent();
                let canvas = self
                    .canvas
                    .paint(ui, self.viewer.current_image.as_ref(), action);
                if percent != self.canvas.percent() {
                    ctx.request_repaint();
                }
                self.status(ui, canvas);
            });
        if ctx.input(|input| !input.raw.hovered_files.is_empty()) {
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("drop"),
            ));
            let rect = ctx.content_rect();
            painter.rect_filled(rect, 0, Color32::from_black_alpha(180));
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                text(self.config.language, Key::Drop),
                egui::FontId::proportional(18.0),
                Color32::WHITE,
            );
        }
        if first {
            ctx.request_repaint();
        }
    }
}

impl eframe::App for Viewrs {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }

    fn on_exit(&mut self) {
        self.canvas = Canvas::default();
        self.viewer.shutdown();
    }
}

#[cfg(test)]
mod tests;
