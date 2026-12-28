use serde::{Deserialize, Deserializer, Serialize, de::Error};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum BindableAction {
    Previous,
    Next,
    First,
    Last,
    ZoomIn,
    ZoomOut,
    Fit,
    ActualSize,
    CycleBackground,
    AlwaysOnTop,
    Fullscreen,
    Compare,
    SaveAs,
    Copy,
    Undo,
    Redo,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum WheelBehavior {
    #[default]
    Zoom,
    Navigate,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Key {
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    ArrowDown,
    PageUp,
    PageDown,
    Home,
    End,
    Plus,
    Equals,
    Minus,
    Backslash,
    Space,
    Num0,
    Num1,
    Num2,
    Num3,
    Num4,
    Num5,
    Num6,
    Num7,
    Num8,
    Num9,
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
    P,
    Q,
    R,
    S,
    T,
    U,
    V,
    W,
    X,
    Y,
    Z,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct KeyChord {
    pub key: Key,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BindingConflict {
    pub chord: KeyChord,
    pub assigned_to: BindableAction,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct InputBindings {
    pub wheel: WheelBehavior,
    #[serde(deserialize_with = "deserialize_shortcuts")]
    shortcuts: Vec<(BindableAction, KeyChord)>,
}

fn deserialize_shortcuts<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<(BindableAction, KeyChord)>, D::Error> {
    let shortcuts = Vec::<(BindableAction, KeyChord)>::deserialize(deserializer)?;
    let mut seen = HashSet::new();
    for (_, chord) in &shortcuts {
        if !seen.insert(*chord) {
            return Err(D::Error::custom(format!("duplicate shortcut: {chord:?}")));
        }
    }
    Ok(shortcuts)
}

impl InputBindings {
    pub fn shortcuts(&self) -> &[(BindableAction, KeyChord)] {
        &self.shortcuts
    }

    pub fn action_for(&self, chord: KeyChord) -> Option<BindableAction> {
        self.shortcuts
            .iter()
            .find(|(_, key)| *key == chord)
            .map(|(action, _)| *action)
    }

    /// Replaces all aliases for this action only after checking the new chord.
    pub fn rebind(
        &mut self,
        action: BindableAction,
        chord: KeyChord,
    ) -> Result<(), BindingConflict> {
        if let Some(assigned_to) = self.action_for(chord)
            && assigned_to != action
        {
            return Err(BindingConflict { chord, assigned_to });
        }
        self.shortcuts.retain(|(bound, _)| *bound != action);
        self.shortcuts.push((action, chord));
        Ok(())
    }

    pub fn reset_to_defaults(&mut self) {
        *self = Self::default();
    }
}

impl Default for InputBindings {
    fn default() -> Self {
        use BindableAction::*;
        use Key::*;
        let mut shortcuts = Vec::new();
        let mut bind = |action, key, ctrl, shift| {
            shortcuts.push((
                action,
                KeyChord {
                    key,
                    ctrl,
                    shift,
                    alt: false,
                },
            ));
        };
        for shift in [false, true] {
            for (action, key) in [
                (Previous, ArrowLeft),
                (Previous, PageUp),
                (Next, ArrowRight),
                (Next, PageDown),
                (First, Home),
                (Last, End),
                (CycleBackground, B),
                (AlwaysOnTop, T),
                (Fullscreen, F11),
            ] {
                bind(action, key, false, shift);
            }
            for ctrl in [false, true] {
                for (action, key) in [
                    (ZoomIn, Plus),
                    (ZoomIn, Equals),
                    (ZoomOut, Minus),
                    (Fit, Num0),
                    (ActualSize, Num1),
                ] {
                    bind(action, key, ctrl, shift);
                }
            }
        }
        bind(Compare, Backslash, false, false);
        bind(SaveAs, S, true, false);
        bind(Copy, C, true, false);
        bind(Undo, Z, true, false);
        bind(Redo, Y, true, false);
        bind(Redo, Z, true, true);
        Self {
            wheel: WheelBehavior::Zoom,
            shortcuts,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_include_viewer_and_edit_aliases() {
        let input = InputBindings::default();
        let mut chord = KeyChord {
            key: Key::PageUp,
            ctrl: false,
            shift: false,
            alt: false,
        };
        assert_eq!(input.action_for(chord), Some(BindableAction::Previous));
        chord.ctrl = true;
        assert_eq!(input.action_for(chord), None);
        chord.key = Key::Z;
        assert_eq!(input.action_for(chord), Some(BindableAction::Undo));
        chord.shift = true;
        assert_eq!(input.action_for(chord), Some(BindableAction::Redo));
        chord.key = Key::Plus;
        assert_eq!(input.action_for(chord), Some(BindableAction::ZoomIn));
    }

    #[test]
    fn conflicts_preserve_bindings_and_reset_restores_wheel_and_aliases() {
        let mut input = InputBindings::default();
        let chord = KeyChord {
            key: Key::A,
            ctrl: false,
            shift: false,
            alt: true,
        };
        input.rebind(BindableAction::Next, chord).unwrap();
        input.wheel = WheelBehavior::Navigate;
        let before = input.clone();
        assert_eq!(
            input.rebind(BindableAction::Previous, chord),
            Err(BindingConflict {
                chord,
                assigned_to: BindableAction::Next
            })
        );
        assert_eq!(input, before);
        assert_eq!(input.action_for(chord), Some(BindableAction::Next));
        input.reset_to_defaults();
        assert_eq!(input, InputBindings::default());
    }
}
