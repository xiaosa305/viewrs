use eframe::egui::FontData;

use super::Platform;

pub struct System;

impl Platform for System {
    fn chinese_font(_labels: &[&str]) -> Option<FontData> {
        None
    }
}
