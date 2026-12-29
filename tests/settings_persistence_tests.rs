use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use ashbound::animation::evaluate_combatant_pose;
use ashbound::audio::AudioSettings;
use ashbound::combat::state::{ActionState, CombatConfig, MoveTable};
use ashbound::input::{BindableAction, InputBinding, KeyBindings};
use ashbound::render::Fsr3QualityMode;
use ashbound::ui::{
    DisplayModeChoice, FpsFontSize, GraphicsQuality, HUD_UI_SCALE_MAX, HUD_UI_SCALE_MIN,
    HudScaledRoot, PersistedUserSettings, SETTINGS_MENU_SCALE_MAX, SETTINGS_MENU_SCALE_MIN,
    SETTINGS_VERSION, SettingsAction, SettingsMenuPanel, SettingsMenuState, SettingsSection,
    SettingsSliderKind, compute_effective_settings_menu_scale, hud_scale_ui_transform,
    load_settings_from_path, save_settings_to_path, sync_hud_ui_scale_and_layout,
};
use bevy::prelude::*;
use bevy::window::{PresentMode, WindowMode};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Allocates a unique isolated temp path inside `std::env::temp_dir()` for persistence unit tests.
fn temp_settings_path(tag: &str) -> PathBuf {
    let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir()
        .join(format!(
            "ashbound_settings_test_{}_{tag}_{id}",
            std::process::id()
        ))
        .join("settings.ron")
}

/// Verifies full round-trip RON persistence of every Display, VSync, Graphics Quality, FSR 3.1,
/// Audio, and all 14 custom Keybinding settings without touching real user config files.
#[test]
fn persisted_user_settings_round_trip_all_fields_and_14_custom_keybinds() {
    let path = temp_settings_path("roundtrip");

    let mut custom_kb = KeyBindings::default();
    let custom_bindings: [(BindableAction, InputBinding); 14] = [
        (
            BindableAction::MoveForward,
            InputBinding::Key(KeyCode::KeyI),
        ),
        (
            BindableAction::MoveBackward,
            InputBinding::Key(KeyCode::KeyK),
        ),
        (BindableAction::MoveLeft, InputBinding::Key(KeyCode::KeyJ)),
        (BindableAction::MoveRight, InputBinding::Key(KeyCode::KeyL)),
        (BindableAction::DodgeRoll, InputBinding::Key(KeyCode::KeyC)),
        (
            BindableAction::Sprint,
            InputBinding::Key(KeyCode::ControlLeft),
        ),
        (
            BindableAction::LightAttack,
            InputBinding::Mouse(MouseButton::Back),
        ),
        (
            BindableAction::HeavyAttack,
            InputBinding::Mouse(MouseButton::Forward),
        ),
        (BindableAction::Parry, InputBinding::Key(KeyCode::KeyV)),
        (BindableAction::Heal, InputBinding::Key(KeyCode::KeyH)),
        (
            BindableAction::LockOn,
            InputBinding::Mouse(MouseButton::Middle),
        ),
        (BindableAction::Rematch, InputBinding::Key(KeyCode::KeyY)),
        (BindableAction::DebugOverlay, InputBinding::Key(KeyCode::F7)),
        (BindableAction::DebugFeed, InputBinding::Key(KeyCode::F8)),
    ];
    for (action, binding) in custom_bindings {
        custom_kb
            .set(action, binding)
            .expect("custom bind must succeed");
    }

    let original = PersistedUserSettings {
        version: SETTINGS_VERSION,
        resolution_width: 2560,
        resolution_height: 1440,
        display_mode: DisplayModeChoice::BorderlessFullscreen,
        vsync: false,
        show_fps: true,
        fps_font_size: FpsFontSize::Large,
        settings_menu_scale: 1.35,
        hud_ui_scale: 0.85,
        graphics_quality: GraphicsQuality::Ultra,
        fsr3_mode: Some(Fsr3QualityMode::Balanced),
        master_volume: 0.6,
        sfx_volume: 0.7,
        muted: true,
        keybinds: custom_kb.clone(),
    };

    save_settings_to_path(&path, &original).expect("atomic save must succeed");
    assert!(path.exists(), "settings file must exist on disk");

    let (loaded, from_disk) = load_settings_from_path(&path);
    assert!(
        from_disk,
        "load_settings_from_path must report loaded_from_disk=true"
    );
    assert_eq!(loaded, original);

    // Verify startup window creation applies saved resolution, display mode, and VSync mode
    let window = loaded.to_primary_window("Ashbound Test");
    assert!(matches!(window.mode, WindowMode::BorderlessFullscreen(_)));
    assert_eq!(window.present_mode, PresentMode::AutoNoVsync);
    assert!((window.resolution.width() - 2560.0).abs() < 1e-2);
    assert!((window.resolution.height() - 1440.0).abs() < 1e-2);

    // Verify runtime resource hydration preserves every field
    let (menu, audio, kb) = loaded.into_runtime_resources();
    assert_eq!(menu.current_resolution().0, 2560);
    assert_eq!(menu.current_resolution().1, 1440);
    assert_eq!(menu.display_mode, DisplayModeChoice::BorderlessFullscreen);
    assert!(!menu.vsync);
    assert!(menu.show_fps);
    assert_eq!(menu.fps_font_size, FpsFontSize::Large);
    assert!((menu.settings_menu_scale - 1.35).abs() < 1e-5);
    assert!((menu.hud_ui_scale - 0.85).abs() < 1e-5);
    assert_eq!(menu.graphics_quality, GraphicsQuality::Ultra);
    assert_eq!(menu.fsr3_mode, Some(Fsr3QualityMode::Balanced));
    assert_eq!(menu.applied_graphics_quality, None);
    assert!((audio.master_volume - 0.6).abs() < 1e-5);
    assert!((audio.sfx_volume - 0.7).abs() < 1e-5);
    assert!(audio.muted);
    for (action, binding) in custom_bindings {
        assert_eq!(kb.get(action), binding);
    }

    let _ = fs::remove_dir_all(path.parent().unwrap());
}

/// Verifies missing, corrupted, and partial settings files gracefully fall back to defaults
/// without ever panicking.
#[test]
fn missing_corrupted_and_partial_settings_files_fallback_safely() {
    // 1. Missing file -> defaults with loaded_from_disk = false
    let missing = temp_settings_path("missing");
    let (s_missing, from_disk) = load_settings_from_path(&missing);
    assert!(!from_disk);
    assert_eq!(s_missing, PersistedUserSettings::default());

    // 2. Corrupted RON -> defaults with loaded_from_disk = false (no panic)
    let corrupt = temp_settings_path("corrupt");
    fs::create_dir_all(corrupt.parent().unwrap()).unwrap();
    fs::write(&corrupt, "((( this is definitely NOT valid RON !!!").unwrap();
    let (s_corrupt, from_disk) = load_settings_from_path(&corrupt);
    assert!(!from_disk);
    assert_eq!(s_corrupt, PersistedUserSettings::default());
    let _ = fs::remove_dir_all(corrupt.parent().unwrap());

    // 3. Partial RON (older schema missing audio/vsync/keybinds) loads cleanly with defaults filled in
    let partial = temp_settings_path("partial");
    fs::create_dir_all(partial.parent().unwrap()).unwrap();
    fs::write(
        &partial,
        "(resolution_width: 1920, resolution_height: 1080, graphics_quality: Low)",
    )
    .unwrap();
    let (s_partial, from_disk) = load_settings_from_path(&partial);
    assert!(from_disk);
    assert_eq!(s_partial.resolution_width, 1920);
    assert_eq!(s_partial.resolution_height, 1080);
    assert_eq!(s_partial.graphics_quality, GraphicsQuality::Low);
    assert!(s_partial.vsync, "missing vsync should default to true");
    assert!(
        (s_partial.settings_menu_scale - 1.0).abs() < 1e-5,
        "legacy settings.ron missing settings_menu_scale must default to 1.0"
    );
    assert!(
        (s_partial.hud_ui_scale - 1.0).abs() < 1e-5,
        "legacy settings.ron missing hud_ui_scale must default to 1.0"
    );
    assert!(s_partial.keybinds.is_default());
    let _ = fs::remove_dir_all(partial.parent().unwrap());
}

/// Verifies `PersistedUserSettings::sanitized()` clamps out-of-range and non-finite scale values,
/// and Display scale slider actions update `settings_menu_scale` and `hud_ui_scale` independently
/// without cross-affecting each other or the other UI hierarchy's `UiTransform`.
#[test]
fn display_scale_settings_sanitize_and_scale_independently() {
    // 1. Clamping & non-finite sanitization
    let high = PersistedUserSettings {
        settings_menu_scale: 9.5,
        hud_ui_scale: 4.2,
        ..default()
    }
    .sanitized();
    assert!((high.settings_menu_scale - SETTINGS_MENU_SCALE_MAX).abs() < 1e-5);
    assert!((high.hud_ui_scale - HUD_UI_SCALE_MAX).abs() < 1e-5);

    let low = PersistedUserSettings {
        settings_menu_scale: 0.10,
        hud_ui_scale: -2.0,
        ..default()
    }
    .sanitized();
    assert!((low.settings_menu_scale - SETTINGS_MENU_SCALE_MIN).abs() < 1e-5);
    assert!((low.hud_ui_scale - HUD_UI_SCALE_MIN).abs() < 1e-5);

    let nan_inf = PersistedUserSettings {
        settings_menu_scale: f32::NAN,
        hud_ui_scale: f32::INFINITY,
        ..default()
    }
    .sanitized();
    assert!((nan_inf.settings_menu_scale - 1.0).abs() < 1e-5);
    assert!((nan_inf.hud_ui_scale - 1.0).abs() < 1e-5);

    // 2. Slider & delta actions operate strictly independently
    let mut menu = SettingsMenuState::default();
    assert_eq!(menu.settings_menu_scale_percent(), 100);
    assert_eq!(menu.hud_ui_scale_percent(), 100);

    assert!(menu.apply_slider_norm(SettingsSliderKind::SettingsMenuScale, 1.0));
    assert!((menu.settings_menu_scale - SETTINGS_MENU_SCALE_MAX).abs() < 1e-4);
    assert!(
        (menu.hud_ui_scale - 1.0).abs() < 1e-5,
        "changing Settings Menu Scale must NOT alter HUD UI Scale"
    );

    assert!(menu.apply_slider_norm(SettingsSliderKind::HudUiScale, 0.0));
    assert!((menu.hud_ui_scale - HUD_UI_SCALE_MIN).abs() < 1e-4);
    assert!(
        (menu.settings_menu_scale - SETTINGS_MENU_SCALE_MAX).abs() < 1e-4,
        "changing HUD UI Scale must NOT alter Settings Menu Scale"
    );

    assert!(menu.apply_scale_action(SettingsAction::SettingsMenuScaleDelta(-10)));
    assert_eq!(menu.settings_menu_scale_percent(), 165);
    assert_eq!(menu.hud_ui_scale_percent(), 60);

    assert!(menu.apply_scale_action(SettingsAction::HudUiScaleDelta(15)));
    assert_eq!(menu.hud_ui_scale_percent(), 75);
    assert_eq!(menu.settings_menu_scale_percent(), 165);

    // 3. Viewport safety clamp prevents horizontal overflow while preserving full 1.75x on 1280px+
    let eff_720p = compute_effective_settings_menu_scale(1.75, 1280.0);
    assert!((eff_720p - 1.75).abs() < 1e-4);
    assert!(660.0 * eff_720p <= 1280.0);
    let eff_narrow = compute_effective_settings_menu_scale(1.75, 800.0);
    assert!(660.0 * eff_narrow <= 800.0);

    // 4. ECS verification: `sync_hud_ui_scale_and_layout` scales `HudScaledRoot` without touching `SettingsMenuPanel`
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    let mut test_menu = SettingsMenuState::default();
    test_menu.settings_menu_scale = 1.45;
    test_menu.hud_ui_scale = 1.25;
    app.insert_resource(test_menu);
    let hud_ent = app
        .world_mut()
        .spawn((HudScaledRoot::BOTTOM_RIGHT, UiTransform::IDENTITY))
        .id();
    let settings_ent = app
        .world_mut()
        .spawn((
            SettingsMenuPanel,
            UiTransform::from_scale(Vec2::splat(1.45)),
        ))
        .id();
    app.add_systems(Update, sync_hud_ui_scale_and_layout);
    app.update();

    let hud_tf = *app.world().get::<UiTransform>(hud_ent).unwrap();
    let expected_hud_tf = hud_scale_ui_transform(1.25, Vec2::new(1.0, 1.0));
    assert_eq!(hud_tf, expected_hud_tf);
    assert_eq!(hud_tf.scale, Vec2::splat(1.25));
    // Bottom-right anchor shifts up-left (negative %) so enlarged cluster grows inward without clipping
    assert_eq!(hud_tf.translation, Val2::percent(-12.5, -12.5));

    let settings_tf = *app.world().get::<UiTransform>(settings_ent).unwrap();
    assert_eq!(
        settings_tf.scale,
        Vec2::splat(1.45),
        "HUD scale system must never mutate SettingsMenuPanel scale"
    );
}

/// Verifies Settings Hub <-> Section navigation and `Esc` back-out / rebind-cancel transitions,
/// plus VSync window application.
#[test]
fn settings_hub_section_navigation_escape_state_machine_and_vsync() {
    let mut menu = SettingsMenuState::default();
    assert!(!menu.open);
    assert_eq!(menu.active_section, SettingsSection::Hub);
    assert!(menu.vsync);

    // Esc while closed opens on Hub
    menu.handle_escape();
    assert!(menu.open);
    assert_eq!(menu.active_section, SettingsSection::Hub);

    // Navigate into Display, Graphics, Audio, Keybindings and verify Esc returns to Hub each time
    for section in SettingsSection::SUBPAGES {
        menu.open_section(section);
        assert_eq!(menu.active_section, section);
        menu.handle_escape();
        assert!(menu.open);
        assert_eq!(menu.active_section, SettingsSection::Hub);
    }

    // Listening for rebind inside Keybindings: Esc 1 cancels rebind, Esc 2 -> Hub, Esc 3 -> closes
    menu.open_section(SettingsSection::Keybindings);
    menu.begin_rebind(BindableAction::Parry);
    assert_eq!(menu.listening_for, Some(BindableAction::Parry));

    menu.handle_escape();
    assert!(menu.open);
    assert_eq!(menu.active_section, SettingsSection::Keybindings);
    assert_eq!(menu.listening_for, None);

    menu.handle_escape();
    assert!(menu.open);
    assert_eq!(menu.active_section, SettingsSection::Hub);

    menu.handle_escape();
    assert!(!menu.open);

    // VSync maps cleanly onto Window::present_mode
    let mut win = Window::default();
    menu.vsync = true;
    menu.apply_to_window(&mut win);
    assert_eq!(win.present_mode, PresentMode::AutoVsync);
    menu.vsync = false;
    menu.apply_to_window(&mut win);
    assert_eq!(win.present_mode, PresentMode::AutoNoVsync);
}

/// Verifies `AudioSettings::effective_sfx_volume` math across master, sfx, mute, and step clamping.
#[test]
fn audio_settings_effective_volume_math_and_clamping() {
    let mut audio = AudioSettings::default();
    assert!((audio.master_volume - 0.8).abs() < 1e-5);
    assert!((audio.sfx_volume - 1.0).abs() < 1e-5);
    assert!(!audio.muted);
    assert!((audio.effective_sfx_volume(0.5) - 0.4).abs() < 1e-5);

    audio.master_volume = 0.5;
    audio.sfx_volume = 0.6;
    assert!((audio.effective_sfx_volume(0.8) - 0.24).abs() < 1e-5);

    // Mute must always yield exactly 0.0
    audio.muted = true;
    assert_eq!(audio.effective_sfx_volume(1.0), 0.0);

    // Step helpers clamp cleanly to [0.0, 1.0] in 10% increments
    audio.muted = false;
    for _ in 0..15 {
        audio.step_master(0.10);
        audio.step_sfx(-0.10);
    }
    assert_eq!(audio.master_percent(), 100);
    assert_eq!(audio.sfx_percent(), 0);
    assert_eq!(audio.effective_sfx_volume(0.9), 0.0);
}

/// Verifies the 3-phase Paladin Head-Bowed Prayer pose evaluator produces distinct Gather & Bow,
/// Bowed Prayer & Blessing (head pitched forward + clasped arms + golden warmth), and Rise &
/// Recovery poses while preserving slow-walk leg stride and unchanged heal timing.
#[test]
fn paladin_prayer_pose_has_three_phases_bowed_head_and_slow_walk_leg_stride() {
    let cfg = CombatConfig::default();
    let moves = MoveTable::default();

    let gather = evaluate_combatant_pose(
        0.5,
        false,
        1,
        1.0,
        0.0,
        &ActionState::Heal {
            elapsed: 0.08,
            applied: false,
        },
        None,
        &cfg,
        &moves,
    );
    let bowed = evaluate_combatant_pose(
        0.5,
        false,
        1,
        1.0,
        0.0,
        &ActionState::Heal {
            elapsed: 0.44,
            applied: true,
        },
        None,
        &cfg,
        &moves,
    );
    let recover = evaluate_combatant_pose(
        0.5,
        false,
        1,
        1.0,
        0.0,
        &ActionState::Heal {
            elapsed: 0.88,
            applied: true,
        },
        None,
        &cfg,
        &moves,
    );

    // Distinct 3-phase arm & head choreography across Gather -> Bowed Prayer -> Rise Recovery
    assert!(
        gather.left_arm_rot.angle_between(bowed.left_arm_rot) > 0.45,
        "left arm should gather inward into clasped prayer posture"
    );
    assert!(
        gather.right_arm_rot.angle_between(bowed.right_arm_rot) > 0.45,
        "right arm should gather inward into clasped prayer posture"
    );
    assert!(
        bowed.head_rot.angle_between(recover.head_rot) > 0.30,
        "head should rise back up during Phase 3 recovery"
    );
    let (bowed_head_pitch, _, _) = bowed.head_rot.to_euler(EulerRot::XYZ);
    let (recover_head_pitch, _, _) = recover.head_rot.to_euler(EulerRot::XYZ);
    assert!(
        bowed_head_pitch < -0.35,
        "Phase 2 prayer must bow head forward (negative X pitch), got {bowed_head_pitch:.3}"
    );
    assert!(
        recover_head_pitch > bowed_head_pitch + 0.25,
        "Phase 3 recovery must lift head back toward neutral ({bowed_head_pitch:.3} -> {recover_head_pitch:.3})"
    );
    assert!(
        bowed.armor_emissive.red > 0.5 && bowed.armor_emissive.green > 0.4,
        "blessing peak around flask_trigger_s should emit subtle golden prayer warmth"
    );

    // Moving while praying must animate slow-walk leg stride instead of skating with frozen legs
    let walking_prayer = evaluate_combatant_pose(
        0.27,
        false,
        1,
        1.0,
        2.1,
        &ActionState::Heal {
            elapsed: 0.44,
            applied: true,
        },
        None,
        &cfg,
        &moves,
    );
    assert!(
        walking_prayer
            .left_leg_rot
            .angle_between(bowed.left_leg_rot)
            > 0.15,
        "moving while praying must blend slow-walk leg stride"
    );
}
