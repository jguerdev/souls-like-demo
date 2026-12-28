use ashbound::arena::{ARENA_RADIUS, PILLAR_COUNT};
use ashbound::build_headless_test_app;
use ashbound::camera::{
    clamp_pitch, compute_horizontal_basis, compute_lock_on_yaw_pitch, compute_orbit_offset,
    compute_spring_arm_distance,
};
use ashbound::input::{
    DODGE_TAP_THRESHOLD_S, DodgeHoldTracker, PlayerInputState, apply_radial_deadzone,
};
use ashbound::player::{PLAYER_SPAWN_POS, Player, compute_camera_relative_move};
use ashbound::telemetry::RunConfig;
use bevy::prelude::*;

/// Verifies shared dodge-tap (`< 0.22s`) vs sprint-hold (`>= 0.22s`) and dedicated Shift sprint behavior.
#[test]
fn dodge_tap_vs_sprint_hold_threshold_behaves_precisely() {
    let mut tracker = DodgeHoldTracker::default();

    let out1 = tracker.update(true, false, 0.016);
    assert!(!out1.dodge_triggered && !out1.is_sprinting);
    let out2 = tracker.update(true, false, 0.14);
    assert!(!out2.dodge_triggered && !out2.is_sprinting);
    let release_tap = tracker.update(false, false, 0.016);
    assert!(
        release_tap.dodge_triggered,
        "releasing before {DODGE_TAP_THRESHOLD_S}s should trigger dodge roll"
    );
    assert!(!release_tap.is_sprinting);

    let _ = tracker.update(true, false, 0.016);
    let sprint_out = tracker.update(true, false, 0.25);
    assert!(sprint_out.is_sprinting);
    assert!(!sprint_out.dodge_triggered);

    let release_hold = tracker.update(false, false, 0.016);
    assert!(
        !release_hold.dodge_triggered,
        "releasing after holding >= {DODGE_TAP_THRESHOLD_S}s must NOT trigger dodge"
    );
    assert!(!release_hold.is_sprinting);

    let shift_out = tracker.update(false, true, 0.016);
    assert!(shift_out.is_sprinting);
    assert!(!shift_out.dodge_triggered);
}

/// Verifies radial deadzone zeroes small drift vectors and smoothly rescales magnitudes up to `1.0`.
#[test]
fn analog_deadzone_rejects_drift_and_rescales_smoothly() {
    assert_eq!(
        apply_radial_deadzone(Vec2::new(0.08, -0.05), 0.15),
        Vec2::ZERO
    );
    let edge = apply_radial_deadzone(Vec2::new(1.0, 0.0), 0.15);
    assert!((edge.x - 1.0).abs() < 1e-5);
    let mid = apply_radial_deadzone(Vec2::new(0.575, 0.0), 0.15);
    assert!((mid.x - 0.5).abs() < 1e-4);
}

/// Verifies camera horizontal basis, pitch clamping, orbit offset, lock-on aim, and spring-arm pullback math.
#[test]
fn camera_math_orbit_lock_on_and_spring_arm_are_accurate() {
    let (fwd, right) = compute_horizontal_basis(0.0);
    assert!((fwd - Vec3::NEG_Z).length() < 1e-5);
    assert!((right - Vec3::X).length() < 1e-5);

    assert!(clamp_pitch(5.0) <= 0.851);
    assert!(clamp_pitch(-5.0) >= -0.351);

    let offset = compute_orbit_offset(0.0, 0.0, 6.0);
    assert!((offset - Vec3::new(0.0, 0.0, 6.0)).length() < 1e-4);

    let (yaw, pitch) =
        compute_lock_on_yaw_pitch(Vec3::new(0.0, 1.75, 10.0), Vec3::new(0.0, 1.65, -6.0));
    assert!(yaw.abs() < 1e-4, "expected yaw ~ 0, got {yaw}");
    assert!(pitch > 0.0 && pitch < 0.85);

    assert!((compute_spring_arm_distance(5.8, None, 0.15, 1.1) - 5.8).abs() < 1e-5);
    assert!((compute_spring_arm_distance(5.8, Some(3.0), 0.15, 1.1) - 2.85).abs() < 1e-5);
    assert!((compute_spring_arm_distance(5.8, Some(0.4), 0.15, 1.1) - 1.1).abs() < 1e-5);
}

/// Verifies headless player locomotion moves camera-relatively and cannot escape the circular arena boundary.
#[test]
fn headless_player_moves_and_stays_inside_sanctuary_parapet() {
    let mut app = build_headless_test_app(RunConfig {
        headless: true,
        write_files: false,
        ..default()
    });

    app.update();

    let basis = *app.world().resource::<ashbound::combat::CameraBasis>();
    let fwd_move = compute_camera_relative_move(Vec2::new(0.0, 1.0), &basis);
    assert!((fwd_move - Vec3::NEG_Z).length() < 1e-4);

    assert_eq!(PILLAR_COUNT, 8);
    {
        let mut q = app.world_mut().query_filtered::<&Transform, With<Player>>();
        let tf = q.single(app.world()).expect("player should exist");
        assert!((tf.translation - PLAYER_SPAWN_POS).length() < 1e-3);
    }

    {
        let mut input = app.world_mut().resource_mut::<PlayerInputState>();
        input.move_axis = Vec2::new(0.0, -1.0);
        input.sprinting = true;
    }

    for _ in 0..240 {
        app.update();
    }

    let mut q = app.world_mut().query_filtered::<&Transform, With<Player>>();
    let final_pos = q.single(app.world()).unwrap().translation;
    assert!(
        final_pos.z > PLAYER_SPAWN_POS.z + 5.0,
        "player should have moved south from {}, got {}",
        PLAYER_SPAWN_POS.z,
        final_pos.z
    );
    let radial_dist = Vec2::new(final_pos.x, final_pos.z).length();
    assert!(
        radial_dist < ARENA_RADIUS,
        "player must not escape arena boundary {ARENA_RADIUS}, got r={radial_dist}"
    );
}

/// Verifies the Dark Souls 3 procedural HDR cubemap, Gothic cathedral meshes, and smooth sculpted
/// knight meshes generate valid vertex normals, UVs, and MikkTSpace tangents for PBR normal maps.
#[test]
fn ds3_cubemap_and_tangented_gothic_meshes_are_valid() {
    use ashbound::animation::meshes::{
        build_axe_haft_mesh, build_axe_head_mesh, build_boss_pauldron_mesh, build_cape_mesh,
        build_cuirass_mesh, build_estus_flask_bottle_mesh, build_estus_flask_liquid_mesh,
        build_estus_flask_rim_mesh, build_knight_helm_mesh, build_slash_crescent_mesh,
        build_sword_blade_mesh,
    };
    use ashbound::arena::architecture::{
        build_brazier_basin_mesh, build_broken_pillar_crown_mesh, build_fluted_gothic_pillar_mesh,
        build_gothic_pointed_arch_mesh, build_sanctuary_floor_disc_mesh,
    };
    use ashbound::arena::sky::generate_procedural_ds3_cubemap;
    use bevy::render::render_resource::{TextureFormat, TextureViewDimension};

    let cube = generate_procedural_ds3_cubemap(32);
    assert_eq!(cube.texture_descriptor.size.width, 32);
    assert_eq!(cube.texture_descriptor.size.height, 32);
    assert_eq!(cube.texture_descriptor.size.depth_or_array_layers, 6);
    assert_eq!(cube.texture_descriptor.format, TextureFormat::Rgba32Float);
    assert_eq!(
        cube.texture_view_descriptor
            .as_ref()
            .and_then(|d| d.dimension),
        Some(TextureViewDimension::Cube)
    );
    let raw = cube.data.as_ref().expect("cubemap should have pixel bytes");
    assert_eq!(raw.len(), 32 * 32 * 6 * 16);
    for chunk in raw.as_chunks::<4>().0 {
        let v = f32::from_le_bytes(*chunk);
        assert!(v.is_finite() && v >= 0.0);
    }

    for (name, mesh) in [
        ("cuirass", build_cuirass_mesh(true)),
        ("helm", build_knight_helm_mesh(true)),
        ("cape", build_cape_mesh(0.5, 0.72, 1.18)),
        ("blade", build_sword_blade_mesh(2.46, 0.215, 0.052)),
        ("axe_haft", build_axe_haft_mesh(1.16, 0.032)),
        ("axe_head", build_axe_head_mesh(0.32, 0.42, 0.058)),
        ("boss_pauldron", build_boss_pauldron_mesh(1.0)),
        ("pillar", build_fluted_gothic_pillar_mesh(1.15, 7.5)),
        ("crown", build_broken_pillar_crown_mesh(1.15, 3)),
        (
            "arch",
            build_gothic_pointed_arch_mesh(2.35, 3.2, 0.85, 1.35),
        ),
        ("basin", build_brazier_basin_mesh()),
        ("floor", build_sanctuary_floor_disc_mesh(22.9, 0.4, 64)),
        ("estus_bottle", build_estus_flask_bottle_mesh()),
        ("estus_rim", build_estus_flask_rim_mesh()),
        ("estus_liquid", build_estus_flask_liquid_mesh()),
    ] {
        assert!(
            mesh.attribute(Mesh::ATTRIBUTE_NORMAL).is_some(),
            "{name} mesh missing normals"
        );
        assert!(
            mesh.attribute(Mesh::ATTRIBUTE_UV_0).is_some(),
            "{name} mesh missing UVs"
        );
        assert!(
            mesh.attribute(Mesh::ATTRIBUTE_TANGENT).is_some(),
            "{name} mesh missing generated tangents for normal mapping"
        );
    }

    let slash = build_slash_crescent_mesh(0.92, 1.50, 3.6);
    assert!(slash.count_vertices() >= 48);
}

/// Verifies the `Esc` Settings menu exposes multiple resolution presets, all four graphics
/// presets (`Low`, `Medium`, `High`, `Ultra`), and applies windowed/fullscreen modes cleanly.
#[test]
fn settings_menu_applies_resolution_presets_and_display_modes() {
    use ashbound::ui::{DisplayModeChoice, GraphicsQuality, RESOLUTION_PRESETS, SettingsMenuState};
    use bevy::window::WindowMode;

    assert!(RESOLUTION_PRESETS.len() >= 4);
    assert_eq!(GraphicsQuality::ALL.len(), 4);
    let mut state = SettingsMenuState::default();
    assert!(!state.open);
    assert_eq!(state.graphics_quality, GraphicsQuality::High);

    // Verify monotonic graphical preset scaling across Low -> Medium -> High -> Ultra
    assert!(GraphicsQuality::Low.shadow_map_size() < GraphicsQuality::Medium.shadow_map_size());
    assert!(GraphicsQuality::Medium.shadow_map_size() < GraphicsQuality::High.shadow_map_size());
    assert!(
        GraphicsQuality::Low.max_shadowed_braziers()
            < GraphicsQuality::Ultra.max_shadowed_braziers()
    );
    assert_eq!(GraphicsQuality::Low.parallax_depth_scale(), 0.0);
    assert!(
        GraphicsQuality::Ultra.parallax_depth_scale()
            > GraphicsQuality::Medium.parallax_depth_scale()
    );
    for q in GraphicsQuality::ALL {
        assert!(!q.label().is_empty() && !q.summary().is_empty());
    }

    let mut window = Window::default();

    // Pick 1920x1080 preset
    let idx_1080 = RESOLUTION_PRESETS
        .iter()
        .position(|&(w, h, _)| w == 1920 && h == 1080)
        .expect("1920x1080 preset must exist");
    state.selected_resolution = idx_1080;
    state.display_mode = DisplayModeChoice::Windowed;
    state.apply_to_window(&mut window);
    assert_eq!(window.mode, WindowMode::Windowed);
    assert!((window.resolution.width() - 1920.0).abs() < 1e-2);
    assert!((window.resolution.height() - 1080.0).abs() < 1e-2);

    // Switch to Borderless Fullscreen
    state.display_mode = DisplayModeChoice::BorderlessFullscreen;
    state.apply_to_window(&mut window);
    assert!(matches!(window.mode, WindowMode::BorderlessFullscreen(_)));
}

/// Verifies analytical floor grounding prevents feet, knees, torso, and helm from ever dipping
/// below `y = 0.0` across idle, crouch, attack dips, dodge somersault, stagger, and death poses,
/// and verifies runtime RGBA8 mipmap generation produces a valid full mip chain.
#[test]
fn rig_grounding_prevents_floor_clipping_and_mipmaps_generate_cleanly() {
    use ashbound::animation::{RIG_FLOOR_CLEARANCE, compute_grounded_root_y_offset};
    use ashbound::arena::{generate_rgba8_mipmaps, make_hammered_metal_orm_image};
    use std::f32::consts::{FRAC_PI_2, PI};

    // 1. Deep attack dip that previously plunged boots ~22cm below floor must be lifted above y=0
    let lifted = compute_grounded_root_y_offset(
        -0.26,
        Quat::IDENTITY,
        Quat::from_rotation_x(-0.6),
        Quat::from_rotation_x(0.68),
        Quat::from_rotation_x(-0.98),
        Quat::from_rotation_x(-0.62),
        Quat::from_rotation_x(-0.52),
        false,
    );
    assert!(
        lifted >= -0.05,
        "attack dip must not bury boots underground, got offset {lifted}"
    );

    // 2. Mid-dodge-roll inverted somersault must keep helm & shoulders above y=0
    let roll_rot = Quat::from_rotation_x(-PI);
    let roll_y = compute_grounded_root_y_offset(
        -0.40,
        roll_rot,
        Quat::from_rotation_x(-0.98),
        Quat::from_rotation_x(1.28),
        Quat::from_rotation_x(-2.08),
        Quat::from_rotation_x(1.18),
        Quat::from_rotation_x(-1.98),
        false,
    );
    let helm_world_y = roll_y
        + (roll_rot
            * (Vec3::new(0.0, 0.90, 0.0)
                + Quat::from_rotation_x(-0.98) * Vec3::new(0.0, 0.96, 0.0)))
        .y;
    assert!(
        helm_world_y >= RIG_FLOOR_CLEARANCE - 1e-3,
        "dodge roll must never clip helm into floor (helm_y={helm_world_y})"
    );

    // 3. Lying flat dead must stay above floor
    let dead_rot = Quat::from_rotation_x(FRAC_PI_2);
    let dead_y = compute_grounded_root_y_offset(
        0.05,
        dead_rot,
        Quat::IDENTITY,
        Quat::IDENTITY,
        Quat::IDENTITY,
        Quat::IDENTITY,
        Quat::IDENTITY,
        false,
    );
    assert!(
        dead_y >= 0.14,
        "dead pose must keep torso/shoulders above floor, got {dead_y}"
    );

    // 4. Mipmap generation on a 128x128 RGBA8 image must produce 8 mip levels (128..=1)
    let mut img = make_hammered_metal_orm_image(108, 32);
    assert_eq!(img.texture_descriptor.mip_level_count, 1);
    assert!(generate_rgba8_mipmaps(&mut img, false));
    assert_eq!(img.texture_descriptor.mip_level_count, 8);
}

/// Verifies AMD FidelityFX FSR 3.1 quality mode scaling ratios, Halton jitter bounds `[-0.5, 0.5]`,
/// mip-bias monotonicity, and `SettingsMenuState` toggling FSR 3.1 on/off cleanly.
#[test]
fn fsr3_scaling_math_jitter_bounds_mip_bias_and_settings_toggle() {
    use ashbound::render::Fsr3QualityMode;
    use ashbound::ui::SettingsMenuState;

    assert_eq!(Fsr3QualityMode::ALL.len(), 5);
    let display_1440p = UVec2::new(2560, 1440);

    // 1. Official AMD per-dimension upscale ratios and render resolution scaling
    let native = Fsr3QualityMode::NativeAA.render_resolution(display_1440p);
    let quality = Fsr3QualityMode::Quality.render_resolution(display_1440p);
    let balanced = Fsr3QualityMode::Balanced.render_resolution(display_1440p);
    let perf = Fsr3QualityMode::Performance.render_resolution(display_1440p);
    let ultra = Fsr3QualityMode::UltraPerformance.render_resolution(display_1440p);

    assert_eq!(native, display_1440p);
    assert!((quality.x as i32 - 1707).abs() <= 1 && quality.y == 960);
    assert!((balanced.x as i32 - 1506).abs() <= 1 && (balanced.y as i32 - 847).abs() <= 1);
    assert_eq!(perf, UVec2::new(1280, 720));
    assert!((ultra.x as i32 - 853).abs() <= 1 && ultra.y == 480);

    assert!(
        native.x > quality.x && quality.x > balanced.x && balanced.x > perf.x && perf.x > ultra.x
    );

    // 2. Halton jitter phase count and strict [-0.5, 0.5] pixel bounds (never zero vector)
    for mode in Fsr3QualityMode::ALL {
        let render = mode.render_resolution(display_1440p);
        let phase_count = Fsr3QualityMode::jitter_phase_count(render.x, display_1440p.x);
        assert!(
            phase_count >= 8,
            "phase count must be >= 8, got {phase_count}"
        );
        for idx in 0..phase_count {
            let offset = Fsr3QualityMode::jitter_offset(idx, phase_count);
            assert!(
                (-0.5..=0.5).contains(&offset.x) && (-0.5..=0.5).contains(&offset.y),
                "jitter offset out of [-0.5, 0.5]: {offset:?}"
            );
            assert!(
                offset.length_squared() > 1e-6,
                "jitter sequence must not emit (0, 0) at idx={idx}"
            );
        }
    }

    // 3. Mip-bias follows AMD's `-log2(display_w / render_w) - 1.0` and decreases monotonically
    let mut prev_bias = 0.0f32;
    for mode in Fsr3QualityMode::ALL {
        let render = mode.render_resolution(display_1440p);
        let bias = Fsr3QualityMode::mip_bias(render.x, display_1440p.x);
        let expected = -((display_1440p.x as f32) / (render.x as f32)).log2() - 1.0;
        assert!((bias - expected).abs() < 1e-5);
        assert!(
            bias < prev_bias,
            "mip bias must decrease monotonically across modes: {bias} >= {prev_bias}"
        );
        prev_bias = bias;
    }

    // 4. SettingsMenuState toggles FSR 3.1 cleanly on/off and reports unavailable state clearly
    let mut menu = SettingsMenuState::default();
    assert_eq!(menu.fsr3_mode, None);
    assert_eq!(menu.fsr3_label(), "OFF");
    assert!(menu.fsr3_detail_text(false).contains("Unavailable"));

    menu.set_fsr3_mode(Some(Fsr3QualityMode::Quality));
    assert_eq!(menu.fsr3_mode, Some(Fsr3QualityMode::Quality));
    assert_eq!(menu.fsr3_label(), "QUALITY");
    assert!(menu.fsr3_detail_text(true).contains("Quality"));

    menu.set_fsr3_mode(Some(Fsr3QualityMode::Performance));
    assert_eq!(menu.fsr3_label(), "PERFORMANCE");

    menu.set_fsr3_mode(None);
    assert_eq!(menu.fsr3_mode, None);
    assert_eq!(menu.fsr3_label(), "OFF");

    assert_eq!(
        Fsr3QualityMode::from_cli_str("quality"),
        Some(Fsr3QualityMode::Quality)
    );
    assert_eq!(
        Fsr3QualityMode::from_cli_str("ultra"),
        Some(Fsr3QualityMode::UltraPerformance)
    );
    assert_eq!(
        Fsr3QualityMode::from_cli_str("nativeaa"),
        Some(Fsr3QualityMode::NativeAA)
    );
    assert_eq!(Fsr3QualityMode::from_cli_str("off"), None);
}

/// Verifies `KeyBindings` exposes all 14 controls, rebinds keys & mouse buttons cleanly, swaps on
/// conflict, rejects reserved `Escape`, disables stale secondary keys after rebind, and resets to
/// defaults accurately.
#[test]
fn keybindings_rebind_conflict_swap_and_reset_to_defaults() {
    use ashbound::input::{BindableAction, InputBinding, KeyBindings};
    use std::collections::HashSet;

    let mut kb = KeyBindings::default();
    assert!(kb.is_default());
    assert_eq!(BindableAction::ALL.len(), 14);
    assert_eq!(kb.movement_summary(), "WASD");

    // All 14 default bindings must be unique and have non-empty labels
    let unique_defaults: HashSet<InputBinding> =
        BindableAction::ALL.iter().map(|&a| kb.get(a)).collect();
    assert_eq!(unique_defaults.len(), BindableAction::ALL.len());
    for action in BindableAction::ALL {
        assert!(!action.label().is_empty());
        assert!(!kb.label(action).is_empty());
    }

    // Reserved Escape cannot be bound to gameplay actions
    assert!(
        kb.set(BindableAction::Parry, InputBinding::Key(KeyCode::Escape))
            .is_err()
    );
    assert_eq!(
        kb.get(BindableAction::Parry),
        InputBinding::Key(KeyCode::KeyF)
    );

    // Rebinding Parry to G updates lookup and disables old primary (F) + default secondary (Tab)
    let swapped = kb
        .set(BindableAction::Parry, InputBinding::Key(KeyCode::KeyG))
        .expect("KeyG should be bindable");
    assert_eq!(swapped, None);
    assert!(!kb.is_default());
    assert!(!kb.is_action_default(BindableAction::Parry));
    assert_eq!(kb.label(BindableAction::Parry), "G");

    let mut keys = ButtonInput::<KeyCode>::default();
    let mouse = ButtonInput::<MouseButton>::default();
    keys.press(KeyCode::KeyF);
    assert!(!kb.just_pressed(BindableAction::Parry, &keys, &mouse));
    keys.clear_just_pressed(KeyCode::KeyF);
    keys.press(KeyCode::Tab);
    assert!(!kb.just_pressed(BindableAction::Parry, &keys, &mouse));
    keys.press(KeyCode::KeyG);
    assert!(kb.just_pressed(BindableAction::Parry, &keys, &mouse));

    // Rebinding Heal to a key already bound to LockOn swaps them cleanly
    let swapped = kb
        .set(BindableAction::Heal, InputBinding::Key(KeyCode::KeyQ))
        .expect("swap should succeed");
    assert_eq!(swapped, Some(BindableAction::LockOn));
    assert_eq!(
        kb.get(BindableAction::Heal),
        InputBinding::Key(KeyCode::KeyQ)
    );
    assert_eq!(
        kb.get(BindableAction::LockOn),
        InputBinding::Key(KeyCode::KeyR)
    );

    // Rebinding LightAttack to Mouse4 works cleanly
    let swapped = kb
        .set(
            BindableAction::LightAttack,
            InputBinding::Mouse(MouseButton::Back),
        )
        .expect("Mouse4 should be bindable");
    assert_eq!(swapped, None);
    assert_eq!(kb.label(BindableAction::LightAttack), "Mouse4");

    // Resetting restores every binding to its compiled default
    kb.reset_to_defaults();
    assert!(kb.is_default());
    assert_eq!(
        kb.get(BindableAction::Parry),
        InputBinding::Key(KeyCode::KeyF)
    );
    assert_eq!(
        kb.get(BindableAction::Heal),
        InputBinding::Key(KeyCode::KeyR)
    );
    assert_eq!(
        kb.get(BindableAction::LockOn),
        InputBinding::Key(KeyCode::KeyQ)
    );
    assert_eq!(
        kb.get(BindableAction::LightAttack),
        InputBinding::Mouse(MouseButton::Left)
    );
}

/// Verifies default secondary bindings are cached, Rematch shares Space with DodgeRoll, and
/// serialization persists only primary bindings while restoring the cache on load.
#[test]
fn keybindings_default_secondaries_are_cached_and_persisted() {
    use ashbound::input::{BindableAction, InputBinding, KeyBindings};

    let kb = KeyBindings::default();
    let secondaries = [
        (
            BindableAction::Sprint,
            InputBinding::Key(KeyCode::ShiftRight),
        ),
        (BindableAction::Parry, InputBinding::Key(KeyCode::Tab)),
        (BindableAction::Heal, InputBinding::Key(KeyCode::KeyE)),
        (
            BindableAction::LockOn,
            InputBinding::Mouse(MouseButton::Middle),
        ),
        (BindableAction::Rematch, InputBinding::Key(KeyCode::Space)),
    ];

    for (action, secondary) in secondaries {
        assert_eq!(action.default_secondary(), Some(secondary));
        let mut keys = ButtonInput::<KeyCode>::default();
        let mut mouse = ButtonInput::<MouseButton>::default();
        match secondary {
            InputBinding::Key(code) => keys.press(code),
            InputBinding::Mouse(button) => mouse.press(button),
        }
        assert!(
            kb.pressed(action, &keys, &mouse),
            "{action:?} default secondary should be active"
        );
        assert!(
            kb.just_pressed(action, &keys, &mouse),
            "{action:?} default secondary should trigger just_pressed"
        );
    }

    assert_eq!(kb.rematch_prompt(), "[Enter] or [Space]");
    let mut keys = ButtonInput::<KeyCode>::default();
    let mouse = ButtonInput::<MouseButton>::default();
    keys.press(KeyCode::Space);
    assert!(kb.just_pressed(BindableAction::DodgeRoll, &keys, &mouse));
    assert!(kb.just_pressed(BindableAction::Rematch, &keys, &mouse));

    let encoded = ron::ser::to_string(&kb).expect("keybinds must serialize");
    assert!(
        !encoded.to_lowercase().contains("secondary"),
        "serialized keybinds must not include cache fields: {encoded}"
    );
    let decoded: KeyBindings = ron::from_str(&encoded).expect("keybinds must deserialize");
    assert_eq!(decoded, kb);

    let mut keys = ButtonInput::<KeyCode>::default();
    let mouse = ButtonInput::<MouseButton>::default();
    keys.press(KeyCode::Tab);
    assert!(decoded.just_pressed(BindableAction::Parry, &keys, &mouse));
}

/// Verifies rebinds and conflict swaps invalidate cached secondaries and reset restores them.
#[test]
fn keybindings_conflict_swaps_disable_cached_secondaries_and_reset_restores() {
    use ashbound::input::{BindableAction, InputBinding, KeyBindings};

    let mut kb = KeyBindings::default();

    let swapped = kb
        .set(BindableAction::Heal, InputBinding::Key(KeyCode::Tab))
        .expect("Tab should be bindable");
    assert_eq!(swapped, None);

    let mut keys = ButtonInput::<KeyCode>::default();
    let mouse = ButtonInput::<MouseButton>::default();
    keys.press(KeyCode::Tab);
    assert!(kb.just_pressed(BindableAction::Heal, &keys, &mouse));
    assert!(
        !kb.just_pressed(BindableAction::Parry, &keys, &mouse),
        "Parry's cached Tab secondary must be disabled once Heal takes Tab"
    );

    let mut keys = ButtonInput::<KeyCode>::default();
    keys.press(KeyCode::KeyE);
    assert!(
        !kb.just_pressed(BindableAction::Heal, &keys, &mouse),
        "rebinding Heal must disable its old E secondary"
    );

    let swapped = kb
        .set(BindableAction::LockOn, InputBinding::Key(KeyCode::KeyF))
        .expect("KeyF should swap with Parry");
    assert_eq!(swapped, Some(BindableAction::Parry));
    assert_eq!(
        kb.get(BindableAction::LockOn),
        InputBinding::Key(KeyCode::KeyF)
    );
    assert_eq!(
        kb.get(BindableAction::Parry),
        InputBinding::Key(KeyCode::KeyQ)
    );

    let mut mouse = ButtonInput::<MouseButton>::default();
    mouse.press(MouseButton::Middle);
    assert!(
        !kb.pressed(
            BindableAction::LockOn,
            &ButtonInput::<KeyCode>::default(),
            &mouse
        ),
        "LockOn's cached MiddleMouse secondary must be disabled after the conflict swap"
    );
    let mut keys = ButtonInput::<KeyCode>::default();
    keys.press(KeyCode::Tab);
    assert!(
        !kb.pressed(BindableAction::Parry, &keys, &mouse),
        "Parry's cached Tab secondary must remain disabled after the conflict swap"
    );

    kb.reset_to_defaults();
    assert!(kb.is_default());
    let mut keys = ButtonInput::<KeyCode>::default();
    let mouse = ButtonInput::<MouseButton>::default();
    keys.press(KeyCode::ShiftRight);
    assert!(kb.pressed(BindableAction::Sprint, &keys, &mouse));
    assert!(kb.just_pressed(BindableAction::Sprint, &keys, &mouse));
    assert_eq!(kb.rematch_prompt(), "[Enter] or [Space]");
}

/// Verifies Settings menu keybind capture ignores the initiating click frame, binds keyboard and
/// mouse inputs, cancels via `Escape` without leaving Keybindings, backs out to Hub on `Escape`,
/// and closes Settings on `Escape` from the Hub.
#[test]
fn settings_menu_keybind_capture_and_escape_cancel_flow() {
    use ashbound::input::{BindableAction, InputBinding, KeyBindings};
    use ashbound::ui::{
        SettingsMenuState, SettingsSection, capture_rebind_input, toggle_settings_menu_on_escape,
    };

    let mut app = App::new();
    app.init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<KeyBindings>()
        .init_resource::<SettingsMenuState>()
        .add_systems(
            Update,
            (capture_rebind_input, toggle_settings_menu_on_escape).chain(),
        );

    // Open Settings on Keybindings sub-page and begin listening for Parry
    {
        let mut menu = app.world_mut().resource_mut::<SettingsMenuState>();
        menu.open = true;
        menu.active_section = SettingsSection::Keybindings;
        menu.begin_rebind(BindableAction::Parry);
    }

    // Frame 1: Left mouse button still held/pressed from clicking the UI button must be ignored
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    app.update();
    assert_eq!(
        app.world().resource::<SettingsMenuState>().listening_for,
        Some(BindableAction::Parry),
        "initiating click frame must not accidentally bind LMB"
    );
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .reset_all();

    // Frame 2: Pressing KeyV binds Parry -> V and exits listening state
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::KeyV);
    app.update();
    assert_eq!(
        app.world().resource::<SettingsMenuState>().listening_for,
        None
    );
    assert_eq!(
        app.world()
            .resource::<KeyBindings>()
            .get(BindableAction::Parry),
        InputBinding::Key(KeyCode::KeyV)
    );
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();

    // Begin listening for Heal, advance ignore frame, then press Escape to cancel without leaving Keybindings
    app.world_mut()
        .resource_mut::<SettingsMenuState>()
        .begin_rebind(BindableAction::Heal);
    app.update();
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Escape);
    app.update();
    {
        let menu = app.world().resource::<SettingsMenuState>();
        assert!(
            menu.open,
            "pressing Escape while listening must cancel rebind without closing Settings"
        );
        assert_eq!(menu.active_section, SettingsSection::Keybindings);
        assert_eq!(menu.listening_for, None);
    }
    assert_eq!(
        app.world()
            .resource::<KeyBindings>()
            .get(BindableAction::Heal),
        InputBinding::Key(KeyCode::KeyR)
    );
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();

    // Pressing MouseButton::Forward while listening for LockOn binds LockOn -> Mouse5
    app.world_mut()
        .resource_mut::<SettingsMenuState>()
        .begin_rebind(BindableAction::LockOn);
    app.update();
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Forward);
    app.update();
    assert_eq!(
        app.world()
            .resource::<KeyBindings>()
            .get(BindableAction::LockOn),
        InputBinding::Mouse(MouseButton::Forward)
    );
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .reset_all();

    // Pressing Escape inside Keybindings returns to the Settings Hub
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Escape);
    app.update();
    {
        let menu = app.world().resource::<SettingsMenuState>();
        assert!(menu.open, "Escape from sub-page returns to Hub, not closed");
        assert_eq!(menu.active_section, SettingsSection::Hub);
    }
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset_all();

    // Pressing Escape on the Settings Hub closes Settings cleanly
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Escape);
    app.update();
    assert!(!app.world().resource::<SettingsMenuState>().open);
}
