use crate::ui::{theme::GlassTheme, widgets::delayed_tooltip};
mod target;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use eframe::egui;
use viewrs_codec::{
    AlphaFlattenColor, ExifPolicy, ExifWriteStatus, ExportFormat, ExportOptions, ImageFormat,
};
use viewrs_core::Language;

use crate::i18n::{Key, text};
pub(super) use target::{ExportRequest, check_target};

pub(super) fn exif_message(status: ExifWriteStatus) -> Key {
    match status {
        ExifWriteStatus::Stripped => Key::ExifStripped,
        ExifWriteStatus::PreservedNormalized => Key::ExifPreserved,
        ExifWriteStatus::SkippedUnsupportedFormat => Key::ExifUnsupported,
        ExifWriteStatus::FallbackStrippedMalformed => Key::ExifMalformed,
        ExifWriteStatus::FallbackStrippedTooLarge => Key::ExifTooLarge,
        ExifWriteStatus::NoSourceExif => Key::ExifAbsent,
    }
}

const FORMATS: [(ImageFormat, &str, Key); 7] = [
    (ImageFormat::Png, "png", Key::Png),
    (ImageFormat::Jpeg, "jpg", Key::Jpeg),
    (ImageFormat::WebP, "webp", Key::WebPLossless),
    (ImageFormat::Bmp, "bmp", Key::Bmp),
    (ImageFormat::Tiff, "tiff", Key::Tiff),
    (ImageFormat::Qoi, "qoi", Key::Qoi),
    (ImageFormat::Tga, "tga", Key::Tga),
];

fn matches_format(path: &Path, format: ImageFormat) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .and_then(ImageFormat::from_extension)
        == Some(format)
}

pub(super) enum ExportAction {
    Cancel,
    Pick {
        suggested: PathBuf,
        extension: &'static str,
    },
    Write(ExportRequest),
}

pub(super) struct Encoding {
    format: usize,
    quality: u8,
    black: bool,
    preserve: bool,
}

impl Encoding {
    pub(super) fn new(source: ImageFormat) -> Self {
        let format = FORMATS
            .iter()
            .position(|&(candidate, _, _)| candidate == source)
            .unwrap_or(0);
        Self {
            format,
            quality: 90,
            black: false,
            preserve: false,
        }
    }

    pub(super) fn extension(&self) -> &'static str {
        FORMATS[self.format].1
    }

    pub(super) fn options(&self, strip_only: bool) -> ExportOptions {
        let format = match FORMATS[self.format].0 {
            ImageFormat::Jpeg => ExportFormat::Jpeg {
                quality: self.quality,
            },
            ImageFormat::WebP => ExportFormat::WebPLossless,
            ImageFormat::Bmp => ExportFormat::Bmp,
            ImageFormat::Tiff => ExportFormat::Tiff,
            ImageFormat::Qoi => ExportFormat::Qoi,
            ImageFormat::Tga => ExportFormat::Tga,
            _ => ExportFormat::Png,
        };
        let flatten = self.black && matches!(format, ExportFormat::Jpeg { .. } | ExportFormat::Bmp);
        ExportOptions {
            format,
            exif_policy: if self.preserve && !strip_only {
                ExifPolicy::PreserveNormalized
            } else {
                ExifPolicy::Strip
            },
            alpha_flatten: AlphaFlattenColor(if flatten { [0; 3] } else { [255; 3] }),
            raw_exif: None,
        }
    }

    pub(super) fn controls(
        &mut self,
        ui: &mut egui::Ui,
        lang: Language,
        animated: bool,
        strip_only: bool,
    ) -> bool {
        let label = |key| text(lang, key);
        let previous = self.format;
        ui.horizontal_wrapped(|ui| {
            ui.label(label(Key::ExportFormat));
            for (i, &(_, _, key)) in FORMATS.iter().enumerate() {
                ui.selectable_value(&mut self.format, i, label(key));
            }
        });
        let format = FORMATS[self.format].0;
        if format == ImageFormat::Jpeg {
            ui.add(egui::Slider::new(&mut self.quality, 1..=100).text(label(Key::Quality)));
        }
        if matches!(format, ImageFormat::Bmp | ImageFormat::Jpeg) {
            ui.horizontal_wrapped(|ui| {
                ui.label(label(Key::Flatten));
                ui.selectable_value(&mut self.black, false, label(Key::White));
                ui.selectable_value(&mut self.black, true, label(Key::Black));
            });
        }
        if animated {
            ui.label(label(Key::CurrentFrameOnly));
        }
        if strip_only {
            ui.label(label(Key::ExportNoExif));
        } else {
            ui.checkbox(&mut self.preserve, label(Key::PreserveExif));
        }

        previous != self.format
    }
}

pub(super) struct ExportDialog {
    source: PathBuf,
    path: PathBuf,
    encoding: Encoding,
    confirmation: Option<ExportRequest>,
    focus_cancel: bool,
    pub animated: bool,
    pub strip_only: bool,
}

impl ExportDialog {
    pub fn new(source: &Path, format: ImageFormat) -> Self {
        let encoding = Encoding::new(format);
        let mut name = source.file_stem().unwrap_or_default().to_owned();
        name.push("-edited.");
        name.push(encoding.extension());
        Self {
            source: source.to_owned(),
            path: source.with_file_name(name),
            encoding,
            confirmation: None,
            focus_cancel: false,
            animated: false,
            strip_only: false,
        }
    }

    fn options(&self) -> ExportOptions {
        self.encoding.options(self.strip_only)
    }

    fn sync_extension(&mut self) {
        self.path.set_extension(self.encoding.extension());
    }

    pub fn picked(&mut self, path: Option<PathBuf>) {
        if let Some(mut path) = path {
            if path.extension().is_none() {
                path.set_extension(self.encoding.extension());
            }
            self.path = path;
        }
    }

    pub fn confirm(&mut self, request: ExportRequest) {
        self.confirmation = Some(request);
        self.focus_cancel = true;
    }

    fn overwrite(&mut self, ctx: &egui::Context, lang: Language) -> Option<ExportAction> {
        let request = self.confirmation.as_ref()?;
        let label = |key| text(lang, key);
        let first = std::mem::take(&mut self.focus_cancel);
        let mut accept = false;
        let mut cancel = false;
        let modal = egui::Modal::new(egui::Id::unique("export-overwrite")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 40.0).clamp(160.0, 420.0));
            ui.heading(label(if request.original {
                Key::ReplaceOriginal
            } else {
                Key::ReplaceExisting
            }));
            egui::ScrollArea::vertical()
                .max_height(54.0)
                .show(ui, |ui| {
                    ui.label(request.path.display().to_string());
                });
            ui.horizontal(|ui| {
                let button = ui.button(label(Key::Cancel));
                if first {
                    button.request_focus();
                }
                cancel = button.clicked();
                accept = ui.button(label(Key::Replace)).clicked();
            });
        });
        if cancel || modal.should_close() {
            self.confirmation = None;
        } else if !first && accept && ctx.current_pass_index() == 0 {
            let mut request = self.confirmation.take()?;
            request.approve();
            return Some(ExportAction::Write(request));
        }
        None
    }

    pub fn show(&mut self, ctx: &egui::Context, lang: Language) -> Option<ExportAction> {
        if self.confirmation.is_some() {
            return self.overwrite(ctx, lang);
        }
        let label = |key| text(lang, key);
        let mut action = None;
        let modal = egui::Modal::new(egui::Id::unique("export-settings")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 40.0).clamp(160.0, 500.0));
            ui.heading(label(Key::SaveAs));
            egui::ScrollArea::vertical()
                .max_height((ctx.content_rect().height() - 104.0).max(72.0))
                .show(ui, |ui| {
                    if self
                        .encoding
                        .controls(ui, lang, self.animated, self.strip_only)
                    {
                        self.sync_extension();
                    }
                    let (format, extension, _) = FORMATS[self.encoding.format];
                    let name = ui.label(label(Key::Destination));
                    let mut path = self.path.to_string_lossy().into_owned();
                    let destination = ui
                        .add(egui::TextEdit::singleline(&mut path).desired_width(f32::INFINITY))
                        .labelled_by(name.id);
                    delayed_tooltip(&destination, &GlassTheme::from_ui(ui), &path, None);
                    if destination.changed() {
                        self.path = path.into();
                    }
                    if !matches_format(&self.path, format) {
                        ui.colored_label(
                            ui.visuals().error_fg_color,
                            label(Key::ExtensionMismatch),
                        );
                    }
                    ui.horizontal_wrapped(|ui| {
                        if ui.button(label(Key::PickPath)).clicked() {
                            action = Some(ExportAction::Pick {
                                suggested: self.path.clone(),
                                extension,
                            });
                        }
                        if ui
                            .add_enabled(
                                !self.animated && matches_format(&self.source, format),
                                egui::Button::new(label(Key::OverwriteSource)),
                            )
                            .clicked()
                        {
                            action = Some(ExportAction::Write(ExportRequest::new(
                                self.source.clone(),
                                self.options(),
                            )));
                        }
                    });
                });
            ui.horizontal(|ui| {
                let valid = matches_format(&self.path, FORMATS[self.encoding.format].0);
                if ui
                    .add_enabled(valid, egui::Button::new(label(Key::Export)))
                    .clicked()
                {
                    action = Some(ExportAction::Write(ExportRequest::new(
                        self.path.clone(),
                        self.options(),
                    )));
                }
                if ui.button(label(Key::Cancel)).clicked() {
                    action = Some(ExportAction::Cancel);
                }
            });
        });
        if modal.should_close() {
            Some(ExportAction::Cancel)
        } else if ctx.current_pass_index() == 0 {
            action
        } else {
            None
        }
    }
}
