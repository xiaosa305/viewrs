use crate::InputBindings;
use serde::{Deserialize, Serialize};
use std::{
    io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum Language {
    #[default]
    #[serde(rename = "zh-CN")]
    ZhCn,
    #[serde(rename = "en-US")]
    EnUs,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeMode {
    System,
    Light,
    #[default]
    Dark,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum InstanceMode {
    #[default]
    Single,
    Multiple,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExternalOpenMode {
    #[default]
    NewTab,
    ReplaceCurrent,
}

fn enabled() -> bool {
    true
}

fn default_interval() -> u64 {
    3
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AppConfig {
    pub language: Language,
    #[serde(default)]
    pub theme: ThemeMode,
    #[serde(default)]
    pub instance_mode: InstanceMode,
    #[serde(default)]
    pub check_updates_on_startup: bool,
    #[serde(default)]
    pub input: InputBindings,
    #[serde(default = "default_interval")]
    pub slideshow_interval_secs: u64,
    #[serde(default = "enabled")]
    pub slideshow_loop: bool,
    #[serde(default = "enabled")]
    pub icc_enabled: bool,
    #[serde(default)]
    pub external_open_mode: ExternalOpenMode,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            language: Language::default(),
            theme: ThemeMode::default(),
            instance_mode: InstanceMode::default(),
            check_updates_on_startup: false,
            input: InputBindings::default(),
            slideshow_interval_secs: default_interval(),
            slideshow_loop: true,
            icc_enabled: true,
            external_open_mode: ExternalOpenMode::default(),
        }
    }
}

impl AppConfig {
    pub fn from_json_str(text: &str) -> serde_json::Result<Self> {
        serde_json::from_str(text)
    }

    pub fn to_json_pretty(&self) -> serde_json::Result<String> {
        serde_json::to_string_pretty(self)
    }
}

pub fn config_path(exe_dir: &Path, app_data_dir: Option<&Path>) -> io::Result<Option<PathBuf>> {
    let portable = exe_dir.join("viewrs.json");
    if exe_dir.join("portable").try_exists()? || portable.try_exists()? {
        return Ok(Some(portable));
    }
    Ok(app_data_dir.map(|dir| dir.join("viewrs").join("config.json")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_language_is_simplified_chinese() {
        assert_eq!(AppConfig::default().language, Language::ZhCn);
    }

    #[test]
    fn language_tags_are_stable_in_both_directions() {
        for (language, json) in [
            (Language::ZhCn, r#"{"language":"zh-CN"}"#),
            (Language::EnUs, r#"{"language":"en-US"}"#),
        ] {
            let config = AppConfig::from_json_str(json).unwrap();
            assert_eq!(config.language, language);
            assert_eq!(config.theme, ThemeMode::Dark);
            assert_eq!(config.instance_mode, InstanceMode::Single);
            assert!(!config.check_updates_on_startup);
            assert_eq!(config.input, InputBindings::default());
            assert_eq!(config.slideshow_interval_secs, 3);
            assert!(config.slideshow_loop && config.icc_enabled);
            assert_eq!(config.external_open_mode, ExternalOpenMode::NewTab);
            let saved = config.to_json_pretty().unwrap();
            assert_eq!(AppConfig::from_json_str(&saved).unwrap(), config);
            let value: serde_json::Value = serde_json::from_str(&saved).unwrap();
            assert_eq!(
                serde_json::json!({"language": value["language"]}).to_string(),
                json
            );
            assert_eq!(value["external_open_mode"], "new-tab");
            assert_eq!(value["theme"], "dark");
            assert_eq!(value["instance_mode"], "single");
        }
    }

    #[test]
    fn rejects_duplicate_and_unknown_shortcuts_on_load() {
        let mut value = serde_json::to_value(AppConfig::default()).unwrap();
        let first = value["input"]["shortcuts"][0][1].clone();
        value["input"]["shortcuts"][2][1] = first;
        assert!(AppConfig::from_json_str(&value.to_string()).is_err());
        value["input"]["shortcuts"][2][1]["key"] = serde_json::json!("unknown-key");
        assert!(serde_json::from_value::<AppConfig>(value).is_err());
    }

    #[test]
    fn portable_markers_take_priority_without_creating_config_files() -> io::Result<()> {
        use std::fs;
        let dir = std::env::temp_dir().join(format!("viewrs-config-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let data = dir.join("appdata");
        let marker = dir.join("portable");
        let config = dir.join("viewrs.json");
        assert_eq!(config_path(&dir, None)?, None);
        assert_eq!(
            config_path(&dir, Some(&data))?,
            Some(data.join("viewrs/config.json"))
        );
        assert!(!data.try_exists()?);
        fs::write(&marker, [])?;
        assert_eq!(config_path(&dir, Some(&data))?, Some(config.clone()));
        assert!(!config.try_exists()?);
        fs::rename(&marker, &config)?;
        assert_eq!(config_path(&dir, None)?, Some(config.clone()));
        fs::remove_file(config)?;
        fs::remove_dir(dir)
    }

    #[test]
    fn unknown_language_is_rejected() {
        assert!(serde_json::from_str::<AppConfig>(r#"{"language":"ZhCn"}"#).is_err());
    }
}
