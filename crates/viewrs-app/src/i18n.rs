use viewrs_core::Language;

#[derive(Clone, Copy)]
pub enum Key {
    Title,
    Empty,
    SwitchLanguage,
    DisabledSwitch,
    FontUnavailable,
}

pub fn text(language: Language, key: Key) -> &'static str {
    let (zh, en) = match key {
        Key::Title => ("viewrs 图片查看器", "viewrs Image Viewer"),
        Key::Empty => ("尚未打开图片", "No image open"),
        Key::SwitchLanguage => ("English", "简体中文"),
        Key::DisabledSwitch => ("中文", "Chinese"),
        Key::FontUnavailable => ("未找到可用的中文字体", "Chinese font unavailable"),
    };
    match language {
        Language::ZhCn => zh,
        Language::EnUs => en,
    }
}

pub fn chinese_labels() -> [&'static str; 3] {
    [
        text(Language::ZhCn, Key::Title),
        text(Language::ZhCn, Key::Empty),
        text(Language::EnUs, Key::SwitchLanguage),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_keys_are_translated_and_visible_chinese_is_probed() {
        for key in [
            Key::Title,
            Key::Empty,
            Key::SwitchLanguage,
            Key::DisabledSwitch,
            Key::FontUnavailable,
        ] {
            let zh = text(Language::ZhCn, key);
            let en = text(Language::EnUs, key);
            assert!(!zh.trim().is_empty() && !en.trim().is_empty());
            assert_ne!(zh, en);
            if !matches!(key, Key::DisabledSwitch | Key::FontUnavailable) {
                for label in [zh, en] {
                    assert!(label.is_ascii() || chinese_labels().contains(&label));
                }
            }
        }
    }
}
