use super::{InputKey, Key, PathBuf, ViewportCommand, Viewrs, egui, text};

pub(super) enum PendingAction {
    Open(Vec<PathBuf>),
    Navigate(InputKey),
    Select(usize),
    Close,
}

impl Viewrs {
    pub(super) fn request(&mut self, ctx: &egui::Context, action: PendingAction) {
        if self.pending.is_some() {
            return;
        }
        if let PendingAction::Navigate(key) = action
            && self.viewer.navigation_target(key).is_none()
        {
            return;
        }
        if let PendingAction::Select(index) = action
            && !self.viewer.selectable(index)
        {
            return;
        }
        if self.color.open {
            self.leave_color(ctx, super::color::AfterColor::Guard(action));
            return;
        }
        self.cancel_snapshot();
        self.commit_text(ctx);
        self.annotation.cancel_drag();
        if let Some(session) = self.session() {
            session.worker.cancel();
        }
        self.pending = Some(action);
        self.resume_pending(ctx);
    }

    pub(super) fn resume_pending(&mut self, ctx: &egui::Context) {
        if self.busy() || self.dirty() || self.export.is_some() {
            return;
        }
        match self.pending.take() {
            Some(PendingAction::Open(paths)) => self.viewer.open(paths),
            Some(PendingAction::Navigate(key)) => self.viewer.navigate(key),
            Some(PendingAction::Select(index)) => self.viewer.select(index),
            Some(PendingAction::Close) if self.instance.begin_close() => {
                ctx.send_viewport_cmd(ViewportCommand::Close)
            }
            Some(PendingAction::Close) => ctx.request_repaint(),
            None => {}
        }
    }

    pub(super) fn discard_pending(&mut self, ctx: &egui::Context) {
        if let Some(image) = &mut self.viewer.current_image {
            image.session.discard();
            self.canvas.view = None;
            self.pixel = Default::default();
            self.reset_annotation();
        }
        self.resume_pending(ctx);
    }

    pub(super) fn unsaved_dialog(&mut self, ctx: &egui::Context) {
        if self.pending.is_none() || self.busy() {
            return;
        }
        let language = self.language();
        let label = |key| text(language, key);
        let response = egui::Modal::new(egui::Id::unique("unsaved")).show(ctx, |ui| {
            ui.heading(label(Key::Unsaved));
            if let Some(error) = self.viewer.error {
                ui.label(label(error));
            }
            ui.horizontal_wrapped(|ui| {
                if ui.button(label(Key::Save)).clicked() {
                    self.open_export(ctx);
                }
                if ui.button(label(Key::Discard)).clicked() {
                    self.discard_pending(ctx);
                }
                if ui.button(label(Key::Cancel)).clicked() {
                    self.pending = None;
                }
            });
        });
        if response.should_close() {
            self.pending = None;
        }
        if self.pending.is_none() {
            ctx.request_repaint();
        }
    }
}
