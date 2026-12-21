#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod i18n;
mod platform;

use app::Viewrs;
use eframe::egui;
use platform::{Platform, System};
use viewrs_annotate as _;
use viewrs_codec as _;
use viewrs_edit as _;

fn main() -> eframe::Result {
    let font = System::chinese_font(&i18n::chinese_labels());
    let app = Viewrs::new(font.is_some());
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        viewport: egui::ViewportBuilder::default()
            .with_title(app.title())
            .with_inner_size([880.0, 560.0])
            .with_min_inner_size([320.0, 240.0]),
        ..Default::default()
    };

    eframe::run_native(
        app.title(),
        options,
        Box::new(move |cc| {
            if let Some(font) = font {
                cc.egui_ctx.set_fonts(platform::definitions(font));
            }
            Ok(Box::new(app))
        }),
    )
}
