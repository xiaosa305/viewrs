use std::{thread, time::Duration};
use viewrs_core::{CancelToken, ImageSize, RgbaBuffer};
use viewrs_edit::{
    ColorAdjustments, EditCommand, FilterPreset, ResampleFilter,
    apply_color_adjustments_with_cancel, apply_filter_preset_with_cancel, resize,
};

use super::{
    EditRequest, Job, Key, PendingAction, Viewrs, document::CommittedPixels, egui,
    media::SnapshotAction, text,
};

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct Adjustment {
    pub sliders: ColorAdjustments,
    pub preset: FilterPreset,
}

impl Adjustment {
    pub fn changed(self) -> bool {
        self.preset != FilterPreset::Original || !self.sliders.is_identity()
    }

    pub fn command(self, source: &RgbaBuffer, cancel: &CancelToken) -> Result<EditCommand, Key> {
        if !self.changed() {
            return Err(Key::EditFailed);
        }
        match self.preset {
            FilterPreset::Original => EditCommand::color_adjust(source, &self.sliders, cancel),
            preset => EditCommand::filter_preset(source, preset, cancel),
        }
        .map_err(|_| Key::EditFailed)
    }

    fn preview(self, source: &RgbaBuffer, cancel: &CancelToken) -> Result<egui::ColorImage, Key> {
        let edge = source.width().max(source.height());
        let scaled;
        let source = if edge > 768 {
            let scale = |n: u32| ((u64::from(n) * 768 / u64::from(edge)) as u32).max(1);
            let size = ImageSize {
                width: scale(source.width()),
                height: scale(source.height()),
            };
            scaled = resize(source, size, ResampleFilter::Nearest, cancel)
                .map_err(|_| Key::EditFailed)?;
            &scaled
        } else {
            source
        };
        let result = match self.preset {
            FilterPreset::Original => {
                apply_color_adjustments_with_cancel(source, &self.sliders, cancel)
            }
            preset => apply_filter_preset_with_cancel(source, preset, cancel),
        }
        .map_err(|_| Key::EditFailed)?;
        if cancel.is_cancelled() {
            return Err(Key::Cancelled);
        }
        Ok(egui::ColorImage::from_rgba_unmultiplied(
            [result.width() as usize, result.height() as usize],
            result.as_bytes(),
        ))
    }
}

struct Preview {
    token: CancelToken,
    handle: thread::JoinHandle<Result<egui::ColorImage, Key>>,
}

pub(super) enum AfterColor {
    Guard(PendingAction),
    Export(bool),
    Copy,
    History(bool),
    Annotation(bool),
    Picker,
}

#[derive(Default)]
pub(super) struct ColorTool {
    pub open: bool,
    pub adjustment: Adjustment,
    running: Option<Preview>,
    queued: Option<(CommittedPixels, Adjustment)>,
    pub pending: Option<AfterColor>,
    pub applying: bool,
    focus_cancel: bool,
}

impl ColorTool {
    pub fn modal(&self) -> bool {
        self.pending.is_some() && !self.applying
    }

    fn cancel(&mut self) {
        self.queued = None;
        if let Some(running) = &self.running {
            running.token.cancel();
        }
    }

    fn poll(&mut self, ctx: &egui::Context) -> Result<Option<egui::ColorImage>, Key> {
        let mut output = None;
        if let Some(task) = &self.running
            && !task.handle.is_finished()
        {
            ctx.request_repaint_after(Duration::from_millis(16));
            return Ok(None);
        }
        if let Some(task) = self.running.take() {
            let result = task.handle.join();
            if !task.token.is_cancelled() {
                output = Some(result.map_err(|_| Key::EditFailed)??);
            }
        }
        if let Some((source, adjustment)) = self.queued.take() {
            let token = CancelToken::new();
            let cancel = token.clone();
            let wake = ctx.clone();
            let handle = thread::Builder::new()
                .name("viewrs-color-preview".into())
                .spawn(move || {
                    let result = source
                        .pixels()
                        .and_then(|pixels| adjustment.preview(pixels, &cancel));
                    wake.request_repaint();
                    result
                })
                .map_err(|_| Key::EditFailed)?;
            self.running = Some(Preview { token, handle });
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        Ok(output)
    }
}

impl Drop for ColorTool {
    fn drop(&mut self) {
        self.cancel();
        if let Some(task) = self.running.take() {
            let _ = task.handle.join();
        }
    }
}

impl Viewrs {
    pub(super) fn begin_color(&mut self, ctx: &egui::Context) {
        if !self.editable() || self.color.open {
            return;
        }
        if self.needs_snapshot(ctx) {
            self.defer_snapshot(ctx, SnapshotAction::Color);
            return;
        }
        self.set_annotating(ctx, false);
        if self.annotation.editing() {
            return;
        }
        self.inspector.picking = false;
        self.freeze_media();
        self.color.open = true;
    }

    pub(super) fn cancel_color(&mut self) {
        self.color.cancel();
        self.color.adjustment = Default::default();
        self.color.open = false;
        self.color.pending = None;
        self.canvas.color_preview = None;
    }

    pub(super) fn preview_color(&mut self, ctx: &egui::Context) {
        self.color.cancel();
        if self.color.adjustment.changed()
            && let Some(session) = self.session()
        {
            self.color.queued = Some((session.committed(), self.color.adjustment));
        } else {
            self.canvas.color_preview = None;
        }
        ctx.request_repaint();
    }

    pub(super) fn poll_color(&mut self, ctx: &egui::Context) {
        match self.color.poll(ctx) {
            Ok(Some(pixels)) => {
                self.canvas.color_preview =
                    Some(ctx.load_texture("color-preview", pixels, egui::TextureOptions::LINEAR))
            }
            Ok(None) => {}
            Err(error) => {
                self.viewer.error = Some(error);
                self.canvas.color_preview = None;
            }
        }
    }

    pub(super) fn apply_color(&mut self, ctx: &egui::Context) {
        if !self.color.open || self.busy() {
            return;
        }
        if !self.color.adjustment.changed() {
            self.finish_color(ctx);
            return;
        }
        self.color.cancel();
        self.refresh_edit_budget();
        if let Some(image) = &mut self.viewer.current_image {
            self.viewer.error = image
                .session
                .start(ctx, Job::Edit(EditRequest::Color(self.color.adjustment)))
                .err();
            self.color.applying = self.viewer.error.is_none();
            if !self.color.applying {
                self.color.pending = None;
            }
        }
        ctx.request_repaint();
    }

    pub(super) fn finish_color(&mut self, ctx: &egui::Context) {
        let action = self.color.pending.take();
        self.color.applying = false;
        self.cancel_color();
        match action {
            Some(AfterColor::Guard(action)) => self.request(ctx, action),
            Some(AfterColor::Export(strip_only)) => self.export_with_policy(ctx, strip_only),
            Some(AfterColor::Copy) => self.copy_image(ctx),
            Some(AfterColor::History(redo)) => self.history(ctx, redo),
            Some(AfterColor::Annotation(enabled)) => self.set_annotating(ctx, enabled),
            Some(AfterColor::Picker) => self.toggle_picker(ctx),
            None => {}
        }
        ctx.request_repaint();
    }

    pub(super) fn leave_color(&mut self, ctx: &egui::Context, action: AfterColor) {
        if self.color.pending.is_some() {
            return;
        }
        self.color.pending = Some(action);
        if self.color.applying {
            return;
        }
        if !self.color.adjustment.changed() {
            self.finish_color(ctx);
            return;
        }
        self.color.focus_cancel = true;
        ctx.request_repaint();
    }

    pub(super) fn color_dialog(&mut self, ctx: &egui::Context) {
        let language = self.language();
        let label = |key| text(language, key);
        let first = std::mem::take(&mut self.color.focus_cancel);
        let modal = egui::Modal::new(egui::Id::unique("apply-color")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 40.).clamp(160., 330.));
            ui.heading(label(Key::ApplyColor));
            ui.horizontal_wrapped(|ui| {
                let cancel = ui.button(label(Key::Cancel));
                if first {
                    cancel.request_focus();
                }
                (
                    cancel.clicked(),
                    ui.button(label(Key::Discard)).clicked(),
                    ui.button(label(Key::Apply)).clicked(),
                )
            })
            .inner
        });
        if modal.inner.0 || modal.should_close() {
            self.color.pending = None;
            ctx.request_repaint();
        } else if !first && ctx.current_pass_index() == 0 {
            if modal.inner.1 {
                self.finish_color(ctx);
            } else if modal.inner.2 {
                self.apply_color(ctx);
            }
        }
    }

    pub(super) fn color_bar(&mut self, ui: &mut egui::Ui) {
        let language = self.language();
        let label = |key| text(language, key);
        let before = self.color.adjustment;
        let mut apply = false;
        let mut cancel = false;
        Self::tool_row(ui, "color-presets", |ui| {
            apply = ui.button(label(Key::Apply)).clicked();
            cancel = ui.button(label(Key::Cancel)).clicked();
            if ui.button(label(Key::Reset)).clicked() {
                self.color.adjustment = Default::default();
            }
            ui.separator();
            for (preset, key) in [
                (FilterPreset::Original, Key::Comparing),
                (FilterPreset::Grayscale, Key::Grayscale),
                (FilterPreset::Sepia, Key::Sepia),
                (FilterPreset::Cool, Key::Cool),
                (FilterPreset::Warm, Key::Warm),
                (FilterPreset::HighContrast, Key::HighContrast),
            ] {
                let value = Adjustment {
                    preset,
                    ..Default::default()
                };
                if ui
                    .selectable_label(self.color.adjustment == value, label(key))
                    .clicked()
                {
                    self.color.adjustment = value;
                }
            }
        });
        Self::tool_row(ui, "color-sliders", |ui| {
            let values = &mut self.color.adjustment.sliders;
            for (value, min, max, key) in [
                (&mut values.exposure, -5., 5., Key::Exposure),
                (&mut values.brightness, -100., 100., Key::Brightness),
                (&mut values.contrast, -100., 100., Key::Contrast),
                (&mut values.saturation, -100., 100., Key::Saturation),
                (&mut values.temperature, -100., 100., Key::Temperature),
                (&mut values.tint, -100., 100., Key::Tint),
                (&mut values.sharpen, 0., 100., Key::Sharpen),
            ] {
                if ui
                    .add(egui::Slider::new(value, min..=max).text(label(key)))
                    .changed()
                {
                    self.color.adjustment.preset = FilterPreset::Original;
                }
            }
        });
        if cancel {
            self.cancel_color();
        } else if apply {
            self.apply_color(ui.ctx());
        } else if before != self.color.adjustment {
            self.preview_color(ui.ctx());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::Arc, time::Instant};

    #[test]
    fn superseded_preview_is_cancelled_and_never_replaces_newer_pixels() {
        let ctx = egui::Context::default();
        let pixels = Arc::new(
            RgbaBuffer::new_filled(
                ImageSize {
                    width: 1536,
                    height: 4,
                },
                [100, 20, 40, 255],
            )
            .unwrap(),
        );
        let mut tool = ColorTool::default();
        for exposure in [-1., 1.] {
            tool.cancel();
            let mut adjustment = Adjustment::default();
            adjustment.sliders.exposure = exposure;
            tool.queued = Some((CommittedPixels::Edited(pixels.clone()), adjustment));
            if exposure < 0. {
                assert!(tool.poll(&ctx).unwrap().is_none());
            }
        }
        assert!(tool.running.as_ref().unwrap().token.is_cancelled());
        let deadline = Instant::now() + Duration::from_secs(5);
        let image = loop {
            if let Some(image) = tool.poll(&ctx).unwrap() {
                break image;
            }
            assert!(Instant::now() < deadline);
            thread::yield_now();
        };
        assert_eq!(image.resolution(), [768, 2]);
        assert_eq!(image.pixels()[0], egui::Color32::from_rgb(200, 40, 80));
        assert_eq!(&pixels.as_bytes()[..4], &[100, 20, 40, 255]);
    }
}
