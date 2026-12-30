use super::{EditRequest, EditSession, Key, PixelTools, Viewrs, color, egui, media, text};
use crate::ui::{
    icons::Icon,
    theme::{EDGE_MARGIN, GlassTheme, ISLAND_GAP, PILL_HEIGHT, RAIL_RADIUS, RAIL_WIDTH},
    widgets::{glass_island, matte_card},
};
use egui::{Rect, pos2, vec2};

pub(super) enum AfterPixels {
    ResetTool,
    Finish,
}

pub(super) fn safe_canvas(screen: Rect) -> Rect {
    let vertical = EDGE_MARGIN + PILL_HEIGHT + ISLAND_GAP;
    Rect::from_min_max(
        screen.min + vec2(ISLAND_GAP, vertical),
        screen.max - vec2(EDGE_MARGIN + RAIL_WIDTH + ISLAND_GAP, vertical),
    )
}

pub(super) fn reset_pressed(ctx: &egui::Context) -> bool {
    let Some(rect) = ctx.data(|d| d.get_temp::<Rect>(egui::Id::unique("reset-target"))) else {
        return false;
    };
    ctx.input(|i|i.events.iter().any(|e|matches!(e,egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,..} if rect.contains(*pos))))
}

fn divider(ui: &mut egui::Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(32., 8.), egui::Sense::hover());
    ui.painter().hline(
        r.x_range(),
        r.center().y,
        ui.visuals().widgets.noninteractive.bg_stroke,
    );
}

impl Viewrs {
    pub(super) fn begin_pixels(&mut self, ctx: &egui::Context) {
        if self.color.open {
            self.leave_color(ctx, color::AfterColor::Pixels);
            return;
        }
        if !self.editable() {
            return;
        }
        self.set_annotating(ctx, false);
        if self.annotation.editing() {
            return;
        }
        let mut tools = PixelTools::default();
        tools.start_crop();
        if safe_canvas(ctx.content_rect()).width() < 420. {
            tools.close_card();
        }
        if self.needs_snapshot(ctx) {
            self.defer_snapshot(ctx, media::SnapshotAction::Tools(tools));
        } else {
            self.pixel = tools;
            self.editing_pixels = true;
            self.freeze_media();
        }
    }

    pub(super) fn apply_and_finish(&mut self, ctx: &egui::Context, request: EditRequest) {
        self.edit(ctx, request);
        if self.after_pixels.is_some() {
            self.after_pixels = Some(AfterPixels::Finish);
        }
    }

    pub(super) fn confirm_pixels(&mut self, ctx: &egui::Context) {
        if let Some(session) = self.session() {
            match self.pixel.confirm(session.size) {
                Ok(Some(request)) => self.apply_and_finish(ctx, request),
                Ok(None) => {}
                Err(error) => self.viewer.error = Some(error),
            }
        }
    }

    pub(super) fn finish_edit(&mut self, ctx: &egui::Context) {
        if !self.editable() || self.annotation.editing() {
            return;
        }
        if self.color.open {
            self.apply_color(ctx);
            return;
        }
        if self.editing_pixels
            && let Some(session) = self.session()
        {
            match self.pixel.confirm(session.size) {
                Ok(Some(request)) => {
                    self.apply_and_finish(ctx, request);
                    return;
                }
                Ok(None) => {}
                Err(error) => {
                    self.viewer.error = Some(error);
                    return;
                }
            }
        }
        self.set_annotating(ctx, false);
    }

    pub(super) fn can_reset_tool(&self) -> bool {
        if self.annotating {
            self.annotation.can_reset()
        } else if self.color.open {
            self.color.adjustment.changed()
        } else {
            self.editing_pixels && self.pixel.can_reset()
        }
    }

    pub(super) fn reset_tool(&mut self, ctx: &egui::Context) {
        if self.annotating {
            self.annotation.reset();
        } else if self.color.open {
            self.color.adjustment = Default::default();
            self.preview_color(ctx);
        } else if self.editing_pixels {
            self.pixel.reset();
        }
    }

    pub(super) fn toggle_inspector(&mut self) {
        self.inspector.open = !self.inspector.open;
        if self.inspector.open {
            self.pixel.close_card();
            self.annotation.close_card();
        }
    }

    pub(super) fn edit_actions(&mut self, ui: &mut egui::Ui) {
        for (icon, key, redo, enabled) in [
            (
                Icon::Undo,
                Key::Undo,
                false,
                self.session().is_some_and(EditSession::can_undo),
            ),
            (
                Icon::Redo,
                Key::Redo,
                true,
                self.session().is_some_and(EditSession::can_redo),
            ),
        ] {
            if self
                .tool_button(ui, icon, key, false, self.editable() && enabled)
                .clicked()
            {
                self.history(ui.ctx(), redo);
            }
        }
        let compare = self.tool_button(
            ui,
            Icon::Original,
            Key::Compare,
            self.comparing,
            self.document_ready() && !self.annotation.editing(),
        );
        self.original_button = Some(compare.id);
        if self.original_pinned && compare.clicked() {
            self.stop_original_preview();
        } else if compare.enabled()
            && compare.is_pointer_button_down_on()
            && ui.input(|i| {
                i.focused
                    && i.pointer.primary_down()
                    && !i.events.contains(&egui::Event::WindowFocused(false))
            })
        {
            self.comparing = true;
        }
        super::islands::separator(ui);
        if self
            .tool_button(ui, Icon::Export, Key::Export, true, self.editable())
            .clicked()
        {
            self.open_export(ui.ctx());
        }
        if self
            .tool_button(ui, Icon::Info, Key::Inspector, self.inspector.open, true)
            .clicked()
        {
            self.toggle_inspector();
        }
    }

    pub(super) fn rail(&mut self, ui: &egui::Ui) {
        let screen = ui.ctx().content_rect();
        let theme = GlassTheme::from_ui(ui);
        if self.canvas_rect.width() >= 420.
            && safe_canvas(screen).width() < 420.
            && self.pixel.card_title() == Key::Crop
        {
            self.pixel.close_card();
        }
        let tools = if self.annotating {
            320.
        } else if self.editing_pixels {
            268.
        } else {
            0.
        };
        let height: f32 = 20. + 6. * 32. + 8. + if tools > 0. { tools + 8. } else { 0. };
        let rect = Rect::from_center_size(
            pos2(
                screen.right() - EDGE_MARGIN - RAIL_RADIUS,
                screen.center().y,
            ),
            vec2(RAIL_WIDTH, height.min(safe_canvas(screen).height())),
        );
        let frame = glass_island(&theme)
            .inner_margin(9)
            .corner_radius(RAIL_RADIUS);
        let area = super::islands::surface(ui, "edit-rail", rect, 1., frame, |ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            ui.set_width(32.);
            let fixed_footer = rect.height() >= 182.;
            let visible = rect.height() - 20. - if fixed_footer { 64. } else { 0. };
            egui::ScrollArea::vertical()
                .id_salt("rail-tools")
                .max_height(visible)
                .min_scrolled_height(1.)
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(32.);
                    self.mode_buttons(ui);
                    divider(ui);
                    let language = self.language();
                    if self.annotating {
                        ui.add_enabled_ui(self.editable() && !self.annotation.editing(), |ui| {
                            self.annotation.rail(ui, language)
                        });
                        divider(ui);
                    } else if self.editing_pixels
                        && let Some(size) = self.session().map(|s| s.size)
                    {
                        let request = ui
                            .add_enabled_ui(self.editable(), |ui| {
                                self.pixel.rail(ui, language, size)
                            })
                            .inner;
                        if let Some(request) = request {
                            self.inspector.open = false;
                            self.edit(ui.ctx(), request);
                        }
                        divider(ui);
                    }
                    if !fixed_footer {
                        self.rail_footer(ui);
                    }
                });
            if fixed_footer {
                self.rail_footer(ui);
            }
        });
        if self.pixel.modal()
            || (self.editing_pixels && self.pixel.card_open())
            || (self.annotating && self.annotation.card_open())
        {
            self.inspector.open = false;
        }
        self.islands.push(area);
    }

    fn rail_footer(&mut self, ui: &mut egui::Ui) {
        let changed = self.can_reset_tool();
        let reset = self.tool_button(
            ui,
            Icon::Reset,
            Key::Reset,
            false,
            changed && self.editable() && !self.annotation.editing(),
        );
        ui.data_mut(|d| d.insert_temp(egui::Id::unique("reset-target"), reset.interact_rect));
        if reset.clicked() {
            self.reset_tool(ui.ctx());
        }
        if self
            .tool_button(ui, Icon::Confirm, Key::FinishEdit, true, self.editable())
            .clicked()
        {
            self.finish_edit(ui.ctx());
        }
    }

    pub(super) fn parameter_card(&mut self, ui: &egui::Ui) {
        let ctx = ui.ctx();
        let screen = ctx.content_rect();
        let language = self.language();
        let metadata = self
            .viewer
            .current_image
            .as_ref()
            .filter(|_| !self.viewer.loading());
        let source = metadata
            .filter(|image| !self.busy() && !image.playing())
            .map(|image| image.session.committed());
        self.inspector.update(ctx, source, metadata);
        let title = if self.inspector.open {
            Key::Inspector
        } else if self.editing_pixels && self.pixel.card_open() {
            self.pixel.card_title()
        } else if self.annotating && self.annotation.card_open() {
            self.annotation.card_title()
        } else if self.color.open && self.parameter_open {
            Key::ColorTools
        } else if self.inspector.picking && self.parameter_open {
            Key::Picker
        } else {
            return;
        };
        let editing = self.in_editor();
        let mut bounds = safe_canvas(screen);
        if !editing {
            bounds.max.x = screen.right() - EDGE_MARGIN;
        }
        let width = if self.inspector.picking && !self.inspector.open {
            bounds.width().min(184.)
        } else {
            bounds.width().min(282.)
        };
        let rect = Rect::from_min_size(
            bounds.right_top() - vec2(width, 0.),
            vec2(width, bounds.height()),
        );
        let theme = GlassTheme::from_ui(ui);
        let mut close = false;
        let area = super::islands::surface(
            ui,
            "parameter-card",
            rect,
            1.,
            matte_card(&theme).inner_margin(9),
            |ui| {
                ui.set_width(width - 20.);
                ui.spacing_mut().item_spacing.x = 6.;
                ui.horizontal(|ui| {
                    ui.add_sized(
                        vec2(width - 58., 32.),
                        egui::Label::new(egui::RichText::new(text(language, title)).strong())
                            .truncate(),
                    );
                    close = self
                        .tool_button(ui, Icon::Close, Key::HidePanel, false, true)
                        .clicked();
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .id_salt(("card", text(language, title)))
                    .min_scrolled_height(1.)
                    .max_height(ui.available_height().max(1.))
                    .show(ui, |ui| {
                        if self.inspector.open {
                            let can_strip = self.editable() && !self.comparing;
                            let image = self
                                .viewer
                                .current_image
                                .as_ref()
                                .filter(|_| !self.viewer.loading());
                            if self.inspector.show(
                                ui,
                                language,
                                image.is_some_and(super::viewer::LoadedImage::playing),
                                image,
                                can_strip,
                            ) && can_strip
                            {
                                self.export_with_policy(ctx, true);
                            }
                        } else {
                            ui.add_enabled_ui(
                                self.editable() && !self.annotation.editing(),
                                |ui| {
                                    if self.annotating {
                                        if let Some(doc) = self
                                            .viewer
                                            .current_image
                                            .as_ref()
                                            .and_then(|i| i.session.annotations())
                                            && let Some(command) =
                                                self.annotation.parameters(ui, language, doc)
                                        {
                                            self.annotate(ctx, command);
                                        }
                                    } else if self.color.open {
                                        self.color_bar(ui);
                                    } else if self.inspector.picking {
                                        self.inspector.picker_card(ui, language);
                                    } else if let Some(size) = self.session().map(|s| s.size) {
                                        self.pixel.parameters(ui, language, size);
                                    }
                                },
                            );
                        }
                    });
            },
        );
        if close {
            if self.inspector.open {
                self.inspector.open = false;
            } else if self.annotating {
                self.annotation.close_card();
            } else if self.editing_pixels {
                self.pixel.close_card();
            } else {
                self.parameter_open = false;
            }
        }
        self.islands.push(area);
    }
}
