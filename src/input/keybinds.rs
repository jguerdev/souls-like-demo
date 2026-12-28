use std::collections::BTreeMap;

use bevy::prelude::*;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use tracing::info;

/// A single keyboard key or mouse button binding for a player action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InputBinding {
    Key(KeyCode),
    Mouse(MouseButton),
}

impl InputBinding {
    /// Returns `true` if this binding is reserved by the engine/UI (`Escape` opens Settings and
    /// cancels active rebinds) and therefore cannot be assigned to a gameplay action.
    pub fn is_reserved(self) -> bool {
        matches!(self, Self::Key(KeyCode::Escape))
    }

    /// Returns `true` while the underlying key or mouse button is held down.
    pub fn is_pressed(self, keys: &ButtonInput<KeyCode>, mouse: &ButtonInput<MouseButton>) -> bool {
        match self {
            Self::Key(code) => keys.pressed(code),
            Self::Mouse(btn) => mouse.pressed(btn),
        }
    }

    /// Returns `true` on the frame the underlying key or mouse button was newly pressed.
    pub fn just_pressed(
        self,
        keys: &ButtonInput<KeyCode>,
        mouse: &ButtonInput<MouseButton>,
    ) -> bool {
        match self {
            Self::Key(code) => keys.just_pressed(code),
            Self::Mouse(btn) => mouse.just_pressed(btn),
        }
    }

    /// Returns a compact, human-readable keycap label for UI badges and HUD prompts.
    pub fn label(self) -> String {
        match self {
            Self::Mouse(btn) => match btn {
                MouseButton::Left => "LMB".to_string(),
                MouseButton::Right => "RMB".to_string(),
                MouseButton::Middle => "MMB".to_string(),
                MouseButton::Back => "Mouse4".to_string(),
                MouseButton::Forward => "Mouse5".to_string(),
                MouseButton::Other(n) => format!("Mouse{n}"),
            },
            Self::Key(code) => key_code_label(code),
        }
    }
}

/// Every player keyboard/mouse action configurable in the Settings -> Keybinds section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum BindableAction {
    MoveForward,
    MoveBackward,
    MoveLeft,
    MoveRight,
    DodgeRoll,
    Sprint,
    LightAttack,
    HeavyAttack,
    Parry,
    Heal,
    LockOn,
    Rematch,
    DebugOverlay,
    DebugFeed,
}

impl BindableAction {
    /// Total number of configurable keybinds.
    pub const COUNT: usize = 14;

    /// Canonical display order for the Settings menu Keybinds grid.
    pub const ALL: [Self; Self::COUNT] = [
        Self::MoveForward,
        Self::MoveBackward,
        Self::MoveLeft,
        Self::MoveRight,
        Self::DodgeRoll,
        Self::Sprint,
        Self::LightAttack,
        Self::HeavyAttack,
        Self::Parry,
        Self::Heal,
        Self::LockOn,
        Self::Rematch,
        Self::DebugOverlay,
        Self::DebugFeed,
    ];

    /// Dense array index `0..Self::COUNT`.
    pub const fn index(self) -> usize {
        match self {
            Self::MoveForward => 0,
            Self::MoveBackward => 1,
            Self::MoveLeft => 2,
            Self::MoveRight => 3,
            Self::DodgeRoll => 4,
            Self::Sprint => 5,
            Self::LightAttack => 6,
            Self::HeavyAttack => 7,
            Self::Parry => 8,
            Self::Heal => 9,
            Self::LockOn => 10,
            Self::Rematch => 11,
            Self::DebugOverlay => 12,
            Self::DebugFeed => 13,
        }
    }

    /// Human-readable label shown in the Settings menu Keybinds section.
    pub const fn label(self) -> &'static str {
        match self {
            Self::MoveForward => "Move Forward",
            Self::MoveBackward => "Move Backward",
            Self::MoveLeft => "Move Left",
            Self::MoveRight => "Move Right",
            Self::DodgeRoll => "Dodge Roll",
            Self::Sprint => "Sprint (Hold)",
            Self::LightAttack => "Light Attack / Riposte",
            Self::HeavyAttack => "Heavy Attack",
            Self::Parry => "Parry",
            Self::Heal => "Prayer",
            Self::LockOn => "Lock-On Target",
            Self::Rematch => "Instant Rematch",
            Self::DebugOverlay => "Debug Overlay",
            Self::DebugFeed => "Combat Log Feed",
        }
    }

    /// Default primary keyboard or mouse binding for this action.
    pub const fn default_binding(self) -> InputBinding {
        match self {
            Self::MoveForward => InputBinding::Key(KeyCode::KeyW),
            Self::MoveBackward => InputBinding::Key(KeyCode::KeyS),
            Self::MoveLeft => InputBinding::Key(KeyCode::KeyA),
            Self::MoveRight => InputBinding::Key(KeyCode::KeyD),
            Self::DodgeRoll => InputBinding::Key(KeyCode::Space),
            Self::Sprint => InputBinding::Key(KeyCode::ShiftLeft),
            Self::LightAttack => InputBinding::Mouse(MouseButton::Left),
            Self::HeavyAttack => InputBinding::Mouse(MouseButton::Right),
            Self::Parry => InputBinding::Key(KeyCode::KeyF),
            Self::Heal => InputBinding::Key(KeyCode::KeyR),
            Self::LockOn => InputBinding::Key(KeyCode::KeyQ),
            Self::Rematch => InputBinding::Key(KeyCode::Enter),
            Self::DebugOverlay => InputBinding::Key(KeyCode::F3),
            Self::DebugFeed => InputBinding::Key(KeyCode::F4),
        }
    }

    /// Optional convenience secondary binding active only while this action remains at its
    /// default binding and no other action has been explicitly bound to that key/button.
    pub const fn default_secondary(self) -> Option<InputBinding> {
        match self {
            Self::Sprint => Some(InputBinding::Key(KeyCode::ShiftRight)),
            Self::Parry => Some(InputBinding::Key(KeyCode::Tab)),
            Self::Heal => Some(InputBinding::Key(KeyCode::KeyE)),
            Self::LockOn => Some(InputBinding::Mouse(MouseButton::Middle)),
            Self::Rematch => Some(InputBinding::Key(KeyCode::Space)),
            _ => None,
        }
    }
}

/// Error returned when a requested keybind change is rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeybindError {
    /// The binding is reserved by the engine/UI (e.g., `Escape`).
    ReservedBinding,
}

/// Active player keyboard & mouse bindings, shared between input polling, the `Esc` Settings menu,
/// and live HUD control prompts.
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct KeyBindings {
    bindings: [InputBinding; BindableAction::COUNT],
    active_secondaries: [Option<InputBinding>; BindableAction::COUNT],
}

impl Default for KeyBindings {
    fn default() -> Self {
        let mut bindings = [InputBinding::Key(KeyCode::Space); BindableAction::COUNT];
        for action in BindableAction::ALL {
            bindings[action.index()] = action.default_binding();
        }
        let mut keybinds = Self {
            bindings,
            active_secondaries: [None; BindableAction::COUNT],
        };
        keybinds.recompute_secondary_bindings();
        keybinds
    }
}

impl KeyBindings {
    /// Returns the active primary [`InputBinding`] for `action`.
    pub fn get(&self, action: BindableAction) -> InputBinding {
        self.bindings[action.index()]
    }

    /// Returns the human-readable keycap label for `action`'s active binding.
    pub fn label(&self, action: BindableAction) -> String {
        self.get(action).label()
    }

    /// Rebinds `action` to `new_binding`.
    ///
    /// - Reserved bindings (such as `Escape`) are rejected with [`KeybindError::ReservedBinding`].
    /// - If another action already uses `new_binding`, the two actions swap bindings cleanly so no
    ///   action is left unbound, returning `Ok(Some(swapped_action))`.
    pub fn set(
        &mut self,
        action: BindableAction,
        new_binding: InputBinding,
    ) -> Result<Option<BindableAction>, KeybindError> {
        if new_binding.is_reserved() {
            return Err(KeybindError::ReservedBinding);
        }

        let prev_binding = self.get(action);
        if prev_binding == new_binding {
            return Ok(None);
        }

        let conflict = BindableAction::ALL
            .into_iter()
            .find(|&other| other != action && self.get(other) == new_binding);

        self.bindings[action.index()] = new_binding;
        if let Some(other) = conflict {
            self.bindings[other.index()] = prev_binding;
            info!(
                target: "ashbound::input",
                action = action.label(),
                binding = %new_binding.label(),
                swapped_with = other.label(),
                swapped_binding = %prev_binding.label(),
                "Rebound keybind with conflict swap"
            );
        } else {
            info!(
                target: "ashbound::input",
                action = action.label(),
                binding = %new_binding.label(),
                "Rebound keybind"
            );
        }

        self.recompute_secondary_bindings();
        Ok(conflict)
    }

    /// Restores every bindable action to its compiled default key/mouse binding.
    pub fn reset_to_defaults(&mut self) {
        *self = Self::default();
        info!(
            target: "ashbound::input",
            "Reset all keybinds to defaults"
        );
    }

    /// Returns `true` if every bindable action matches its default binding.
    pub fn is_default(&self) -> bool {
        BindableAction::ALL
            .iter()
            .all(|&action| self.is_action_default(action))
    }

    /// Returns `true` if `action` currently uses its default binding.
    pub fn is_action_default(&self, action: BindableAction) -> bool {
        self.get(action) == action.default_binding()
    }

    /// Recomputes each action's cached effective secondary binding from the primary bindings.
    fn recompute_secondary_bindings(&mut self) {
        for action in BindableAction::ALL {
            self.active_secondaries[action.index()] = self.compute_active_secondary(action);
        }
    }

    fn compute_active_secondary(&self, action: BindableAction) -> Option<InputBinding> {
        if !self.is_action_default(action) {
            return None;
        }
        let sec = action.default_secondary()?;
        let taken_by_other = BindableAction::ALL.iter().any(|&other| {
            other != action
                && !(action == BindableAction::Rematch && other == BindableAction::DodgeRoll)
                && self.get(other) == sec
        });
        if taken_by_other { None } else { Some(sec) }
    }

    /// Returns the cached active convenience secondary binding for `action`, if applicable.
    fn active_secondary(&self, action: BindableAction) -> Option<InputBinding> {
        self.active_secondaries[action.index()]
    }

    /// Returns `true` while `action`'s primary (or uncontested default secondary) binding is held.
    pub fn pressed(
        &self,
        action: BindableAction,
        keys: &ButtonInput<KeyCode>,
        mouse: &ButtonInput<MouseButton>,
    ) -> bool {
        if self.get(action).is_pressed(keys, mouse) {
            return true;
        }
        self.active_secondary(action)
            .is_some_and(|sec| sec.is_pressed(keys, mouse))
    }

    /// Returns `true` on the frame `action`'s primary (or uncontested default secondary) binding is
    /// newly pressed.
    pub fn just_pressed(
        &self,
        action: BindableAction,
        keys: &ButtonInput<KeyCode>,
        mouse: &ButtonInput<MouseButton>,
    ) -> bool {
        if self.get(action).just_pressed(keys, mouse) {
            return true;
        }
        self.active_secondary(action)
            .is_some_and(|sec| sec.just_pressed(keys, mouse))
    }

    /// Formats a compact movement keys summary (`"WASD"` for defaults, or `"I/J/K/L"` when rebound).
    pub fn movement_summary(&self) -> String {
        let w = self.get(BindableAction::MoveForward);
        let a = self.get(BindableAction::MoveLeft);
        let s = self.get(BindableAction::MoveBackward);
        let d = self.get(BindableAction::MoveRight);
        if w == InputBinding::Key(KeyCode::KeyW)
            && a == InputBinding::Key(KeyCode::KeyA)
            && s == InputBinding::Key(KeyCode::KeyS)
            && d == InputBinding::Key(KeyCode::KeyD)
        {
            "WASD".to_string()
        } else {
            format!("{}/{}/{}/{}", w.label(), a.label(), s.label(), d.label())
        }
    }

    /// Formats the rematch key prompt (`"[Enter] or [Space]"` when default, or `"[<Key>]"`).
    pub fn rematch_prompt(&self) -> String {
        let primary = self.label(BindableAction::Rematch);
        if let Some(sec) = self.active_secondary(BindableAction::Rematch) {
            format!("[{primary}] or [{}]", sec.label())
        } else {
            format!("[{primary}]")
        }
    }
}

/// Converts a Bevy [`KeyCode`] into a compact, readable keycap string.
fn key_code_label(code: KeyCode) -> String {
    match code {
        KeyCode::KeyA => "A",
        KeyCode::KeyB => "B",
        KeyCode::KeyC => "C",
        KeyCode::KeyD => "D",
        KeyCode::KeyE => "E",
        KeyCode::KeyF => "F",
        KeyCode::KeyG => "G",
        KeyCode::KeyH => "H",
        KeyCode::KeyI => "I",
        KeyCode::KeyJ => "J",
        KeyCode::KeyK => "K",
        KeyCode::KeyL => "L",
        KeyCode::KeyM => "M",
        KeyCode::KeyN => "N",
        KeyCode::KeyO => "O",
        KeyCode::KeyP => "P",
        KeyCode::KeyQ => "Q",
        KeyCode::KeyR => "R",
        KeyCode::KeyS => "S",
        KeyCode::KeyT => "T",
        KeyCode::KeyU => "U",
        KeyCode::KeyV => "V",
        KeyCode::KeyW => "W",
        KeyCode::KeyX => "X",
        KeyCode::KeyY => "Y",
        KeyCode::KeyZ => "Z",
        KeyCode::Digit0 => "0",
        KeyCode::Digit1 => "1",
        KeyCode::Digit2 => "2",
        KeyCode::Digit3 => "3",
        KeyCode::Digit4 => "4",
        KeyCode::Digit5 => "5",
        KeyCode::Digit6 => "6",
        KeyCode::Digit7 => "7",
        KeyCode::Digit8 => "8",
        KeyCode::Digit9 => "9",
        KeyCode::Numpad0 => "Num0",
        KeyCode::Numpad1 => "Num1",
        KeyCode::Numpad2 => "Num2",
        KeyCode::Numpad3 => "Num3",
        KeyCode::Numpad4 => "Num4",
        KeyCode::Numpad5 => "Num5",
        KeyCode::Numpad6 => "Num6",
        KeyCode::Numpad7 => "Num7",
        KeyCode::Numpad8 => "Num8",
        KeyCode::Numpad9 => "Num9",
        KeyCode::F1 => "F1",
        KeyCode::F2 => "F2",
        KeyCode::F3 => "F3",
        KeyCode::F4 => "F4",
        KeyCode::F5 => "F5",
        KeyCode::F6 => "F6",
        KeyCode::F7 => "F7",
        KeyCode::F8 => "F8",
        KeyCode::F9 => "F9",
        KeyCode::F10 => "F10",
        KeyCode::F11 => "F11",
        KeyCode::F12 => "F12",
        KeyCode::Space => "Space",
        KeyCode::ShiftLeft => "LShift",
        KeyCode::ShiftRight => "RShift",
        KeyCode::ControlLeft => "LCtrl",
        KeyCode::ControlRight => "RCtrl",
        KeyCode::AltLeft => "LAlt",
        KeyCode::AltRight => "RAlt",
        KeyCode::Tab => "Tab",
        KeyCode::Enter => "Enter",
        KeyCode::NumpadEnter => "NumEnt",
        KeyCode::Backspace => "Bksp",
        KeyCode::Escape => "Esc",
        KeyCode::CapsLock => "Caps",
        KeyCode::ArrowUp => "Up",
        KeyCode::ArrowDown => "Down",
        KeyCode::ArrowLeft => "Left",
        KeyCode::ArrowRight => "Right",
        KeyCode::Minus => "-",
        KeyCode::Equal => "=",
        KeyCode::BracketLeft => "[",
        KeyCode::BracketRight => "]",
        KeyCode::Backslash => "\\",
        KeyCode::Semicolon => ";",
        KeyCode::Quote => "'",
        KeyCode::Comma => ",",
        KeyCode::Period => ".",
        KeyCode::Slash => "/",
        KeyCode::Backquote => "`",
        KeyCode::Delete => "Del",
        KeyCode::Insert => "Ins",
        KeyCode::Home => "Home",
        KeyCode::End => "End",
        KeyCode::PageUp => "PgUp",
        KeyCode::PageDown => "PgDn",
        other => return format!("{other:?}"),
    }
    .to_string()
}

/// Human-readable serde proxy for [`InputBinding`] (serializes as `Key("KeyW")` or `Mouse("Left")`).
#[derive(Serialize, Deserialize)]
enum InputBindingRepr {
    Key(String),
    Mouse(String),
}

impl Serialize for InputBinding {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let repr = match *self {
            Self::Key(code) => InputBindingRepr::Key(format!("{code:?}")),
            Self::Mouse(btn) => InputBindingRepr::Mouse(mouse_button_to_name(btn)),
        };
        repr.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for InputBinding {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let repr = InputBindingRepr::deserialize(deserializer)?;
        match repr {
            InputBindingRepr::Key(name) => key_code_from_name(&name)
                .map(Self::Key)
                .ok_or_else(|| serde::de::Error::custom(format!("unknown KeyCode '{name}'"))),
            InputBindingRepr::Mouse(name) => mouse_button_from_name(&name)
                .map(Self::Mouse)
                .ok_or_else(|| serde::de::Error::custom(format!("unknown MouseButton '{name}'"))),
        }
    }
}

impl Serialize for KeyBindings {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = BTreeMap::new();
        for action in BindableAction::ALL {
            map.insert(action, self.get(action));
        }
        map.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for KeyBindings {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let map = BTreeMap::<BindableAction, InputBinding>::deserialize(deserializer)?;
        let mut kb = Self::default();
        for (action, binding) in map {
            if !binding.is_reserved() {
                kb.bindings[action.index()] = binding;
            }
        }
        kb.recompute_secondary_bindings();
        Ok(kb)
    }
}

/// Converts a Bevy [`MouseButton`] into a stable human-readable config name.
fn mouse_button_to_name(btn: MouseButton) -> String {
    match btn {
        MouseButton::Left => "Left".to_string(),
        MouseButton::Right => "Right".to_string(),
        MouseButton::Middle => "Middle".to_string(),
        MouseButton::Back => "Back".to_string(),
        MouseButton::Forward => "Forward".to_string(),
        MouseButton::Other(n) => format!("Other({n})"),
    }
}

/// Parses a [`MouseButton`] from its persisted config name.
fn mouse_button_from_name(name: &str) -> Option<MouseButton> {
    match name {
        "Left" => Some(MouseButton::Left),
        "Right" => Some(MouseButton::Right),
        "Middle" => Some(MouseButton::Middle),
        "Back" => Some(MouseButton::Back),
        "Forward" => Some(MouseButton::Forward),
        other => other
            .strip_prefix("Other(")
            .and_then(|s| s.strip_suffix(')'))
            .and_then(|s| s.parse::<u16>().ok())
            .map(MouseButton::Other),
    }
}

/// Parses a Bevy [`KeyCode`] from its Rust debug variant name (e.g. `"KeyW"`, `"Space"`, `"F3"`).
fn key_code_from_name(name: &str) -> Option<KeyCode> {
    let code = match name {
        "KeyA" => KeyCode::KeyA,
        "KeyB" => KeyCode::KeyB,
        "KeyC" => KeyCode::KeyC,
        "KeyD" => KeyCode::KeyD,
        "KeyE" => KeyCode::KeyE,
        "KeyF" => KeyCode::KeyF,
        "KeyG" => KeyCode::KeyG,
        "KeyH" => KeyCode::KeyH,
        "KeyI" => KeyCode::KeyI,
        "KeyJ" => KeyCode::KeyJ,
        "KeyK" => KeyCode::KeyK,
        "KeyL" => KeyCode::KeyL,
        "KeyM" => KeyCode::KeyM,
        "KeyN" => KeyCode::KeyN,
        "KeyO" => KeyCode::KeyO,
        "KeyP" => KeyCode::KeyP,
        "KeyQ" => KeyCode::KeyQ,
        "KeyR" => KeyCode::KeyR,
        "KeyS" => KeyCode::KeyS,
        "KeyT" => KeyCode::KeyT,
        "KeyU" => KeyCode::KeyU,
        "KeyV" => KeyCode::KeyV,
        "KeyW" => KeyCode::KeyW,
        "KeyX" => KeyCode::KeyX,
        "KeyY" => KeyCode::KeyY,
        "KeyZ" => KeyCode::KeyZ,
        "Digit0" => KeyCode::Digit0,
        "Digit1" => KeyCode::Digit1,
        "Digit2" => KeyCode::Digit2,
        "Digit3" => KeyCode::Digit3,
        "Digit4" => KeyCode::Digit4,
        "Digit5" => KeyCode::Digit5,
        "Digit6" => KeyCode::Digit6,
        "Digit7" => KeyCode::Digit7,
        "Digit8" => KeyCode::Digit8,
        "Digit9" => KeyCode::Digit9,
        "Numpad0" => KeyCode::Numpad0,
        "Numpad1" => KeyCode::Numpad1,
        "Numpad2" => KeyCode::Numpad2,
        "Numpad3" => KeyCode::Numpad3,
        "Numpad4" => KeyCode::Numpad4,
        "Numpad5" => KeyCode::Numpad5,
        "Numpad6" => KeyCode::Numpad6,
        "Numpad7" => KeyCode::Numpad7,
        "Numpad8" => KeyCode::Numpad8,
        "Numpad9" => KeyCode::Numpad9,
        "NumpadAdd" => KeyCode::NumpadAdd,
        "NumpadSubtract" => KeyCode::NumpadSubtract,
        "NumpadMultiply" => KeyCode::NumpadMultiply,
        "NumpadDivide" => KeyCode::NumpadDivide,
        "NumpadDecimal" => KeyCode::NumpadDecimal,
        "NumpadEnter" => KeyCode::NumpadEnter,
        "F1" => KeyCode::F1,
        "F2" => KeyCode::F2,
        "F3" => KeyCode::F3,
        "F4" => KeyCode::F4,
        "F5" => KeyCode::F5,
        "F6" => KeyCode::F6,
        "F7" => KeyCode::F7,
        "F8" => KeyCode::F8,
        "F9" => KeyCode::F9,
        "F10" => KeyCode::F10,
        "F11" => KeyCode::F11,
        "F12" => KeyCode::F12,
        "F13" => KeyCode::F13,
        "F14" => KeyCode::F14,
        "F15" => KeyCode::F15,
        "F16" => KeyCode::F16,
        "F17" => KeyCode::F17,
        "F18" => KeyCode::F18,
        "F19" => KeyCode::F19,
        "F20" => KeyCode::F20,
        "Space" => KeyCode::Space,
        "ShiftLeft" => KeyCode::ShiftLeft,
        "ShiftRight" => KeyCode::ShiftRight,
        "ControlLeft" => KeyCode::ControlLeft,
        "ControlRight" => KeyCode::ControlRight,
        "AltLeft" => KeyCode::AltLeft,
        "AltRight" => KeyCode::AltRight,
        "SuperLeft" => KeyCode::SuperLeft,
        "SuperRight" => KeyCode::SuperRight,
        "Tab" => KeyCode::Tab,
        "Enter" => KeyCode::Enter,
        "Backspace" => KeyCode::Backspace,
        "Escape" => KeyCode::Escape,
        "CapsLock" => KeyCode::CapsLock,
        "NumLock" => KeyCode::NumLock,
        "ScrollLock" => KeyCode::ScrollLock,
        "PrintScreen" => KeyCode::PrintScreen,
        "Pause" => KeyCode::Pause,
        "ContextMenu" => KeyCode::ContextMenu,
        "ArrowUp" => KeyCode::ArrowUp,
        "ArrowDown" => KeyCode::ArrowDown,
        "ArrowLeft" => KeyCode::ArrowLeft,
        "ArrowRight" => KeyCode::ArrowRight,
        "Minus" => KeyCode::Minus,
        "Equal" => KeyCode::Equal,
        "BracketLeft" => KeyCode::BracketLeft,
        "BracketRight" => KeyCode::BracketRight,
        "Backslash" => KeyCode::Backslash,
        "IntlBackslash" => KeyCode::IntlBackslash,
        "Semicolon" => KeyCode::Semicolon,
        "Quote" => KeyCode::Quote,
        "Comma" => KeyCode::Comma,
        "Period" => KeyCode::Period,
        "Slash" => KeyCode::Slash,
        "Backquote" => KeyCode::Backquote,
        "Delete" => KeyCode::Delete,
        "Insert" => KeyCode::Insert,
        "Home" => KeyCode::Home,
        "End" => KeyCode::End,
        "PageUp" => KeyCode::PageUp,
        "PageDown" => KeyCode::PageDown,
        _ => return None,
    };
    Some(code)
}
