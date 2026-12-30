use eframe::egui::{Color32, Shadow, Stroke};

pub(crate) const PILL_HEIGHT: f32 = 40.0;
pub(crate) const PILL_RADIUS: f32 = PILL_HEIGHT / 2.0;
pub(crate) const RAIL_WIDTH: f32 = 52.0;
pub(crate) const RAIL_RADIUS: f32 = RAIL_WIDTH / 2.0;
pub(crate) const ICON_BUTTON_SIZE: f32 = 32.0;
pub(crate) const ICON_GLYPH: f32 = 18.0;
pub(crate) const ICON_STROKE: f32 = 1.5;
pub(crate) const ISLAND_GAP: f32 = 12.0;
pub(crate) const EDGE_MARGIN: f32 = 14.0;

pub(crate) struct GlassTheme {
    pub(crate) canvas: Color32,
    pub(crate) foreground: Color32,
    pub(crate) island: Color32,
    pub(crate) highlight: Stroke,
    pub(crate) shadow: Shadow,
    pub(crate) matte: Color32,
    pub(crate) hover: Color32,
    pub(crate) accent: Color32,
    pub(crate) close_hover: Color32,
    pub(crate) window_border: Stroke,
}

fn shadow(alpha: u8) -> Shadow {
    Shadow {
        offset: [0, 6],
        blur: 18,
        spread: 0,
        color: Color32::from_black_alpha(alpha),
    }
}

impl GlassTheme {
    pub(crate) fn from_ui(ui: &eframe::egui::Ui) -> Self {
        if ui.visuals().dark_mode {
            Self::dark()
        } else {
            Self::light()
        }
    }

    pub(crate) fn dark() -> Self {
        Self {
            canvas: Color32::from_rgb(18, 19, 22),
            foreground: Color32::WHITE,
            island: Color32::from_rgba_unmultiplied(28, 30, 35, 199),
            highlight: Stroke::new(1., Color32::from_white_alpha(36)),
            shadow: shadow(92),
            matte: Color32::from_rgba_unmultiplied(30, 32, 38, 245),
            hover: Color32::from_white_alpha(26),
            accent: Color32::from_rgb(10, 132, 255),
            close_hover: Color32::from_rgba_unmultiplied(232, 17, 35, 217),
            window_border: Stroke::new(1., Color32::from_white_alpha(20)),
        }
    }

    pub(crate) fn light() -> Self {
        Self {
            canvas: Color32::from_rgb(233, 236, 239),
            foreground: Color32::from_rgb(18, 19, 22),
            island: Color32::from_rgba_unmultiplied(248, 249, 251, 204),
            highlight: Stroke::new(1., Color32::from_white_alpha(184)),
            shadow: shadow(31),
            matte: Color32::from_rgba_unmultiplied(250, 251, 252, 245),
            hover: Color32::from_black_alpha(15),
            accent: Color32::from_rgb(0, 122, 255),
            close_hover: Color32::from_rgba_unmultiplied(232, 17, 35, 224),
            window_border: Stroke::new(1., Color32::from_black_alpha(26)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_palettes_share_geometry_and_keep_their_materials() {
        assert_eq!(
            [
                PILL_HEIGHT,
                PILL_RADIUS,
                RAIL_WIDTH,
                RAIL_RADIUS,
                ICON_BUTTON_SIZE,
                ICON_GLYPH,
                ICON_STROKE,
                ISLAND_GAP,
                EDGE_MARGIN
            ],
            [40., 20., 52., 26., 32., 18., 1.5, 12., 14.]
        );
        let dark = GlassTheme::dark();
        let light = GlassTheme::light();
        let rgba = Color32::from_rgba_unmultiplied;
        assert_eq!(dark.canvas, Color32::from_rgb(0x12, 0x13, 0x16));
        assert_eq!(light.canvas, Color32::from_rgb(0xe9, 0xec, 0xef));
        assert_eq!(dark.accent, Color32::from_rgb(0x0a, 0x84, 0xff));
        assert_eq!(light.accent, Color32::from_rgb(0, 0x7a, 0xff));
        assert_eq!(dark.island, rgba(28, 30, 35, 199));
        assert_eq!(light.island, rgba(248, 249, 251, 204));
        assert_eq!(dark.matte, rgba(30, 32, 38, 245));
        assert_eq!(light.matte, rgba(250, 251, 252, 245));
        for (theme, highlight, opacity, hover, close, border) in [
            (
                dark,
                36,
                92,
                Color32::from_white_alpha(26),
                217,
                Color32::from_white_alpha(20),
            ),
            (
                light,
                184,
                31,
                Color32::from_black_alpha(15),
                224,
                Color32::from_black_alpha(26),
            ),
        ] {
            assert_eq!(
                theme.highlight,
                Stroke::new(1., Color32::from_white_alpha(highlight))
            );
            assert_eq!(theme.shadow.offset, [0, 6]);
            assert_eq!(theme.shadow.blur, 18);
            assert_eq!(theme.shadow.color, Color32::from_black_alpha(opacity));
            assert_eq!(theme.hover, hover);
            assert_eq!(theme.close_hover, rgba(232, 17, 35, close));
            assert_eq!(theme.window_border, Stroke::new(1., border));
        }
    }
}
