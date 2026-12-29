use crate::arena::BRAZIER_COUNT;
use bevy::pbr::{ParallaxMappingMethod, ScreenSpaceReflections};
use bevy::prelude::*;
use bevy::window::{MonitorSelection, PresentMode, WindowMode};
use serde::{Deserialize, Serialize};

use crate::input::BindableAction;
use crate::render::Fsr3QualityMode;

/// Available resolution presets shown in the `Esc` Settings -> Display section.
pub const RESOLUTION_PRESETS: &[(u32, u32, &str)] = &[
    (1280, 720, "1280 × 720"),
    (1600, 900, "1600 × 900"),
    (1920, 1080, "1920 × 1080"),
    (2560, 1440, "2560 × 1440"),
    (3840, 2160, "3840 × 2160"),
];

/// Minimum and maximum scale bounds for the `Esc` Settings Menu modal (`75%` – `175%`).
pub const SETTINGS_MENU_SCALE_MIN: f32 = 0.75;
pub const SETTINGS_MENU_SCALE_MAX: f32 = 1.75;

/// Minimum and maximum scale bounds for all non-settings gameplay & debug HUD (`60%` – `160%`).
pub const HUD_UI_SCALE_MIN: f32 = 0.60;
pub const HUD_UI_SCALE_MAX: f32 = 1.60;

/// Sanitizes and clamps a Settings Menu scale factor cleanly into `0.75..=1.75` (NaN/inf -> `1.0`).
#[inline]
pub fn clamp_settings_menu_scale(value: f32) -> f32 {
    if !value.is_finite() {
        return 1.0;
    }
    value.clamp(SETTINGS_MENU_SCALE_MIN, SETTINGS_MENU_SCALE_MAX)
}

/// Sanitizes and clamps a HUD / UI scale factor cleanly into `0.60..=1.60` (NaN/inf -> `1.0`).
#[inline]
pub fn clamp_hud_ui_scale(value: f32) -> f32 {
    if !value.is_finite() {
        return 1.0;
    }
    value.clamp(HUD_UI_SCALE_MIN, HUD_UI_SCALE_MAX)
}

/// Graphical quality presets configurable live from the `Esc` Settings menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GraphicsQuality {
    Low,
    Medium,
    #[default]
    High,
    Ultra,
}

impl GraphicsQuality {
    /// All four graphical presets in ascending quality order.
    pub const ALL: [Self; 4] = [Self::Low, Self::Medium, Self::High, Self::Ultra];

    /// Parses a CLI preset string (`low`, `medium`, `high`, `ultra`).
    pub fn from_cli_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "low" => Some(Self::Low),
            "med" | "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            "ultra" => Some(Self::Ultra),
            _ => None,
        }
    }

    /// Short uppercase label for segmented preset pills.
    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "LOW",
            Self::Medium => "MEDIUM",
            Self::High => "HIGH",
            Self::Ultra => "ULTRA",
        }
    }

    /// Detailed summary of GPU features active under this preset.
    pub fn summary(self) -> &'static str {
        match self {
            Self::Low => {
                "512px Shadows (2-Casc) · FXAA · Forward · 1x AF · No SSAO/Shafts (Max FPS)"
            }
            Self::Medium => {
                "1K Shadows (2-Casc) · TAA · Forward · 4x AF · Puddles · 24 Decals · Foliage"
            }
            Self::High => {
                "2K Shadows (3-Casc) · TAA+CAS · Deferred+IBL · SSAO · 8x AF · Sunbeams · Full Foliage"
            }
            Self::Ultra => {
                "4K Shadows (3-Casc) · 2 Brazier Shadows · Deferred SSR · VolFog · ContactAO · 48 Decals"
            }
        }
    }

    /// Rain/wind puddle ripple intensity in `SanctuaryStoneMaterial` (`0.0` bypasses ripple ALU on Low/Medium).
    pub fn puddle_ripple_strength(self) -> f32 {
        match self {
            Self::Low | Self::Medium => 0.0,
            Self::High => 0.85,
            Self::Ultra => 1.0,
        }
    }

    /// Close-range micro-detail normal perturbation strength in `SanctuaryStoneMaterial`.
    pub fn micro_normal_strength(self) -> f32 {
        match self {
            Self::Low => 0.0,
            Self::Medium => 0.35,
            Self::High => 0.65,
            Self::Ultra => 0.80,
        }
    }

    /// Analytic contact AO darkening skirt strength around pillars, parapet walls, and braziers.
    pub fn contact_ao_strength(self) -> f32 {
        match self {
            Self::Low => 0.45,
            Self::Medium => 0.78,
            Self::High => 0.88,
            Self::Ultra => 0.95,
        }
    }

    /// Volumetric North Apse sunbeam shaft intensity multiplier (`0.0` hides shafts on Low).
    pub fn sunbeam_intensity_scale(self) -> f32 {
        match self {
            Self::Low => 0.0,
            Self::Medium => 0.78,
            Self::High => 1.12,
            Self::Ultra => 1.25,
        }
    }

    /// Maximum visible static foliage detail tier (`None` hides foliage on Low, `Some(0)` shows
    /// primary hero overgrowth & banners on Medium, `Some(1)` enables dense foliage on High/Ultra).
    pub fn foliage_max_tier(self) -> Option<u8> {
        match self {
            Self::Low => None,
            Self::Medium => Some(0),
            Self::High | Self::Ultra => Some(1),
        }
    }

    /// Active pooled persistent battle decal ring-buffer cap (`0` on Low up to `48` on Ultra).
    pub fn max_battle_decals(self) -> usize {
        match self {
            Self::Low => 0,
            Self::Medium => 24,
            Self::High => 36,
            Self::Ultra => 48,
        }
    }

    /// Texture sampler anisotropic filtering clamp (`1` Low, `4` Medium, `8` High/Ultra).
    pub fn anisotropy_clamp(self) -> u16 {
        match self {
            Self::Low => 1,
            Self::Medium => 4,
            Self::High | Self::Ultra => 8,
        }
    }

    /// Ambient weather detail tier (`0` minimal ash, `1` mist + ash, `2` drizzle + full mist, `3` max).
    pub fn ambient_weather_tier(self) -> u8 {
        match self {
            Self::Low => 0,
            Self::Medium => 1,
            Self::High => 2,
            Self::Ultra => 3,
        }
    }

    /// Whether Deferred G-buffer rendering is active on this preset (`High` & `Ultra` so SSAO's
    /// `NormalPrepass` keeps full PBR normal maps & clearcoat intact; `Low` & `Medium` run pure
    /// Forward without SSAO/NormalPrepass).
    pub fn deferred_enabled(self) -> bool {
        matches!(self, Self::High | Self::Ultra)
    }

    /// Whether Screen-Space Reflections (SSR) are active on this preset (`Ultra` only — `High`
    /// uses lean Deferred + 512px baked HDR IBL without full-4K SSR raymarching).
    pub fn ssr_enabled(self) -> bool {
        matches!(self, Self::Ultra)
    }

    /// Screen-Space Reflections configuration for this preset (`Ultra` only; lean march budget).
    pub fn ssr_settings(self) -> Option<ScreenSpaceReflections> {
        match self {
            Self::Low | Self::Medium | Self::High => None,
            Self::Ultra => Some(ScreenSpaceReflections {
                min_perceptual_roughness: 0.0..0.04,
                max_perceptual_roughness: 0.24..0.34,
                linear_steps: 10,
                bisection_steps: 2,
                use_secant: true,
                thickness: 0.25,
                linear_march_exponent: 1.5,
                edge_fadeout: 0.04..0.12,
            }),
        }
    }

    /// Rain-slicked cobblestone puddle intensity in `SanctuaryStoneMaterial` (`0.0` on `Low`).
    pub fn puddle_strength(self) -> f32 {
        match self {
            Self::Low => 0.0,
            Self::Medium => 0.85,
            Self::High | Self::Ultra => 1.0,
        }
    }

    /// Whether Vaelor's Phase 2 sword ember light casts dynamic cubemap shadow maps.
    /// Kept disabled across all presets: a fast-moving sword point light does not justify
    /// 6 cubemap shadow passes per frame.
    pub fn boss_sword_light_shadows(self) -> bool {
        false
    }

    /// Whether Vaelor's dynamic Phase 2 sword ember PointLight is enabled (`Medium`+ only).
    pub fn boss_sword_light_enabled(self) -> bool {
        !matches!(self, Self::Low)
    }

    /// World-space anti-tiling macro variation intensity for `SanctuaryStoneMaterial`.
    pub fn stone_macro_strength(self) -> f32 {
        match self {
            Self::Low => 0.18,
            Self::Medium => 0.36,
            Self::High => 0.42,
            Self::Ultra => 0.46,
        }
    }

    /// Shadow map resolution in pixels for the directional sun light (power-of-two, tightly bounded to 34–36m).
    pub fn shadow_map_size(self) -> usize {
        match self {
            Self::Low => 512,
            Self::Medium => 1024,
            Self::High => 2048,
            Self::Ultra => 4096,
        }
    }

    /// Shadow cubemap face resolution in pixels for shadowed point lights.
    pub fn point_shadow_map_size(self) -> usize {
        match self {
            Self::Low | Self::Medium => 256,
            Self::High | Self::Ultra => 512,
        }
    }

    /// Number of directional shadow cascades (`2` on Low/Medium, `3` on High/Ultra).
    pub fn directional_cascade_count(self) -> usize {
        match self {
            Self::Low | Self::Medium => 2,
            Self::High | Self::Ultra => 3,
        }
    }

    /// Maximum directional shadow cascade distance tightly wrapping the 22 m arena radius.
    pub fn directional_shadow_max_distance(self) -> f32 {
        match self {
            Self::Low | Self::Medium => 34.0,
            Self::High | Self::Ultra => 36.0,
        }
    }

    /// Number of brazier point lights casting cubemap shadow maps. Unshadowed braziers shine
    /// through pillars and walls, so High and Ultra shadow all of them.
    pub fn max_shadowed_braziers(self) -> usize {
        match self {
            Self::Low | Self::Medium => 0,
            Self::High | Self::Ultra => BRAZIER_COUNT,
        }
    }

    /// Floor parallax depth scale (`0.0` disables parallax offset on Low).
    pub fn parallax_depth_scale(self) -> f32 {
        match self {
            Self::Low => 0.0,
            Self::Medium => 0.016,
            Self::High => 0.024,
            Self::Ultra => 0.030,
        }
    }

    /// Floor parallax mapping method (`Occlusion` on Low–High, lean 2-step `Relief` on Ultra).
    pub fn parallax_method(self) -> ParallaxMappingMethod {
        match self {
            Self::Low | Self::Medium | Self::High => ParallaxMappingMethod::Occlusion,
            Self::Ultra => ParallaxMappingMethod::Relief { max_steps: 2 },
        }
    }
}

/// Display mode option selectable in the Settings -> Display sub-page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DisplayModeChoice {
    #[default]
    Windowed,
    BorderlessFullscreen,
}

impl DisplayModeChoice {
    /// Returns the human-readable label for the settings menu button.
    pub fn label(self) -> &'static str {
        match self {
            Self::Windowed => "Windowed",
            Self::BorderlessFullscreen => "Borderless Fullscreen",
        }
    }
}

/// Font size of the on-screen FPS counter, selectable in the Settings -> Display sub-page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FpsFontSize {
    Small,
    #[default]
    Medium,
    Large,
    ExtraLarge,
}

impl FpsFontSize {
    /// All sizes in ascending order, as listed in the dropdown.
    pub const ALL: [Self; 4] = [Self::Small, Self::Medium, Self::Large, Self::ExtraLarge];

    /// Human-readable dropdown label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Small => "Small",
            Self::Medium => "Medium",
            Self::Large => "Large",
            Self::ExtraLarge => "Extra Large",
        }
    }

    /// Font size in logical pixels.
    pub fn px(self) -> f32 {
        match self {
            Self::Small => 14.0,
            Self::Medium => 18.0,
            Self::Large => 24.0,
            Self::ExtraLarge => 32.0,
        }
    }
}

/// Identifies a dropdown in the Settings menu. At most one is open at a time
/// ([`SettingsMenuState::open_dropdown`]).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsDropdown {
    FpsFontSize,
}

impl SettingsDropdown {
    /// Entries in display order, as the label and the action that picking them performs.
    pub fn options(self) -> Vec<(&'static str, SettingsAction)> {
        match self {
            Self::FpsFontSize => FpsFontSize::ALL
                .map(|size| (size.label(), SettingsAction::SetFpsFontSize(size)))
                .to_vec(),
        }
    }

    /// The action matching the currently selected entry.
    pub fn selected(self, menu: &SettingsMenuState) -> SettingsAction {
        match self {
            Self::FpsFontSize => SettingsAction::SetFpsFontSize(menu.fps_font_size),
        }
    }

    /// Label of the currently selected entry, shown on the closed dropdown.
    pub fn selected_label(self, menu: &SettingsMenuState) -> &'static str {
        match self {
            Self::FpsFontSize => menu.fps_font_size.label(),
        }
    }
}

/// Active view inside the sectioned `Esc` Settings modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsSection {
    #[default]
    Hub,
    Display,
    Graphics,
    Audio,
    Keybindings,
}

impl SettingsSection {
    /// The four navigable sub-page sections shown as cards on the Settings Hub.
    pub const SUBPAGES: [Self; 4] = [
        Self::Display,
        Self::Graphics,
        Self::Audio,
        Self::Keybindings,
    ];

    /// Uppercase section heading shown on Hub cards and sub-page headers.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Hub => "SETTINGS",
            Self::Display => "DISPLAY",
            Self::Graphics => "GRAPHICS QUALITY",
            Self::Audio => "AUDIO",
            Self::Keybindings => "KEYBINDINGS",
        }
    }

    /// Short description of what this section configures.
    pub const fn description(self) -> &'static str {
        match self {
            Self::Hub => "Select a category to configure",
            Self::Display => "Resolution · Window Mode · VSync · FPS · UI Scale",
            Self::Graphics => "Quality Presets · AMD FSR 3.1 Upscaling",
            Self::Audio => "Master Volume · Combat SFX · Mute · Test",
            Self::Keybindings => "Keyboard & Mouse Controls · Conflict Swap",
        }
    }
}

/// Interactive button action inside the sectioned `Esc` Settings menu.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsAction {
    OpenSection(SettingsSection),
    BackToHub,
    GraphicsPreset(GraphicsQuality),
    SetFsr3Mode(Option<Fsr3QualityMode>),
    Resolution(usize),
    SetDisplayMode(DisplayModeChoice),
    SetVsync(bool),
    SetShowFps(bool),
    SetFpsFontSize(FpsFontSize),
    ToggleDropdown(SettingsDropdown),
    SettingsMenuScaleDelta(i8),
    HudUiScaleDelta(i8),
    MasterVolumeDelta(i8),
    SfxVolumeDelta(i8),
    ToggleMute,
    TestAudioSound,
    StartRebind(BindableAction),
    ResetKeybinds,
    ResetAllSettings,
    Resume,
    Quit,
}

/// Identifies an interactive clickable & draggable slider track inside the Settings menu.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsSliderKind {
    SettingsMenuScale,
    HudUiScale,
}

impl SettingsSliderKind {
    /// Returns `(min, max)` bounds for this slider.
    pub const fn range(self) -> (f32, f32) {
        match self {
            Self::SettingsMenuScale => (SETTINGS_MENU_SCALE_MIN, SETTINGS_MENU_SCALE_MAX),
            Self::HudUiScale => (HUD_UI_SCALE_MIN, HUD_UI_SCALE_MAX),
        }
    }

    /// Converts a clamped scale value to normalized `[0.0, 1.0]` track fraction.
    pub fn value_to_norm(self, value: f32) -> f32 {
        let (min, max) = self.range();
        ((value - min) / (max - min)).clamp(0.0, 1.0)
    }

    /// Converts a normalized `[0.0, 1.0]` track fraction into a 1%-quantized scale value.
    pub fn norm_to_value(self, norm: f32) -> f32 {
        let (min, max) = self.range();
        let raw = min + norm.clamp(0.0, 1.0) * (max - min);
        ((raw * 100.0).round() / 100.0).clamp(min, max)
    }
}

/// Active pointer drag state for Display scale sliders so dragging never oscillates while the
/// Settings Menu modal itself live-resizes.
#[derive(Resource, Debug, Default, Clone, Copy)]
pub(super) struct ActiveSliderDrag {
    pub kind: Option<SettingsSliderKind>,
    pub start_norm: f32,
    pub track_width_logical: f32,
}

/// Global state for the sectioned `Esc` Settings menu (open/closed, active hub/sub-page,
/// display/VSync/scales, graphics quality, FSR 3.1 upscaling, hover, and keybind listening state).
#[derive(Resource, Debug, Clone)]
pub struct SettingsMenuState {
    pub open: bool,
    pub active_section: SettingsSection,
    pub graphics_quality: GraphicsQuality,
    pub applied_graphics_quality: Option<GraphicsQuality>,
    pub fsr3_mode: Option<Fsr3QualityMode>,
    pub applied_fsr3_mode: Option<Option<Fsr3QualityMode>>,
    pub selected_resolution: usize,
    pub display_mode: DisplayModeChoice,
    pub vsync: bool,
    pub show_fps: bool,
    pub fps_font_size: FpsFontSize,
    pub settings_menu_scale: f32,
    pub hud_ui_scale: f32,
    pub hovered: Option<SettingsAction>,
    pub open_dropdown: Option<SettingsDropdown>,
    pub listening_for: Option<BindableAction>,
    pub keybind_notice: Option<String>,
    pub(super) rebind_ignore_frame: bool,
    pub(super) rebind_consumed_escape: bool,
    pub(super) suppress_click_frames: u8,
}

impl Default for SettingsMenuState {
    fn default() -> Self {
        Self {
            open: false,
            active_section: SettingsSection::Hub,
            graphics_quality: GraphicsQuality::High,
            applied_graphics_quality: None,
            fsr3_mode: None,
            applied_fsr3_mode: None,
            selected_resolution: 0,
            display_mode: DisplayModeChoice::Windowed,
            vsync: true,
            show_fps: false,
            fps_font_size: FpsFontSize::Medium,
            settings_menu_scale: 1.0,
            hud_ui_scale: 1.0,
            hovered: None,
            open_dropdown: None,
            listening_for: None,
            keybind_notice: None,
            rebind_ignore_frame: false,
            rebind_consumed_escape: false,
            suppress_click_frames: 0,
        }
    }
}

impl SettingsMenuState {
    /// Opens the Settings modal directly onto the Settings Hub landing view.
    pub fn open_hub(&mut self) {
        self.open = true;
        self.active_section = SettingsSection::Hub;
        self.hovered = None;
        self.close_dropdown();
        self.cancel_rebind();
    }

    /// Switches the Settings modal to `section`, clearing transient hover/rebind state.
    pub fn open_section(&mut self, section: SettingsSection) {
        self.active_section = section;
        self.hovered = None;
        self.close_dropdown();
        self.cancel_rebind();
        self.keybind_notice = None;
    }

    /// Begins listening for a new keyboard or mouse binding for `action`.
    pub fn begin_rebind(&mut self, action: BindableAction) {
        self.active_section = SettingsSection::Keybindings;
        self.listening_for = Some(action);
        self.rebind_ignore_frame = true;
        self.keybind_notice = Some(format!(
            "Press key or mouse button for {} (Esc cancels)",
            action.label()
        ));
    }

    /// Cancels any active keybind listening state without leaving Keybindings or closing Settings.
    pub fn cancel_rebind(&mut self) {
        self.listening_for = None;
        self.rebind_ignore_frame = false;
    }

    /// Closes the Settings menu and resets navigation back to the Settings Hub.
    pub fn close(&mut self) {
        self.open = false;
        self.active_section = SettingsSection::Hub;
        self.hovered = None;
        self.close_dropdown();
        self.cancel_rebind();
        self.suppress_click_frames = 0;
    }

    /// Opens `dropdown` with its selected entry highlighted, or closes it if it was open.
    pub fn toggle_dropdown(&mut self, dropdown: SettingsDropdown) {
        if self.open_dropdown == Some(dropdown) {
            self.close_dropdown();
        } else {
            self.open_dropdown = Some(dropdown);
            self.hovered = Some(dropdown.selected(self));
        }
    }

    /// Closes any open dropdown without changing its value.
    pub fn close_dropdown(&mut self) {
        if self.open_dropdown.take().is_some() {
            self.hovered = None;
        }
    }

    /// Moves the highlight `step` entries through the open dropdown, wrapping at both ends.
    pub fn step_dropdown_highlight(&mut self, step: isize) {
        let Some(dropdown) = self.open_dropdown else {
            return;
        };
        let options = dropdown.options();
        let highlighted = self.hovered.unwrap_or_else(|| dropdown.selected(self));
        let current = options
            .iter()
            .position(|&(_, action)| action == highlighted)
            .unwrap_or(0);
        let next = (current as isize + step).rem_euclid(options.len() as isize) as usize;
        self.hovered = Some(options[next].1);
    }

    /// Applies an FPS counter action and closes the dropdown it came from. Returns `true` if the
    /// stored value changed.
    pub fn apply_fps_action(&mut self, action: SettingsAction) -> bool {
        match action {
            SettingsAction::SetShowFps(show) => std::mem::replace(&mut self.show_fps, show) != show,
            SettingsAction::SetFpsFontSize(size) => {
                self.close_dropdown();
                std::mem::replace(&mut self.fps_font_size, size) != size
            }
            _ => false,
        }
    }

    /// Applies the canonical `Esc` navigation state machine:
    /// - Closed -> open Settings Hub
    /// - Listening for rebind -> cancel rebind (stay in Keybindings)
    /// - Dropdown open -> close the dropdown (stay in the section)
    /// - Inside a section sub-page -> return to Settings Hub
    /// - On Settings Hub -> close Settings and resume gameplay
    pub fn handle_escape(&mut self) {
        if !self.open {
            self.open_hub();
        } else if self.listening_for.is_some() {
            self.cancel_rebind();
            self.keybind_notice = Some("Rebind cancelled".to_string());
        } else if self.open_dropdown.is_some() {
            self.close_dropdown();
        } else if self.active_section != SettingsSection::Hub {
            self.open_section(SettingsSection::Hub);
        } else {
            self.close();
        }
    }

    /// Returns the short uppercase label for the currently selected FSR 3.1 mode (`"OFF"` or mode).
    pub fn fsr3_label(&self) -> &'static str {
        self.fsr3_mode.map(|m| m.label()).unwrap_or("OFF")
    }

    /// Sets the desired FSR 3.1 upscaling mode (`None` disables FSR and restores preset AA).
    pub fn set_fsr3_mode(&mut self, mode: Option<Fsr3QualityMode>) {
        self.fsr3_mode = mode;
    }

    /// Returns a live description string for the FSR 3.1 Upscaling section.
    pub fn fsr3_detail_text(&self, supported: bool) -> String {
        if !supported {
            return "FSR 3.1 Unavailable (Requires Vulkan + fsr3 feature) · Using Standard AA"
                .to_string();
        }
        let (w, h, _) = self.current_resolution();
        match self.fsr3_mode {
            Some(mode) => {
                let render = mode.render_resolution(UVec2::new(w, h));
                format!(
                    "FSR 3.1 {} ({:.1}x) · {}×{} → {}×{} · Integrated RCAS · Temporal Shadows",
                    mode.display_name(),
                    mode.upscale_ratio(),
                    render.x,
                    render.y,
                    w,
                    h
                )
            }
            None => format!(
                "Off · Native {w}×{h} · Using {} Preset AA",
                self.graphics_quality.label()
            ),
        }
    }

    /// Returns the `(width, height, label)` tuple for the currently selected resolution preset.
    pub fn current_resolution(&self) -> (u32, u32, &'static str) {
        RESOLUTION_PRESETS
            .get(self.selected_resolution)
            .copied()
            .unwrap_or(RESOLUTION_PRESETS[0])
    }

    /// Applies the currently selected resolution, display mode, and VSync mode to `window`.
    pub fn apply_to_window(&self, window: &mut Window) {
        let (w, h, _) = self.current_resolution();
        match self.display_mode {
            DisplayModeChoice::Windowed => {
                window.mode = WindowMode::Windowed;
                window.resolution.set(w as f32, h as f32);
            }
            DisplayModeChoice::BorderlessFullscreen => {
                window.mode = WindowMode::BorderlessFullscreen(MonitorSelection::Current);
            }
        }
        window.present_mode = if self.vsync {
            PresentMode::AutoVsync
        } else {
            PresentMode::AutoNoVsync
        };
    }

    /// Sets [`Self::settings_menu_scale`] clamped to `0.75..=1.75` (independent of HUD scale).
    pub fn set_settings_menu_scale(&mut self, value: f32) {
        self.settings_menu_scale = clamp_settings_menu_scale(value);
    }

    /// Steps [`Self::settings_menu_scale`] by `delta` (e.g. `±0.05`) rounded to whole percents.
    pub fn step_settings_menu_scale(&mut self, delta: f32) {
        let next = ((self.settings_menu_scale + delta) * 100.0).round() / 100.0;
        self.settings_menu_scale = clamp_settings_menu_scale(next);
    }

    /// Returns [`Self::settings_menu_scale`] as a whole percentage (`75..=175`).
    pub fn settings_menu_scale_percent(&self) -> u32 {
        (clamp_settings_menu_scale(self.settings_menu_scale) * 100.0).round() as u32
    }

    /// Sets [`Self::hud_ui_scale`] clamped to `0.60..=1.60` (independent of Settings Menu scale).
    pub fn set_hud_ui_scale(&mut self, value: f32) {
        self.hud_ui_scale = clamp_hud_ui_scale(value);
    }

    /// Steps [`Self::hud_ui_scale`] by `delta` (e.g. `±0.05`) rounded to whole percents.
    pub fn step_hud_ui_scale(&mut self, delta: f32) {
        let next = ((self.hud_ui_scale + delta) * 100.0).round() / 100.0;
        self.hud_ui_scale = clamp_hud_ui_scale(next);
    }

    /// Returns [`Self::hud_ui_scale`] as a whole percentage (`60..=160`).
    pub fn hud_ui_scale_percent(&self) -> u32 {
        (clamp_hud_ui_scale(self.hud_ui_scale) * 100.0).round() as u32
    }

    /// Applies an interactive [`SettingsSliderKind`] normalized `[0..1]` value without affecting
    /// the other scale slider. Returns `true` if the stored scale value changed.
    pub fn apply_slider_norm(&mut self, kind: SettingsSliderKind, norm: f32) -> bool {
        let target = kind.norm_to_value(norm);
        match kind {
            SettingsSliderKind::SettingsMenuScale => {
                if (self.settings_menu_scale - target).abs() > 1e-4 {
                    self.settings_menu_scale = target;
                    true
                } else {
                    false
                }
            }
            SettingsSliderKind::HudUiScale => {
                if (self.hud_ui_scale - target).abs() > 1e-4 {
                    self.hud_ui_scale = target;
                    true
                } else {
                    false
                }
            }
        }
    }

    /// Applies a fine-step percentage delta for either Display scale slider action independently.
    pub fn apply_scale_action(&mut self, action: SettingsAction) -> bool {
        match action {
            SettingsAction::SettingsMenuScaleDelta(delta_pct) => {
                let prev = self.settings_menu_scale;
                self.step_settings_menu_scale(delta_pct as f32 / 100.0);
                (self.settings_menu_scale - prev).abs() > 1e-4
            }
            SettingsAction::HudUiScaleDelta(delta_pct) => {
                let prev = self.hud_ui_scale;
                self.step_hud_ui_scale(delta_pct as f32 / 100.0);
                (self.hud_ui_scale - prev).abs() > 1e-4
            }
            _ => false,
        }
    }

    /// Resets display, VSync, FPS counter, scale sliders, graphics quality, and FSR 3.1 selections back to defaults.
    pub fn reset_visual_defaults(&mut self, fsr3_supported: bool) {
        self.selected_resolution = 0;
        self.display_mode = DisplayModeChoice::Windowed;
        self.vsync = true;
        self.show_fps = false;
        self.fps_font_size = FpsFontSize::Medium;
        self.settings_menu_scale = 1.0;
        self.hud_ui_scale = 1.0;
        self.graphics_quality = GraphicsQuality::High;
        self.fsr3_mode = if fsr3_supported {
            Some(Fsr3QualityMode::Quality)
        } else {
            None
        };
    }
}

/// Marker for the fullscreen dimmed `Esc` settings menu overlay root.
#[derive(Component)]
pub(super) struct SettingsMenuOverlay;

/// Marker for the centered modal card scaled exclusively by `settings_menu_scale`.
#[derive(Component)]
pub struct SettingsMenuPanel;

/// Marker for the scrollable inner section body inside [`SettingsMenuPanel`].
#[derive(Component)]
pub(super) struct SettingsModalScrollBody;

/// Identifies dynamic layout/bar `Node` slots updated by `sync_settings_menu_ui_and_pause`.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SettingsNodeSlot {
    HubContainer,
    SubpageHeader,
    DisplayContainer,
    GraphicsContainer,
    AudioContainer,
    KeybindsContainer,
    DropdownBackdrop,
    DropdownList(SettingsDropdown),
    SettingsMenuScaleFillBar,
    SettingsMenuScaleThumb,
    HudUiScaleFillBar,
    HudUiScaleThumb,
    MasterVolumeFillBar,
    SfxVolumeFillBar,
}

/// Identifies dynamic `Text` / `TextColor` slots updated by `sync_settings_menu_ui_and_pause`.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SettingsTextSlot {
    StatusBadge,
    DropdownValue(SettingsDropdown),
    SubpageTitle,
    HubSummary(SettingsSection),
    GraphicsDetail,
    Fsr3Detail,
    FooterHint,
    SettingsMenuScaleValue,
    HudUiScaleValue,
    MasterVolumeValue,
    SfxVolumeValue,
    MuteStatus,
    KeybindNotice,
    KeybindValue(BindableAction),
}
