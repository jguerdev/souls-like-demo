//! Lock-on: choosing, keeping, and switching the target the camera frames.

use avian3d::prelude::*;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use tracing::info;

use crate::camera::{
    CameraRig, LOCK_ON_ACQUIRE_RANGE, LOCK_ON_BREAK_RANGE, compute_horizontal_basis,
};
use crate::combat::state::{ActionState, BossCutsceneState};
use crate::combat::{GameLayer, LockOnTarget};
use crate::input::PlayerInputState;
use crate::player::Player;

/// Range within which the lock jumps to another enemy when the current one dies.
const CHAIN_RANGE: f32 = 12.0;

/// Seconds a locked target may stay behind a wall before the lock breaks.
const LOST_SIGHT_S: f32 = 1.5;

/// Accumulated horizontal camera input that counts as a switching flick.
const FLICK_THRESHOLD: f32 = 24.0;

/// How quickly accumulated flick input fades (1/s).
const FLICK_DECAY: f32 = 9.0;

/// Shortest time between two switches (seconds).
const SWITCH_COOLDOWN_S: f32 = 0.35;

/// A living, visible enemy that could be locked onto.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LockCandidate {
    pub entity: Entity,
    /// Horizontal offset from the player.
    pub offset: Vec3,
}

impl LockCandidate {
    fn distance(&self) -> f32 {
        self.offset.length()
    }

    /// Signed angle from the view direction in radians, positive to the right.
    fn angle(&self, forward: Vec3, right: Vec3) -> f32 {
        self.offset.dot(right).atan2(self.offset.dot(forward))
    }
}

/// Picks the best new target: close, and preferably near the middle of the view.
pub fn pick_lock_target(yaw: f32, candidates: &[LockCandidate], range: f32) -> Option<Entity> {
    let (forward, right) = compute_horizontal_basis(yaw);
    let cost = |c: &LockCandidate| c.distance() * (1.0 + c.angle(forward, right).abs());
    candidates
        .iter()
        .filter(|c| c.distance() <= range)
        .min_by(|a, b| cost(a).total_cmp(&cost(b)))
        .map(|c| c.entity)
}

/// Picks the next target to the right (`side > 0`) or left of `current`.
pub fn pick_switch_target(
    yaw: f32,
    candidates: &[LockCandidate],
    current: Entity,
    side: f32,
) -> Option<Entity> {
    let (forward, right) = compute_horizontal_basis(yaw);
    let from = candidates
        .iter()
        .find(|c| c.entity == current)?
        .angle(forward, right);
    candidates
        .iter()
        .filter(|c| c.entity != current && c.distance() <= LOCK_ON_ACQUIRE_RANGE)
        .map(|c| (c.entity, (c.angle(forward, right) - from) * side.signum()))
        .filter(|(_, turn)| *turn > 0.0)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(entity, _)| entity)
}

/// Transient lock-on bookkeeping.
#[derive(Default)]
pub(super) struct LockMemory {
    flick: f32,
    switch_cooldown: f32,
    unseen_s: f32,
}

#[derive(SystemParam)]
pub(super) struct LockTargets<'w, 's> {
    spatial: SpatialQuery<'w, 's>,
    targets: Query<
        'w,
        's,
        (
            Entity,
            &'static Transform,
            &'static LockOnTarget,
            Option<&'static ActionState>,
        ),
        Without<Player>,
    >,
}

impl LockTargets<'_, '_> {
    fn is_visible(&self, from: Vec3, to: Vec3) -> bool {
        let eye = Vec3::Y * 0.6;
        let offset = to - from;
        Dir3::new(offset).is_ok_and(|dir| {
            self.spatial
                .cast_ray(
                    from + eye,
                    dir,
                    offset.length(),
                    true,
                    &SpatialQueryFilter::from_mask([GameLayer::World]),
                )
                .is_none()
        })
    }

    /// Living targets the player could see from `from`.
    fn candidates(&self, from: Vec3) -> Vec<LockCandidate> {
        self.targets
            .iter()
            .filter(|(_, tf, _, state)| {
                !state.is_some_and(|s| s.is_dead())
                    && tf.translation.distance(from) <= LOCK_ON_BREAK_RANGE
                    && self.is_visible(from, tf.translation)
            })
            .map(|(entity, tf, ..)| LockCandidate {
                entity,
                offset: (tf.translation - from).with_y(0.0),
            })
            .collect()
    }
}

/// Toggles the lock on request, moves it on a camera flick or when the target dies, and drops it
/// when the target gets out of range or stays out of sight.
pub(super) fn update_lock_on_target(
    time: Res<Time>,
    cutscene: Option<Res<BossCutsceneState>>,
    mut input: ResMut<PlayerInputState>,
    player_q: Query<&Transform, With<Player>>,
    lock: LockTargets,
    mut cam_q: Query<&mut CameraRig>,
    mut memory: Local<LockMemory>,
) {
    let (Ok(player_tf), Ok(mut rig)) = (player_q.single(), cam_q.single_mut()) else {
        return;
    };
    if cutscene.as_deref().is_some_and(|c| c.active) {
        rig.locked_target = None;
        rig.yaw = 0.0;
        rig.pitch = 0.24;
        input.lock_on_just_pressed = false;
        return;
    }

    let from = player_tf.translation;
    let dt = time.delta_secs().min(0.1);
    let toggled = std::mem::take(&mut input.lock_on_just_pressed);

    let Some(locked) = rig.locked_target else {
        *memory = LockMemory::default();
        if toggled {
            acquire(&lock, from, player_tf, &mut rig);
        }
        return;
    };
    if toggled {
        rig.locked_target = None;
        info!(target: "ashbound::camera", "Lock-on disengaged");
        return;
    }

    let candidates = lock.candidates(from);
    let (alive, in_range) = lock
        .targets
        .get(locked)
        .map(|(_, tf, _, state)| {
            (
                !state.is_some_and(|s| s.is_dead()),
                tf.translation.distance(from) <= LOCK_ON_BREAK_RANGE,
            )
        })
        .unwrap_or((false, false));
    if !alive {
        rig.locked_target = pick_lock_target(rig.yaw, &candidates, CHAIN_RANGE);
        info!(target: "ashbound::camera", next = ?rig.locked_target, "Locked target is gone");
        *memory = LockMemory::default();
        return;
    }

    if candidates.iter().any(|c| c.entity == locked) {
        memory.unseen_s = 0.0;
    } else {
        memory.unseen_s += dt;
    }
    if !in_range || memory.unseen_s > LOST_SIGHT_S {
        rig.locked_target = None;
        info!(target: "ashbound::camera", in_range, "Lock-on broken");
        return;
    }

    memory.switch_cooldown = (memory.switch_cooldown - dt).max(0.0);
    memory.flick = memory.flick * (1.0 - FLICK_DECAY * dt).max(0.0) + input.camera_delta.x;
    if memory.flick.abs() >= FLICK_THRESHOLD && memory.switch_cooldown <= 0.0 {
        let side = memory.flick;
        memory.flick = 0.0;
        memory.switch_cooldown = SWITCH_COOLDOWN_S;
        if let Some(next) = pick_switch_target(rig.yaw, &candidates, locked, side) {
            rig.locked_target = Some(next);
            info!(target: "ashbound::camera", target = ?next, "Lock-on switched");
        }
    }
}

/// Locks the best target in range, or recenters the camera behind the player.
fn acquire(lock: &LockTargets, from: Vec3, player_tf: &Transform, rig: &mut CameraRig) {
    rig.locked_target = pick_lock_target(rig.yaw, &lock.candidates(from), LOCK_ON_ACQUIRE_RANGE);
    if let Some(target) = rig.locked_target {
        info!(target: "ashbound::camera", ?target, "Lock-on acquired");
    } else {
        let forward = player_tf.forward().as_vec3();
        rig.yaw = (-forward.x).atan2(-forward.z);
        rig.pitch = 0.24;
        info!(target: "ashbound::camera", "No lock-on target in range; recentered camera");
    }
}
