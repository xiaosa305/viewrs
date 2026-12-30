use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
    thread::{self, JoinHandle},
    time::Duration,
};

use super::{
    Key, PathBuf, PendingAction, Viewrs,
    canvas::View,
    document::{EditSession, Snapshot, WorkingDocument},
    egui,
    media::Playback,
    text,
    viewer::LoadedImage,
};
use crate::platform::{Platform, System};
use viewrs_core::{DirectoryIndex, RgbaBuffer, TabId};

pub(super) struct Edited {
    source: Arc<Snapshot>,
    pub work: WorkingDocument,
    exif_removed: bool,
    icc_enabled: bool,
}

pub(super) struct Parked {
    pub directory: Option<DirectoryIndex>,
    pub unfiltered: Option<DirectoryIndex>,
    view: Option<View>,
    pub playback: Playback,
    pub edited: Option<Edited>,
}

type PreparedEdit = Result<(egui::ColorImage, egui::ColorImage), Key>;

#[derive(Default)]
pub(super) struct Workspace {
    pub parked: HashMap<TabId, Parked>,
    restore: Option<JoinHandle<PreparedEdit>>,
    picker: Option<JoinHandle<Option<PathBuf>>>,
    pub queued: VecDeque<PathBuf>,
    pub ipc_wait_for_text: bool,
}

impl Workspace {
    pub fn restoring(&self) -> bool {
        self.restore.is_some()
    }
    pub fn picking(&self) -> bool {
        self.picker.is_some()
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        if let Some(task) = self.restore.take() {
            let _ = task.join();
        }
        if let Some(task) = self.picker.take() {
            let _ = task.join();
        }
    }
}

pub(super) fn color_image(buffer: &RgbaBuffer) -> egui::ColorImage {
    egui::ColorImage::from_rgba_unmultiplied(
        [buffer.width() as usize, buffer.height() as usize],
        buffer.as_bytes(),
    )
}

impl Viewrs {
    pub(super) fn background_documents(
        &self,
    ) -> impl Iterator<Item = (&Arc<Snapshot>, &WorkingDocument)> {
        self.workspace
            .parked
            .values()
            .filter_map(|tab| tab.edited.as_ref().map(|edit| (&edit.source, &edit.work)))
    }

    pub(super) fn sync_dirty(&mut self) {
        if let Some(id) = self.viewer.tabs.active()
            && self.session().is_some()
        {
            self.viewer.tabs.set_dirty(id, self.dirty());
        }
    }

    pub(super) fn park(&mut self, id: TabId, mut image: LoadedImage) {
        image.playback.align_to_display(image.session.source.frame);
        self.viewer.tabs.set_dirty(id, image.session.is_dirty());
        let edited = if image.session.has_edits() {
            image.session.working.take().map(|work| Edited {
                source: image.session.source,
                work,
                exif_removed: image.session.exif_removed,
                icc_enabled: image.icc_enabled,
            })
        } else {
            None
        };
        self.workspace.parked.insert(
            id,
            Parked {
                directory: image.directory,
                unfiltered: image.unfiltered,
                view: self.canvas.view.take(),
                playback: image.playback,
                edited,
            },
        );
    }

    pub(super) fn reset_document_ui(&mut self, ctx: &egui::Context) {
        self.inspector.release_image(ctx);
        self.cancel_color();
        self.reset_annotation();
        self.pixel = Default::default();
        self.canvas.view = None;
        self.comparing = false;
    }

    pub(super) fn cycle_tab(&mut self, ctx: &egui::Context, backwards: bool) {
        let tabs = &self.viewer.tabs;
        let entries = tabs.entries();
        if entries.len() < 2 {
            return;
        }
        if let Some(index) = entries.iter().position(|e| Some(e.id) == tabs.active()) {
            let delta = if backwards { entries.len() - 1 } else { 1 };
            self.request(
                ctx,
                PendingAction::Activate(entries[(index + delta) % entries.len()].id),
            );
        }
    }

    pub(super) fn activate_tab(&mut self, ctx: &egui::Context, id: TabId) {
        let current = self.viewer.tabs.active();
        if current == Some(id) && self.viewer.current_image.is_some() {
            if self.viewer.loading() {
                self.viewer.cancel_pending();
            }
            return;
        }
        if !self.viewer.tabs.activate(id) {
            return;
        }
        if let Some((previous, image)) = current.zip(self.viewer.current_image.take()) {
            self.park(previous, image);
        }
        self.load_active(ctx);
    }

    pub(super) fn close_tab(&mut self, ctx: &egui::Context, id: TabId) {
        self.close_gallery();
        let active = self.viewer.tabs.active() == Some(id);
        self.workspace.parked.remove(&id);
        self.viewer.tabs.close(id);
        if active {
            self.viewer.current_image = None;
            self.load_active(ctx);
        }
        ctx.request_repaint();
    }

    pub(super) fn load_active(&mut self, ctx: &egui::Context) {
        self.stop_slideshow();
        self.close_gallery();
        self.viewer.cancel_pending();
        self.filmstrip.clear();
        self.viewer.directory_gen = self.viewer.directory_gen.wrapping_add(1);
        self.reset_document_ui(ctx);
        self.viewer.error = None;
        self.notice = None;
        ctx.request_repaint();
        let Some(tab) = self
            .viewer
            .tabs
            .entries()
            .iter()
            .find(|e| Some(e.id) == self.viewer.tabs.active())
        else {
            return;
        };
        let Some(edited) = self
            .workspace
            .parked
            .get(&tab.id)
            .and_then(|tab| tab.edited.as_ref())
        else {
            let frame = self
                .workspace
                .parked
                .get(&tab.id)
                .map_or(0, |tab| tab.playback.index);
            if self
                .workspace
                .parked
                .get(&tab.id)
                .is_some_and(|tab| tab.directory.is_some())
            {
                self.viewer.reopen(tab.path.clone(), frame);
            } else {
                self.viewer.open_as(
                    vec![tab.path.clone()],
                    super::viewer::OpenMode::Restore(frame),
                );
            }
            return;
        };
        // Keep ownership of history on the UI side until both buffers are ready.
        let source = edited.source.clone();
        let pixels = edited.work.state.pixels.clone();
        match thread::Builder::new()
            .name("viewrs-restore".into())
            .spawn(move || Ok((color_image(source.as_rgba_buffer()?), color_image(&pixels))))
        {
            Ok(task) => self.workspace.restore = Some(task),
            Err(_) => self.restore_failed(Key::ReadError),
        }
    }

    fn restore_failed(&mut self, error: Key) {
        self.viewer.error = Some(error);
        self.pending = None;
    }

    fn finish_restore(&mut self, ctx: &egui::Context, result: PreparedEdit) {
        self.viewer.transition = None;
        let (original, edited) = match result {
            Ok(pair) => pair,
            Err(error) => {
                self.restore_failed(error);
                return;
            }
        };
        let Some(entry) = self
            .viewer
            .tabs
            .entries()
            .iter()
            .find(|e| Some(e.id) == self.viewer.tabs.active())
        else {
            return;
        };
        let Some(parked) = self.workspace.parked.get_mut(&entry.id) else {
            return;
        };
        let Some(edit) = parked.edited.take() else {
            return;
        };
        let mut session = EditSession::restore(ctx, edit.source, edit.work, original, edited);
        session.exif_removed = edit.exif_removed;
        self.viewer.current_image = Some(LoadedImage {
            path: entry.path.clone(),
            icc_enabled: edit.icc_enabled,
            session,
            directory: None,
            unfiltered: None,
            playback: Playback::default(),
            frozen: true,
            committed: true,
        });
        self.restore_view(ctx);
        self.resume_pending(ctx);
        ctx.request_repaint();
    }

    fn restore_view(&mut self, ctx: &egui::Context) {
        if let Some(id) = self.viewer.tabs.active()
            && let Some(parked) = self.workspace.parked.remove(&id)
            && let Some(image) = &mut self.viewer.current_image
        {
            self.canvas.view = parked.view;
            image.playback = parked.playback;
            image.playback.align_to_display(image.session.source.frame);
            if let Some(directory) = parked.directory {
                image.directory = Some(directory);
                image.unfiltered = parked.unfiltered;
                if image.unfiltered.is_some() {
                    self.refresh_filter(ctx, false);
                } else {
                    self.viewer.preload();
                }
            }
        }
    }

    pub(super) fn poll_workspace(&mut self, ctx: &egui::Context) {
        if self
            .workspace
            .picker
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
            && let Some(task) = self.workspace.picker.take()
        {
            match task.join() {
                Ok(Some(path)) => self.request(ctx, PendingAction::NewTab(path)),
                Err(_) => self.viewer.error = Some(Key::ReadError),
                Ok(None) => {}
            }
            self.resume_pending(ctx);
        }
        if self
            .workspace
            .restore
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
            && let Some(task) = self.workspace.restore.take()
        {
            self.finish_restore(ctx, task.join().unwrap_or(Err(Key::DecodeError)));
        }
        if self.workspace.picking() || self.workspace.restoring() {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        let restoring = self.viewer.reopening();
        let generation = self.viewer.directory_gen;
        if self.viewer.poll(ctx) {
            self.close_gallery();
            if generation != self.viewer.directory_gen {
                self.stop_slideshow();
            }
            if let Some((id, image)) = self.viewer.previous.take() {
                self.park(id, image);
                self.filmstrip.clear();
            }
            self.reset_document_ui(ctx);
            if restoring {
                self.restore_view(ctx);
            } else if let Some(id) = self.viewer.tabs.active() {
                self.workspace.parked.remove(&id);
            }
        }
        if self.after_trash.is_some() && !self.viewer.loading() {
            self.finish_neighbor(ctx);
        }
        if let Some(action) = self.viewer.route.take() {
            self.request(ctx, action);
        }
        self.sync_dirty();
    }

    pub(super) fn show_tabs(&self) -> bool {
        self.viewer.tabs.entries().len() >= 2 || self.workspace.picking()
    }

    pub(super) fn new_tab_button(&mut self, ui: &mut egui::Ui) {
        if ui
            .add_enabled(
                !self.busy()
                    && (!self.viewer.loading() || self.viewer.keyboard_pending)
                    && self.compare.is_none(),
                egui::Button::new(text(self.language(), Key::NewTab)),
            )
            .clicked()
        {
            match thread::Builder::new()
                .name("viewrs-open".into())
                .spawn(System::pick_open_path)
            {
                Ok(task) => self.workspace.picker = Some(task),
                Err(_) => self.viewer.error = Some(Key::ReadError),
            }
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn tab_bar(&mut self, ui: &mut egui::Ui) {
        if !self.show_tabs() {
            return;
        }
        let mut action = None;
        let close = text(self.language(), Key::CloseTab);
        egui::Panel::top("tabs").show(ui, |ui| {
            Self::tool_row(ui, "tab-strip", |ui| {
                for tab in self.viewer.tabs.entries() {
                    let selected = Some(tab.id) == self.viewer.tabs.active();
                    let name = tab.path.file_name().unwrap_or_default().to_string_lossy();
                    let label = if tab.dirty {
                        format!("*{name}")
                    } else {
                        name.into_owned()
                    };
                    let response = ui
                        .selectable_label(selected, label)
                        .on_hover_text(tab.path.to_string_lossy());
                    if response.clicked() {
                        action = Some(PendingAction::Activate(tab.id));
                    }
                    if ui.small_button(close).clicked() || response.middle_clicked() {
                        action = Some(PendingAction::CloseTab(tab.id));
                    }
                    ui.separator();
                }
                self.new_tab_button(ui);
            });
        });
        if let Some(action) = action {
            self.request(ui.ctx(), action);
        }
    }
}
