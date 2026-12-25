use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

use eframe::egui::{FontData, FontDefinitions, FontFamily};
use viewrs_core::RgbaBuffer;

#[cfg(not(windows))]
mod stub;
#[cfg(windows)]
mod windows;

#[cfg(not(windows))]
pub use stub::System;
#[cfg(windows)]
pub use windows::System;

pub trait Platform {
    fn chinese_font(labels: &[&str]) -> Option<FontData>;
    fn pick_save_path(suggested: &Path, extension: &str) -> Option<PathBuf>;
    fn copy_rgba_to_clipboard(pixels: &RgbaBuffer) -> io::Result<()>;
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
