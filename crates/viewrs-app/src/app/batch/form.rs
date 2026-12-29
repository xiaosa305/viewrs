use super::{
    Key, Language, Viewrs, body_height, dialog_width, egui, path_list, text,
    worker::{Job, Watermark},
};
use crate::{app::export::Encoding, platform::annotation_fonts};
use std::path::PathBuf;
use viewrs_codec::{DecodeLimits, ImageFormat};
use viewrs_core::{
    BatchConflictPolicy, BatchJobSpec, BatchResizeSpec, ImageSize, WatermarkAnchor, WatermarkSpec,
};
use viewrs_edit::ResampleFilter;

pub(super) enum Action {
    None,
    Close,
    Start,
    Folder(Option<PathBuf>),
    Image,
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Source {
    Folder,
    List,
    Single,
}

#[derive(PartialEq, Eq)]
enum Mark {
    None,
    Text,
    Image,
}

pub(super) struct Form {
    source: Source,
    encoding: Encoding,
    resize: Option<BatchResizeSpec>,
    filter: ResampleFilter,
    mark: Mark,
    content: String,
    font_size: u32,
    black: bool,
    size: ImageSize,
    placement: WatermarkSpec,
    pub(super) image: Option<PathBuf>,
    pub(super) folder: Option<PathBuf>,
    conflict: BatchConflictPolicy,
}

impl Source {
    fn paths(self, app: &Viewrs) -> &[PathBuf] {
        let Some(image) = &app.viewer.current_image else {
            return &[];
        };
        let directory = match self {
            Self::Folder => image.unfiltered.as_ref().or(image.directory.as_ref()),
            Self::List => image.directory.as_ref(),
            Self::Single => {
                if !app.showing_gallery() {
                    return std::slice::from_ref(&image.path);
                }
                return app
                    .gallery
                    .selected
                    .and_then(|index| image.directory.as_ref()?.entries().get(index))
                    .map(std::slice::from_ref)
                    .unwrap_or_default();
            }
        };
        directory.map(|dir| dir.entries()).unwrap_or_default()
    }
}

impl Form {
    pub(super) fn new(app: &Viewrs) -> Self {
        let source = if !Source::List.paths(app).is_empty() {
            Source::List
        } else if !Source::Single.paths(app).is_empty() {
            Source::Single
        } else {
            Source::List
        };
        Self {
            source,
            encoding: Encoding::new(ImageFormat::Png),
            resize: None,
            filter: ResampleFilter::Lanczos3,
            mark: Mark::None,
            content: String::new(),
            font_size: 32,
            black: false,
            size: ImageSize {
                width: 256,
                height: 48,
            },
            placement: WatermarkSpec {
                anchor: WatermarkAnchor::BottomRight,
                margin: 16,
                opacity: 0.8,
            },
            image: None,
            folder: None,
            conflict: BatchConflictPolicy::default(),
        }
    }

    fn output(&self, paths: &[PathBuf]) -> Option<PathBuf> {
        self.folder
            .clone()
            .or_else(|| Some(paths.first()?.parent()?.join("viewrs-output")))
    }

    pub(super) fn job(&self, ctx: &egui::Context, app: &Viewrs) -> Result<Job, Key> {
        let paths = self.source.paths(app);
        if paths.is_empty() {
            return Err(Key::NoImages);
        }
        let watermark = match self.mark {
            Mark::None => None,
            Mark::Text if self.content.trim().is_empty() => return Err(Key::BatchWatermarkFailed),
            Mark::Text => Some(Watermark::Text {
                text: self.content.clone(),
                font_size: self.font_size.into(),
                size: self.size,
                color: if self.black { [0, 0, 0, 255] } else { [255; 4] },
            }),
            Mark::Image => Some(Watermark::Image(
                self.image.clone().ok_or(Key::BatchWatermarkFailed)?,
            )),
        };
        Ok(Job {
            spec: BatchJobSpec {
                output_dir: Some(self.output(paths).ok_or(Key::InvalidPath)?),
                conflict: self.conflict,
                resize: self.resize,
                watermark: watermark.as_ref().map(|_| self.placement),
            },
            inputs: paths.to_vec(),
            open_paths: app
                .viewer
                .tabs
                .entries()
                .iter()
                .map(|tab| tab.path.clone())
                .collect(),
            watermark,
            options: self.encoding.options(false),
            extension: self.encoding.extension(),
            filter: self.filter,
            fonts: annotation_fonts(ctx).raster.clone(),
            icc_enabled: app.config.icc_enabled,
        })
    }

    pub(super) fn show(&mut self, ctx: &egui::Context, app: &Viewrs, error: Option<Key>) -> Action {
        let lang = app.language();
        let label = |key| text(lang, key);
        let mut action = Action::None;
        let modal = egui::Modal::new(egui::Id::unique("batch-settings")).show(ctx, |ui| {
            dialog_width(ui);
            ui.horizontal(|ui| {
                ui.heading(label(Key::Batch));
                ui.label(format!(
                    "{}  {}",
                    label(Key::BatchTotal),
                    self.source.paths(app).len()
                ));
            });
            let height = body_height(ctx) - if error.is_some() { 42. } else { 0. };
            egui::ScrollArea::vertical()
                .max_height(height)
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for (source, key) in [
                            (Source::Folder, Key::BatchDirectory),
                            (
                                Source::List,
                                if app.star_filter() {
                                    Key::StarsOnly
                                } else {
                                    Key::BatchFiltered
                                },
                            ),
                            (
                                Source::Single,
                                if app.showing_gallery() {
                                    Key::BatchSelected
                                } else {
                                    Key::BatchSingle
                                },
                            ),
                        ] {
                            ui.add_enabled_ui(!source.paths(app).is_empty(), |ui| {
                                ui.selectable_value(&mut self.source, source, label(key));
                            });
                        }
                    });
                    let paths = self.source.paths(app);
                    ui.collapsing(label(Key::BatchPreview), |ui| path_list(ui, paths, 108.));
                    ui.label(label(Key::BatchDisk));
                    ui.separator();
                    self.encoding.controls(ui, lang, false, false);
                    ui.separator();
                    self.resize_controls(ui, lang);
                    ui.separator();
                    if self.watermark_controls(ui, lang) {
                        action = Action::Image;
                    }
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(label(Key::BatchOutput));
                        if ui.button(label(Key::BatchPickFolder)).clicked() {
                            action = Action::Folder(
                                self.folder
                                    .clone()
                                    .or_else(|| Some(paths.first()?.parent()?.to_owned())),
                            );
                        }
                        if self.folder.is_some() && ui.button(label(Key::Reset)).clicked() {
                            self.folder = None;
                        }
                    });
                    if let Some(path) = self.output(paths) {
                        ui.label(path.to_string_lossy());
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label(label(Key::BatchConflict));
                        for (policy, key) in [
                            (BatchConflictPolicy::RenameSuffix, Key::BatchSuffix),
                            (BatchConflictPolicy::Skip, Key::BatchSkip),
                            (BatchConflictPolicy::Overwrite, Key::BatchOverwrite),
                        ] {
                            ui.selectable_value(&mut self.conflict, policy, label(key));
                        }
                    });
                });
            if let Some(error) = error {
                egui::ScrollArea::vertical()
                    .id_salt("batch-error")
                    .max_height(38.)
                    .show(ui, |ui| {
                        ui.colored_label(ui.visuals().error_fg_color, label(error));
                    });
            }
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        !self.source.paths(app).is_empty(),
                        egui::Button::new(label(Key::BatchStart)),
                    )
                    .clicked()
                {
                    action = Action::Start;
                }
                if ui.button(label(Key::Cancel)).clicked() {
                    action = Action::Close;
                }
            });
        });
        if modal.should_close() {
            Action::Close
        } else if ctx.current_pass_index() == 0 {
            action
        } else {
            Action::None
        }
    }

    fn resize_controls(&mut self, ui: &mut egui::Ui, lang: Language) {
        use BatchResizeSpec::*;
        use ResampleFilter::*;
        let label = |key| text(lang, key);
        ui.horizontal_wrapped(|ui| {
            ui.strong(label(Key::Resize));
            if ui
                .selectable_label(self.resize.is_none(), label(Key::BatchOriginalSize))
                .clicked()
            {
                self.resize = None;
            }
            if ui
                .selectable_label(
                    matches!(self.resize, Some(MaxEdge(_))),
                    label(Key::BatchMaxEdge),
                )
                .clicked()
                && !matches!(self.resize, Some(MaxEdge(_)))
            {
                self.resize = Some(MaxEdge(1920));
            }
            if ui
                .selectable_label(
                    matches!(self.resize, Some(Fixed { .. })),
                    label(Key::BatchFixed),
                )
                .clicked()
                && !matches!(self.resize, Some(Fixed { .. }))
            {
                self.resize = Some(Fixed {
                    width: 1920,
                    height: 1080,
                    keep_aspect: true,
                });
            }
        });
        let Some(resize) = &mut self.resize else {
            return;
        };
        let limits = DecodeLimits::default();
        ui.horizontal_wrapped(|ui| match resize {
            MaxEdge(edge) => number(
                ui,
                label(Key::BatchEdge),
                edge,
                limits.max_width.min(limits.max_height),
            ),
            Fixed {
                width,
                height,
                keep_aspect,
            } => {
                number(ui, label(Key::PixelWidth), width, limits.max_width);
                number(ui, label(Key::PixelHeight), height, limits.max_height);
                ui.checkbox(keep_aspect, label(Key::LockRatio));
            }
        });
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
    }

    fn watermark_controls(&mut self, ui: &mut egui::Ui, lang: Language) -> bool {
        use WatermarkAnchor::*;
        let label = |key| text(lang, key);
        ui.horizontal_wrapped(|ui| {
            ui.strong(label(Key::BatchWatermark));
            for (mark, key) in [
                (Mark::None, Key::BatchNone),
                (Mark::Text, Key::BatchText),
                (Mark::Image, Key::BatchImage),
            ] {
                ui.selectable_value(&mut self.mark, mark, label(key));
            }
        });
        let mut pick = false;
        match self.mark {
            Mark::None => return false,
            Mark::Text => {
                let name = ui.label(label(Key::TextBox));
                ui.add(egui::TextEdit::singleline(&mut self.content).desired_width(f32::INFINITY))
                    .labelled_by(name.id);
                ui.horizontal_wrapped(|ui| {
                    number(ui, label(Key::FontSize), &mut self.font_size, 4096);
                    ui.selectable_value(&mut self.black, false, label(Key::White));
                    ui.selectable_value(&mut self.black, true, label(Key::Black));
                });
                ui.horizontal_wrapped(|ui| {
                    number(ui, label(Key::PixelWidth), &mut self.size.width, 4096);
                    number(ui, label(Key::PixelHeight), &mut self.size.height, 4096);
                });
            }
            Mark::Image => {
                pick = ui.button(label(Key::BatchPickImage)).clicked();
                if let Some(path) = &self.image {
                    ui.label(path.to_string_lossy());
                }
            }
        }
        egui::Grid::new("batch-position").show(ui, |ui| {
            for row in [
                [
                    (TopLeft, Key::BatchTopLeft),
                    (TopCenter, Key::BatchTopCenter),
                    (TopRight, Key::BatchTopRight),
                ],
                [
                    (CenterLeft, Key::BatchCenterLeft),
                    (Center, Key::BatchCenter),
                    (CenterRight, Key::BatchCenterRight),
                ],
                [
                    (BottomLeft, Key::BatchBottomLeft),
                    (BottomCenter, Key::BatchBottomCenter),
                    (BottomRight, Key::BatchBottomRight),
                ],
            ] {
                for (anchor, key) in row {
                    ui.selectable_value(&mut self.placement.anchor, anchor, label(key));
                }
                ui.end_row();
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.placement.anchor, Tile, label(Key::BatchTile));
            let name = ui.label(label(Key::BatchMargin));
            ui.add(
                egui::DragValue::new(&mut self.placement.margin)
                    .range(0..=DecodeLimits::default().max_width),
            )
            .labelled_by(name.id);
        });
        let mut opacity = (self.placement.opacity * 100.).round() as u32;
        if ui
            .add(
                egui::Slider::new(&mut opacity, 1..=100)
                    .text(label(Key::Opacity))
                    .suffix("%"),
            )
            .changed()
        {
            self.placement.opacity = opacity as f32 / 100.;
        }
        pick
    }
}

fn number(ui: &mut egui::Ui, label: &str, value: &mut u32, max: u32) {
    let name = ui.label(label);
    ui.add(egui::DragValue::new(value).range(1..=max))
        .labelled_by(name.id);
}
