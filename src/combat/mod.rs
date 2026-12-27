pub mod damage;
pub mod hitbox;
pub mod input_buffer;
pub mod state;
pub mod vitals;

use avian3d::prelude::*;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use tracing::{debug, info};

use crate::arena::ARENA_RADIUS;
use crate::combat::damage::{
    DamageAppliedMessage, DodgeEvadeMessage, HealAppliedMessage, ParrySuccessMessage,
    RiposteImpactMessage, RipostePulloutMessage, StaggeredMessage, damage_resolve_system,
};
use crate::combat::hitbox::{
    ActiveSwingTracker, HitAttemptMessage, HurtboxOf, hitbox_detection_system,
};
use crate::combat::input_buffer::{BufferedAction, InputBuffer, buffer_player_inputs_system};
use crate::combat::state::{
    ActionState, AttackId, BossCutsceneBeatMessage, BossCutsceneMessage, BossCutsceneState,
    BossCutsceneSwordMessage, CombatConfig, CombatantRole, DamageMultiplier, HitReaction,
    HitstopState, MoveTable, NearMissTracker, can_riposte_target,
};
use crate::combat::vitals::{HealingFlask, Health, Poise, Stamina, vitals_tick_system};
use crate::player::{DummyBossAnchor, Player, PlayerLocomotion};
use crate::telemetry::{CombatFlightRecorder, CombatLogEvent, FixedTickCounter, SimSet};

/// Explicit Avian3D collision layers used for world geometry, character bodies,
/// and melee combat hurtbox/hitbox spatial queries.
#[derive(PhysicsLayer, Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameLayer {
    #[default]
    Default,
    /// Arena floor, perimeter parapet walls, and Gothic pillars.
    World,
    /// Player kinematic movement capsule.
    PlayerBody,
    /// Boss kinematic movement capsule.
    BossBody,
    /// Player combat hurtbox sensor.
    PlayerHurtbox,
    /// Boss combat hurtbox sensor.
    BossHurtbox,
}

/// Marks an entity as a valid Souls-style Lock-On target.
#[derive(Component, Debug, Clone, Copy)]
pub struct LockOnTarget {
    /// Vertical offset above the entity's transform origin where the camera & reticle aim.
    pub lock_height: f32,
}

impl Default for LockOnTarget {
    fn default() -> Self {
        Self { lock_height: 1.55 }
    }
}

/// Shared horizontal camera orientation basis read by `FixedUpdate` movement systems
/// so player locomotion stays decoupled from GPU/window `Camera3d` entities.
#[derive(Resource, Debug, Clone, Copy)]
pub struct CameraBasis {
    pub forward_xz: Vec3,
    pub right_xz: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub locked_target: Option<Entity>,
}

impl Default for CameraBasis {
    fn default() -> Self {
        Self {
            forward_xz: Vec3::NEG_Z,
            right_xz: Vec3::X,
            yaw: 0.0,
            pitch: 0.22,
            locked_target: None,
        }
    }
}

/// Emitted when a player or boss begins an attack wind-up (consumed by telegraph audio cues).
#[derive(Message, Debug, Clone)]
pub struct SwingStartedMessage {
    pub entity: Entity,
    pub role: CombatantRole,
    pub move_id: AttackId,
    pub position: Vec3,
}

/// Emitted on the exact frame an attack's blade releases into its active hitbox window
/// (consumed by sword whoosh SFX and slash arc VFX so audio/VFX align with the real strike).
#[derive(Message, Debug, Clone)]
pub struct SwingReleaseMessage {
    pub entity: Entity,
    pub role: CombatantRole,
    pub move_id: AttackId,
    pub position: Vec3,
}

/// Emitted right before an unblockable flame-charged special attack strikes (`~0.40s` prior to
/// `active_start`) when Vaelor's greatsword bursts into incandescent flame (consumed by VFX & Audio).
#[derive(Message, Debug, Clone)]
pub struct FlameIgnitionMessage {
    pub entity: Entity,
    pub role: CombatantRole,
    pub move_id: AttackId,
    pub position: Vec3,
}

/// Emitted when the player starts a timed Parry deflect sweep (consumed by Audio/VFX).
#[derive(Message, Debug, Clone)]
pub struct ParryStartedMessage {
    pub entity: Entity,
    pub position: Vec3,
}

/// Emitted when the player starts a Dodge Roll (consumed by Audio/VFX).
#[derive(Message, Debug, Clone)]
pub struct DodgeStartedMessage {
    pub entity: Entity,
    pub position: Vec3,
}

/// Exact 6 solemn Paladin prayer lines spoken and captioned when initiating a Prayer heal.
pub const PRAYER_LINES: [&str; 6] = [
    "Our father in heaven",
    "Hallowed be thy name",
    "May your kingdom come",
    "Lead us not into temptation",
    "Deliver us from the evil one",
    "May your will be done",
];

/// Non-repeating shuffled bag selector for [`PRAYER_LINES`] guaranteeing consecutive prayers
/// cycle evenly through all 6 lines and never immediately repeat the same line back-to-back.
#[derive(Resource, Debug, Clone)]
pub struct PrayerLineDeck {
    order: [usize; 6],
    cursor: usize,
    last_index: Option<usize>,
    rng_state: u64,
}

impl Default for PrayerLineDeck {
    fn default() -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0xA54B_004D_7721_5599)
            ^ 0x9E37_79B9_7F4A_7C15;
        Self::with_seed(seed)
    }
}

impl PrayerLineDeck {
    /// Creates a deterministic [`PrayerLineDeck`] seeded with `seed` (ideal for unit tests).
    pub fn with_seed(seed: u64) -> Self {
        let mut deck = Self {
            order: [0, 1, 2, 3, 4, 5],
            cursor: 6,
            last_index: None,
            rng_state: if seed == 0 {
                0x5EED_CAFE_BABE_1337
            } else {
                seed
            },
        };
        deck.reshuffle();
        deck
    }

    /// Advances the internal xorshift64* PRNG state and returns a pseudo-random `u64`.
    fn next_u64(&mut self) -> u64 {
        let mut x = self.rng_state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng_state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Refills and Fisher-Yates shuffles the 6-line bag, preventing an immediate boundary repeat.
    fn reshuffle(&mut self) {
        self.order = [0, 1, 2, 3, 4, 5];
        for i in (1..self.order.len()).rev() {
            let j = (self.next_u64() as usize) % (i + 1);
            self.order.swap(i, j);
        }
        if let Some(prev) = self.last_index
            && self.order[0] == prev
        {
            let swap_idx = 1 + ((self.next_u64() as usize) % (self.order.len() - 1));
            self.order.swap(0, swap_idx);
        }
        self.cursor = 0;
    }

    /// Selects and returns the next `(index, line)` pair without immediate back-to-back repeats.
    pub fn next_line(&mut self) -> (usize, &'static str) {
        if self.cursor >= self.order.len() {
            self.reshuffle();
        }
        let idx = self.order[self.cursor];
        self.cursor += 1;
        self.last_index = Some(idx);
        (idx, PRAYER_LINES[idx])
    }
}

/// Emitted when the player begins a healing Prayer (consumed by Audio/VFX).
#[derive(Message, Debug, Clone)]
pub struct HealStartedMessage {
    pub entity: Entity,
    pub position: Vec3,
}

/// Emitted alongside [`HealStartedMessage`] carrying the selected prayer line for synchronized
/// spoken voice playback and understated HUD captioning.
#[derive(Message, Debug, Clone)]
pub struct PrayerSpokenMessage {
    pub entity: Entity,
    pub line_index: usize,
    pub text: &'static str,
}

/// Emitted when the player presses Pray with 0 charges remaining (consumed by Audio/HUD).
#[derive(Message, Debug, Clone)]
pub struct HealEmptyMessage {
    pub entity: Entity,
    pub position: Vec3,
}

/// Desired horizontal stand-off distance in front of Vaelor's chest during a Riposte execution.
pub const RIPOSTE_STAND_DISTANCE: f32 = 1.55;

/// Normalized progress fraction within `cfg.riposte_total_s` at which the weapon wrenches free.
pub const RIPOSTE_PULLOUT_FRAC: f32 = 0.64;

/// Computes the exact world-space sternum/chest anchor on Vaelor (`boss_tf + boss_fwd * 0.45 + Y * 0.25`)
/// so Riposte sparks, slash arcs, and crimson gush burst from Vaelor's cuirass rather than above his head.
pub fn compute_riposte_chest_point(boss_tf: &Transform) -> Vec3 {
    let raw_fwd = boss_tf.forward().as_vec3();
    let boss_fwd = Vec3::new(raw_fwd.x, 0.0, raw_fwd.z).normalize_or_zero();
    boss_tf.translation + boss_fwd * 0.45 + Vec3::Y * 0.25
}

/// Computes the horizontal chest-aligned stand position `RIPOSTE_STAND_DISTANCE` in front of Vaelor
/// (clamped inside the circular sanctuary bounds).
pub fn compute_riposte_align_target(
    boss_tf: &Transform,
    player_y: f32,
    player_radius: f32,
) -> (Vec3, Vec3) {
    let raw_fwd = boss_tf.forward().as_vec3();
    let boss_fwd = Vec3::new(raw_fwd.x, 0.0, raw_fwd.z).normalize_or_zero();
    let align_fwd = if boss_fwd.length_squared() > 1e-4 {
        boss_fwd
    } else {
        Vec3::Z
    };
    let mut target = Vec3::new(
        boss_tf.translation.x + align_fwd.x * RIPOSTE_STAND_DISTANCE,
        player_y,
        boss_tf.translation.z + align_fwd.z * RIPOSTE_STAND_DISTANCE,
    );
    let max_r = ARENA_RADIUS - player_radius - 0.15;
    let xz = Vec2::new(target.x, target.z);
    if xz.length() > max_r {
        let clamped = xz.normalize() * max_r;
        target.x = clamped.x;
        target.z = clamped.y;
    }
    (target, align_fwd)
}

/// Run condition returning `true` only when combat Hitstop is NOT freezing simulation.
pub fn not_in_hitstop(hitstop: Res<HitstopState>) -> bool {
    !hitstop.is_active()
}

/// Headless-safe deterministic combat plugin running strictly in `FixedUpdate` (60 Hz).
pub struct CombatCorePlugin;

impl Plugin for CombatCorePlugin {
    fn build(&self, app: &mut App) {
        let combat_cfg = CombatConfig::load_or_default("assets/config/combat.ron");
        let move_table = MoveTable::load_or_default("assets/config/moves.ron");

        app.insert_resource(combat_cfg)
            .insert_resource(move_table)
            .init_resource::<HitstopState>()
            .init_resource::<BossCutsceneState>()
            .init_resource::<PrayerLineDeck>()
            .add_message::<BossCutsceneMessage>()
            .add_message::<BossCutsceneBeatMessage>()
            .add_message::<BossCutsceneSwordMessage>()
            .add_message::<HitAttemptMessage>()
            .add_message::<DamageAppliedMessage>()
            .add_message::<DodgeEvadeMessage>()
            .add_message::<ParrySuccessMessage>()
            .add_message::<RiposteImpactMessage>()
            .add_message::<RipostePulloutMessage>()
            .add_message::<HealAppliedMessage>()
            .add_message::<StaggeredMessage>()
            .add_message::<SwingStartedMessage>()
            .add_message::<SwingReleaseMessage>()
            .add_message::<FlameIgnitionMessage>()
            .add_message::<ParryStartedMessage>()
            .add_message::<DodgeStartedMessage>()
            .add_message::<HealStartedMessage>()
            .add_message::<PrayerSpokenMessage>()
            .add_message::<HealEmptyMessage>()
            .add_systems(
                PostStartup,
                (attach_player_combat_components, attach_dummy_boss_combat),
            )
            .add_systems(
                FixedUpdate,
                tick_hitstop_system
                    .in_set(SimSet::TickAdvance)
                    .after(crate::telemetry::advance_fixed_tick),
            )
            .add_systems(
                FixedUpdate,
                buffer_player_inputs_system
                    .in_set(SimSet::InputBuffer)
                    .run_if(not_in_hitstop),
            )
            .add_systems(
                FixedUpdate,
                player_state_machine_system
                    .in_set(SimSet::StateTransition)
                    .run_if(not_in_hitstop),
            )
            .add_systems(
                FixedUpdate,
                hitbox_detection_system
                    .in_set(SimSet::Hitbox)
                    .run_if(not_in_hitstop),
            )
            .add_systems(
                FixedUpdate,
                damage_resolve_system
                    .in_set(SimSet::DamageResolve)
                    .run_if(not_in_hitstop),
            )
            .add_systems(
                FixedUpdate,
                (vitals_tick_system, tick_hit_reactions_system)
                    .in_set(SimSet::Vitals)
                    .run_if(not_in_hitstop),
            );
    }
}

/// Advances directional [`HitReaction`] overlay timers once per fixed tick outside hitstop.
fn tick_hit_reactions_system(time: Res<Time<Fixed>>, mut q: Query<&mut HitReaction>) {
    let dt = time.delta_secs();
    for mut react in &mut q {
        react.tick(dt);
    }
}

/// Decrements the global combat hitstop freeze timer once per fixed tick.
fn tick_hitstop_system(time: Res<Time<Fixed>>, mut hitstop: ResMut<HitstopState>) {
    if hitstop.remaining_s > 0.0 {
        hitstop.remaining_s = (hitstop.remaining_s - time.delta_secs()).max(0.0);
    }
}

/// Attaches combat vitals, HSM state, input buffer, swing tracker, and child sensor hurtbox
/// to the player entity during `PostStartup`.
fn attach_player_combat_components(
    mut commands: Commands,
    cfg: Res<CombatConfig>,
    player_q: Query<Entity, (With<Player>, Without<Health>)>,
) {
    let Ok(player) = player_q.single() else {
        return;
    };

    commands.entity(player).insert((
        CombatantRole::Player,
        DamageMultiplier::default(),
        ActionState::Locomotion,
        InputBuffer::default(),
        Health::new(cfg.player_max_hp),
        Stamina::new(cfg.player_max_stamina, cfg.stamina_regen_rate),
        Poise::new(cfg.player_max_poise, cfg.player_poise_reset_s),
        HealingFlask::new(cfg.flask_max_charges, cfg.flask_heal_amount),
        ActiveSwingTracker::default(),
        NearMissTracker::default(),
        HitReaction::default(),
    ));

    commands.entity(player).with_children(|parent| {
        parent.spawn((
            Name::new("PlayerHurtbox"),
            HurtboxOf(player),
            Collider::capsule(0.46, 1.05),
            Sensor,
            CollisionLayers::new(GameLayer::PlayerHurtbox, LayerMask::ALL),
            Transform::IDENTITY,
        ));
    });
}

/// Attaches combat vitals and a boss sensor hurtbox to [`DummyBossAnchor`] if present.
fn attach_dummy_boss_combat(
    mut commands: Commands,
    cfg: Res<CombatConfig>,
    boss_q: Query<Entity, (With<DummyBossAnchor>, Without<Health>)>,
) {
    let Ok(boss) = boss_q.single() else {
        return;
    };

    commands.entity(boss).insert((
        CombatantRole::Boss,
        DamageMultiplier::default(),
        ActionState::Locomotion,
        Health::new(cfg.boss_max_hp),
        Poise::new(cfg.boss_max_poise, cfg.boss_poise_reset_s),
        ActiveSwingTracker::default(),
        HitReaction::default(),
    ));

    commands.entity(boss).with_children(|parent| {
        parent.spawn((
            Name::new("BossHurtbox"),
            HurtboxOf(boss),
            Collider::capsule(0.74, 1.65),
            Sensor,
            CollisionLayers::new(GameLayer::BossHurtbox, LayerMask::ALL),
            Transform::IDENTITY,
        ));
    });
}

/// Bundled output message writers for [`player_state_machine_system`].
#[derive(SystemParam)]
struct PlayerActionWriters<'w> {
    swing: MessageWriter<'w, SwingStartedMessage>,
    parry_start: MessageWriter<'w, ParryStartedMessage>,
    dodge: MessageWriter<'w, DodgeStartedMessage>,
    riposte: MessageWriter<'w, RiposteImpactMessage>,
    riposte_pullout: MessageWriter<'w, RipostePulloutMessage>,
    heal_start: MessageWriter<'w, HealStartedMessage>,
    prayer_spoken: MessageWriter<'w, PrayerSpokenMessage>,
    heal: MessageWriter<'w, HealAppliedMessage>,
    heal_empty: MessageWriter<'w, HealEmptyMessage>,
}

type PlayerHsmQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static CombatantRole,
        &'static Transform,
        &'static mut PlayerLocomotion,
        &'static mut ActionState,
        &'static mut InputBuffer,
        &'static mut Health,
        &'static mut Stamina,
        &'static mut HealingFlask,
        &'static mut ActiveSwingTracker,
        &'static mut NearMissTracker,
    ),
    With<Player>,
>;

type BossHsmTargetQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static CombatantRole,
        &'static Transform,
        &'static mut ActionState,
        &'static mut Health,
        &'static mut ActiveSwingTracker,
    ),
    Without<Player>,
>;

/// Bundled read-only simulation context for [`player_state_machine_system`].
#[derive(SystemParam)]
struct PlayerHsmContext<'w> {
    time: Res<'w, Time<Fixed>>,
    tick: Res<'w, FixedTickCounter>,
    cfg: Res<'w, CombatConfig>,
    moves: Res<'w, MoveTable>,
    basis: Res<'w, CameraBasis>,
    cutscene: Res<'w, BossCutsceneState>,
}

/// Deterministic Player Hierarchical State Machine (`FixedUpdate`, `SimSet::StateTransition`).
/// Advances active action timers (including riposte impact and flask healing), consumes buffered
/// inputs on valid cancel/combo windows (prioritizing Riposte when in front of a staggered boss),
/// and enforces zero-skating locomotion overrides (lunge velocity during attacks, burst-then-decel
/// during dodge rolls, slow walk during heals).
fn player_state_machine_system(
    ctx: PlayerHsmContext,
    mut hitstop: ResMut<HitstopState>,
    mut recorder: ResMut<CombatFlightRecorder>,
    mut prayer_deck: ResMut<PrayerLineDeck>,
    mut writers: PlayerActionWriters,
    mut player_q: PlayerHsmQuery,
    mut bosses_q: BossHsmTargetQuery,
) {
    let time = &ctx.time;
    let tick = &ctx.tick;
    let cfg = &ctx.cfg;
    let moves = &ctx.moves;
    let basis = &ctx.basis;
    let swing_writer = &mut writers.swing;
    let parry_start_writer = &mut writers.parry_start;
    let dodge_writer = &mut writers.dodge;
    let riposte_writer = &mut writers.riposte;
    let riposte_pullout_writer = &mut writers.riposte_pullout;
    let heal_start_writer = &mut writers.heal_start;
    let prayer_spoken_writer = &mut writers.prayer_spoken;
    let heal_writer = &mut writers.heal;
    let heal_empty_writer = &mut writers.heal_empty;
    let Ok((
        player_entity,
        role,
        player_tf,
        mut loco,
        mut state,
        mut buffer,
        mut health,
        mut stamina,
        mut flask,
        mut swing_tracker,
        mut near_miss,
    )) = player_q.single_mut()
    else {
        return;
    };

    let dt = time.delta_secs();
    let actor = role.actor_name();

    let locked_target_pos = basis.locked_target.and_then(|e| {
        bosses_q
            .get(e)
            .ok()
            .map(|(_, _, t_tf, ..)| t_tf.translation)
    });

    let default_forward = |tf: &Transform, facing_yaw: f32| -> Vec3 {
        if let Some(t_pos) = locked_target_pos {
            let to = Vec3::new(t_pos.x - tf.translation.x, 0.0, t_pos.z - tf.translation.z);
            if to.length_squared() > 1e-4 {
                return to.normalize();
            }
        }
        Vec3::new(-facing_yaw.sin(), 0.0, -facing_yaw.cos()).normalize_or_zero()
    };

    let prev_state_snapshot = state.clone();
    let mut transitioned = false;

    let cutscene_locked = ctx.cutscene.active;
    if cutscene_locked {
        buffer.clear();
        swing_tracker.reset();
        if !matches!(*state, ActionState::Dead { .. } | ActionState::Locomotion) {
            *state = ActionState::Locomotion;
            recorder.record(
                tick.tick,
                tick.time_s,
                CombatLogEvent::StateTransition {
                    actor: actor.to_string(),
                    from: prev_state_snapshot.label(),
                    to: state.label(),
                },
            );
        }
        if let Some((_, _, boss_tf, ..)) = bosses_q.iter().next() {
            let to_boss = Vec3::new(
                boss_tf.translation.x - player_tf.translation.x,
                0.0,
                boss_tf.translation.z - player_tf.translation.z,
            );
            if to_boss.length_squared() > 1e-4 {
                loco.facing_yaw = (-to_boss.x).atan2(-to_boss.z);
            }
        }
        loco.can_move_freely = false;
        loco.override_velocity = Some(Vec3::ZERO);
        loco.speed_multiplier = 1.0;
        loco.lock_facing_yaw = true;
        return;
    }

    match *state {
        ActionState::Locomotion => {}
        ActionState::Attack {
            move_id,
            ref mut elapsed,
            ..
        } => {
            *elapsed += dt;
            let def = moves.get(move_id);
            if *elapsed >= def.total_duration {
                *state = ActionState::Locomotion;
                swing_tracker.reset();
                transitioned = true;
            }
        }
        ActionState::DodgeRoll {
            ref mut elapsed, ..
        } => {
            let prev = *elapsed;
            *elapsed += dt;
            if prev <= cfg.dodge_iframe_end_s && *elapsed > cfg.dodge_iframe_end_s {
                near_miss.last_roll_iframe_end_s = Some(tick.time_s);
            }
            if *elapsed >= cfg.dodge_total_s {
                *state = ActionState::Locomotion;
                transitioned = true;
            }
        }
        ActionState::Parry { ref mut elapsed } => {
            let prev = *elapsed;
            *elapsed += dt;
            if prev <= cfg.parry_active_end_s && *elapsed > cfg.parry_active_end_s {
                near_miss.last_parry_window_end_s = Some(tick.time_s);
            }
            if *elapsed >= cfg.parry_total_s {
                *state = ActionState::Locomotion;
                transitioned = true;
            }
        }
        ActionState::Riposte {
            ref mut elapsed,
            target,
            ref mut impact_applied,
            ref mut pullout_emitted,
            ..
        } => {
            *elapsed += dt;
            if let Ok((_, _, b_tf, ..)) = bosses_q.get(target) {
                let to_boss = Vec3::new(
                    b_tf.translation.x - player_tf.translation.x,
                    0.0,
                    b_tf.translation.z - player_tf.translation.z,
                );
                if to_boss.length_squared() > 1e-4 {
                    loco.facing_yaw = (-to_boss.x).atan2(-to_boss.z);
                }
            }
            if !*impact_applied && *elapsed >= cfg.riposte_impact_s {
                *impact_applied = true;
                if let Ok((_, b_role, b_tf, mut b_state, mut b_hp, mut b_swing)) =
                    bosses_q.get_mut(target)
                {
                    let raw_fwd = b_tf.forward().as_vec3();
                    let boss_fwd = Vec3::new(raw_fwd.x, 0.0, raw_fwd.z).normalize_or_zero();
                    let stab_dir = if boss_fwd.length_squared() > 1e-4 {
                        -boss_fwd
                    } else {
                        Vec3::NEG_Z
                    };
                    let chest_point = compute_riposte_chest_point(b_tf);
                    let (hp_before, hp_after) = b_hp.apply_damage(cfg.riposte_damage);
                    info!(
                        target: "ashbound::damage",
                        tick = tick.tick,
                        damage = cfg.riposte_damage,
                        hp_before,
                        hp_after,
                        hit_point = ?chest_point,
                        "RIPOSTE CHEST-IMPALE IMPACT!"
                    );
                    recorder.record(
                        tick.tick,
                        tick.time_s,
                        CombatLogEvent::RiposteExecuted {
                            attacker: actor.to_string(),
                            defender: b_role.actor_name().to_string(),
                            damage: cfg.riposte_damage,
                        },
                    );
                    riposte_writer.write(RiposteImpactMessage {
                        attacker: player_entity,
                        defender: target,
                        damage: cfg.riposte_damage,
                        hit_point: chest_point,
                        stab_dir,
                    });
                    hitstop.trigger(cfg.hitstop_heavy_s);

                    if hp_after <= 0.0 {
                        let prev = b_state.label();
                        *b_state = ActionState::Dead { elapsed: 0.0 };
                        b_swing.reset();
                        recorder.record(
                            tick.tick,
                            tick.time_s,
                            CombatLogEvent::StateTransition {
                                actor: b_role.actor_name().to_string(),
                                from: prev,
                                to: b_state.label(),
                            },
                        );
                    } else if let ActionState::Riposted {
                        ref mut impact_received,
                        ..
                    } = *b_state
                    {
                        *impact_received = true;
                    }
                }
            }
            if !*pullout_emitted && *elapsed >= cfg.riposte_total_s * RIPOSTE_PULLOUT_FRAC {
                *pullout_emitted = true;
                if let Ok((_, _, b_tf, ..)) = bosses_q.get(target) {
                    let raw_fwd = b_tf.forward().as_vec3();
                    let boss_fwd = Vec3::new(raw_fwd.x, 0.0, raw_fwd.z).normalize_or_zero();
                    let pull_dir = if boss_fwd.length_squared() > 1e-4 {
                        boss_fwd
                    } else {
                        Vec3::Z
                    };
                    let chest_point = compute_riposte_chest_point(b_tf);
                    riposte_pullout_writer.write(RipostePulloutMessage {
                        attacker: player_entity,
                        defender: target,
                        hit_point: chest_point,
                        pull_dir,
                    });
                }
            }
            if *elapsed >= cfg.riposte_total_s {
                *state = ActionState::Locomotion;
                transitioned = true;
            }
        }
        ActionState::Riposted {
            ref mut elapsed,
            duration,
            ..
        } => {
            *elapsed += dt;
            if *elapsed >= duration {
                *state = ActionState::Locomotion;
                transitioned = true;
            }
        }
        ActionState::Heal {
            ref mut elapsed,
            ref mut applied,
        } => {
            *elapsed += dt;
            if !*applied && *elapsed >= cfg.flask_trigger_s {
                *applied = true;
                if flask.charges > 0 {
                    flask.charges -= 1;
                    let healed = health.heal(flask.heal_amount);
                    info!(
                        target: "ashbound::combat",
                        tick = tick.tick,
                        healed,
                        charges_remaining = flask.charges,
                        "Healing Flask restored HP"
                    );
                    recorder.record(
                        tick.tick,
                        tick.time_s,
                        CombatLogEvent::HealApplied {
                            actor: actor.to_string(),
                            amount: healed,
                            charges_remaining: flask.charges,
                        },
                    );
                    heal_writer.write(HealAppliedMessage {
                        entity: player_entity,
                        amount: healed,
                        position: player_tf.translation,
                    });
                }
            }
            if *elapsed >= cfg.flask_total_s {
                *state = ActionState::Locomotion;
                transitioned = true;
            }
        }
        ActionState::HitStun {
            ref mut remaining, ..
        } => {
            *remaining -= dt;
            if *remaining <= 0.0 {
                *state = ActionState::Locomotion;
                transitioned = true;
            }
        }
        ActionState::Staggered {
            ref mut remaining, ..
        } => {
            *remaining -= dt;
            if *remaining <= 0.0 {
                *state = ActionState::Locomotion;
                transitioned = true;
            }
        }
        ActionState::PhaseTransition {
            ref mut elapsed,
            duration,
        }
        | ActionState::Phase3Cutscene {
            ref mut elapsed,
            duration,
        } => {
            *elapsed += dt;
            if *elapsed >= duration {
                *state = ActionState::Locomotion;
                transitioned = true;
            }
        }
        ActionState::Dead { ref mut elapsed } => {
            *elapsed += dt;
        }
    }

    if transitioned {
        let prev_state_label = prev_state_snapshot.label();
        let to_label = state.label();
        debug!(
            target: "ashbound::combat",
            tick = tick.tick,
            actor,
            from = %prev_state_label,
            to = %to_label,
            "State transition"
        );
        recorder.record(
            tick.tick,
            tick.time_s,
            CombatLogEvent::StateTransition {
                actor: actor.to_string(),
                from: prev_state_label,
                to: to_label,
            },
        );
    }

    let cutscene_locked = ctx.cutscene.active;
    if cutscene_locked {
        buffer.clear();
        if let Some(boss_e) = ctx.cutscene.boss
            && let Ok((_, _, b_tf, ..)) = bosses_q.get(boss_e)
        {
            let to_boss = Vec3::new(
                b_tf.translation.x - player_tf.translation.x,
                0.0,
                b_tf.translation.z - player_tf.translation.z,
            );
            if to_boss.length_squared() > 1e-4 {
                loco.facing_yaw = (-to_boss.x).atan2(-to_boss.z);
            }
        }
    }

    if !cutscene_locked && let Some(entry) = buffer.peek() {
        let can_transition = match *state {
            ActionState::Locomotion => Some(TransitionKind::FromLocomotion),
            ActionState::Attack {
                move_id, elapsed, ..
            } => {
                let def = moves.get(move_id);
                match entry.action {
                    BufferedAction::LightAttack if elapsed >= def.combo_window_start => {
                        def.next_combo.map(TransitionKind::ComboChain)
                    }
                    BufferedAction::HeavyAttack if elapsed >= def.combo_window_start => {
                        Some(TransitionKind::ComboChain(AttackId::Heavy1))
                    }
                    BufferedAction::DodgeRoll if elapsed >= def.dodge_cancel_start => {
                        Some(TransitionKind::CancelToDodge)
                    }
                    BufferedAction::Parry if elapsed >= def.dodge_cancel_start => {
                        Some(TransitionKind::CancelToParry)
                    }
                    _ => None,
                }
            }
            ActionState::DodgeRoll { elapsed, .. } => match entry.action {
                BufferedAction::LightAttack if elapsed >= cfg.dodge_roll_attack_cancel_s => {
                    Some(TransitionKind::RollAttack)
                }
                _ => None,
            },
            ActionState::Heal { elapsed, applied } => match entry.action {
                BufferedAction::DodgeRoll if applied && elapsed >= cfg.flask_dodge_cancel_s => {
                    Some(TransitionKind::CancelToDodge)
                }
                _ => None,
            },
            _ => None,
        };

        if let Some(kind) = can_transition {
            let from_label = state.label();
            let chosen_dir = if entry.desired_dir.length_squared() > 0.04 {
                entry.desired_dir.normalize()
            } else {
                default_forward(player_tf, loco.facing_yaw)
            };

            let mut consumed = false;
            match kind {
                TransitionKind::FromLocomotion => match entry.action {
                    BufferedAction::LightAttack => {
                        let riposte_target =
                            bosses_q.iter().find_map(|(b_e, _, b_tf, b_st, ..)| {
                                if matches!(
                                    *b_st,
                                    ActionState::Staggered {
                                        riposte_vulnerable: true,
                                        ..
                                    }
                                ) && can_riposte_target(
                                    player_tf.translation,
                                    b_tf.translation,
                                    b_tf.forward().as_vec3(),
                                    cfg,
                                ) {
                                    Some((b_e, b_tf.translation))
                                } else {
                                    None
                                }
                            });

                        if let Some((target_entity, _)) = riposte_target {
                            let mut align_target = player_tf.translation;
                            if let Ok((_, b_role, b_tf, mut b_state, _, mut b_swing)) =
                                bosses_q.get_mut(target_entity)
                            {
                                let prev_boss = b_state.label();
                                let (target_pos, boss_fwd) = compute_riposte_align_target(
                                    b_tf,
                                    player_tf.translation.y,
                                    loco.capsule_radius,
                                );
                                align_target = target_pos;
                                // Face directly into Vaelor's chest (`-boss_fwd`)
                                let face_dir = -boss_fwd;
                                loco.facing_yaw = (-face_dir.x).atan2(-face_dir.z);

                                // Immediately consume the critical opening so at most ONE Riposte
                                // can execute per parry or poise break, locking Vaelor in sync.
                                *b_state = ActionState::Riposted {
                                    elapsed: 0.0,
                                    duration: cfg.riposte_total_s,
                                    impact_received: false,
                                };
                                b_swing.reset();
                                recorder.record(
                                    tick.tick,
                                    tick.time_s,
                                    CombatLogEvent::StateTransition {
                                        actor: b_role.actor_name().to_string(),
                                        from: prev_boss,
                                        to: b_state.label(),
                                    },
                                );
                            }
                            *state = ActionState::Riposte {
                                elapsed: 0.0,
                                target: target_entity,
                                impact_applied: false,
                                pullout_emitted: false,
                                align_target,
                            };
                            swing_tracker.reset();
                            consumed = true;
                        } else {
                            let def = moves.get(AttackId::Light1);
                            if stamina.spend(def.stamina_cost, cfg) {
                                let lunge_dir = default_forward(player_tf, loco.facing_yaw);
                                loco.facing_yaw = (-lunge_dir.x).atan2(-lunge_dir.z);
                                *state = ActionState::Attack {
                                    move_id: AttackId::Light1,
                                    elapsed: 0.0,
                                    lunge_dir,
                                    hitbox_opened: false,
                                    hitbox_closed: false,
                                    combo_chained: false,
                                };
                                swing_tracker.reset();
                                swing_writer.write(SwingStartedMessage {
                                    entity: player_entity,
                                    role: *role,
                                    move_id: AttackId::Light1,
                                    position: player_tf.translation,
                                });
                                record_stamina(&mut recorder, tick, actor, &stamina);
                                consumed = true;
                            }
                        }
                    }
                    BufferedAction::HeavyAttack => {
                        let def = moves.get(AttackId::Heavy1);
                        if stamina.spend(def.stamina_cost, cfg) {
                            let lunge_dir = default_forward(player_tf, loco.facing_yaw);
                            loco.facing_yaw = (-lunge_dir.x).atan2(-lunge_dir.z);
                            *state = ActionState::Attack {
                                move_id: AttackId::Heavy1,
                                elapsed: 0.0,
                                lunge_dir,
                                hitbox_opened: false,
                                hitbox_closed: false,
                                combo_chained: false,
                            };
                            swing_tracker.reset();
                            swing_writer.write(SwingStartedMessage {
                                entity: player_entity,
                                role: *role,
                                move_id: AttackId::Heavy1,
                                position: player_tf.translation,
                            });
                            record_stamina(&mut recorder, tick, actor, &stamina);
                            consumed = true;
                        }
                    }
                    BufferedAction::DodgeRoll => {
                        if stamina.spend(cfg.dodge_stamina_cost, cfg) {
                            loco.facing_yaw = (-chosen_dir.x).atan2(-chosen_dir.z);
                            *state = ActionState::DodgeRoll {
                                elapsed: 0.0,
                                dir: chosen_dir,
                            };
                            swing_tracker.reset();
                            dodge_writer.write(DodgeStartedMessage {
                                entity: player_entity,
                                position: player_tf.translation,
                            });
                            record_stamina(&mut recorder, tick, actor, &stamina);
                            consumed = true;
                        }
                    }
                    BufferedAction::Parry => {
                        if stamina.spend(cfg.parry_stamina_cost, cfg) {
                            let fwd = default_forward(player_tf, loco.facing_yaw);
                            loco.facing_yaw = (-fwd.x).atan2(-fwd.z);
                            *state = ActionState::Parry { elapsed: 0.0 };
                            swing_tracker.reset();
                            parry_start_writer.write(ParryStartedMessage {
                                entity: player_entity,
                                position: player_tf.translation,
                            });
                            record_stamina(&mut recorder, tick, actor, &stamina);
                            consumed = true;
                        }
                    }
                    BufferedAction::Heal => {
                        if flask.charges > 0 {
                            *state = ActionState::Heal {
                                elapsed: 0.0,
                                applied: false,
                            };
                            swing_tracker.reset();
                            let (line_index, prayer_text) = prayer_deck.next_line();
                            heal_start_writer.write(HealStartedMessage {
                                entity: player_entity,
                                position: player_tf.translation,
                            });
                            prayer_spoken_writer.write(PrayerSpokenMessage {
                                entity: player_entity,
                                line_index,
                                text: prayer_text,
                            });
                            recorder.record(
                                tick.tick,
                                tick.time_s,
                                CombatLogEvent::HealStarted {
                                    actor: actor.to_string(),
                                    charges_remaining: flask.charges,
                                },
                            );
                            consumed = true;
                        } else {
                            let _ = buffer.consume();
                            debug!(
                                target: "ashbound::combat",
                                tick = tick.tick,
                                actor,
                                "Heal rejected: 0 flask charges remaining"
                            );
                            recorder.record(
                                tick.tick,
                                tick.time_s,
                                CombatLogEvent::HealEmpty {
                                    actor: actor.to_string(),
                                },
                            );
                            heal_empty_writer.write(HealEmptyMessage {
                                entity: player_entity,
                                position: player_tf.translation,
                            });
                        }
                    }
                },
                TransitionKind::ComboChain(next_move) => {
                    let def = moves.get(next_move);
                    if stamina.spend(def.stamina_cost, cfg) {
                        let lunge_dir = if entry.desired_dir.length_squared() > 0.04
                            && basis.locked_target.is_none()
                        {
                            entry.desired_dir.normalize()
                        } else {
                            default_forward(player_tf, loco.facing_yaw)
                        };
                        loco.facing_yaw = (-lunge_dir.x).atan2(-lunge_dir.z);
                        *state = ActionState::Attack {
                            move_id: next_move,
                            elapsed: 0.0,
                            lunge_dir,
                            hitbox_opened: false,
                            hitbox_closed: false,
                            combo_chained: false,
                        };
                        swing_tracker.reset();
                        swing_writer.write(SwingStartedMessage {
                            entity: player_entity,
                            role: *role,
                            move_id: next_move,
                            position: player_tf.translation,
                        });
                        record_stamina(&mut recorder, tick, actor, &stamina);
                        consumed = true;
                    }
                }
                TransitionKind::CancelToDodge => {
                    if stamina.spend(cfg.dodge_stamina_cost, cfg) {
                        loco.facing_yaw = (-chosen_dir.x).atan2(-chosen_dir.z);
                        *state = ActionState::DodgeRoll {
                            elapsed: 0.0,
                            dir: chosen_dir,
                        };
                        swing_tracker.reset();
                        dodge_writer.write(DodgeStartedMessage {
                            entity: player_entity,
                            position: player_tf.translation,
                        });
                        record_stamina(&mut recorder, tick, actor, &stamina);
                        consumed = true;
                    }
                }
                TransitionKind::CancelToParry => {
                    if stamina.spend(cfg.parry_stamina_cost, cfg) {
                        *state = ActionState::Parry { elapsed: 0.0 };
                        swing_tracker.reset();
                        parry_start_writer.write(ParryStartedMessage {
                            entity: player_entity,
                            position: player_tf.translation,
                        });
                        record_stamina(&mut recorder, tick, actor, &stamina);
                        consumed = true;
                    }
                }
                TransitionKind::RollAttack => {
                    let def = moves.get(AttackId::RollAttack);
                    if stamina.spend(def.stamina_cost, cfg) {
                        let lunge_dir = default_forward(player_tf, loco.facing_yaw);
                        loco.facing_yaw = (-lunge_dir.x).atan2(-lunge_dir.z);
                        *state = ActionState::Attack {
                            move_id: AttackId::RollAttack,
                            elapsed: 0.0,
                            lunge_dir,
                            hitbox_opened: false,
                            hitbox_closed: false,
                            combo_chained: false,
                        };
                        swing_tracker.reset();
                        swing_writer.write(SwingStartedMessage {
                            entity: player_entity,
                            role: *role,
                            move_id: AttackId::RollAttack,
                            position: player_tf.translation,
                        });
                        record_stamina(&mut recorder, tick, actor, &stamina);
                        consumed = true;
                    }
                }
            }

            if consumed {
                let consumed_entry = buffer.consume().unwrap();
                let to_label = state.label();
                debug!(
                    target: "ashbound::combat",
                    tick = tick.tick,
                    actor,
                    action = consumed_entry.action.as_str(),
                    age_s = format_args!("{:.3}", consumed_entry.age_s),
                    from = %from_label,
                    to = %to_label,
                    "Consumed buffered input -> transition"
                );
                recorder.record(
                    tick.tick,
                    tick.time_s,
                    CombatLogEvent::InputConsumed {
                        actor: actor.to_string(),
                        action: consumed_entry.action.as_str().to_string(),
                        age_s: consumed_entry.age_s,
                    },
                );
                recorder.record(
                    tick.tick,
                    tick.time_s,
                    CombatLogEvent::StateTransition {
                        actor: actor.to_string(),
                        from: from_label,
                        to: to_label,
                    },
                );
            }
        }
    }

    match *state {
        ActionState::Locomotion => {
            loco.can_move_freely = true;
            loco.override_velocity = None;
            loco.speed_multiplier = 1.0;
            loco.lock_facing_yaw = false;
        }
        ActionState::Heal { .. } => {
            loco.can_move_freely = true;
            loco.override_velocity = None;
            loco.speed_multiplier = cfg.flask_move_speed_mult;
            loco.lock_facing_yaw = false;
        }
        ActionState::Attack {
            move_id,
            elapsed,
            lunge_dir,
            ..
        } => {
            let def = moves.get(move_id);
            loco.can_move_freely = false;
            loco.speed_multiplier = 1.0;
            loco.lock_facing_yaw = false;
            if elapsed >= def.lunge_start && elapsed <= def.lunge_end {
                loco.override_velocity = Some(lunge_dir * def.lunge_speed);
            } else {
                loco.override_velocity = Some(Vec3::ZERO);
            }
        }
        ActionState::DodgeRoll { elapsed, dir } => {
            loco.can_move_freely = false;
            loco.speed_multiplier = 1.0;
            loco.lock_facing_yaw = false;
            let p = (elapsed / cfg.dodge_total_s.max(0.01)).clamp(0.0, 1.0);
            let speed_factor = if p < 0.14 {
                0.78 + (p / 0.14) * 0.30
            } else if p <= 0.58 {
                1.08 - ((p - 0.14) / 0.44) * 0.14
            } else {
                let rec = (p - 0.58) / 0.42;
                (0.94 * (1.0 - rec * 0.84)).max(0.14)
            };
            loco.override_velocity = Some(dir * (cfg.dodge_speed_mps * speed_factor));
        }
        ActionState::HitStun {
            remaining,
            total,
            knockback_dir,
            knockback_speed,
        } => {
            loco.can_move_freely = false;
            loco.speed_multiplier = 1.0;
            loco.lock_facing_yaw = false;
            let frac = (remaining / total.max(0.01)).clamp(0.0, 1.0);
            loco.override_velocity = Some(knockback_dir * (knockback_speed * frac.powf(2.2)));
        }
        ActionState::Riposte {
            elapsed,
            align_target,
            ..
        } => {
            loco.can_move_freely = false;
            loco.speed_multiplier = 1.0;
            loco.lock_facing_yaw = true;
            let align_window = (cfg.riposte_impact_s * 0.72).max(0.18);
            if elapsed < align_window {
                let delta = Vec3::new(
                    align_target.x - player_tf.translation.x,
                    0.0,
                    align_target.z - player_tf.translation.z,
                );
                let dist = delta.length();
                if dist > 0.02 {
                    let rem = (align_window - elapsed).max(dt);
                    let speed = (dist / rem).min(10.5);
                    loco.override_velocity = Some((delta / dist) * speed);
                } else {
                    loco.override_velocity = Some(Vec3::ZERO);
                }
            } else {
                loco.override_velocity = Some(Vec3::ZERO);
            }
        }
        ActionState::Parry { .. }
        | ActionState::Riposted { .. }
        | ActionState::Staggered { .. }
        | ActionState::PhaseTransition { .. }
        | ActionState::Phase3Cutscene { .. }
        | ActionState::Dead { .. } => {
            loco.can_move_freely = false;
            loco.override_velocity = Some(Vec3::ZERO);
            loco.speed_multiplier = 1.0;
            loco.lock_facing_yaw = false;
        }
    }
}

/// Permitted HSM transition path unlocked by the current action's recovery or cancel window.
enum TransitionKind {
    FromLocomotion,
    ComboChain(AttackId),
    CancelToDodge,
    CancelToParry,
    RollAttack,
}

/// Emits a `StaminaChanged` record to [`CombatFlightRecorder`] after spending stamina.
fn record_stamina(
    recorder: &mut CombatFlightRecorder,
    tick: &FixedTickCounter,
    actor: &str,
    stamina: &Stamina,
) {
    recorder.record(
        tick.tick,
        tick.time_s,
        CombatLogEvent::StaminaChanged {
            actor: actor.to_string(),
            current: stamina.current,
            max: stamina.max,
            exhausted: stamina.exhausted,
        },
    );
}
