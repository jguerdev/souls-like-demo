pub mod keybinds;

use bevy::ecs::system::SystemParam;
use bevy::input::mouse::MouseMotion;
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use tracing::{debug, info};

use crate::telemetry::RunConfig;
use crate::ui::SettingsMenuState;

pub use keybinds::{BindableAction, InputBinding, KeyBindings, KeybindError};

/// Hold duration threshold separating Dodge Roll (tap < 0.22s) from Sprint (hold >= 0.22s).
pub const DODGE_TAP_THRESHOLD_S: f32 = 0.22;

/// Analog stick deadzone radius.
pub const STICK_DEADZONE: f32 = 0.15;

/// Active input device for dynamic HUD prompt switching.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InputDevice {
    #[default]
    KeyboardMouse,
    Gamepad,
}

/// Pure state machine distinguishing short Dodge taps (< 0.22s) from Sprint holds (>= 0.22s).
#[derive(Debug, Clone, Copy, Default)]
pub struct DodgeHoldTracker {
    held: bool,
    hold_time_s: f32,
}

/// Outcome of a single [`DodgeHoldTracker::update`] step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DodgeHoldOutput {
    pub dodge_triggered: bool,
    pub is_sprinting: bool,
}

impl DodgeHoldTracker {
    /// Advances the tap-vs-hold tracker by `dt_s` seconds given current dodge button state
    /// and whether a dedicated sprint key (e.g., Left Shift) is held.
    pub fn update(
        &mut self,
        dodge_button_pressed: bool,
        dedicated_sprint_held: bool,
        dt_s: f32,
    ) -> DodgeHoldOutput {
        let mut dodge_triggered = false;

        if dodge_button_pressed {
            if !self.held {
                self.held = true;
                self.hold_time_s = 0.0;
            } else {
                self.hold_time_s += dt_s.max(0.0);
            }
        } else if self.held {
            if self.hold_time_s < DODGE_TAP_THRESHOLD_S {
                dodge_triggered = true;
            }
            self.held = false;
            self.hold_time_s = 0.0;
        }

        let is_sprinting =
            dedicated_sprint_held || (self.held && self.hold_time_s >= DODGE_TAP_THRESHOLD_S);

        DodgeHoldOutput {
            dodge_triggered,
            is_sprinting,
        }
    }

    /// Returns how long the dodge/sprint button has been held continuously in seconds.
    pub fn hold_time_s(&self) -> f32 {
        self.hold_time_s
    }
}

/// Unified simultaneous Keyboard+Mouse and Gamepad input state.
///
/// Sampled in `Update` and consumed by `FixedUpdate` systems using latched one-shot flags
/// so taps on high-refresh monitors are never dropped between 60 Hz simulation ticks.
#[derive(Resource, Debug, Clone, Default)]
pub struct PlayerInputState {
    pub move_axis: Vec2,
    pub camera_delta: Vec2,
    pub sprinting: bool,
    pub dodge_just_pressed: bool,
    pub light_attack_just_pressed: bool,
    pub heavy_attack_just_pressed: bool,
    pub parry_just_pressed: bool,
    pub heal_just_pressed: bool,
    pub lock_on_just_pressed: bool,
    pub rematch_just_pressed: bool,
    /// Like `rematch_just_pressed`, but never set by a key shared with dodging, so it is safe to
    /// act on while the player can still move.
    pub challenge_just_pressed: bool,
    pub debug_overlay_toggled: bool,
    pub debug_feed_toggled: bool,
    pub active_device: InputDevice,
    pub dodge_tracker: DodgeHoldTracker,
    pub right_trigger_was_down: bool,
    pub left_trigger_was_down: bool,
}

impl PlayerInputState {
    /// Clears one-shot combat action latches once `FixedUpdate` has read them.
    pub fn consume_combat_latches(&mut self) {
        self.dodge_just_pressed = false;
        self.light_attack_just_pressed = false;
        self.heavy_attack_just_pressed = false;
        self.parry_just_pressed = false;
        self.heal_just_pressed = false;
        self.rematch_just_pressed = false;
        self.challenge_just_pressed = false;
    }

    /// Clears camera-owned latches once the camera system consumes them.
    pub fn consume_camera_latches(&mut self) {
        self.camera_delta = Vec2::ZERO;
        self.lock_on_just_pressed = false;
    }
}

/// Applies circular deadzone rescaling to a 2D analog stick vector.
pub fn apply_radial_deadzone(raw: Vec2, deadzone: f32) -> Vec2 {
    let len = raw.length();
    if len <= deadzone {
        Vec2::ZERO
    } else {
        let scaled = ((len - deadzone) / (1.0 - deadzone)).clamp(0.0, 1.0);
        (raw / len) * scaled
    }
}

/// Registers [`PlayerInputState`] and [`KeyBindings`] for headless or windowed apps.
pub struct InputStatePlugin;

impl Plugin for InputStatePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PlayerInputState>()
            .init_resource::<KeyBindings>();
    }
}

/// Full windowed input polling plugin (KB+M + Gamepad simultaneous hot-swap + cursor capture).
pub struct InputPlugin;

impl Plugin for InputPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PlayerInputState>()
            .init_resource::<KeyBindings>()
            .add_systems(Update, (sample_player_input, manage_cursor_grab));
    }
}

/// Bundled raw input device readers for [`sample_player_input`].
#[derive(SystemParam)]
struct RawInputDevices<'w, 's> {
    keys: Res<'w, ButtonInput<KeyCode>>,
    mouse_buttons: Res<'w, ButtonInput<MouseButton>>,
    mouse_motion: MessageReader<'w, 's, MouseMotion>,
    gamepads: Query<'w, 's, &'static Gamepad>,
}

/// Samples simultaneous keyboard/mouse and first connected gamepad inputs into
/// [`PlayerInputState`], auto-detecting active device hot-swaps and latching one-shot triggers
/// (including analog trigger edge detection) for consumption in `FixedUpdate`.
fn sample_player_input(
    time: Res<Time<Real>>,
    settings_menu: Option<Res<SettingsMenuState>>,
    keybinds: Res<KeyBindings>,
    mut devices: RawInputDevices,
    mut input: ResMut<PlayerInputState>,
) {
    if settings_menu.is_some_and(|m| m.open) {
        // Drain mouse motion and suppress gameplay input while the Esc Settings menu is open
        for _ in devices.mouse_motion.read() {}
        input.move_axis = Vec2::ZERO;
        input.camera_delta = Vec2::ZERO;
        input.sprinting = false;
        input.consume_combat_latches();
        input.consume_camera_latches();
        return;
    }

    let keys = &devices.keys;
    let mouse_buttons = &devices.mouse_buttons;
    let gamepads = &devices.gamepads;
    let dt = time.delta_secs();
    let prev_device = input.active_device;

    let mut kb_move = Vec2::ZERO;
    if keybinds.pressed(BindableAction::MoveForward, keys, mouse_buttons) {
        kb_move.y += 1.0;
    }
    if keybinds.pressed(BindableAction::MoveBackward, keys, mouse_buttons) {
        kb_move.y -= 1.0;
    }
    if keybinds.pressed(BindableAction::MoveRight, keys, mouse_buttons) {
        kb_move.x += 1.0;
    }
    if keybinds.pressed(BindableAction::MoveLeft, keys, mouse_buttons) {
        kb_move.x -= 1.0;
    }
    if kb_move.length_squared() > 1.0 {
        kb_move = kb_move.normalize();
    }

    let mut mouse_delta = Vec2::ZERO;
    for ev in devices.mouse_motion.read() {
        mouse_delta += ev.delta;
    }

    let kb_dodge_held = keybinds.pressed(BindableAction::DodgeRoll, keys, mouse_buttons);
    let kb_sprint_held = keybinds.pressed(BindableAction::Sprint, keys, mouse_buttons);
    let kb_light = keybinds.just_pressed(BindableAction::LightAttack, keys, mouse_buttons);
    let kb_heavy = keybinds.just_pressed(BindableAction::HeavyAttack, keys, mouse_buttons);
    let kb_parry = keybinds.just_pressed(BindableAction::Parry, keys, mouse_buttons);
    let kb_heal = keybinds.just_pressed(BindableAction::Heal, keys, mouse_buttons);
    let kb_lock_on = keybinds.just_pressed(BindableAction::LockOn, keys, mouse_buttons);
    let kb_rematch = keybinds.just_pressed(BindableAction::Rematch, keys, mouse_buttons);
    let kb_challenge = keybinds
        .get(BindableAction::Rematch)
        .just_pressed(keys, mouse_buttons);
    let kb_debug_overlay = keybinds.just_pressed(BindableAction::DebugOverlay, keys, mouse_buttons);
    let kb_debug_feed = keybinds.just_pressed(BindableAction::DebugFeed, keys, mouse_buttons);

    let kb_activity = kb_move.length_squared() > 0.01
        || mouse_delta.length_squared() > 1.0
        || kb_dodge_held
        || kb_sprint_held
        || kb_light
        || kb_heavy
        || kb_parry
        || kb_heal
        || kb_lock_on;

    let mut pad_move = Vec2::ZERO;
    let mut pad_cam = Vec2::ZERO;
    let mut pad_dodge_held = false;
    let mut pad_light = false;
    let mut pad_heavy = false;
    let mut pad_parry = false;
    let mut pad_heal = false;
    let mut pad_lock_on = false;
    let mut pad_rematch = false;
    let mut pad_debug_overlay = false;
    let mut pad_activity = false;

    if let Some(gamepad) = gamepads.iter().next() {
        let left_raw = Vec2::new(
            gamepad.get(GamepadAxis::LeftStickX).unwrap_or(0.0),
            gamepad.get(GamepadAxis::LeftStickY).unwrap_or(0.0),
        );
        let right_raw = Vec2::new(
            gamepad.get(GamepadAxis::RightStickX).unwrap_or(0.0),
            gamepad.get(GamepadAxis::RightStickY).unwrap_or(0.0),
        );
        pad_move = apply_radial_deadzone(left_raw, STICK_DEADZONE);
        let right_stick = apply_radial_deadzone(right_raw, STICK_DEADZONE);
        pad_cam = Vec2::new(right_stick.x, -right_stick.y) * (520.0 * dt);

        pad_dodge_held = gamepad.pressed(GamepadButton::East);
        pad_light = gamepad.just_pressed(GamepadButton::RightTrigger);
        let rt2_val = gamepad.get(GamepadButton::RightTrigger2).unwrap_or(0.0);
        let rt2_down = gamepad.pressed(GamepadButton::RightTrigger2) || rt2_val > 0.45;
        pad_heavy = (rt2_down && !input.right_trigger_was_down)
            || gamepad.just_pressed(GamepadButton::RightTrigger2);
        input.right_trigger_was_down = rt2_down;

        let lt2_val = gamepad.get(GamepadButton::LeftTrigger2).unwrap_or(0.0);
        let lt2_down = gamepad.pressed(GamepadButton::LeftTrigger2) || lt2_val > 0.45;
        pad_parry = (lt2_down && !input.left_trigger_was_down)
            || gamepad.just_pressed(GamepadButton::LeftTrigger2);
        input.left_trigger_was_down = lt2_down;

        pad_heal = gamepad.just_pressed(GamepadButton::West);
        pad_lock_on = gamepad.just_pressed(GamepadButton::RightThumb);
        pad_rematch = gamepad.just_pressed(GamepadButton::South)
            || gamepad.just_pressed(GamepadButton::Start);
        pad_debug_overlay = gamepad.just_pressed(GamepadButton::Select);

        pad_activity = pad_move.length_squared() > 0.01
            || right_stick.length_squared() > 0.01
            || pad_dodge_held
            || pad_light
            || pad_heavy
            || pad_parry
            || pad_heal
            || pad_lock_on;
    }

    if pad_activity && !kb_activity {
        input.active_device = InputDevice::Gamepad;
    } else if kb_activity {
        input.active_device = InputDevice::KeyboardMouse;
    }

    if input.active_device != prev_device {
        info!(
            target: "ashbound::input",
            from = ?prev_device,
            to = ?input.active_device,
            "Active input device hot-swapped"
        );
    }

    let combined_move = if pad_move.length_squared() > kb_move.length_squared() {
        pad_move
    } else {
        kb_move
    };
    input.move_axis = combined_move;
    input.camera_delta += mouse_delta * 0.22 + pad_cam;

    let dodge_out = input
        .dodge_tracker
        .update(kb_dodge_held || pad_dodge_held, kb_sprint_held, dt);
    if dodge_out.dodge_triggered {
        input.dodge_just_pressed = true;
        debug!(target: "ashbound::input", "Dodge roll tap triggered");
    }
    input.sprinting = dodge_out.is_sprinting && combined_move.length_squared() > 0.04;

    if kb_light || pad_light {
        input.light_attack_just_pressed = true;
    }
    if kb_heavy || pad_heavy {
        input.heavy_attack_just_pressed = true;
    }
    if kb_parry || pad_parry {
        input.parry_just_pressed = true;
    }
    if kb_heal || pad_heal {
        input.heal_just_pressed = true;
    }
    if kb_lock_on || pad_lock_on {
        input.lock_on_just_pressed = true;
    }
    if kb_rematch || pad_rematch {
        input.rematch_just_pressed = true;
    }
    if kb_challenge || pad_rematch {
        input.challenge_just_pressed = true;
    }
    if kb_debug_overlay || pad_debug_overlay {
        input.debug_overlay_toggled = true;
    }
    if kb_debug_feed {
        input.debug_feed_toggled = true;
    }
}

/// Keeps the cursor unlocked & visible while the `Esc` Settings menu is open, and locks it
/// on left-click during active gameplay; disabled during automated smoke runs.
fn manage_cursor_grab(
    config: Option<Res<RunConfig>>,
    settings_menu: Option<Res<SettingsMenuState>>,
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    mut cursor_q: Query<&mut CursorOptions, With<PrimaryWindow>>,
) {
    if config.is_some_and(|c| c.smoke_frames.is_some() || c.headless) {
        return;
    }

    let Ok(mut cursor) = cursor_q.single_mut() else {
        return;
    };

    if settings_menu.is_some_and(|m| m.open) {
        cursor.grab_mode = CursorGrabMode::None;
        cursor.visible = true;
    } else if mouse_buttons.just_pressed(MouseButton::Left)
        && cursor.grab_mode == CursorGrabMode::None
    {
        cursor.grab_mode = CursorGrabMode::Locked;
        cursor.visible = false;
    }
}
