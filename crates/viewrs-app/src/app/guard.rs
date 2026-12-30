use super::{InputKey, Key, PathBuf, ViewportCommand, Viewrs, egui, text, viewer::OpenMode};
use viewrs_core::TabId;

pub(super) enum PendingAction {
    Open(Vec<PathBuf>),
    Replace(Vec<PathBuf>),
    NewTab(PathBuf),
    Activate(TabId),
    CloseTab(TabId),
    Navigate(InputKey),
    Keyboard(InputKey, bool),
    Select(usize),
    EnableFilter,
    UnstarCurrent(PathBuf),
    File(super::file_ops::Request, Option<super::file_ops::Stamp>),
    Close,
}

impl Viewrs {
    pub(super) fn request(&mut self, ctx: &egui::Context, mut action: PendingAction) {
        if self.batch.is_some()
            || self.pending.is_some()
            || self.workspace.picking()
            || self.file_blocked()
        {
            return;
        }
        self.stop_original_preview();
        self.exit_compare(ctx);
        if self.stars.writing()
            && matches!(
                action,
                PendingAction::Navigate(_) | PendingAction::Keyboard(..) | PendingAction::Select(_)
            )
        {
            return;
        }
        let target = match &action {
            PendingAction::Keyboard(key, _) => {
                if self.viewer.navigation_target(*key).is_none() {
                    return;
                }
                None
            }
            PendingAction::Navigate(key) => {
                let Some(index) = self.viewer.navigation_target(*key) else {
                    return;
                };
                self.viewer
                    .directory()
                    .and_then(|dir| dir.entries().get(index))
            }
            PendingAction::Select(index) => {
                if !self.viewer.selectable(*index) {
                    return;
                }
                self.viewer
                    .directory()
                    .and_then(|dir| dir.entries().get(*index))
            }
            PendingAction::NewTab(path) => Some(path),
            _ => None,
        };
        if let Some(id) = target.and_then(|path| self.viewer.tabs.find(path))
            && !(matches!(
                action,
                PendingAction::Navigate(_) | PendingAction::Select(_)
            ) && Some(id) == self.viewer.tabs.active())
        {
            action = PendingAction::Activate(id);
        }
        if let PendingAction::CloseTab(id) = action
            && self.viewer.tabs.active() != Some(id)
            && !self.viewer.tabs.dirty_tabs().any(|tab| tab.id == id)
        {
            self.close_tab(ctx, id);
            return;
        }
        if self.color.open {
            self.leave_color(ctx, super::color::AfterColor::Guard(action));
            return;
        }
        self.cancel_snapshot();
        if !self.commit_text(ctx) {
            return;
        }
        self.annotation.cancel_drag();
        if let Some(session) = self.session() {
            session.worker.cancel();
        }
        if (self.dirty() || matches!(action, PendingAction::Close | PendingAction::CloseTab(_)))
            && self.viewer.current_image.is_some()
        {
            self.viewer.cancel_pending();
        }
        self.pending = Some(action);
        self.resume_pending(ctx);
    }

    pub(super) fn resume_pending(&mut self, ctx: &egui::Context) {
        if self.busy() || self.export.is_some() || self.pending.is_none() {
            return;
        }
        self.sync_dirty();
        let target = match self.pending {
            Some(PendingAction::CloseTab(id)) => Some(id),
            Some(PendingAction::File(ref request, _)) => self.viewer.tabs.find(request.source()),
            Some(PendingAction::Close) if !self.dirty() => {
                self.viewer.tabs.dirty_tabs().next().map(|tab| tab.id)
            }
            Some(PendingAction::Open(_) | PendingAction::Replace(_))
                if self.session().is_none() =>
            {
                self.viewer.tabs.active()
            }
            _ => None,
        };
        if let Some(id) = target
            && self.viewer.tabs.dirty_tabs().any(|tab| tab.id == id)
            && (self.viewer.tabs.active() != Some(id) || self.session().is_none())
        {
            self.activate_tab(ctx, id);
            return;
        }
        if self.dirty() {
            match self.pending {
                Some(
                    PendingAction::Open(_) | PendingAction::NewTab(_) | PendingAction::Activate(_),
                ) => {}
                Some(PendingAction::File(..)) if target != self.viewer.tabs.active() => {}
                Some(PendingAction::CloseTab(id)) if self.viewer.tabs.active() != Some(id) => {}
                _ => return,
            }
        }
        match self.pending.take() {
            Some(PendingAction::File(request, stamp)) => self.file_after_guard(ctx, request, stamp),
            Some(PendingAction::NewTab(path)) => self.viewer.open_as(vec![path], OpenMode::NewTab),
            Some(PendingAction::Activate(id)) => self.activate_tab(ctx, id),
            Some(PendingAction::CloseTab(id)) => self.close_tab(ctx, id),
            Some(PendingAction::Open(paths)) if self.dirty() => {
                self.viewer.open_as(paths, OpenMode::Resolve)
            }
            Some(PendingAction::Open(paths) | PendingAction::Replace(paths)) => {
                self.viewer.open(paths)
            }
            Some(PendingAction::Keyboard(key, repeat)) => {
                let Some(target) = self.viewer.navigation_target(key) else {
                    return;
                };
                if let Some(id) = self
                    .viewer
                    .directory()
                    .and_then(|dir| dir.entries().get(target))
                    .and_then(|path| self.viewer.tabs.find(path))
                    && Some(id) != self.viewer.tabs.active()
                {
                    let texture = self
                        .viewer
                        .transition
                        .take()
                        .or_else(|| self.session().map(|session| session.texture.clone()));
                    self.activate_tab(ctx, id);
                    if self.viewer.loading() || self.workspace.restoring() {
                        self.viewer.transition = texture;
                        self.viewer.set_direction(key);
                    }
                } else {
                    self.viewer
                        .keyboard_select(ctx, &self.filmstrip, target, key, repeat);
                }
            }
            Some(PendingAction::Navigate(key)) => self.viewer.navigate(key),
            Some(PendingAction::Select(index)) => self.viewer.select(index),
            Some(PendingAction::EnableFilter) => self.refresh_filter(ctx, true),
            Some(PendingAction::UnstarCurrent(path)) => {
                self.stars.change(ctx, super::stars::Change::Remove(path))
            }
            Some(PendingAction::Close)
                if self.workspace.queued.is_empty() && self.instance.begin_close() =>
            {
                ctx.send_viewport_cmd(ViewportCommand::Close)
            }
            Some(PendingAction::Close) => ctx.request_repaint(),
            None => {}
        }
    }

    pub(super) fn discard_pending(&mut self, ctx: &egui::Context) {
        if let Some(PendingAction::File(..)) = &self.pending
            && let Some(PendingAction::File(request, stamp)) = self.pending.take()
        {
            // Only discard once the operation actually succeeds, after any picker or confirmation.
            self.file_after_guard(ctx, request, stamp);
            return;
        }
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
            if let Some(image) = &self.viewer.current_image {
                ui.label(image.path.to_string_lossy());
            }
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
