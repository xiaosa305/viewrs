use eframe::egui;
use viewrs_core::{AppConfig, Language};

use crate::i18n::{Key, text};

pub struct Viewrs {
    config: AppConfig,
    has_chinese: bool,
}

impl Viewrs {
    pub fn new(has_chinese: bool) -> Self {
        let mut config = AppConfig::default();
        if !has_chinese {
            config.language = Language::EnUs;
        }
        Self {
            config,
            has_chinese,
        }
    }

    pub fn title(&self) -> &'static str {
        text(self.config.language, Key::Title)
    }

    fn switch_label(&self) -> &'static str {
        let key = if self.has_chinese {
            Key::SwitchLanguage
        } else {
            Key::DisabledSwitch
        };
        text(self.config.language, key)
    }

    fn switch_language(&mut self) {
        self.config.language = match self.config.language {
            Language::ZhCn => Language::EnUs,
            Language::EnUs => Language::ZhCn,
        };
    }
}

impl eframe::App for Viewrs {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.set_min_height(40.0);
                let button =
                    egui::Button::new(self.switch_label()).min_size(egui::vec2(84.0, 28.0));
                if ui.add_enabled(self.has_chinese, button).clicked() {
                    self.switch_language();
                    ui.ctx()
                        .send_viewport_cmd(egui::ViewportCommand::Title(self.title().into()));
                }
            });
        });

        egui::CentralPanel::default().show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() * 0.45 - 36.0).max(0.0));
                ui.heading(egui::RichText::new(self.title()).size(28.0).strong());
                ui.add_space(8.0);
                ui.label(egui::RichText::new(text(self.config.language, Key::Empty)).size(16.0));
                if !self.has_chinese {
                    ui.add_space(12.0);
                    ui.label(
                        egui::RichText::new(text(self.config.language, Key::FontUnavailable))
                            .size(14.0),
                    );
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_languages_updates_the_title_and_target_language() {
        let mut app = Viewrs::new(true);
        assert_eq!(app.title(), text(Language::ZhCn, Key::Title));
        assert_eq!(app.switch_label(), "English");
        app.switch_language();
        assert_eq!(app.title(), text(Language::EnUs, Key::Title));
        assert_eq!(app.switch_label(), "简体中文");
        app.switch_language();
        assert_eq!(app.config.language, Language::ZhCn);
    }

    #[test]
    fn unavailable_font_keeps_all_visible_labels_in_english() {
        let app = Viewrs::new(false);
        assert_eq!(app.config.language, Language::EnUs);
        assert!(app.title().is_ascii());
        assert!(app.switch_label().is_ascii());
        assert!(text(app.config.language, Key::Empty).is_ascii());
        assert!(text(app.config.language, Key::FontUnavailable).is_ascii());
    }
}
