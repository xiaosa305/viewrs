use eframe::egui;
use viewrs_core::{ImageSize, Language};
use viewrs_edit::ResampleFilter;

use super::EditRequest;
use crate::i18n::{Key, text};

pub(super) struct Resize {
    width: String,
    height: String,
    locked: bool,
    filter: ResampleFilter,
}

impl Resize {
    pub fn new(size: ImageSize) -> Self {
        Self {
            width: size.width.to_string(),
            height: size.height.to_string(),
            locked: true,
            filter: ResampleFilter::Lanczos3,
        }
    }

    fn target(&self, limit: u32) -> Option<ImageSize> {
        let width = self.width.parse::<u32>().ok()?;
        let height = self.height.parse::<u32>().ok()?;
        ((1..=limit).contains(&width) && (1..=limit).contains(&height))
            .then_some(ImageSize { width, height })
    }

    fn sync(&mut self, size: ImageSize, width_changed: bool) {
        let (input, output, from, to) = if width_changed {
            (&self.width, &mut self.height, size.width, size.height)
        } else {
            (&self.height, &mut self.width, size.height, size.width)
        };
        if let Ok(value) = input.parse::<u32>() {
            let scaled = f64::from(value) * f64::from(to) / f64::from(from);
            *output = (scaled.round() as u64).max(1).to_string();
        }
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        lang: Language,
        size: ImageSize,
        limit: u32,
    ) -> (bool, Option<EditRequest>) {
        use ResampleFilter::*;
        let label = |key| text(lang, key);
        let mut close = false;
        let mut request = None;
        let modal = egui::Modal::new(egui::Id::unique("resize")).show(ctx, |ui| {
            ui.set_width(246.0);
            ui.heading(label(Key::Resize));
            egui::Grid::new("dimensions").show(ui, |ui| {
                for width in [true, false] {
                    let (key, value) = if width {
                        (Key::PixelWidth, &mut self.width)
                    } else {
                        (Key::PixelHeight, &mut self.height)
                    };
                    let name = ui.label(label(key));
                    let response = ui
                        .add(
                            egui::TextEdit::singleline(value)
                                .desired_width(90.0)
                                .char_limit(10),
                        )
                        .labelled_by(name.id);
                    if response.changed() && self.locked {
                        self.sync(size, width);
                    }
                    ui.end_row();
                }
            });
            if ui
                .checkbox(&mut self.locked, label(Key::LockRatio))
                .changed()
                && self.locked
            {
                self.sync(size, true);
            }
            ui.horizontal_wrapped(|ui| {
                for (filter, key) in [
                    (Nearest, Key::Nearest),
                    (Bilinear, Key::Bilinear),
                    (Bicubic, Key::Bicubic),
                    (Lanczos3, Key::Lanczos3),
                ] {
                    ui.selectable_value(&mut self.filter, filter, label(key));
                }
            });
            let target = self.target(limit);
            if target.is_none() {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    format!("{} (1-{limit})", label(Key::InvalidSize)),
                );
            }
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        target.is_some_and(|to| to != size),
                        egui::Button::new(label(Key::Apply)),
                    )
                    .clicked()
                {
                    request = target.map(|to| EditRequest::Resize(to, self.filter));
                }
                close = ui.button(label(Key::Cancel)).clicked();
            });
        });
        (close || request.is_some() || modal.should_close(), request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aspect_lock_rounds_both_ways_and_rejects_invalid_texture_sizes() {
        let size = ImageSize {
            width: 640,
            height: 480,
        };
        let mut resize = Resize::new(size);
        resize.width = "101".into();
        resize.sync(size, true);
        assert_eq!(
            resize.target(101),
            Some(ImageSize {
                width: 101,
                height: 76
            })
        );
        resize.height = "150".into();
        resize.sync(size, false);
        assert_eq!(resize.width, "200");
        assert_eq!(resize.target(199), None);
        for value in ["0", "", "-1", "1.5", "4294967296"] {
            resize.width = value.into();
            assert_eq!(resize.target(4096), None);
        }
    }
}
