//! Regular enemies: they guard a spot, chase an intruder, and go home when they lose interest.

use avian3d::prelude::*;
use bevy::ecs::query::QueryData;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use tracing::{debug, info, warn};

use crate::combat::combatant::{Combatant, CombatantKind};
use crate::combat::hitbox::{ActiveSwingTracker, HurtboxOf};
use crate::combat::state::{ActionState, AttackDef, DamageMultiplier, HitReaction, MoveTable};
use crate::combat::vitals::{Health, Poise};
use crate::combat::{GameLayer, LockOnTarget, SwingStartedMessage};
use crate::enemy::EnemyBody;
use crate::enemy::archetype::{EnemyArchetype, EnemyTable};
use crate::enemy::attack::{EnemyAttackStart, begin_enemy_attack};
use crate::enemy::reaction::tick_reaction;
use crate::player::Player;
use crate::telemetry::{CombatFlightRecorder, FixedTickCounter};
use crate::world::encounter::BossEncounter;
use crate::world::ground::GroundState;
use crate::world::level::LevelDef;
use crate::world::respawn::WorldResetMessage;

/// Capsule shared by all human-sized mobs.
const MOB_CENTER_Y: f32 = 0.94;
const MOB_RADIUS: f32 = 0.42;
const MOB_CAPSULE_LENGTH: f32 = 1.04;

/// Mobs that may swing at once, so groups stay readable and fair.
const MAX_SIMULTANEOUS_ATTACKERS: usize = 1;

/// Attack direction locks this long before the hit, rewarding a sidestep.
const TRACKING_CUTOFF_S: f32 = 0.18;

/// Largest angle to the target at which a swing may begin (degrees).
const ATTACK_ANGLE_DEG: f32 = 30.0;

/// Seconds without line of sight before the chase is abandoned.
const LOSE_SIGHT_S: f32 = 4.0;

/// Seconds allowed for walking home before snapping there.
const RETURN_TIMEOUT_S: f32 = 20.0;

/// Distance (meters) mobs keep between each other.
const SEPARATION_M: f32 = 1.4;

/// Deepest drop (meters) a mob willingly steps down.
const MAX_STEP_DOWN: f32 = 1.0;

/// What a mob is currently trying to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MobMode {
    #[default]
    Idle,
    Chase,
    Return,
}

/// Brain of a regular enemy.
#[derive(Component, Debug, Clone)]
pub struct Mob {
    pub archetype: EnemyArchetype,
    pub mode: MobMode,
    /// Feet position and yaw it guards.
    pub home: Vec3,
    pub home_yaw: f32,
    pub attack_cooldown: f32,
    /// Time since the current mode's timer was last cleared: unseen target, or walking home.
    mode_timer: f32,
    last_hp: f32,
    strafe_dir: f32,
    rng_state: u64,
}

impl Mob {
    fn new(archetype: EnemyArchetype, home: Vec3, home_yaw: f32, seed: u64) -> Self {
        Self {
            mode: MobMode::Idle,
            home,
            home_yaw,
            attack_cooldown: 0.0,
            mode_timer: 0.0,
            last_hp: archetype.max_hp,
            strafe_dir: if seed.is_multiple_of(2) { 1.0 } else { -1.0 },
            rng_state: 0x9E37_79B9_7F4A_7C15 ^ seed.wrapping_mul(0x2545_F491_4F6C_DD1D),
            archetype,
        }
    }

    fn set_mode(&mut self, mode: MobMode, name: &str, tick: &FixedTickCounter) {
        if self.mode == mode {
            return;
        }
        debug!(target: "ashbound::boss_ai", tick = tick.tick, mob = name, from = ?self.mode, to = ?mode, "Mob mode changed");
        self.mode = mode;
        self.mode_timer = 0.0;
        if mode == MobMode::Chase {
            self.attack_cooldown = self.attack_cooldown.max(0.35);
        }
    }
}

/// Spawns every enemy listed in the level.
pub(super) fn spawn_level_mobs(
    mut commands: Commands,
    level: Res<LevelDef>,
    table: Res<EnemyTable>,
) {
    for (i, spawn) in level.enemies.iter().enumerate() {
        let Some(archetype) = table.archetypes.get(&spawn.kind) else {
            warn!(target: "ashbound::startup", kind = %spawn.kind, "Unknown enemy kind in level; skipped");
            continue;
        };
        spawn_mob(
            &mut commands,
            archetype,
            Vec3::from(spawn.at),
            spawn.yaw_deg.to_radians(),
            i as u64 + 1,
        );
    }
    info!(target: "ashbound::startup", count = level.enemies.len(), "Spawned level enemies");
}

/// Spawns one mob standing at `feet`. `seed` varies its decisions and numbers its name.
pub fn spawn_mob(
    commands: &mut Commands,
    archetype: &EnemyArchetype,
    feet: Vec3,
    yaw: f32,
    seed: u64,
) -> Entity {
    let name = format!("{} {seed}", archetype.name);
    let mut ground = GroundState::default();
    ground.place_at(feet.y);
    commands
        .spawn((
            Name::new(name.clone()),
            Mob::new(archetype.clone(), feet, yaw, seed),
            (
                Combatant::new(CombatantKind::Minion, name),
                archetype.traits(),
            ),
            DamageMultiplier(1.0),
            LockOnTarget { lock_height: 1.35 },
            ActionState::Locomotion,
            Health::new(archetype.max_hp),
            Poise::new(archetype.max_poise, archetype.poise_reset_s),
            ActiveSwingTracker::default(),
            HitReaction::default(),
            (
                RigidBody::Kinematic,
                Collider::capsule(MOB_RADIUS, MOB_CAPSULE_LENGTH),
                CollisionLayers::new(
                    GameLayer::EnemyBody,
                    [GameLayer::World, GameLayer::PlayerBody],
                ),
            ),
            EnemyBody::new(MOB_CENTER_Y, MOB_RADIUS, yaw),
            ground,
            Transform::from_translation(feet + Vec3::Y * MOB_CENTER_Y)
                .with_rotation(Quat::from_rotation_y(yaw)),
        ))
        .with_children(|parent| {
            parent.spawn((
                Name::new("MobHurtbox"),
                HurtboxOf(parent.target_entity()),
                Collider::capsule(0.46, 1.05),
                Sensor,
                CollisionLayers::new(GameLayer::EnemyHurtbox, LayerMask::ALL),
                Transform::IDENTITY,
            ));
        })
        .id()
}

/// Everything a mob's brain reads and writes about itself.
#[derive(QueryData)]
#[query_data(mutable)]
pub(super) struct MobActor {
    entity: Entity,
    combatant: &'static Combatant,
    tf: &'static Transform,
    ground: &'static GroundState,
    mob: &'static mut Mob,
    body: &'static mut EnemyBody,
    state: &'static mut ActionState,
    hp: &'static mut Health,
    poise: &'static mut Poise,
    swing: &'static mut ActiveSwingTracker,
}

/// Read-only surroundings for [`mob_ai_system`].
#[derive(SystemParam)]
pub(super) struct MobAiContext<'w, 's> {
    time: Res<'w, Time<Fixed>>,
    tick: Res<'w, FixedTickCounter>,
    moves: Res<'w, MoveTable>,
    encounter: Res<'w, BossEncounter>,
    spatial: SpatialQuery<'w, 's>,
}

impl MobAiContext<'_, '_> {
    fn world_ray(&self, origin: Vec3, direction: Vec3, distance: f32) -> bool {
        Dir3::new(direction).is_ok_and(|dir| {
            self.spatial
                .cast_ray(
                    origin,
                    dir,
                    distance,
                    true,
                    &SpatialQueryFilter::from_mask([GameLayer::World]),
                )
                .is_some()
        })
    }

    /// Whether no wall stands between two points.
    fn line_of_sight(&self, from: Vec3, to: Vec3) -> bool {
        !self.world_ray(from, to - from, from.distance(to))
    }

    /// Stops `velocity` at the edge of a drop deeper than [`MAX_STEP_DOWN`].
    fn stay_on_floor(&self, feet: Vec3, velocity: Vec3) -> Vec3 {
        let ahead = feet + velocity.normalize_or_zero() * 0.7 + Vec3::Y;
        if velocity == Vec3::ZERO || self.world_ray(ahead, Vec3::NEG_Y, 1.0 + MAX_STEP_DOWN) {
            velocity
        } else {
            Vec3::ZERO
        }
    }
}

/// Deterministic 60 Hz brain for every regular enemy.
pub(super) fn mob_ai_system(
    ctx: MobAiContext,
    mut recorder: ResMut<CombatFlightRecorder>,
    mut swings: MessageWriter<SwingStartedMessage>,
    player_q: Query<(&Transform, &ActionState), With<Player>>,
    mut mobs: Query<MobActor, Without<Player>>,
) {
    let Ok((player_tf, player_state)) = player_q.single() else {
        return;
    };
    let dt = ctx.time.delta_secs();
    let tick = &*ctx.tick;
    // Nobody interrupts the duel with Vaelor.
    let player_huntable = !player_state.is_dead() && *ctx.encounter != BossEncounter::Active;
    let player_pos = player_tf.translation;

    let crowd: Vec<(Entity, Vec3)> = mobs
        .iter()
        .filter(|m| !m.state.is_dead())
        .map(|m| (m.entity, m.tf.translation))
        .collect();
    let mut attackers = mobs
        .iter()
        .filter(|m| matches!(m.state, ActionState::Attack { .. }))
        .count();

    for mut m in &mut mobs {
        let was_hit = m.hp.current < m.mob.last_hp;
        m.mob.last_hp = m.hp.current;

        if let ActionState::Dead { ref mut elapsed } = *m.state {
            *elapsed += dt;
            m.body.desired_velocity = Vec3::ZERO;
            continue;
        }
        if was_hit && player_huntable {
            m.mob.set_mode(MobMode::Chase, &m.combatant.name, tick);
        }

        let from = m.state.label();
        if let Some(reaction) = tick_reaction(&mut m.state, dt) {
            m.body.desired_velocity = reaction.velocity;
            if reaction.ended {
                m.mob.attack_cooldown = m.mob.attack_cooldown.max(0.3);
                recorder.record_transition(tick, &m.combatant.name, from, m.state.label());
            }
            continue;
        }

        let feet = Vec3::new(m.tf.translation.x, m.ground.floor_y, m.tf.translation.z);
        let to_player = (player_pos - m.tf.translation).with_y(0.0);

        if let ActionState::Attack { move_id, .. } = *m.state {
            let def = ctx.moves.get(move_id);
            let velocity = tick_mob_attack(&mut m, def, to_player, dt);
            m.body.desired_velocity = ctx.stay_on_floor(feet, velocity);
            if matches!(*m.state, ActionState::Locomotion) {
                let mob = &mut *m.mob;
                mob.attack_cooldown = mob.archetype.pick_cooldown(&mut mob.rng_state);
                mob.strafe_dir = -mob.strafe_dir;
                recorder.record_transition(tick, &m.combatant.name, from, m.state.label());
            }
            continue;
        }

        let sees_player = player_huntable && can_see(&ctx, &m, player_pos, to_player);
        update_mode(&mut m, sees_player, player_huntable, dt, tick);

        let velocity = match m.mob.mode {
            MobMode::Idle => {
                let yaw = m.mob.home_yaw;
                m.body.turn_toward(yaw, (2.0 * dt).min(1.0));
                Vec3::ZERO
            }
            MobMode::Return => {
                let home = (m.mob.home - feet).with_y(0.0);
                m.body
                    .turn_toward(yaw_of(home), (m.mob.archetype.turn_rate * dt).min(1.0));
                home.normalize_or_zero() * m.mob.archetype.walk_speed
            }
            MobMode::Chase => {
                m.mob.attack_cooldown = (m.mob.attack_cooldown - dt).max(0.0);
                m.body
                    .turn_toward(yaw_of(to_player), (m.mob.archetype.turn_rate * dt).min(1.0));
                if attackers < MAX_SIMULTANEOUS_ATTACKERS
                    && sees_player
                    && ready_to_attack(&m, to_player)
                {
                    let mob = &mut *m.mob;
                    if let Some(move_id) = mob.archetype.pick_attack(&mut mob.rng_state) {
                        attackers += 1;
                        begin_enemy_attack(
                            EnemyAttackStart {
                                entity: m.entity,
                                combatant: m.combatant,
                                position: m.tf.translation,
                                move_id,
                                lunge_dir: m.body.forward(),
                                combo_spent: true,
                            },
                            &mut m.state,
                            &mut m.swing,
                            &mut recorder,
                            &mut swings,
                            tick,
                        );
                        m.body.desired_velocity = Vec3::ZERO;
                        continue;
                    }
                }
                chase_velocity(&m.mob, to_player)
            }
        };
        let velocity = if m.mob.mode == MobMode::Idle {
            velocity
        } else {
            velocity + separation(m.entity, m.tf.translation, &crowd)
        };
        m.body.desired_velocity = ctx.stay_on_floor(feet, velocity);
    }
}

/// Yaw that faces along `direction`.
fn yaw_of(direction: Vec3) -> f32 {
    (-direction.x).atan2(-direction.z)
}

/// Whether the player is close enough, in view, and not behind a wall.
fn can_see(ctx: &MobAiContext, m: &MobActorItem, player_pos: Vec3, to_player: Vec3) -> bool {
    let stats = &m.mob.archetype;
    let distance = to_player.length();
    let height_gap = (player_pos.y - m.tf.translation.y).abs();
    // An alert mob keeps track in all directions, and a little farther.
    let (range, half_angle) = if m.mob.mode == MobMode::Chase {
        (stats.sight_range * 1.5, 180.0)
    } else {
        (stats.sight_range, stats.sight_angle_deg * 0.5)
    };
    let angle = m.body.forward().angle_between(to_player).to_degrees();
    let noticed = distance <= stats.hearing_range || (distance <= range && angle <= half_angle);
    let eye = Vec3::Y * 0.6;
    noticed && height_gap < 6.0 && ctx.line_of_sight(m.tf.translation + eye, player_pos + eye)
}

/// Switches between guarding, chasing, and going home.
fn update_mode(
    m: &mut MobActorItem,
    sees_player: bool,
    player_huntable: bool,
    dt: f32,
    tick: &FixedTickCounter,
) {
    let name = &m.combatant.name;
    let from_home = (m.tf.translation - m.mob.home).with_y(0.0).length();
    match m.mob.mode {
        MobMode::Idle => {
            if sees_player {
                m.mob.set_mode(MobMode::Chase, name, tick);
            } else if from_home > 1.0 {
                m.mob.set_mode(MobMode::Return, name, tick);
            }
        }
        MobMode::Chase => {
            m.mob.mode_timer = if sees_player {
                0.0
            } else {
                m.mob.mode_timer + dt
            };
            if !player_huntable
                || from_home > m.mob.archetype.leash_range
                || m.mob.mode_timer > LOSE_SIGHT_S
            {
                m.mob.set_mode(MobMode::Return, name, tick);
            }
        }
        MobMode::Return => {
            m.mob.mode_timer += dt;
            if from_home < 0.3 {
                m.hp.reset();
                m.poise.reset();
                m.mob.last_hp = m.hp.current;
                m.mob.set_mode(MobMode::Idle, name, tick);
            } else if sees_player && from_home < m.mob.archetype.leash_range * 0.5 {
                m.mob.set_mode(MobMode::Chase, name, tick);
            }
        }
    }
}

/// Puts mobs that could not walk home (e.g. after falling off a ledge) back at their post.
pub(super) fn recover_lost_mobs_system(
    mut mobs: Query<(&mut Mob, &mut Transform, &mut GroundState, &ActionState)>,
) {
    for (mut mob, mut tf, mut ground, state) in &mut mobs {
        if mob.mode == MobMode::Return && mob.mode_timer > RETURN_TIMEOUT_S && !state.is_dead() {
            tf.translation = mob.home + Vec3::Y * MOB_CENTER_Y;
            ground.place_at(mob.home.y);
            mob.mode_timer = 0.0;
        }
    }
}

fn ready_to_attack(m: &MobActorItem, to_player: Vec3) -> bool {
    m.mob.attack_cooldown <= 0.0
        && to_player.length() <= m.mob.archetype.attack_range
        && m.body.forward().angle_between(to_player).to_degrees() <= ATTACK_ANGLE_DEG
}

/// Runs at the player, then circles just inside striking distance while waiting for an opening.
fn chase_velocity(mob: &Mob, to_player: Vec3) -> Vec3 {
    let distance = to_player.length();
    let dir = to_player.normalize_or_zero();
    let reach = mob.archetype.attack_range;
    if distance > reach * 0.92 {
        return dir * mob.archetype.chase_speed;
    }
    let sideways = Vec3::new(-dir.z, 0.0, dir.x) * mob.strafe_dir;
    let retreat = if distance < reach * 0.6 {
        -dir
    } else {
        Vec3::ZERO
    };
    (sideways * 0.6 + retreat) * (mob.archetype.walk_speed * 0.7)
}

/// Pushes a mob away from neighbors closer than [`SEPARATION_M`].
fn separation(entity: Entity, position: Vec3, crowd: &[(Entity, Vec3)]) -> Vec3 {
    crowd
        .iter()
        .filter(|(other, _)| *other != entity)
        .map(|(_, other)| {
            let away = (position - *other).with_y(0.0);
            let overlap = (SEPARATION_M - away.length()).max(0.0) / SEPARATION_M;
            away.normalize_or_zero() * (overlap * 2.6)
        })
        .sum()
}

/// Advances a swing by one tick and returns the lunge velocity.
fn tick_mob_attack(m: &mut MobActorItem, def: &AttackDef, to_player: Vec3, dt: f32) -> Vec3 {
    let ActionState::Attack {
        ref mut elapsed,
        ref mut lunge_dir,
        ..
    } = *m.state
    else {
        return Vec3::ZERO;
    };
    *elapsed += dt;
    if *elapsed < def.active_start - TRACKING_CUTOFF_S {
        m.body
            .turn_toward(yaw_of(to_player), (m.mob.archetype.turn_rate * dt).min(1.0));
        *lunge_dir = m.body.forward();
    }
    let velocity = if (def.lunge_start..=def.lunge_end).contains(&*elapsed) {
        *lunge_dir * def.lunge_speed
    } else {
        Vec3::ZERO
    };
    if *elapsed >= def.total_duration {
        *m.state = ActionState::Locomotion;
        m.swing.reset();
    }
    velocity
}

type MobResetQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Mob,
        &'static mut EnemyBody,
        &'static mut GroundState,
        &'static mut Transform,
        &'static mut ActionState,
        &'static mut Health,
        &'static mut Poise,
        &'static mut ActiveSwingTracker,
        &'static mut HitReaction,
    ),
>;

/// Revives every mob at its post after the player respawns or restarts the duel.
pub(super) fn reset_mobs_system(
    mut resets: MessageReader<WorldResetMessage>,
    mut mobs: MobResetQuery,
) {
    if resets.read().count() == 0 {
        return;
    }
    for (
        mut mob,
        mut body,
        mut ground,
        mut tf,
        mut state,
        mut hp,
        mut poise,
        mut swing,
        mut react,
    ) in &mut mobs
    {
        hp.reset();
        poise.reset();
        swing.reset();
        react.reset();
        *state = ActionState::Locomotion;
        body.halt();
        body.facing_yaw = mob.home_yaw;
        ground.place_at(mob.home.y);
        tf.translation = mob.home + Vec3::Y * body.center_y;
        tf.rotation = Quat::from_rotation_y(mob.home_yaw);
        mob.mode = MobMode::Idle;
        mob.mode_timer = 0.0;
        mob.attack_cooldown = 0.0;
        mob.last_hp = hp.current;
    }
}
