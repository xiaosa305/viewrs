use std::sync::Arc;

use eframe::egui;
use viewrs_codec::parse_exif_summary;
use viewrs_core::{CancelToken, Language};

use super::{Snapshot, Task};
use crate::i18n::{Key, text};

struct Metadata {
    fields: Vec<(Key, String)>,
    rows: Vec<String>,
}

fn parse(source: &Snapshot, cancel: &CancelToken) -> Result<Metadata, Key> {
    if cancel.is_cancelled() {
        return Err(Key::Cancelled);
    }
    let summary = parse_exif_summary(source.raw_exif().ok_or(Key::ExifMissing)?)
        .map_err(|_| Key::ExifInvalid)?;
    if cancel.is_cancelled() {
        return Err(Key::Cancelled);
    }

    let fields = [
        (Key::ExifMake, summary.make),
        (Key::ExifModel, summary.model),
        (Key::ExifDate, summary.date_time),
        (
            Key::ExifExposure,
            summary.exposure_time.map(|v| v.to_string()),
        ),
        (Key::ExifAperture, summary.f_number.map(|v| v.to_string())),
        (Key::ExifIso, summary.iso.map(|v| v.to_string())),
        (Key::ExifFocal, summary.focal_length.map(|v| v.to_string())),
        (Key::ExifLens, summary.lens_model),
        (
            Key::ExifOrientation,
            summary.orientation.map(|v| v.to_exif_value().to_string()),
        ),
        (
            Key::ExifGps,
            summary.gps.map(|(lat, lon)| format!("{lat:.6}, {lon:.6}")),
        ),
    ]
    .into_iter()
    .filter_map(|(key, value)| value.map(|value| (key, value)))
    .collect();

    // Bound text layout for long binary fields without losing their contents.
    let mut rows = Vec::with_capacity(summary.entries.len());
    for entry in summary.entries {
        let mut rest = entry.value.as_str();
        let mut first = true;
        loop {
            if cancel.is_cancelled() {
                return Err(Key::Cancelled);
            }
            let (part, tail) = rest.split_at(rest.floor_char_boundary(128));
            if first {
                rows.push(format!("{}  {part}", entry.tag));
                first = false;
            } else {
                rows.push(part.to_owned());
            }
            if tail.is_empty() {
                break;
            }
            rest = tail;
        }
    }
    Ok(Metadata { fields, rows })
}

#[derive(Default)]
pub(super) struct ExifPanel {
    source: Option<Arc<Snapshot>>,
    running: Option<Task<Metadata>>,
    result: Option<Result<Metadata, Key>>,
}

impl ExifPanel {
    pub(super) fn update(&mut self, ctx: &egui::Context, source: Option<&Arc<Snapshot>>) {
        let source = source.filter(|snapshot| snapshot.raw_exif().is_some());
        let changed = match (self.source.as_ref(), source) {
            (None, None) => false,
            (Some(old), Some(new)) => !Arc::ptr_eq(&old.media, &new.media),
            _ => true,
        };
        if changed {
            if let Some(task) = &self.running {
                task.token.cancel();
            }
            self.source = source.cloned();
            self.result = None;
        }
        // A completed parse can still belong to the previous media.
        let cancelled = self
            .running
            .as_ref()
            .is_some_and(|task| task.token.is_cancelled());
        if let Some(result) = Task::poll(&mut self.running)
            && !cancelled
        {
            self.result = Some(result);
        }
        if self.result.is_some() || self.running.is_some() {
            return;
        }
        if let Some(source) = self.source.clone() {
            match Task::start(ctx, Key::ExifReadFailed, move |cancel| {
                parse(&source, cancel)
            }) {
                Ok(task) => self.running = Some(task),
                Err(error) => self.result = Some(Err(error)),
            }
        }
    }

    pub(super) fn draw(&self, ui: &mut egui::Ui, language: Language, can_strip: bool) -> bool {
        let label = |key| text(language, key);
        ui.strong(label(Key::ExifTitle));
        if self.source.is_none() {
            ui.label(label(Key::ExifMissing));
            return false;
        }
        let strip = ui
            .add_enabled(can_strip, egui::Button::new(label(Key::StripExif)).wrap())
            .clicked();
        match &self.result {
            None => {
                ui.label(label(Key::ExifLoading));
            }
            Some(Err(error)) => {
                ui.label(label(*error));
            }
            Some(Ok(data)) => {
                for (key, value) in &data.fields {
                    ui.weak(label(*key));
                    let preview = &value[..value.floor_char_boundary(256)];
                    ui.add(egui::Label::new(preview).truncate());
                }
                ui.collapsing(label(Key::ExifEntries), |ui| {
                    let row_height = ui.text_style_height(&egui::TextStyle::Body);
                    egui::ScrollArea::vertical()
                        .max_height(230.0)
                        .min_scrolled_height(40.0)
                        .show_rows(ui, row_height, data.rows.len(), |ui, range| {
                            for row in &data.rows[range] {
                                ui.add(egui::Label::new(row.as_str()).truncate());
                            }
                        });
                });
            }
        }
        strip
    }
}

impl Drop for ExifPanel {
    fn drop(&mut self) {
        if let Some(task) = self.running.take() {
            task.shutdown();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use viewrs_codec::{AnimationFrame, DecodedAnimation, DecodedMedia, ImageFormat, LoopCount};
    use viewrs_core::{ImageSize, RgbaBuffer};

    const TIFF: &[u8] = b"II\x2a\0\x08\0\0\0\x02\0\
        \x0f\x01\x02\0\x04\0\0\0ABC\0\
        \x12\x01\x03\0\x01\0\0\0\x06\0\0\0\
        \0\0\0\0";

    fn source(raw: Option<&[u8]>) -> Arc<Snapshot> {
        let frames = (0..2)
            .map(|_| AnimationFrame {
                buffer: RgbaBuffer::new_filled(
                    ImageSize {
                        width: 1,
                        height: 1,
                    },
                    [0; 4],
                )
                .unwrap(),
                delay_ms: 100,
            })
            .collect();
        let media = DecodedMedia::Animated(DecodedAnimation {
            icc_status: viewrs_codec::ColorProfileStatus::None,
            frames,
            loop_count: LoopCount::Infinite,
            format: ImageFormat::WebP,
            raw_exif: raw.map(<[u8]>::to_vec),
        });
        Arc::new(Snapshot::new(Arc::new(media), 0, None).unwrap())
    }

    fn finish(panel: &mut ExifPanel, ctx: &egui::Context, source: &Arc<Snapshot>) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            panel.update(ctx, Some(source));
            if panel.result.is_some() {
                return;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
    }

    fn labels(panel: &ExifPanel, ctx: &egui::Context) -> Vec<String> {
        let mut output = ctx.run_ui(Default::default(), |ui| {
            panel.draw(ui, Language::EnUs, true);
        });
        output.textures_delta.clear();
        output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn displays_async_summary_in_order_and_reuses_across_animation_frames() {
        let ctx = egui::Context::default();
        let first = source(Some(TIFF));
        let mut panel = ExifPanel::default();
        panel.update(&ctx, Some(&first));
        assert!(panel.running.is_some());
        finish(&mut panel, &ctx, &first);
        let second = Arc::new(Snapshot::new(first.media.clone(), 1, None).unwrap());
        panel.update(&ctx, Some(&second));
        assert!(panel.running.is_none());
        let data = panel.result.as_ref().unwrap().as_ref().unwrap();
        assert_eq!(
            data.fields,
            [
                (Key::ExifMake, "ABC".into()),
                (Key::ExifOrientation, "6".into())
            ]
        );
        assert!(data.rows[0].starts_with("Make "));
        assert!(data.rows[1].starts_with("Orientation "));
        let strings = labels(&panel, &ctx);
        assert!(strings.iter().any(|s| s == "ABC"));
        assert!(
            strings
                .iter()
                .any(|s| s == text(Language::EnUs, Key::StripExif))
        );
    }

    #[test]
    fn invalid_exif_can_still_be_removed_and_missing_exif_has_no_button() {
        let ctx = egui::Context::default();
        let mut panel = ExifPanel::default();
        let invalid = source(Some(b"invalid"));
        finish(&mut panel, &ctx, &invalid);
        let visible =
            |strings: &[String], key| strings.iter().any(|s| s == text(Language::EnUs, key));
        let strings = labels(&panel, &ctx);
        assert!(visible(&strings, Key::ExifInvalid));
        assert!(visible(&strings, Key::StripExif));
        panel.update(&ctx, Some(&source(None)));
        let strings = labels(&panel, &ctx);
        assert!(visible(&strings, Key::ExifMissing));
        assert!(!visible(&strings, Key::StripExif));
    }

    #[test]
    fn switching_or_removing_metadata_discards_pending_results() {
        let ctx = egui::Context::default();
        let mut panel = ExifPanel::default();
        let first = source(Some(TIFF));
        panel.update(&ctx, Some(&first));
        let token = panel.running.as_ref().unwrap().token.clone();
        let second = source(Some(b"invalid"));
        finish(&mut panel, &ctx, &second);
        assert!(token.is_cancelled());
        assert!(matches!(panel.result, Some(Err(Key::ExifInvalid))));
        panel.update(&ctx, Some(&first));
        let token = panel.running.as_ref().unwrap().token.clone();
        panel.update(&ctx, None);
        assert!(token.is_cancelled());
        assert!(panel.source.is_none() && panel.result.is_none());
    }
}
