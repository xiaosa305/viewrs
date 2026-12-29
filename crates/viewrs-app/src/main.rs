#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod i18n;
mod platform;

use app::{Viewrs, persistence::Persistence};
use eframe::egui;
use platform::{Platform, System};
use std::{io, path::PathBuf};
use viewrs_core::{Language, config_path};

fn main() -> eframe::Result {
    let resolved = (|| {
        let exe = std::env::current_exe()?;
        let parent = exe
            .parent()
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        let app_data = std::env::var_os("APPDATA")
            .filter(|name| !name.is_empty())
            .map(PathBuf::from);
        config_path(parent, app_data.as_deref())?
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    })();
    let config_file = resolved.as_ref().ok().cloned();
    let mut persistence = Persistence::start(move || resolved);
    let paths = std::env::args_os()
        .skip(1)
        .map(std::path::PathBuf::from)
        .collect::<Vec<_>>();
    let config = persistence.wait_initial();
    let instance = if config.instance_mode == viewrs_core::InstanceMode::Single {
        match System::start_instance(config_file.as_deref(), &paths) {
            Ok(None) => return Ok(()),
            Ok(Some(instance)) => Some(instance),
            Err(_) => None,
        }
    } else {
        Some(platform::Instance::default())
    };
    let font = System::chinese_font(&i18n::chinese_labels());
    let language = if font.is_some() {
        config.language
    } else {
        Language::EnUs
    };
    let title = i18n::text(language, i18n::Key::Title);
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
            platform::install_fonts(&cc.egui_ctx, font);
            cc.egui_ctx
                .options_mut(|options| options.zoom_with_keyboard = false);
            let max_dimension = cc
                .wgpu_render_state
                .as_ref()
                .map_or(8192, |state| state.device.limits().max_texture_dimension_2d);
            persistence.attach(cc.egui_ctx.clone());
            let mut app = Viewrs::new(
                config,
                has_chinese,
                paths,
                cc.egui_ctx.clone(),
                max_dimension,
            )?;
            app.attach_instance(&cc.egui_ctx, instance);
            app.attach_persistence(persistence);
            Ok(Box::new(app))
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
