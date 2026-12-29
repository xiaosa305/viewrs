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
            app.attach_stars(&cc.egui_ctx, config_file);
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
    fn installer_matches_package_version_and_declares_viewer() {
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
        for setting in [
            "ChangesAssociations=yes",
            "PrivilegesRequired=lowest",
            "PrivilegesRequiredOverridesAllowed=dialog",
        ] {
            assert!(installer.lines().any(|line| line == setting));
        }
        assert!(!installer.to_ascii_lowercase().contains("userchoice"));
    }

    fn registry() -> impl Iterator<Item = &'static str> {
        include_str!("../../../packaging/windows/viewrs.iss")
            .split_once("[Registry]")
            .unwrap()
            .1
            .lines()
            .take_while(|line| !line.starts_with('['))
            .filter(|line| !line.is_empty())
    }

    #[test]
    fn registered_viewer_maps_all_supported_extensions_and_quotes_paths() {
        assert!(
            registry().all(|line| line.starts_with("Root: HKA;") && line.contains("uninsdelete"))
        );
        let command = r#"ValueData: """{app}\viewrs.exe"" ""%1""""#;
        for (key, data) in [
            (
                r"Software\Classes\viewrs.Image",
                r#"ValueData: "viewrs Image""#,
            ),
            (
                r"Software\Classes\viewrs.Image\DefaultIcon",
                r#"ValueData: """{app}\viewrs.exe"",0""#,
            ),
            (r"Software\Classes\viewrs.Image\shell\open\command", command),
            (
                r"Software\RegisteredApplications",
                r#"ValueName: "viewrs"; ValueData: "Software\viewrs\Capabilities"; Flags: uninsdeletevalue"#,
            ),
            (
                r"Software\viewrs\Capabilities",
                r#"ValueName: "ApplicationName"; ValueData: "viewrs""#,
            ),
            (
                r"Software\viewrs\Capabilities",
                r#"ValueName: "ApplicationDescription"; ValueData: "viewrs Image Viewer""#,
            ),
            (
                r"Software\Microsoft\Windows\CurrentVersion\App Paths\viewrs.exe",
                r#"ValueName: ""; ValueData: "{app}\viewrs.exe""#,
            ),
            (
                r"Software\Microsoft\Windows\CurrentVersion\App Paths\viewrs.exe",
                r#"ValueName: "Path"; ValueData: "{app}""#,
            ),
        ] {
            assert!(
                registry().any(|line| line.contains(&format!(r#"Subkey: "{key}";"#))
                    && line.contains(data)
                    && line.contains("Flags: uninsdelete")),
                "{key}: {data}"
            );
        }
        let associations: Vec<_> = registry()
            .filter(|line| {
                line.contains(r#"Subkey: "Software\viewrs\Capabilities\FileAssociations";"#)
            })
            .collect();
        let extensions = [
            "jpg", "jpeg", "png", "bmp", "tif", "tiff", "ico", "tga", "pnm", "pbm", "pgm", "ppm",
            "pam", "qoi", "gif", "webp", "svg", "avif", "jxl",
        ];
        assert_eq!(associations.len(), extensions.len());
        for extension in extensions {
            let value = format!(
                r#"ValueName: ".{extension}"; ValueData: "viewrs.Image"; Flags: uninsdeletevalue"#
            );
            assert!(
                associations.iter().any(|line| line.ends_with(&value)),
                "{extension}"
            );
        }
    }

    #[test]
    fn context_menu_is_selected_by_default_and_can_be_removed_on_reinstall() {
        let installer = include_str!("../../../packaging/windows/viewrs.iss");
        let task = installer
            .lines()
            .find(|line| line.starts_with(r#"Name: "contextmenu";"#))
            .unwrap();
        assert!(!task.contains("unchecked"));
        for kind in ["image", ".svg", ".avif", ".jxl"] {
            let menu = format!(r"Software\Classes\SystemFileAssociations\{kind}\shell\viewrs");
            let command = r#"ValueData: """{app}\viewrs.exe"" ""%1"""; Flags: uninsdeletekey; Tasks: contextmenu"#;
            assert!(
                registry().any(|line| line.contains(&format!(r#""{menu}\command""#))
                    && line.ends_with(command))
            );
            assert!(registry().any(|line| line.ends_with(&format!(
                r#""{menu}"; Flags: deletekey uninsdeletekey; Tasks: not contextmenu"#
            ))));
            if kind != "image" {
                let key = format!(r#"Software\Classes\{kind}\OpenWithProgids""#);
                for flags in [
                    "Flags: uninsdeletevalue uninsdeletekeyifempty; Tasks: contextmenu",
                    "Flags: deletevalue uninsdeletevalue uninsdeletekeyifempty; Tasks: not contextmenu",
                ] {
                    assert!(registry().any(|line| line.contains(&key)
                        && line.contains(r#"ValueName: "viewrs.Image""#)
                        && line.ends_with(flags)));
                }
            }
        }
    }

    #[test]
    fn package_script_stages_portable_marker_and_checksums_selected_artifacts() {
        let script = include_str!("../../../packaging/windows/package.ps1");
        for operation in [
            r#"New-Item -ItemType File -Path (Join-Path $portable "portable")"#,
            "Compress-Archive -LiteralPath $portable",
            "$artifacts = @($zip)",
            r#"$artifacts += Join-Path $output "viewrs-$version-windows-x64-setup.exe""#,
            "Get-FileHash -LiteralPath $artifact -Algorithm SHA256",
            r#"$hash  $([System.IO.Path]::GetFileName($artifact))"#,
            r#"Join-Path $output "SHA256SUMS.txt""#,
        ] {
            assert!(script.contains(operation), "{operation}");
        }
    }

    #[test]
    fn release_workflow_checks_versions_and_only_publishes_tag_pushes() {
        let workflow = include_str!("../../../.github/workflows/release.yml");
        for required in [
            "tags: ['v*']",
            "workflow_dispatch:",
            "contents: write",
            "persist-credentials: false",
            r#"tomllib.load(manifest)["workspace"]["package"]["version"]"#,
            r#"os.environ["GITHUB_REF"] != f"refs/tags/v{version}""#,
            "rustup override set 1.100.1-x86_64-pc-windows-msvc",
            "cargo fmt --all -- --check",
            "cargo clippy --workspace --all-targets --locked -- -D warnings",
            "cargo test --workspace --locked",
            "cargo check --workspace --all-targets --locked",
            "Inno Setup 6",
            "pwsh -File packaging/windows/package.ps1",
            "Get-FileHash",
        ] {
            assert!(workflow.contains(required), "{required}");
        }
        let publish = workflow.rsplit_once("      - name:").unwrap().1;
        assert!(publish.contains("if: github.event_name == 'push' && github.ref_type == 'tag'"));
        assert!(publish.contains("gh release create $env:GITHUB_REF_NAME --verify-tag"));
        assert!(
            publish.contains(
                r#""$base-setup.exe" "$base-portable.zip" "target/package/SHA256SUMS.txt""#
            )
        );
        assert_eq!(workflow.matches("gh release create").count(), 1);
    }
}
