use super::{
    icons::Icon,
    theme::{EDGE_MARGIN, GlassTheme, ICON_BUTTON_SIZE, PILL_HEIGHT},
    widgets::{glass_island, icon_button},
};
use crate::i18n::{Key, text};
use eframe::egui::{self, CursorIcon, Pos2, Rect, ResizeDirection, ViewportCommand, pos2, vec2};
use viewrs_core::Language;

const EDGE: f32 = 6.;
const WIDTH: f32 = PILL_HEIGHT + 2. * ICON_BUTTON_SIZE;

pub(crate) enum Action {
    Close,
    ExitFullscreen,
}

pub(crate) fn controls_rect(screen: Rect) -> Rect {
    Rect::from_min_size(
        screen.right_top() + vec2(-EDGE_MARGIN - WIDTH, EDGE_MARGIN),
        vec2(WIDTH, PILL_HEIGHT),
    )
}

pub(crate) fn drag_rect(screen: Rect, left: f32, right: f32) -> Rect {
    Rect::from_min_max(
        pos2(left.max(screen.left() + EDGE), screen.top() + EDGE),
        pos2(right.min(screen.right() - EDGE), screen.top() + EDGE + 44.),
    )
}

pub(crate) fn resize_at(screen: Rect, pos: Pos2) -> Option<(ResizeDirection, CursorIcon)> {
    use CursorIcon::{ResizeHorizontal, ResizeNeSw, ResizeNwSe, ResizeVertical};
    use ResizeDirection::*;
    if !screen.contains(pos) {
        return None;
    }
    let left = pos.x < screen.left() + EDGE;
    let right = pos.x > screen.right() - EDGE;
    let top = pos.y < screen.top() + EDGE;
    let bottom = pos.y > screen.bottom() - EDGE;
    Some(match (left, right, top, bottom) {
        (true, _, true, _) => (NorthWest, ResizeNwSe),
        (_, true, true, _) => (NorthEast, ResizeNeSw),
        (true, _, _, true) => (SouthWest, ResizeNeSw),
        (_, true, _, true) => (SouthEast, ResizeNwSe),
        (true, _, _, _) => (West, ResizeHorizontal),
        (_, true, _, _) => (East, ResizeHorizontal),
        (_, _, true, _) => (North, ResizeVertical),
        (_, _, _, true) => (South, ResizeVertical),
        _ => return None,
    })
}

pub(crate) fn show(
    ui: &egui::Ui,
    theme: &GlassTheme,
    language: Language,
    fullscreen: bool,
    exit_key: Option<&str>,
    drag: Rect,
    opacity: f32,
) -> Option<Action> {
    let ctx = ui.ctx();
    let screen = ctx.content_rect();
    let controls = controls_rect(screen);
    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    let resize = !maximized && !fullscreen;
    let enabled = ui.is_enabled() && !egui::Popup::is_any_open(ctx);
    if resize {
        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("window-border"),
        ))
        .rect_stroke(screen, 0, theme.window_border, egui::StrokeKind::Inside);
        if enabled {
            let horizontal = vec2(screen.width(), EDGE);
            let vertical = vec2(EDGE, screen.height());
            for (index, (origin, size)) in [
                (screen.left_top(), horizontal),
                (screen.left_bottom() - vec2(0., EDGE), horizontal),
                (screen.left_top(), vertical),
                (screen.right_top() - vec2(EDGE, 0.), vertical),
            ]
            .into_iter()
            .enumerate()
            {
                egui::Area::new(egui::Id::unique(("resize-edge", index)))
                    .fixed_pos(origin)
                    .default_size(size)
                    .constrain(false)
                    .movable(false)
                    .order(egui::Order::Foreground)
                    .sense(egui::Sense::click_and_drag())
                    .show(ctx, |ui| ui.set_min_size(size));
            }
            if let Some((_, cursor)) =
                ctx.input(|i| i.pointer.hover_pos().and_then(|p| resize_at(screen, p)))
            {
                ctx.set_cursor_icon(cursor);
            }
            if ctx.current_pass_index() == 0
                && let Some((direction, _)) = ctx.input(|i| {
                    i.events.iter().find_map(|event| match event {
                        egui::Event::PointerButton {
                            pos,
                            pressed: true,
                            button: egui::PointerButton::Primary,
                            ..
                        } => resize_at(screen, *pos),
                        _ => None,
                    })
                })
            {
                ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
            }
        }
    }
    if opacity <= 0. {
        if resize {
            consume_pointer(ctx, |p| resize_at(screen, p).is_some());
        }
        return None;
    }
    if !fullscreen && enabled && drag.is_positive() {
        let response = egui::Area::new(egui::Id::unique("window-drag"))
            .fixed_pos(drag.min)
            .default_size(drag.size())
            .movable(false)
            .fade_in(false)
            .sense(egui::Sense::click_and_drag())
            .show(ctx, |ui| ui.set_min_size(drag.size()))
            .response;
        if response.double_clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
        } else if response.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
    }
    let mut action = None;
    egui::Area::new(egui::Id::unique("window-controls"))
        .fixed_pos(controls.min)
        .default_size(controls.size())
        .movable(false)
        .fade_in(false)
        .show(ctx, |ui| {
            ui.set_opacity(opacity);
            if !enabled {
                ui.disable();
            }
            glass_island(theme).show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 0.;
                ui.horizontal(|ui| {
                    let mut button = |icon, key, shortcut: Option<&str>| {
                        let name = text(language, key);
                        let response = icon_button(ui, theme, icon, false, name, shortcut);
                        #[cfg(test)]
                        ui.data_mut(|data| {
                            data.insert_temp(egui::Id::unique(("window-button", name)), response.id)
                        });
                        response.clicked()
                    };
                    if button(Icon::Minimize, Key::Minimize, None) {
                        ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                    }
                    let (icon, key) = if fullscreen {
                        (Icon::Restore, Key::ExitFullscreen)
                    } else if maximized {
                        (Icon::Restore, Key::Restore)
                    } else {
                        (Icon::Maximize, Key::Maximize)
                    };
                    if button(icon, key, exit_key) {
                        if fullscreen {
                            action = Some(Action::ExitFullscreen);
                        } else {
                            ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
                        }
                    }
                    if button(Icon::Close, Key::Close, None) {
                        action = Some(Action::Close);
                    }
                });
            });
        });
    // 画布、标注和像素工具按原始事件处理输入，保留从画布开始的拖动与释放。
    let blocked = |p| {
        controls.contains(p)
            || (!fullscreen && drag.contains(p))
            || (resize && resize_at(screen, p).is_some())
    };
    consume_pointer(ctx, blocked);
    action
}

pub(crate) fn consume_pointer(ctx: &egui::Context, blocked: impl Fn(Pos2) -> bool) {
    ctx.input_mut(|i| {
        let wheel = i.pointer.hover_pos().is_some_and(&blocked);
        i.events.retain(|event| match event {
            egui::Event::PointerButton {
                pos, pressed: true, ..
            } => !blocked(*pos),
            egui::Event::MouseWheel { .. } => !wheel,
            _ => true,
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_edges_own_hover_and_clicks_above_the_canvas() {
        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(320., 240.));
        let render = |events| {
            let mut hit = false;
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ui| {
                    show(
                        ui,
                        &GlassTheme::dark(),
                        Language::EnUs,
                        false,
                        None,
                        Rect::NOTHING,
                        1.,
                    );
                    let response = ui.interact(
                        screen,
                        egui::Id::unique("test-canvas"),
                        egui::Sense::click_and_drag(),
                    );
                    hit |= response.hover_pos().is_some()
                        || response.clicked()
                        || response.double_clicked();
                },
            );
            out.textures_delta.clear();
            (hit, out.platform_output.cursor_icon)
        };
        render(vec![]);
        render(vec![]);
        for (p, expected) in [
            (pos2(3., 100.), CursorIcon::ResizeHorizontal),
            (pos2(319., 100.), CursorIcon::ResizeHorizontal),
            (pos2(90., 3.), CursorIcon::ResizeVertical),
            (pos2(90., 239.), CursorIcon::ResizeVertical),
            (pos2(1., 1.), CursorIcon::ResizeNwSe),
            (pos2(318., 1.), CursorIcon::ResizeNeSw),
        ] {
            for _ in 0..2 {
                let mouse = |pressed| egui::Event::PointerButton {
                    pos: p,
                    pressed,
                    button: egui::PointerButton::Primary,
                    modifiers: Default::default(),
                };
                assert_eq!(
                    render(vec![
                        egui::Event::PointerMoved(p),
                        mouse(true),
                        mouse(false)
                    ]),
                    (false, expected)
                );
            }
        }
        assert!(render(vec![egui::Event::PointerMoved(screen.center())]).0);
    }
}
