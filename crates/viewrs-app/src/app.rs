mod annotation;
mod annotation_host;
mod batch;
mod budget;
mod canvas;
mod color;
mod compare;
mod document;
mod export;
mod file_host;
mod file_ops;
mod filmstrip;
mod gallery;
mod gallery_host;
mod guard;
mod inspector;
mod media;
#[cfg(test)]
mod optional_tests;
mod output;
pub(crate) mod persistence;
mod pixel;
mod preview;
mod raster;
mod scan;
mod settings;
mod slideshow;
mod stars;
mod updates;
mod viewer;
mod worker;
mod workspace;

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use eframe::egui::{self, Color32, Key as InputKey, ViewportCommand, WindowLevel};
use viewrs_core::{AppConfig, Language};

use crate::i18n::{Key, text};
use crate::ui::{chrome, theme::GlassTheme};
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
    persistence: Option<persistence::Persistence>,
    filmstrip: filmstrip::Filmstrip,
    stars: stars::Stars,
    batch: Option<batch::Dialog>,
    files: file_ops::Worker,
    file_dialog: Option<file_host::Dialog>,
    after_trash: Option<file_host::AfterTrash>,
    gallery: gallery::Gallery,
    settings: settings::Settings,
    instance: crate::platform::Instance,
    launcher: settings::Launcher,
    updates: updates::Updates,
    first_frame: Option<u64>,
    paths: Vec<PathBuf>,
    workspace: workspace::Workspace,
    compare: Option<compare::Compare>,
    compare_worker: Option<compare::Worker>,
    slideshow: slideshow::Slideshow,
    viewer: Viewer,
    canvas: Canvas,
    pixel: PixelTools,
    color: color::ColorTool,
    inspector: inspector::Inspector,
    annotation: AnnotationTools,
    annotating: bool,
    canvas_rect: egui::Rect,
    max_dimension: u32,
    fullscreen: bool,
    on_top: bool,
    last_title: String,
    held_navigation: Option<(InputKey, Duration)>,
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
        let mut app = Self {
            held_navigation: None,
            last_title: text(
                if has_chinese {
                    config.language
                } else {
                    Language::EnUs
                },
                Key::Title,
            )
            .into(),
            persistence: None,
            filmstrip: filmstrip::Filmstrip::new(ctx.clone())?,
            stars: Default::default(),
            batch: None,
            files: Default::default(),
            file_dialog: None,
            after_trash: None,
            gallery: Default::default(),
            settings: settings::Settings::default(),
            instance: Default::default(),
            launcher: Default::default(),
            updates: Default::default(),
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
            workspace: Default::default(),
            compare: None,
            compare_worker: None,
            slideshow: Default::default(),
            viewer: Viewer::new(ctx.clone(), max_dimension)?,
            canvas: Canvas::default(),
            pixel: PixelTools::default(),
            color: Default::default(),
            inspector: Default::default(),
            annotation: AnnotationTools::default(),
            annotating: false,
            canvas_rect: egui::Rect::NOTHING,
            max_dimension,
            fullscreen: false,
            on_top: false,
        };
        app.sync_icc(&ctx);
        Ok(app)
    }

    pub(crate) fn attach_instance(
        &mut self,
        ctx: &egui::Context,
        instance: Option<crate::platform::Instance>,
    ) {
        if let Some(instance) = instance {
            instance.attach(ctx.clone());
            self.instance = instance;
        } else {
            self.success(ctx, Key::InstanceFailed);
        }
    }

    fn poll_instance(&mut self, ctx: &egui::Context) {
        if self.pending.is_some()
            || self.busy()
            || self.settings.open
            || self.export.is_some()
            || self.viewer.loading()
            || self.snapshot_action.is_some()
            || self.pixel.modal()
            || self.color.modal()
            || self.close_after_text
            || !self.paths.is_empty()
            || !self.config_ready()
        {
            return;
        }
        if self.annotation.editing() {
            if self.workspace.ipc_wait_for_text
                || (self.workspace.queued.is_empty() && !self.instance.has_paths())
            {
                return;
            }
            if !self.finish_inline_input(ctx) {
                self.workspace.ipc_wait_for_text = true;
                return;
            }
        }
        self.workspace.ipc_wait_for_text = false;
        if self.workspace.queued.is_empty()
            && let Some(paths) = self.instance.next_paths()
        {
            if self.config.external_open_mode == viewrs_core::ExternalOpenMode::ReplaceCurrent {
                self.request(ctx, PendingAction::Open(paths));
                ctx.request_repaint();
                return;
            }
            self.workspace.queued = paths.into();
        }
        if let Some(path) = self.workspace.queued.pop_front() {
            self.request(ctx, PendingAction::NewTab(path));
            ctx.request_repaint();
        }
    }

    fn switch_language(&mut self) {
        if !self.has_chinese || !self.config_ready() {
            return;
        }
        self.config.language = match self.config.language {
            Language::ZhCn => Language::EnUs,
            Language::EnUs => Language::ZhCn,
        };
        self.save_config();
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
        self.batch.is_some()
            || self.file_blocked()
            || self.workspace.restoring()
            || self.workspace.picking()
            || self.stars.writing()
            || self.session().is_some_and(|session| session.worker.busy())
    }

    fn editable(&self) -> bool {
        self.pending.is_none()
            && !self.settings.open
            && !self.color.modal()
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
        self.refresh_edit_budget();
        let geometry = !matches!(&request, EditRequest::Mosaic(..) | EditRequest::Blur(..));
        if let Some(image) = &mut self.viewer.current_image {
            self.viewer.error = image.session.start(ctx, Job::Edit(request)).err();
            if geometry && self.viewer.error.is_none() {
                self.pixel = PixelTools::default();
            }
        }
    }

    fn history(&mut self, ctx: &egui::Context, redo: bool) {
        if self.color.open {
            if !self.busy() {
                self.leave_color(ctx, color::AfterColor::History(redo));
            }
            return;
        }
        if !self.commit_text(ctx) {
            return;
        }
        self.annotation.cancel_drag();
        self.refresh_edit_budget();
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
        let mut title = self.viewer.title(text(self.language(), Key::Title));
        if self.viewer.current_image.is_none()
            && self.viewer.transition.is_some()
            && let Some(tab) = self
                .viewer
                .tabs
                .entries()
                .iter()
                .find(|e| Some(e.id) == self.viewer.tabs.active())
        {
            let name = tab.path.file_name().unwrap_or_default().to_string_lossy();
            if let Some(dir) = self
                .workspace
                .parked
                .get(&tab.id)
                .and_then(|p| p.directory.as_ref())
                && let Some(index) = dir.position_one_based()
            {
                title = format!("{name} ({index}/{}) - {title}", dir.len());
            } else {
                title = format!("{name} - {title}");
            }
        }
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

    fn keyboard_navigation(&mut self, ctx: &egui::Context, key: InputKey, repeat: bool) {
        const STEP: Duration = Duration::from_millis(80);
        let now = viewer::frame_time(ctx);
        let mut next = now + STEP;
        let paging = !matches!(key, InputKey::Home | InputKey::End);
        if repeat {
            let Some((held, deadline)) = self.held_navigation else {
                return;
            };
            if held != key {
                return;
            }
            if paging {
                self.viewer.extend_quiet_window(now);
                if now < deadline {
                    return;
                }
                // Preserve the cadence across frame rounding, without catching up a long OS delay.
                if now < deadline + STEP {
                    next = deadline + STEP;
                }
            }
        }
        self.held_navigation = Some((key, next));
        self.request(ctx, PendingAction::Keyboard(key, paging && repeat));
        if self.pending.is_some() || self.color.modal() {
            self.held_navigation = None;
        }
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
        if key == W && settings::reserved_close(modifiers) {
            if !repeat && let Some(id) = self.viewer.tabs.active() {
                self.request(ctx, PendingAction::CloseTab(id));
            }
            return;
        }
        if key == Tab && (modifiers.ctrl || modifiers.command) && !modifiers.alt {
            if !repeat {
                self.cycle_tab(ctx, modifiers.shift);
            }
            return;
        }
        if self.showing_gallery() {
            if !repeat && modifiers.is_none() {
                match key {
                    Enter => {
                        if let Some(index) = self.gallery.selected {
                            self.open_card(ctx, index);
                        }
                    }
                    Escape => self.leave_gallery(ctx),
                    _ => {}
                }
            }
            return;
        }
        if self.compare.is_some() {
            if !repeat && key == Escape && modifiers.is_none() {
                self.exit_compare(ctx);
            } else if !repeat
                && settings::chord(key, modifiers)
                    .and_then(|chord| self.config.input.action_for(chord))
                    == Some(viewrs_core::BindableAction::Fullscreen)
            {
                self.toggle_fullscreen(ctx);
            }
            return;
        }
        if self.slideshow_key(ctx, key, repeat, modifiers) {
            return;
        }
        if let Some(binding) =
            settings::chord(key, modifiers).and_then(|chord| self.config.input.action_for(chord))
        {
            use viewrs_core::BindableAction::{
                ActualSize, AlwaysOnTop, Copy as CopyImage, CycleBackground, First, Fit,
                Fullscreen, Last, Next, Previous, Redo, SaveAs, Undo, ZoomIn, ZoomOut,
            };
            match binding {
                Previous => self.keyboard_navigation(
                    ctx,
                    if key == PageUp { PageUp } else { ArrowLeft },
                    repeat,
                ),
                Next => self.keyboard_navigation(
                    ctx,
                    if key == PageDown {
                        PageDown
                    } else {
                        ArrowRight
                    },
                    repeat,
                ),
                First => self.keyboard_navigation(ctx, Home, repeat),
                Last => self.keyboard_navigation(ctx, End, repeat),
                ZoomIn => *action = Some(Action::Zoom(1.2)),
                ZoomOut => *action = Some(Action::Zoom(1. / 1.2)),
                Fit => *action = Some(Action::Fit),
                ActualSize => *action = Some(Action::Actual),
                CycleBackground if !repeat => self.canvas.background.cycle(),
                AlwaysOnTop if !repeat => self.toggle_top(ctx),
                Fullscreen if !repeat => self.toggle_fullscreen(ctx),
                SaveAs if !repeat => self.open_export(ctx),
                CopyImage if !repeat => self.copy_image(ctx),
                Undo | Redo if !repeat => self.history(ctx, binding == Redo),
                _ => {}
            }
            return;
        }
        if modifiers.alt || modifiers.ctrl || modifiers.command {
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
            Escape if self.color.open && !self.busy() => self.cancel_color(),
            Escape if self.inspector.picking => self.inspector.picking = false,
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
            Escape if self.fullscreen => self.toggle_fullscreen(ctx),
            Escape if self.viewer.current_image.is_some() && self.viewer.error.is_some() => {
                self.viewer.error = None;
            }
            _ => {}
        }
    }

    fn workspace_tools(&mut self, ui: &mut egui::Ui) {
        if ui
            .add_enabled(
                self.editable() && !self.color.open && !self.comparing,
                egui::Button::new(text(self.language(), Key::CompareView)),
            )
            .clicked()
        {
            self.enter_compare(ui.ctx());
        }
        self.slideshow_controls(ui);
        self.gallery_controls(ui);
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, action: &mut Option<Action>) {
        let language = self.language();
        let label = |key| text(language, key);
        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.spacing_mut().interact_size.y = 24.0;
            ui.spacing_mut().button_padding.x = 5.0;
            ui.spacing_mut().item_spacing.x = 4.0;
            let loaded = self.viewer.current_image.is_some();
            if loaded {
                Self::tool_row(ui, "document", |ui| {
                    self.output_buttons(ui);
                    self.batch_button(ui);
                    ui.add_enabled_ui(self.editable(), |ui| {
                        for (mode, key) in [(false, Key::EditTools), (true, Key::AnnotationTools)] {
                            if ui
                                .selectable_label(
                                    !self.color.open
                                        && !self.inspector.picking
                                        && self.annotating == mode,
                                    label(key),
                                )
                                .clicked()
                                && (self.annotating != mode
                                    || self.color.open
                                    || self.inspector.picking)
                            {
                                self.set_annotating(ui.ctx(), mode);
                            }
                        }
                        if ui
                            .selectable_label(self.color.open, label(Key::ColorTools))
                            .clicked()
                        {
                            self.begin_color(ui.ctx());
                        }
                        if ui
                            .selectable_label(self.inspector.picking, label(Key::Picker))
                            .clicked()
                        {
                            self.toggle_picker(ui.ctx());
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
            let compact = ui.ctx().content_rect().height() < 320.;
            if loaded && !compact {
                Self::tool_row(ui, "workspace-tools", |ui| self.workspace_tools(ui));
                if self.compare.is_some() || self.showing_gallery() {
                    return;
                }
            }
            Self::tool_row(ui, "viewer", |ui| {
                if !self.show_tabs() {
                    self.new_tab_button(ui);
                }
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
                    .add_enabled(
                        self.has_chinese && self.config_ready(),
                        egui::Button::new(label(switch)),
                    )
                    .clicked()
                {
                    self.switch_language();
                }
                if ui
                    .add_enabled(
                        self.config_ready()
                            && self.snapshot_action.is_none()
                            && !self.color.applying,
                        egui::Button::new(label(Key::Settings)),
                    )
                    .clicked()
                {
                    self.settings.open = true;
                }
                if self
                    .viewer
                    .directory()
                    .is_some_and(|d| !d.entries().is_empty())
                {
                    ui.toggle_value(&mut self.filmstrip.expanded, label(Key::Filmstrip));
                }
                if loaded {
                    ui.toggle_value(&mut self.inspector.open, label(Key::Inspector));
                    if compact {
                        self.workspace_tools(ui);
                    }
                }
            });
            self.playback_bar(ui);
            if let Some(size) = self.session().map(|session| session.size) {
                let ready = self.editable() && !self.annotation.editing();
                ui.add_enabled_ui(ready, |ui| {
                    if self.color.open {
                        self.color_bar(ui);
                        return;
                    }
                    if self.inspector.picking {
                        return;
                    }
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
        let screen = ui.ctx().content_rect();
        let controls = chrome::controls_rect(screen);
        let width = if screen.height() < 320. && ui.cursor().top() < controls.bottom() {
            controls.left() - 44. - ui.cursor().left() - crate::ui::theme::ISLAND_GAP
        } else {
            ui.available_width()
        };
        egui::ScrollArea::horizontal()
            .max_width(width)
            .id_salt(id)
            .show(ui, |ui| ui.horizontal(contents).inner)
            .inner
    }

    fn status(&self, ui: &egui::Ui, canvas: egui::Rect) {
        let label = |key| text(self.language(), key);
        let painter = ui.painter_at(canvas);
        let foreground = if self.canvas.background == Background::White {
            Color32::BLACK
        } else {
            Color32::WHITE
        };
        let message = if self.comparing {
            Some(Key::Comparing)
        } else if (self.busy() || self.snapshot_action.is_some())
            && self.viewer.transition.is_none()
        {
            Some(Key::Busy)
        } else if self.viewer.loading()
            && self.viewer.current_image.is_none()
            && self.viewer.transition.is_none()
        {
            Some(Key::Loading)
        } else {
            self.viewer
                .error
                .or_else(|| self.notice.map(|(key, _)| key))
        };
        if let Some(delay) = self.viewer.indicator_delay(Instant::now()) {
            if delay.is_zero() {
                let center = canvas.right_bottom() - egui::vec2(20., 20.);
                let angle = ui.input(|i| i.time * 5.) as f32;
                let arc = (0..=24)
                    .map(|i| center + egui::Vec2::angled(angle + i as f32 * 0.2) * 8.)
                    .collect();
                painter.add(egui::Shape::line(arc, egui::Stroke::new(1.5, foreground)));
                ui.ctx().request_repaint();
            } else {
                ui.ctx().request_repaint_after(delay);
            }
        }
        if self.viewer.current_image.is_none() && self.viewer.transition.is_none() {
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
        if ctx.current_pass_index() == 0
            && let Some(p) = &mut self.persistence
        {
            if p.poll(&mut self.config) {
                self.viewer.error = Some(Key::ConfigFailed);
            }
            self.sync_icc(&ctx);
        }
        self.apply_theme(&ctx);
        ui.set_style(ctx.global_style());
        let frame = ctx.cumulative_frame_nr();
        let first = *self.first_frame.get_or_insert(frame) == frame;
        let screen = ctx.content_rect();
        let controls = chrome::controls_rect(screen);
        let was_editing = self.annotation.editing();
        let was_exporting = self.export.is_some();
        if ctx.current_pass_index() == 0 {
            if self
                .notice
                .is_some_and(|(_, expires)| ctx.input(|input| input.time >= expires))
            {
                self.notice = None;
            }
            self.launcher.poll(&ctx);
            self.updates.poll(&ctx);
            if self.config_ready()
                && self
                    .updates
                    .should_check_on_startup(first, self.config.check_updates_on_startup)
            {
                self.updates.check(&ctx);
            }
            self.poll_files(&ctx);
            self.poll_stars(&ctx);
            self.poll_job(&ctx);
            self.poll_color(&ctx);
            if let Some(result) = self.inspector.poll_copy() {
                match result {
                    Ok(()) => {
                        self.viewer.error = None;
                        self.success(&ctx, Key::Copied);
                    }
                    Err(error) => self.viewer.error = Some(error),
                }
            }
            if was_editing && (self.close_after_text || !self.paths.is_empty() || ctx.input(|input| {
                !input.raw.dropped_files.is_empty() || input.events.iter().any(|event|matches!(
                    event,egui::Event::PointerButton{pressed:true,button:egui::PointerButton::Primary,pos,..} if !self.canvas_rect.contains(*pos) || controls.contains(*pos)
                ))
            })) && !self.finish_inline_input(&ctx) {
                self.close_after_text = false;
            }
            if std::mem::take(&mut self.close_after_text) {
                self.request(&ctx, PendingAction::Close);
            }
            if let Some(fullscreen) = ctx.input(|input| input.viewport().fullscreen) {
                self.fullscreen = fullscreen;
            }
            ctx.input(|input| {
                if self.pending.is_none()
                    && !self.settings.open
                    && !self.color.modal()
                    && !was_exporting
                    && self.export.is_none()
                    && !self.pixel.modal()
                    && self.batch.is_none()
                    && !self.file_blocked()
                    && !self.workspace.picking()
                    && !self.annotation.editing()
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
        if !first && self.config_ready() && !self.paths.is_empty() {
            let paths = std::mem::take(&mut self.paths);
            self.request(&ctx, PendingAction::Open(paths));
        }
        let mut action = None;
        let popup = egui::Popup::is_any_open(&ctx);
        let focused =
            ctx.input(|i| i.focused && !i.events.contains(&egui::Event::WindowFocused(false)));
        if !focused {
            self.held_navigation = None;
        }
        let shortcuts = focused
            && self.batch.is_none()
            && !self.file_blocked()
            && !self.workspace.picking()
            && !self.workspace.restoring()
            && !self.settings.open
            && !self.color.modal()
            && !ctx.egui_wants_keyboard_input()
            && !was_editing
            && !was_exporting
            && !self.pixel.modal()
            && !popup
            && self.export.is_none()
            && self.pending.is_none();
        self.comparing = shortcuts
            && !self.showing_gallery()
            && !self.slideshow_shortcut_down(&ctx)
            && self.editable()
            && ctx
                .input(|input| input.focused && settings::compare_down(&self.config.input, input));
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
                if self.pending.is_some() || self.export.is_some() || self.color.modal() {
                    break;
                }
                self.key(&ctx, key, repeat, modifiers, &mut action);
            }
        }
        if self.compare.is_none() {
            self.poll_workspace(&ctx);
        }
        if !first
            && ctx.current_pass_index() == 0
            && !was_exporting
            && !ctx.input(|i| i.viewport().close_requested())
        {
            self.poll_instance(&ctx);
        }
        if self.batch.is_some()
            || self.file_blocked()
            || self.workspace.picking()
            || self.workspace.restoring()
            || self.settings.open
            || self.color.modal()
            || self.pending.is_some()
            || was_exporting
            || self.export.is_some()
            || self.pixel.modal()
        {
            ui.disable();
        }
        let theme = if ui.visuals().dark_mode {
            GlassTheme::dark()
        } else {
            GlassTheme::light()
        };
        let exit_key = self
            .fullscreen
            .then(|| {
                self.config
                    .input
                    .shortcuts()
                    .iter()
                    .find(|(action, _)| *action == viewrs_core::BindableAction::Fullscreen)
                    .map(|(_, chord)| settings::display_key(self.language(), *chord))
            })
            .flatten();
        let compact = screen.height() < 320. && self.compare.is_none() && !self.showing_gallery();
        let left = if compact {
            controls.left() - 44.
        } else {
            screen.left()
        };
        let drag = chrome::drag_rect(screen, left, controls.left());
        match chrome::show(
            ui,
            &theme,
            self.language(),
            self.fullscreen,
            exit_key.as_deref(),
            drag,
        ) {
            Some(chrome::Action::Close) => {
                if !self.annotation.editing() {
                    self.request(&ctx, PendingAction::Close);
                }
            }
            Some(chrome::Action::ExitFullscreen) => self.toggle_fullscreen(&ctx),
            None => {}
        }
        if !self.fullscreen {
            if !compact {
                egui::Panel::top("chrome-space")
                    .exact_size(controls.bottom() - screen.top())
                    .frame(egui::Frame::NONE)
                    .show(ui, |_| {});
            }
            self.tab_bar(ui);
            if self.compare.is_none() && !self.showing_gallery() {
                self.toolbar(ui, &mut action);
            }
        }
        if self.compare.is_some() {
            self.show_compare(ui);
            return;
        }
        if self.showing_gallery() {
            self.show_gallery(ui);
            self.sync_title(&ctx);
            if self.batch.is_some() {
                self.batch_dialog(&ctx);
            } else if self.file_dialog.is_some() {
                self.show_file_dialog(&ctx);
            } else if self.settings.open {
                self.settings_dialog(&ctx);
            } else if self.export.is_some() {
                self.export_dialog(&ctx);
            } else {
                self.unsaved_dialog(&ctx);
            }
            return;
        }
        let language = self.language();
        if let Some(index) = self.filmstrip.show(
            ui,
            self.viewer.directory(),
            self.viewer.directory_gen,
            self.fullscreen,
            language,
        ) && !self.settings.open
            && self.export.is_none()
            && !self.pixel.modal()
        {
            self.request(&ctx, PendingAction::Select(index));
        }
        self.update_media(&ctx);
        let source = self
            .viewer
            .current_image
            .as_ref()
            .filter(|image| !self.busy() && !self.viewer.loading() && !image.playing())
            .map(|image| image.session.committed());
        let playing = self
            .viewer
            .current_image
            .as_ref()
            .is_some_and(viewer::LoadedImage::playing);
        let metadata = self
            .viewer
            .current_image
            .as_ref()
            .filter(|_| !self.viewer.loading());
        let can_strip = self.editable() && !self.comparing;
        if self
            .inspector
            .show(ui, language, source, playing, metadata, can_strip)
            && can_strip
        {
            self.export_with_policy(&ctx, true);
        }
        self.sync_title(&ctx);
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                if self.batch.is_some()
                    || self.settings.open
                    || self.color.modal()
                    || popup
                    || egui::Popup::is_any_open(&ctx)
                    || self.pixel.modal()
                    || self.snapshot_action.is_some()
                    || self.export.is_some()
                {
                    ui.disable();
                }
                let percent = self.canvas.percent();
                let preview = self.viewer.transition.is_some();
                let (response, navigate) = self.canvas.paint(
                    ui,
                    self.viewer
                        .transition
                        .as_ref()
                        .map(canvas::Frame::Preview)
                        .or_else(|| {
                            self.viewer
                                .current_image
                                .as_ref()
                                .map(|image| canvas::Frame::Document(&image.session))
                        }),
                    action,
                    !self.pixel.active() && !self.annotating && !self.inspector.picking,
                    self.comparing,
                    shortcuts.then_some(self.config.input.wheel),
                );
                if let Some(key) = navigate {
                    self.request(&ctx, PendingAction::Navigate(key));
                }
                let canvas = response.rect;
                self.canvas_rect = canvas;
                if self.inspector.picking
                    && !preview
                    && !self.comparing
                    && self.editable()
                    && ui.is_enabled()
                    && let Some(view) = &self.canvas.view
                    && let Some(image) = &self.viewer.current_image
                {
                    self.inspector.pick(
                        ui,
                        &response,
                        &view.transform,
                        image.session.committed(),
                        image.session.size,
                        language,
                    );
                }
                if self.comparing || preview {
                    self.annotation.cancel_drag();
                } else {
                    self.annotation_canvas(ui, canvas);
                }
                if !self.comparing
                    && !preview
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
        if self.batch.is_none() && ctx.input(|input| !input.raw.hovered_files.is_empty()) {
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("drop"),
            ));
            let rect = ctx.content_rect();
            painter.rect_filled(rect, 0, Color32::from_black_alpha(180));
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                text(self.language(), Key::Drop),
                egui::FontId::proportional(18.0),
                Color32::WHITE,
            );
        }
        self.update_slideshow(&ctx);
        if self.pending.is_none()
            && self.pixel.modal()
            && let Some(size) = self.session().map(|session| session.size)
            && let Some(request) =
                self.pixel
                    .dialog(&ctx, self.language(), size, self.max_dimension)
        {
            self.edit(&ctx, request);
        }
        if self.batch.is_some() {
            self.batch_dialog(&ctx);
        } else if self.file_dialog.is_some() {
            self.show_file_dialog(&ctx);
        } else if self.color.modal() {
            self.color_dialog(&ctx);
        } else if self.settings.open {
            self.settings_dialog(&ctx);
        } else if self.export.is_some() {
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
        if self.instance.take_failure() {
            self.success(ctx, Key::InstanceFailed);
        }
        let focused = self.instance.take_focus();
        if focused {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
            ctx.request_repaint();
        }
        let close = ctx.input(|input| input.viewport().close_requested());
        if self
            .batch
            .as_ref()
            .is_some_and(|dialog| close || dialog.closing)
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if ctx.input(|input| input.viewport().minimized == Some(true)) {
                ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            }
            self.close_batch(ctx);
            return;
        }
        if !close {
            return;
        }
        if self.annotation.editing()
            || self.dirty()
            || self
                .viewer
                .tabs
                .dirty_tabs()
                .any(|tab| self.session().is_none() || Some(tab.id) != self.viewer.tabs.active())
            || self.busy()
            || self.pending.is_some()
            || (self.color.open && self.color.adjustment.changed())
        {
            self.settings = Default::default();
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if ctx.input(|input| input.viewport().minimized == Some(true)) {
                ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            }
            if self.pending.is_some() || self.workspace.picking() || self.file_blocked() {
                ctx.request_repaint();
                return;
            }
            if self.pixel.modal() {
                self.pixel = PixelTools::default();
            }
            self.export = None;
            if self.annotation.editing() {
                // logic 阶段没有本帧文本事件，等待 UI 消费后再判断是否需要保存。
                self.close_after_text = true;
            } else {
                self.request(ctx, PendingAction::Close);
            }
            ctx.request_repaint();
        } else if focused || !self.workspace.queued.is_empty() || !self.instance.begin_close() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            ctx.request_repaint();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }

    fn on_exit(&mut self) {
        self.batch = None;
        self.updates = Default::default();
        self.instance = Default::default();
        self.canvas = Canvas::default();
        self.close_gallery();
        self.stars = Default::default();
        self.compare = None;
        self.compare_worker = None;
        self.workspace = Default::default();
        self.viewer.shutdown();
        self.persistence.take();
    }
}

#[cfg(test)]
mod tests;
