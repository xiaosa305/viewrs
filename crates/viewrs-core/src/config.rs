use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum Language {
    #[default]
    #[serde(rename = "zh-CN")]
    ZhCn,
    #[serde(rename = "en-US")]
    EnUs,
}

#[derive(Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct AppConfig {
    pub language: Language,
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
            let config = AppConfig { language };
            assert_eq!(serde_json::to_string(&config).unwrap(), json);
            assert_eq!(serde_json::from_str::<AppConfig>(json).unwrap(), config);
        }
    }

    #[test]
    fn unknown_language_is_rejected() {
        assert!(serde_json::from_str::<AppConfig>(r#"{"language":"ZhCn"}"#).is_err());
    }
}
