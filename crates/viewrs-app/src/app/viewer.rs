use std::{path::PathBuf, sync::Arc};

use eframe::egui::{self, Key as InputKey};
use viewrs_codec::{
    CancelToken, DecodeError, DecodeEvent, DecodePool, DecodePoolConfig, DecodeRequestId,
};
use viewrs_core::{DirectoryIndex, ImageSize, WrapMode};

use super::scan::{self, OpenEvent, Scanner};
use crate::i18n::Key;

pub(super) struct LoadedImage {
    path: PathBuf,
    pub size: ImageSize,
    pub texture: egui::TextureHandle,
    directory: Option<DirectoryIndex>,
}

pub(super) struct Viewer {
    pub current_image: Option<LoadedImage>,
    pub error: Option<Key>,
    scanner: Scanner,
    open_gen: u64,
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
            decode_pool: DecodePool::new(config)?,
            scanner: Scanner::new(wake)?,
            open_gen: 0,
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
        self.active_decode.is_some() || (self.scan_cancel.is_some() && self.current_image.is_none())
    }

    fn cancel_pending(&mut self) {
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

    pub fn navigate(&mut self, key: InputKey) {
        let Some(directory) = self
            .current_image
            .as_mut()
            .and_then(|image| image.directory.as_mut())
        else {
            return;
        };
        let Some(displayed) = directory.current_index() else {
            return;
        };
        if directory.len() < 2 {
            return;
        }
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
        let Some(target) = target.filter(|&index| index != from) else {
            return;
        };
        let path = directory.entries()[target].clone();
        self.cancel_pending();
        if target == displayed {
            return;
        }
        self.pending_position = Some(target);
        self.active_decode = Some(self.decode_pool.request_current(path));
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
            self.decode_pool.submit(path.to_owned(), token.clone());
            self.preloads.push(token);
            previous = Some(path);
        }
    }

    pub fn poll(&mut self, ctx: &egui::Context) -> bool {
        while let Ok((generation, event)) = self.scanner.events.try_recv() {
            self.handle_open(generation, event);
        }
        let mut replaced = false;
        while let Some(event) = self.decode_pool.try_recv() {
            replaced |= self.handle_decode(ctx, event);
        }
        replaced
    }

    fn handle_open(&mut self, generation: u64, event: OpenEvent) {
        if generation != self.open_gen || self.scan_cancel.is_none() {
            return;
        }
        match event {
            OpenEvent::TargetFile(path) => {
                self.active_decode = Some(self.decode_pool.request_current(path));
            }
            OpenEvent::Directory(directory) => {
                self.scan_cancel = None;
                if let Some(path) = directory.current() {
                    self.active_decode = Some(self.decode_pool.request_current(path.to_owned()));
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

    fn handle_decode(&mut self, ctx: &egui::Context, event: DecodeEvent) -> bool {
        if Some(event.request_id()) != self.active_decode {
            return false;
        }
        self.active_decode = None;
        match event {
            DecodeEvent::Ready { path, image, .. } => {
                let pixels = egui::ColorImage::from_rgba_unmultiplied(
                    [image.width() as usize, image.height() as usize],
                    image.rgba8(),
                );
                let texture = ctx.load_texture(
                    "image",
                    pixels,
                    egui::TextureOptions {
                        magnification: egui::TextureFilter::Nearest,
                        ..egui::TextureOptions::LINEAR
                    },
                );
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
                    size: image.size(),
                    texture,
                    directory: None,
                });
                self.error = None;
                if let Some(result) = self.pending_directory.take() {
                    self.attach_directory(result);
                }
                true
            }
            DecodeEvent::Failed { error, .. } => {
                self.cancel_pending();
                self.error = Some(match error {
                    DecodeError::Io { source, .. } => scan::io_message(source),
                    DecodeError::UnsupportedFormat => Key::Unsupported,
                    DecodeError::LimitExceeded => Key::TooLarge,
                    _ => Key::DecodeError,
                });
                false
            }
            DecodeEvent::Cancelled { .. } => {
                self.cancel_pending();
                false
            }
        }
    }

    pub fn shutdown(&mut self) {
        self.cancel_pending();
        self.current_image = None;
        self.decode_pool.shutdown();
        self.scanner.shutdown();
    }
}

#[cfg(test)]
#[path = "viewer_tests.rs"]
mod tests;
