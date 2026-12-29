use std::path::{Path, PathBuf};

use viewrs_core::{DirectoryIndex, Language, StarStore, TabId, path_key};

use super::{
    Key, PendingAction, Viewrs, egui,
    file_ops::{Job, Outcome, Request, Stamp, VerifiedSource, rename_target},
    stars::Change,
    text,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Operation {
    Trash,
    Rename,
    Move,
    Copy,
}

pub(super) fn menu(ui: &mut egui::Ui, language: Language) -> Option<Operation> {
    for (operation, key) in [
        (Operation::Rename, Key::FileRename),
        (Operation::Move, Key::FileMove),
        (Operation::Copy, Key::FileCopy),
        (Operation::Trash, Key::FileTrash),
    ] {
        if ui.button(text(language, key)).clicked() {
            ui.close();
            return Some(operation);
        }
    }
    None
}

impl Request {
    pub(super) fn source(&self) -> &Path {
        match self {
            Self::Trash(path) | Self::Rename(path, _) | Self::Move(path) | Self::Copy(path) => path,
            Self::ConfirmMove(plan) => &plan.source,
        }
    }
}

pub(super) struct Dialog {
    request: Request,
    verified: Option<VerifiedSource>,
    first: bool,
}

pub(super) struct AfterTrash {
    directory: DirectoryIndex,
    unfiltered: Option<DirectoryIndex>,
    previous: Option<usize>,
}

impl Viewrs {
    pub(super) fn file_blocked(&self) -> bool {
        self.files.busy()
            || self.file_dialog.is_some()
            || self.after_trash.is_some()
            || self.filmstrip.resetting()
    }

    pub(super) fn file_menu(&mut self, ui: &mut egui::Ui, index: Option<usize>) {
        let language = self.language();
        let ready = self.editable()
            && !self.stars.loading()
            && !self.comparing
            && !self.color.open
            && (!self.showing_gallery() || index.is_some());
        ui.add_enabled_ui(ready, |ui| {
            ui.menu_button(text(language, Key::FileMenu), |ui| {
                if let Some(operation) = menu(ui, language) {
                    self.begin_file(ui.ctx(), index, operation);
                }
            });
        });
    }

    pub(super) fn begin_file(
        &mut self,
        ctx: &egui::Context,
        index: Option<usize>,
        operation: Operation,
    ) {
        if !self.editable() || self.stars.loading() || self.comparing || self.color.open {
            return;
        }
        let Some(image) = &self.viewer.current_image else {
            return;
        };
        let path = if let Some(index) = index {
            let Some(path) = image
                .directory
                .as_ref()
                .and_then(|dir| dir.entries().get(index))
            else {
                return;
            };
            path.clone()
        } else {
            image.path.clone()
        };
        self.stop_slideshow();
        let request = match operation {
            Operation::Trash => Request::Trash(path),
            Operation::Rename => {
                let stem = path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                Request::Rename(path, stem)
            }
            Operation::Move => Request::Move(path),
            Operation::Copy => {
                return self.start_file(ctx, Job::Execute(Request::Copy(path), None));
            }
        };
        self.start_file(ctx, Job::Preflight(request));
    }

    pub(super) fn file_after_guard(
        &mut self,
        ctx: &egui::Context,
        request: Request,
        stamp: Option<Stamp>,
    ) {
        self.start_file(ctx, Job::Prepare(request, stamp));
    }

    pub(super) fn show_file_dialog(&mut self, ctx: &egui::Context) {
        let language = self.language();
        let label = |key| text(language, key);
        let Some(mut dialog) = self.file_dialog.take() else {
            return;
        };
        let mut accept = false;
        let mut cancel = false;
        let response = egui::Modal::new(egui::Id::unique("file-dialog")).show(ctx, |ui| {
            ui.set_max_width(460.);
            let (title, action) = match dialog.request {
                Request::Trash(_) => (Key::ConfirmTrash, Key::FileTrash),
                Request::Rename(..) => (Key::FileRename, Key::FileRename),
                _ => (Key::ConfirmCross, Key::FileMove),
            };
            ui.heading(label(title));
            ui.label(dialog.request.source().to_string_lossy());
            let mut valid = true;
            match &mut dialog.request {
                Request::ConfirmMove(plan) => {
                    ui.label(plan.target.to_string_lossy());
                }
                Request::Rename(source, stem) => {
                    let caption = ui.label(label(Key::FileStem));
                    let edit = ui.text_edit_singleline(stem).labelled_by(caption.id);
                    if dialog.first {
                        edit.request_focus();
                    }
                    match rename_target(source, stem) {
                        Ok(target) => valid = path_key(&target) != path_key(source),
                        Err(error) => {
                            valid = false;
                            ui.colored_label(ui.visuals().error_fg_color, label(error));
                        }
                    }
                }
                _ => {}
            }
            ui.horizontal(|ui| {
                let button = ui.button(label(Key::Cancel));
                if dialog.first && !matches!(dialog.request, Request::Rename(..)) {
                    button.request_focus();
                }
                cancel = button.clicked();
                accept = ui
                    .add_enabled(valid, egui::Button::new(label(action)))
                    .clicked();
            });
        });
        if cancel || response.should_close() {
            ctx.request_repaint();
        } else if accept {
            self.start_file(ctx, Job::Execute(dialog.request, dialog.verified));
        } else {
            dialog.first = false;
            self.file_dialog = Some(dialog);
        }
    }

    fn start_file(&mut self, ctx: &egui::Context, job: Job) {
        let paths = self
            .viewer
            .tabs
            .entries()
            .iter()
            .map(|tab| tab.path.clone())
            .collect();
        self.notice = None;
        self.viewer.error = self.files.start(ctx, job, paths).err();
        ctx.request_repaint();
    }

    pub(super) fn poll_files(&mut self, ctx: &egui::Context) {
        if let Err(error) = self.filmstrip.poll_reset(ctx) {
            self.viewer.error = Some(error);
        }
        if let Some(result) = self.files.poll(ctx) {
            match result {
                Err(error) => self.viewer.error = Some(error),
                Ok(outcome) => self.finish_file(ctx, outcome),
            }
            ctx.request_repaint();
        }
    }

    fn replace_trashed(&mut self, ctx: &egui::Context, id: TabId) {
        let Some(image) = self.viewer.current_image.take() else {
            self.close_tab(ctx, id);
            return;
        };
        self.close_gallery();
        self.reset_document_ui(ctx);
        self.viewer.tabs.close(id);
        let Some(directory) = image.directory else {
            self.load_active(ctx);
            return;
        };
        let position = directory.current_index().unwrap_or(0);
        let removed = path_key(&image.path);
        let keep = |path: &Path| path_key(path) != removed;
        let mut directory = directory.filtered(keep);
        if directory.is_empty() {
            self.load_active(ctx);
            return;
        }
        directory.select_index(position.min(directory.len() - 1));
        self.try_neighbor(
            ctx,
            AfterTrash {
                previous: position
                    .checked_sub(1)
                    .filter(|_| position < directory.len()),
                directory,
                unfiltered: image.unfiltered.map(|full| full.filtered(keep)),
            },
        );
    }

    fn try_neighbor(&mut self, ctx: &egui::Context, next: AfterTrash) {
        let Some(path) = next.directory.current() else {
            let error = self.viewer.error;
            self.load_active(ctx);
            self.viewer.error = error;
            return;
        };
        if let Some(id) = self.viewer.tabs.find(path) {
            self.activate_tab(ctx, id);
        } else {
            self.viewer.open_neighbor(path.to_path_buf());
            self.after_trash = Some(next);
        }
    }

    pub(super) fn finish_neighbor(&mut self, ctx: &egui::Context) {
        let Some(mut next) = self.after_trash.take() else {
            return;
        };
        if let Some(image) = &mut self.viewer.current_image {
            if let Some(full) = &mut next.unfiltered {
                full.select_path(&image.path);
            }
            image.directory = Some(next.directory);
            image.unfiltered = next.unfiltered;
            self.viewer.preload();
        } else {
            if let Some(previous) = next.previous.take() {
                next.directory.select_index(previous);
            } else {
                next.directory.clear_selection();
            }
            self.try_neighbor(ctx, next);
        }
        ctx.request_repaint();
    }

    fn finish_file(&mut self, ctx: &egui::Context, outcome: Outcome) {
        let (removed, added, mut destination, partial) = match outcome {
            Outcome::Checked(request, stamp) => {
                self.request(ctx, PendingAction::File(request, Some(stamp)));
                return;
            }
            Outcome::Prepared(request, verified) => {
                if matches!(request, Request::Move(_)) {
                    self.start_file(ctx, Job::Execute(request, Some(verified)));
                } else {
                    self.file_dialog = Some(Dialog {
                        request,
                        verified: Some(verified),
                        first: true,
                    });
                }
                return;
            }
            Outcome::Cancelled => return,
            Outcome::NeedConfirmation(plan) => {
                self.file_dialog = Some(Dialog {
                    request: Request::ConfirmMove(plan),
                    verified: None,
                    first: true,
                });
                return;
            }
            Outcome::Trashed(path) => (Some(path), None, None, false),
            Outcome::Moved(old, new, directory) => (Some(old), Some(new), directory, false),
            Outcome::Copied(new) => (None, Some(new), None, false),
            Outcome::Partial(new) => (None, Some(new), None, true),
        };
        self.viewer.cancel_pending();
        self.viewer.decode_pool.clear_cache();
        self.gallery.clear(&mut self.filmstrip);
        if let Err(error) = self.filmstrip.reset_pool(ctx) {
            self.viewer.error = Some(error);
        }
        self.viewer.directory_gen = self.viewer.directory_gen.wrapping_add(1);

        let affected = removed
            .as_deref()
            .and_then(|path| self.viewer.tabs.find(path));
        let change = match (&removed, &added) {
            (Some(old), Some(new)) => {
                self.stars.data.on_renamed(old, new);
                Some(Change::Rename(old.clone(), new.clone()))
            }
            (Some(old), None) => {
                self.stars.data.on_removed(old);
                Some(Change::Remove(old.clone()))
            }
            _ => None,
        };
        if let Some(id) = affected
            && let Some(new) = &added
        {
            if !self.viewer.tabs.replace_path(id, new) {
                self.viewer.error = Some(Key::FileConflict);
                return;
            }
            if self.viewer.tabs.active() == Some(id)
                && let Some(image) = &mut self.viewer.current_image
            {
                image.path = new.clone();
                if image.session.is_dirty() {
                    image.session.discard();
                    self.reset_document_ui(ctx);
                    self.sync_dirty();
                }
            }
        }
        let update = IndexUpdate {
            removed: removed.as_deref(),
            added: added.as_deref(),
            stars: &self.stars.data,
        };
        for tab in self.viewer.tabs.entries() {
            let moved = affected == Some(tab.id);
            if moved && added.is_none() {
                continue;
            }
            let (directory, unfiltered) =
                if let Some(parked) = self.workspace.parked.get_mut(&tab.id) {
                    (&mut parked.directory, &mut parked.unfiltered)
                } else if self.viewer.tabs.active() == Some(tab.id)
                    && let Some(image) = &mut self.viewer.current_image
                {
                    (&mut image.directory, &mut image.unfiltered)
                } else {
                    continue;
                };
            if moved && let Some(directory_result) = destination.take() {
                if directory_result.is_err() {
                    self.viewer.error = Some(Key::ScanError);
                }
                let full = directory_result.unwrap_or_else(|_| {
                    DirectoryIndex::from_unfiltered_paths(
                        [tab.path.clone()]
                            .into_iter()
                            .filter(|path| super::scan::supported(path)),
                        Some(&tab.path),
                    )
                });
                update.install(directory, unfiltered, full);
            } else {
                update.apply(directory, unfiltered, &tab.path);
            }
        }
        if let Some(id) = affected
            && added.is_none()
        {
            if self.viewer.tabs.active() == Some(id) {
                self.replace_trashed(ctx, id);
            } else {
                self.workspace.parked.remove(&id);
                self.viewer.tabs.close(id);
            }
        }
        self.viewer.preload();
        if partial {
            self.viewer.error = Some(Key::FilePartial);
        } else {
            self.success(ctx, Key::FileDone);
        }
        if let Some(change) = change {
            self.stars.file_change(ctx, change);
            if !self.stars.writing() {
                self.viewer.error = Some(Key::FileStarsFailed);
            }
        }
    }
}

struct IndexUpdate<'a> {
    removed: Option<&'a Path>,
    added: Option<&'a Path>,
    stars: &'a StarStore,
}

impl IndexUpdate<'_> {
    fn apply(
        &self,
        directory: &mut Option<DirectoryIndex>,
        unfiltered: &mut Option<DirectoryIndex>,
        current: &Path,
    ) {
        let Some(full) = unfiltered.as_ref().or(directory.as_ref()) else {
            return;
        };
        let parent = current.parent().map(path_key);
        let same_directory = |path: &Path| path.parent().map(path_key) == parent;
        let added = self
            .added
            .filter(|path| same_directory(path) && super::scan::supported(path));
        let removed = self
            .removed
            .filter(|path| same_directory(path))
            .map(path_key);
        if added.is_none() && removed.is_none() {
            return;
        }
        let target = added.map(path_key);
        let paths = full
            .entries()
            .iter()
            .filter(|path| {
                let key = path_key(path);
                Some(&key) != removed.as_ref() && Some(&key) != target.as_ref()
            })
            .cloned()
            .chain(added.map(PathBuf::from));
        let full = DirectoryIndex::from_unfiltered_paths(paths, Some(current));
        self.install(directory, unfiltered, full);
    }

    fn install(
        &self,
        directory: &mut Option<DirectoryIndex>,
        unfiltered: &mut Option<DirectoryIndex>,
        full: DirectoryIndex,
    ) {
        if unfiltered.is_some() {
            let mut filtered = full.starred(self.stars);
            if filtered.current() != full.current() {
                filtered.clear_selection();
            }
            *unfiltered = Some(full);
            *directory = Some(filtered);
        } else {
            *directory = Some(full);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{Album, click_tool, frame, loaded_app, settle_workspace};
    #[cfg(windows)]
    use crate::app::{InputKey, ViewportCommand, tests::edited_app};
    use std::time::{Duration, Instant};

    #[test]
    fn file_updates_preserve_enabled_optional_extensions() {
        let current = PathBuf::from("1.png");
        let mut directory = Some(DirectoryIndex::from_paths(
            [current.clone()],
            Some(&current),
        ));
        let mut unfiltered = None;
        for name in ["2.nef", "3.heic", "4.png"] {
            IndexUpdate {
                added: Some(Path::new(name)),
                removed: None,
                stars: &StarStore::default(),
            }
            .apply(&mut directory, &mut unfiltered, &current);
        }
        let entries = directory.unwrap();
        assert_eq!(
            entries.entries().contains(&PathBuf::from("2.nef")),
            cfg!(feature = "raw")
        );
        assert_eq!(
            entries.entries().contains(&PathBuf::from("3.heic")),
            cfg!(feature = "heic")
        );
        assert!(entries.entries().contains(&PathBuf::from("4.png")));
        assert_eq!(entries.current(), Some(current.as_path()));
    }

    fn attach(ctx: &egui::Context, app: &mut Viewrs, config: &Album) {
        app.switch_language();
        app.attach_stars(ctx, Some(config.0.join("config.json")));
        let end = Instant::now() + Duration::from_secs(5);
        while !app.stars.ready() {
            frame(ctx, app, None, false);
            assert!(Instant::now() < end);
        }
    }

    #[cfg(windows)]
    fn finish_preflight(ctx: &egui::Context, app: &mut Viewrs) {
        let end = Instant::now() + Duration::from_secs(5);
        while app.files.busy() {
            frame(ctx, app, None, false);
            assert!(Instant::now() < end);
        }
    }

    #[cfg(windows)]
    #[test]
    fn gallery_trash_checks_dirty_background_tab_before_default_cancel() {
        let ctx = egui::Context::default();
        let album = Album::new();
        let mut app = edited_app(&ctx, &album);
        app.switch_language();
        let first = album.0.join("1.pbm");
        let dirty = app.viewer.tabs.active();
        app.request(&ctx, PendingAction::NewTab(album.0.join("2.pbm")));
        settle_workspace(&ctx, &mut app);
        app.gallery.open = true;
        app.begin_file(&ctx, Some(0), Operation::Trash);
        settle_workspace(&ctx, &mut app);
        assert_eq!(app.viewer.tabs.active(), dirty);
        assert!(app.dirty() && app.file_dialog.is_none() && !app.files.busy());
        assert!(
            matches!(app.pending,Some(PendingAction::File(Request::Trash(ref path),Some(_))) if path == &first)
        );
        app.discard_pending(&ctx);
        finish_preflight(&ctx, &mut app);
        assert!(app.dirty() && app.file_dialog.is_some() && !app.files.busy());
        frame(&ctx, &mut app, None, false);
        frame(&ctx, &mut app, Some(InputKey::Enter), false);
        assert!(app.file_dialog.is_none() && !app.files.busy() && app.dirty());
        assert!(first.exists());
        app.begin_file(&ctx, None, Operation::Move);
        finish_preflight(&ctx, &mut app);
        assert!(matches!(
            app.pending,
            Some(PendingAction::File(Request::Move(_), Some(_)))
        ));
        assert!(!app.files.busy());
    }

    #[cfg(windows)]
    #[test]
    fn rename_updates_parked_cursor_and_stars_while_protecting_unrelated_edits() {
        let ctx = egui::Context::default();
        let album = Album::new();
        let config = Album::new();
        let mut app = edited_app(&ctx, &album);
        attach(&ctx, &mut app, &config);
        let first = album.0.join("1.pbm");
        let second = album.0.join("2.pbm");
        let new = album.0.join("10.pbm");
        let first_id = app.viewer.tabs.active().unwrap();
        app.stars.change(&ctx, Change::Add(second.clone()));
        settle_workspace(&ctx, &mut app);
        app.request(&ctx, PendingAction::NewTab(second.clone()));
        settle_workspace(&ctx, &mut app);
        let second_id = app.viewer.tabs.active().unwrap();
        app.request(&ctx, PendingAction::Activate(first_id));
        settle_workspace(&ctx, &mut app);
        app.gallery.open = true;
        app.begin_file(&ctx, Some(1), Operation::Rename);
        finish_preflight(&ctx, &mut app);
        assert!(app.dirty() && app.pending.is_none());
        let Request::Rename(_, stem) = &mut app.file_dialog.as_mut().unwrap().request else {
            panic!()
        };
        *stem = "10".into();
        frame(&ctx, &mut app, None, false);
        click_tool(&ctx, &mut app, Key::FileRename);
        assert!(app.files.busy());
        app.request(&ctx, PendingAction::CloseTab(first_id));
        assert!(app.pending.is_none());
        for minimized in [true, false] {
            let mut input = egui::RawInput::default();
            let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
            viewport.events.push(egui::ViewportEvent::Close);
            viewport.minimized = Some(minimized);
            let mut mock = eframe::Frame::_new_kittest();
            let result = ctx.run_logic(&input, |ctx| eframe::App::logic(&mut app, ctx, &mut mock));
            assert!(
                result.viewport_commands[&egui::ViewportId::ROOT]
                    .contains(&ViewportCommand::CancelClose)
            );
            assert!(app.pending.is_none());
        }
        settle_workspace(&ctx, &mut app);
        assert!(
            app.dirty() && new.is_file() && !second.exists(),
            "{:?}",
            app.viewer.error
        );
        assert_eq!(app.viewer.tabs.find(&new), Some(second_id));
        let dir = app.viewer.directory().unwrap();
        assert_eq!(dir.entries(), [first.clone(), new.clone()]);
        assert_eq!(dir.current(), Some(first.as_path()));
        let parked = &app.workspace.parked[&second_id];
        assert_eq!(
            parked.directory.as_ref().unwrap().current(),
            Some(new.as_path())
        );
        let persisted: StarStore =
            serde_json::from_slice(&std::fs::read(config.0.join("stars.json")).unwrap()).unwrap();
        assert!(persisted.is_starred(&new) && !persisted.is_starred(&second));
        app.finish_file(&ctx, Outcome::Trashed(new.clone()));
        settle_workspace(&ctx, &mut app);
        assert!(app.dirty() && !app.stars.data.is_starred(&new));
        assert!(app.viewer.tabs.find(&new).is_none());
        assert_eq!(app.viewer.directory().unwrap().entries(), [first]);
    }

    #[test]
    fn move_replaces_directory_and_copy_or_partial_never_retargets_source() {
        let ctx = egui::Context::default();
        let album = Album::new();
        let target = Album::new();
        let config = Album::new();
        let mut app = loaded_app(&ctx, &album);
        attach(&ctx, &mut app, &config);
        let old = album.0.join("1.pbm");
        let second = album.0.join("2.pbm");
        let new = target.image("1.pbm");
        let neighbor = target.image("3.pbm");
        let old_id = app.viewer.tabs.active().unwrap();
        app.request(&ctx, PendingAction::NewTab(second.clone()));
        settle_workspace(&ctx, &mut app);
        let sibling = app.viewer.tabs.active().unwrap();
        app.request(&ctx, PendingAction::Activate(old_id));
        settle_workspace(&ctx, &mut app);
        app.stars.change(&ctx, Change::Add(old.clone()));
        settle_workspace(&ctx, &mut app);
        click_tool(&ctx, &mut app, Key::StarsOnly);
        assert!(app.star_filter());
        let directory = DirectoryIndex::from_paths([new.clone(), neighbor.clone()], Some(&new));
        app.finish_file(
            &ctx,
            Outcome::Moved(old.clone(), new.clone(), Some(Ok(directory))),
        );
        settle_workspace(&ctx, &mut app);
        assert_eq!(app.viewer.tabs.find(&new), Some(old_id));
        assert!(app.star_filter() && app.stars.data.is_starred(&new));
        assert_eq!(
            app.viewer.directory().unwrap().entries(),
            std::slice::from_ref(&new)
        );
        assert_eq!(
            app.workspace.parked[&sibling]
                .directory
                .as_ref()
                .unwrap()
                .entries(),
            [second]
        );
        click_tool(&ctx, &mut app, Key::StarsOnly);
        assert_eq!(
            app.viewer.directory().unwrap().entries(),
            [new.clone(), neighbor]
        );
        app.finish_file(&ctx, Outcome::Copied(old.clone()));
        assert_eq!(
            app.workspace.parked[&sibling]
                .directory
                .as_ref()
                .unwrap()
                .len(),
            2
        );
        app.finish_file(&ctx, Outcome::Partial(target.image("4.pbm")));
        assert_eq!(app.viewer.error, Some(Key::FilePartial));
        assert_eq!(app.viewer.directory().unwrap().len(), 3);
        assert_eq!(
            app.viewer.directory().unwrap().current(),
            Some(new.as_path())
        );
        assert!(app.stars.data.is_starred(&new) && !app.stars.data.is_starred(&old));
    }

    #[test]
    fn trash_skips_broken_neighbor_reuses_open_tab_and_can_leave_empty() {
        let ctx = egui::Context::default();
        let album = Album::new();
        let config = Album::new();
        let first = album.image("2.pbm");
        let broken = album.0.join("3.pbm");
        std::fs::write(&broken, b"not an image").unwrap();
        let third = album.image("1.pbm");
        let fourth = album.image("4.pbm");
        let mut app = crate::app::tests::loaded_media(&ctx, first.clone());
        attach(&ctx, &mut app, &config);
        app.request(&ctx, PendingAction::NewTab(fourth.clone()));
        settle_workspace(&ctx, &mut app);
        let parked = app.viewer.tabs.active().unwrap();
        app.request(
            &ctx,
            PendingAction::Activate(app.viewer.tabs.find(&first).unwrap()),
        );
        settle_workspace(&ctx, &mut app);
        app.finish_file(&ctx, Outcome::Trashed(first.clone()));
        settle_workspace(&ctx, &mut app);
        assert!(app.viewer.tabs.find(&first).is_none());
        assert_eq!(
            app.viewer.directory().unwrap().current(),
            Some(third.as_path())
        );
        assert_eq!(app.viewer.directory().unwrap().len(), 3);
        app.finish_file(&ctx, Outcome::Trashed(broken));
        settle_workspace(&ctx, &mut app);
        app.finish_file(&ctx, Outcome::Trashed(third));
        settle_workspace(&ctx, &mut app);
        assert_eq!(app.viewer.tabs.active(), Some(parked));
        assert_eq!(app.viewer.tabs.entries().len(), 1);
        assert_eq!(
            app.viewer.directory().unwrap().current(),
            Some(fourth.as_path())
        );
        app.finish_file(&ctx, Outcome::Trashed(fourth));
        settle_workspace(&ctx, &mut app);
        assert!(app.viewer.tabs.entries().is_empty() && app.session().is_none());
        assert!(app.viewer.error.is_none());
    }

    #[cfg(windows)]
    #[test]
    fn changed_source_during_unsaved_guard_cancels_without_discarding_edits() {
        let ctx = egui::Context::default();
        let album = Album::new();
        let mut app = edited_app(&ctx, &album);
        let source = album.0.join("1.pbm");
        app.begin_file(&ctx, None, Operation::Trash);
        finish_preflight(&ctx, &mut app);
        assert!(app.pending.is_some() && app.dirty());
        std::fs::write(&source, b"replacement").unwrap();
        app.discard_pending(&ctx);
        finish_preflight(&ctx, &mut app);
        assert!(app.dirty() && app.pending.is_none() && app.file_dialog.is_none());
        assert_eq!(app.viewer.error, Some(Key::FileChanged));
        assert_eq!(std::fs::read(source).unwrap(), b"replacement");
    }

    #[cfg(windows)]
    #[test]
    fn overwrite_during_guard_refreshes_identity_then_locks_until_cancel() {
        use viewrs_core::{CancelToken, ImageSize, RgbaBuffer};
        let ctx = egui::Context::default();
        let album = Album::new();
        let source = album.0.join("source.png");
        let pixels = RgbaBuffer::new(
            ImageSize {
                width: 2,
                height: 1,
            },
            vec![255, 0, 0, 255, 0, 0, 255, 255],
        )
        .unwrap();
        viewrs_codec::export_to_path(&pixels, &source, &Default::default(), &CancelToken::new())
            .unwrap();
        let mut app = crate::app::tests::loaded_media(&ctx, source.clone());
        app.switch_language();
        app.edit(
            &ctx,
            crate::app::EditRequest::Flip(viewrs_edit::FlipAxis::Horizontal),
        );
        settle_workspace(&ctx, &mut app);
        app.begin_file(&ctx, None, Operation::Trash);
        finish_preflight(&ctx, &mut app);
        assert!(app.pending.is_some() && app.dirty());
        frame(&ctx, &mut app, None, false);
        click_tool(&ctx, &mut app, Key::Save);
        frame(&ctx, &mut app, None, false);
        click_tool(&ctx, &mut app, Key::OverwriteSource);
        settle_workspace(&ctx, &mut app);
        frame(&ctx, &mut app, None, false);
        click_tool(&ctx, &mut app, Key::Replace);
        let end = Instant::now() + Duration::from_secs(6);
        while app.file_dialog.is_none() {
            frame(&ctx, &mut app, None, false);
            assert!(Instant::now() < end, "{:?}", app.viewer.error);
        }
        assert!(!app.dirty() && app.export.is_none());
        assert!(std::fs::File::options().write(true).open(&source).is_err());
        frame(&ctx, &mut app, None, false);
        click_tool(&ctx, &mut app, Key::Cancel);
        assert!(app.file_dialog.is_none() && !app.files.busy());
        assert!(std::fs::File::options().write(true).open(&source).is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn failed_rename_keeps_edits_and_failed_star_write_reports_file_success() {
        let ctx = egui::Context::default();
        let album = Album::new();
        let config = Album::new();
        let mut app = edited_app(&ctx, &album);
        attach(&ctx, &mut app, &config);
        let old = album.0.join("1.pbm");
        let new = album.0.join("9.pbm");
        app.begin_file(&ctx, None, Operation::Rename);
        finish_preflight(&ctx, &mut app);
        assert!(app.pending.is_some() && app.dirty());
        app.discard_pending(&ctx);
        finish_preflight(&ctx, &mut app);
        let dialog = app.file_dialog.take().unwrap();
        app.start_file(
            &ctx,
            Job::Execute(Request::Rename(old.clone(), "2".into()), dialog.verified),
        );
        settle_workspace(&ctx, &mut app);
        assert_eq!(app.viewer.error, Some(Key::FileConflict));
        assert!(app.dirty() && old.is_file());
        std::fs::write(config.0.join("stars.json"), b"invalid").unwrap();
        app.begin_file(&ctx, None, Operation::Rename);
        finish_preflight(&ctx, &mut app);
        app.discard_pending(&ctx);
        finish_preflight(&ctx, &mut app);
        let dialog = app.file_dialog.take().unwrap();
        app.start_file(
            &ctx,
            Job::Execute(Request::Rename(old.clone(), "9".into()), dialog.verified),
        );
        settle_workspace(&ctx, &mut app);
        assert_eq!(app.viewer.error, Some(Key::FileStarsFailed));
        assert!(new.is_file() && !old.exists() && !app.dirty());
        assert_eq!(
            app.viewer.directory().unwrap().current(),
            Some(new.as_path())
        );
        assert_eq!(
            std::fs::read(config.0.join("stars.json")).unwrap(),
            b"invalid"
        );
    }
}
