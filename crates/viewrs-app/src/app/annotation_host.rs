use viewrs_annotate::AnnotateCommand;

use super::{
    Viewrs, annotation::AnnotationTools, document::DocumentCommand, egui, preview, worker::Job,
};

impl Viewrs {
    pub(super) fn reset_annotation(&mut self) {
        self.annotation = AnnotationTools::default();
        self.annotating = false;
    }

    pub(super) fn set_annotating(&mut self, ctx: &egui::Context, enabled: bool) {
        if self.color.open {
            self.leave_color(ctx, super::color::AfterColor::Annotation(enabled));
            return;
        }
        self.inspector.picking = false;
        if enabled && self.needs_snapshot(ctx) {
            self.defer_snapshot(ctx, super::media::SnapshotAction::Annotate);
            return;
        }
        if enabled {
            self.freeze_media();
        }
        self.commit_text(ctx);
        self.annotation.cancel_drag();
        self.pixel = Default::default();
        self.annotating = enabled;
        if enabled
            && let Some(image) = &mut self.viewer.current_image
            && image.session.working.is_none()
            && let Err(error) = image.session.start(ctx, Job::Prepare)
        {
            self.annotating = false;
            self.viewer.error = Some(error);
        }
    }

    pub(super) fn annotate(&mut self, ctx: &egui::Context, command: AnnotateCommand) {
        let Some(work) = self
            .viewer
            .current_image
            .as_mut()
            .and_then(|image| image.session.working.as_mut())
        else {
            self.annotation.cancel_drag();
            return;
        };
        match work
            .history
            .execute(DocumentCommand::Annotate(command), &mut work.state)
        {
            Ok(_) => {
                self.annotation.applied(&work.state.annotations);
                self.viewer.error = None;
            }
            Err(error) => {
                self.annotation.cancel_drag();
                self.viewer.error = Some(error);
            }
        }
        ctx.request_repaint();
    }

    pub(super) fn commit_text(&mut self, ctx: &egui::Context) {
        if self.annotation.editing()
            && let Some(document) = self
                .viewer
                .current_image
                .as_ref()
                .and_then(|image| image.session.annotations())
            && let Some(command) = self.annotation.commit_text(document)
        {
            self.annotate(ctx, command);
        }
    }

    pub(super) fn finish_inline_input(&mut self, ctx: &egui::Context) {
        // 单独的 Ui 先消费上帧画布中的文本输入，不改变工具栏按钮在按下与松开之间的自动 ID。
        let mut editor_ui = egui::Ui::new(
            ctx.clone(),
            egui::Id::unique("finish-inline"),
            egui::UiBuilder::new().max_rect(self.canvas_rect),
        );
        if let Some(view) = &self.canvas.view
            && let Some(doc) = self
                .viewer
                .current_image
                .as_ref()
                .and_then(|image| image.session.annotations())
            && let Some(command) =
                self.annotation
                    .editor(&mut editor_ui, self.canvas_rect, view.transform, doc)
        {
            self.annotate(ctx, command);
        }
        self.commit_text(ctx);
    }

    pub(super) fn annotation_bar(&mut self, ui: &mut egui::Ui) {
        let lang = self.language();
        Self::tool_row(ui, "annotation", |ui| self.annotation.toolbar(ui, lang));
        let command = Self::tool_row(ui, "annotation-properties", |ui| {
            ui.set_min_height(ui.spacing().interact_size.y);
            let doc = self.viewer.current_image.as_ref()?.session.annotations()?;
            self.annotation.parameters(ui, lang, doc)
        });
        if let Some(command) = command {
            self.annotate(ui.ctx(), command);
        }
    }

    pub(super) fn annotation_canvas(&mut self, ui: &mut egui::Ui, canvas: egui::Rect) {
        let interactive = self.editable()
            && ui.is_enabled()
            && self.annotating
            && canvas.is_positive()
            && self.canvas.view.is_some();
        if !interactive {
            self.annotation.cancel_drag();
        }
        let Some(view) = &self.canvas.view else {
            return;
        };
        let Some(image) = &self.viewer.current_image else {
            return;
        };
        let Some(document) = image.session.annotations().filter(|_| canvas.is_positive()) else {
            return;
        };
        let selected = if self.annotating {
            self.annotation.selected()
        } else {
            None
        };
        preview::paint_document(
            ui,
            canvas,
            view.transform,
            image.session.size,
            document,
            selected,
            self.annotation.editing(),
        );
        if interactive
            && let Some(command) =
                self.annotation
                    .paint(ui, canvas, view.transform, image.session.size, document)
        {
            self.annotate(ui.ctx(), command);
        }
    }
}
