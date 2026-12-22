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

#[cfg(test)]
mod packaging_tests {
    #[test]
    fn manifest_declares_windows_settings_and_package_version() {
        let manifest = include_str!("../../../packaging/windows/app.manifest");
        let version = env!("CARGO_PKG_VERSION");
        assert!(manifest.contains(&format!(r#"version="{version}.0""#)));
        for setting in [
            "PerMonitorV2",
            ">true/pm</dpiAware>",
            r#"level="asInvoker""#,
            "{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}",
            ">true</longPathAware>",
        ] {
            assert!(manifest.contains(setting), "missing {setting}");
        }
    }

    #[test]
    fn installer_matches_package_version_and_omits_file_associations() {
        let installer = include_str!("../../../packaging/windows/viewrs.iss");
        let version = env!("CARGO_PKG_VERSION");
        assert!(installer.contains(&format!(r#"#define AppVersion "{version}""#)));
        for required in [
            "x64compatible",
            "viewrs.exe",
            "LICENSE",
            "compiler:Default.isl",
        ] {
            assert!(installer.contains(required), "missing {required}");
        }
        let lowercase = installer.to_ascii_lowercase();
        for forbidden in ["[registry]", "registeredapplications", "progid"] {
            assert!(!lowercase.contains(forbidden), "unexpected {forbidden}");
        }
    }
}
