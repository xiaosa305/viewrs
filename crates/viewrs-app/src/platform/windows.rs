use std::{
    env, fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};

use eframe::egui::{self, FontData, FontDefinitions, FontId, text::Fonts};
use viewrs_core::RgbaBuffer;

use super::{FONT_NAME, Platform};

pub struct System;

impl Platform for System {
    fn chinese_font(labels: &[&str]) -> Option<FontData> {
        let root = PathBuf::from(env::var_os("SystemRoot")?).join("Fonts");
        select_font(
            |name| fs::read(root.join(name)).ok(),
            |font| {
                let mut probe = probe_fonts(font, FontDefinitions::default());
                let id = FontId::default();
                labels.iter().all(|s| probe.has_glyphs(&id, s))
            },
        )
    }

    fn pick_save_path(suggested: &Path, extension: &str) -> Option<PathBuf> {
        let mut dialog =
            rfd::FileDialog::new().add_filter(extension.to_ascii_uppercase(), &[extension]);
        if let Some(directory) = suggested
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
        {
            dialog = dialog.set_directory(directory);
        }
        if let Some(name) = suggested.file_name().and_then(|name| name.to_str()) {
            dialog = dialog.set_file_name(name);
        }
        dialog.save_file()
    }

    fn copy_text_to_clipboard(text: &str) -> io::Result<()> {
        arboard::Clipboard::new()
            .and_then(|mut clipboard| clipboard.set_text(text))
            .map_err(io::Error::other)
    }

    fn copy_rgba_to_clipboard(pixels: &RgbaBuffer) -> io::Result<()> {
        let image = arboard::ImageData {
            width: pixels.width() as usize,
            height: pixels.height() as usize,
            bytes: pixels.as_bytes().into(),
        };
        arboard::Clipboard::new()
            .and_then(|mut clipboard| clipboard.set_image(image))
            .map_err(io::Error::other)
    }
}

fn select_font(
    mut read: impl FnMut(&str) -> Option<Vec<u8>>,
    mut supports: impl FnMut(&FontData) -> bool,
) -> Option<FontData> {
    for (file, count) in [
        ("msyh.ttc", 2),
        ("Deng.ttf", 1),
        ("simhei.ttf", 1),
        ("simsun.ttc", 2),
    ] {
        let Some(bytes) = read(file) else {
            continue;
        };
        let blob = Arc::new(bytes);
        for index in 0..count {
            let font = FontData::from_blob(blob.clone(), index);
            if supports(&font) {
                return Some(font);
            }
        }
    }
    None
}

fn probe_fonts(font: &FontData, defaults: FontDefinitions) -> Fonts {
    let data = font.clone();
    Fonts::new(Default::default(), defaults).with_font_providers(vec![Arc::new(
        move |_: &egui::FallbackRequest<'_>| {
            Some(egui::FontInsert::new(FONT_NAME, data.clone(), vec![]))
        },
    )])
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::FontFamily;

    #[test]
    fn each_file_is_read_once_and_search_stops_at_first_matching_face() {
        let mut files = Vec::new();
        let mut faces = Vec::new();
        let font = select_font(
            |file| {
                files.push(file.to_owned());
                Some(vec![files.len() as u8])
            },
            |font| {
                faces.push((font.bytes()[0], font.index));
                font.index == 1
            },
        )
        .unwrap();
        assert_eq!(files, ["msyh.ttc"]);
        assert_eq!(faces, [(1, 0), (1, 1)]);
        let definitions = super::super::definitions(font);
        assert_eq!(definitions.font_data[FONT_NAME].index, 1);
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            assert_eq!(definitions.families[&family].last().unwrap(), FONT_NAME);
        }
    }

    #[test]
    fn unreadable_and_invalid_fonts_fall_through() {
        let mut files = Vec::new();
        let font = select_font(
            |file| {
                files.push(file.to_owned());
                (file != "Deng.ttf").then(|| vec![0; 32])
            },
            |font| {
                probe_fonts(font, FontDefinitions::default()).has_glyphs(&FontId::default(), "图")
            },
        );
        assert!(font.is_none());
        assert_eq!(files, ["msyh.ttc", "Deng.ttf", "simhei.ttf", "simsun.ttc"]);
    }

    #[test]
    fn probe_requires_a_valid_face_with_matching_glyphs() {
        let defaults = FontDefinitions::default();
        let mut data = (*defaults.font_data["Hack"]).clone();
        let id = FontId::default();
        let mut probe = probe_fonts(&data, FontDefinitions::empty());
        assert!(probe.has_glyphs(&id, "viewrs"));
        assert!(!probe.has_glyphs(&id, "图"));
        data.index = 1;
        let mut invalid = probe_fonts(&data, FontDefinitions::empty());
        assert!(!invalid.has_glyphs(&id, "viewrs"));
    }
}
