use eframe::egui::{self, Pos2, Rect};
use std::time::Duration;

const IDLE: f64 = 2.5;
const FADE: f64 = 0.22;
const REVEAL: f64 = 0.12;

#[derive(Default)]
pub(crate) struct AutoHide {
    anchor: Option<Pos2>,
    active_until: Option<f64>,
    reveal: Option<(f64, f32)>,
    opacity: Option<f32>,
}

impl AutoHide {
    fn update(&mut self, now: f64, pointer: Option<Pos2>, wake: bool, pinned: bool) -> f32 {
        let moved = match (self.anchor, pointer) {
            (Some(start), Some(pos)) => start.distance(pos) >= 3.,
            (None, Some(_)) => true,
            _ => false,
        };
        let opacity = self.opacity.unwrap_or(1.);
        if pinned || moved || wake || self.active_until.is_none() {
            self.active_until = Some(now + IDLE);
            self.anchor = pointer;
            if opacity < 1. && self.reveal.is_none() {
                self.reveal = Some((now, opacity));
            }
        }
        let elapsed = now - self.active_until.unwrap_or(now);
        let value = if pinned {
            1.
        } else if let Some((start, from)) = self.reveal {
            from + (1. - from) * ((now - start) / REVEAL).clamp(0., 1.) as f32
        } else {
            (1. - elapsed / FADE).clamp(0., 1.) as f32
        };
        if value >= 1. {
            self.reveal = None;
        }
        self.opacity = Some(value);
        value
    }

    pub(crate) fn show(
        &mut self,
        ctx: &egui::Context,
        pinned: bool,
        islands: &[Rect],
        corner: Rect,
    ) -> f32 {
        let (now, pointer, activity, focused) = ctx.input(|i| {
            (
                i.time,
                i.pointer.hover_pos(),
                i.pointer.any_down()
                    || i.events.iter().any(|e| {
                        matches!(
                            e,
                            egui::Event::Key { pressed: true, .. }
                                | egui::Event::MouseWheel { .. }
                                | egui::Event::PointerButton { pressed: true, .. }
                                | egui::Event::Copy
                        )
                    }),
                i.focused && !i.events.contains(&egui::Event::WindowFocused(false)),
            )
        });
        let hover =
            pointer.is_some_and(|p| corner.contains(p) || islands.iter().any(|r| r.contains(p)));
        let opacity = self.update(now, pointer, activity || hover || !focused, pinned);
        if self.reveal.is_some() || (opacity > 0. && opacity < 1.) {
            ctx.request_repaint();
        } else if opacity > 0. && !pinned && !hover && focused {
            ctx.request_repaint_after(Duration::from_secs_f64(
                (self.active_until.unwrap_or(now) - now).max(0.),
            ));
        }
        opacity
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    #[test]
    fn stillness_fade_dead_zone_reveal_and_pinning() {
        let mut state = AutoHide::default();
        let p = Some(pos2(10., 10.));
        assert_eq!(state.update(3., p, false, false), 1.);
        assert_eq!(state.update(5.5, Some(pos2(12.9, 10.)), false, false), 1.);
        assert!((state.update(5.61, p, false, false) - 0.5).abs() < 0.001);
        assert_eq!(state.update(5.73, p, false, false), 0.);
        assert_eq!(state.update(6., Some(pos2(13., 10.)), false, false), 0.);
        assert!((state.update(6.06, p, false, false) - 0.5).abs() < 0.001);
        assert_eq!(state.update(6.13, p, false, false), 1.);
        assert_eq!(state.update(10., p, false, false), 0.);
        assert_eq!(state.update(11., p, false, true), 1.);
        assert_eq!(state.update(20., p, false, true), 1.);
    }
}
