use super::gallery_host::{view_frame, view_island};
use crate::ui::{icons::Icon, theme::GlassTheme, widgets::delayed_tooltip};
mod prepare;
use super::{
    Key, Viewrs,
    canvas::View,
    document::{Snapshot, load_texture},
    egui, text,
};
use prepare::Input;
pub(super) use prepare::Worker;
use std::{
    path::PathBuf,
    sync::{Arc, mpsc},
};
use viewrs_codec::{CancelToken, DecodeRequestId, DecodedMedia, MediaDecodeEvent};
use viewrs_core::{
    CompareLayout, CompareSlot, CompareSyncMode, ImageSize, TabId, ViewportSize, WheelBehavior,
    ZoomLimits,
};

#[derive(Clone)]
enum Source {
    File(PathBuf),
    Tab(TabId),
}

struct Slot {
    source: Option<Source>,
    frame: usize,
    request: Option<DecodeRequestId>,
    cancel: CancelToken,
    input: Option<Arc<Input>>,
    response: Option<mpsc::Receiver<Result<egui::ColorImage, Key>>>,
    texture: Option<egui::TextureHandle>,
    error: Option<Key>,
    view: Option<View>,
    rect: egui::Rect,
}

impl Default for Slot {
    fn default() -> Self {
        Self {
            source: None,
            frame: 0,
            request: None,
            cancel: CancelToken::new(),
            input: None,
            response: None,
            texture: None,
            error: None,
            view: None,
            rect: egui::Rect::NOTHING,
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl Slot {
    fn poll(&mut self, ctx: &egui::Context, worker: &Worker, raster: &super::raster::Raster) {
        let Some(input) = &self.input else {
            return;
        };
        if self.response.is_none() {
            let target = if let Input::Media(media, _) = input.as_ref()
                && let DecodedMedia::Vector(svg) = media.as_ref()
            {
                if !self.rect.is_positive() {
                    return;
                }
                let size = svg.size();
                let scale = (self.rect.width() as f64 / size.width as f64)
                    .min(self.rect.height() as f64 / size.height as f64)
                    * f64::from(ctx.pixels_per_point());
                Some(raster.target(size, scale))
            } else {
                None
            };
            match worker.submit(input, target, &self.cancel) {
                Ok(receiver) => self.response = receiver,
                Err(error) => {
                    self.input = None;
                    self.error = Some(error);
                    return;
                }
            }
        }
        let Some(result) = self.response.as_ref().map(mpsc::Receiver::try_recv) else {
            return;
        };
        match result {
            Ok(Ok(pixels)) => self.texture = Some(load_texture(ctx, pixels)),
            Ok(Err(error)) => self.error = Some(error),
            Err(mpsc::TryRecvError::Disconnected) => self.error = Some(Key::DecodeError),
            Err(mpsc::TryRecvError::Empty) => return,
        }
        self.response = None;
        self.input = None;
    }

    fn metrics(&self, ppp: f64) -> Option<CompareSlot> {
        let [width, height] = self.texture.as_ref()?.resolution();
        if !self.rect.is_positive() {
            return None;
        }
        Some(CompareSlot {
            image: ImageSize {
                width: width as u32,
                height: height as u32,
            },
            viewport: ViewportSize {
                width: self.rect.width().into(),
                height: self.rect.height().into(),
            },
            pixels_per_point: ppp,
            limits: ZoomLimits::default(),
        })
    }
}

pub(super) struct Compare {
    slots: Vec<Slot>,
    driver: usize,
    sync: bool,
    mode: CompareSyncMode,
}

impl Compare {
    fn synchronize(&mut self, ppp: f64) {
        if !self.sync {
            return;
        }
        let mut ready = self
            .slots
            .iter()
            .enumerate()
            .filter_map(|(index, slot)| {
                Some((index, slot.metrics(ppp)?, slot.view.as_ref()?.transform))
            })
            .collect::<Vec<_>>();
        let Some(master) = ready.iter().position(|(index, _, _)| *index == self.driver) else {
            return;
        };
        ready.swap(0, master);
        let layout = match ready.as_slice() {
            [a, b] => CompareLayout::Two([a.1, b.1]),
            [a, b, c] => CompareLayout::Three([a.1, b.1, c.1]),
            [a, b, c, d] => CompareLayout::Four([a.1, b.1, c.1, d.1]),
            _ => return,
        };
        if let Ok(transforms) = layout.sync(ready[0].2, self.mode) {
            for ((index, _, _), transform) in ready.into_iter().zip(transforms).skip(1) {
                if let Some(view) = self.slots[index].view.as_mut() {
                    view.sync(transform);
                }
            }
        }
    }

    fn rect(&self, index: usize, area: egui::Rect) -> egui::Rect {
        let (columns, rows) = match self.slots.len() {
            4 => (2, 2),
            n => (n, 1),
        };
        let size = egui::vec2(area.width() / columns as f32, area.height() / rows as f32);
        let offset = egui::vec2(
            (index % columns) as f32 * size.x,
            (index / columns) as f32 * size.y,
        );
        egui::Rect::from_min_size(area.min + offset, size).shrink(2.)
    }
}

impl Viewrs {
    pub(super) fn enter_compare(&mut self, ctx: &egui::Context) {
        if !self.editable() || self.color.open || !self.commit_text(ctx) {
            return;
        }
        if self.compare_worker.is_none() {
            match Worker::new(ctx.clone(), self.viewer.raster.limits) {
                Ok(worker) => self.compare_worker = Some(worker),
                Err(_) => {
                    self.viewer.error = Some(Key::DecodeError);
                    return;
                }
            }
        }
        let Some(id) = self.viewer.tabs.active() else {
            return;
        };
        let Some(image) = self.viewer.current_image.take() else {
            return;
        };
        self.stop_slideshow();
        let current = image.session.source.clone();
        self.viewer.cancel_pending();
        self.filmstrip.clear();
        self.park(id, image);
        self.reset_document_ui(ctx);
        self.canvas.release_checker();
        self.compare = Some(Compare {
            slots: vec![Slot::default(), Slot::default()],
            driver: 0,
            sync: true,
            mode: CompareSyncMode::Relative,
        });
        self.replace_slot(ctx, 0, Source::Tab(id), Some(current));
        self.fill_slots(ctx, 1, false);
        ctx.request_repaint();
    }

    pub(super) fn exit_compare(&mut self, ctx: &egui::Context) {
        if self.compare.take().is_some() {
            self.load_active(ctx);
        }
    }

    fn compare_directory(&self) -> Option<&viewrs_core::DirectoryIndex> {
        self.workspace
            .parked
            .get(&self.viewer.tabs.active()?)?
            .directory
            .as_ref()
    }

    fn fill_slots(&mut self, ctx: &egui::Context, start: usize, tabs: bool) {
        let Some(count) = self.compare.as_ref().map(|c| c.slots.len()) else {
            return;
        };
        let mut sources = Vec::new();
        if tabs {
            let entries = self.viewer.tabs.entries();
            if let Some(active) = entries
                .iter()
                .position(|entry| Some(entry.id) == self.viewer.tabs.active())
            {
                sources.extend(
                    entries
                        .iter()
                        .cycle()
                        .skip(active)
                        .take(entries.len().min(count))
                        .map(|entry| Source::Tab(entry.id)),
                );
            }
        } else if let Some(dir) = self.compare_directory()
            && let Some(active) = dir.current_index()
        {
            sources.extend(
                dir.entries()
                    .iter()
                    .cycle()
                    .skip(active)
                    .take(dir.len().min(count))
                    .cloned()
                    .map(Source::File),
            );
        }
        for i in start..count {
            if let Some(source) = sources.get(i) {
                self.replace_slot(ctx, i, source.clone(), None);
            } else if let Some(compare) = &mut self.compare {
                compare.slots[i] = Slot::default();
            }
        }
    }

    fn resize_compare(&mut self, ctx: &egui::Context, count: usize) {
        if !(2..=4).contains(&count) {
            return;
        }
        let Some(compare) = &mut self.compare else {
            return;
        };
        let old = compare.slots.len();
        compare.slots.resize_with(count, Slot::default);
        compare.driver = compare.driver.min(count - 1);
        self.fill_slots(ctx, old, false);
    }

    fn replace_slot(
        &mut self,
        ctx: &egui::Context,
        index: usize,
        source: Source,
        current: Option<Arc<Snapshot>>,
    ) {
        let Some(slot) = self.compare.as_mut().and_then(|c| c.slots.get_mut(index)) else {
            return;
        };
        *slot = Slot::default();
        slot.source = Some(source.clone());
        let path = match source {
            Source::File(path) => path,
            Source::Tab(id) => {
                let Some(tab) = self.workspace.parked.get(&id) else {
                    return;
                };
                if let Some(edit) = &tab.edited {
                    slot.input = Some(Arc::new(Input::Edited(
                        edit.work.state.pixels.clone(),
                        edit.work.state.annotations.clone(),
                        crate::platform::annotation_fonts(ctx).raster.clone(),
                    )));
                    return;
                }
                if let Some(snapshot) = current {
                    slot.input = Some(Arc::new(Input::Media(
                        snapshot.media.clone(),
                        snapshot.frame,
                    )));
                    return;
                }
                slot.frame = tab.playback.index;
                let Some(entry) = self
                    .viewer
                    .tabs
                    .entries()
                    .iter()
                    .find(|entry| entry.id == id)
                else {
                    return;
                };
                entry.path.clone()
            }
        };
        slot.request = Some(
            self.viewer
                .decode_pool
                .submit_media(path, slot.cancel.clone()),
        );
    }

    fn poll_compare(&mut self, ctx: &egui::Context) {
        let (Some(compare), Some(worker)) = (&mut self.compare, &self.compare_worker) else {
            return;
        };
        while let Some(event) = self.viewer.decode_pool.try_recv_media() {
            let Some(slot) = compare
                .slots
                .iter_mut()
                .find(|s| s.request == Some(event.request_id()))
            else {
                continue;
            };
            slot.request = None;
            match event {
                MediaDecodeEvent::Ready { media, .. } => {
                    slot.input = Some(Arc::new(Input::Media(media, slot.frame)));
                }
                MediaDecodeEvent::Failed { error, .. } => {
                    slot.error = Some(super::viewer::decode_error(error))
                }
                MediaDecodeEvent::Cancelled { .. } => slot.error = Some(Key::Cancelled),
            }
        }
        for slot in &mut compare.slots {
            slot.poll(ctx, worker, &self.viewer.raster);
        }
    }
}

impl Viewrs {
    pub(super) fn show_compare(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let lang = self.language();
        let label = |key| text(lang, key);
        let Some(compare) = &self.compare else {
            return;
        };
        let old_count = compare.slots.len();
        let mut count = old_count;
        let mut fill = None;
        let mut exit = false;
        let mut sync = compare.sync;
        let mut mode = compare.mode;
        view_island(ui, |ui| {
            exit = self
                .tool_button(ui, Icon::Back, Key::ExitCompare, false, true)
                .clicked();
            let slots = self.tool_button(ui, Icon::Compare, Key::CompareView, false, true);
            egui::Popup::menu(&slots).show(|ui| {
                for (size, key) in [
                    (2, Key::CompareTwo),
                    (3, Key::CompareThree),
                    (4, Key::CompareFour),
                ] {
                    ui.selectable_value(&mut count, size, label(key));
                }
                ui.menu_button(label(Key::CompareFill), |ui| {
                    for (tabs, key) in [(false, Key::CompareFolder), (true, Key::CompareTabs)] {
                        if ui.button(label(key)).clicked() {
                            fill = Some(tabs);
                            ui.close();
                        }
                    }
                });
            });
            let settings = self.tool_button(ui, Icon::Adjust, Key::CompareSync, sync, true);
            egui::Popup::menu(&settings).show(|ui| {
                ui.checkbox(&mut sync, label(Key::CompareSync));
                ui.add_enabled_ui(sync, |ui| {
                    ui.selectable_value(
                        &mut mode,
                        CompareSyncMode::Relative,
                        label(Key::RelativeSync),
                    );
                    ui.selectable_value(&mut mode, CompareSyncMode::Pixel, label(Key::PixelSync));
                });
            });
            if self
                .tool_button(ui, Icon::Fullscreen, Key::Fullscreen, self.fullscreen, true)
                .clicked()
            {
                self.toggle_fullscreen(&ctx);
            }
        });
        if exit {
            self.exit_compare(&ctx);
            return;
        }
        if let Some(compare) = &mut self.compare {
            compare.sync = sync;
            compare.mode = mode;
        }
        if count != old_count {
            self.resize_compare(&ctx, count);
        }
        if let Some(tabs) = fill {
            self.fill_slots(&ctx, 0, tabs);
        }
        egui::CentralPanel::default()
            .frame(view_frame(ui))
            .show(ui, |ui| {
                let area = ui.available_rect_before_wrap();
                for index in 0..count {
                    let Some(compare) = &self.compare else {
                        return;
                    };
                    let rect = compare.rect(index, area);
                    if !rect.is_positive() {
                        continue;
                    }
                    let mut child = ui.new_child(
                        egui::UiBuilder::new()
                            .id_salt(("compare", index))
                            .max_rect(rect),
                    );
                    child.set_clip_rect(rect);
                    self.compare_header(&mut child, index);
                    if let Some(compare) = &mut self.compare {
                        compare.slots[index].rect = child.available_rect_before_wrap();
                    }
                }
                self.poll_compare(&ctx);
                if let Some(compare) = &mut self.compare {
                    compare.paint(ui, lang);
                }
            });
    }

    fn compare_header(&mut self, ui: &mut egui::Ui, index: usize) {
        let lang = self.language();
        let label = |key| text(lang, key);
        let entries = self.viewer.tabs.entries();
        let directory = self.compare_directory();
        let mut chosen = None;
        let Some(slot) = self
            .compare
            .as_ref()
            .and_then(|compare| compare.slots.get(index))
        else {
            return;
        };
        let path = match &slot.source {
            Some(Source::File(path)) => Some(path),
            Some(Source::Tab(id)) => entries
                .iter()
                .find(|entry| entry.id == *id)
                .map(|entry| &entry.path),
            None => None,
        };
        ui.horizontal(|ui| {
            let theme = GlassTheme::from_ui(ui);
            let choose = self.tool_button(ui, Icon::NewTab, Key::CompareChoose, false, true);
            egui::Popup::menu(&choose).show(|ui| {
                ui.set_max_width(240.);
                egui::ScrollArea::vertical()
                    .max_height((ui.ctx().content_rect().height() * 0.45).min(360.))
                    .show(ui, |ui| {
                        ui.strong(label(Key::CompareTabs));
                        for entry in entries {
                            let name = entry.path.file_name().unwrap_or_default().to_string_lossy();
                            let caption = if entry.dirty {
                                format!("*{name}")
                            } else {
                                name.into_owned()
                            };
                            let tab = ui.button(caption);
                            delayed_tooltip(&tab, &theme, &entry.path.to_string_lossy(), None);
                            if tab.clicked() {
                                chosen = Some(Source::Tab(entry.id));
                                ui.close();
                            }
                        }
                        if let Some(dir) = directory
                            && let Some(current) = dir.current_index()
                        {
                            ui.separator();
                            ui.strong(label(Key::CompareFolder));
                            for path in &dir.entries()
                                [current.saturating_sub(3)..dir.len().min(current + 4)]
                            {
                                if ui
                                    .button(path.file_name().unwrap_or_default().to_string_lossy())
                                    .clicked()
                                {
                                    chosen = Some(Source::File(path.clone()));
                                    ui.close();
                                }
                            }
                        }
                    });
            });
            if let Some(path) = path {
                let title = ui.add(
                    egui::Label::new(path.file_name().unwrap_or_default().to_string_lossy())
                        .truncate(),
                );
                delayed_tooltip(&title, &theme, &path.to_string_lossy(), None);
            }
        });
        if let Some(source) = chosen {
            self.replace_slot(ui.ctx(), index, source, None);
            ui.ctx().request_repaint();
        }
    }
}

impl Compare {
    fn paint(&mut self, ui: &mut egui::Ui, lang: viewrs_core::Language) {
        let ppp = f64::from(ui.ctx().pixels_per_point());
        let interactive = !egui::Popup::is_any_open(ui.ctx());
        for (index, slot) in self.slots.iter_mut().enumerate() {
            let Some(metrics) = slot.metrics(ppp) else {
                continue;
            };
            let response = ui.interact(
                slot.rect,
                ui.scope_id().with(("compare-canvas", index)),
                egui::Sense::click_and_drag(),
            );
            let image = metrics.image;
            if slot.view.is_none() {
                slot.view = View::fit(image, metrics.viewport, ppp);
            }
            if let Some(view) = &mut slot.view {
                view.resize(image, metrics.viewport, ppp);
                let before = view.transform;
                let wheel = interactive.then_some(WheelBehavior::Zoom);
                view.interact(&response, image, None, interactive, wheel);
                if view.transform != before || response.clicked() {
                    self.driver = index;
                }
            }
        }
        self.synchronize(ppp);
        for slot in &self.slots {
            let rect = slot.rect;
            if !rect.is_positive() {
                continue;
            }
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 0, ui.visuals().extreme_bg_color);
            if let (Some(view), Some(texture), Some(metrics)) =
                (&slot.view, &slot.texture, slot.metrics(ppp))
                && let Some(bounds) = view.transform.image_bounds_in_screen(metrics.image)
            {
                let absolute =
                    |p: viewrs_core::ScreenPoint| rect.min + egui::vec2(p.x as f32, p.y as f32);
                painter.image(
                    texture.id(),
                    egui::Rect::from_min_max(absolute(bounds.min), absolute(bounds.max)),
                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                    egui::Color32::WHITE,
                );
            } else {
                let message = slot.error.unwrap_or(if slot.source.is_none() {
                    Key::CompareChoose
                } else {
                    Key::Loading
                });
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    text(lang, message),
                    egui::FontId::proportional(14.),
                    ui.visuals().text_color(),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests;
