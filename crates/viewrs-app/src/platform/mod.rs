use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

use eframe::egui::{self, FontData, FontDefinitions, FontFamily};
use viewrs_annotate::RasterFontRef;
use viewrs_core::RgbaBuffer;

#[cfg(not(windows))]
mod stub;
#[cfg(windows)]
mod windows;

#[cfg(not(windows))]
pub use stub::System;
#[cfg(windows)]
pub use windows::System;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub(crate) struct FileId(u64, [u8; 16]);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct FileIdentity {
    pub id: FileId,
    pub links: u32,
    pub changed: i64,
}

pub trait Platform {
    fn open_default_apps_settings() -> io::Result<()>;
    fn fetch_latest_release() -> io::Result<Vec<u8>>;
    fn open_external_url(url: &str) -> io::Result<()>;
    fn chinese_font(labels: &[&str]) -> Option<FontData>;
    fn move_to_trash(path: &Path) -> io::Result<()>;
    fn pick_folder(initial: Option<&Path>) -> Option<PathBuf>;
    fn move_no_replace(source: &Path, target: &Path) -> io::Result<()>;
    fn pick_open_path() -> Option<PathBuf>;
    fn pick_save_path(suggested: &Path, extension: &str) -> Option<PathBuf>;
    fn copy_text_to_clipboard(text: &str) -> io::Result<()>;
    fn copy_rgba_to_clipboard(pixels: &RgbaBuffer) -> io::Result<()>;
}

pub(crate) fn valid_project_url(url: &str) -> bool {
    url.strip_prefix("https://github.com/xiaosa305/viewrs/")
        .is_some_and(|path| {
            path.is_empty()
                || path.split('/').all(|segment| {
                    !matches!(segment, "" | "." | "..")
                        && segment
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-._~+".contains(&b))
                })
        })
}

#[derive(Default)]
pub(crate) struct Instance {
    inbox: Arc<std::sync::Mutex<Inbox>>,
    #[cfg(windows)]
    _listener: Option<windows::Listener>,
}

#[derive(Default)]
struct Inbox {
    ctx: Option<egui::Context>,
    focus: bool,
    closing: bool,
    failed: bool,
    requests: std::collections::VecDeque<Vec<PathBuf>>,
}

impl Instance {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inbox> {
        self.inbox
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn begin_close(&self) -> bool {
        let mut inbox = self.lock();
        if inbox.focus || !inbox.requests.is_empty() {
            return false;
        }
        inbox.closing = true;
        true
    }

    pub(crate) fn take_failure(&self) -> bool {
        std::mem::take(&mut self.lock().failed)
    }

    #[cfg(windows)]
    fn listener_failed(&self) {
        let mut inbox = self.lock();
        inbox.failed = true;
        let ctx = inbox.ctx.clone();
        drop(inbox);
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    }

    pub(crate) fn attach(&self, ctx: egui::Context) {
        self.lock().ctx = Some(ctx);
    }

    pub(crate) fn take_focus(&self) -> bool {
        let mut inbox = self.lock();
        std::mem::take(&mut inbox.focus)
    }

    pub(crate) fn has_paths(&self) -> bool {
        let inbox = self.lock();
        !inbox.focus && !inbox.requests.is_empty()
    }

    pub(crate) fn next_paths(&self) -> Option<Vec<PathBuf>> {
        let mut inbox = self.lock();
        if inbox.focus {
            return None;
        }
        inbox.requests.pop_front()
    }

    #[cfg(any(windows, test))]
    pub(crate) fn enqueue(&self, paths: Vec<PathBuf>) -> io::Result<()> {
        let mut inbox = self.lock();
        if inbox.closing {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        if !paths.is_empty() {
            if inbox.requests.len() >= 32 {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            inbox.requests.push_back(paths);
        }
        inbox.focus = true;
        let ctx = inbox.ctx.clone();
        drop(inbox);
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
        Ok(())
    }
}

const FONT_NAME: &str = "viewrs-cjk";

pub fn definitions(font: FontData) -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(FONT_NAME.into(), Arc::new(font));
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .push(FONT_NAME.into());
    }
    fonts
}

pub struct AnnotationFonts {
    pub raster: Arc<[RasterFontRef]>,
    pub families: Vec<FontFamily>,
}

fn font_chain(fonts: &mut FontDefinitions) -> AnnotationFonts {
    let mut names = Vec::new();
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        for name in &fonts.families[&family] {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
    }
    let mut raster = Vec::new();
    let mut families = Vec::new();
    for name in names {
        let Some(font) = fonts.font_data.get_mut(&name) else {
            continue;
        };
        let bytes: Arc<[u8]> = font.bytes().into();
        let face_index = font.index;
        // egui 与输出管线共享底层字节。标注专用字体不应用 UI 图标的字号修正。
        let face = FontData::from_blob(Arc::new(bytes.clone()), face_index);
        *font = Arc::new(face.clone().tweak(font.tweak.clone()));
        let alias = format!("viewrs-annotation-{name}");
        let family = FontFamily::Name(alias.clone().into());
        fonts.font_data.insert(alias.clone(), Arc::new(face));
        fonts.families.insert(family.clone(), vec![alias]);
        families.push(family);
        raster.push(RasterFontRef { bytes, face_index });
    }
    AnnotationFonts {
        raster: raster.into(),
        families,
    }
}

pub fn install_fonts(ctx: &egui::Context, font: Option<FontData>) {
    let mut fonts = font.map(definitions).unwrap_or_default();
    let chain = Arc::new(font_chain(&mut fonts));
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("annotation-fonts"), chain));
    ctx.set_fonts(fonts);
}

pub fn annotation_fonts(ctx: &egui::Context) -> Arc<AnnotationFonts> {
    ctx.data_mut(|data| {
        data.get_temp_mut_or_insert_with(egui::Id::unique("annotation-fonts"), || {
            let mut chain = font_chain(&mut FontDefinitions::default());
            chain.families.fill(FontFamily::Proportional);
            Arc::new(chain)
        })
        .clone()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_urls_reject_authority_changes_traversal_and_shell_input() {
        let base = "https://github.com/xiaosa305/viewrs/";
        assert!(valid_project_url(base));
        assert!(valid_project_url(&format!("{base}releases/tag/v0.3.0")));
        for suffix in [
            "../other", "%2e%2e", "/evil", "a\\b", "a?b", "a\n", "a\0", "a b", "a&b", "a\"",
        ] {
            assert!(!valid_project_url(&format!("{base}{suffix}")));
        }
        for bad in [
            "http://github.com/xiaosa305/viewrs/",
            "https://github.com@evil.com/xiaosa305/viewrs/",
            "https://github.com/xiaosa305/viewrs-fork/",
        ] {
            assert!(!valid_project_url(bad));
        }
    }

    #[test]
    fn annotation_chain_reuses_the_ui_bytes_and_preserves_collection_index() {
        let mut font = FontData::from_owned(vec![1, 2, 3]);
        font.index = 1;
        let mut fonts = definitions(font);
        let chain = font_chain(&mut fonts);
        let index = fonts.families[&FontFamily::Proportional]
            .iter()
            .position(|name| name == FONT_NAME)
            .unwrap();
        assert_eq!(chain.raster[index].face_index, 1);
        assert_eq!(chain.raster[index].bytes.as_ref(), [1, 2, 3]);
        let alias = &fonts.families[&chain.families[index]][0];
        for name in [FONT_NAME, alias.as_str()] {
            let face = &fonts.font_data[name];
            assert_eq!(face.index, 1);
            assert!(std::ptr::eq(
                face.bytes(),
                chain.raster[index].bytes.as_ref()
            ));
        }
    }
}
