use crate::ui::{icons::Icon, theme::GlassTheme, widgets::icon_button};
use std::time::{Duration, Instant};
use viewrs_codec::{DecodedAnimation, DecodedMedia, LoopCount};
use viewrs_core::ImageSize;

use super::{EditRequest, EditSession, Key, PixelTools, Viewrs, egui, text};

pub(super) enum SnapshotAction {
    Edit(EditRequest),
    Annotate,
    Color,
    Tools(PixelTools),
    Copy,
    Export(bool),
}

pub(super) struct Playback {
    pub(super) index: usize,
    paused: bool,
    finished: bool,
    plays: u32,
    speed: f64,
    deadline: Option<Instant>,
}

impl Default for Playback {
    fn default() -> Self {
        Self {
            index: 0,
            paused: false,
            finished: false,
            plays: 0,
            speed: 1.,
            deadline: None,
        }
    }
}

impl Playback {
    pub(super) fn align_to_display(&mut self, displayed: usize) {
        if self.index == 0 && displayed != 0 && !self.paused {
            self.plays = self.plays.saturating_sub(1);
        }
        self.index = displayed;
        self.deadline = None;
    }

    fn toggle(&mut self) {
        if self.finished {
            self.index = 0;
            self.plays = 0;
            self.finished = false;
        }
        self.paused = !self.paused;
        self.deadline = None;
    }

    fn step(&mut self, next: bool, total: usize) {
        self.index = if next {
            (self.index + 1) % total
        } else {
            (self.index + total - 1) % total
        };
        self.paused = true;
        self.finished = false;
        self.plays = 0;
        self.deadline = None;
    }

    fn advance(&mut self, animation: &DecodedAnimation, now: Instant) -> Option<Duration> {
        if self.paused {
            return None;
        }
        let delay = |index: usize| {
            animation
                .frames
                .get(index)
                .map(|f| Duration::from_millis(u64::from(f.delay_ms.max(1))).div_f64(self.speed))
        };
        let mut deadline = self.deadline.unwrap_or(now + delay(self.index)?);
        if now >= deadline {
            if self.index + 1 == animation.frames.len() {
                self.plays = self.plays.saturating_add(1);
                if matches!(animation.loop_count,LoopCount::Finite(total) if self.plays>=total) {
                    self.finished = true;
                    self.paused = true;
                    self.deadline = None;
                    return None;
                }
                self.index = 0;
            } else {
                self.index += 1;
            }
            let interval = delay(self.index)?;
            deadline += interval;
            if deadline <= now {
                deadline = now + interval;
            }
        }
        self.deadline = Some(deadline);
        Some(deadline - now)
    }
}

impl super::viewer::LoadedImage {
    pub fn playing(&self) -> bool {
        self.session.source.animated() && !self.frozen && !self.playback.paused
    }
}

impl Viewrs {
    pub(super) fn toggle_picker(&mut self, ctx: &egui::Context) {
        if self.color.open {
            self.leave_color(ctx, super::color::AfterColor::Picker);
            return;
        }
        let enable = !self.inspector.picking;
        self.set_annotating(ctx, false);
        if self.annotation.editing() {
            return;
        }
        self.inspector.picking = enable;
        if enable {
            self.inspector.start_picking();
            self.parameter_open = true;
        }
        if enable
            && let Some(image) = &mut self.viewer.current_image
            && image.session.source.animated()
        {
            self.viewer.raster.cancel();
            image.playback.align_to_display(image.session.source.frame);
            image.playback.paused = true;
        }
    }

    pub(super) fn has_playback_bar(&self) -> bool {
        self.viewer
            .current_image
            .as_ref()
            .is_some_and(|image| !image.committed && image.session.source.animated())
    }

    pub(super) fn playback_bar(&mut self, ui: &mut egui::Ui) {
        let language = self.language();
        let enabled =
            self.editable() && !self.annotating && !self.pixel.active() && !self.inspector.picking;
        let Some(image) = self.viewer.current_image.as_mut() else {
            return;
        };
        let DecodedMedia::Animated(animation) = image.session.source.media.as_ref() else {
            return;
        };
        if image.committed {
            return;
        }
        let total = animation.frames.len();
        let playback = &mut image.playback;
        let label = |key| text(language, key);
        let theme = GlassTheme::from_ui(ui);
        ui.add_enabled_ui(enabled && !image.frozen, |ui| {
            let button = |ui: &mut egui::Ui, icon, key| {
                icon_button(ui, &theme, icon, false, label(key), None)
            };
            let (icon, key) = if playback.paused || image.frozen {
                (Icon::Slideshow, Key::Play)
            } else {
                (Icon::Pause, Key::Pause)
            };
            if button(ui, icon, key).clicked() {
                if !playback.paused {
                    self.viewer.raster.cancel();
                    playback.align_to_display(image.session.source.frame);
                }
                playback.toggle();
            }
            for (key, next) in [(Key::PrevFrame, false), (Key::NextFrame, true)] {
                if button(ui, if next { Icon::Next } else { Icon::Previous }, key).clicked() {
                    self.viewer.raster.cancel();
                    if !playback.paused {
                        playback.align_to_display(image.session.source.frame);
                    }
                    playback.step(next, total);
                }
            }
            ui.monospace(format!("{} / {}", image.session.source.frame + 1, total));
            let speed = button(ui, Icon::Speed, Key::PlaybackSpeed);
            egui::Popup::menu(&speed).show(|ui| {
                for (speed, key) in [
                    (0.5, Key::SpeedHalf),
                    (1., Key::SpeedNormal),
                    (2., Key::SpeedDouble),
                ] {
                    if ui
                        .selectable_value(&mut playback.speed, speed, label(key))
                        .changed()
                    {
                        playback.deadline = None;
                    }
                }
            });
        });
    }

    pub(super) fn freeze_media(&mut self) {
        let Some(image) = self.viewer.current_image.as_mut() else {
            return;
        };
        if image.frozen || matches!(image.session.source.media.as_ref(), DecodedMedia::Static(_)) {
            return;
        }
        self.viewer.raster.cancel();
        image.frozen = true;
        image.playback.align_to_display(image.session.source.frame);
        let size = image.session.source.size();
        self.canvas.rebase(image.session.size, size);
        image.session.size = size;
        self.pixel.sync_resize(size);
    }

    pub(super) fn update_media(&mut self, ctx: &egui::Context) {
        let editing = self.annotating
            || self.editing_pixels
            || self.pixel.active()
            || self.pixel.modal()
            || self.color.open;
        if editing {
            self.freeze_media();
        }
        let suspended =
            self.busy() || self.export.is_some() || self.pending.is_some() || self.viewer.loading();
        let Some(image) = self.viewer.current_image.as_mut() else {
            return;
        };
        image.committed |= image.frozen
            && (image.session.is_dirty() || image.session.can_undo() || image.session.can_redo());
        if suspended || image.committed || editing {
            image.playback.deadline = None;
            return;
        }
        if image.frozen {
            image.frozen = false;
            image.session.discard();
            if let DecodedMedia::Vector(svg) = image.session.source.media.as_ref() {
                self.canvas.rebase(image.session.size, svg.size());
                image.session.size = svg.size();
            }
        }
        let source = &image.session.source;
        if let DecodedMedia::Animated(animation) = source.media.as_ref() {
            let playback = &mut image.playback;
            let raster = &mut self.viewer.raster;
            if playback.index == source.frame && !raster.running() && !playback.paused {
                if let Some(wait) = playback.advance(animation, Instant::now()) {
                    ctx.request_repaint_after(wait);
                } else if playback.finished {
                    ctx.request_repaint();
                }
            }
            if source.frame != playback.index
                && !raster.running()
                && let Err(error) = raster.start(source.media.clone(), None, playback.index)
            {
                playback.index = source.frame;
                playback.paused = true;
                self.viewer.error = Some(error);
            }
            if let Some(result) = raster.poll() {
                match result {
                    Ok(prepared) if prepared.0.frame == playback.index => {
                        image.session = EditSession::new(ctx, prepared)
                    }
                    Ok(_) => {}
                    Err(error) => {
                        playback.paused = true;
                        playback.index = source.frame;
                        self.viewer.error = Some(error);
                    }
                }
                ctx.request_repaint();
            }
        }
    }

    fn svg_target(&self, ctx: &egui::Context) -> Option<ImageSize> {
        let image = self.viewer.current_image.as_ref()?;
        if image.frozen || self.viewer.loading() {
            return None;
        }
        let DecodedMedia::Vector(svg) = image.session.source.media.as_ref() else {
            return None;
        };
        let scale = self.canvas.view.as_ref().map_or(1., |view| {
            view.transform.scale() * f64::from(ctx.pixels_per_point())
        });
        Some(self.viewer.raster.target(svg.size(), scale))
    }

    pub(super) fn needs_snapshot(&self, ctx: &egui::Context) -> bool {
        self.svg_target(ctx)
            .is_some_and(|target| self.session().is_some_and(|s| s.source.size() != target))
    }

    pub(super) fn defer_snapshot(&mut self, ctx: &egui::Context, action: SnapshotAction) {
        self.snapshot_action = Some(action);
        self.viewer.error = None;
        ctx.request_repaint();
    }

    pub(super) fn cancel_snapshot(&mut self) {
        if self.snapshot_action.take().is_some() {
            self.viewer.raster.cancel();
            self.viewer.error = Some(Key::Cancelled);
        }
    }

    pub(super) fn refresh_svg(&mut self, ctx: &egui::Context) {
        if self.busy() || self.export.is_some() || self.pending.is_some() {
            return;
        }
        let Some(target) = self.svg_target(ctx) else {
            return;
        };
        let Some(image) = self.viewer.current_image.as_mut() else {
            return;
        };
        let media = &image.session.source.media;
        let current = image.session.source.size();
        let raster = &mut self.viewer.raster;
        if let Err(error) = raster.update(
            ctx,
            media,
            current,
            target,
            self.snapshot_action.is_some(),
            Instant::now(),
        ) {
            self.snapshot_action = None;
            self.viewer.error = Some(error);
            return;
        }
        if let Some(result) = raster.poll() {
            match result.map(|s| EditSession::new(ctx, s)) {
                Ok(mut session) => {
                    session.size = image.session.size;
                    image.session = session;
                }
                Err(error) => {
                    self.snapshot_action = None;
                    self.viewer.error = Some(error);
                    ctx.request_repaint();
                    return;
                }
            }
            ctx.request_repaint();
        }
        if image.session.source.size() != target {
            return;
        }
        match self.snapshot_action.take() {
            Some(SnapshotAction::Edit(request)) => self.edit(ctx, request),
            Some(SnapshotAction::Annotate) => self.set_annotating(ctx, true),
            Some(SnapshotAction::Color) => self.begin_color(ctx),
            Some(SnapshotAction::Copy) => self.copy_image(ctx),
            Some(SnapshotAction::Export(strip_only)) => self.export_with_policy(ctx, strip_only),
            Some(SnapshotAction::Tools(tools)) => {
                self.editing_pixels = true;
                self.pixel = tools;
                self.freeze_media();
            }
            None => return,
        }
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use viewrs_codec::{AnimationFrame, ImageFormat};
    use viewrs_core::RgbaBuffer;

    fn animation(format: ImageFormat, loop_count: LoopCount) -> DecodedAnimation {
        let frames = [(10, 1), (40, 2)]
            .into_iter()
            .map(|(delay_ms, c)| AnimationFrame {
                delay_ms,
                buffer: RgbaBuffer::new_filled(
                    ImageSize {
                        width: 1,
                        height: 1,
                    },
                    [c; 4],
                )
                .unwrap(),
            })
            .collect();
        DecodedAnimation {
            icc_status: viewrs_codec::ColorProfileStatus::None,
            format,
            frames,
            loop_count,
            raw_exif: None,
        }
    }

    #[test]
    fn gif_apng_and_webp_use_frame_delays_and_stop_after_total_plays() {
        for format in [ImageFormat::Gif, ImageFormat::Png, ImageFormat::WebP] {
            let animation = animation(format, LoopCount::Finite(2));
            let mut p = Playback::default();
            let start = Instant::now();
            for (ms, index, delay) in [
                (0, 0, Some(10)),
                (9, 0, Some(1)),
                (10, 1, Some(40)),
                (50, 0, Some(10)),
                (60, 1, Some(40)),
                (100, 1, None),
            ] {
                assert_eq!(
                    p.advance(&animation, start + Duration::from_millis(ms)),
                    delay.map(Duration::from_millis)
                );
                assert_eq!(p.index, index);
            }
            assert!(p.paused && p.finished);
            p.toggle();
            assert_eq!(p.index, 0);
            assert!(!p.paused && !p.finished);
        }
    }

    #[test]
    fn interrupting_a_pending_frame_keeps_displayed_position_and_loop_count() {
        let animation = animation(ImageFormat::Gif, LoopCount::Finite(2));
        let mut p = Playback::default();
        let now = Instant::now();
        p.advance(&animation, now);
        p.advance(&animation, now + Duration::from_millis(10));
        p.advance(&animation, now + Duration::from_millis(50));
        assert_eq!((p.index, p.plays), (0, 1));
        p.align_to_display(1);
        assert_eq!((p.index, p.plays), (1, 0));
        p.step(true, 2);
        assert_eq!(p.index, 0);
    }

    #[test]
    fn manual_steps_wrap_and_pause_and_speed_affects_next_deadline() {
        let animation = animation(ImageFormat::Gif, LoopCount::Infinite);
        let mut p = Playback::default();
        let now = Instant::now();
        p.step(false, 2);
        assert_eq!(p.index, 1);
        assert_eq!(p.advance(&animation, now), None);
        p.step(true, 2);
        assert_eq!(p.index, 0);
        p.speed = 2.;
        p.toggle();
        assert_eq!(p.advance(&animation, now), Some(Duration::from_millis(5)));
        p.toggle();
        assert_eq!(p.advance(&animation, now + Duration::from_secs(1)), None);
        p.speed = 0.5;
        p.toggle();
        assert_eq!(p.advance(&animation, now), Some(Duration::from_millis(20)));
    }
}
