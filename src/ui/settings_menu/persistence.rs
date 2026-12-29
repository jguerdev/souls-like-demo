use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use bevy::prelude::*;
use bevy::window::{MonitorSelection, PresentMode, WindowMode};
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::audio::AudioSettings;
use crate::input::KeyBindings;
use crate::render::Fsr3QualityMode;

use super::state::{
    DisplayModeChoice, FpsFontSize, GraphicsQuality, RESOLUTION_PRESETS, SettingsMenuState,
    clamp_hud_ui_scale, clamp_settings_menu_scale,
};

/// Schema version written into persisted `settings.ron` files for forward compatibility.
pub const SETTINGS_VERSION: u32 = 1;

/// Complete user settings persisted as human-readable RON on disk.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedUserSettings {
    pub version: u32,
    pub resolution_width: u32,
    pub resolution_height: u32,
    pub display_mode: DisplayModeChoice,
    pub vsync: bool,
    pub show_fps: bool,
    pub fps_font_size: FpsFontSize,
    pub settings_menu_scale: f32,
    pub hud_ui_scale: f32,
    pub graphics_quality: GraphicsQuality,
    pub fsr3_mode: Option<Fsr3QualityMode>,
    pub master_volume: f32,
    pub sfx_volume: f32,
    pub muted: bool,
    pub keybinds: KeyBindings,
}

impl Default for PersistedUserSettings {
    fn default() -> Self {
        let (default_w, default_h, _) = RESOLUTION_PRESETS[0];
        let audio = AudioSettings::default();
        Self {
            version: SETTINGS_VERSION,
            resolution_width: default_w,
            resolution_height: default_h,
            display_mode: DisplayModeChoice::Windowed,
            vsync: true,
            show_fps: false,
            fps_font_size: FpsFontSize::Medium,
            settings_menu_scale: 1.0,
            hud_ui_scale: 1.0,
            graphics_quality: GraphicsQuality::High,
            fsr3_mode: None,
            master_volume: audio.master_volume,
            sfx_volume: audio.sfx_volume,
            muted: audio.muted,
            keybinds: KeyBindings::default(),
        }
    }
}

impl PersistedUserSettings {
    /// Clamps volumes and validates resolution bounds after deserialization.
    pub fn sanitized(mut self) -> Self {
        self.version = SETTINGS_VERSION;
        if self.resolution_width < 640 || self.resolution_height < 360 {
            let (w, h, _) = RESOLUTION_PRESETS[0];
            self.resolution_width = w;
            self.resolution_height = h;
        }
        self.settings_menu_scale = clamp_settings_menu_scale(self.settings_menu_scale);
        self.hud_ui_scale = clamp_hud_ui_scale(self.hud_ui_scale);
        self.master_volume = self.master_volume.clamp(0.0, 1.0);
        self.sfx_volume = self.sfx_volume.clamp(0.0, 1.0);
        self
    }

    /// Returns the matching index in [`RESOLUTION_PRESETS`], falling back to `0` (`1280×720`).
    pub fn resolution_preset_index(&self) -> usize {
        RESOLUTION_PRESETS
            .iter()
            .position(|&(w, h, _)| w == self.resolution_width && h == self.resolution_height)
            .unwrap_or(0)
    }

    /// Builds a Bevy [`Window`] configured directly with the persisted resolution, window mode,
    /// and VSync `PresentMode` so the app opens immediately without resize flicker.
    pub fn to_primary_window(&self, title: impl Into<String>) -> Window {
        let mode = match self.display_mode {
            DisplayModeChoice::Windowed => WindowMode::Windowed,
            DisplayModeChoice::BorderlessFullscreen => {
                WindowMode::BorderlessFullscreen(MonitorSelection::Current)
            }
        };
        let present_mode = if self.vsync {
            PresentMode::AutoVsync
        } else {
            PresentMode::AutoNoVsync
        };
        Window {
            title: title.into(),
            resolution: (self.resolution_width, self.resolution_height).into(),
            mode,
            present_mode,
            ..default()
        }
    }

    /// Captures a snapshot of all live settings resources for persistence.
    pub fn from_runtime(
        menu: &SettingsMenuState,
        audio: &AudioSettings,
        keybinds: &KeyBindings,
    ) -> Self {
        let (w, h, _) = menu.current_resolution();
        Self {
            version: SETTINGS_VERSION,
            resolution_width: w,
            resolution_height: h,
            display_mode: menu.display_mode,
            vsync: menu.vsync,
            show_fps: menu.show_fps,
            fps_font_size: menu.fps_font_size,
            settings_menu_scale: clamp_settings_menu_scale(menu.settings_menu_scale),
            hud_ui_scale: clamp_hud_ui_scale(menu.hud_ui_scale),
            graphics_quality: menu.graphics_quality,
            fsr3_mode: menu.fsr3_mode,
            master_volume: audio.master_volume.clamp(0.0, 1.0),
            sfx_volume: audio.sfx_volume.clamp(0.0, 1.0),
            muted: audio.muted,
            keybinds: keybinds.clone(),
        }
    }

    /// Constructs initialized [`SettingsMenuState`], [`AudioSettings`], and [`KeyBindings`]
    /// resources from these persisted settings.
    pub fn into_runtime_resources(&self) -> (SettingsMenuState, AudioSettings, KeyBindings) {
        let menu = SettingsMenuState {
            selected_resolution: self.resolution_preset_index(),
            display_mode: self.display_mode,
            vsync: self.vsync,
            show_fps: self.show_fps,
            fps_font_size: self.fps_font_size,
            settings_menu_scale: clamp_settings_menu_scale(self.settings_menu_scale),
            hud_ui_scale: clamp_hud_ui_scale(self.hud_ui_scale),
            graphics_quality: self.graphics_quality,
            // Leave `applied_*` as `None` so frame 1 applies persisted GPU/FSR3 settings.
            applied_graphics_quality: None,
            fsr3_mode: self.fsr3_mode,
            applied_fsr3_mode: None,
            ..default()
        };
        let audio = AudioSettings {
            master_volume: self.master_volume.clamp(0.0, 1.0),
            sfx_volume: self.sfx_volume.clamp(0.0, 1.0),
            muted: self.muted,
        };
        (menu, audio, self.keybinds.clone())
    }
}

/// Runtime resource storing the active settings file path (`None` disables disk writes in tests
/// and headless/smoke runs).
#[derive(Resource, Debug, Clone, Default)]
pub struct UserSettingsPersistence {
    pub path: Option<PathBuf>,
    pub loaded_from_disk: bool,
}

impl UserSettingsPersistence {
    /// Creates a disk-backed persistence handle for interactive windowed sessions.
    pub fn with_path(path: PathBuf, loaded_from_disk: bool) -> Self {
        Self {
            path: Some(path),
            loaded_from_disk,
        }
    }

    /// Creates a disabled persistence handle for tests, `--headless`, and smoke runs.
    pub fn disabled() -> Self {
        Self {
            path: None,
            loaded_from_disk: false,
        }
    }
}

/// Returns the default user-writable settings path:
/// `$XDG_CONFIG_HOME/ashbound/settings.ron`, falling back to `$HOME/.config/ashbound/settings.ron`,
/// and finally `config/user_settings.ron`.
pub fn default_user_settings_path() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
        && !xdg.trim().is_empty()
    {
        return PathBuf::from(xdg).join("ashbound").join("settings.ron");
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        return PathBuf::from(home)
            .join(".config")
            .join("ashbound")
            .join("settings.ron");
    }
    PathBuf::from("config").join("user_settings.ron")
}

/// Loads [`PersistedUserSettings`] from `path`, returning `(settings, loaded_from_disk)`.
/// Missing or corrupted files gracefully fall back to defaults with a `tracing::warn!` (never panics).
pub fn load_settings_from_path(path: &Path) -> (PersistedUserSettings, bool) {
    if !path.exists() {
        return (PersistedUserSettings::default(), false);
    }

    match fs::read_to_string(path) {
        Ok(raw) => match ron::from_str::<PersistedUserSettings>(&raw) {
            Ok(parsed) => {
                info!(
                    target: "ashbound::assets",
                    path = %path.display(),
                    version = parsed.version,
                    "Loaded persisted user settings"
                );
                (parsed.sanitized(), true)
            }
            Err(err) => {
                warn!(
                    target: "ashbound::assets",
                    path = %path.display(),
                    error = %err,
                    "Failed parsing persisted user settings; falling back to defaults"
                );
                (PersistedUserSettings::default(), false)
            }
        },
        Err(err) => {
            warn!(
                target: "ashbound::assets",
                path = %path.display(),
                error = %err,
                "Failed reading persisted user settings; falling back to defaults"
            );
            (PersistedUserSettings::default(), false)
        }
    }
}

/// Atomically writes `settings` as pretty-formatted RON to `path` (creates parent directories,
/// writes to a sibling `.tmp` file, then renames into place).
pub fn save_settings_to_path(path: &Path, settings: &PersistedUserSettings) -> io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let pretty = ron::ser::PrettyConfig::default();
    let encoded = ron::ser::to_string_pretty(settings, pretty)
        .map_err(|err| io::Error::other(format!("failed serializing settings RON: {err}")))?;

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("settings.ron");
    let tmp_name = format!("{file_name}.tmp.{}", std::process::id());
    let tmp_path = path.with_file_name(tmp_name);

    fs::write(&tmp_path, encoded)?;
    fs::rename(&tmp_path, path)?;

    info!(
        target: "ashbound::assets",
        path = %path.display(),
        "Saved user settings to disk"
    );
    Ok(())
}

/// Auto-saves current runtime settings if `persistence` has an active file path.
pub fn persist_runtime_settings(
    persistence: Option<&UserSettingsPersistence>,
    menu: &SettingsMenuState,
    audio: &AudioSettings,
    keybinds: &KeyBindings,
) {
    let Some(path) = persistence.and_then(|p| p.path.as_deref()) else {
        return;
    };
    let snapshot = PersistedUserSettings::from_runtime(menu, audio, keybinds);
    if let Err(err) = save_settings_to_path(path, &snapshot) {
        warn!(
            target: "ashbound::assets",
            path = %path.display(),
            error = %err,
            "Failed auto-saving user settings"
        );
    }
}
