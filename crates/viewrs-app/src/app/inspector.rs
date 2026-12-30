use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    thread::{self, JoinHandle},
    time::Duration,
};

use eframe::egui::{self, Color32};
use viewrs_core::{CancelToken, ImageSize, Language, RgbaBuffer, ScreenPoint, ViewportTransform};
use viewrs_edit::{PixelSample, RgbHistogram, compute_histogram_with_cancel, sample_pixel};

use super::{
    document::{CommittedPixels, Snapshot},
    viewer::LoadedImage,
};
use viewrs_codec::{ColorProfileStatus, DecodedMedia};

mod exif;
use crate::{
    i18n::{Key, text},
    platform::{Platform, System},
};

struct Task<T> {
    ctx: egui::Context,
    token: CancelToken,
    handle: JoinHandle<Result<T, Key>>,
    failure: Key,
}

impl<T: Send + 'static> Task<T> {
    fn start(
        ctx: &egui::Context,
        failure: Key,
        run: impl FnOnce(&CancelToken) -> Result<T, Key> + Send + 'static,
    ) -> Result<Self, Key> {
        let token = CancelToken::new();
        let cancel = token.clone();
        let wake = ctx.clone();
        let handle = thread::Builder::new()
            .spawn(move || {
                let result =
                    catch_unwind(AssertUnwindSafe(|| run(&cancel))).unwrap_or(Err(failure));
                wake.request_repaint();
                result
            })
            .map_err(|_| failure)?;
        Ok(Self {
            ctx: ctx.clone(),
            token,
            handle,
            failure,
        })
    }

    fn poll(slot: &mut Option<Self>) -> Option<Result<T, Key>> {
        let task = slot.as_ref()?;
        if !task.handle.is_finished() {
            // The repaint can arrive just before the worker returns.
            task.ctx.request_repaint_after(Duration::from_millis(100));
            return None;
        }
        let task = slot.take()?;
        Some(task.handle.join().unwrap_or(Err(task.failure)))
    }

    fn shutdown(self) {
        self.token.cancel();
        let _ = self.handle.join();
    }
}

#[derive(Default)]
struct Histogram {
    generation: u64,
    source: Option<CommittedPixels>,
    running: Option<Task<(u64, RgbHistogram)>>,
    result: Option<Result<RgbHistogram, Key>>,
    channel: usize,
}

impl Histogram {
    fn update(&mut self, ctx: &egui::Context, source: Option<CommittedPixels>) {
        let changed = match (&self.source, &source) {
            (Some(old), Some(new)) => !old.same(new),
            (None, None) => false,
            _ => true,
        };
        if changed {
            self.generation = self.generation.wrapping_add(1);
            if let Some(task) = &self.running {
                task.token.cancel();
            }
            self.source = source;
            self.result = None;
        }
        let cancelled = self
            .running
            .as_ref()
            .is_some_and(|task| task.token.is_cancelled());
        if let Some(result) = Task::poll(&mut self.running)
            && !cancelled
        {
            match result {
                Ok((id, histogram)) if id == self.generation => self.result = Some(Ok(histogram)),
                Ok(_) => {}
                Err(error) => self.result = Some(Err(error)),
            }
        }
        if self.running.is_some() || self.result.is_some() {
            return;
        }
        let Some(source) = self.source.clone() else {
            return;
        };
        let id = self.generation;
        match Task::start(ctx, Key::HistogramFailed, move |cancel| {
            let histogram = compute_histogram_with_cancel(source.pixels()?, cancel)
                .map_err(|_| Key::HistogramFailed)?;
            Ok((id, histogram))
        }) {
            Ok(task) => self.running = Some(task),
            Err(error) => self.result = Some(Err(error)),
        }
    }

    fn draw(&mut self, ui: &mut egui::Ui, language: Language, playing: bool) {
        let label = |key| text(language, key);
        ui.strong(label(Key::Histogram));
        let data = match &self.result {
            Some(Ok(data)) => data,
            other => {
                let key = match other {
                    Some(Err(error)) => *error,
                    _ if playing => Key::HistogramPaused,
                    _ => Key::HistogramPending,
                };
                ui.label(label(key));
                return;
            }
        };
        let channels = [
            (Key::RedChannel, &data.r, Color32::from_rgb(239, 87, 87)),
            (Key::GreenChannel, &data.g, Color32::from_rgb(55, 186, 109)),
            (Key::BlueChannel, &data.b, Color32::from_rgb(76, 154, 255)),
            (Key::Luma, &data.luma, ui.visuals().text_color()),
        ];
        ui.horizontal_wrapped(|ui| {
            for (index, (key, _, _)) in channels.iter().enumerate() {
                ui.selectable_value(&mut self.channel, index, label(*key));
            }
        });
        let (_, bins, color) = channels[self.channel];
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 96.0), egui::Sense::hover());
        let peak = bins.iter().copied().max().unwrap_or(1).max(1) as f32;
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 3.0, ui.visuals().extreme_bg_color);
        let width = rect.width() / 256.0;
        for (i, count) in bins.iter().enumerate() {
            if *count == 0 {
                continue;
            }
            let x = rect.left() + (i as f32 + 0.5) * width;
            let y = rect.bottom() - rect.height() * (*count as f32 / peak);
            painter.vline(x, y..=rect.bottom(), (width.max(1.0), color));
        }
    }
}

fn profile_key(status: ColorProfileStatus) -> Key {
    match status {
        ColorProfileStatus::None => Key::IccNone,
        ColorProfileStatus::SrgbNoop => Key::IccSrgb,
        ColorProfileStatus::ConvertedToSrgb => Key::IccConverted,
        ColorProfileStatus::FallbackUnsupportedSpace => Key::IccUnsupported,
        ColorProfileStatus::FallbackInvalidProfile => Key::IccInvalid,
    }
}

impl LoadedImage {
    pub(super) fn profile_label(&self) -> Key {
        if !self.icc_enabled {
            return Key::IccOff;
        }
        profile_key(match self.session.source.media.as_ref() {
            DecodedMedia::Static(image) => image.icc_status(),
            DecodedMedia::Animated(animation) => animation.icc_status,
            DecodedMedia::Vector(_) => ColorProfileStatus::None,
        })
    }
}

#[derive(Default)]
pub(super) struct Inspector {
    pub(super) open: bool,
    pub(super) picking: bool,
    sample: Option<PixelSample>,
    histogram: Histogram,
    exif: exif::ExifPanel,
    copy: Option<Task<()>>,
    copy_error: Option<Key>,
}

impl Inspector {
    pub(super) fn release_image(&mut self, ctx: &egui::Context) {
        self.picking = false;
        self.sample = None;
        self.histogram.update(ctx, None);
        self.exif.update(ctx, None);
    }

    pub(super) fn update(
        &mut self,
        ctx: &egui::Context,
        source: Option<CommittedPixels>,
        image: Option<&LoadedImage>,
    ) {
        let exif_source = image
            .filter(|image| !image.session.exif_removed)
            .map(|image| &image.session.source);
        self.exif.update(ctx, exif_source);
        self.histogram.update(ctx, source.filter(|_| self.open));
    }

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        language: Language,
        playing: bool,
        image: Option<&LoadedImage>,
        can_strip: bool,
    ) -> bool {
        if let Some(image) = image {
            ui.label(text(language, image.profile_label()));
        }
        ui.separator();
        self.histogram.draw(ui, language, playing);
        ui.separator();
        self.exif.draw(ui, language, can_strip)
    }

    pub(super) fn start_picking(&mut self) {
        self.picking = true;
        self.sample = None;
    }

    pub(super) fn picker_card(&self, ui: &mut egui::Ui, language: Language) {
        if let Some(sample) = self.sample {
            Self::sample_details(ui, language, sample);
        }
        ui.label(text(language, Key::PickerHint));
    }

    fn sample_details(ui: &mut egui::Ui, language: Language, sample: PixelSample) {
        let [r, g, b, _] = sample.rgba;
        ui.horizontal(|ui| {
            let (swatch, _) = ui.allocate_exact_size(egui::Vec2::splat(22.), egui::Sense::hover());
            ui.painter()
                .rect_filled(swatch, 3., Color32::from_rgb(r, g, b));
            ui.monospace(format!("({}, {})", sample.x, sample.y));
        });
        ui.monospace(format!("{} ({r}, {g}, {b})", text(language, Key::Rgb)));
        ui.monospace(format!("{}  {}", sample.hex_rgb(), sample.hex_rgba()));
    }

    pub(super) fn pick(
        &mut self,
        response: &egui::Response,
        transform: &ViewportTransform,
        source: CommittedPixels,
        display_size: ImageSize,
        language: Language,
        show_tooltip: bool,
    ) {
        let Some(pos) = response.hover_pos() else {
            return;
        };
        let Ok(pixels) = source.pixels() else { return };
        let Some(sample) = sample_at(pixels, transform, display_size, pos - response.rect.min)
        else {
            return;
        };
        response.ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
        if self.sample != Some(sample) {
            self.sample = Some(sample);
            response.ctx.request_repaint();
        }
        if show_tooltip {
            egui::Tooltip::for_widget(response)
                .at_pointer()
                .gap(14.)
                .show(|ui| Self::sample_details(ui, language, sample));
        }
        self.copy_on_click(response, sample, System::copy_text_to_clipboard);
    }

    fn copy_on_click(
        &mut self,
        response: &egui::Response,
        sample: PixelSample,
        copy: impl FnOnce(&str) -> std::io::Result<()> + Send + 'static,
    ) {
        let ctx = &response.ctx;
        if !response.clicked_by(egui::PointerButton::Primary) || ctx.current_pass_index() != 0 {
            return;
        }
        if self.copy.is_some() {
            self.copy_error = Some(Key::Busy);
            ctx.request_repaint();
            return;
        }
        match Task::start(ctx, Key::CopyFailed, move |cancel| {
            if cancel.is_cancelled() {
                return Err(Key::Cancelled);
            }
            copy(&sample.hex_rgb()).map_err(|_| Key::CopyFailed)
        }) {
            Ok(task) => self.copy = Some(task),
            Err(key) => {
                self.copy_error = Some(key);
                ctx.request_repaint();
            }
        }
    }

    pub(super) fn poll_copy(&mut self) -> Option<Result<(), Key>> {
        self.copy_error
            .take()
            .map(Err)
            .or_else(|| Task::poll(&mut self.copy))
    }
}

impl Drop for Inspector {
    fn drop(&mut self) {
        if let Some(task) = self.histogram.running.take() {
            task.shutdown();
        }
        if let Some(task) = self.copy.take() {
            task.shutdown();
        }
    }
}

fn sample_at(
    pixels: &RgbaBuffer,
    transform: &ViewportTransform,
    display_size: ImageSize,
    pos: egui::Vec2,
) -> Option<PixelSample> {
    let point = transform.screen_to_image(ScreenPoint {
        x: f64::from(pos.x),
        y: f64::from(pos.y),
    })?;
    let width = f64::from(display_size.width);
    let height = f64::from(display_size.height);
    if !(0.0..width).contains(&point.x) || !(0.0..height).contains(&point.y) {
        return None;
    }
    let x = (point.x * f64::from(pixels.width()) / width).floor() as u32;
    let y = (point.y * f64::from(pixels.height()) / height).floor() as u32;
    sample_pixel(pixels, x, y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::{Arc, mpsc},
        time::Instant,
    };
    use viewrs_core::{FitMode, ViewportSize};

    #[test]
    fn profile_messages_distinguish_all_five_results() {
        use ColorProfileStatus::*;
        for (status, key) in [
            (None, Key::IccNone),
            (SrgbNoop, Key::IccSrgb),
            (ConvertedToSrgb, Key::IccConverted),
            (FallbackUnsupportedSpace, Key::IccUnsupported),
            (FallbackInvalidProfile, Key::IccInvalid),
        ] {
            assert_eq!(profile_key(status), key);
        }
    }

    fn edited(rgb: u8) -> CommittedPixels {
        CommittedPixels::Edited(Arc::new(
            RgbaBuffer::new_filled(
                ImageSize {
                    width: 2,
                    height: 1,
                },
                [rgb, 0, 0, 255],
            )
            .unwrap(),
        ))
    }

    #[test]
    fn histogram_cancels_old_generation_and_accepts_only_current_pixels() {
        let ctx = egui::Context::default();
        let mut histogram = Histogram::default();
        let old = edited(22);
        let new = edited(143);
        histogram.update(&ctx, Some(old));
        let stale = histogram.running.as_ref().unwrap().token.clone();
        let first = histogram.generation;
        histogram.update(&ctx, Some(new.clone()));
        assert!(stale.is_cancelled());
        assert!(histogram.result.is_none());
        assert_ne!(first, histogram.generation);
        let current = histogram.generation;
        let until = Instant::now() + Duration::from_secs(5);
        while histogram.result.is_none() {
            assert!(Instant::now() < until);
            thread::yield_now();
            histogram.update(&ctx, Some(new.clone()));
        }
        let bins = histogram.result.as_ref().unwrap().as_ref().unwrap();
        assert_eq!(bins.r[143], 2);
        assert_eq!(bins.r[22], 0);
        assert_eq!(histogram.generation, current);
        histogram.update(&ctx, None);
        assert!(histogram.result.is_none() && histogram.source.is_none());
    }

    #[test]
    fn sample_uses_viewport_offset_zoom_and_svg_raster_ratio_and_excludes_edges() {
        let size = ImageSize {
            width: 2,
            height: 1,
        };
        let view = ViewportTransform::fit(
            size,
            ViewportSize {
                width: 12.0,
                height: 10.0,
            },
            FitMode::Contain,
            Default::default(),
        )
        .unwrap();
        let mut pixels = RgbaBuffer::new_filled(
            ImageSize {
                width: 4,
                height: 2,
            },
            [0; 4],
        )
        .unwrap();
        pixels.as_bytes_mut()[28..].copy_from_slice(&[42, 11, 255, 7]);
        let sample = |x, y| sample_at(&pixels, &view, size, egui::vec2(x, y));
        assert_eq!(
            sample(11.9, 7.9),
            Some(PixelSample {
                x: 3,
                y: 1,
                rgba: [42, 11, 255, 7]
            })
        );
        assert_eq!(sample(0.0, 2.0).unwrap().x, 0);
        assert_eq!(sample(-0.1, 2.0), None);
        assert_eq!(sample(12.0, 2.0), None);
        assert_eq!(sample(0.0, 1.9), None);
        assert_eq!(sample(0.0, 8.0), None);
        assert_eq!(sample(f32::NAN, 4.0), None);
    }

    #[test]
    fn collapsed_picker_shows_the_current_pixel_immediately_inside_a_small_window() {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320., 240.));
        let size = ImageSize {
            width: 320,
            height: 160,
        };
        let transform = ViewportTransform::fit(
            size,
            ViewportSize {
                width: 320.,
                height: 240.,
            },
            FitMode::Contain,
            Default::default(),
        )
        .unwrap();
        let mut inspector = Inspector::default();
        inspector.start_picking();
        let mut frame = |x, show_tooltip| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events: vec![egui::Event::PointerMoved(egui::pos2(x, 120.))],
                    ..Default::default()
                },
                |ui| {
                    let response = ui.allocate_rect(screen, egui::Sense::click_and_drag());
                    inspector.pick(
                        &response,
                        &transform,
                        edited(42),
                        size,
                        Language::EnUs,
                        show_tooltip,
                    );
                },
            );
            output.textures_delta.clear();
            output
                .shapes
                .into_iter()
                .filter_map(|shape| {
                    if let egui::Shape::Text(t) = shape.shape {
                        assert!(screen.contains_rect(t.visual_bounding_rect()));
                        Some(t.galley.text().to_owned())
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
        };
        frame(10., false);
        frame(10., true);
        let left = frame(10., true);
        assert!(left.iter().any(|t| t == "(0, 0)"), "{left:?}");
        assert!(left.iter().any(|t| t.contains("(42, 0, 0)")));
        assert!(left.iter().any(|t| t.contains("#2A0000FF")));
        assert!(frame(310., true).iter().any(|t| t == "(1, 0)"));
        assert!(frame(310., false).is_empty());
    }

    #[test]
    fn copy_runs_off_ui_thread_sends_rgb_only_and_reports_error() {
        let mut inspector = Inspector::default();
        let ctx = egui::Context::default();
        let sample = PixelSample {
            x: 0,
            y: 0,
            rgba: [42, 11, 255, 7],
        };
        let (send, receive) = mpsc::channel();
        let pos = egui::pos2(30.0, 30.0);
        let click = |button| {
            let pointer = |pressed| egui::Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: Default::default(),
            };
            vec![
                egui::Event::PointerMoved(pos),
                pointer(true),
                pointer(false),
            ]
        };
        for events in [
            vec![],
            click(egui::PointerButton::Secondary),
            click(egui::PointerButton::Primary),
        ] {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    let (_, response) = ui.allocate_exact_size(
                        egui::Vec2::splat(100.0),
                        egui::Sense::click_and_drag(),
                    );
                    let send = send.clone();
                    inspector.copy_on_click(&response, sample, move |hex| {
                        send.send((thread::current().id(), hex.to_owned())).unwrap();
                        Err(std::io::ErrorKind::Unsupported.into())
                    });
                },
            );
            output.textures_delta.clear();
        }
        assert!(inspector.copy_error.is_none());
        let (id, hex) = receive.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_ne!(id, thread::current().id());
        assert_eq!(hex, "#2A0BFF");
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(result) = inspector.poll_copy() {
                assert_eq!(result, Err(Key::CopyFailed));
                break;
            }
            assert!(Instant::now() < until);
            thread::yield_now();
        }
    }
}
