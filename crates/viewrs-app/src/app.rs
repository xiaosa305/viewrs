mod annotation;
mod annotation_host;
mod canvas;
mod document;
mod export;
mod guard;
mod media;
mod output;
mod pixel;
mod preview;
mod raster;
mod scan;
mod viewer;
mod worker;

use std::path::PathBuf;

use eframe::egui::{self, Color32, Key as InputKey, ViewportCommand, WindowLevel};
use viewrs_core::{AppConfig, Language};

use crate::i18n::{Key, text};
use annotation::AnnotationTools;
use canvas::{Action, Background, Canvas};
use document::EditSession;
use guard::PendingAction;
use pixel::PixelTools;
use viewer::Viewer;
use worker::{EditRequest, Job};

pub struct Viewrs {
    config: AppConfig,
    has_chinese: bool,
    first_frame: Option<u64>,
    paths: Vec<PathBuf>,
    viewer: Viewer,
    canvas: Canvas,
    pixel: PixelTools,
    annotation: AnnotationTools,
    annotating: bool,
    canvas_rect: egui::Rect,
    max_dimension: u32,
    fullscreen: bool,
    on_top: bool,
    last_title: String,
    pending: Option<PendingAction>,
    close_after_text: bool,
    export: Option<export::ExportDialog>,
    comparing: bool,
    snapshot_action: Option<media::SnapshotAction>,
    notice: Option<(Key, f64)>,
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
            pending: None,
            close_after_text: false,
            export: None,
            comparing: false,
            snapshot_action: None,
            notice: None,
            first_frame: None,
            viewer: Viewer::new(ctx, max_dimension)?,
            canvas: Canvas::default(),
            pixel: PixelTools::default(),
            annotation: AnnotationTools::default(),
            annotating: false,
            canvas_rect: egui::Rect::NOTHING,
            max_dimension,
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

    fn session(&self) -> Option<&EditSession> {
        self.viewer
            .current_image
            .as_ref()
            .map(|image| &image.session)
    }

    fn dirty(&self) -> bool {
        self.session().is_some_and(EditSession::is_dirty)
    }

    fn busy(&self) -> bool {
        self.session().is_some_and(|session| session.worker.busy())
    }

    fn editable(&self) -> bool {
        self.pending.is_none()
            && self.snapshot_action.is_none()
            && self.export.is_none()
            && !self.pixel.modal()
            && !self.viewer.loading()
            && !self.busy()
            && self.session().is_some()
    }

    fn edit(&mut self, ctx: &egui::Context, request: EditRequest) {
        if !self.editable() {
            return;
        }
        if let EditRequest::Resize(size, _) = &request
            && (size.width == 0
                || size.height == 0
                || size.width.max(size.height) > self.max_dimension)
        {
            self.viewer.error = Some(Key::InvalidSize);
            return;
        }
        if self.needs_snapshot(ctx) {
            self.defer_snapshot(ctx, media::SnapshotAction::Edit(request));
            return;
        }
        self.freeze_media();
        let geometry = !matches!(&request, EditRequest::Mosaic(..) | EditRequest::Blur(..));
        if let Some(image) = &mut self.viewer.current_image {
            self.viewer.error = image.session.start(ctx, Job::Edit(request)).err();
            if geometry && self.viewer.error.is_none() {
                self.pixel = PixelTools::default();
            }
        }
    }

    fn history(&mut self, ctx: &egui::Context, redo: bool) {
        self.commit_text(ctx);
        self.annotation.cancel_drag();
        if self.editable()
            && let Some(image) = &mut self.viewer.current_image
        {
            let result = if redo {
                image.session.redo(ctx)
            } else {
                image.session.undo(ctx)
            };
            self.viewer.error = result.err();
        }
    }

    fn sync_title(&mut self, ctx: &egui::Context) {
        let mut title = self.viewer.title(text(self.config.language, Key::Title));
        if self.dirty() {
            title.insert(0, '*');
        }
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
        if !modifiers.alt && !repeat && (modifiers.ctrl || modifiers.command) {
            match key {
                S if !modifiers.shift => self.open_export(ctx),
                C if !modifiers.shift => self.copy_image(ctx),
                Z => self.history(ctx, modifiers.shift),
                Y if !modifiers.shift => self.history(ctx, true),
                _ => {}
            }
        }
        if modifiers.alt
            || ((modifiers.ctrl || modifiers.command)
                && !matches!(key, Plus | Equals | Minus | Num0 | Num1))
        {
            return;
        }
        match key {
            Delete | Backspace | Escape
                if self.annotating
                    && !repeat
                    && self.editable()
                    && (key != Escape || !self.fullscreen) =>
            {
                if let Some(doc) = self
                    .viewer
                    .current_image
                    .as_ref()
                    .and_then(|image| image.session.annotations())
                    && let Some(command) = self.annotation.key(key, doc)
                {
                    self.annotate(ctx, command);
                }
            }
            Escape if self.snapshot_action.is_some() => self.cancel_snapshot(),
            Escape if self.busy() => {
                if let Some(session) = self.session() {
                    session.worker.cancel();
                }
            }
            Enter | Escape if self.pixel.active() && self.editable() && !repeat => {
                if let Some(size) = self.session().map(|session| session.size)
                    && let Some(request) = self.pixel.key(key, size)
                {
                    self.edit(ctx, request);
                }
            }
            ArrowRight | PageDown | ArrowLeft | PageUp | Home | End => {
                self.request(ctx, PendingAction::Navigate(key))
            }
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
            ui.spacing_mut().interact_size.y = 24.0;
            ui.spacing_mut().button_padding.x = 5.0;
            ui.spacing_mut().item_spacing.x = 4.0;
            let loaded = self.viewer.current_image.is_some();
            if loaded {
                Self::tool_row(ui, "document", |ui| {
                    self.output_buttons(ui);
                    ui.add_enabled_ui(self.editable(), |ui| {
                        for (mode, key) in [(false, Key::EditTools), (true, Key::AnnotationTools)] {
                            if ui
                                .selectable_label(self.annotating == mode, label(key))
                                .clicked()
                                && self.annotating != mode
                            {
                                self.set_annotating(ui.ctx(), mode);
                            }
                        }
                    });
                    ui.separator();
                    for (key, redo, enabled) in [
                        (
                            Key::Undo,
                            false,
                            self.session().is_some_and(EditSession::can_undo),
                        ),
                        (
                            Key::Redo,
                            true,
                            self.session().is_some_and(EditSession::can_redo),
                        ),
                    ] {
                        if ui
                            .add_enabled(self.editable() && enabled, egui::Button::new(label(key)))
                            .clicked()
                        {
                            self.history(ui.ctx(), redo);
                        }
                    }
                    if self.snapshot_action.is_some() && ui.button(label(Key::Cancel)).clicked() {
                        self.cancel_snapshot();
                    }
                    if let Some(session) = self.session()
                        && session.worker.busy()
                        && ui.button(label(Key::Cancel)).clicked()
                    {
                        session.worker.cancel();
                    }
                });
            }
            Self::tool_row(ui, "viewer", |ui| {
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
            self.playback_bar(ui);
            if let Some(size) = self.session().map(|session| session.size) {
                let ready = self.editable();
                ui.add_enabled_ui(ready, |ui| {
                    if self.annotating {
                        self.annotation_bar(ui);
                        return;
                    }
                    let request =
                        Self::tool_row(ui, "pixel", |ui| self.pixel.toolbar(ui, language, size));
                    if let Some(request) = request {
                        self.edit(ui.ctx(), request);
                    } else if (self.pixel.active() || self.pixel.modal())
                        && self.needs_snapshot(ui.ctx())
                    {
                        let tools = std::mem::take(&mut self.pixel);
                        self.defer_snapshot(ui.ctx(), media::SnapshotAction::Tools(tools));
                    } else if self.pixel.active()
                        && let Some(request) = Self::tool_row(ui, "pixel-parameters", |ui| {
                            self.pixel.parameters(ui, language, size)
                        })
                    {
                        self.edit(ui.ctx(), request);
                    }
                });
            }
        });
    }

    fn tool_row<R>(
        ui: &mut egui::Ui,
        id: &'static str,
        contents: impl FnOnce(&mut egui::Ui) -> R,
    ) -> R {
        egui::ScrollArea::horizontal()
            .id_salt(id)
            .show(ui, |ui| ui.horizontal(contents).inner)
            .inner
    }

    fn status(&self, ui: &egui::Ui, canvas: egui::Rect) {
        let label = |key| text(self.config.language, key);
        let painter = ui.painter_at(canvas);
        let foreground = if self.canvas.background == Background::White {
            Color32::BLACK
        } else {
            Color32::WHITE
        };
        let message = if self.comparing {
            Some(Key::Comparing)
        } else if self.busy() || self.snapshot_action.is_some() {
            Some(Key::Busy)
        } else if self.viewer.loading() {
            Some(Key::Loading)
        } else {
            self.viewer
                .error
                .or_else(|| self.notice.map(|(key, _)| key))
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
        let was_editing = self.annotation.editing();
        let was_exporting = self.export.is_some();
        if ctx.current_pass_index() == 0 {
            if self
                .notice
                .is_some_and(|(_, expires)| ctx.input(|input| input.time >= expires))
            {
                self.notice = None;
            }
            self.poll_job(&ctx);
            if was_editing && (self.close_after_text || !self.paths.is_empty() || ctx.input(|input| {
                !input.raw.dropped_files.is_empty() || input.events.iter().any(|event|matches!(
                    event,egui::Event::PointerButton{pressed:true,button:egui::PointerButton::Primary,pos,..} if pos.y < self.canvas_rect.top()
                ))
            })) {
                self.finish_inline_input(&ctx);
            }
            if std::mem::take(&mut self.close_after_text) {
                self.request(&ctx, PendingAction::Close);
            }
            if let Some(fullscreen) = ctx.input(|input| input.viewport().fullscreen) {
                self.fullscreen = fullscreen;
            }
            ctx.input(|input| {
                if self.pending.is_none()
                    && !was_exporting
                    && self.export.is_none()
                    && !self.pixel.modal()
                    && !input.raw.dropped_files.is_empty()
                {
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
            let paths = std::mem::take(&mut self.paths);
            self.request(&ctx, PendingAction::Open(paths));
        }
        let mut action = None;
        let popup = egui::Popup::is_any_open(&ctx);
        let shortcuts = !ctx.egui_wants_keyboard_input()
            && !was_editing
            && !was_exporting
            && !self.pixel.modal()
            && !popup
            && self.export.is_none()
            && self.pending.is_none();
        self.comparing = shortcuts
            && self.editable()
            && ctx.input(|input| {
                input.focused && input.modifiers.is_none() && input.key_down(InputKey::Backslash)
            });
        if ctx.current_pass_index() == 0 && shortcuts && !self.comparing {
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
                        egui::Event::Copy => Some((InputKey::C, false, egui::Modifiers::COMMAND)),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            });
            for (key, repeat, modifiers) in keys {
                if self.pending.is_some() || self.export.is_some() {
                    break;
                }
                self.key(&ctx, key, repeat, modifiers, &mut action);
            }
        }
        if self.viewer.poll(&ctx) {
            self.reset_annotation();
            self.pixel = PixelTools::default();
            self.canvas.view = None;
        }
        if self.pending.is_some() || was_exporting || self.export.is_some() || self.pixel.modal() {
            ui.disable();
        }
        if !self.fullscreen {
            self.toolbar(ui, &mut action);
        }
        self.update_media(&ctx);
        self.sync_title(&ctx);
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                if popup
                    || egui::Popup::is_any_open(&ctx)
                    || self.pixel.modal()
                    || self.snapshot_action.is_some()
                    || self.export.is_some()
                {
                    ui.disable();
                }
                let percent = self.canvas.percent();
                let canvas = self.canvas.paint(
                    ui,
                    self.viewer
                        .current_image
                        .as_ref()
                        .map(|image| &image.session),
                    action,
                    !self.pixel.active() && !self.annotating,
                    self.comparing,
                );
                self.canvas_rect = canvas;
                if self.comparing {
                    self.annotation.cancel_drag();
                } else {
                    self.annotation_canvas(ui, canvas);
                }
                if !self.comparing
                    && self.pixel.active()
                    && self.editable()
                    && ui.is_enabled()
                    && let Some(view) = &self.canvas.view
                    && let Some(size) = self.session().map(|s| s.size)
                    && canvas.is_positive()
                {
                    if let Some(request) = self.pixel.paint(ui, canvas, view.transform, size) {
                        self.edit(&ctx, request);
                    }
                } else {
                    self.pixel.cancel_drag();
                }
                if percent != self.canvas.percent() {
                    ctx.request_repaint();
                }
                self.status(ui, canvas);
            });
        self.refresh_svg(&ctx);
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
        if self.pending.is_none()
            && self.pixel.modal()
            && let Some(size) = self.session().map(|session| session.size)
            && let Some(request) =
                self.pixel
                    .dialog(&ctx, self.config.language, size, self.max_dimension)
        {
            self.edit(&ctx, request);
        }
        if self.export.is_some() {
            self.export_dialog(&ctx);
        } else {
            self.unsaved_dialog(&ctx);
        }
        if first {
            ctx.request_repaint();
        }
    }
}

impl eframe::App for Viewrs {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // 最小化或被遮挡时 eframe 只运行 logic，关闭事件也必须在这里拦截。
        if !ctx.input(|input| input.viewport().close_requested()) {
            return;
        }
        if self.annotation.editing() || self.dirty() || self.busy() || self.pending.is_some() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if ctx.input(|input| input.viewport().minimized == Some(true)) {
                ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            }
            if self.pixel.modal() {
                self.pixel = PixelTools::default();
            }
            if self.export.take().is_some() {
                self.pending = None;
            }
            if self.annotation.editing() {
                // logic 阶段没有本帧文本事件，等待 UI 消费后再判断是否需要保存。
                self.close_after_text = true;
            } else {
                self.request(ctx, PendingAction::Close);
            }
            ctx.request_repaint();
        }
    }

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
