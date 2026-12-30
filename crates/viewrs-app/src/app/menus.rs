use super::{
    Action, Background, EditRequest, EditSession, Key, Viewrs, egui, file_host::Operation,
    settings, text,
};
use viewrs_edit::{FlipAxis, QuarterTurn};

impl Viewrs {
    pub(super) fn stop_original_preview(&mut self) {
        self.original_button = None;
        self.original_pinned = false;
        self.comparing = false;
    }

    pub(super) fn menu_item(
        &self,
        ui: &mut egui::Ui,
        key: Key,
        enabled: bool,
        selected: bool,
    ) -> bool {
        let language = self.language();
        let mut button = egui::Button::new(text(language, key)).selected(selected);
        if let Some(shortcut) = settings::shortcut(&self.config.input, language, key) {
            button = button.shortcut_text(shortcut);
        }
        ui.add_enabled(enabled, button).clicked()
    }

    pub(super) fn canvas_menu(
        &mut self,
        response: &egui::Response,
        action: &mut Option<Action>,
        editing_text: bool,
    ) {
        let ctx = &response.ctx;
        let id = egui::Id::unique("canvas-menu");
        if !self.document_ready()
            || editing_text
            || self.annotation.editing()
            || self.viewer.transition.is_some()
            || (self.comparing && !self.original_pinned)
            || !ctx.input(|i| i.focused)
        {
            if egui::Popup::is_id_open(ctx, id) {
                egui::Popup::close_id(ctx, id);
            }
            return;
        }
        if response.secondary_clicked()
            && response
                .interact_pointer_pos()
                .is_some_and(|pos| self.islands.iter().any(|r| r.contains(pos)))
        {
            return;
        }
        egui::Popup::context_menu(response).id(id).show(|ui| {
            ui.set_width(216.);
            ui.spacing_mut().item_spacing.y = 2.;
            egui::ScrollArea::vertical()
                .max_height((ctx.content_rect().height() - 32.).max(96.))
                .show(ui, |ui| {
                    if self.in_editor() {
                        self.edit_menu(ui);
                    } else {
                        self.browse_menu(ui, action);
                    }
                });
        });
    }

    fn output_menu(&mut self, ui: &mut egui::Ui) {
        if self.menu_item(ui, Key::Copy, self.editable(), false) {
            self.copy_image(ui.ctx());
        }
        if self.menu_item(ui, Key::Export, self.editable(), false) {
            self.open_export(ui.ctx());
        }
    }

    fn browse_menu(&mut self, ui: &mut egui::Ui, action: &mut Option<Action>) {
        self.output_menu(ui);
        ui.separator();
        for (key, request) in [
            (Key::RotateLeft, EditRequest::Rotate(QuarterTurn::Ccw90)),
            (Key::RotateRight, EditRequest::Rotate(QuarterTurn::Cw90)),
            (Key::FlipHorizontal, EditRequest::Flip(FlipAxis::Horizontal)),
            (Key::FlipVertical, EditRequest::Flip(FlipAxis::Vertical)),
        ] {
            if self.menu_item(ui, key, self.editable(), false) {
                self.edit(ui.ctx(), request);
            }
        }
        ui.separator();
        if self.menu_item(ui, Key::Fit, true, false) {
            *action = Some(Action::Fit);
        }
        if self.menu_item(ui, Key::Actual, true, false) {
            *action = Some(Action::Actual);
        }
        if let Some(image) = &self.viewer.current_image {
            let starred = self.stars.data.is_starred(&image.path);
            let key = if starred { Key::Unstar } else { Key::Star };
            if self.menu_item(ui, key, self.editable() && self.stars.ready(), starred) {
                self.change_star(ui.ctx(), image.path.clone());
            }
        }
        ui.separator();
        for (key, operation) in [
            (Key::FileRename, Operation::Rename),
            (Key::FileTrash, Operation::Trash),
        ] {
            if self.menu_item(ui, key, self.editable() && !self.stars.loading(), false) {
                self.begin_file(ui.ctx(), None, operation);
            }
        }
        ui.separator();
        if self.menu_item(
            ui,
            Key::Checkerboard,
            true,
            self.canvas.background == Background::Checkerboard,
        ) {
            self.canvas.background = Background::Checkerboard;
        }
        if self.menu_item(ui, Key::OnTop, true, self.on_top) {
            self.toggle_top(ui.ctx());
        }
        let key = if self.fullscreen {
            Key::ExitFullscreen
        } else {
            Key::Fullscreen
        };
        if self.menu_item(ui, key, true, self.fullscreen) {
            self.toggle_fullscreen(ui.ctx());
        }
        if self.menu_item(ui, Key::Inspector, true, self.inspector.open) {
            self.toggle_inspector();
        }
    }

    fn edit_menu(&mut self, ui: &mut egui::Ui) {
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
            if self.menu_item(ui, key, self.editable() && enabled, false) {
                self.history(ui.ctx(), redo);
            }
        }
        if self.menu_item(ui, Key::Compare, true, self.original_pinned) {
            self.original_pinned = !self.original_pinned;
            self.comparing = self.original_pinned;
            self.pixel.cancel_drag();
            self.annotation.cancel_drag();
        }
        if self.menu_item(
            ui,
            Key::Reset,
            self.editable() && self.can_reset_tool(),
            false,
        ) {
            self.reset_tool(ui.ctx());
        }
        ui.separator();
        self.output_menu(ui);
        ui.separator();
        for (key, active) in [
            (Key::EditTools, self.editing_pixels),
            (Key::AnnotationTools, self.annotating),
            (Key::ColorTools, self.color.open),
            (Key::Picker, self.inspector.picking),
        ] {
            if self.menu_item(ui, key, true, active) {
                self.switch_mode(ui.ctx(), key, active);
            }
        }
        if self.menu_item(ui, Key::FinishEdit, self.editable(), false) {
            self.finish_edit(ui.ctx());
        }
    }
}
