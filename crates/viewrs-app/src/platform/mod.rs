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

pub trait Platform {
    fn chinese_font(labels: &[&str]) -> Option<FontData>;
    fn pick_save_path(suggested: &Path, extension: &str) -> Option<PathBuf>;
    fn copy_text_to_clipboard(text: &str) -> io::Result<()>;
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
