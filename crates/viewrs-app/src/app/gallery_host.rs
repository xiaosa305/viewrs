use super::{Key, PendingAction, Viewrs, egui, gallery::Action, stars::Change, text};
use std::path::{Path, PathBuf};
use viewrs_core::DirectoryIndex;

fn select_displayed(directory: &mut DirectoryIndex, path: &Path) -> bool {
    if directory.current() == Some(path) || directory.select_path(path).is_some() {
        return true;
    }
    directory.clear_selection();
    false
}

impl Viewrs {
    pub(super) fn star_filter(&self) -> bool {
        self.viewer
            .current_image
            .as_ref()
            .is_some_and(|image| image.unfiltered.is_some())
    }

    fn hidden_by_filter(&self) -> bool {
        self.star_filter()
            && self
                .viewer
                .directory()
                .is_some_and(|dir| dir.current_index().is_none())
    }

    pub(super) fn showing_gallery(&self) -> bool {
        self.gallery.open || self.hidden_by_filter()
    }

    pub(super) fn close_gallery(&mut self) {
        if self.gallery.open || self.gallery.selected.is_some() {
            self.gallery.close(&mut self.filmstrip);
        }
    }

    pub(super) fn leave_gallery(&mut self, ctx: &egui::Context) {
        if self.hidden_by_filter() {
            self.clear_filter(ctx);
        }
        self.close_gallery();
        ctx.request_repaint();
    }

    fn enter_gallery(&mut self, ctx: &egui::Context) {
        if !self.editable() || self.color.open || !self.commit_text(ctx) {
            return;
        }
        self.stop_slideshow();
        self.viewer.raster.cancel();
        self.filmstrip.clear();
        self.inspector.release_image(ctx);
        self.reset_annotation();
        self.pixel = Default::default();
        self.gallery.open = true;
        ctx.request_repaint();
    }

    pub(super) fn open_card(&mut self, ctx: &egui::Context, index: usize) {
        if self.viewer.loading() || self.busy() {
            return;
        }
        if self.viewer.directory().and_then(|dir| dir.current_index()) == Some(index) {
            self.leave_gallery(ctx);
        } else {
            self.request(ctx, PendingAction::Select(index));
        }
    }

    fn change_star(&mut self, ctx: &egui::Context, path: PathBuf) {
        if !self.stars.ready() || self.viewer.loading() || self.busy() {
            return;
        }
        if self.stars.data.is_starred(&path) {
            if self.star_filter()
                && self
                    .viewer
                    .tabs
                    .find(&path)
                    .is_some_and(|id| Some(id) == self.viewer.tabs.active())
            {
                self.request(ctx, PendingAction::UnstarCurrent(path));
            } else {
                self.stars.change(ctx, Change::Remove(path));
            }
        } else {
            self.stars.change(ctx, Change::Add(path));
        }
    }

    fn toggle_filter(&mut self, ctx: &egui::Context) {
        if self.viewer.loading() || self.busy() || !self.commit_text(ctx) {
            return;
        }
        if self.star_filter() {
            self.clear_filter(ctx);
            return;
        }
        if !self.stars.ready() {
            return;
        }
        if self.viewer.current_image.as_mut().is_some_and(|image| {
            self.stars.data.is_starred(&image.path)
                && image
                    .directory
                    .as_mut()
                    .is_some_and(|dir| select_displayed(dir, &image.path))
        }) {
            self.refresh_filter(ctx, true);
        } else {
            self.request(ctx, PendingAction::EnableFilter);
        }
    }

    fn directory_changed(&mut self, ctx: &egui::Context) {
        self.stop_slideshow();
        self.viewer.cancel_pending();
        self.viewer.directory_gen = self.viewer.directory_gen.wrapping_add(1);
        self.gallery.clear(&mut self.filmstrip);
        self.viewer.preload();
        ctx.request_repaint();
    }

    pub(super) fn refresh_filter(&mut self, ctx: &egui::Context, allow_tab_switch: bool) {
        let Some(image) = &mut self.viewer.current_image else {
            return;
        };
        let Some(mut full) = image.unfiltered.take().or_else(|| image.directory.take()) else {
            return;
        };
        let excluded =
            !select_displayed(&mut full, &image.path) || !self.stars.data.is_starred(&image.path);
        let mut filtered = full.starred(&self.stars.data);
        if excluded {
            filtered.clear_selection();
        }
        let select = excluded && !filtered.is_empty();
        image.unfiltered = Some(full);
        image.directory = Some(filtered);
        self.directory_changed(ctx);
        let already_open = self
            .viewer
            .directory()
            .and_then(|dir| dir.entries().first())
            .and_then(|path| self.viewer.tabs.find(path))
            .is_some();
        if select && (allow_tab_switch || !already_open) && self.pending.is_none() && !self.dirty()
        {
            self.request(ctx, PendingAction::Select(0));
        }
    }

    fn clear_filter(&mut self, ctx: &egui::Context) {
        if let Some(image) = &mut self.viewer.current_image
            && let Some(mut full) = image.unfiltered.take()
        {
            select_displayed(&mut full, &image.path);
            image.directory = Some(full);
            self.directory_changed(ctx);
        }
    }

    fn filter_control(&mut self, ui: &mut egui::Ui) {
        let ready = self.stars.ready()
            && !self.viewer.loading()
            && !self.busy()
            && !self.color.open
            && self.viewer.directory().is_some();
        if ui
            .add_enabled(
                ready,
                egui::Button::new(text(self.language(), Key::StarsOnly))
                    .selected(self.star_filter()),
            )
            .clicked()
        {
            self.toggle_filter(ui.ctx());
        }
        if let Some(error) = self.stars.error {
            ui.colored_label(ui.visuals().error_fg_color, text(self.language(), error));
        }
    }

    pub(super) fn gallery_controls(&mut self, ui: &mut egui::Ui) {
        let language = self.language();
        let ready = self.editable() && !self.color.open && !self.comparing;
        if ui
            .add_enabled(
                ready && self.viewer.directory().is_some(),
                egui::Button::new(text(language, Key::Gallery)),
            )
            .clicked()
        {
            self.enter_gallery(ui.ctx());
        }
        if let Some(image) = &self.viewer.current_image {
            let starred = self.stars.data.is_starred(&image.path);
            if ui
                .add_enabled(
                    ready && self.stars.ready(),
                    egui::Button::new(text(
                        language,
                        if starred { Key::Unstar } else { Key::Star },
                    ))
                    .selected(starred),
                )
                .clicked()
            {
                self.change_star(ui.ctx(), image.path.clone());
            }
        }
        self.filter_control(ui);
        self.file_menu(ui, None);
    }

    pub(super) fn show_gallery(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let lang = self.language();
        let label = |key| text(lang, key);
        egui::Panel::top("gallery-controls").show(ui, |ui| {
            Self::tool_row(ui, "gallery-tools", |ui| {
                if ui.button(label(Key::Viewer)).clicked() {
                    self.leave_gallery(&ctx);
                }
                self.batch_button(ui);
                self.filter_control(ui);
                self.file_menu(ui, self.gallery.selected);
                self.gallery.size_control(ui, lang);
                if ui.button(label(Key::Fullscreen)).clicked() {
                    self.toggle_fullscreen(&ctx);
                }
            });
        });
        if !self.showing_gallery() {
            return;
        }
        let mut action = None;
        egui::CentralPanel::default().show(ui, |ui| {
            if let Some(error) = self.viewer.error {
                ui.colored_label(ui.visuals().error_fg_color, label(error));
            } else if let Some((message, _)) = self.notice {
                ui.label(label(message));
            }
            if self.viewer.loading() || self.busy() {
                ui.disable();
            }
            if let Some(dir) = self.viewer.directory().filter(|dir| !dir.is_empty()) {
                action = self.gallery.show(
                    ui,
                    &mut self.filmstrip,
                    dir,
                    self.viewer.directory_gen,
                    (&self.stars.data, self.stars.ready()),
                    lang,
                );
            } else {
                self.gallery.clear(&mut self.filmstrip);
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() * 0.35);
                    ui.heading(label(if self.star_filter() {
                        Key::NoStars
                    } else {
                        Key::NoImages
                    }));
                    if self.star_filter() && ui.button(label(Key::ClearStarsFilter)).clicked() {
                        self.clear_filter(&ctx);
                    }
                });
            }
        });
        match action {
            Some(Action::File(index, operation)) => self.begin_file(&ctx, Some(index), operation),
            Some(Action::Open(index)) => self.open_card(&ctx, index),
            Some(Action::Star(index)) => {
                if let Some(path) = self
                    .viewer
                    .directory()
                    .and_then(|dir| dir.entries().get(index))
                    .cloned()
                {
                    self.change_star(&ctx, path);
                }
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        InputKey,
        tests::{Album, click_tool, edited_app, frame, loaded_app, loaded_media, settle_workspace},
    };
    use std::time::{Duration, Instant};

    fn attach(ctx: &egui::Context, app: &mut Viewrs, config: &Album) {
        app.switch_language();
        app.attach_stars(ctx, Some(config.0.join("config.json")));
        let end = Instant::now() + Duration::from_secs(5);
        while !app.stars.ready() {
            frame(ctx, app, None, false);
            assert!(Instant::now() < end);
        }
    }

    #[test]
    fn star_filter_empty_cancel_and_unstar_guard_preserve_dirty_state() {
        let ctx = egui::Context::default();
        let album = Album::new();
        let config = Album::new();
        let mut app = edited_app(&ctx, &album);
        attach(&ctx, &mut app, &config);
        let current = album.0.join("1.pbm");
        let generation = app.viewer.directory_gen;
        app.toggle_filter(&ctx);
        assert!(matches!(app.pending, Some(PendingAction::EnableFilter)));
        frame(&ctx, &mut app, None, false);
        click_tool(&ctx, &mut app, Key::Cancel);
        assert!(app.dirty() && !app.star_filter() && app.viewer.directory_gen == generation);
        click_tool(&ctx, &mut app, Key::Star);
        settle_workspace(&ctx, &mut app);
        assert!(config.0.join("stars.json").is_file());
        assert!(!album.0.join("stars.json").exists());
        app.toggle_filter(&ctx);
        assert!(app.star_filter() && app.dirty());
        assert_eq!(app.viewer.directory().unwrap().len(), 1);
        app.change_star(&ctx, current.clone());
        assert!(matches!(app.pending, Some(PendingAction::UnstarCurrent(_))));
        frame(&ctx, &mut app, None, false);
        click_tool(&ctx, &mut app, Key::Cancel);
        assert!(app.stars.data.is_starred(&current) && app.dirty() && app.star_filter());
        app.change_star(&ctx, current.clone());
        app.discard_pending(&ctx);
        settle_workspace(&ctx, &mut app);
        assert!(app.showing_gallery() && !app.stars.data.is_starred(&current));
        assert!(app.viewer.directory().unwrap().is_empty() && !app.dirty());
        click_tool(&ctx, &mut app, Key::ClearStarsFilter);
        assert!(!app.star_filter() && app.viewer.directory().unwrap().len() == 2);
        assert_eq!(
            app.viewer.directory().unwrap().current(),
            Some(current.as_path())
        );
    }

    #[test]
    fn star_filter_drives_navigation_and_restores_independent_tab_views() {
        let ctx = egui::Context::default();
        let album = Album::new();
        let config = Album::new();
        let paths = ["1.pbm", "2.pbm", "3.pbm", "4.pbm"].map(|name| album.image(name));
        let mut app = loaded_media(&ctx, paths[0].clone());
        attach(&ctx, &mut app, &config);
        for index in [1, 3] {
            app.change_star(&ctx, paths[index].clone());
            settle_workspace(&ctx, &mut app);
        }
        app.toggle_filter(&ctx);
        settle_workspace(&ctx, &mut app);
        assert_eq!(
            app.viewer.directory().unwrap().entries(),
            [paths[1].clone(), paths[3].clone()]
        );
        assert_eq!(app.viewer.current_image.as_ref().unwrap().path, paths[1]);
        frame(&ctx, &mut app, Some(InputKey::ArrowRight), false);
        settle_workspace(&ctx, &mut app);
        assert_eq!(app.viewer.current_image.as_ref().unwrap().path, paths[3]);
        let first = app.viewer.tabs.active().unwrap();
        app.request(&ctx, PendingAction::NewTab(paths[0].clone()));
        settle_workspace(&ctx, &mut app);
        assert!(!app.star_filter() && app.viewer.directory().unwrap().len() == 4);
        let second = app.viewer.tabs.active().unwrap();
        app.change_star(&ctx, paths[3].clone());
        settle_workspace(&ctx, &mut app);
        app.request(&ctx, PendingAction::Activate(first));
        settle_workspace(&ctx, &mut app);
        assert_eq!(app.viewer.current_image.as_ref().unwrap().path, paths[1]);
        app.request(&ctx, PendingAction::Activate(second));
        settle_workspace(&ctx, &mut app);
        assert!(!app.star_filter());
        app.toggle_filter(&ctx);
        settle_workspace(&ctx, &mut app);
        assert_eq!(app.viewer.tabs.active(), Some(first));
        app.request(&ctx, PendingAction::Activate(second));
        settle_workspace(&ctx, &mut app);
        assert!(app.showing_gallery() && app.star_filter());
        app.leave_gallery(&ctx);
        assert_eq!(app.viewer.current_image.as_ref().unwrap().path, paths[0]);
        assert_eq!(app.viewer.directory().unwrap().len(), 4);
    }

    #[test]
    fn starred_extensionless_file_is_guarded_before_selecting_the_first_indexed_star() {
        let ctx = egui::Context::default();
        let album = Album::new();
        let config = Album::new();
        let original = album.0.join("unindexed");
        let indexed = album.0.join("B.png");
        let pixels = viewrs_core::RgbaBuffer::new_filled(
            viewrs_core::ImageSize {
                width: 2,
                height: 1,
            },
            [19, 31, 71, 255],
        )
        .unwrap();
        viewrs_codec::export_to_path(
            &pixels,
            &indexed,
            &Default::default(),
            &viewrs_core::CancelToken::new(),
        )
        .unwrap();
        std::fs::copy(&indexed, &original).unwrap();
        let mut app = loaded_media(&ctx, original.clone());
        attach(&ctx, &mut app, &config);
        for path in [&original, &indexed] {
            app.change_star(&ctx, path.clone());
            settle_workspace(&ctx, &mut app);
        }
        assert_eq!(app.viewer.directory().unwrap().current(), None);
        app.edit(
            &ctx,
            crate::app::EditRequest::Flip(viewrs_edit::FlipAxis::Horizontal),
        );
        settle_workspace(&ctx, &mut app);
        app.toggle_filter(&ctx);
        assert!(matches!(app.pending, Some(PendingAction::EnableFilter)));
        frame(&ctx, &mut app, None, false);
        click_tool(&ctx, &mut app, Key::Cancel);
        assert!(app.dirty() && !app.star_filter());
        assert_eq!(app.viewer.current_image.as_ref().unwrap().path, original);
        assert_eq!(app.viewer.directory().unwrap().current(), None);
        app.toggle_filter(&ctx);
        app.discard_pending(&ctx);
        settle_workspace(&ctx, &mut app);
        assert!(app.star_filter() && !app.dirty());
        assert_eq!(app.viewer.current_image.as_ref().unwrap().path, indexed);
        assert_eq!(
            app.viewer.directory().unwrap().current(),
            Some(indexed.as_path())
        );
        app.enter_gallery(&ctx);
        app.open_card(&ctx, 0);
        assert!(!app.showing_gallery());
        assert_eq!(app.viewer.current_image.as_ref().unwrap().path, indexed);
    }

    #[test]
    fn gallery_enter_opens_selected_card_and_preserves_cancelled_guard() {
        let ctx = egui::Context::default();
        let album = Album::new();
        let mut app = edited_app(&ctx, &album);
        app.switch_language();
        click_tool(&ctx, &mut app, Key::Gallery);
        assert!(app.gallery.open);
        app.gallery.selected = Some(1);
        frame(&ctx, &mut app, Some(InputKey::Enter), false);
        assert!(matches!(app.pending, Some(PendingAction::Select(1))));
        frame(&ctx, &mut app, None, false);
        click_tool(&ctx, &mut app, Key::Cancel);
        assert!(app.gallery.open && app.dirty());
        app.open_card(&ctx, 1);
        app.discard_pending(&ctx);
        settle_workspace(&ctx, &mut app);
        assert!(!app.gallery.open && app.gallery.selected.is_none());
        assert_eq!(
            app.viewer.current_image.as_ref().unwrap().path,
            album.0.join("2.pbm")
        );
    }

    #[test]
    fn gallery_entry_stops_slideshow_and_escape_returns_to_current_image() {
        let ctx = egui::Context::default();
        let album = Album::new();
        let mut app = loaded_app(&ctx, &album);
        app.switch_language();
        click_tool(&ctx, &mut app, Key::Slideshow);
        assert!(app.slideshow_key(&ctx, InputKey::Space, true, egui::Modifiers::NONE));
        app.enter_gallery(&ctx);
        assert!(!app.slideshow_key(&ctx, InputKey::Space, true, egui::Modifiers::NONE));
        frame(&ctx, &mut app, Some(InputKey::Escape), false);
        assert!(!app.showing_gallery());
    }
}
