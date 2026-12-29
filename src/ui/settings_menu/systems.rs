use bevy::anti_alias::contrast_adaptive_sharpening::ContrastAdaptiveSharpening;
use bevy::anti_alias::fxaa::Fxaa;
use bevy::anti_alias::taa::TemporalAntiAliasing;
use bevy::app::AppExit;
use bevy::camera::MainPassResolutionOverride;
use bevy::core_pipeline::prepass::DeferredPrepass;
use bevy::ecs::system::SystemParam;
use bevy::input::mouse::{MouseScrollUnit, MouseWheel};
use bevy::light::{
    CascadeShadowConfig, CascadeShadowConfigBuilder, DirectionalLightShadowMap, FogVolume,
    PointLightShadowMap, ShadowFilteringMethod, VolumetricFog,
};
use bevy::pbr::{
    ContactShadows, DefaultOpaqueRendererMethod, ScreenSpaceAmbientOcclusion,
    ScreenSpaceAmbientOcclusionQualityLevel, ScreenSpaceReflections,
};
use bevy::picking::events::{
    PointerClick, PointerDrag, PointerDragEnd, PointerDragStart, PointerOut, PointerOver,
    PointerPress,
};
use bevy::picking::pointer::PointerButton;
use bevy::post_process::bloom::{Bloom, BloomPrefilter};
use bevy::prelude::*;
use bevy::render::camera::{MipBias, TemporalJitter};
use bevy::window::PrimaryWindow;
use tracing::info;

use crate::animation::BossSwordEmberLight;
use crate::arena::{
    AmbientParticleMaterial, ArenaMaterials, BrazierLight, SanctuaryFoliageBatch,
    SanctuaryStoneMaterial, SunbeamMaterial, SunbeamShaft, TrackedAnisotropyImages,
};
use crate::audio::{AudioSettings, TestAudioSoundMessage};
use crate::camera::CameraRig;
use crate::combat::state::BossCutsceneState;
use crate::input::{BindableAction, InputBinding, KeyBindings};
use crate::render::{Fsr3QualityMode, Fsr3Supported, Fsr3Upscaler};
use crate::telemetry::RunConfig;
use crate::vfx::{AmbientBatchKind, AmbientWeatherBatch, BattleDecalBudget};
use bevy::image::ImageSampler;

use super::persistence::{UserSettingsPersistence, persist_runtime_settings};
use super::state::{
    ActiveSliderDrag, DisplayModeChoice, GraphicsQuality, RESOLUTION_PRESETS,
    SETTINGS_MENU_SCALE_MAX, SETTINGS_MENU_SCALE_MIN, SettingsAction, SettingsDropdown,
    SettingsMenuOverlay, SettingsMenuPanel, SettingsMenuState, SettingsModalScrollBody,
    SettingsNodeSlot, SettingsSection, SettingsSliderKind, SettingsTextSlot,
    clamp_settings_menu_scale,
};

/// Resolves initial FSR 3.1 mode (honoring CLI `--fsr3` override, else persisted settings, else
/// `Quality` default on first run with `--features fsr3`) and supports `--inspect-view` shortcuts.
pub(super) fn initialize_default_fsr3_mode(
    fsr3_supported: Option<Res<Fsr3Supported>>,
    config: Option<Res<RunConfig>>,
    persistence: Option<Res<UserSettingsPersistence>>,
    mut menu: ResMut<SettingsMenuState>,
) {
    if let Some(view) = config.as_deref().and_then(|c| c.inspect_view.as_deref()) {
        match view {
            "settings_hub" | "settings" => {
                menu.open = true;
                menu.active_section = SettingsSection::Hub;
            }
            "settings_display" => {
                menu.open = true;
                menu.active_section = SettingsSection::Display;
            }
            "settings_dropdown" => {
                menu.open = true;
                menu.active_section = SettingsSection::Display;
                menu.show_fps = true;
                menu.toggle_dropdown(SettingsDropdown::FpsFontSize);
            }
            "settings_graphics" => {
                menu.open = true;
                menu.active_section = SettingsSection::Graphics;
            }
            "settings_audio" => {
                menu.open = true;
                menu.active_section = SettingsSection::Audio;
            }
            "settings_keybinds" => {
                menu.open = true;
                menu.active_section = SettingsSection::Keybindings;
            }
            _ => {}
        }
    }

    if fsr3_supported.is_none() {
        menu.fsr3_mode = None;
        menu.applied_fsr3_mode = None;
        return;
    }

    let loaded_from_disk = persistence.as_deref().is_some_and(|p| p.loaded_from_disk);
    let desired = match config.as_deref().and_then(|c| c.fsr3_mode.as_deref()) {
        Some(raw) if raw.eq_ignore_ascii_case("off") || raw.eq_ignore_ascii_case("none") => None,
        Some(raw) => Fsr3QualityMode::from_cli_str(raw).or(Some(Fsr3QualityMode::Quality)),
        None if loaded_from_disk => menu.fsr3_mode,
        None => Some(Fsr3QualityMode::Quality),
    };

    menu.fsr3_mode = desired;
    // Leave `applied_fsr3_mode = None` so `apply_graphics_quality_preset` applies it on frame 1.
    menu.applied_fsr3_mode = None;
}

/// Computes the viewport-safe visual scale for [`SettingsMenuPanel`] so the 660 px modal never
/// overflows horizontally off-screen while still honoring `settings_menu_scale` (`0.75..=1.75`).
pub fn compute_effective_settings_menu_scale(desired_scale: f32, viewport_width: f32) -> f32 {
    let clamped = clamp_settings_menu_scale(desired_scale);
    if !viewport_width.is_finite() || viewport_width <= 0.0 {
        return clamped;
    }
    let max_width_scale =
        (viewport_width * 0.94 / 660.0).clamp(SETTINGS_MENU_SCALE_MIN, SETTINGS_MENU_SCALE_MAX);
    clamped.min(max_width_scale)
}

/// Immediately sets a Display scale slider value when clicking anywhere along its track and
/// captures drag origin parameters for smooth, oscillation-free live dragging.
pub(super) fn on_slider_pointer_press(
    ev: On<PointerPress>,
    tracks: Query<(&SettingsSliderKind, &ComputedNode, &UiGlobalTransform)>,
    mut drag: ResMut<ActiveSliderDrag>,
    mut menu: ResMut<SettingsMenuState>,
    audio: Res<AudioSettings>,
    keybinds: Res<KeyBindings>,
    persistence: Option<Res<UserSettingsPersistence>>,
) {
    if !menu.open || ev.button != PointerButton::Primary || menu.listening_for.is_some() {
        return;
    }
    let Ok((&kind, computed, global_tf)) = tracks.get(ev.entity) else {
        return;
    };
    let norm = ev
        .hit
        .position
        .map(|p| (p.x + 0.5).clamp(0.0, 1.0))
        .unwrap_or_else(|| match kind {
            SettingsSliderKind::SettingsMenuScale => kind.value_to_norm(menu.settings_menu_scale),
            SettingsSliderKind::HudUiScale => kind.value_to_norm(menu.hud_ui_scale),
        });
    let visual_scale = global_tf.matrix2.x_axis.length().max(0.25);
    let track_width_logical =
        (computed.size().x * computed.inverse_scale_factor() * visual_scale).max(40.0);
    drag.kind = Some(kind);
    drag.start_norm = norm;
    drag.track_width_logical = track_width_logical;

    if menu.apply_slider_norm(kind, norm) {
        persist_runtime_settings(persistence.as_deref(), &menu, &audio, &keybinds);
    }
}

/// Initializes drag tracking if a pointer drag begins on a scale slider track.
pub(super) fn on_slider_drag_start(
    ev: On<PointerDragStart>,
    tracks: Query<(&SettingsSliderKind, &ComputedNode, &UiGlobalTransform)>,
    mut drag: ResMut<ActiveSliderDrag>,
    menu: Res<SettingsMenuState>,
) {
    if !menu.open || ev.button != PointerButton::Primary || menu.listening_for.is_some() {
        return;
    }
    let Ok((&kind, computed, global_tf)) = tracks.get(ev.entity) else {
        return;
    };
    if drag.kind != Some(kind) || drag.track_width_logical <= 1.0 {
        let visual_scale = global_tf.matrix2.x_axis.length().max(0.25);
        let track_width_logical =
            (computed.size().x * computed.inverse_scale_factor() * visual_scale).max(40.0);
        let current_val = match kind {
            SettingsSliderKind::SettingsMenuScale => menu.settings_menu_scale,
            SettingsSliderKind::HudUiScale => menu.hud_ui_scale,
        };
        drag.kind = Some(kind);
        drag.start_norm = kind.value_to_norm(current_val);
        drag.track_width_logical = track_width_logical;
    }
}

/// Smoothly updates a Display scale slider while dragging horizontally across the track.
pub(super) fn on_slider_drag(
    ev: On<PointerDrag>,
    tracks: Query<&SettingsSliderKind>,
    drag: Res<ActiveSliderDrag>,
    mut menu: ResMut<SettingsMenuState>,
) {
    if !menu.open || ev.button != PointerButton::Primary || menu.listening_for.is_some() {
        return;
    }
    let Ok(&kind) = tracks.get(ev.entity) else {
        return;
    };
    if drag.kind != Some(kind) || drag.track_width_logical <= 1.0 {
        return;
    }
    let norm = (drag.start_norm + ev.distance.x / drag.track_width_logical).clamp(0.0, 1.0);
    menu.apply_slider_norm(kind, norm);
}

/// Completes a scale slider drag and persists the final scale to disk.
pub(super) fn on_slider_drag_end(
    ev: On<PointerDragEnd>,
    tracks: Query<&SettingsSliderKind>,
    mut drag: ResMut<ActiveSliderDrag>,
    menu: Res<SettingsMenuState>,
    audio: Res<AudioSettings>,
    keybinds: Res<KeyBindings>,
    persistence: Option<Res<UserSettingsPersistence>>,
) {
    if ev.button != PointerButton::Primary {
        return;
    }
    if let Ok(&kind) = tracks.get(ev.entity)
        && drag.kind == Some(kind)
    {
        drag.kind = None;
        persist_runtime_settings(persistence.as_deref(), &menu, &audio, &keybinds);
    }
}

/// Applies `settings_menu_scale` exclusively to [`SettingsMenuPanel`] via [`UiTransform`] and
/// clamps `max_height` inside the viewport so the user can never scale controls off-screen.
pub(super) fn sync_settings_menu_scale(
    menu: Res<SettingsMenuState>,
    window_q: Query<&Window, With<PrimaryWindow>>,
    mut panel_q: Query<(&mut UiTransform, &mut Node), With<SettingsMenuPanel>>,
    mut scroll_q: Query<&mut ScrollPosition, With<SettingsModalScrollBody>>,
    mut last_state: Local<Option<(f32, f32, f32)>>,
    mut last_section: Local<Option<SettingsSection>>,
) {
    let (win_w, win_h) = window_q
        .single()
        .map(|w| (w.width(), w.height()))
        .unwrap_or((1280.0, 720.0));

    if *last_section != Some(menu.active_section) {
        if let Ok(mut scroll) = scroll_q.single_mut() {
            scroll.y = 0.0;
        }
        *last_section = Some(menu.active_section);
    }

    let desired = clamp_settings_menu_scale(menu.settings_menu_scale);
    if let Some((prev_s, prev_w, prev_h)) = *last_state
        && (prev_s - desired).abs() < 1e-4
        && (prev_w - win_w).abs() < 0.5
        && (prev_h - win_h).abs() < 0.5
    {
        return;
    }

    let effective_scale = compute_effective_settings_menu_scale(desired, win_w);
    let max_panel_h = ((win_h * 0.92) / effective_scale).max(260.0);

    if let Ok((mut ui_tf, mut node)) = panel_q.single_mut() {
        let next_tf = UiTransform::from_scale(Vec2::splat(effective_scale));
        if *ui_tf != next_tf {
            *ui_tf = next_tf;
        }
        let next_max_h = Val::Px(max_panel_h);
        if node.max_height != next_max_h {
            node.max_height = next_max_h;
        }
    }
    *last_state = Some((desired, win_w, win_h));
}

/// Scrolls the Settings modal's inner section body on mouse wheel input when scaled content
/// exceeds the viewport height.
pub(super) fn scroll_settings_modal_body(
    menu: Res<SettingsMenuState>,
    mut wheel_reader: MessageReader<MouseWheel>,
    mut body_q: Query<(&mut ScrollPosition, &ComputedNode), With<SettingsModalScrollBody>>,
) {
    if !menu.open || menu.open_dropdown.is_some() {
        wheel_reader.clear();
        return;
    }
    let mut delta_y = 0.0_f32;
    for ev in wheel_reader.read() {
        delta_y += match ev.unit {
            MouseScrollUnit::Line => ev.y * 28.0,
            MouseScrollUnit::Pixel => ev.y,
        };
    }
    if delta_y.abs() < 1e-3 {
        return;
    }
    if let Ok((mut scroll, computed)) = body_q.single_mut() {
        let max_scroll = ((computed.content_size().y - computed.size().y).max(0.0))
            * computed.inverse_scale_factor();
        scroll.y = (scroll.y - delta_y).clamp(0.0, max_scroll);
    }
}

/// Highlights a settings menu button on pointer hover.
pub(super) fn on_settings_button_over(
    ev: On<PointerOver>,
    actions: Query<&SettingsAction>,
    mut menu: ResMut<SettingsMenuState>,
) {
    if menu.open
        && let Ok(action) = actions.get(ev.entity)
        && menu.hovered != Some(*action)
    {
        menu.hovered = Some(*action);
    }
}

/// Clears button hover highlight when pointer leaves.
pub(super) fn on_settings_button_out(
    ev: On<PointerOut>,
    actions: Query<&SettingsAction>,
    mut menu: ResMut<SettingsMenuState>,
) {
    if let Ok(action) = actions.get(ev.entity)
        && menu.hovered == Some(*action)
    {
        menu.hovered = None;
    }
}

/// Bundled resources & writers mutated by [`on_settings_button_click`].
#[derive(SystemParam)]
pub(super) struct SettingsClickParams<'w, 's> {
    menu: ResMut<'w, SettingsMenuState>,
    audio: ResMut<'w, AudioSettings>,
    keybinds: ResMut<'w, KeyBindings>,
    fsr3_supported: Option<Res<'w, Fsr3Supported>>,
    persistence: Option<Res<'w, UserSettingsPersistence>>,
    window_q: Query<'w, 's, &'static mut Window, With<PrimaryWindow>>,
    test_sound: MessageWriter<'w, TestAudioSoundMessage>,
    exit: MessageWriter<'w, AppExit>,
}

/// Handles clicks on Hub section cards, Back navigation, Display/VSync controls, Graphics presets,
/// FSR 3.1 upscaling, Audio controls, Keybinds, Reset, Resume, and Quit — auto-saving on change.
pub(super) fn on_settings_button_click(
    ev: On<PointerClick>,
    actions: Query<&SettingsAction>,
    mut p: SettingsClickParams,
) {
    if !p.menu.open || ev.button != PointerButton::Primary {
        return;
    }
    if p.menu.suppress_click_frames > 0 {
        p.menu.suppress_click_frames = 0;
        return;
    }
    if p.menu.listening_for.is_some() {
        return;
    }
    let Ok(action) = actions.get(ev.entity) else {
        return;
    };

    let mut changed = false;

    match *action {
        SettingsAction::OpenSection(section) => {
            p.menu.open_section(section);
        }
        SettingsAction::BackToHub => {
            p.menu.open_section(SettingsSection::Hub);
        }
        SettingsAction::GraphicsPreset(quality) => {
            p.menu.graphics_quality = quality;
            changed = true;
            info!(
                target: "ashbound::startup",
                preset = quality.label(),
                "Selected graphics quality preset from Settings menu"
            );
        }
        SettingsAction::SetFsr3Mode(mode) => {
            p.menu.set_fsr3_mode(mode);
            changed = true;
            info!(
                target: "ashbound::camera",
                fsr3_mode = p.menu.fsr3_label(),
                "Selected FSR 3.1 upscaling mode from Settings menu"
            );
        }
        SettingsAction::Resolution(idx) => {
            if idx < RESOLUTION_PRESETS.len() {
                p.menu.selected_resolution = idx;
                p.menu.display_mode = DisplayModeChoice::Windowed;
                if let Ok(mut window) = p.window_q.single_mut() {
                    p.menu.apply_to_window(&mut window);
                }
                changed = true;
                let (w, h, _) = p.menu.current_resolution();
                info!(
                    target: "ashbound::startup",
                    width = w,
                    height = h,
                    mode = p.menu.display_mode.label(),
                    "Applied window resolution from Settings menu"
                );
            }
        }
        SettingsAction::SetDisplayMode(mode) => {
            p.menu.display_mode = mode;
            if let Ok(mut window) = p.window_q.single_mut() {
                p.menu.apply_to_window(&mut window);
            }
            changed = true;
            let (w, h, _) = p.menu.current_resolution();
            info!(
                target: "ashbound::startup",
                width = w,
                height = h,
                mode = p.menu.display_mode.label(),
                "Updated display mode from Settings menu"
            );
        }
        SettingsAction::SetVsync(enabled) => {
            p.menu.vsync = enabled;
            if let Ok(mut window) = p.window_q.single_mut() {
                p.menu.apply_to_window(&mut window);
            }
            changed = true;
            info!(
                target: "ashbound::startup",
                vsync = enabled,
                "Updated VSync setting from Settings menu"
            );
        }
        SettingsAction::SetShowFps(_) | SettingsAction::SetFpsFontSize(_) => {
            changed = p.menu.apply_fps_action(*action);
        }
        SettingsAction::ToggleDropdown(dropdown) => {
            p.menu.toggle_dropdown(dropdown);
        }
        SettingsAction::SettingsMenuScaleDelta(_) | SettingsAction::HudUiScaleDelta(_) => {
            changed = p.menu.apply_scale_action(*action);
        }
        SettingsAction::MasterVolumeDelta(delta_pct) => {
            p.audio.step_master(delta_pct as f32 / 100.0);
            changed = true;
        }
        SettingsAction::SfxVolumeDelta(delta_pct) => {
            p.audio.step_sfx(delta_pct as f32 / 100.0);
            changed = true;
        }
        SettingsAction::ToggleMute => {
            p.audio.muted = !p.audio.muted;
            changed = true;
        }
        SettingsAction::TestAudioSound => {
            p.test_sound.write(TestAudioSoundMessage);
        }
        SettingsAction::StartRebind(bind_action) => {
            p.menu.begin_rebind(bind_action);
        }
        SettingsAction::ResetKeybinds => {
            p.menu.cancel_rebind();
            p.keybinds.reset_to_defaults();
            p.menu.keybind_notice = Some("Keybinds reset to defaults".to_string());
            changed = true;
        }
        SettingsAction::ResetAllSettings => {
            p.menu.cancel_rebind();
            p.menu.reset_visual_defaults(p.fsr3_supported.is_some());
            *p.audio = AudioSettings::default();
            p.keybinds.reset_to_defaults();
            if let Ok(mut window) = p.window_q.single_mut() {
                p.menu.apply_to_window(&mut window);
            }
            changed = true;
            info!(
                target: "ashbound::startup",
                "Reset all settings to defaults from Settings Hub"
            );
        }
        SettingsAction::Resume => {
            p.menu.close();
        }
        SettingsAction::Quit => {
            p.exit.write(AppExit::Success);
        }
    }

    if changed {
        persist_runtime_settings(p.persistence.as_deref(), &p.menu, &p.audio, &p.keybinds);
    }
}

/// Captures the next keyboard key or mouse button press while a keybind slot is actively
/// listening. Pressing `Escape` cancels rebinding without leaving Keybindings or closing Settings.
pub fn capture_rebind_input(
    keys: Res<ButtonInput<KeyCode>>,
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    mut menu: ResMut<SettingsMenuState>,
    mut keybinds: ResMut<KeyBindings>,
    audio: Option<Res<AudioSettings>>,
    persistence: Option<Res<UserSettingsPersistence>>,
) {
    if menu.suppress_click_frames > 0 && !mouse_buttons.pressed(MouseButton::Left) {
        menu.suppress_click_frames -= 1;
    }

    if !menu.open {
        if menu.listening_for.is_some() {
            menu.cancel_rebind();
        }
        return;
    }

    let Some(action) = menu.listening_for else {
        return;
    };

    if menu.rebind_ignore_frame {
        menu.rebind_ignore_frame = false;
        return;
    }

    if keys.just_pressed(KeyCode::Escape) {
        menu.cancel_rebind();
        menu.rebind_consumed_escape = true;
        menu.keybind_notice = Some("Rebind cancelled".to_string());
        return;
    }

    if let Some(code) = keys
        .get_just_pressed()
        .copied()
        .find(|&code| code != KeyCode::Escape)
    {
        if apply_captured_rebind(action, InputBinding::Key(code), &mut menu, &mut keybinds) {
            let audio_val = audio.as_deref().copied().unwrap_or_default();
            persist_runtime_settings(persistence.as_deref(), &menu, &audio_val, &keybinds);
        }
        return;
    }

    const BINDABLE_MOUSE_BUTTONS: [MouseButton; 5] = [
        MouseButton::Left,
        MouseButton::Right,
        MouseButton::Middle,
        MouseButton::Back,
        MouseButton::Forward,
    ];
    if let Some(btn) = BINDABLE_MOUSE_BUTTONS
        .into_iter()
        .find(|&btn| mouse_buttons.just_pressed(btn))
    {
        if apply_captured_rebind(action, InputBinding::Mouse(btn), &mut menu, &mut keybinds) {
            let audio_val = audio.as_deref().copied().unwrap_or_default();
            persist_runtime_settings(persistence.as_deref(), &menu, &audio_val, &keybinds);
        }
        menu.suppress_click_frames = 2;
    }
}

/// Applies a newly captured key or mouse binding and formats feedback for the Keybinds header.
fn apply_captured_rebind(
    action: BindableAction,
    binding: InputBinding,
    menu: &mut SettingsMenuState,
    keybinds: &mut KeyBindings,
) -> bool {
    menu.cancel_rebind();
    if let Ok(swapped) = keybinds.set(action, binding) {
        menu.keybind_notice = Some(match swapped {
            Some(other) => format!(
                "{} -> {} (swapped with {})",
                action.label(),
                binding.label(),
                other.label()
            ),
            None => format!("{} -> {}", action.label(), binding.label()),
        });
        return true;
    }
    false
}

/// Handles `Esc` press navigation: cancels active rebind, backs out from any section sub-page
/// to the Settings Hub, or opens/closes the Settings Hub (disabled during automated smoke runs).
pub fn toggle_settings_menu_on_escape(
    config: Option<Res<RunConfig>>,
    cutscene: Option<Res<BossCutsceneState>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut menu: ResMut<SettingsMenuState>,
) {
    if menu.rebind_consumed_escape {
        menu.rebind_consumed_escape = false;
        return;
    }
    if config.is_some_and(|c| c.smoke_frames.is_some() || c.headless) {
        return;
    }
    if cutscene.as_deref().is_some_and(|c| c.active) {
        if menu.open {
            menu.close();
        }
        return;
    }
    if keys.just_pressed(KeyCode::Escape) {
        menu.handle_escape();
        info!(
            target: "ashbound::input",
            open = menu.open,
            section = menu.active_section.title(),
            "Handled Esc in Settings menu"
        );
    }
}

/// Allows keyboard navigation inside sub-pages (`Up`/`Down` for Resolution in Display,
/// `Left`/`Right` for Quality in Graphics, `Left`/`Right` for Master Volume & `Up`/`Down` for
/// SFX Volume in Audio), auto-saving immediately on change.
pub(super) fn handle_settings_keyboard_navigation(
    keys: Res<ButtonInput<KeyCode>>,
    mut menu: ResMut<SettingsMenuState>,
    mut audio: ResMut<AudioSettings>,
    keybinds: Res<KeyBindings>,
    persistence: Option<Res<UserSettingsPersistence>>,
    mut window_q: Query<&mut Window, With<PrimaryWindow>>,
) {
    if !menu.open || menu.listening_for.is_some() {
        return;
    }

    if menu.open_dropdown.is_some() {
        if keys.any_just_pressed([KeyCode::ArrowUp, KeyCode::KeyW]) {
            menu.step_dropdown_highlight(-1);
        } else if keys.any_just_pressed([KeyCode::ArrowDown, KeyCode::KeyS]) {
            menu.step_dropdown_highlight(1);
        } else if keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter])
            && let Some(action) = menu.hovered
            && menu.apply_fps_action(action)
        {
            persist_runtime_settings(persistence.as_deref(), &menu, &audio, &keybinds);
        }
        return;
    }

    let mut changed = false;

    match menu.active_section {
        SettingsSection::Display => {
            let len = RESOLUTION_PRESETS.len();
            let mut res_changed = false;
            if keys.just_pressed(KeyCode::ArrowUp) || keys.just_pressed(KeyCode::KeyW) {
                menu.selected_resolution = (menu.selected_resolution + len - 1) % len;
                menu.display_mode = DisplayModeChoice::Windowed;
                res_changed = true;
            } else if keys.just_pressed(KeyCode::ArrowDown) || keys.just_pressed(KeyCode::KeyS) {
                menu.selected_resolution = (menu.selected_resolution + 1) % len;
                menu.display_mode = DisplayModeChoice::Windowed;
                res_changed = true;
            }

            if res_changed {
                if let Ok(mut window) = window_q.single_mut() {
                    menu.apply_to_window(&mut window);
                }
                changed = true;
            }

            let shift_held = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
            if keys.just_pressed(KeyCode::BracketLeft) {
                changed |= menu.apply_scale_action(SettingsAction::SettingsMenuScaleDelta(-5));
            } else if keys.just_pressed(KeyCode::BracketRight) {
                changed |= menu.apply_scale_action(SettingsAction::SettingsMenuScaleDelta(5));
            } else if keys.just_pressed(KeyCode::ArrowLeft) || keys.just_pressed(KeyCode::KeyA) {
                let act = if shift_held {
                    SettingsAction::SettingsMenuScaleDelta(-5)
                } else {
                    SettingsAction::HudUiScaleDelta(-5)
                };
                changed |= menu.apply_scale_action(act);
            } else if keys.just_pressed(KeyCode::ArrowRight) || keys.just_pressed(KeyCode::KeyD) {
                let act = if shift_held {
                    SettingsAction::SettingsMenuScaleDelta(5)
                } else {
                    SettingsAction::HudUiScaleDelta(5)
                };
                changed |= menu.apply_scale_action(act);
            }
        }
        SettingsSection::Graphics => {
            let q_idx = GraphicsQuality::ALL
                .iter()
                .position(|&q| q == menu.graphics_quality)
                .unwrap_or(2);
            if keys.just_pressed(KeyCode::ArrowLeft) || keys.just_pressed(KeyCode::KeyA) {
                let next = GraphicsQuality::ALL[q_idx.saturating_sub(1)];
                if next != menu.graphics_quality {
                    menu.graphics_quality = next;
                    changed = true;
                }
            } else if keys.just_pressed(KeyCode::ArrowRight) || keys.just_pressed(KeyCode::KeyD) {
                let next = GraphicsQuality::ALL[(q_idx + 1).min(GraphicsQuality::ALL.len() - 1)];
                if next != menu.graphics_quality {
                    menu.graphics_quality = next;
                    changed = true;
                }
            }
        }
        SettingsSection::Audio => {
            if keys.just_pressed(KeyCode::ArrowLeft) || keys.just_pressed(KeyCode::KeyA) {
                audio.step_master(-0.10);
                changed = true;
            } else if keys.just_pressed(KeyCode::ArrowRight) || keys.just_pressed(KeyCode::KeyD) {
                audio.step_master(0.10);
                changed = true;
            } else if keys.just_pressed(KeyCode::ArrowDown) || keys.just_pressed(KeyCode::KeyS) {
                audio.step_sfx(-0.10);
                changed = true;
            } else if keys.just_pressed(KeyCode::ArrowUp) || keys.just_pressed(KeyCode::KeyW) {
                audio.step_sfx(0.10);
                changed = true;
            } else if keys.just_pressed(KeyCode::KeyM) {
                audio.muted = !audio.muted;
                changed = true;
            }
        }
        SettingsSection::Hub | SettingsSection::Keybindings => {}
    }

    if changed {
        persist_runtime_settings(persistence.as_deref(), &menu, &audio, &keybinds);
    }
}

type BrazierLightQuery<'w, 's> =
    Query<'w, 's, &'static mut PointLight, (With<BrazierLight>, Without<BossSwordEmberLight>)>;
type SwordEmberLightQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut PointLight, &'static mut Visibility),
    (
        With<BossSwordEmberLight>,
        Without<BrazierLight>,
        Without<AmbientWeatherBatch>,
        Without<SanctuaryFoliageBatch>,
        Without<SunbeamShaft>,
    ),
>;
type AmbientBatchVisQuery<'w, 's> = Query<
    'w,
    's,
    (&'static AmbientWeatherBatch, &'static mut Visibility),
    (
        Without<BossSwordEmberLight>,
        Without<SanctuaryFoliageBatch>,
        Without<SunbeamShaft>,
    ),
>;
type FoliageVisQuery<'w, 's> = Query<
    'w,
    's,
    (&'static SanctuaryFoliageBatch, &'static mut Visibility),
    (
        Without<BossSwordEmberLight>,
        Without<AmbientWeatherBatch>,
        Without<SunbeamShaft>,
    ),
>;
type SunbeamVisQuery<'w, 's> = Query<
    'w,
    's,
    (&'static SunbeamShaft, &'static mut Visibility),
    (
        Without<BossSwordEmberLight>,
        Without<AmbientWeatherBatch>,
        Without<SanctuaryFoliageBatch>,
    ),
>;

/// Bundled scene resources and queries updated when applying a [`GraphicsQuality`] preset.
#[derive(SystemParam)]
pub(super) struct GraphicsPresetTargets<'w, 's> {
    shadow_map: Option<ResMut<'w, DirectionalLightShadowMap>>,
    point_shadow_map: Option<ResMut<'w, PointLightShadowMap>>,
    opaque_method: Option<ResMut<'w, DefaultOpaqueRendererMethod>>,
    arena_mats: Option<Res<'w, ArenaMaterials>>,
    tracked_aniso: Option<Res<'w, TrackedAnisotropyImages>>,
    decal_budget: Option<ResMut<'w, BattleDecalBudget>>,
    images: ResMut<'w, Assets<Image>>,
    stone_materials: ResMut<'w, Assets<SanctuaryStoneMaterial>>,
    sunbeam_materials: ResMut<'w, Assets<SunbeamMaterial>>,
    ambient_materials: ResMut<'w, Assets<AmbientParticleMaterial>>,
    cam_q: Query<'w, 's, Entity, With<CameraRig>>,
    sun_cascades: Query<'w, 's, &'static mut CascadeShadowConfig, With<DirectionalLight>>,
    brazier_lights: BrazierLightQuery<'w, 's>,
    sword_lights: SwordEmberLightQuery<'w, 's>,
    fog_vols: Query<'w, 's, &'static mut FogVolume>,
    ambient_batches: AmbientBatchVisQuery<'w, 's>,
    foliage_batches: FoliageVisQuery<'w, 's>,
    sunbeams: SunbeamVisQuery<'w, 's>,
}

/// Applies the selected [`GraphicsQuality`] preset and [`Fsr3QualityMode`] live to the camera
/// post-processing stack, directional & brazier shadows, volumetric fog, and floor parallax.
pub(super) fn apply_graphics_quality_preset(
    mut commands: Commands,
    mut menu: ResMut<SettingsMenuState>,
    fsr3_supported: Option<Res<Fsr3Supported>>,
    mut targets: GraphicsPresetTargets,
) {
    if fsr3_supported.is_none() && menu.fsr3_mode.is_some() {
        menu.fsr3_mode = None;
    }

    let quality_changed = menu.applied_graphics_quality != Some(menu.graphics_quality);
    let fsr3_changed = menu.applied_fsr3_mode != Some(menu.fsr3_mode);
    if !quality_changed && !fsr3_changed {
        return;
    }

    let quality = menu.graphics_quality;
    let fsr3_mode = menu.fsr3_mode;
    menu.applied_graphics_quality = Some(quality);
    menu.applied_fsr3_mode = Some(fsr3_mode);

    if quality_changed {
        if let Some(ref mut sm) = targets.shadow_map {
            sm.size = quality.shadow_map_size();
        }
        if let Some(ref mut psm) = targets.point_shadow_map {
            psm.size = quality.point_shadow_map_size();
        }
        let target_cascades = CascadeShadowConfigBuilder {
            num_cascades: quality.directional_cascade_count(),
            minimum_distance: 0.2,
            maximum_distance: quality.directional_shadow_max_distance(),
            first_cascade_far_bound: 7.5,
            ..default()
        }
        .build();
        for mut cfg in &mut targets.sun_cascades {
            *cfg = target_cascades.clone();
        }
        if let Some(ref mut method) = targets.opaque_method {
            if quality.deferred_enabled() {
                method.set_to_deferred();
            } else {
                method.set_to_forward();
            }
        }

        let max_brazier_shadows = quality.max_shadowed_braziers();
        for (idx, mut light) in targets.brazier_lights.iter_mut().enumerate() {
            light.shadow_maps_enabled = idx < max_brazier_shadows;
        }
        let sword_light_vis = if quality.boss_sword_light_enabled() {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        let sword_light_shadows = quality.boss_sword_light_shadows();
        for (mut light, mut vis) in &mut targets.sword_lights {
            *vis = sword_light_vis;
            light.shadow_maps_enabled = sword_light_shadows;
        }

        let fog_density = match quality {
            GraphicsQuality::Low | GraphicsQuality::Medium | GraphicsQuality::High => 0.0,
            GraphicsQuality::Ultra => 0.0085,
        };
        for mut fv in &mut targets.fog_vols {
            fv.density_factor = fog_density;
        }

        // Scale GPU-batched ambient weather (ash, brazier embers, ground mist, drizzle) in O(1)
        let weather_tier = quality.ambient_weather_tier();
        for (batch, mut vis) in &mut targets.ambient_batches {
            let (show, max_tier) = match batch.kind {
                AmbientBatchKind::Ash => (
                    true,
                    match weather_tier {
                        0 => 0.0,
                        1 => 1.0,
                        _ => 2.0,
                    },
                ),
                AmbientBatchKind::BrazierEmbers => (true, 2.0),
                AmbientBatchKind::GroundMist => match weather_tier {
                    0 => (false, -1.0),
                    1 => (true, 0.0),
                    _ => (true, 1.0),
                },
                AmbientBatchKind::Drizzle => match weather_tier {
                    0 | 1 => (false, -1.0),
                    2 => (true, 1.0),
                    _ => (true, 2.0),
                },
            };
            *vis = if show {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
            if let Some(mut mat) = targets.ambient_materials.get_mut(&batch.material) {
                mat.uniform.params.y = max_tier;
            }
        }

        // Scale batched foliage & tattered banners cleanly by tier
        let foliage_tier = quality.foliage_max_tier();
        for (batch, mut vis) in &mut targets.foliage_batches {
            let show = foliage_tier.is_some_and(|max_t| batch.detail_tier <= max_t);
            *vis = if show {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
        }

        // Scale sculpted North Apse volumetric sunbeam shafts (`Low` disables completely)
        let shaft_scale = quality.sunbeam_intensity_scale();
        for (shaft, mut vis) in &mut targets.sunbeams {
            if shaft_scale <= 0.001 {
                *vis = Visibility::Hidden;
            } else {
                *vis = Visibility::Inherited;
                if let Some(mut mat) = targets.sunbeam_materials.get_mut(&shaft.material) {
                    mat.uniform.color.w = shaft.base_intensity * shaft_scale;
                }
            }
        }

        // Scale persistent battle decal pool budget
        if let Some(ref mut budget) = targets.decal_budget {
            budget.max_active = quality.max_battle_decals();
        }

        // Scale texture sampler anisotropic filtering (`1x` Low, `4x` Medium, `8x` High/Ultra)
        let target_af = quality.anisotropy_clamp();
        if let Some(tracked) = targets.tracked_aniso.as_deref() {
            for handle in &tracked.handles {
                let needs_af = targets.images.get(handle).is_some_and(|img| {
                    matches!(
                        &img.sampler,
                        ImageSampler::Descriptor(d) if d.anisotropy_clamp != target_af
                    )
                });
                if needs_af
                    && let Some(mut img) = targets.images.get_mut(handle)
                    && let ImageSampler::Descriptor(ref mut d) = img.sampler
                {
                    d.anisotropy_clamp = target_af;
                }
            }
        }

        if let Some(mats) = targets.arena_mats {
            let ripple = quality.puddle_ripple_strength();
            let micro = quality.micro_normal_strength();
            let contact_ao = quality.contact_ao_strength();
            if let Some(mut floor_mat) = targets.stone_materials.get_mut(&mats.floor) {
                floor_mat.base.parallax_depth_scale = quality.parallax_depth_scale();
                floor_mat.base.parallax_mapping_method = quality.parallax_method();
                floor_mat.extension.params.flags_and_macro.x = quality.stone_macro_strength();
                floor_mat.extension.params.flags_and_macro.y = quality.puddle_strength();
                floor_mat.extension.params.detail_and_ripples.x = ripple;
                floor_mat.extension.params.detail_and_ripples.y = micro;
                floor_mat.extension.params.detail_and_ripples.z = contact_ao;
            }
            for h in [&mats.pillar, &mats.dark_stone] {
                if let Some(mut stone_mat) = targets.stone_materials.get_mut(h) {
                    stone_mat.extension.params.flags_and_macro.x = quality.stone_macro_strength();
                    stone_mat.extension.params.detail_and_ripples.y = micro * 0.85;
                    stone_mat.extension.params.detail_and_ripples.z = contact_ao * 0.85;
                }
            }
        }
    }

    if let Ok(cam_e) = targets.cam_q.single() {
        let mut ecmd = commands.entity(cam_e);

        if quality.deferred_enabled() {
            ecmd.insert(DeferredPrepass);
        } else {
            ecmd.remove::<DeferredPrepass>();
        }
        if let Some(ssr) = quality.ssr_settings() {
            ecmd.insert(ssr);
        } else {
            ecmd.remove::<ScreenSpaceReflections>();
        }

        match quality {
            GraphicsQuality::Low => {
                ecmd.remove::<(
                    ScreenSpaceAmbientOcclusion,
                    ContactShadows,
                    VolumetricFog,
                    Bloom,
                )>();
            }
            GraphicsQuality::Medium => {
                ecmd.remove::<(ScreenSpaceAmbientOcclusion, ContactShadows, VolumetricFog)>();
                ecmd.insert(Bloom {
                    intensity: 0.06,
                    low_frequency_boost: 0.40,
                    prefilter: BloomPrefilter {
                        threshold: 1.15,
                        threshold_softness: 0.45,
                    },
                    ..Bloom::NATURAL
                });
            }
            GraphicsQuality::High => {
                ecmd.remove::<(ContactShadows, VolumetricFog)>();
                ecmd.insert((
                    ScreenSpaceAmbientOcclusion {
                        quality_level: ScreenSpaceAmbientOcclusionQualityLevel::Low,
                        radius: 0.80,
                        constant_object_thickness: 0.28,
                    },
                    Bloom {
                        intensity: 0.075,
                        low_frequency_boost: 0.45,
                        low_frequency_boost_curvature: 0.85,
                        prefilter: BloomPrefilter {
                            threshold: 1.15,
                            threshold_softness: 0.45,
                        },
                        ..Bloom::NATURAL
                    },
                ));
            }
            GraphicsQuality::Ultra => {
                ecmd.insert((
                    ScreenSpaceAmbientOcclusion {
                        quality_level: ScreenSpaceAmbientOcclusionQualityLevel::Medium,
                        radius: 0.90,
                        constant_object_thickness: 0.28,
                    },
                    ContactShadows {
                        linear_steps: 8,
                        thickness: 0.08,
                        length: 0.36,
                    },
                    VolumetricFog {
                        ambient_color: Color::srgb(0.14, 0.19, 0.30),
                        ambient_intensity: 0.022,
                        step_count: 24,
                        jitter: 0.5,
                    },
                    Bloom {
                        intensity: 0.09,
                        low_frequency_boost: 0.52,
                        low_frequency_boost_curvature: 0.88,
                        prefilter: BloomPrefilter {
                            threshold: 1.15,
                            threshold_softness: 0.45,
                        },
                        ..Bloom::NATURAL
                    },
                ));
            }
        }

        if let Some(mode) = fsr3_mode {
            let sharpness = match quality {
                GraphicsQuality::Low => 0.35,
                GraphicsQuality::Medium | GraphicsQuality::High => 0.45,
                GraphicsQuality::Ultra => 0.55,
            };
            let shadow_filter = match quality {
                GraphicsQuality::Ultra => ShadowFilteringMethod::Gaussian,
                _ => ShadowFilteringMethod::Hardware2x2,
            };
            ecmd.remove::<(TemporalAntiAliasing, Fxaa, ContrastAdaptiveSharpening)>();
            ecmd.insert((
                Fsr3Upscaler {
                    quality: mode,
                    sharpness,
                    enable_rcas: true,
                    reset: true,
                },
                shadow_filter,
            ));
        } else {
            ecmd.remove::<(
                Fsr3Upscaler,
                MainPassResolutionOverride,
                TemporalJitter,
                MipBias,
            )>();
            match quality {
                GraphicsQuality::Low => {
                    ecmd.remove::<(TemporalAntiAliasing, ContrastAdaptiveSharpening)>();
                    ecmd.insert((Fxaa::default(), ShadowFilteringMethod::Hardware2x2));
                }
                GraphicsQuality::Medium => {
                    ecmd.remove::<(Fxaa, ContrastAdaptiveSharpening)>();
                    ecmd.insert((
                        TemporalAntiAliasing::default(),
                        ShadowFilteringMethod::Hardware2x2,
                    ));
                }
                GraphicsQuality::High => {
                    ecmd.remove::<Fxaa>();
                    ecmd.insert((
                        TemporalAntiAliasing::default(),
                        ContrastAdaptiveSharpening {
                            enabled: true,
                            sharpening_strength: 0.45,
                            denoise: false,
                        },
                        ShadowFilteringMethod::Gaussian,
                    ));
                }
                GraphicsQuality::Ultra => {
                    ecmd.remove::<Fxaa>();
                    ecmd.insert((
                        TemporalAntiAliasing::default(),
                        ContrastAdaptiveSharpening {
                            enabled: true,
                            sharpening_strength: 0.55,
                            denoise: false,
                        },
                        ShadowFilteringMethod::Gaussian,
                    ));
                }
            }
        }
    }

    info!(
        target: "ashbound::startup",
        preset = quality.label(),
        fsr3_mode = menu.fsr3_label(),
        shadow_map = quality.shadow_map_size(),
        shadowed_braziers = quality.max_shadowed_braziers(),
        "Applied live graphics & FSR 3.1 settings"
    );
}

/// Bundled UI queries mutated by [`sync_settings_menu_ui_and_pause`].
#[derive(SystemParam)]
pub(super) struct SettingsUiSyncParams<'w, 's> {
    cutscene: Option<Res<'w, BossCutsceneState>>,
    overlay_q: Query<'w, 's, &'static mut Visibility, With<SettingsMenuOverlay>>,
    nodes_q: Query<'w, 's, (&'static SettingsNodeSlot, &'static mut Node)>,
    texts_q: Query<
        'w,
        's,
        (
            &'static SettingsTextSlot,
            &'static mut Text,
            &'static mut TextColor,
        ),
    >,
    buttons_q: Query<
        'w,
        's,
        (
            &'static SettingsAction,
            &'static mut BackgroundColor,
            &'static mut BorderColor,
        ),
    >,
}

/// Synchronizes overlay visibility, active section container, Hub live summaries, audio bars,
/// keybind labels, active/hover button styling, and virtual-time pause — mutating UI nodes only
/// when settings actually change.
pub(super) fn sync_settings_menu_ui_and_pause(
    menu: Res<SettingsMenuState>,
    audio: Res<AudioSettings>,
    keybinds: Res<KeyBindings>,
    fsr3_supported: Option<Res<Fsr3Supported>>,
    mut virtual_time: ResMut<Time<Virtual>>,
    mut ui: SettingsUiSyncParams,
    mut initialized: Local<bool>,
) {
    let cutscene_active = ui.cutscene.as_deref().is_some_and(|c| c.active);
    let show_menu = menu.open && !cutscene_active;

    if show_menu && !virtual_time.is_paused() {
        virtual_time.pause();
    } else if !show_menu && virtual_time.is_paused() {
        virtual_time.unpause();
    }

    if let Ok(mut vis) = ui.overlay_q.single_mut() {
        let target_vis = if show_menu {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
        if *vis != target_vis {
            *vis = target_vis;
        }
    }

    if !show_menu {
        return;
    }

    if *initialized && !menu.is_changed() && !keybinds.is_changed() && !audio.is_changed() {
        return;
    }
    *initialized = true;

    let master_pct = audio.master_percent();
    let sfx_pct = audio.sfx_percent();
    for (slot, mut node) in &mut ui.nodes_q {
        match *slot {
            SettingsNodeSlot::HubContainer => {
                let target = if menu.active_section == SettingsSection::Hub {
                    Display::Flex
                } else {
                    Display::None
                };
                if node.display != target {
                    node.display = target;
                }
            }
            SettingsNodeSlot::SubpageHeader => {
                let target = if menu.active_section != SettingsSection::Hub {
                    Display::Flex
                } else {
                    Display::None
                };
                if node.display != target {
                    node.display = target;
                }
            }
            SettingsNodeSlot::DisplayContainer => {
                let target = if menu.active_section == SettingsSection::Display {
                    Display::Flex
                } else {
                    Display::None
                };
                if node.display != target {
                    node.display = target;
                }
            }
            SettingsNodeSlot::GraphicsContainer => {
                let target = if menu.active_section == SettingsSection::Graphics {
                    Display::Flex
                } else {
                    Display::None
                };
                if node.display != target {
                    node.display = target;
                }
            }
            SettingsNodeSlot::AudioContainer => {
                let target = if menu.active_section == SettingsSection::Audio {
                    Display::Flex
                } else {
                    Display::None
                };
                if node.display != target {
                    node.display = target;
                }
            }
            SettingsNodeSlot::KeybindsContainer => {
                let target = if menu.active_section == SettingsSection::Keybindings {
                    Display::Flex
                } else {
                    Display::None
                };
                if node.display != target {
                    node.display = target;
                }
            }
            SettingsNodeSlot::DropdownBackdrop | SettingsNodeSlot::DropdownList(_) => {
                let shown = match *slot {
                    SettingsNodeSlot::DropdownList(dropdown) => {
                        menu.open_dropdown == Some(dropdown)
                    }
                    _ => menu.open_dropdown.is_some(),
                };
                let target = if shown { Display::Flex } else { Display::None };
                if node.display != target {
                    node.display = target;
                }
            }
            SettingsNodeSlot::SettingsMenuScaleFillBar => {
                let pct = SettingsSliderKind::SettingsMenuScale
                    .value_to_norm(menu.settings_menu_scale)
                    * 100.0;
                let target = Val::Percent(pct);
                if node.width != target {
                    node.width = target;
                }
            }
            SettingsNodeSlot::SettingsMenuScaleThumb => {
                let pct = SettingsSliderKind::SettingsMenuScale
                    .value_to_norm(menu.settings_menu_scale)
                    * 100.0;
                let target = Val::Percent(pct);
                if node.left != target {
                    node.left = target;
                }
            }
            SettingsNodeSlot::HudUiScaleFillBar => {
                let pct = SettingsSliderKind::HudUiScale.value_to_norm(menu.hud_ui_scale) * 100.0;
                let target = Val::Percent(pct);
                if node.width != target {
                    node.width = target;
                }
            }
            SettingsNodeSlot::HudUiScaleThumb => {
                let pct = SettingsSliderKind::HudUiScale.value_to_norm(menu.hud_ui_scale) * 100.0;
                let target = Val::Percent(pct);
                if node.left != target {
                    node.left = target;
                }
            }
            SettingsNodeSlot::MasterVolumeFillBar => {
                let target = Val::Percent(if audio.muted { 0.0 } else { master_pct as f32 });
                if node.width != target {
                    node.width = target;
                }
            }
            SettingsNodeSlot::SfxVolumeFillBar => {
                let target = Val::Percent(if audio.muted { 0.0 } else { sfx_pct as f32 });
                if node.width != target {
                    node.width = target;
                }
            }
        }
    }

    let (_, _, res_label) = menu.current_resolution();
    let vsync_str = if menu.vsync { "VSync On" } else { "VSync Off" };
    let audio_short = if audio.muted {
        "Muted".to_string()
    } else {
        format!("Vol {master_pct}%")
    };
    let custom_kb_count = BindableAction::ALL
        .iter()
        .filter(|&&a| !keybinds.is_action_default(a))
        .count();

    for (slot, mut text, mut color) in &mut ui.texts_q {
        let mut next_col: Option<Color> = None;
        let next_text = match *slot {
            SettingsTextSlot::StatusBadge => format!(
                "{}  ·  FSR {}  ·  {}  ·  {}  ·  {}",
                menu.graphics_quality.label(),
                menu.fsr3_label(),
                res_label,
                vsync_str,
                audio_short
            ),
            SettingsTextSlot::DropdownValue(dropdown) => dropdown.selected_label(&menu).to_string(),
            SettingsTextSlot::SubpageTitle => menu.active_section.title().to_string(),
            SettingsTextSlot::HubSummary(sec) => match sec {
                SettingsSection::Display => {
                    format!(
                        "{res_label} · {} · HUD {}%",
                        menu.display_mode.label(),
                        menu.hud_ui_scale_percent()
                    )
                }
                SettingsSection::Graphics => {
                    format!(
                        "{} · FSR {}",
                        menu.graphics_quality.label(),
                        menu.fsr3_label()
                    )
                }
                SettingsSection::Audio => {
                    if audio.muted {
                        "Muted".to_string()
                    } else {
                        format!("Master {master_pct}% · SFX {sfx_pct}%")
                    }
                }
                SettingsSection::Keybindings => {
                    if custom_kb_count == 0 {
                        "Default".to_string()
                    } else {
                        format!("{custom_kb_count} Custom")
                    }
                }
                SettingsSection::Hub => String::new(),
            },
            SettingsTextSlot::GraphicsDetail => menu.graphics_quality.summary().to_string(),
            SettingsTextSlot::Fsr3Detail => menu.fsr3_detail_text(fsr3_supported.is_some()),
            SettingsTextSlot::FooterHint => match menu.active_section {
                SettingsSection::Hub => {
                    "Click a section to configure  ·  Changes auto-save  ·  Esc: Resume Game"
                }
                SettingsSection::Display if menu.open_dropdown.is_some() => {
                    "Up/Down: Highlight  |  Enter: Select  |  Esc: Close List"
                }
                SettingsSection::Display => {
                    "Up/Down: Res  |  Left/Right: HUD Scale  |  [/]: Menu Scale  |  Esc: Back"
                }
                SettingsSection::Graphics => {
                    "Click presets  ·  Left/Right: Quality  ·  Esc: Back to Settings Hub"
                }
                SettingsSection::Audio => {
                    "Left/Right: Master  ·  Up/Down: SFX  ·  M: Mute  ·  Esc: Back to Settings Hub"
                }
                SettingsSection::Keybindings => {
                    "Click any binding to rebind  ·  Esc: Cancel Rebind / Back to Settings Hub"
                }
            }
            .to_string(),
            SettingsTextSlot::SettingsMenuScaleValue => {
                format!("{}%", menu.settings_menu_scale_percent())
            }
            SettingsTextSlot::HudUiScaleValue => {
                format!("{}%", menu.hud_ui_scale_percent())
            }
            SettingsTextSlot::MasterVolumeValue => {
                if audio.muted {
                    format!("{master_pct}% (Muted)")
                } else {
                    format!("{master_pct}%")
                }
            }
            SettingsTextSlot::SfxVolumeValue => {
                if audio.muted {
                    format!("{sfx_pct}% (Muted)")
                } else {
                    format!("{sfx_pct}%")
                }
            }
            SettingsTextSlot::MuteStatus => if audio.muted {
                "MUTE AUDIO: ON"
            } else {
                "MUTE AUDIO: OFF"
            }
            .to_string(),
            SettingsTextSlot::KeybindNotice => {
                let (msg, col) = if menu.listening_for.is_some() {
                    (
                        menu.keybind_notice
                            .as_deref()
                            .unwrap_or("Press any key or mouse button (Esc cancels)"),
                        Color::srgb(1.0, 0.84, 0.36),
                    )
                } else if let Some(ref notice) = menu.keybind_notice {
                    (notice.as_str(), Color::srgb(0.86, 0.80, 0.62))
                } else {
                    (
                        "Click any binding to change  |  Esc cancels",
                        Color::srgb(0.66, 0.68, 0.74),
                    )
                };
                next_col = Some(col);
                msg.to_string()
            }
            SettingsTextSlot::KeybindValue(action) => {
                let (val, col) = if menu.listening_for == Some(action) {
                    ("PRESS KEY...".to_string(), Color::srgb(1.0, 0.90, 0.48))
                } else {
                    let col = if keybinds.is_action_default(action) {
                        Color::srgb(0.95, 0.93, 0.88)
                    } else {
                        Color::srgb(1.0, 0.86, 0.48)
                    };
                    (keybinds.label(action), col)
                };
                next_col = Some(col);
                val
            }
        };

        if text.0 != next_text {
            text.0 = next_text;
        }
        if let Some(c) = next_col
            && color.0 != c
        {
            color.0 = c;
        }
    }

    let keybinds_modified = !keybinds.is_default();
    for (action, mut bg, mut border) in &mut ui.buttons_q {
        let is_hovered = menu.hovered == Some(*action);
        let is_selected = match *action {
            SettingsAction::GraphicsPreset(q) => q == menu.graphics_quality,
            SettingsAction::SetFsr3Mode(m) => m == menu.fsr3_mode,
            SettingsAction::Resolution(i) => i == menu.selected_resolution,
            SettingsAction::SetDisplayMode(m) => m == menu.display_mode,
            SettingsAction::SetVsync(v) => v == menu.vsync,
            SettingsAction::SetShowFps(show) => show == menu.show_fps,
            SettingsAction::SetFpsFontSize(size) => size == menu.fps_font_size,
            SettingsAction::ToggleDropdown(dropdown) => menu.open_dropdown == Some(dropdown),
            SettingsAction::ToggleMute => audio.muted,
            SettingsAction::StartRebind(a) => menu.listening_for == Some(a),
            SettingsAction::OpenSection(_)
            | SettingsAction::BackToHub
            | SettingsAction::SettingsMenuScaleDelta(_)
            | SettingsAction::HudUiScaleDelta(_)
            | SettingsAction::MasterVolumeDelta(_)
            | SettingsAction::SfxVolumeDelta(_)
            | SettingsAction::TestAudioSound
            | SettingsAction::ResetKeybinds
            | SettingsAction::ResetAllSettings
            | SettingsAction::Resume
            | SettingsAction::Quit => false,
        };

        let (next_bg, next_border) = match *action {
            SettingsAction::GraphicsPreset(_)
            | SettingsAction::SetFsr3Mode(_)
            | SettingsAction::Resolution(_)
            | SettingsAction::SetDisplayMode(_)
            | SettingsAction::SetVsync(_)
            | SettingsAction::SetShowFps(_)
            | SettingsAction::SetFpsFontSize(_)
            | SettingsAction::ToggleDropdown(_)
            | SettingsAction::ToggleMute => {
                if is_selected {
                    (
                        Color::srgba(0.30, 0.23, 0.12, 0.96),
                        Color::srgb(0.95, 0.78, 0.38),
                    )
                } else if is_hovered {
                    (
                        Color::srgba(0.18, 0.19, 0.22, 0.95),
                        Color::srgba(0.80, 0.70, 0.50, 0.85),
                    )
                } else {
                    (
                        Color::srgba(0.11, 0.12, 0.15, 0.90),
                        Color::srgba(0.46, 0.44, 0.42, 0.42),
                    )
                }
            }
            SettingsAction::OpenSection(_)
            | SettingsAction::BackToHub
            | SettingsAction::SettingsMenuScaleDelta(_)
            | SettingsAction::HudUiScaleDelta(_)
            | SettingsAction::MasterVolumeDelta(_)
            | SettingsAction::SfxVolumeDelta(_)
            | SettingsAction::ResetAllSettings => {
                if is_hovered {
                    (
                        Color::srgba(0.20, 0.19, 0.20, 0.96),
                        Color::srgba(0.88, 0.74, 0.44, 0.88),
                    )
                } else {
                    (
                        Color::srgba(0.11, 0.12, 0.15, 0.90),
                        Color::srgba(0.46, 0.44, 0.42, 0.45),
                    )
                }
            }
            SettingsAction::TestAudioSound => {
                if is_hovered {
                    (
                        Color::srgba(0.32, 0.24, 0.13, 0.98),
                        Color::srgb(0.98, 0.82, 0.42),
                    )
                } else {
                    (
                        Color::srgba(0.22, 0.18, 0.10, 0.94),
                        Color::srgba(0.86, 0.70, 0.36, 0.82),
                    )
                }
            }
            SettingsAction::StartRebind(bind_action) => {
                if is_selected {
                    (
                        Color::srgba(0.38, 0.28, 0.11, 0.98),
                        Color::srgb(1.0, 0.84, 0.36),
                    )
                } else if is_hovered {
                    (
                        Color::srgba(0.20, 0.21, 0.25, 0.96),
                        Color::srgba(0.86, 0.74, 0.48, 0.90),
                    )
                } else if !keybinds.is_action_default(bind_action) {
                    (
                        Color::srgba(0.22, 0.18, 0.11, 0.94),
                        Color::srgba(0.86, 0.70, 0.36, 0.80),
                    )
                } else {
                    (
                        Color::srgba(0.12, 0.13, 0.16, 0.92),
                        Color::srgba(0.48, 0.46, 0.44, 0.48),
                    )
                }
            }
            SettingsAction::ResetKeybinds => {
                if is_hovered {
                    (
                        Color::srgba(0.32, 0.24, 0.13, 0.98),
                        Color::srgb(0.96, 0.80, 0.40),
                    )
                } else if keybinds_modified {
                    (
                        Color::srgba(0.24, 0.18, 0.10, 0.94),
                        Color::srgba(0.88, 0.72, 0.36, 0.82),
                    )
                } else {
                    (
                        Color::srgba(0.12, 0.13, 0.16, 0.88),
                        Color::srgba(0.46, 0.44, 0.42, 0.45),
                    )
                }
            }
            SettingsAction::Resume => {
                if is_hovered {
                    (
                        Color::srgba(0.34, 0.27, 0.15, 0.98),
                        Color::srgb(0.98, 0.82, 0.42),
                    )
                } else {
                    (
                        Color::srgba(0.24, 0.19, 0.11, 0.96),
                        Color::srgb(0.86, 0.70, 0.36),
                    )
                }
            }
            SettingsAction::Quit => {
                if is_hovered {
                    (
                        Color::srgba(0.36, 0.13, 0.14, 0.98),
                        Color::srgb(0.92, 0.38, 0.38),
                    )
                } else {
                    (
                        Color::srgba(0.22, 0.08, 0.09, 0.94),
                        Color::srgba(0.76, 0.28, 0.30, 0.75),
                    )
                }
            }
        };

        if bg.0 != next_bg {
            bg.0 = next_bg;
        }
        let target_border = BorderColor::all(next_border);
        if *border != target_border {
            *border = target_border;
        }
    }
}
