use std::{
    collections::{HashMap, HashSet, VecDeque},
    ops::Range,
    sync::{Arc, mpsc},
};

use eframe::egui::{self, Color32, Rect, TextureHandle, pos2, vec2};
use viewrs_codec::{
    CancelToken, DecodeError, DecodeOptions, DecodeRequestId, ThumbnailPool, ThumbnailSubmitError,
};
use viewrs_core::{DirectoryIndex, Language};

use super::gallery::GRID_TEXTURE_CAPACITY;
use crate::i18n::{Key, text};

const CAPACITY: usize = 64;
const PREFETCH: usize = 8;
const HEIGHT: f32 = 56.0;

fn visible(viewport: Rect, stride: f32, count: usize) -> Range<usize> {
    let first = ((viewport.left() / stride).floor() as usize).min(count);
    let end = ((viewport.right() / stride).ceil() as usize).min(count);
    first..end
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Strip,
    Grid,
}

impl View {
    fn limits(self) -> (usize, u32) {
        match self {
            Self::Strip => (CAPACITY, 144),
            Self::Grid => (GRID_TEXTURE_CAPACITY, 256),
        }
    }
}

#[derive(Default)]
struct Textures(VecDeque<(usize, TextureHandle)>);

impl Textures {
    fn touch(&mut self, index: usize) -> bool {
        let Some(pos) = self.0.iter().position(|(i, _)| *i == index) else {
            return false;
        };
        if let Some(entry) = self.0.remove(pos) {
            self.0.push_back(entry);
        }
        true
    }

    fn insert(&mut self, index: usize, capacity: usize, load: impl FnOnce() -> TextureHandle) {
        if self.0.len() >= capacity {
            self.0.pop_front();
        }
        self.0.push_back((index, load()));
    }
}

pub(super) struct Filmstrip {
    pub(super) expanded: bool,
    pool: Arc<ThumbnailPool>,
    options: DecodeOptions,
    replacement: Option<mpsc::Receiver<Result<ThumbnailPool, DecodeError>>>,
    stale: bool,
    generation: Option<u64>,
    view: View,
    current: Option<usize>,
    pending: HashMap<DecodeRequestId, (usize, CancelToken)>,
    failed: HashSet<usize>,
    textures: Textures,
}

impl Filmstrip {
    fn new_pool(ctx: egui::Context) -> Result<ThumbnailPool, DecodeError> {
        ThumbnailPool::new_with_on_event(
            Default::default(),
            Some(Arc::new(move || ctx.request_repaint())),
        )
    }

    pub(super) fn new(ctx: egui::Context) -> Result<Self, DecodeError> {
        Ok(Self {
            expanded: false,
            pool: Arc::new(Self::new_pool(ctx)?),
            options: DecodeOptions::default(),
            replacement: None,
            stale: false,
            generation: None,
            view: View::Strip,
            current: None,
            pending: HashMap::new(),
            failed: HashSet::new(),
            textures: Textures::default(),
        })
    }

    pub(super) fn set_decode_options(&mut self, options: DecodeOptions) {
        self.clear();
        self.options = options;
        self.pool.set_decode_options(options);
    }

    pub(super) fn resetting(&self) -> bool {
        self.replacement.is_some()
    }

    pub(super) fn reset_pool(&mut self, ctx: &egui::Context) -> Result<(), Key> {
        self.clear();
        if self.resetting() {
            return Ok(());
        }
        self.stale = true;
        let old = self.pool.clone();
        let ctx = ctx.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("viewrs-thumbnail-reset".into())
            .spawn(move || {
                old.shutdown();
                let _ = tx.send(Self::new_pool(ctx.clone()));
                ctx.request_repaint();
            })
            .map_err(|_| Key::ThumbnailFailed)?;
        self.replacement = Some(rx);
        Ok(())
    }

    pub(super) fn poll_reset(&mut self, ctx: &egui::Context) -> Result<(), Key> {
        let Some(rx) = &self.replacement else {
            return Ok(());
        };
        let result = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(40));
                return Ok(());
            }
            result => result,
        };
        self.replacement = None;
        self.pool = Arc::new(
            result
                .ok()
                .and_then(Result::ok)
                .ok_or(Key::ThumbnailFailed)?,
        );
        self.pool.set_decode_options(self.options);
        self.stale = false;
        Ok(())
    }

    pub(super) fn clear(&mut self) {
        for (_, (_, cancel)) in self.pending.drain() {
            cancel.cancel();
        }
        self.generation = None;
        self.current = None;
        self.textures.0.clear();
        self.failed.clear();
    }

    fn prepare(&mut self, generation: u64, view: View) {
        if self.generation != Some(generation) || self.view != view {
            self.clear();
            self.generation = Some(generation);
            self.view = view;
        }
    }

    pub(super) fn update_grid(
        &mut self,
        ctx: &egui::Context,
        dir: &DirectoryIndex,
        generation: u64,
        range: Range<usize>,
        columns: usize,
    ) {
        self.prepare(generation, View::Grid);
        self.update(ctx, dir, range, 2 * columns);
    }

    pub(super) fn preview(
        &self,
        ctx: &egui::Context,
        path: &std::path::Path,
    ) -> Option<TextureHandle> {
        if self.stale {
            return None;
        }
        let pixels = [View::Grid, View::Strip]
            .into_iter()
            .find_map(|view| self.pool.peek_cached(path, view.limits().1))?;
        Some(ctx.load_texture(
            "navigation-preview",
            super::workspace::color_image(&pixels),
            egui::TextureOptions::LINEAR,
        ))
    }

    pub(super) fn texture(&self, index: usize) -> Option<&TextureHandle> {
        self.textures
            .0
            .iter()
            .find(|(i, _)| *i == index)
            .map(|(_, texture)| texture)
    }

    pub(super) fn failed(&self, index: usize) -> bool {
        self.failed.contains(&index)
    }

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        directory: Option<&DirectoryIndex>,
        generation: u64,
        fullscreen: bool,
        language: Language,
    ) -> Option<usize> {
        let Some(dir) = directory.filter(|dir| !dir.is_empty() && self.expanded && !fullscreen)
        else {
            self.clear();
            while self.pool.try_recv().is_some() {}
            return None;
        };
        self.prepare(generation, View::Strip);
        let height = (ui.available_height() - 62.0).clamp(18.0, HEIGHT);
        egui::Panel::bottom("filmstrip")
            .resizable(false)
            .exact_size(height + 14.0)
            .show(ui, |ui| {
                let width = ui.available_width();
                // Keep the viewport plus both prefetch margins within the texture budget.
                let stride = (width / (CAPACITY - 2 * PREFETCH - 1) as f32).max(76.0);
                let mut scroll = egui::ScrollArea::horizontal().auto_shrink([false, false]);
                if self.current != dir.current_index() {
                    self.current = dir.current_index();
                    if let Some(index) = self.current {
                        let x = (index as f32 + 0.5) * stride - width * 0.5;
                        scroll = scroll.horizontal_scroll_offset(
                            x.clamp(0.0, (dir.len() as f32 * stride - width).max(0.0)),
                        );
                    }
                }
                scroll
                    .show_viewport(ui, |ui, viewport| {
                        ui.set_min_size(vec2(stride * dir.len() as f32, height));
                        let range = visible(viewport, stride, dir.len());
                        self.update(ui.ctx(), dir, range.clone(), PREFETCH);
                        let mut clicked = None;
                        for index in range {
                            let origin = ui.min_rect().min + vec2(index as f32 * stride, 0.0);
                            let rect =
                                Rect::from_min_size(origin, vec2(stride, height)).shrink(2.0);
                            let name = dir.entries()[index]
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy();
                            let selected = Some(index) == self.current;
                            let response = ui.interact(
                                rect,
                                ui.scope_id().with((generation, index)),
                                egui::Sense::click(),
                            );
                            response.widget_info(|| {
                                egui::WidgetInfo::selected(
                                    egui::Role::Button,
                                    ui.is_enabled(),
                                    selected,
                                    name.as_ref(),
                                )
                            });
                            let visuals = ui.style().interact_selectable(&response, selected);
                            ui.painter().rect_filled(rect, 3.0, visuals.bg_fill);
                            if let Some(texture) = self.texture(index) {
                                let size = texture.resolution_vec2();
                                let scale = ((rect.width() - 6.0) / size.x)
                                    .min((rect.height() - 6.0) / size.y);
                                ui.painter().image(
                                    texture.id(),
                                    Rect::from_center_size(rect.center(), size * scale),
                                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            }
                            if response.clicked() && !selected {
                                clicked = Some(index);
                            }
                            if self.failed.contains(&index) {
                                response.on_hover_text(text(language, Key::ThumbnailFailed));
                            } else {
                                response.on_hover_text(name);
                            }
                        }
                        clicked
                    })
                    .inner
            })
            .inner
    }

    fn update(
        &mut self,
        ctx: &egui::Context,
        dir: &DirectoryIndex,
        range: Range<usize>,
        margin: usize,
    ) {
        if self.stale {
            return;
        }
        let (capacity, edge) = self.view.limits();
        let window =
            range.start.saturating_sub(margin)..dir.len().min(range.end.saturating_add(margin));
        debug_assert!(window.len() <= capacity);
        self.pending.retain(|_, (index, cancel)| {
            if window.contains(index) {
                true
            } else {
                cancel.cancel();
                false
            }
        });
        self.failed.retain(|index| window.contains(index));
        for index in window.clone() {
            self.textures.touch(index);
        }
        while let Some(event) = self.pool.try_recv() {
            let Some((index, _)) = self.pending.remove(&event.request_id) else {
                continue;
            };
            if event.max_edge != edge || dir.entries().get(index) != Some(&event.path) {
                continue;
            }
            match event.result {
                Ok(pixels) => {
                    let size = [pixels.width() as usize, pixels.height() as usize];
                    let image = egui::ColorImage::from_rgba_unmultiplied(size, pixels.as_bytes());
                    self.textures.insert(index, capacity, || {
                        ctx.load_texture("thumbnail", image, egui::TextureOptions::LINEAR)
                    });
                }
                Err(_) => {
                    self.failed.insert(index);
                }
            }
        }
        let before = (window.start..range.start).rev();
        let after = range.end..window.end;
        for index in range.chain(before).chain(after) {
            if self.texture(index).is_some()
                || self.failed.contains(&index)
                || self.pending.values().any(|(i, _)| *i == index)
            {
                continue;
            }
            let cancel = CancelToken::new();
            match self
                .pool
                .submit(dir.entries()[index].clone(), edge, cancel.clone())
            {
                Ok(id) => {
                    self.pending.insert(id, (index, cancel));
                }
                Err(ThumbnailSubmitError::Full) => break,
                Err(ThumbnailSubmitError::ShutDown) => {
                    self.failed.insert(index);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn file_change_retires_thumbnail_cache_even_if_size_and_timestamp_match() {
        use std::{
            fs,
            time::{Duration, Instant},
        };
        let ctx = egui::Context::default();
        let mut strip = Filmstrip::new(ctx.clone()).unwrap();
        let album = crate::app::tests::Album::new();
        let path = album.image("1.pbm");
        let timestamp = fs::metadata(&path).unwrap().modified().unwrap();
        let read = |strip: &Filmstrip| {
            strip
                .pool
                .submit(path.clone(), 144, CancelToken::new())
                .unwrap();
            strip.pool.recv().unwrap()
        };
        let before = read(&strip).result.unwrap();
        assert!(read(&strip).from_cache);
        fs::write(&path, b"P1\n1 1\n1\n").unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(timestamp)
            .unwrap();
        strip.reset_pool(&ctx).unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        while strip.resetting() {
            strip.poll_reset(&ctx).unwrap();
            assert!(Instant::now() < end);
            std::thread::yield_now();
        }
        let after = read(&strip);
        assert!(!after.from_cache);
        assert_ne!(before.as_bytes(), after.result.unwrap().as_bytes());
    }

    #[test]
    fn viewport_requests_only_visible_and_eight_neighbors_and_cancels_old_work() {
        let ctx = egui::Context::default();
        let dir = DirectoryIndex::from_paths(
            (0..200).map(|i| PathBuf::from(format!("missing/{i}.png"))),
            None,
        );
        let mut strip = Filmstrip::new(ctx.clone()).unwrap();
        let viewport = Rect::from_min_size(pos2(761.0, 0.0), vec2(304.0, HEIGHT));
        let range = visible(viewport, 76.0, dir.len());
        assert_eq!(range, 10..15);
        strip.update(&ctx, &dir, range, PREFETCH);
        let mut indices: Vec<_> = strip.pending.values().map(|(i, _)| *i).collect();
        indices.sort_unstable();
        assert_eq!(indices, (2..23).collect::<Vec<_>>());
        let tokens: Vec<_> = strip
            .pending
            .values()
            .map(|(_, token)| token.clone())
            .collect();
        strip.update(&ctx, &dir, 197..200, PREFETCH);
        assert!(tokens.iter().all(CancelToken::is_cancelled));
        assert_eq!(strip.pending.len(), 11);
        assert!(strip.pending.values().all(|(i, _)| (189..200).contains(i)));
        strip.clear();
        assert!(strip.pending.is_empty());
    }

    #[test]
    fn texture_budget_evicts_least_recently_used_and_clears_on_directory_change() {
        let ctx = egui::Context::default();
        let mut strip = Filmstrip::new(ctx.clone()).unwrap();
        let texture = || {
            ctx.load_texture(
                "test",
                egui::ColorImage::filled([1, 1], Color32::WHITE),
                egui::TextureOptions::LINEAR,
            )
        };
        for i in 0..CAPACITY {
            strip.textures.insert(i, CAPACITY, texture);
        }
        assert!(strip.textures.touch(0));
        strip.textures.insert(CAPACITY, CAPACITY, texture);
        assert_eq!(strip.textures.0.len(), CAPACITY);
        assert!(!strip.textures.touch(1));
        assert!(strip.textures.touch(0));
        strip.expanded = true;
        strip.generation = Some(1);
        let dir = DirectoryIndex::from_paths([PathBuf::from("missing/other.png")], None);
        let mut output = ctx.run_ui(Default::default(), |ui| {
            strip.show(ui, Some(&dir), 2, false, Language::EnUs);
        });
        output.textures_delta.clear();
        assert!(strip.textures.0.is_empty());
        assert_eq!(strip.current, Some(0));
    }
}

#[cfg(test)]
#[path = "filmstrip/grid_tests.rs"]
mod grid_tests;
