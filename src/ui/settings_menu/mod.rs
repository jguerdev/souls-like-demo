mod dropdown;
mod layout;
pub mod persistence;
mod state;
mod systems;

use bevy::prelude::*;

pub(super) use layout::FPS_COUNTER_Z;

use crate::audio::{AudioSettings, TestAudioSoundMessage};
use crate::input::KeyBindings;

pub use persistence::{
    PersistedUserSettings, SETTINGS_VERSION, UserSettingsPersistence, default_user_settings_path,
    load_settings_from_path, persist_runtime_settings, save_settings_to_path,
};
pub use state::{
    DisplayModeChoice, FpsFontSize, GraphicsQuality, HUD_UI_SCALE_MAX, HUD_UI_SCALE_MIN,
    RESOLUTION_PRESETS, SETTINGS_MENU_SCALE_MAX, SETTINGS_MENU_SCALE_MIN, SettingsAction,
    SettingsDropdown, SettingsMenuPanel, SettingsMenuState, SettingsSection, SettingsSliderKind,
    clamp_hud_ui_scale, clamp_settings_menu_scale,
};
pub use systems::{
    capture_rebind_input, compute_effective_settings_menu_scale, toggle_settings_menu_on_escape,
};

/// Plugin providing the modern sectioned `Esc` Settings Hub (Display, Graphics Quality + AMD FSR
/// 3.1, Audio, Keybindings), automatic disk persistence, and simulation pause while open.
pub struct SettingsMenuPlugin;

impl Plugin for SettingsMenuPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SettingsMenuState>()
            .init_resource::<state::ActiveSliderDrag>()
            .init_resource::<AudioSettings>()
            .init_resource::<KeyBindings>()
            .init_resource::<UserSettingsPersistence>()
            .add_message::<TestAudioSoundMessage>()
            .add_systems(
                Startup,
                (
                    systems::initialize_default_fsr3_mode,
                    layout::spawn_settings_menu,
                )
                    .chain(),
            )
            .add_systems(
                Update,
                (
                    capture_rebind_input,
                    toggle_settings_menu_on_escape,
                    systems::handle_settings_keyboard_navigation,
                    systems::scroll_settings_modal_body,
                    systems::apply_graphics_quality_preset,
                    systems::sync_settings_menu_scale,
                    systems::sync_settings_menu_ui_and_pause,
                )
                    .chain(),
            );
    }
}
