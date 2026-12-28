use std::collections::HashSet;

use avian3d::prelude::*;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use tracing::trace;

use crate::combat::SwingReleaseMessage;
use crate::combat::combatant::Combatant;
use crate::combat::state::{
    ActionState, AttackDef, AttackId, DamageMultiplier, HitboxShape, MoveTable,
};
use crate::telemetry::{CombatFlightRecorder, CombatLogEvent, FixedTickCounter};
use crate::world::ground::GroundState;

/// Links a sensor hurtbox entity back to its owning combatant entity.
#[derive(Component, Debug, Clone, Copy)]
pub struct HurtboxOf(pub Entity);

/// Debug visualization data for the active melee hitbox shape (drawn when `F3` is toggled).
#[derive(Debug, Clone, Copy)]
pub struct ActiveHitboxDebug {
    pub center: Vec3,
    pub rotation: Quat,
    pub shape: HitboxShape,
    pub radius: f32,
    pub half_length: f32,
    pub half_extents: Vec3,
    pub is_shockwave_ring: bool,
    pub ring_radius: f32,
    pub unblockable: bool,
}

/// Tracks entities already struck by the current attack swing so each swing deals damage
/// at most once per target. Cleared whenever a new attack begins or combo advances.
#[derive(Component, Debug, Default, Clone)]
pub struct ActiveSwingTracker {
    pub already_hit: HashSet<Entity>,
    pub active_debug: Option<ActiveHitboxDebug>,
    cached_melee: Option<CachedMeleeCollider>,
}

#[derive(Debug, Clone)]
struct CachedMeleeCollider {
    move_id: AttackId,
    collider: Collider,
}

impl ActiveSwingTracker {
    /// Clears hit deduplication records, debug shape state, and cached collider when starting or ending a swing.
    pub fn reset(&mut self) {
        self.already_hit.clear();
        self.active_debug = None;
        self.cached_melee = None;
    }

    /// Returns the move ID whose melee collider is currently cached, if any.
    pub fn cached_melee_move(&self) -> Option<AttackId> {
        self.cached_melee.as_ref().map(|cached| cached.move_id)
    }
}

/// Buffered Bevy `0.20.1` [`Message`] emitted by `HitboxSet` and consumed by `DamageResolveSet`.
#[derive(Message, Debug, Clone)]
pub struct HitAttemptMessage {
    pub attacker: Entity,
    pub defender: Entity,
    pub move_id: AttackId,
    pub damage: f32,
    pub poise_damage: f32,
    pub parryable: bool,
    pub unblockable: bool,
    pub hit_point: Vec3,
    pub attack_dir: Vec3,
}

/// Computes the world-space melee hitbox center and capsule orientation aligned along the
/// attacker's horizontal forward axis.
pub fn compute_hitbox_transform(
    attacker_tf: &Transform,
    forward_offset: f32,
    height: f32,
) -> (Vec3, Quat) {
    let forward =
        Vec3::new(attacker_tf.forward().x, 0.0, attacker_tf.forward().z).normalize_or_zero();
    let center = Vec3::new(
        attacker_tf.translation.x + forward.x * forward_offset,
        height,
        attacker_tf.translation.z + forward.z * forward_offset,
    );
    let rot = attacker_tf.rotation * Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
    (center, rot)
}

fn build_melee_collider(def: &AttackDef) -> Collider {
    match def.hitbox_shape {
        HitboxShape::ForwardCapsule | HitboxShape::WideArc => {
            Collider::capsule(def.hitbox_radius, def.hitbox_half_length * 2.0)
        }
        HitboxShape::TightBox => {
            let half = Vec3::new(
                def.hitbox_radius,
                def.hitbox_radius * 0.85,
                def.hitbox_half_length,
            );
            Collider::cuboid(half.x * 2.0, half.y * 2.0, half.z * 2.0)
        }
        HitboxShape::VerticalCleave => {
            let half = Vec3::new(def.hitbox_radius, 1.40, def.hitbox_half_length);
            Collider::cuboid(half.x * 2.0, half.y * 2.0, half.z * 2.0)
        }
        HitboxShape::PerimeterSpin => Collider::cylinder(def.hitbox_radius, 1.8),
    }
}

fn melee_hitbox_pose(attacker_tf: &Transform, def: &AttackDef) -> (Vec3, Quat, Vec3) {
    let forward =
        Vec3::new(attacker_tf.forward().x, 0.0, attacker_tf.forward().z).normalize_or_zero();
    let center = Vec3::new(
        attacker_tf.translation.x + forward.x * def.hitbox_forward_offset,
        def.hitbox_height,
        attacker_tf.translation.z + forward.z * def.hitbox_forward_offset,
    );
    match def.hitbox_shape {
        HitboxShape::ForwardCapsule => {
            let rot = attacker_tf.rotation * Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
            (
                center,
                rot,
                Vec3::new(def.hitbox_radius, def.hitbox_half_length, def.hitbox_radius),
            )
        }
        HitboxShape::WideArc => {
            // Oriented laterally along local X so cleaves sweep wide across the frontal arc.
            let rot = attacker_tf.rotation * Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
            (
                center,
                rot,
                Vec3::new(def.hitbox_half_length, def.hitbox_radius, def.hitbox_radius),
            )
        }
        HitboxShape::TightBox => {
            let half = Vec3::new(
                def.hitbox_radius,
                def.hitbox_radius * 0.85,
                def.hitbox_half_length,
            );
            (center, attacker_tf.rotation, half)
        }
        HitboxShape::VerticalCleave => {
            // Tall, narrow vertical cleave cuboid so timed side-rolls cleanly escape.
            let half = Vec3::new(def.hitbox_radius, 1.40, def.hitbox_half_length);
            (center, attacker_tf.rotation, half)
        }
        HitboxShape::PerimeterSpin => (
            center,
            Quat::IDENTITY,
            Vec3::new(def.hitbox_radius, 0.9, def.hitbox_radius),
        ),
    }
}

fn cached_melee_collider<'a>(
    slot: &'a mut Option<CachedMeleeCollider>,
    move_id: AttackId,
    def: &AttackDef,
) -> &'a Collider {
    let needs_rebuild = slot.as_ref().is_none_or(|cached| cached.move_id != move_id);
    if needs_rebuild {
        *slot = Some(CachedMeleeCollider {
            move_id,
            collider: build_melee_collider(def),
        });
    }
    &slot
        .as_ref()
        .expect("melee collider must be cached")
        .collider
}

/// Builds the exact world-space collider, transform, and debug extents for `def.hitbox_shape`.
pub fn build_melee_hitbox_shape(
    attacker_tf: &Transform,
    def: &AttackDef,
) -> (Collider, Vec3, Quat, Vec3) {
    let (center, rot, half_extents) = melee_hitbox_pose(attacker_tf, def);
    (build_melee_collider(def), center, rot, half_extents)
}

/// Query tuple for combatants whose active attack windows are evaluated in [`hitbox_detection_system`].
type AttackerHitboxQuery<'a> = (
    Entity,
    &'a Combatant,
    &'a Transform,
    &'a mut ActionState,
    &'a mut ActiveSwingTracker,
    Option<&'a DamageMultiplier>,
    Option<&'a GroundState>,
);

/// Bundled message writers & telemetry for [`hitbox_detection_system`].
#[derive(SystemParam)]
pub struct HitboxOutputs<'w> {
    recorder: ResMut<'w, CombatFlightRecorder>,
    hit_writer: MessageWriter<'w, HitAttemptMessage>,
    release_writer: MessageWriter<'w, SwingReleaseMessage>,
}

/// Runs inside `FixedUpdate` (`SimSet::Hitbox`): evaluates active melee hitboxes (or Vaelor's
/// expanding `1.5..8.5m` ash shockwave ring) via Avian3D
/// `SpatialQuery::shape_intersections_callback`, deduplicates against [`ActiveSwingTracker`],
/// and emits [`HitAttemptMessage`]s.
pub fn hitbox_detection_system(
    tick: Res<FixedTickCounter>,
    moves: Res<MoveTable>,
    spatial_query: SpatialQuery,
    hurtboxes: Query<(&HurtboxOf, &GlobalTransform)>,
    mut out: HitboxOutputs,
    mut attackers: Query<AttackerHitboxQuery>,
) {
    let recorder = &mut out.recorder;
    let hit_writer = &mut out.hit_writer;
    let release_writer = &mut out.release_writer;
    for (attacker_entity, combatant, tf, mut state, mut tracker, dmg_mult, ground) in &mut attackers
    {
        let ActionState::Attack {
            move_id,
            elapsed,
            ref mut hitbox_opened,
            ref mut hitbox_closed,
            ..
        } = *state
        else {
            if tracker.active_debug.is_some() {
                tracker.active_debug = None;
            }
            continue;
        };

        let def = moves.get(move_id);
        let in_window = elapsed >= def.active_start && elapsed <= def.active_end;

        if in_window && !*hitbox_opened {
            *hitbox_opened = true;
            release_writer.write(SwingReleaseMessage {
                entity: attacker_entity,
                kind: combatant.kind,
                move_id,
                position: tf.translation,
            });
            trace!(
                target: "ashbound::hitbox",
                tick = tick.tick,
                actor = %combatant.name,
                move_id = move_id.as_str(),
                "Hitbox window OPEN"
            );
            recorder.record(
                tick.tick,
                tick.time_s,
                CombatLogEvent::HitboxWindow {
                    actor: combatant.name.to_string(),
                    move_id: move_id.as_str().to_string(),
                    open: true,
                },
            );
        }

        if !in_window {
            if tracker.active_debug.is_some() {
                tracker.active_debug = None;
            }
            if *hitbox_opened && !*hitbox_closed && elapsed > def.active_end {
                *hitbox_closed = true;
                trace!(
                    target: "ashbound::hitbox",
                    tick = tick.tick,
                    actor = %combatant.name,
                    move_id = move_id.as_str(),
                    "Hitbox window CLOSE"
                );
                recorder.record(
                    tick.tick,
                    tick.time_s,
                    CombatLogEvent::HitboxWindow {
                        actor: combatant.name.to_string(),
                        move_id: move_id.as_str().to_string(),
                        open: false,
                    },
                );
            }
            continue;
        }

        let target_layer = combatant.faction().target_hurtbox_layer();
        let filter = SpatialQueryFilter::from_mask([target_layer]);
        // Hitbox heights are authored relative to the floor the attacker stands on.
        let floor_y = ground.map_or(0.0, |g| g.floor_y);
        let mult = dmg_mult.map(|m| m.0).unwrap_or(1.0);
        let attack_dir = Vec3::new(tf.forward().x, 0.0, tf.forward().z).normalize_or_zero();

        if def.shockwave_ring {
            let progress = ((elapsed - def.active_start)
                / (def.active_end - def.active_start).max(0.01))
            .clamp(0.0, 1.0);
            let (r_start, r_end) = move_id.shockwave_radius_range();
            let ring_radius = r_start + progress * (r_end - r_start);
            let ring_center = Vec3::new(
                tf.translation.x,
                floor_y + def.hitbox_height,
                tf.translation.z,
            );
            let query_shape = Collider::cylinder(ring_radius, 1.8);

            tracker.active_debug = Some(ActiveHitboxDebug {
                center: ring_center,
                rotation: Quat::IDENTITY,
                shape: HitboxShape::PerimeterSpin,
                radius: ring_radius,
                half_length: 0.9,
                half_extents: Vec3::new(ring_radius, 0.9, ring_radius),
                is_shockwave_ring: true,
                ring_radius,
                unblockable: def.unblockable,
            });

            spatial_query.shape_intersections_callback(
                &query_shape,
                ring_center,
                Quat::IDENTITY,
                &filter,
                |hb_entity| {
                    let Ok((HurtboxOf(defender), hb_gtf)) = hurtboxes.get(hb_entity) else {
                        return true;
                    };
                    if *defender == attacker_entity || !tracker.already_hit.insert(*defender) {
                        return true;
                    }
                    let hb_pos = hb_gtf.translation();
                    hit_writer.write(HitAttemptMessage {
                        attacker: attacker_entity,
                        defender: *defender,
                        move_id,
                        damage: def.damage * mult,
                        poise_damage: def.poise_damage,
                        parryable: def.parryable,
                        unblockable: def.unblockable,
                        hit_point: hb_pos,
                        attack_dir: (hb_pos - ring_center).normalize_or_zero(),
                    });
                    true
                },
            );
        } else {
            let (mut center, rot, half_extents) = melee_hitbox_pose(tf, def);
            center.y += floor_y;

            tracker.active_debug = Some(ActiveHitboxDebug {
                center,
                rotation: rot,
                shape: def.hitbox_shape,
                radius: def.hitbox_radius,
                half_length: def.hitbox_half_length,
                half_extents,
                is_shockwave_ring: false,
                ring_radius: 0.0,
                unblockable: def.unblockable,
            });

            let ActiveSwingTracker {
                already_hit,
                cached_melee,
                ..
            } = &mut *tracker;
            let shape = cached_melee_collider(cached_melee, move_id, def);
            spatial_query.shape_intersections_callback(shape, center, rot, &filter, |hb_entity| {
                let Ok((HurtboxOf(defender), hb_gtf)) = hurtboxes.get(hb_entity) else {
                    return true;
                };
                if *defender == attacker_entity || !already_hit.insert(*defender) {
                    return true;
                }
                trace!(
                    target: "ashbound::hitbox",
                    tick = tick.tick,
                    attacker = %combatant.name,
                    defender = ?defender,
                    move_id = move_id.as_str(),
                    "Hurtbox overlap detected"
                );
                hit_writer.write(HitAttemptMessage {
                    attacker: attacker_entity,
                    defender: *defender,
                    move_id,
                    damage: def.damage * mult,
                    poise_damage: def.poise_damage,
                    parryable: def.parryable,
                    unblockable: def.unblockable,
                    hit_point: hb_gtf.translation(),
                    attack_dir,
                });
                true
            });
        }
    }
}
