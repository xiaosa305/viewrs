use super::{
    Key, Viewrs, egui,
    export::{ExportAction, ExportDialog, exif_message},
    text,
    worker::{Job, JobOutput},
};
use crate::platform::annotation_fonts;

impl Viewrs {
    pub(super) fn open_export(&mut self, ctx: &egui::Context) {
        self.export_with_policy(ctx, false);
    }

    pub(super) fn export_with_policy(&mut self, ctx: &egui::Context, strip_only: bool) {
        if strip_only
            && !self
                .session()
                .is_some_and(|session| !session.exif_removed && session.source.raw_exif().is_some())
        {
            return;
        }

        if self.busy() || self.viewer.loading() || self.export.is_some() || self.pixel.modal() {
            return;
        }
        if self.color.open {
            self.leave_color(ctx, super::color::AfterColor::Export(strip_only));
            return;
        }
        if self.snapshot_action.is_some() {
            return;
        }
        if self.needs_snapshot(ctx) {
            self.defer_snapshot(ctx, super::media::SnapshotAction::Export(strip_only));
            return;
        }
        if !self.commit_text(ctx) {
            return;
        }
        self.annotation.cancel_drag();
        self.pixel.cancel_drag();
        if let Some(image) = &self.viewer.current_image {
            self.viewer.error = None;
            self.notice = None;
            let mut dialog = ExportDialog::new(&image.path, image.session.source.format());
            dialog.animated = image.session.source.animated();
            dialog.strip_only = strip_only || image.session.exif_removed;
            self.export = Some(dialog);
            ctx.request_repaint();
        }
    }

    pub(super) fn copy_image(&mut self, ctx: &egui::Context) {
        if !self.editable() {
            return;
        }
        if self.color.open {
            self.leave_color(ctx, super::color::AfterColor::Copy);
            return;
        }
        if self.needs_snapshot(ctx) {
            self.defer_snapshot(ctx, super::media::SnapshotAction::Copy);
            return;
        }
        if !self.commit_text(ctx) {
            return;
        }
        self.annotation.cancel_drag();
        self.pixel.cancel_drag();
        self.start_output(ctx, Job::Copy(annotation_fonts(ctx).raster.clone()));
    }

    fn start_output(&mut self, ctx: &egui::Context, job: Job) {
        let Some(image) = &mut self.viewer.current_image else {
            return;
        };
        self.notice = None;
        self.viewer.error = image.session.start(ctx, job).err();
        if self.viewer.error.is_some() {
            self.export = None;
        }
        ctx.request_repaint();
    }

    pub(super) fn export_dialog(&mut self, ctx: &egui::Context) {
        let language = self.language();
        if self.busy() {
            let modal = egui::Modal::new(egui::Id::unique("export-busy")).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(text(language, Key::Busy));
                    ui.button(text(language, Key::Cancel)).clicked()
                })
                .inner
            });
            if (modal.inner || modal.should_close())
                && let Some(session) = self.session()
            {
                session.worker.cancel();
            }
            return;
        }
        let Some(dialog) = self.export.as_mut() else {
            return;
        };
        if let Some(action) = dialog.show(ctx, language) {
            match action {
                ExportAction::Cancel => {
                    self.export = None;
                    ctx.request_repaint();
                }
                ExportAction::Pick {
                    suggested,
                    extension,
                } => self.start_output(
                    ctx,
                    Job::Pick {
                        suggested,
                        extension,
                    },
                ),
                ExportAction::Write(request) => {
                    if let Some(image) = &self.viewer.current_image {
                        self.start_output(
                            ctx,
                            Job::Export {
                                source: image.path.clone(),
                                request,
                                fonts: annotation_fonts(ctx).raster.clone(),
                            },
                        );
                    }
                }
            }
        }
    }

    pub(super) fn poll_job(&mut self, ctx: &egui::Context) {
        let Some(image) = &mut self.viewer.current_image else {
            return;
        };
        let Some(result) = image.session.poll(ctx) else {
            return;
        };
        if let Some(doc) = image.session.annotations() {
            self.annotation.applied(doc);
        } else if self.annotating {
            self.annotating = false;
        }
        self.viewer.error = None;
        let applied = matches!(result, Ok(JobOutput::Pixels(_)));
        match result {
            Ok(JobOutput::Pixels(pixels)) => {
                image.committed = true;
                if let Some(work) = &image.session.working {
                    let size = work.state.pixels.size();
                    if image.session.size != size {
                        self.pixel = Default::default();
                        self.canvas.view = None;
                    }
                    image.session.size = size;
                    image.session.texture = super::document::load_texture(ctx, pixels);
                }
            }
            Ok(JobOutput::Prepared) => {}
            Ok(JobOutput::Picked(path)) => {
                if let Some(dialog) = &mut self.export {
                    dialog.picked(path);
                }
            }
            Ok(JobOutput::Confirm(request)) => {
                if let Some(dialog) = &mut self.export {
                    dialog.confirm(request);
                }
            }
            Ok(JobOutput::Copied) => self.success(ctx, Key::Copied),
            Ok(JobOutput::Saved { outcome, original }) => {
                if original && let Some(super::PendingAction::File(_, stamp)) = &mut self.pending {
                    // A confirmed overwrite replaced the source. Prepare must take a fresh identity.
                    *stamp = None;
                }
                self.export = None;
                self.success(ctx, exif_message(outcome.exif_status));
            }
            Err(error) => {
                self.export = None;
                self.viewer.error = Some(error);
            }
        }
        if self.color.applying {
            if applied {
                self.finish_color(ctx);
            } else {
                self.color.applying = false;
                self.color.pending = None;
                self.preview_color(ctx);
            }
        }
        self.resume_pending(ctx);
        ctx.request_repaint();
    }

    pub(super) fn success(&mut self, ctx: &egui::Context, key: Key) {
        self.notice = Some((key, ctx.input(|input| input.time) + 5.0));
        ctx.request_repaint_after(std::time::Duration::from_secs(5));
    }

    pub(super) fn output_buttons(&mut self, ui: &mut egui::Ui) {
        let language = self.language();
        let label = |key| text(language, key);
        if ui
            .add_enabled(self.editable(), egui::Button::new(label(Key::Export)))
            .clicked()
        {
            self.open_export(ui.ctx());
        }
        if ui
            .add_enabled(self.editable(), egui::Button::new(label(Key::Copy)))
            .clicked()
        {
            self.copy_image(ui.ctx());
        }
        let compare = ui.add_enabled(self.editable(), egui::Button::new(label(Key::Compare)));
        if compare.enabled()
            && compare.is_pointer_button_down_on()
            && ui.input(|input| input.pointer.primary_down())
        {
            self.comparing = true;
        }
        ui.separator();
    }
}
