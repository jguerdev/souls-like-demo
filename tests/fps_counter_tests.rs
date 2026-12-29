//! FPS counter: settings defaults, persistence, reset, the font size dropdown, and the overlay.

use std::time::Duration;

use ashbound::arena::{AmbientParticleMaterial, SanctuaryStoneMaterial, SunbeamMaterial};
use ashbound::audio::AudioSettings;
use ashbound::input::KeyBindings;
use ashbound::telemetry::{FramePerfMonitor, RunConfig};
use ashbound::ui::fps_counter::FpsSampler;
use ashbound::ui::{
    FpsCounterPlugin, FpsCounterRoot, FpsCounterText, FpsFontSize, PersistedUserSettings,
    SettingsAction, SettingsDropdown, SettingsMenuPlugin, SettingsMenuState, SettingsSection,
    UserSettingsPersistence, load_settings_from_path,
};
use bevy::app::AppExit;
use bevy::camera::NormalizedRenderTarget;
use bevy::input::mouse::MouseWheel;
use bevy::picking::Pickable;
use bevy::picking::backend::HitData;
use bevy::picking::events::{Pointer, PointerClick, PointerPress};
use bevy::picking::pointer::{Location, PointerButton, PointerId};
use bevy::prelude::*;

/// `settings.ron` exactly as the version before the FPS counter wrote it.
const SETTINGS_BEFORE_FPS_COUNTER: &str = r#"(
    version: 1,
    resolution_width: 2560,
    resolution_height: 1440,
    display_mode: BorderlessFullscreen,
    vsync: false,
    settings_menu_scale: 1.2,
    hud_ui_scale: 0.9,
    graphics_quality: Ultra,
    fsr3_mode: None,
    master_volume: 0.5,
    sfx_volume: 0.4,
    muted: true,
)"#;

fn temp_settings_path(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir()
        .join(format!("ashbound_fps_test_{}_{tag}", std::process::id()))
        .join("settings.ron")
}

/// A headless app running the real Settings menu, opened on the Display section.
fn settings_app(persistence: UserSettingsPersistence) -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default()))
        .init_asset::<Image>()
        .init_asset::<SanctuaryStoneMaterial>()
        .init_asset::<SunbeamMaterial>()
        .init_asset::<AmbientParticleMaterial>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .add_message::<MouseWheel>()
        .add_message::<AppExit>()
        .insert_resource(RunConfig::default())
        .insert_resource(persistence)
        .init_resource::<FramePerfMonitor>()
        .add_plugins((SettingsMenuPlugin, FpsCounterPlugin));
    app.update();
    let mut menu = app.world_mut().resource_mut::<SettingsMenuState>();
    menu.open_hub();
    menu.open_section(SettingsSection::Display);
    app.update();
    app
}

fn menu(app: &App) -> &SettingsMenuState {
    app.world().resource::<SettingsMenuState>()
}

fn named(app: &mut App, name: &str) -> Entity {
    let mut query = app.world_mut().query::<(Entity, &Name)>();
    query
        .iter(app.world())
        .find(|(_, n)| n.as_str() == name)
        .map(|(entity, _)| entity)
        .unwrap_or_else(|| panic!("no entity named {name}"))
}

fn pointer() -> Pointer {
    Pointer::new(
        PointerId::Mouse,
        Location {
            target: NormalizedRenderTarget::None {
                width: 1280,
                height: 720,
            },
            position: Vec2::ZERO,
        },
    )
}

fn hit() -> HitData {
    HitData::new(Entity::PLACEHOLDER, 0.0, None, None)
}

fn click(app: &mut App, name: &str) {
    let entity = named(app, name);
    app.world_mut().trigger(PointerClick {
        entity,
        pointer: pointer(),
        button: PointerButton::Primary,
        hit: hit(),
        duration: Duration::ZERO,
        count: 1,
    });
    app.update();
}

fn press(app: &mut App, name: &str) {
    let entity = named(app, name);
    app.world_mut().trigger(PointerPress {
        entity,
        pointer: pointer(),
        button: PointerButton::Primary,
        hit: hit(),
        count: 1,
    });
    app.update();
}

fn tap(app: &mut App, key: KeyCode) {
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(key);
    app.update();
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    keys.release(key);
    keys.clear();
}

fn is_displayed(app: &mut App, name: &str) -> bool {
    let entity = named(app, name);
    app.world().get::<Node>(entity).unwrap().display != Display::None
}

#[test]
fn counter_is_off_and_medium_by_default() {
    let menu = SettingsMenuState::default();
    assert!(!menu.show_fps);
    assert_eq!(menu.fps_font_size, FpsFontSize::Medium);

    let persisted = PersistedUserSettings::default();
    assert!(!persisted.show_fps);
    assert_eq!(persisted.fps_font_size, FpsFontSize::Medium);
}

#[test]
fn settings_file_from_before_the_counter_still_loads() {
    let path = temp_settings_path("old");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, SETTINGS_BEFORE_FPS_COUNTER).unwrap();

    let (loaded, from_disk) = load_settings_from_path(&path);
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();

    assert!(from_disk, "an older file must load, not fall back");
    assert!(!loaded.show_fps);
    assert_eq!(loaded.fps_font_size, FpsFontSize::Medium);
    assert_eq!(loaded.resolution_width, 2560);
    assert!(!loaded.vsync);
    assert!(loaded.muted);
    assert!((loaded.sfx_volume - 0.4).abs() < 1e-5);
}

#[test]
fn every_font_size_survives_a_runtime_round_trip() {
    for size in FpsFontSize::ALL {
        let mut menu = SettingsMenuState::default();
        menu.apply_fps_action(SettingsAction::SetShowFps(true));
        menu.apply_fps_action(SettingsAction::SetFpsFontSize(size));
        let saved = PersistedUserSettings::from_runtime(
            &menu,
            &AudioSettings::default(),
            &KeyBindings::default(),
        );
        let (restored, _, _) = saved.into_runtime_resources();
        assert!(restored.show_fps);
        assert_eq!(restored.fps_font_size, size);
    }
    assert!(
        FpsFontSize::ALL
            .windows(2)
            .all(|pair| pair[0].px() < pair[1].px()),
        "sizes must grow in list order"
    );
}

#[test]
fn clicking_options_applies_and_saves_them_and_reset_restores_defaults() {
    let path = temp_settings_path("click");
    let mut app = settings_app(UserSettingsPersistence::with_path(path.clone(), false));

    click(&mut app, "ShowFpsBtn_true");
    assert!(menu(&app).show_fps);

    click(&mut app, "DropdownBtn_FpsFontSize");
    assert!(is_displayed(&mut app, "DropdownList_FpsFontSize"));
    click(&mut app, "DropdownOption_Extra Large");
    assert_eq!(menu(&app).fps_font_size, FpsFontSize::ExtraLarge);
    assert!(
        !is_displayed(&mut app, "DropdownList_FpsFontSize"),
        "picking an entry must close the list"
    );

    let (saved, from_disk) = load_settings_from_path(&path);
    assert!(from_disk);
    assert!(saved.show_fps);
    assert_eq!(saved.fps_font_size, FpsFontSize::ExtraLarge);

    click(&mut app, "ResetAllSettingsBtn");
    assert!(!menu(&app).show_fps);
    assert_eq!(menu(&app).fps_font_size, FpsFontSize::Medium);
    let (saved, _) = load_settings_from_path(&path);
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    assert!(!saved.show_fps);
    assert_eq!(saved.fps_font_size, FpsFontSize::Medium);
}

#[test]
fn dropdown_closes_on_escape_or_an_outside_press_without_changing_the_value() {
    let mut app = settings_app(UserSettingsPersistence::disabled());

    click(&mut app, "DropdownBtn_FpsFontSize");
    assert!(is_displayed(&mut app, "DropdownBackdrop"));
    press(&mut app, "DropdownBackdrop");
    assert_eq!(menu(&app).open_dropdown, None);
    assert!(!is_displayed(&mut app, "DropdownBackdrop"));
    assert!(!is_displayed(&mut app, "DropdownList_FpsFontSize"));

    click(&mut app, "DropdownBtn_FpsFontSize");
    tap(&mut app, KeyCode::Escape);
    assert_eq!(menu(&app).open_dropdown, None);
    assert_eq!(
        menu(&app).active_section,
        SettingsSection::Display,
        "the first Esc only closes the list"
    );
    tap(&mut app, KeyCode::Escape);
    assert_eq!(menu(&app).active_section, SettingsSection::Hub);

    assert_eq!(menu(&app).fps_font_size, FpsFontSize::Medium);
}

#[test]
fn open_dropdown_takes_the_arrow_keys_from_the_section() {
    let mut app = settings_app(UserSettingsPersistence::disabled());
    let resolution = menu(&app).selected_resolution;

    click(&mut app, "DropdownBtn_FpsFontSize");
    tap(&mut app, KeyCode::ArrowDown);
    assert_eq!(
        menu(&app).hovered,
        Some(SettingsAction::SetFpsFontSize(FpsFontSize::Large))
    );
    tap(&mut app, KeyCode::Enter);
    assert_eq!(menu(&app).fps_font_size, FpsFontSize::Large);
    assert_eq!(menu(&app).open_dropdown, None);
    assert_eq!(menu(&app).selected_resolution, resolution);

    let mut menu = SettingsMenuState::default();
    menu.toggle_dropdown(SettingsDropdown::FpsFontSize);
    menu.step_dropdown_highlight(-2);
    assert_eq!(
        menu.hovered,
        Some(SettingsAction::SetFpsFontSize(FpsFontSize::ExtraLarge)),
        "the highlight wraps past the first entry"
    );
}

#[test]
fn sampler_averages_over_quarter_second_windows() {
    let mut perf = FramePerfMonitor::default();
    let mut sampler = FpsSampler::default();
    let mut advance = |frames: u64, seconds: f64| {
        perf.total_frames += frames;
        perf.total_time_s += seconds;
        sampler.sample(&perf)
    };

    assert_eq!(advance(20, 0.24), None);
    assert_eq!(advance(5, 0.01), Some(100));
    assert_eq!(advance(10, 0.10), None, "each window starts empty");
    assert_eq!(advance(5, 0.15), Some(60));
}

#[test]
fn counter_updates_live_and_never_captures_the_pointer() {
    let mut app = settings_app(UserSettingsPersistence::disabled());
    let root = app
        .world_mut()
        .query_filtered::<Entity, With<FpsCounterRoot>>()
        .single(app.world())
        .unwrap();
    let text = app
        .world_mut()
        .query_filtered::<Entity, With<FpsCounterText>>()
        .single(app.world())
        .unwrap();
    for entity in [root, text] {
        assert_eq!(app.world().get::<Pickable>(entity), Some(&Pickable::IGNORE));
    }
    assert_eq!(
        app.world().get::<Visibility>(root),
        Some(&Visibility::Hidden)
    );

    click(&mut app, "ShowFpsBtn_true");
    app.update();
    assert_eq!(
        app.world().get::<Visibility>(root),
        Some(&Visibility::Visible)
    );
    app.world_mut()
        .resource_mut::<SettingsMenuState>()
        .fps_font_size = FpsFontSize::Small;
    app.update();
    assert_eq!(
        app.world().get::<TextFont>(text),
        Some(&TextFont::from_font_size(FpsFontSize::Small.px()))
    );

    // Two equal windows in a row: the text is written once, then left alone.
    let run_window = |app: &mut App| {
        let mut perf = app.world_mut().resource_mut::<FramePerfMonitor>();
        perf.total_frames += 36;
        perf.total_time_s += 0.3;
        app.update();
        let text = app.world().entity(text).get_ref::<Text>().unwrap();
        (text.0.clone(), text.last_changed())
    };
    run_window(&mut app);
    let (first, first_changed) = run_window(&mut app);
    let (second, second_changed) = run_window(&mut app);
    assert_eq!(first, "120 FPS");
    assert_eq!(second, first);
    assert_eq!(second_changed, first_changed);
}
