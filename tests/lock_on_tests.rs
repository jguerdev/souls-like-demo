use ashbound::camera::lock_on::{LockCandidate, pick_lock_target, pick_switch_target};
use ashbound::combat::state::BossCutsceneState;
use ashbound::ui::{BossHealthHud, GameplayHudRoot, sync_cutscene_hud_visibility};
use ashbound::world::encounter::BossEncounter;
use bevy::prelude::*;

/// Candidates at the given `(x, z)` offsets; at yaw 0 the camera looks along `-Z`.
fn candidates(offsets: &[(f32, f32)]) -> Vec<LockCandidate> {
    let mut world = World::new();
    offsets
        .iter()
        .map(|&(x, z)| LockCandidate {
            entity: world.spawn_empty().id(),
            offset: Vec3::new(x, 0.0, z),
        })
        .collect()
}

#[test]
fn acquiring_prefers_close_targets_in_view() {
    let c = candidates(&[(0.0, 4.0), (0.5, -6.0), (0.0, -15.0)]);
    assert_eq!(
        pick_lock_target(0.0, &c, 24.0),
        Some(c[1].entity),
        "a nearby enemy in view beats a closer one behind the camera"
    );
    assert_eq!(pick_lock_target(0.0, &c[..1], 24.0), Some(c[0].entity));
    assert_eq!(pick_lock_target(0.0, &c[2..], 12.0), None, "out of range");
    assert_eq!(pick_lock_target(0.0, &[], 24.0), None);
}

#[test]
fn switching_moves_to_the_neighbor_on_that_side() {
    let c = candidates(&[(0.0, -6.0), (2.0, -6.0), (5.0, -6.0), (-3.0, -6.0)]);
    let switch = |from: usize, side: f32| pick_switch_target(0.0, &c, c[from].entity, side);
    assert_eq!(switch(0, 1.0), Some(c[1].entity));
    assert_eq!(switch(1, 1.0), Some(c[2].entity));
    assert_eq!(switch(0, -1.0), Some(c[3].entity));
    assert_eq!(switch(2, 1.0), None, "nothing further right");
}

#[test]
fn boss_bar_shows_only_during_the_fight() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .init_resource::<BossCutsceneState>()
        .init_resource::<BossEncounter>()
        .add_systems(Update, sync_cutscene_hud_visibility);
    let vitals = app
        .world_mut()
        .spawn((GameplayHudRoot, Visibility::Inherited))
        .id();
    let boss_bar = app
        .world_mut()
        .spawn((GameplayHudRoot, BossHealthHud, Visibility::Inherited))
        .id();
    for (encounter, cutscene, vitals_shown, bar_shown) in [
        (BossEncounter::Dormant, false, true, false),
        (BossEncounter::Active, false, true, true),
        (BossEncounter::Active, true, false, false),
        (BossEncounter::Defeated, false, true, false),
    ] {
        *app.world_mut().resource_mut::<BossEncounter>() = encounter;
        app.world_mut().resource_mut::<BossCutsceneState>().active = cutscene;
        app.update();
        let shown = |e| *app.world().get::<Visibility>(e).unwrap() == Visibility::Inherited;
        assert_eq!(shown(vitals), vitals_shown, "{encounter:?} {cutscene}");
        assert_eq!(shown(boss_bar), bar_shown, "{encounter:?} {cutscene}");
    }
}
