use std::{
    io,
    path::{Path, PathBuf},
};

use eframe::egui::FontData;
use viewrs_core::RgbaBuffer;

use super::Platform;

pub struct System;

impl System {
    pub(crate) fn start_instance(
        _config: Option<&Path>,
        _paths: &[PathBuf],
    ) -> io::Result<Option<super::Instance>> {
        Ok(Some(super::Instance::default()))
    }
}

impl Platform for System {
    fn fetch_latest_release() -> io::Result<Vec<u8>> {
        Err(io::ErrorKind::Unsupported.into())
    }

    fn open_default_apps_settings() -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    fn open_external_url(_url: &str) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    fn chinese_font(_labels: &[&str]) -> Option<FontData> {
        None
    }

    fn pick_open_path() -> Option<PathBuf> {
        None
    }
    fn pick_save_path(_suggested: &Path, _extension: &str) -> Option<PathBuf> {
        None
    }

    fn copy_text_to_clipboard(_text: &str) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    fn copy_rgba_to_clipboard(_pixels: &RgbaBuffer) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
}
