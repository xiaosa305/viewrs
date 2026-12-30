use super::{InputKey, Key, Language, Viewrs, egui, persistence::Persistence, text};
use crate::ui::{theme::GlassTheme, widgets::delayed_tooltip};
use viewrs_core::{
    BindableAction as Binding, ExternalOpenMode, InputBindings, InstanceMode, Key as ConfigKey,
    KeyChord, ThemeMode, WheelBehavior,
};

use super::updates::Status;
use crate::platform::{Platform, System};

#[derive(Default)]
pub(super) struct Launcher {
    worker: Option<(Key, std::thread::JoinHandle<std::io::Result<()>>)>,
    failure: Option<Key>,
}

impl Launcher {
    fn start(
        &mut self,
        ctx: &egui::Context,
        error: Key,
        action: impl FnOnce() -> std::io::Result<()> + Send + 'static,
    ) {
        if self.worker.is_some() {
            return;
        }
        self.worker = std::thread::Builder::new()
            .name("viewrs-launch".into())
            .spawn(action)
            .ok()
            .map(|worker| (error, worker));
        self.failure = self.worker.is_none().then_some(error);
        ctx.request_repaint();
    }

    pub(super) fn poll(&mut self, ctx: &egui::Context) {
        if self
            .worker
            .as_ref()
            .is_some_and(|(_, worker)| !worker.is_finished())
        {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        } else if let Some((error, worker)) = self.worker.take()
            && !matches!(worker.join(), Ok(Ok(())))
        {
            self.failure = Some(error);
        }
    }
}

impl Drop for Launcher {
    fn drop(&mut self) {
        if let Some((_, worker)) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

const KEY_MAP: &[(InputKey, ConfigKey, Key)] = &[
    (
        InputKey::ArrowLeft,
        ConfigKey::ArrowLeft,
        Key::ShortcutArrowLeft,
    ),
    (
        InputKey::ArrowRight,
        ConfigKey::ArrowRight,
        Key::ShortcutArrowRight,
    ),
    (InputKey::ArrowUp, ConfigKey::ArrowUp, Key::ShortcutArrowUp),
    (
        InputKey::ArrowDown,
        ConfigKey::ArrowDown,
        Key::ShortcutArrowDown,
    ),
    (InputKey::PageUp, ConfigKey::PageUp, Key::ShortcutPageUp),
    (
        InputKey::PageDown,
        ConfigKey::PageDown,
        Key::ShortcutPageDown,
    ),
    (InputKey::Home, ConfigKey::Home, Key::ShortcutHome),
    (InputKey::End, ConfigKey::End, Key::ShortcutEnd),
    (InputKey::Plus, ConfigKey::Plus, Key::ShortcutPlus),
    (InputKey::Equals, ConfigKey::Equals, Key::ShortcutEquals),
    (InputKey::Minus, ConfigKey::Minus, Key::ShortcutMinus),
    (
        InputKey::Backslash,
        ConfigKey::Backslash,
        Key::ShortcutBackslash,
    ),
    (InputKey::Space, ConfigKey::Space, Key::ShortcutSpace),
    (InputKey::Num0, ConfigKey::Num0, Key::ShortcutNum0),
    (InputKey::Num1, ConfigKey::Num1, Key::ShortcutNum1),
    (InputKey::Num2, ConfigKey::Num2, Key::ShortcutNum2),
    (InputKey::Num3, ConfigKey::Num3, Key::ShortcutNum3),
    (InputKey::Num4, ConfigKey::Num4, Key::ShortcutNum4),
    (InputKey::Num5, ConfigKey::Num5, Key::ShortcutNum5),
    (InputKey::Num6, ConfigKey::Num6, Key::ShortcutNum6),
    (InputKey::Num7, ConfigKey::Num7, Key::ShortcutNum7),
    (InputKey::Num8, ConfigKey::Num8, Key::ShortcutNum8),
    (InputKey::Num9, ConfigKey::Num9, Key::ShortcutNum9),
    (InputKey::A, ConfigKey::A, Key::ShortcutA),
    (InputKey::B, ConfigKey::B, Key::ShortcutB),
    (InputKey::C, ConfigKey::C, Key::ShortcutC),
    (InputKey::D, ConfigKey::D, Key::ShortcutD),
    (InputKey::E, ConfigKey::E, Key::ShortcutE),
    (InputKey::F, ConfigKey::F, Key::ShortcutF),
    (InputKey::G, ConfigKey::G, Key::ShortcutG),
    (InputKey::H, ConfigKey::H, Key::ShortcutH),
    (InputKey::I, ConfigKey::I, Key::ShortcutI),
    (InputKey::J, ConfigKey::J, Key::ShortcutJ),
    (InputKey::K, ConfigKey::K, Key::ShortcutK),
    (InputKey::L, ConfigKey::L, Key::ShortcutL),
    (InputKey::M, ConfigKey::M, Key::ShortcutM),
    (InputKey::N, ConfigKey::N, Key::ShortcutN),
    (InputKey::O, ConfigKey::O, Key::ShortcutO),
    (InputKey::P, ConfigKey::P, Key::ShortcutP),
    (InputKey::Q, ConfigKey::Q, Key::ShortcutQ),
    (InputKey::R, ConfigKey::R, Key::ShortcutR),
    (InputKey::S, ConfigKey::S, Key::ShortcutS),
    (InputKey::T, ConfigKey::T, Key::ShortcutT),
    (InputKey::U, ConfigKey::U, Key::ShortcutU),
    (InputKey::V, ConfigKey::V, Key::ShortcutV),
    (InputKey::W, ConfigKey::W, Key::ShortcutW),
    (InputKey::X, ConfigKey::X, Key::ShortcutX),
    (InputKey::Y, ConfigKey::Y, Key::ShortcutY),
    (InputKey::Z, ConfigKey::Z, Key::ShortcutZ),
    (InputKey::F1, ConfigKey::F1, Key::ShortcutF1),
    (InputKey::F2, ConfigKey::F2, Key::ShortcutF2),
    (InputKey::F3, ConfigKey::F3, Key::ShortcutF3),
    (InputKey::F4, ConfigKey::F4, Key::ShortcutF4),
    (InputKey::F5, ConfigKey::F5, Key::ShortcutF5),
    (InputKey::F6, ConfigKey::F6, Key::ShortcutF6),
    (InputKey::F7, ConfigKey::F7, Key::ShortcutF7),
    (InputKey::F8, ConfigKey::F8, Key::ShortcutF8),
    (InputKey::F9, ConfigKey::F9, Key::ShortcutF9),
    (InputKey::F10, ConfigKey::F10, Key::ShortcutF10),
    (InputKey::F11, ConfigKey::F11, Key::ShortcutF11),
    (InputKey::F12, ConfigKey::F12, Key::ShortcutF12),
];

const ACTIONS: &[(Binding, Key)] = &[
    (Binding::Previous, Key::Previous),
    (Binding::Next, Key::Next),
    (Binding::First, Key::First),
    (Binding::Last, Key::Last),
    (Binding::ZoomIn, Key::ZoomIn),
    (Binding::ZoomOut, Key::ZoomOut),
    (Binding::Fit, Key::Fit),
    (Binding::ActualSize, Key::Actual),
    (Binding::CycleBackground, Key::Background),
    (Binding::AlwaysOnTop, Key::OnTop),
    (Binding::Fullscreen, Key::Fullscreen),
    (Binding::Compare, Key::Compare),
    (Binding::SaveAs, Key::SaveAs),
    (Binding::Copy, Key::Copy),
    (Binding::Undo, Key::Undo),
    (Binding::Redo, Key::Redo),
];

pub(super) fn chord(key: InputKey, modifiers: egui::Modifiers) -> Option<KeyChord> {
    let (_, key, _) = KEY_MAP.iter().find(|(input, _, _)| *input == key)?;
    Some(KeyChord {
        key: *key,
        ctrl: modifiers.ctrl || modifiers.command,
        shift: modifiers.shift,
        alt: modifiers.alt,
    })
}

pub(super) fn reserved_close(modifiers: egui::Modifiers) -> bool {
    (modifiers.ctrl || modifiers.command) && !modifiers.alt && !modifiers.shift
}

pub(super) fn compare_down(input: &InputBindings, state: &egui::InputState) -> bool {
    state.keys_down.iter().any(|key| {
        if *key == InputKey::W && reserved_close(state.modifiers) {
            return false;
        }
        chord(*key, state.modifiers).and_then(|key| input.action_for(key)) == Some(Binding::Compare)
    })
}

fn supported_shortcut(action: Binding, key: KeyChord) -> bool {
    !(key.ctrl
        && !key.alt
        && !key.shift
        && (matches!(key.key, ConfigKey::W | ConfigKey::X | ConfigKey::V)
            || (action == Binding::Compare && key.key == ConfigKey::C)))
}

pub(super) fn shortcut(input: &InputBindings, language: Language, key: Key) -> Option<String> {
    let key = match key {
        Key::Export => Key::SaveAs,
        Key::ExitFullscreen => Key::Fullscreen,
        _ => key,
    };
    let (binding, _) = ACTIONS.iter().find(|(_, label)| *label == key)?;
    input
        .shortcuts()
        .iter()
        .find(|(action, chord)| action == binding && supported_shortcut(*action, *chord))
        .map(|(_, chord)| display_key(language, *chord))
}

fn display_key(language: Language, chord: KeyChord) -> String {
    let mut keys = Vec::new();
    for (active, key) in [
        (chord.ctrl, Key::Ctrl),
        (chord.alt, Key::Alt),
        (chord.shift, Key::Shift),
    ] {
        if active {
            keys.push(text(language, key));
        }
    }
    if let Some((_, _, key)) = KEY_MAP.iter().find(|(_, k, _)| *k == chord.key) {
        keys.push(text(language, *key));
    }
    keys.join("+")
}

#[derive(Default)]
pub(super) struct Settings {
    pub open: bool,
    focus_updates: bool,
    recording: Option<Binding>,
    error: Option<Key>,
}

impl Settings {
    fn record(&mut self, input: &mut InputBindings, event: &egui::Event) -> bool {
        let Some(action) = self.recording else {
            return false;
        };
        let key = match event {
            egui::Event::Key {
                key: InputKey::Escape,
                pressed: true,
                ..
            } => {
                self.recording = None;
                self.error = None;
                return false;
            }
            egui::Event::Key {
                key,
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } => chord(*key, *modifiers),
            egui::Event::Copy => chord(InputKey::C, egui::Modifiers::COMMAND),
            egui::Event::Cut | egui::Event::Paste(_) | egui::Event::PasteImage(_) => None,
            _ => return false,
        };
        let Some(key) = key.filter(|key| supported_shortcut(action, *key)) else {
            self.error = Some(Key::UnsupportedChord);
            return false;
        };
        if let Err(conflict) = input.rebind(action, key) {
            self.error = ACTIONS
                .iter()
                .find(|(action, _)| *action == conflict.assigned_to)
                .map(|(_, label)| *label);
            return false;
        }
        self.recording = None;
        self.error = None;
        true
    }
}

impl Viewrs {
    pub(crate) fn attach_persistence(&mut self, p: Persistence) {
        self.persistence = Some(p);
    }

    pub(super) fn config_ready(&self) -> bool {
        self.persistence.as_ref().is_none_or(Persistence::ready)
    }

    pub(super) fn save_config(&mut self) {
        if let Some(p) = &mut self.persistence {
            p.save(&self.config);
        }
    }

    pub(super) fn language(&self) -> Language {
        if self.has_chinese {
            self.config.language
        } else {
            Language::EnUs
        }
    }

    pub(super) fn apply_theme(&self, ctx: &egui::Context) {
        let theme = match self.config.theme {
            ThemeMode::Dark => egui::Theme::Dark,
            ThemeMode::Light => egui::Theme::Light,
            ThemeMode::System => ctx.system_theme().unwrap_or(egui::Theme::Dark),
        };
        ctx.set_theme(theme);
    }

    fn can_change_icc(&self) -> bool {
        !self.busy()
            && !self.viewer.loading()
            && self.pending.is_none()
            && self.snapshot_action.is_none()
            && self.export.is_none()
            && !self.annotation.editing()
            && !self.color.open
            && !self.pixel.modal()
    }

    pub(super) fn sync_icc(&mut self, ctx: &egui::Context) {
        let options = viewrs_codec::DecodeOptions {
            icc_enabled: self.config.icc_enabled,
        };
        if self.viewer.options == options || !self.can_change_icc() {
            return;
        }
        self.viewer.options = options;
        self.viewer.decode_pool.set_decode_options(options);
        self.filmstrip.set_decode_options(options);
        self.viewer.cancel_pending();
        if self.compare.is_some() {
            self.exit_compare(ctx);
        } else if let Some(id) = self.viewer.tabs.active() {
            if self.session().is_some_and(super::EditSession::has_edits) {
                self.viewer.preload();
            } else {
                if let Some(image) = self.viewer.current_image.take() {
                    self.park(id, image);
                }
                self.load_active(ctx);
            }
        }
        ctx.request_repaint();
    }

    fn theme_choices(&mut self, ui: &mut egui::Ui) -> bool {
        let language = self.language();
        let mut changed = false;
        for (theme, key) in [
            (ThemeMode::System, Key::System),
            (ThemeMode::Light, Key::Light),
            (ThemeMode::Dark, Key::Dark),
        ] {
            changed |= ui
                .selectable_value(&mut self.config.theme, theme, text(language, key))
                .changed();
        }
        changed
    }

    pub(super) fn preferences_menu(&mut self, ui: &mut egui::Ui) {
        let language = self.language();
        let label = |key| text(language, key);
        let ready = self.config_ready();
        let switch = if self.has_chinese {
            Key::SwitchLanguage
        } else {
            Key::DisabledSwitch
        };
        if ui
            .add_enabled(self.has_chinese && ready, egui::Button::new(label(switch)))
            .clicked()
        {
            self.switch_language();
            ui.ctx().request_repaint();
            ui.close();
        }
        let can_open = ready && self.snapshot_action.is_none() && !self.color.applying;
        if ui
            .add_enabled(can_open, egui::Button::new(label(Key::Settings)))
            .clicked()
        {
            self.settings.open = true;
            ui.close();
        }
        ui.add_enabled_ui(ready, |ui| {
            ui.menu_button(label(Key::Theme), |ui| {
                if self.theme_choices(ui) {
                    self.apply_theme(ui.ctx());
                    self.save_config();
                    ui.ctx().request_repaint();
                    ui.close();
                }
            });
        });
        if ui
            .add_enabled(can_open, egui::Button::new(label(Key::CheckUpdates)))
            .clicked()
        {
            self.settings.open = true;
            self.settings.focus_updates = true;
            if self.updates.status != Status::Checking {
                self.updates.check(ui.ctx());
            }
            ui.close();
        }
    }

    pub(super) fn settings_dialog(&mut self, ctx: &egui::Context) {
        let language = self.language();
        let label = |key| text(language, key);
        let mut changed = false;
        let recording = self.settings.recording.is_some();
        if recording && ctx.current_pass_index() == 0 {
            ctx.input_mut(|input| {
                if let Some(index) = input.events.iter().position(|event| {
                    use InputKey::{
                        AltLeft, AltRight, ControlLeft, ControlRight, ShiftLeft, ShiftRight,
                        SuperLeft, SuperRight,
                    };
                    if matches!(
                        event,
                        egui::Event::Key {
                            key: ShiftLeft
                                | ShiftRight
                                | ControlLeft
                                | ControlRight
                                | AltLeft
                                | AltRight
                                | SuperLeft
                                | SuperRight,
                            ..
                        }
                    ) {
                        return false;
                    }
                    matches!(
                        event,
                        egui::Event::Key {
                            pressed: true,
                            repeat: false,
                            ..
                        } | egui::Event::Copy
                            | egui::Event::Cut
                            | egui::Event::Paste(_)
                            | egui::Event::PasteImage(_)
                    )
                }) {
                    changed = self
                        .settings
                        .record(&mut self.config.input, &input.events.remove(index));
                }
            });
        }
        let modal = egui::Modal::new(egui::Id::unique("settings")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 40.).clamp(160., 440.));
            ui.heading(label(Key::Settings));
            egui::ScrollArea::vertical()
                .max_height((ctx.content_rect().height() - 100.).max(64.))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(label(Key::Language));
                        ui.add_enabled_ui(self.has_chinese, |ui| {
                            changed |= ui
                                .selectable_value(
                                    &mut self.config.language,
                                    Language::ZhCn,
                                    label(Key::Chinese),
                                )
                                .changed();
                            changed |= ui
                                .selectable_value(
                                    &mut self.config.language,
                                    Language::EnUs,
                                    label(Key::English),
                                )
                                .changed();
                        });
                    });
                    if !self.has_chinese {
                        ui.label(label(Key::FontUnavailable));
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label(label(Key::Theme));
                        changed |= self.theme_choices(ui);
                    });
                    if ui
                        .add_enabled(
                            self.can_change_icc(),
                            egui::Checkbox::new(
                                &mut self.config.icc_enabled,
                                label(Key::IccEnabled),
                            ),
                        )
                        .changed()
                    {
                        self.sync_icc(ctx);
                        changed = true;
                    }
                    if self.session().is_some_and(super::EditSession::has_edits)
                        || self
                            .workspace
                            .parked
                            .values()
                            .any(|tab| tab.edited.is_some())
                    {
                        ui.label(label(Key::IccRetained));
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label(label(Key::InstanceMode));
                        for (mode, key) in [
                            (InstanceMode::Single, Key::Single),
                            (InstanceMode::Multiple, Key::Multiple),
                        ] {
                            changed |= ui
                                .selectable_value(&mut self.config.instance_mode, mode, label(key))
                                .changed();
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label(label(Key::ExternalOpen));
                        for (mode, key) in [
                            (ExternalOpenMode::NewTab, Key::NewTab),
                            (ExternalOpenMode::ReplaceCurrent, Key::ReplaceCurrent),
                        ] {
                            changed |= ui
                                .selectable_value(
                                    &mut self.config.external_open_mode,
                                    mode,
                                    label(key),
                                )
                                .changed();
                        }
                    });
                    if ui
                        .add_enabled(
                            self.launcher.worker.is_none(),
                            egui::Button::new(label(Key::DefaultApps)),
                        )
                        .clicked()
                    {
                        self.launcher.start(
                            ctx,
                            Key::DefaultAppsFailed,
                            System::open_default_apps_settings,
                        );
                    }
                    changed |= ui
                        .checkbox(
                            &mut self.config.check_updates_on_startup,
                            label(Key::AutoUpdateCheck),
                        )
                        .changed();
                    let updates = ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(
                                self.updates.status != Status::Checking,
                                egui::Button::new(label(Key::CheckUpdates)),
                            )
                            .clicked()
                        {
                            self.updates.check(ctx);
                        }
                        match &self.updates.status {
                            Status::Idle => {}
                            Status::Checking => {
                                ui.label(label(Key::CheckingUpdates));
                            }
                            Status::Current => {
                                ui.label(label(Key::UpToDate));
                            }
                            Status::NoStableRelease => {
                                ui.label(label(Key::NoStableRelease));
                            }
                            Status::Failed => {
                                ui.label(label(Key::UpdateFailed));
                            }
                            Status::Available { version, url } => {
                                ui.label(format!(
                                    "{} v{}.{}.{}",
                                    label(Key::UpdateAvailable),
                                    version.major,
                                    version.minor,
                                    version.patch
                                ));
                                if ui
                                    .add_enabled(
                                        self.launcher.worker.is_none(),
                                        egui::Button::new(label(Key::OpenRelease)),
                                    )
                                    .clicked()
                                {
                                    let url = url.clone();
                                    self.launcher.start(ctx, Key::OpenReleaseFailed, move || {
                                        System::open_external_url(&url)
                                    });
                                }
                            }
                        }
                    });
                    if std::mem::take(&mut self.settings.focus_updates) {
                        updates.response.scroll_to_me_animation(
                            Some(egui::Align::Center),
                            egui::style::ScrollAnimation::none(),
                        );
                    }
                    if let Some(error) = self.launcher.failure {
                        ui.label(label(error));
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label(label(Key::Wheel));
                        for (behavior, key) in [
                            (WheelBehavior::Zoom, Key::WheelZoom),
                            (WheelBehavior::Navigate, Key::WheelNavigate),
                        ] {
                            changed |= ui
                                .selectable_value(
                                    &mut self.config.input.wheel,
                                    behavior,
                                    label(key),
                                )
                                .changed();
                        }
                    });
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(label(Key::Shortcuts));
                        if ui.button(label(Key::ResetInput)).clicked() {
                            self.config.input.reset_to_defaults();
                            self.settings.recording = None;
                            self.settings.error = None;
                            changed = true;
                        }
                    });
                    if self
                        .config
                        .input
                        .action_for(KeyChord {
                            key: ConfigKey::W,
                            ctrl: true,
                            shift: false,
                            alt: false,
                        })
                        .is_some()
                    {
                        ui.colored_label(
                            ui.visuals().error_fg_color,
                            label(Key::TabShortcutConflict),
                        );
                    }
                    for &(action, key) in ACTIONS {
                        let active = self.settings.recording == Some(action);
                        ui.horizontal_wrapped(|ui| {
                            let name = ui.label(label(key));
                            let chords = self
                                .config
                                .input
                                .shortcuts()
                                .iter()
                                .filter(|(a, _)| *a == action)
                                .map(|(_, chord)| display_key(language, *chord))
                                .collect::<Vec<_>>();
                            let caption = if active {
                                label(Key::Recording)
                            } else {
                                chords.first().map_or(label(Key::Unbound), String::as_str)
                            };
                            let button = ui.button(caption).labelled_by(name.id);
                            let aliases = chords.join(" / ");
                            delayed_tooltip(
                                &button,
                                &GlassTheme::from_ui(ui),
                                label(key),
                                Some(&aliases),
                            );
                            if button.clicked() {
                                self.settings.recording = (!active).then_some(action);
                                self.settings.error = None;
                            }
                        });
                        if active && let Some(error) = self.settings.error {
                            let message = if error == Key::UnsupportedChord {
                                label(error).to_owned()
                            } else {
                                format!("{} {}", label(Key::Conflict), label(error))
                            };
                            ui.colored_label(ui.visuals().error_fg_color, message);
                        }
                    }
                });
            ui.button(label(Key::Close)).clicked()
        });
        if changed {
            self.apply_theme(ctx);
            self.save_config();
            ctx.request_repaint();
        }
        if modal.inner || modal.should_close() {
            self.settings = Settings::default();
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_uses_the_live_binding_but_never_advertises_reserved_tab_close() {
        let mut input = InputBindings::default();
        let custom = chord(InputKey::F4, egui::Modifiers::SHIFT).unwrap();
        input.rebind(Binding::SaveAs, custom).unwrap();
        assert_eq!(
            shortcut(&input, Language::EnUs, Key::Export).as_deref(),
            Some("Shift+F4")
        );
        let reserved = chord(InputKey::W, egui::Modifiers::CTRL).unwrap();
        input.rebind(Binding::SaveAs, reserved).unwrap();
        assert!(shortcut(&input, Language::EnUs, Key::Export).is_none());
        assert_eq!(input.action_for(reserved), Some(Binding::SaveAs));
    }

    #[test]
    fn overflow_theme_submenu_applies_light_dark_and_system_without_switching_language() {
        use crate::app::tests::{Album, click_tool, loaded_app};
        let ctx = egui::Context::default();
        let album = Album::new();
        let mut app = loaded_app(&ctx, &album);
        app.switch_language();
        let language = app.language();
        for (key, theme) in [
            (Key::Light, ThemeMode::Light),
            (Key::Dark, ThemeMode::Dark),
            (Key::System, ThemeMode::System),
        ] {
            click_tool(&ctx, &mut app, Key::More);
            click_tool(&ctx, &mut app, Key::Theme);
            click_tool(&ctx, &mut app, key);
            assert_eq!(app.config.theme, theme);
            assert_eq!(app.language(), language);
            assert!(!egui::Popup::is_any_open(&ctx));
        }
    }

    #[test]
    fn overflow_update_check_reuses_a_running_check_and_reveals_its_status() {
        use crate::app::tests::{Album, canvas_input, click_tool, loaded_app};
        let ctx = egui::Context::default();
        let album = Album::new();
        let mut app = loaded_app(&ctx, &album);
        app.switch_language();
        app.updates.status = Status::Checking;
        click_tool(&ctx, &mut app, Key::More);
        click_tool(&ctx, &mut app, Key::CheckUpdates);
        assert!(app.settings.open);
        canvas_input(&ctx, &mut app, vec![]);
        let output = canvas_input(&ctx, &mut app, vec![]);
        let expected = text(app.language(), Key::CheckingUpdates);
        assert!(output.shapes.iter().any(|shape|matches!(&shape.shape,egui::Shape::Text(t) if t.galley.text()==expected&&shape.clip_rect.contains(t.visual_bounding_rect().center()))));
    }

    #[test]
    fn recording_rejects_conflicts_and_clipboard_only_events_and_reset_restores_aliases() {
        let mut settings = Settings {
            open: true,
            recording: Some(Binding::Previous),
            ..Default::default()
        };
        let mut input = InputBindings::default();
        for (key, modifiers) in [
            (InputKey::W, egui::Modifiers::CTRL),
            (InputKey::Tab, egui::Modifiers::CTRL),
            (
                InputKey::Tab,
                egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
            ),
        ] {
            assert!(!settings.record(
                &mut input,
                &egui::Event::Key {
                    key,
                    modifiers,
                    physical_key: None,
                    pressed: true,
                    repeat: false
                }
            ));
            assert_eq!(settings.error, Some(Key::UnsupportedChord));
        }
        assert!(!settings.record(&mut input, &egui::Event::Copy));
        assert_eq!(settings.error, Some(Key::Copy));
        assert_eq!(input, InputBindings::default());
        settings.recording = Some(Binding::Compare);
        for event in [
            egui::Event::Copy,
            egui::Event::Cut,
            egui::Event::Paste(String::new()),
        ] {
            assert!(!settings.record(&mut input, &event));
            assert_eq!(settings.error, Some(Key::UnsupportedChord));
        }
        let event = egui::Event::Key {
            key: InputKey::F4,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::SHIFT,
        };
        assert!(settings.record(&mut input, &event));
        assert_eq!(
            input.action_for(chord(InputKey::F4, egui::Modifiers::SHIFT).unwrap()),
            Some(Binding::Compare)
        );
        assert_eq!(
            input.action_for(chord(InputKey::Backslash, egui::Modifiers::NONE).unwrap()),
            None
        );
        input.reset_to_defaults();
        assert_eq!(input, InputBindings::default());
    }
}
