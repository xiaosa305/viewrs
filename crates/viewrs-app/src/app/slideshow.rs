use crate::ui::{icons::Icon, theme::GlassTheme, widgets::icon_button};
use std::time::Duration;

use viewrs_codec::DecodeRequestId;
use viewrs_core::{SlideshowConfig, SlideshowState};

use super::{InputKey, Key, PendingAction, Viewrs, egui, text};

#[derive(Default)]
pub(super) struct Slideshow {
    state: Option<SlideshowState>,
    pending: Option<(DecodeRequestId, usize)>,
}

fn now(ctx: &egui::Context) -> Duration {
    Duration::try_from_secs_f64(ctx.input(|i| i.time)).unwrap_or_default()
}

impl Viewrs {
    fn slide_config(&self) -> SlideshowConfig {
        SlideshowConfig::new(
            self.config.slideshow_interval_secs,
            self.config.slideshow_loop,
        )
    }

    fn slide_position(&self) -> Option<(usize, usize)> {
        let dir = self.viewer.directory()?;
        let current = dir.current_index()?;
        (dir.len() > 1).then_some((current, dir.len()))
    }

    fn slide_blocked(&self, ctx: &egui::Context) -> bool {
        self.slide_busy() || egui::Popup::is_any_open(ctx)
    }

    fn slide_busy(&self) -> bool {
        self.pending.is_some()
            || self.settings.open
            || self.export.is_some()
            || self.snapshot_action.is_some()
            || self.color.open
            || self.annotating
            || self.editing_pixels
            || self.pixel.active()
            || self.pixel.modal()
            || self.inspector.picking
            || self.comparing
            || self.busy()
    }

    fn cancel_slide(&mut self) {
        if let Some((request, _)) = self.slideshow.pending.take()
            && self.viewer.active_decode == Some(request)
        {
            self.viewer.cancel_pending();
        }
    }

    pub(super) fn stop_slideshow(&mut self) {
        self.cancel_slide();
        self.slideshow.state = None;
    }

    fn restart_slide_timer(&mut self, time: Duration, paused: bool) {
        let mut state = SlideshowState::new(self.slide_config());
        state.play(time);
        if paused {
            state.pause(time);
        }
        self.slideshow.state = Some(state);
    }

    fn pause_slideshow(&mut self, time: Duration) {
        self.cancel_slide();
        if let Some(state) = &mut self.slideshow.state {
            state.pause(time);
            // 非循环末张尚未解码成功时，核心时钟已停止，仍须允许从原图恢复。
            if !state.is_paused() {
                self.restart_slide_timer(time, true);
            }
        }
    }

    fn toggle_slideshow(&mut self, ctx: &egui::Context) {
        let time = now(ctx);
        if self
            .slideshow
            .state
            .as_ref()
            .is_some_and(|state| !state.is_paused())
        {
            self.pause_slideshow(time);
        } else if self.slide_position().is_some()
            && !self.slide_blocked(ctx)
            && !self.viewer.loading()
            && self.config_ready()
        {
            if let Some(state) = &mut self.slideshow.state {
                state.play(time);
            } else {
                self.restart_slide_timer(time, false);
            }
        }
        ctx.request_repaint();
    }

    pub(super) fn slideshow_shortcut_down(&self, ctx: &egui::Context) -> bool {
        self.slideshow.state.is_some()
            && ctx.input(|input| {
                input.modifiers.is_none()
                    && (input.key_down(InputKey::Space) || input.key_down(InputKey::Escape))
            })
    }

    pub(super) fn slideshow_key(
        &mut self,
        ctx: &egui::Context,
        key: InputKey,
        repeat: bool,
        modifiers: egui::Modifiers,
    ) -> bool {
        if self.slideshow.state.is_none()
            || !modifiers.is_none()
            || !matches!(key, InputKey::Space | InputKey::Escape)
        {
            return false;
        }
        if !repeat {
            if key == InputKey::Escape {
                self.stop_slideshow();
                ctx.request_repaint();
            } else {
                self.toggle_slideshow(ctx);
            }
        }
        true
    }

    fn set_slide_config(&mut self, config: SlideshowConfig, time: Duration) {
        self.config.slideshow_interval_secs = config.interval_secs();
        self.config.slideshow_loop = config.loop_playback;
        self.save_config();
        if let Some(state) = &self.slideshow.state {
            self.restart_slide_timer(time, state.is_paused());
        }
    }

    pub(super) fn slideshow_controls(&mut self, ui: &mut egui::Ui) {
        let language = self.language();
        let active = self.slideshow.state.is_some();
        let paused = self
            .slideshow
            .state
            .as_ref()
            .is_some_and(SlideshowState::is_paused);
        let button = if !active {
            Key::Slideshow
        } else if paused {
            Key::Play
        } else {
            Key::Pause
        };
        let in_menu = ui
            .stack()
            .iter()
            .any(|stack| stack.kind() == Some(egui::UiKind::Menu));
        let ready = self.slide_position().is_some()
            && self.config_ready()
            && !self.slide_busy()
            && (in_menu || !egui::Popup::is_any_open(ui.ctx()))
            && (!self.viewer.loading() || active && !paused);
        ui.add_enabled_ui(ready, |ui| {
            let icon = if active && !paused {
                Icon::Pause
            } else {
                Icon::Slideshow
            };
            if icon_button(
                ui,
                &GlassTheme::from_ui(ui),
                icon,
                active,
                text(language, button),
                active.then(|| text(language, Key::ShortcutSpace)),
            )
            .clicked()
            {
                if in_menu {
                    egui::Popup::close_all(ui.ctx());
                }
                self.toggle_slideshow(ui.ctx());
            }
        });
    }

    pub(super) fn slideshow_menu(&mut self, ui: &mut egui::Ui) {
        if self.slide_position().is_none() {
            return;
        }
        let language = self.language();
        let label = |key| text(language, key);
        if self.slideshow.state.is_some() {
            let stop = egui::Atom::paint(
                egui::Vec2::splat(crate::ui::theme::ICON_GLYPH),
                |ui, args| {
                    Icon::Stop.paint(ui.painter(), args.rect.center(), args.fallback_text_color);
                },
            );
            if ui
                .add(egui::Button::new((stop, label(Key::StopSlideshow))))
                .clicked()
            {
                self.stop_slideshow();
                ui.close();
            }
        }
        ui.add_enabled_ui(
            self.config_ready() && !self.slide_busy() && !self.viewer.loading(),
            |ui| {
                let mut interval = self.slide_config().interval_secs();
                ui.label(label(Key::SlideInterval));
                let seconds = ui.add(egui::DragValue::new(&mut interval).range(1..=60));
                let mut looping = self.config.slideshow_loop;
                let toggle = ui.checkbox(&mut looping, label(Key::SlideLoop));
                if seconds.changed() || toggle.changed() {
                    self.set_slide_config(SlideshowConfig::new(interval, looping), now(ui.ctx()));
                }
            },
        );
    }

    pub(super) fn update_slideshow(&mut self, ctx: &egui::Context) {
        if ctx.current_pass_index() == 0 && self.slideshow.state.is_some() {
            self.tick_slideshow(ctx, now(ctx));
        }
    }

    fn tick_slideshow(&mut self, ctx: &egui::Context, time: Duration) {
        let Some((current, count)) = self.slide_position() else {
            self.stop_slideshow();
            return;
        };
        if self
            .slideshow
            .state
            .as_ref()
            .is_none_or(SlideshowState::is_paused)
        {
            return;
        }
        if self.slide_blocked(ctx) {
            self.pause_slideshow(time);
            ctx.request_repaint();
            return;
        }
        if self.viewer.loading() {
            if self
                .slideshow
                .pending
                .is_none_or(|(id, _)| Some(id) != self.viewer.active_decode)
            {
                self.pause_slideshow(time);
                ctx.request_repaint();
            }
            return;
        }
        if let Some((_, target)) = self.slideshow.pending.take() {
            if current != target {
                self.pause_slideshow(time);
                ctx.request_repaint();
                return;
            }
            // 以新图成功上屏的时刻起算，慢解码不消耗新图展示时间。
            self.restart_slide_timer(time, false);
        }
        let Some(state) = &mut self.slideshow.state else {
            return;
        };
        if let Some(next) = state.advance(time, current, count) {
            // 复用正常切图、相邻预加载、已打开标签路由和未保存守护。
            self.request(ctx, PendingAction::Select(next));
            if self.slideshow.state.is_some() {
                if let Some(id) = self.viewer.active_decode {
                    self.slideshow.pending = Some((id, next));
                } else {
                    self.pause_slideshow(time);
                }
            }
            ctx.request_repaint();
        } else if let Some(deadline) = state.next_deadline() {
            ctx.request_repaint_after(deadline.saturating_sub(time));
        } else {
            self.stop_slideshow();
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests;
