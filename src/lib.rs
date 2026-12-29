pub mod animation;
pub mod arena;
pub mod audio;
pub mod boss;
pub mod camera;
pub mod combat;
pub mod enemy;
pub mod input;
pub mod player;
pub mod render;
pub mod telemetry;
pub mod ui;
pub mod vfx;
pub mod world;

use avian3d::prelude::*;
use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;

use crate::animation::AnimationPlugin;
use crate::arena::{ArenaPhysicsPlugin, ArenaVisualPlugin};
use crate::audio::CombatAudioPlugin;
use crate::boss::BossPlugin;
use crate::camera::CameraPlugin;
use crate::combat::CombatCorePlugin;
use crate::enemy::EnemyPlugin;
use crate::input::{InputPlugin, InputStatePlugin};
use crate::player::PlayerPhysicsPlugin;
use crate::render::{Fsr3InitPlugin, Fsr3Plugin};
use crate::telemetry::{RunConfig, TelemetryPlugin, build_log_plugin};
use crate::ui::{
    DisplayModeChoice, GraphicsQuality, HudPlugin, PersistedUserSettings, UserSettingsPersistence,
    default_user_settings_path, load_settings_from_path,
};
use crate::vfx::VfxPlugin;
use crate::world::WorldPlugin;
use crate::world::visuals::WorldVisualPlugin;

/// Headless simulation plugin bundle — contains all deterministic gameplay, Avian3D
/// physics, arena colliders, player controller, combat core, Vaelor boss AI, and
/// telemetry systems without GPU/window dependencies.
pub struct HeadlessSimPlugin;

impl Plugin for HeadlessSimPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            TelemetryPlugin,
            InputStatePlugin,
            ArenaPhysicsPlugin,
            WorldPlugin,
            PlayerPhysicsPlugin,
            CombatCorePlugin,
            EnemyPlugin,
            BossPlugin,
        ));
    }
}

/// Full playable game plugin bundle (windowed PBR rendering + simulation + HUD + animation).
pub struct GamePlugin;

impl Plugin for GamePlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            PhysicsPlugins::default(),
            HeadlessSimPlugin,
            InputPlugin,
            ArenaVisualPlugin,
            CameraPlugin,
            Fsr3Plugin,
            AnimationPlugin,
            VfxPlugin,
            CombatAudioPlugin,
            HudPlugin,
            WorldVisualPlugin,
        ));
    }
}

/// Assembles the shared headless Bevy [`App`] core with deterministic 1-step fixed time updates.
fn build_headless_core_app(config: RunConfig) -> App {
    let mut app = App::new();
    app.insert_resource(config)
        .insert_resource(TimeUpdateStrategy::FixedTimesteps(1))
        .add_plugins((
            MinimalPlugins,
            TransformPlugin,
            AssetPlugin::default(),
            bevy::world_serialization::WorldSerializationPlugin,
            bevy::mesh::MeshPlugin,
            PhysicsPlugins::default(),
            HeadlessSimPlugin,
        ));
    app
}

/// Builds a headless Bevy [`App`] without `LogPlugin` (safe for parallel unit/integration tests
/// in a single process where the global tracing subscriber must not be initialized multiple times).
pub fn build_headless_test_app(config: RunConfig) -> App {
    let mut app = build_headless_core_app(config);
    app.finish();
    app.cleanup();
    app
}

/// Builds a headless Bevy [`App`] configured with `MinimalPlugins`, `TransformPlugin`,
/// `AssetPlugin`, `WorldSerializationPlugin`, `MeshPlugin`, `PhysicsPlugins`, `LogPlugin`
/// (file + console), deterministic 60 Hz [`TimeUpdateStrategy::FixedTimesteps`], and
/// [`HeadlessSimPlugin`].
pub fn build_headless_app(config: RunConfig) -> App {
    let log_plugin = build_log_plugin(&config);
    let mut app = build_headless_core_app(config);
    app.add_plugins(log_plugin);
    app
}

/// Builds the full windowed Bevy [`App`] configured with `DefaultPlugins`, custom file+console
/// `LogPlugin`, pre-loaded persistent user settings (applied before `WindowPlugin` creation),
/// and [`GamePlugin`].
pub fn build_windowed_app(config: RunConfig) -> App {
    let has_cli_display_override = config.width.is_some()
        || config.height.is_some()
        || config.quality.is_some()
        || config.no_vsync
        || config.show_fps
        || config.fullscreen;
    let interactive = config.smoke_frames.is_none() && config.screenshot_frame.is_none();
    let (mut persisted, persistence) = if interactive {
        let path = default_user_settings_path();
        let (loaded, from_disk) = load_settings_from_path(&path);
        // Never overwrite the user's saved settings file with temporary CLI benchmark overrides.
        let persistence = if has_cli_display_override {
            UserSettingsPersistence::disabled()
        } else {
            UserSettingsPersistence::with_path(path, from_disk)
        };
        (loaded, persistence)
    } else {
        (
            PersistedUserSettings::default(),
            UserSettingsPersistence::disabled(),
        )
    };

    if let Some(w) = config.width {
        persisted.resolution_width = w.max(640);
        persisted.display_mode = DisplayModeChoice::Windowed;
    }
    if let Some(h) = config.height {
        persisted.resolution_height = h.max(360);
        persisted.display_mode = DisplayModeChoice::Windowed;
    }
    if config.no_vsync {
        persisted.vsync = false;
    }
    if config.show_fps {
        persisted.show_fps = true;
    }
    if config.fullscreen {
        persisted.display_mode = DisplayModeChoice::BorderlessFullscreen;
    }
    if let Some(q_str) = config.quality.as_deref()
        && let Some(q) = GraphicsQuality::from_cli_str(q_str)
    {
        persisted.graphics_quality = q;
    }

    let enable_render_diagnostics = config.smoke_frames.is_some();
    let primary_window = persisted.to_primary_window("Ashbound — Warden of the Ruined Sanctuary");
    let (menu_state, audio_settings, keybindings) = persisted.into_runtime_resources();

    let mut app = App::new();
    let log_plugin = build_log_plugin(&config);
    app.insert_resource(config)
        .insert_resource(persistence)
        .insert_resource(menu_state)
        .insert_resource(audio_settings)
        .insert_resource(keybindings)
        // Must be registered BEFORE DefaultPlugins / RenderPlugin so RawVulkanInitSettings
        // callbacks configure Vulkan extensions for FidelityFX SDK `ffx_backend_vk`.
        .add_plugins(Fsr3InitPlugin)
        .add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: Some(primary_window),
                    ..default()
                })
                .set(log_plugin),
        );
    if enable_render_diagnostics {
        app.add_plugins(bevy::render::diagnostic::RenderDiagnosticsPlugin);
    }
    app.add_plugins(GamePlugin);
    app
}
