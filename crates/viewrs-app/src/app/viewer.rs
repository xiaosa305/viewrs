use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use super::guard::PendingAction;
use eframe::egui::{self, Key as InputKey};
use viewrs_codec::{
    CancelToken, DecodeError, DecodeOptions, DecodePool, DecodePoolConfig, DecodeRequestId,
    DecodedMedia, ImageFormat, MediaDecodeEvent,
};
use viewrs_core::{DirectoryIndex, MAX_TABS, TabId, TabManager, WrapMode};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum OpenMode {
    #[default]
    Replace,
    NewTab,
    Resolve,
    Restore(usize),
}

use super::document::EditSession;
use super::scan::{self, OpenEvent, Scanner};
use super::{media::Playback, raster::Raster};
use crate::i18n::Key;

pub(super) struct LoadedImage {
    pub path: PathBuf,
    pub session: EditSession,
    pub icc_enabled: bool,
    pub directory: Option<DirectoryIndex>,
    pub unfiltered: Option<DirectoryIndex>,
    pub playback: Playback,
    pub frozen: bool,
    pub committed: bool,
}

const QUIET: Duration = Duration::from_millis(50);
const LOADING_DELAY: Duration = Duration::from_millis(150);

pub(super) fn frame_time(ctx: &egui::Context) -> Duration {
    Duration::try_from_secs_f64(ctx.input(|input| input.time)).unwrap_or_default()
}

pub(super) struct Viewer {
    pub tabs: TabManager,
    pub route: Option<PendingAction>,
    pub previous: Option<(TabId, LoadedImage)>,
    mode: OpenMode,
    pub current_image: Option<LoadedImage>,
    pub error: Option<Key>,
    pub raster: Raster,
    opening: Option<PathBuf>,
    scanner: Scanner,
    open_gen: u64,
    pub directory_gen: u64,
    scan_cancel: Option<CancelToken>,
    pub(super) decode_pool: DecodePool,
    pub(super) options: DecodeOptions,
    pub(super) active_decode: Option<DecodeRequestId>,
    pending_directory: Option<Result<DirectoryIndex, Key>>,
    pending_position: Option<usize>,
    pub keyboard_pending: bool,
    preloads: Vec<CancelToken>,
    nav_direction: isize,
    decode_started_at: Option<Instant>,
    decode_after: Option<Duration>,
    pub transition: Option<egui::TextureHandle>,
}

pub(super) fn decode_error(error: DecodeError) -> Key {
    match error {
        DecodeError::Io { source, .. } => scan::io_message(source),
        DecodeError::FeatureDisabled(ImageFormat::Heic) => Key::HeicDisabled,
        DecodeError::FeatureDisabled(ImageFormat::Raw) => Key::RawDisabled,
        DecodeError::UnsupportedFormat => Key::Unsupported,
        DecodeError::LimitExceeded => Key::TooLarge,
        _ => Key::DecodeError,
    }
}

impl Viewer {
    pub fn new(
        ctx: egui::Context,
        max_dimension: u32,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let wake = Arc::new(move || ctx.request_repaint());
        let mut config = DecodePoolConfig {
            on_event: Some(wake.clone()),
            ..Default::default()
        };
        config.limits.max_width = config.limits.max_width.min(max_dimension);
        config.limits.max_height = config.limits.max_height.min(max_dimension);
        Ok(Self {
            tabs: Default::default(),
            route: None,
            previous: None,
            mode: Default::default(),
            current_image: None,
            error: None,
            raster: Raster::new(config.limits, wake.clone())?,
            opening: None,
            decode_pool: DecodePool::new(config)?,
            options: DecodeOptions::default(),
            scanner: Scanner::new(wake)?,
            open_gen: 0,
            directory_gen: 0,
            scan_cancel: None,
            active_decode: None,
            pending_directory: None,
            pending_position: None,
            keyboard_pending: false,
            preloads: Vec::new(),
            nav_direction: 0,
            decode_started_at: None,
            decode_after: None,
            transition: None,
        })
    }

    pub(super) fn displayed_position(&self) -> Option<usize> {
        if self.keyboard_pending && self.pending_position.is_some() {
            return self.pending_position;
        }
        self.directory()?.current_index()
    }

    pub fn title(&self, app_title: &str) -> String {
        let Some(image) = &self.current_image else {
            return app_title.into();
        };
        if self.keyboard_pending
            && let Some(index) = self.pending_position
            && let Some(dir) = &image.directory
            && let Some(path) = dir.entries().get(index)
        {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            return format!("{name} ({}/{}) - {app_title}", index + 1, dir.len());
        }
        let name = image.path.file_name().unwrap_or_default().to_string_lossy();
        if let Some(directory) = &image.directory
            && let Some(position) = directory.position_one_based()
        {
            format!("{name} ({position}/{}) - {app_title}", directory.len())
        } else {
            format!("{name} - {app_title}")
        }
    }

    pub fn loading(&self) -> bool {
        self.active_decode.is_some() || self.scan_cancel.is_some() || self.decode_after.is_some()
    }

    pub fn cancel_pending(&mut self) {
        self.mode = OpenMode::Replace;
        self.route = None;
        self.decode_pool.cancel_current();
        self.raster.cancel();
        self.opening = None;
        if let Some(token) = self.scan_cancel.take() {
            token.cancel();
        }
        for token in self.preloads.drain(..) {
            token.cancel();
        }
        self.active_decode = None;
        self.pending_position = None;
        self.keyboard_pending = false;
        self.decode_after = None;
        self.decode_started_at = None;
        self.nav_direction = 0;
        self.transition = None;
        self.pending_directory = None;
    }

    pub fn open(&mut self, paths: Vec<PathBuf>) {
        self.open_as(paths, OpenMode::Replace);
    }

    pub fn reopening(&self) -> bool {
        matches!(self.mode, OpenMode::Restore(_))
    }

    pub(super) fn open_neighbor(&mut self, path: PathBuf) {
        self.cancel_pending();
        self.mode = OpenMode::NewTab;
        self.start_decode(path);
    }

    pub fn reopen(&mut self, path: PathBuf, frame: usize) {
        self.cancel_pending();
        self.mode = OpenMode::Restore(frame);
        self.start_decode(path);
    }

    pub fn open_as(&mut self, paths: Vec<PathBuf>, mode: OpenMode) {
        self.cancel_pending();
        self.mode = mode;
        self.open_gen = self.open_gen.wrapping_add(1);
        let cancel = CancelToken::new();
        match self.scanner.start(scan::Request {
            open_gen: self.open_gen,
            paths,
            cancel: cancel.clone(),
        }) {
            Ok(()) => self.scan_cancel = Some(cancel),
            Err(error) => self.error = Some(error),
        }
    }

    pub fn directory(&self) -> Option<&DirectoryIndex> {
        self.current_image.as_ref()?.directory.as_ref()
    }

    pub fn selectable(&self, index: usize) -> bool {
        self.directory().is_some_and(|dir| {
            index < dir.len() && Some(index) != self.pending_position.or(dir.current_index())
        })
    }

    pub fn navigation_target(&mut self, key: InputKey) -> Option<usize> {
        let directory = self.current_image.as_mut()?.directory.as_mut()?;
        let displayed = directory.current_index()?;
        // 连按方向键从待显示位置继续，只有解码成功才提交显示游标。
        let from = self.pending_position.unwrap_or(displayed);
        directory.select_index(from);
        match key {
            InputKey::ArrowRight | InputKey::PageDown => directory.next(WrapMode::Wrap),
            InputKey::ArrowLeft | InputKey::PageUp => directory.prev(WrapMode::Wrap),
            InputKey::Home => directory.first(),
            InputKey::End => directory.last(),
            _ => None,
        };
        let target = directory.current_index();
        directory.select_index(displayed);
        target.filter(|&index| index != from)
    }

    fn start_decode(&mut self, path: PathBuf) {
        self.decode_started_at = Some(Instant::now());
        self.active_decode = Some(self.decode_pool.request_current_media(path));
    }

    pub fn indicator_delay(&self, now: Instant) -> Option<Duration> {
        self.decode_started_at
            .map(|start| LOADING_DELAY.saturating_sub(now.saturating_duration_since(start)))
    }

    pub fn extend_quiet_window(&mut self, now: Duration) {
        if self.decode_after.is_some() {
            self.decode_after = Some(now + QUIET);
        }
    }

    pub fn set_direction(&mut self, key: InputKey) {
        self.nav_direction = match key {
            InputKey::ArrowRight | InputKey::PageDown => 1,
            InputKey::ArrowLeft | InputKey::PageUp => -1,
            _ => 0,
        };
    }

    pub fn navigate(&mut self, key: InputKey) {
        let Some(target) = self.navigation_target(key) else {
            return;
        };
        self.select(target);
        self.set_direction(key);
    }

    pub fn select(&mut self, target: usize) {
        if let Some(path) = self.begin_selection(target) {
            self.start_decode(path);
        }
    }

    pub fn keyboard_select(
        &mut self,
        ctx: &egui::Context,
        strip: &super::filmstrip::Filmstrip,
        target: usize,
        key: InputKey,
        repeat: bool,
    ) {
        let previous = self.transition.take();
        let Some(path) = self.begin_selection(target) else {
            return;
        };
        self.set_direction(key);
        self.keyboard_pending = true;
        let cached = self.decode_pool.has_cached_media(&path);
        self.transition = if cached {
            previous
        } else {
            strip.preview(ctx, &path).or(previous)
        };
        if repeat && !cached {
            self.decode_after = Some(frame_time(ctx) + QUIET);
        } else {
            self.start_decode(path);
        }
    }

    fn begin_selection(&mut self, target: usize) -> Option<PathBuf> {
        let directory = self.directory()?;
        let displayed = directory.current_index();
        let path = directory.entries().get(target)?.clone();
        self.cancel_pending();
        if Some(target) == displayed {
            return None;
        }
        self.pending_position = Some(target);
        self.error = None;
        Some(path)
    }

    fn preload_offsets(&self) -> &'static [isize] {
        match self.nav_direction {
            1 => &[1, 2, 3, -1],
            -1 => &[-1, -2, -3, 1],
            _ => &[1, -1],
        }
    }

    pub fn preload(&mut self) {
        let Some(directory) = self
            .current_image
            .as_ref()
            .and_then(|image| image.directory.as_ref())
        else {
            return;
        };
        let mut seen = Vec::with_capacity(4);
        for &offset in self.preload_offsets() {
            let Some(path) = directory.peek_adjacent(offset, WrapMode::Wrap) else {
                continue;
            };
            if seen.contains(&path) || Some(path) == directory.current() {
                continue;
            }
            let token = CancelToken::new();
            self.decode_pool
                .submit_media(path.to_owned(), token.clone());
            self.preloads.push(token);
            seen.push(path);
        }
    }

    pub fn poll(&mut self, ctx: &egui::Context) -> bool {
        if let Some(deadline) = self.decode_after {
            let now = frame_time(ctx);
            if now < deadline {
                ctx.request_repaint_after(deadline - now);
            } else {
                self.decode_after = None;
                if let Some(path) = self
                    .pending_position
                    .and_then(|i| self.directory()?.entries().get(i))
                    .cloned()
                {
                    self.start_decode(path);
                } else {
                    self.cancel_pending();
                }
            }
        }
        while let Ok((generation, event)) = self.scanner.events.try_recv() {
            self.handle_open(generation, event);
        }
        while let Some(event) = self.decode_pool.try_recv_media() {
            self.handle_decode(event);
        }
        self.poll_opening(ctx)
    }

    fn poll_opening(&mut self, ctx: &egui::Context) -> bool {
        if self.opening.is_some()
            && let Some(result) = self.raster.poll()
            && let Some(path) = self.opening.take()
        {
            self.active_decode = None;
            self.decode_started_at = None;
            self.transition = None;
            return self.install(ctx, path, result);
        }
        false
    }

    fn route_open(&mut self, path: &std::path::Path) -> bool {
        if self.reopening() {
            return false;
        }
        if let Some(id) = self.tabs.find(path) {
            self.cancel_pending();
            self.route = Some(PendingAction::Activate(id));
        } else if self.mode == OpenMode::Resolve {
            self.cancel_pending();
            self.route = Some(PendingAction::Replace(vec![path.to_owned()]));
        } else if self.mode == OpenMode::NewTab && self.tabs.entries().len() == MAX_TABS {
            self.cancel_pending();
            self.error = Some(Key::TabLimit);
        } else {
            return false;
        }
        true
    }

    fn handle_open(&mut self, generation: u64, event: OpenEvent) {
        if generation != self.open_gen || self.scan_cancel.is_none() {
            return;
        }
        match event {
            OpenEvent::TargetFile(path) => {
                if self.route_open(&path) {
                    return;
                }
                self.start_decode(path);
            }
            OpenEvent::Directory(directory) => {
                self.scan_cancel = None;
                if let Some(path) = directory.current() {
                    if self.route_open(path) {
                        return;
                    }
                    self.start_decode(path.to_owned());
                    self.pending_directory = Some(Ok(directory));
                } else {
                    self.cancel_pending();
                    self.error = Some(Key::NoImages);
                }
            }
            OpenEvent::Neighbors(result) => {
                self.scan_cancel = None;
                // 文件可以先于目录显示。扫描先完成时索引留在候选请求内。
                if self.active_decode.is_some() {
                    self.pending_directory = Some(result);
                } else {
                    self.attach_directory(result);
                }
            }
            OpenEvent::Failed(error, paths) => {
                let resolve = self.mode == OpenMode::Resolve;
                self.cancel_pending();
                if resolve {
                    self.route = Some(PendingAction::Replace(paths));
                }
                self.error = Some(error);
            }
        }
    }

    fn attach_directory(&mut self, result: Result<DirectoryIndex, Key>) {
        match result {
            Ok(directory) => {
                if let Some(image) = &mut self.current_image {
                    image.directory = Some(directory);
                    self.preload();
                }
            }
            Err(_) => self.error = Some(Key::ScanError),
        }
    }

    fn handle_decode(&mut self, event: MediaDecodeEvent) {
        if Some(event.request_id()) != self.active_decode {
            return;
        }
        match event {
            MediaDecodeEvent::Ready { path, media, .. } => {
                let size = match media.as_ref() {
                    DecodedMedia::Vector(svg) => Some(self.raster.target(svg.size(), 1.)),
                    _ => None,
                };
                let frame = match (self.mode, media.as_ref()) {
                    (OpenMode::Restore(index), DecodedMedia::Animated(animation))
                        if index < animation.frames.len() =>
                    {
                        index
                    }
                    _ => 0,
                };
                match self.raster.start(media, size, frame) {
                    Ok(()) => self.opening = Some(path),
                    Err(error) => {
                        self.cancel_pending();
                        self.error = Some(error);
                    }
                }
            }
            MediaDecodeEvent::Failed { error, .. } => {
                self.cancel_pending();
                self.error = Some(decode_error(error));
            }
            MediaDecodeEvent::Cancelled { .. } => {
                self.cancel_pending();
            }
        }
    }

    fn install(
        &mut self,
        ctx: &egui::Context,
        path: PathBuf,
        source: Result<super::raster::Prepared, Key>,
    ) -> bool {
        let mut session = match source.map(|s| EditSession::new(ctx, s)) {
            Ok(session) => session,
            Err(error) => {
                self.cancel_pending();
                self.error = Some(error);
                return false;
            }
        };
        if let DecodedMedia::Vector(svg) = session.source.media.as_ref() {
            session.size = svg.size();
        }
        let old = self.tabs.active();
        if self.mode == OpenMode::NewTab || old.is_none() {
            if self.tabs.open(&path).is_err() {
                self.cancel_pending();
                self.error = Some(Key::TabLimit);
                return false;
            }
            self.previous = old.zip(self.current_image.take());
        } else if let Some(id) = old
            && self.mode == OpenMode::Replace
        {
            if !self.tabs.replace_path(id, &path) {
                self.cancel_pending();
                self.error = Some(Key::ReadError);
                return false;
            }
            self.tabs.set_dirty(id, false);
        }
        self.mode = OpenMode::Replace;
        if self.pending_position.is_none() {
            self.directory_gen = self.directory_gen.wrapping_add(1);
        }
        self.keyboard_pending = false;
        let mut unfiltered = None;
        if let Some(position) = self.pending_position.take()
            && let Some(mut directory) = self
                .current_image
                .as_mut()
                .and_then(|image| image.directory.take())
        {
            unfiltered = self
                .current_image
                .as_mut()
                .and_then(|image| image.unfiltered.take());
            directory.select_index(position);
            self.pending_directory = Some(Ok(directory));
        }
        self.current_image = Some(LoadedImage {
            icc_enabled: self.options.icc_enabled,
            path,
            session,
            playback: Playback::default(),
            frozen: false,
            committed: false,
            directory: None,
            unfiltered,
        });
        self.error = None;
        if let Some(result) = self.pending_directory.take() {
            self.attach_directory(result);
        }
        true
    }

    pub fn shutdown(&mut self) {
        self.raster.shutdown();
        self.cancel_pending();
        self.current_image = None;
        self.decode_pool.shutdown();
        self.scanner.shutdown();
    }
}

#[cfg(test)]
#[path = "viewer_tests.rs"]
mod tests;
