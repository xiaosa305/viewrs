use super::{
    icons::Icon,
    theme::{GlassTheme, ICON_BUTTON_SIZE, PILL_HEIGHT, PILL_RADIUS},
};
use eframe::egui::{self, Color32, Frame, Margin, Response, Sense, Ui};
use std::time::Duration;

pub(crate) fn glass_island(theme: &GlassTheme) -> Frame {
    let padding = (PILL_HEIGHT - ICON_BUTTON_SIZE) / 2. - theme.highlight.width;
    Frame::new()
        .fill(theme.island)
        .stroke(theme.highlight)
        .corner_radius(PILL_RADIUS)
        .inner_margin(padding)
        .shadow(theme.shadow)
}

pub(crate) fn matte_card(theme: &GlassTheme) -> Frame {
    glass_island(theme)
        .fill(theme.matte)
        .inner_margin(12)
        .corner_radius(12)
}

pub(crate) fn icon_button(
    ui: &mut Ui,
    theme: &GlassTheme,
    icon: Icon,
    active: bool,
    name: &str,
    shortcut: Option<&str>,
) -> Response {
    let size = egui::Vec2::splat(ICON_BUTTON_SIZE);
    let (id, allocated) = ui.allocate_space(size);
    let rect = egui::Rect::from_center_size(allocated.center(), size);
    let response = ui.interact(rect, id, Sense::click());
    #[cfg(test)]
    ui.data_mut(|data| data.insert_temp(egui::Id::unique(("icon-button", name)), id));
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, response.enabled(), active, name)
    });
    let close = matches!(icon, Icon::Close) && response.hovered();
    let fill = if close {
        theme.close_hover
    } else if active {
        theme.accent
    } else if response.hovered() || response.has_focus() {
        theme.hover
    } else {
        Color32::TRANSPARENT
    };
    ui.painter()
        .circle_filled(rect.center(), ICON_BUTTON_SIZE / 2., fill);
    let color = if close || active {
        Color32::WHITE
    } else {
        theme.foreground
    };
    icon.paint(ui.painter(), rect.center(), color);
    delayed_tooltip(&response, theme, name, shortcut);
    response
}

fn tooltip_text(name: &str, shortcut: Option<&str>) -> String {
    match shortcut.filter(|key| !key.is_empty()) {
        Some(key) => format!("{name} ({key})"),
        None => name.to_owned(),
    }
}

const TOOLTIP_DELAY: Duration = Duration::from_millis(220);

#[derive(Clone, Copy)]
struct Hover {
    target: egui::Id,
    since: Duration,
    last_frame: u64,
}

pub(crate) fn delayed_tooltip(
    response: &Response,
    theme: &GlassTheme,
    name: &str,
    shortcut: Option<&str>,
) {
    let ctx = &response.ctx;
    let id = egui::Id::unique("current-tooltip");
    let target = response.id.with((name, shortcut));
    if !response.hovered() {
        ctx.data_mut(|data| {
            if data
                .get_temp::<Hover>(id)
                .is_some_and(|hover| hover.target == target)
            {
                data.remove::<Hover>(id);
            }
        });
        return;
    }
    let frame = ctx.cumulative_frame_nr();
    let now = Duration::try_from_secs_f64(ctx.input(|i| i.time)).unwrap_or_default();
    let elapsed = ctx.data_mut(|data| {
        let hover = data.get_temp_mut_or(
            id,
            Hover {
                target,
                since: now,
                last_frame: frame,
            },
        );
        if hover.target != target || frame.saturating_sub(hover.last_frame) > 1 {
            hover.target = target;
            hover.since = now;
        }
        hover.last_frame = frame;
        now.saturating_sub(hover.since)
    });
    if elapsed < TOOLTIP_DELAY {
        ctx.request_repaint_after(TOOLTIP_DELAY - elapsed);
        return;
    }
    let mut tooltip = egui::Tooltip::for_widget(response);
    tooltip.popup = tooltip.popup.frame(
        glass_island(theme)
            .inner_margin(Margin::symmetric(10, 5))
            .corner_radius(12),
    );
    tooltip.show(|ui| {
        ui.colored_label(theme.foreground, tooltip_text(name, shortcut));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltip_formats_localized_text_without_empty_parentheses() {
        assert_eq!(tooltip_text("关闭", None), "关闭");
        assert_eq!(tooltip_text("Close", Some("")), "Close");
        assert_eq!(
            tooltip_text("导出图像", Some("Ctrl+S")),
            "导出图像 (Ctrl+S)"
        );
    }

    #[test]
    fn justified_rail_keeps_a_centered_32_point_hit_area() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            ui.set_width(52.);
            ui.vertical_centered_justified(|ui| {
                let rail = ui.available_rect_before_wrap();
                assert_eq!(rail.width(), 52.);
                let button =
                    icon_button(ui, &GlassTheme::dark(), Icon::Close, false, "Close", None);
                let expected = egui::Rect::from_min_size(
                    rail.min + egui::vec2(10., 0.),
                    egui::Vec2::splat(32.),
                );
                assert_eq!(button.rect, expected);
                assert_eq!(button.interact_rect, expected);
            });
        });
        output.textures_delta.clear();
    }

    #[test]
    fn changing_file_names_restarts_delay_without_accumulating_hover_state() {
        let ctx = egui::Context::default();
        let frame = |time: f64, name: &str| {
            let mut id = egui::Id::NULL;
            let mut out = ctx.run_ui(
                egui::RawInput {
                    time: Some(time),
                    events: vec![egui::Event::PointerMoved(egui::pos2(12., 12.))],
                    ..Default::default()
                },
                |ui| {
                    let response =
                        ui.allocate_response(egui::vec2(160., 32.), egui::Sense::hover());
                    id = response.id;
                    delayed_tooltip(&response, &GlassTheme::dark(), name, None);
                    let other = ui.allocate_response(egui::vec2(160., 32.), egui::Sense::hover());
                    delayed_tooltip(&other, &GlassTheme::dark(), "other", None);
                },
            );
            out.textures_delta.clear();
            egui::Tooltip::was_tooltip_open_last_frame(&ctx, id)
        };
        frame(0., "start");
        for i in 1..=256 {
            assert!(!frame(f64::from(i) * 0.01, &format!("{i}.png")));
            assert_eq!(ctx.data(|data| data.count::<Hover>()), 1);
        }
        assert!(!frame(2.779, "256.png"));
        assert!(frame(2.780, "256.png"));
    }

    #[test]
    fn actual_buttons_have_fixed_geometry_and_independent_hover_delays() {
        for theme in [GlassTheme::dark(), GlassTheme::light()] {
            let ctx = egui::Context::default();
            let frame = |time: f64, pos: egui::Pos2| {
                let mut buttons = Vec::new();
                let input = egui::RawInput {
                    time: Some(time),
                    events: vec![egui::Event::PointerMoved(pos)],
                    ..Default::default()
                };
                let mut output = ctx.run_ui(input, |ui| {
                    buttons.clear();
                    let island = glass_island(&theme).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for name in ["Close", "关闭"] {
                                let button =
                                    icon_button(ui, &theme, Icon::Close, false, name, None);
                                assert_eq!(button.rect.size(), egui::Vec2::splat(32.));
                                buttons.push((button.id, button.rect.center()));
                            }
                        });
                    });
                    assert_eq!(island.response.rect.height(), 40.);
                });
                output.textures_delta.clear();
                buttons
            };
            let buttons = frame(0., egui::pos2(800., 500.));
            let (first, a) = buttons[0];
            let (second, b) = buttons[1];
            let open = |id| egui::Tooltip::was_tooltip_open_last_frame(&ctx, id);
            frame(1., a);
            frame(1.199, a);
            assert!(!open(first));
            frame(1.219, a);
            assert!(!open(first));
            frame(1.220, a);
            assert!(open(first));
            frame(1.230, b);
            assert!(!open(first) && !open(second));
            frame(1.300, a);
            assert!(!open(first));
            frame(1.520, a);
            assert!(open(first));
        }
    }
}
