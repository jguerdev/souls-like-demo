//! Sounds of the world itself: wind, brazier fires, and footsteps.

use std::f32::consts::PI;

use bevy::ecs::entity::EntityHashMap;

use super::recorded::{SfxSet, TakePicker};
use super::*;
use crate::animation::locomotion::LocomotionAnimState;
use crate::arena::BrazierLight;
use crate::player::Player;
use crate::world::ground::GroundState;

const WIND_VOLUME: f32 = 0.75;
const FIRE_VOLUME: f32 = 0.8;
/// Full volume within about 3 m of a brazier, a tenth at 10 m.
const FIRE_SPATIAL_SCALE: f32 = 0.32;
/// Slowest movement that makes a sound (m/s).
const MIN_STEP_SPEED: f32 = 0.7;

/// A looping sound whose volume follows [`AudioSettings`].
#[derive(Component, Debug, Clone, Copy)]
pub struct LoopingSound {
    pub base_volume: f32,
}

/// Starts the wind once and a fire at every brazier.
pub(super) fn start_ambient_loops(
    mut commands: Commands,
    lib: Option<Res<CombatSfxLibrary>>,
    settings: Res<AudioSettings>,
    silent_braziers: Query<(Entity, &BrazierLight), Without<LoopingSound>>,
    mut wind_started: Local<bool>,
) {
    let Some(lib) = lib else {
        return;
    };
    let looping = |base_volume: f32| PlaybackSettings {
        mode: PlaybackMode::Loop,
        volume: Volume::Linear(settings.playback_volume(base_volume)),
        ..default()
    };
    if !*wind_started {
        *wind_started = true;
        commands.spawn((
            Name::new("Wind"),
            LoopingSound {
                base_volume: WIND_VOLUME,
            },
            AudioPlayer(lib.take(SfxSet::WindLoop, 0)),
            looping(WIND_VOLUME),
        ));
    }
    for (entity, light) in &silent_braziers {
        commands.entity(entity).insert((
            LoopingSound {
                base_volume: FIRE_VOLUME,
            },
            AudioPlayer(lib.take(SfxSet::FireLoop, 0)),
            PlaybackSettings {
                spatial: true,
                spatial_scale: Some(SpatialScale::new(FIRE_SPATIAL_SCALE)),
                // Different speeds keep the fires from crackling in unison.
                speed: 1.0 + 0.09 * light.phase.sin(),
                ..looping(FIRE_VOLUME)
            },
        ));
    }
}

/// Applies volume and mute changes to sounds that are already looping.
pub(super) fn sync_loop_volume(
    settings: Res<AudioSettings>,
    mut loops: Query<(
        &LoopingSound,
        Option<&mut AudioSink>,
        Option<&mut SpatialAudioSink>,
    )>,
) {
    for (sound, sink, spatial_sink) in &mut loops {
        let want = settings.playback_volume(sound.base_volume);
        let differs = |now: Volume| (now.to_linear() - want).abs() > 1e-4;
        if let Some(mut sink) = sink.filter(|s| differs(s.volume())) {
            sink.set_volume(Volume::Linear(want));
        }
        if let Some(mut sink) = spatial_sink.filter(|s| differs(s.volume())) {
            sink.set_volume(Volume::Linear(want));
        }
    }
}

/// Whether a heel came down since the last call. `right_side` remembers which half of the walk
/// cycle the character was in: the left heel lands at phase 0 and the right one at half a turn.
pub fn heel_landed(right_side: &mut Option<bool>, loco: &LocomotionAnimState) -> bool {
    let now = loco.cycle_phase >= PI;
    let changed = right_side.replace(now).is_some_and(|before| before != now);
    changed && loco.smooth_speed > MIN_STEP_SPEED
}

type Walkers<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static LocomotionAnimState,
        &'static ActionState,
        &'static Transform,
        Option<&'static GroundState>,
        Has<Player>,
        Has<BossVaelor>,
    ),
>;

/// Plays footsteps on the frames where the animated heels land, with mail shifting every second
/// step.
pub(super) fn play_footsteps(
    mut commands: Commands,
    lib: Option<Res<CombatSfxLibrary>>,
    settings: Res<AudioSettings>,
    mut takes: ResMut<TakePicker>,
    walkers: Walkers,
    mut sides: Local<EntityHashMap<Option<bool>>>,
) {
    let Some(lib) = lib else {
        return;
    };
    for (entity, loco, state, transform, ground, is_player, is_boss) in &walkers {
        let side = sides.entry(entity).or_default();
        let landed = heel_landed(side, loco);
        let walking = matches!(state, ActionState::Locomotion) && ground.is_none_or(|g| g.grounded);
        if !landed || !walking {
            continue;
        }
        let set = if is_boss {
            SfxSet::BossFootstep
        } else {
            SfxSet::Footstep
        };
        let effort = (loco.smooth_speed / 6.0).clamp(0.45, 1.0);
        let at = (!is_player).then_some(transform.translation);
        spawn_take(
            &mut commands,
            &lib,
            &mut takes,
            set,
            settings.playback_volume(effort),
            at,
        );
        if *side == Some(true) {
            let volume = settings.playback_volume(effort);
            spawn_take(
                &mut commands,
                &lib,
                &mut takes,
                SfxSet::ArmorMove,
                volume,
                at,
            );
        }
    }
}
