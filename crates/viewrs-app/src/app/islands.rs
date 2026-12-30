use super::{Action, InputKey, Key, PendingAction, Viewrs, egui, settings, text};
use crate::ui::{
    chrome,
    icons::Icon,
    theme::{EDGE_MARGIN, GlassTheme, ISLAND_GAP, PILL_HEIGHT},
    widgets::{delayed_tooltip, glass_island, icon_button},
};
use egui::{Rect, vec2};

impl Viewrs {
    pub(super) fn tool_button(
        &self,
        ui: &mut egui::Ui,
        icon: Icon,
        key: Key,
        active: bool,
        enabled: bool,
    ) -> egui::Response {
        let language = self.language();
        let shortcut = settings::shortcut(&self.config.input, language, key);
        let theme = GlassTheme::from_ui(ui);
        ui.add_enabled_ui(enabled, |ui| {
            icon_button(
                ui,
                &theme,
                icon,
                active,
                text(language, key),
                shortcut.as_deref(),
            )
        })
        .inner
    }
}

pub(super) fn surface(
    ui: &egui::Ui,
    id: &'static str,
    rect: Rect,
    alpha: f32,
    frame: egui::Frame,
    contents: impl FnOnce(&mut egui::Ui),
) -> Rect {
    egui::Area::new(egui::Id::unique(id))
        .fixed_pos(rect.min)
        .default_size(rect.size())
        .constrain(false)
        .movable(false)
        .fade_in(false)
        .show(ui.ctx(), |child| {
            if !ui.is_enabled() {
                child.disable();
            }
            child.set_opacity(alpha);
            child.set_max_size(rect.size());
            child.set_clip_rect(rect.expand(24.).intersect(child.ctx().content_rect()));
            frame.show(child, |ui| {
                ui.spacing_mut().item_spacing.x = 0.;
                ui.spacing_mut().button_padding.x = 3.;
                contents(ui);
            });
        })
        .response
        .rect
}

pub(super) fn separator(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(12., 24.), egui::Sense::hover());
    ui.painter().vline(
        rect.center().x,
        rect.y_range(),
        ui.visuals().widgets.noninteractive.bg_stroke,
    );
}

impl Viewrs {
    pub(super) fn in_editor(&self) -> bool {
        self.editing_pixels
            || self.annotating
            || self.pixel.active()
            || self.color.open
            || self.inspector.picking
    }

    pub(super) fn show_islands(&mut self, ui: &mut egui::Ui, action: &mut Option<Action>) {
        let ctx = &ui.ctx().clone();
        let screen = ctx.content_rect();
        let controls = chrome::controls_rect(screen);
        let theme = GlassTheme::from_ui(ui);
        let other = self.compare.is_some() || self.showing_gallery();
        let loaded = self.viewer.current_image.is_some() || self.viewer.transition.is_some();
        let editing = self.in_editor();
        let wide = screen.width() >= 620.;
        let right_width = if wide && loaded {
            if editing { 212. } else { 276. }
        } else {
            40.
        };
        let right = Rect::from_min_size(
            controls.left_top() - vec2(right_width + ISLAND_GAP, 0.),
            vec2(right_width, PILL_HEIGHT),
        );
        let left_start = screen.left_top() + egui::Vec2::splat(EDGE_MARGIN);
        let tabs = self.viewer.tabs.entries().len() >= 2;
        let documents = loaded || !self.viewer.tabs.entries().is_empty();
        let limit = (right.left() - left_start.x - 32.).max(40.);
        let left_width = if tabs {
            limit.min(640.)
        } else {
            limit.min(254.)
        };
        let left = Rect::from_min_size(left_start, vec2(left_width, PILL_HEIGHT));
        let drag = if other {
            chrome::drag_rect(
                screen,
                super::gallery_host::view_rect(screen).right(),
                controls.left(),
            )
        } else {
            chrome::drag_rect(
                screen,
                if documents {
                    left.right()
                } else {
                    screen.left()
                },
                right.left(),
            )
        };
        let corner = Rect::from_min_max(
            egui::pos2(controls.left(), screen.top()),
            screen.right_top() + vec2(0., EDGE_MARGIN + PILL_HEIGHT),
        );
        let popup = egui::Popup::is_any_open(ctx);
        let pinned = other
            || editing
            || !loaded
            || self.inspector.open
            || !ui.is_enabled()
            || self.busy()
            || self.snapshot_action.is_some()
            || popup
            || self.comparing;
        let alpha = self.auto_hide.show(ctx, pinned, &self.islands, corner);
        self.islands.clear();
        let exit_key = self
            .fullscreen
            .then(|| settings::shortcut(&self.config.input, self.language(), Key::Fullscreen))
            .flatten();
        match chrome::show(
            ui,
            &theme,
            self.language(),
            self.fullscreen,
            exit_key.as_deref(),
            drag,
            alpha,
        ) {
            Some(chrome::Action::Close) => {
                if !self.annotation.editing() {
                    self.request(ctx, PendingAction::Close);
                }
            }
            Some(chrome::Action::ExitFullscreen) => self.toggle_fullscreen(ctx),
            None => {}
        }
        if alpha <= 0. || other {
            return;
        }
        self.islands.push(controls);
        if documents {
            let area = surface(ui, "documents", left, alpha, glass_island(&theme), |ui| {
                ui.horizontal(|ui| self.documents(ui, left_width, tabs));
            });
            self.islands.push(area);
        }
        if !loaded {
            let rect = Rect::from_center_size(
                screen.center() + vec2(0., (screen.height() * 0.32).min(85.)),
                vec2(40., 40.),
            );
            let area = surface(ui, "open", rect, alpha, glass_island(&theme), |ui| {
                if self
                    .tool_button(ui, Icon::NewTab, Key::OpenImage, false, self.can_pick_tab())
                    .clicked()
                {
                    self.pick_new_tab(ui.ctx());
                }
            });
            self.islands.push(area);
        }
        let area = surface(ui, "actions", right, alpha, glass_island(&theme), |ui| {
            ui.horizontal(|ui| {
                if wide && loaded {
                    if editing {
                        self.edit_actions(ui);
                    } else {
                        self.mode_buttons(ui);
                        separator(ui);
                        self.output_icons(ui);
                    }
                }
                let more = self.tool_button(ui, Icon::More, Key::More, popup, true);
                egui::Popup::menu(&more).show(|ui| {
                    ui.set_max_width(235.);
                    egui::ScrollArea::vertical()
                        .max_height((screen.height() - 76.).max(96.))
                        .show(ui, |ui| {
                            self.more_menu(ui, action, wide, loaded);
                        });
                });
            });
        });
        self.islands.push(area);
        if !loaded || self.compare.is_some() || self.showing_gallery() {
            return;
        }
        if editing {
            self.rail(ui);
        }
        self.parameter_card(ui);
        self.bottom_islands(ui, action, alpha, editing);
        let areas = &self.islands;
        chrome::consume_pointer(ctx, |p| areas.iter().any(|r| r.contains(p)));
    }

    fn documents(&mut self, ui: &mut egui::Ui, width: f32, tabs: bool) {
        let ready = self.editable() && !self.color.open && !self.comparing;
        if width >= 164. {
            if self
                .tool_button(
                    ui,
                    Icon::Gallery,
                    Key::Gallery,
                    false,
                    ready && self.viewer.directory().is_some(),
                )
                .clicked()
            {
                self.enter_gallery(ui.ctx());
            }
            if self
                .tool_button(ui, Icon::Compare, Key::CompareView, false, ready)
                .clicked()
            {
                self.enter_compare(ui.ctx());
            }
            separator(ui);
        }
        let available = ui.available_width();
        if tabs {
            let mut action = None;
            let active_index = self
                .viewer
                .tabs
                .entries()
                .iter()
                .position(|tab| Some(tab.id) == self.viewer.tabs.active());
            let tab_width = (available - 32.).clamp(36., 148.);
            let marker = egui::Id::unique("active-document");
            let state = (self.viewer.tabs.active(), available);
            let changed = ui.data_mut(|data| {
                let changed = data.get_temp(marker) != Some(state);
                data.insert_temp(marker, state);
                changed
            });
            let mut scroll = egui::ScrollArea::horizontal();
            if changed && let Some(index) = active_index {
                scroll = scroll.horizontal_scroll_offset(index as f32 * tab_width);
            }
            scroll
                .min_scrolled_width(1.)
                .id_salt("tab-strip")
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .auto_shrink([false, true])
                .max_width((available - 32.).max(1.))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for tab in self.viewer.tabs.entries() {
                            let active = Some(tab.id) == self.viewer.tabs.active();
                            let name = if active {
                                self.current_name()
                            } else {
                                let prefix = if tab.dirty { "*" } else { "" };
                                format!(
                                    "{prefix}{}",
                                    tab.path.file_name().unwrap_or_default().to_string_lossy()
                                )
                            };
                            let button = egui::Button::new(name)
                                .selected(active)
                                .corner_radius(16.)
                                .truncate();
                            let response = ui.add_sized(vec2(tab_width - 32., 32.), button);
                            delayed_tooltip(
                                &response,
                                &GlassTheme::from_ui(ui),
                                &tab.path.to_string_lossy(),
                                None,
                            );
                            if response.clicked() {
                                action = Some(PendingAction::Activate(tab.id));
                            }
                            if self
                                .tool_button(ui, Icon::Close, Key::CloseTab, false, true)
                                .clicked()
                                || response.middle_clicked()
                            {
                                action = Some(PendingAction::CloseTab(tab.id));
                            }
                        }
                    });
                });
            if self
                .tool_button(ui, Icon::NewTab, Key::NewTab, false, self.can_pick_tab())
                .clicked()
            {
                self.pick_new_tab(ui.ctx());
            }
            if let Some(action) = action {
                self.request(ui.ctx(), action);
            }
        } else {
            let name = self.current_name();
            let response = ui.add_sized(vec2(available, 32.), egui::Label::new(&name).truncate());
            delayed_tooltip(&response, &GlassTheme::from_ui(ui), &name, None);
        }
    }

    fn current_name(&self) -> String {
        let viewer = &self.viewer;
        let path = viewer
            .directory()
            .and_then(|d| d.entries().get(viewer.displayed_position()?))
            .or_else(|| viewer.current_image.as_ref().map(|image| &image.path))
            .or_else(|| {
                viewer
                    .tabs
                    .entries()
                    .iter()
                    .find(|t| Some(t.id) == viewer.tabs.active())
                    .map(|t| &t.path)
            });
        let name = path
            .and_then(|path| path.file_name())
            .unwrap_or_default()
            .to_string_lossy();
        if self.dirty() {
            format!("*{name}")
        } else {
            name.into_owned()
        }
    }

    pub(super) fn mode_buttons(&mut self, ui: &mut egui::Ui) {
        for (icon, key, active) in [
            (
                Icon::Crop,
                Key::EditTools,
                self.editing_pixels || self.pixel.active(),
            ),
            (Icon::Annotate, Key::AnnotationTools, self.annotating),
            (Icon::Adjust, Key::ColorTools, self.color.open),
            (Icon::Eyedropper, Key::Picker, self.inspector.picking),
        ] {
            if self
                .tool_button(
                    ui,
                    icon,
                    key,
                    active,
                    self.editable() || self.original_pinned,
                )
                .clicked()
            {
                self.switch_mode(ui.ctx(), key, active);
            }
        }
    }

    pub(super) fn switch_mode(&mut self, ctx: &egui::Context, key: Key, active: bool) {
        self.stop_original_preview();
        self.inspector.open = false;
        match key {
            Key::EditTools if !active => self.begin_pixels(ctx),
            Key::AnnotationTools if !active => self.set_annotating(ctx, true),
            Key::ColorTools if !active => self.begin_color(ctx),
            Key::Picker if !active => self.toggle_picker(ctx),
            Key::ColorTools | Key::Picker => self.parameter_open = !self.parameter_open,
            _ => {}
        }
    }

    fn output_icons(&mut self, ui: &mut egui::Ui) {
        if self
            .tool_button(ui, Icon::Copy, Key::Copy, false, self.editable())
            .clicked()
        {
            self.copy_image(ui.ctx());
        }
        if self
            .tool_button(ui, Icon::Export, Key::Export, false, self.editable())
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
}

impl Viewrs {
    fn bottom_islands(
        &mut self,
        ui: &mut egui::Ui,
        action: &mut Option<Action>,
        alpha: f32,
        editing: bool,
    ) {
        let ctx = ui.ctx();
        let theme = GlassTheme::from_ui(ui);
        let screen = ctx.content_rect().shrink(EDGE_MARGIN);
        let mut bottom = screen.center_bottom();
        let strip = !editing
            && self.filmstrip.expanded
            && self.viewer.directory().is_some_and(|d| !d.is_empty())
            && !self.fullscreen;
        if strip {
            let height = if self.has_playback_bar() {
                (screen.height() - 180.).clamp(32., 70.)
            } else {
                70.
            };
            let rect =
                egui::Align2::CENTER_BOTTOM.anchor_size(bottom, vec2(screen.width(), height));
            let area = surface(
                ui,
                "filmstrip",
                rect,
                alpha,
                glass_island(&theme).inner_margin(6),
                |ui| {
                    if let Some(index) = self.filmstrip.show(
                        ui,
                        self.viewer.directory(),
                        self.viewer.directory_gen,
                        self.fullscreen,
                        self.language(),
                    ) {
                        self.request(ui.ctx(), PendingAction::Select(index));
                    }
                },
            );
            self.islands.push(area);
            bottom.y -= height + 8.;
        } else {
            self.filmstrip.show(
                ui,
                self.viewer.directory(),
                self.viewer.directory_gen,
                self.fullscreen || editing,
                self.language(),
            );
        }
        let extras = if !editing && screen.width() >= 488. {
            6
        } else if editing || screen.width() >= 360. {
            2
        } else {
            0
        };
        let show_pages = !editing || screen.width() >= 360.;
        let width = if show_pages { 284. } else { 136. }
            + if extras == 0 {
                0.
            } else {
                12. + 32. * extras as f32
            };
        let rect = egui::Align2::CENTER_BOTTOM.anchor_size(bottom, vec2(width, PILL_HEIGHT));
        let area = surface(ui, "navigation", rect, alpha, glass_island(&theme), |ui| {
            ui.horizontal(|ui| {
                if show_pages {
                    let dir = self.viewer.directory();
                    let total = dir.map_or(1, |d| d.len());
                    let page = self.viewer.displayed_position().unwrap_or(0) + 1;
                    let ready = total > 1 && !self.busy();
                    if self
                        .tool_button(ui, Icon::Previous, Key::Previous, false, ready)
                        .clicked()
                    {
                        self.request(ui.ctx(), PendingAction::Navigate(InputKey::ArrowLeft));
                    }
                    let pages = format!("{page} / {total}");
                    let response = ui.add_sized(
                        vec2(72., 32.),
                        egui::Label::new(egui::RichText::new(&pages).monospace()).truncate(),
                    );
                    delayed_tooltip(&response, &theme, &pages, None);
                    if self
                        .tool_button(ui, Icon::Next, Key::Next, false, ready)
                        .clicked()
                    {
                        self.request(ui.ctx(), PendingAction::Navigate(InputKey::ArrowRight));
                    }
                    separator(ui);
                }
                if self
                    .tool_button(ui, Icon::ZoomOut, Key::ZoomOut, false, true)
                    .clicked()
                {
                    *action = Some(Action::Zoom(1. / 1.2));
                }
                let percent = self
                    .canvas
                    .percent()
                    .map_or_else(|| "--".into(), |v| format!("{v:.0}%"));
                ui.add_sized(
                    vec2(64., 32.),
                    egui::Label::new(egui::RichText::new(percent).monospace()).truncate(),
                );
                if self
                    .tool_button(ui, Icon::ZoomIn, Key::ZoomIn, false, true)
                    .clicked()
                {
                    *action = Some(Action::Zoom(1.2));
                }
                if extras >= 2 {
                    separator(ui);
                    self.size_buttons(ui, action);
                }
                if extras == 6 {
                    self.viewer_buttons(ui);
                }
            });
        });
        self.islands.push(area);
        if !editing && self.has_playback_bar() {
            bottom.y -= 48.;
            let rect = egui::Align2::CENTER_BOTTOM.anchor_size(bottom, vec2(252., PILL_HEIGHT));
            let area = surface(ui, "playback", rect, alpha, glass_island(&theme), |ui| {
                ui.horizontal(|ui| self.playback_bar(ui));
            });
            self.islands.push(area);
        }
    }

    fn size_buttons(&self, ui: &mut egui::Ui, action: &mut Option<Action>) {
        if self
            .tool_button(ui, Icon::Fit, Key::Fit, false, true)
            .clicked()
        {
            *action = Some(Action::Fit);
        }
        if self
            .tool_button(ui, Icon::ActualSize, Key::Actual, false, true)
            .clicked()
        {
            *action = Some(Action::Actual);
        }
    }

    fn viewer_buttons(&mut self, ui: &mut egui::Ui) {
        if let Some(image) = &self.viewer.current_image {
            let starred = self.stars.data.is_starred(&image.path);
            let (icon, key) = if starred {
                (Icon::StarFilled, Key::Unstar)
            } else {
                (Icon::Star, Key::Star)
            };
            if self
                .tool_button(
                    ui,
                    icon,
                    key,
                    starred,
                    self.editable() && self.stars.ready() && !self.color.open && !self.comparing,
                )
                .clicked()
            {
                self.change_star(ui.ctx(), image.path.clone());
            }
        }
        if self
            .tool_button(
                ui,
                Icon::Filmstrip,
                Key::Filmstrip,
                self.filmstrip.expanded,
                self.viewer.directory().is_some() && !self.fullscreen,
            )
            .clicked()
        {
            self.filmstrip.expanded = !self.filmstrip.expanded;
        }
        self.slideshow_controls(ui);
        let key = if self.fullscreen {
            Key::ExitFullscreen
        } else {
            Key::Fullscreen
        };
        if self
            .tool_button(ui, Icon::Fullscreen, key, self.fullscreen, true)
            .clicked()
        {
            self.toggle_fullscreen(ui.ctx());
        }
    }

    fn more_menu(
        &mut self,
        ui: &mut egui::Ui,
        action: &mut Option<Action>,
        wide: bool,
        loaded: bool,
    ) {
        let language = self.language();
        let label = |key| text(language, key);
        let width = ui.ctx().content_rect().width();
        ui.spacing_mut().item_spacing.x = 0.;
        if loaded && !wide {
            ui.horizontal(|ui| {
                if self.in_editor() {
                    self.edit_actions(ui);
                } else {
                    self.mode_buttons(ui);
                    self.output_icons(ui);
                }
            });
            let ready = self.editable() && !self.color.open && !self.comparing;
            if ui
                .add_enabled(
                    ready && self.viewer.directory().is_some(),
                    egui::Button::new(label(Key::Gallery)),
                )
                .clicked()
            {
                self.enter_gallery(ui.ctx());
            }
            if ui
                .add_enabled(ready, egui::Button::new(label(Key::CompareView)))
                .clicked()
            {
                self.enter_compare(ui.ctx());
            }
        }
        if loaded && (width < 516. || self.in_editor()) {
            ui.horizontal(|ui| {
                if width < 388. && !self.in_editor() {
                    self.size_buttons(ui, action);
                }
                self.viewer_buttons(ui);
            });
        }
        if self.snapshot_action.is_some() && ui.button(label(Key::Cancel)).clicked() {
            self.cancel_snapshot();
        }
        if let Some(session) = self.session()
            && session.worker.busy()
            && ui.button(label(Key::Cancel)).clicked()
        {
            session.worker.cancel();
        }
        if ui
            .add_enabled(self.can_pick_tab(), egui::Button::new(label(Key::NewTab)))
            .clicked()
        {
            self.pick_new_tab(ui.ctx());
        }
        if let Some(id) = self.viewer.tabs.active()
            && ui.button(label(Key::CloseTab)).clicked()
        {
            self.request(ui.ctx(), PendingAction::CloseTab(id));
        }
        if loaded {
            if self.in_editor()
                && ui
                    .add_enabled(self.editable(), egui::Button::new(label(Key::Copy)))
                    .clicked()
            {
                self.copy_image(ui.ctx());
            }
            self.batch_button(ui);
            let ready = self.stars.ready()
                && !self.viewer.loading()
                && !self.busy()
                && !self.color.open
                && self.viewer.directory().is_some();
            if ui
                .add_enabled(
                    ready,
                    egui::Button::new(label(Key::StarsOnly)).selected(self.star_filter()),
                )
                .clicked()
            {
                self.toggle_filter(ui.ctx());
            }
            self.file_menu(ui, None);
        }
        ui.menu_button(label(Key::Background), |ui| {
            for color in [
                super::Background::Checkerboard,
                super::Background::Black,
                super::Background::White,
            ] {
                if ui
                    .selectable_value(&mut self.canvas.background, color, label(color.label()))
                    .clicked()
                {
                    ui.close();
                }
            }
        });
        if self.menu_item(ui, Key::OnTop, true, self.on_top) {
            self.toggle_top(ui.ctx());
        }
        self.preferences_menu(ui);
        if loaded {
            self.slideshow_menu(ui);
        }
    }
}
