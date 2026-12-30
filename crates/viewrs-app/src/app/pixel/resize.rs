use crate::ui::{
    icons::Icon,
    theme::{EDGE_MARGIN, GlassTheme, ISLAND_GAP, RAIL_WIDTH},
    widgets::{icon_button, matte_card},
};
use eframe::egui;
use viewrs_core::{ImageSize, Language};
use viewrs_edit::ResampleFilter;

use super::EditRequest;
use crate::i18n::{Key, text};

#[derive(PartialEq)]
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
        let theme = if ctx.global_style().visuals.dark_mode {
            GlassTheme::dark()
        } else {
            GlassTheme::light()
        };
        let screen = ctx.content_rect();
        let inset = EDGE_MARGIN + RAIL_WIDTH + ISLAND_GAP;
        let id = egui::Id::unique("resize");
        let area = egui::Modal::default_area(id)
            .anchor(egui::Align2::RIGHT_CENTER, egui::vec2(-inset, 0.));
        let modal = egui::Modal::new(id)
            .area(area)
            .frame(matte_card(&theme))
            .show(ctx, |ui| {
                ui.set_width((screen.width() - inset - EDGE_MARGIN - 26.).clamp(160., 246.));
                ui.horizontal(|ui| {
                    ui.heading(label(Key::Resize));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        close =
                            icon_button(ui, &theme, Icon::Close, false, label(Key::Cancel), None)
                                .clicked();
                    });
                });
                let target = egui::ScrollArea::vertical()
                    .max_height((screen.height() - 124.).max(50.))
                    .show(ui, |ui| {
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
                        target
                    })
                    .inner;
                ui.horizontal(|ui| {
                    let defaults = Resize::new(size);
                    if ui
                        .add_enabled_ui(*self != defaults, |ui| {
                            icon_button(ui, &theme, Icon::Reset, false, label(Key::Reset), None)
                        })
                        .inner
                        .clicked()
                    {
                        *self = defaults;
                    }
                    if ui
                        .add_enabled_ui(target.is_some_and(|to| to != size), |ui| {
                            icon_button(ui, &theme, Icon::Confirm, true, label(Key::Apply), None)
                        })
                        .inner
                        .clicked()
                    {
                        request = target.map(|to| EditRequest::Resize(to, self.filter));
                    }
                });
            });
        (close || request.is_some() || modal.should_close(), request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_resize_modal_blocks_invalid_values_and_keeps_failed_parameters() {
        use super::super::PixelTools;
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320., 240.));
        let size = ImageSize {
            width: 320,
            height: 240,
        };
        let mut pixel = PixelTools::default();
        let mut resize = Resize::new(size);
        resize.width = "0".into();
        pixel.resize = Some(resize);
        let render = |pixel: &mut PixelTools, events| {
            let mut request = None;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ui| {
                    if pixel.modal()
                        && let Some(edit) = pixel.dialog(ui.ctx(), Language::EnUs, size, 8192)
                    {
                        assert!(request.replace(edit).is_none());
                    }
                },
            );
            output.textures_delta.clear();
            request
        };
        let action = |key| {
            let id = ctx
                .data(|d| {
                    d.get_temp::<egui::Id>(egui::Id::unique((
                        "icon-button",
                        text(Language::EnUs, key),
                    )))
                })
                .unwrap();
            let response = ctx.read_response(id).unwrap();
            assert!(screen.contains_rect(response.rect) && response.interact_rect == response.rect);
            response
        };
        let click = |key| {
            let pos = action(key).rect.center();
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            vec![egui::Event::PointerMoved(pos), button(true), button(false)]
        };
        render(&mut pixel, vec![]);
        render(&mut pixel, vec![]);
        assert!(!action(Key::Apply).enabled());
        assert!(render(&mut pixel, click(Key::Reset)).is_none());
        assert_eq!(pixel.resize.as_ref().unwrap().target(8192), Some(size));
        pixel.resize.as_mut().unwrap().width = "640".into();
        pixel.resize.as_mut().unwrap().sync(size, true);
        render(&mut pixel, vec![]);
        let Some(EditRequest::Resize(requested, _)) = render(&mut pixel, click(Key::Apply)) else {
            panic!()
        };
        assert_eq!(
            requested,
            ImageSize {
                width: 640,
                height: 480
            }
        );
        assert!(!pixel.modal());
        pixel.restore_resize();
        assert!(pixel.modal());
        assert_eq!(pixel.resize.as_ref().unwrap().target(8192), Some(requested));
    }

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
