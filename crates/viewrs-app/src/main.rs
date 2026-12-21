#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod i18n;
mod platform;

use app::Viewrs;
use eframe::egui;
use platform::{Platform, System};
use viewrs_annotate as _;
use viewrs_core::{AppConfig, Language};
use viewrs_edit as _;

fn main() -> eframe::Result {
    let font = System::chinese_font(&i18n::chinese_labels());
    let paths = std::env::args_os()
        .skip(1)
        .map(std::path::PathBuf::from)
        .collect();
    let mut config = AppConfig::default();
    if font.is_none() {
        config.language = Language::EnUs;
    }
    let title = i18n::text(config.language, i18n::Key::Title);
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        viewport: egui::ViewportBuilder::default()
            .with_title(title)
            .with_inner_size([880.0, 560.0])
            .with_min_inner_size([320.0, 240.0]),
        ..Default::default()
    };

    eframe::run_native(
        "viewrs",
        options,
        Box::new(move |cc| {
            let has_chinese = font.is_some();
            if let Some(font) = font {
                cc.egui_ctx.set_fonts(platform::definitions(font));
            }
            cc.egui_ctx
                .options_mut(|options| options.zoom_with_keyboard = false);
            let max_dimension = cc
                .wgpu_render_state
                .as_ref()
                .map_or(8192, |state| state.device.limits().max_texture_dimension_2d);
            Ok(Box::new(Viewrs::new(
                config,
                has_chinese,
                paths,
                cc.egui_ctx.clone(),
                max_dimension,
            )?))
        }),
    )
}
