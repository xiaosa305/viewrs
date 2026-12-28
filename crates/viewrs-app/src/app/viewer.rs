use std::{path::PathBuf, sync::Arc};

use eframe::egui::{self, Key as InputKey};
use viewrs_codec::{
    CancelToken, DecodeError, DecodePool, DecodePoolConfig, DecodeRequestId, DecodedMedia,
    MediaDecodeEvent,
};
use viewrs_core::{DirectoryIndex, WrapMode};

use super::document::EditSession;
use super::scan::{self, OpenEvent, Scanner};
use super::{media::Playback, raster::Raster};
use crate::i18n::Key;

pub(super) struct LoadedImage {
    pub path: PathBuf,
    pub session: EditSession,
    directory: Option<DirectoryIndex>,
    pub playback: Playback,
    pub frozen: bool,
    pub committed: bool,
}

pub(super) struct Viewer {
    pub current_image: Option<LoadedImage>,
    pub error: Option<Key>,
    pub raster: Raster,
    opening: Option<PathBuf>,
    scanner: Scanner,
    open_gen: u64,
    pub directory_gen: u64,
    scan_cancel: Option<CancelToken>,
    decode_pool: DecodePool,
    active_decode: Option<DecodeRequestId>,
    pending_directory: Option<Result<DirectoryIndex, Key>>,
    pending_position: Option<usize>,
    preloads: Vec<CancelToken>,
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
            current_image: None,
            error: None,
            raster: Raster::new(config.limits, wake.clone())?,
            opening: None,
            decode_pool: DecodePool::new(config)?,
            scanner: Scanner::new(wake)?,
            open_gen: 0,
            directory_gen: 0,
            scan_cancel: None,
            active_decode: None,
            pending_directory: None,
            pending_position: None,
            preloads: Vec::new(),
        })
    }

    pub fn title(&self, app_title: &str) -> String {
        let Some(image) = &self.current_image else {
            return app_title.into();
        };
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
        self.active_decode.is_some() || self.scan_cancel.is_some()
    }

    fn cancel_pending(&mut self) {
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
        self.pending_directory = None;
    }

    pub fn open(&mut self, paths: Vec<PathBuf>) {
        self.cancel_pending();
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

    pub fn navigate(&mut self, key: InputKey) {
        let Some(target) = self.navigation_target(key) else {
            return;
        };
        self.select(target);
    }

    pub fn select(&mut self, target: usize) {
        let Some(directory) = self.directory() else {
            return;
        };
        let displayed = directory.current_index();
        let Some(path) = directory.entries().get(target).cloned() else {
            return;
        };
        self.cancel_pending();
        if Some(target) == displayed {
            return;
        }
        self.pending_position = Some(target);
        self.active_decode = Some(self.decode_pool.request_current_media(path));
    }

    fn preload(&mut self) {
        let Some(directory) = self
            .current_image
            .as_ref()
            .and_then(|image| image.directory.as_ref())
        else {
            return;
        };
        let mut previous = None;
        for offset in [-1, 1] {
            let Some(path) = directory.peek_adjacent(offset, WrapMode::Wrap) else {
                continue;
            };
            if Some(path) == previous || Some(path) == directory.current() {
                continue;
            }
            let token = CancelToken::new();
            self.decode_pool
                .submit_media(path.to_owned(), token.clone());
            self.preloads.push(token);
            previous = Some(path);
        }
    }

    pub fn poll(&mut self, ctx: &egui::Context) -> bool {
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
            return self.install(ctx, path, result);
        }
        false
    }

    fn handle_open(&mut self, generation: u64, event: OpenEvent) {
        if generation != self.open_gen || self.scan_cancel.is_none() {
            return;
        }
        match event {
            OpenEvent::TargetFile(path) => {
                self.active_decode = Some(self.decode_pool.request_current_media(path));
            }
            OpenEvent::Directory(directory) => {
                self.scan_cancel = None;
                if let Some(path) = directory.current() {
                    self.active_decode =
                        Some(self.decode_pool.request_current_media(path.to_owned()));
                    self.pending_directory = Some(Ok(directory));
                } else {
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
            OpenEvent::Failed(error) => {
                self.scan_cancel = None;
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
                match self.raster.start(media, size, 0) {
                    Ok(()) => self.opening = Some(path),
                    Err(error) => {
                        self.cancel_pending();
                        self.error = Some(error);
                    }
                }
            }
            MediaDecodeEvent::Failed { error, .. } => {
                self.cancel_pending();
                self.error = Some(match error {
                    DecodeError::Io { source, .. } => scan::io_message(source),
                    DecodeError::UnsupportedFormat => Key::Unsupported,
                    DecodeError::LimitExceeded => Key::TooLarge,
                    _ => Key::DecodeError,
                });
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
        if self.pending_position.is_none() {
            self.directory_gen = self.open_gen;
        }
        if let Some(position) = self.pending_position.take()
            && let Some(mut directory) = self
                .current_image
                .as_mut()
                .and_then(|image| image.directory.take())
        {
            directory.select_index(position);
            self.pending_directory = Some(Ok(directory));
        }
        self.current_image = Some(LoadedImage {
            path,
            session,
            playback: Playback::default(),
            frozen: false,
            committed: false,
            directory: None,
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
