use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use tracing::{debug, info};

use crate::combat::hitbox::{ActiveSwingTracker, HitAttemptMessage};
use crate::combat::state::{
    ActionState, AttackId, BossCutsceneState, CombatConfig, CombatantRole, HitReaction,
    HitstopState, MoveTable, NearMissTracker,
};
use crate::combat::vitals::{HealingFlask, Health, Poise};
use crate::telemetry::{CombatFlightRecorder, CombatLogEvent, FixedTickCounter};

/// Emitted when an attack deals HP/poise damage (consumed by VFX, Audio, CameraShake).
#[derive(Message, Debug, Clone)]
pub struct DamageAppliedMessage {
    pub attacker: Entity,
    pub defender: Entity,
    pub defender_role: CombatantRole,
    pub move_id: AttackId,
    pub damage: f32,
    pub poise_damage: f32,
    pub hit_point: Vec3,
    pub attack_dir: Vec3,
    pub fatal: bool,
}

/// Emitted when a defender dodges through an attack via i-frames.
#[derive(Message, Debug, Clone)]
pub struct DodgeEvadeMessage {
    pub defender: Entity,
    pub attacker: Entity,
    pub move_id: AttackId,
    pub hit_point: Vec3,
}

/// Emitted when a timed Parry deflects a parryable attack.
#[derive(Message, Debug, Clone)]
pub struct ParrySuccessMessage {
    pub defender: Entity,
    pub attacker: Entity,
    pub move_id: AttackId,
    pub hit_point: Vec3,
}

/// Emitted when a Riposte critical execution drives the weapon into the target's chest.
#[derive(Message, Debug, Clone)]
pub struct RiposteImpactMessage {
    pub attacker: Entity,
    pub defender: Entity,
    pub damage: f32,
    pub hit_point: Vec3,
    pub stab_dir: Vec3,
}

/// Emitted when the weapon violently wrenches free from the target's chest during Riposte pull-out.
#[derive(Message, Debug, Clone)]
pub struct RipostePulloutMessage {
    pub attacker: Entity,
    pub defender: Entity,
    pub hit_point: Vec3,
    pub pull_dir: Vec3,
}

/// Emitted when a Healing Flask restores HP.
#[derive(Message, Debug, Clone)]
pub struct HealAppliedMessage {
    pub entity: Entity,
    pub amount: f32,
    pub position: Vec3,
}

/// Emitted when a combatant is staggered (by parry or poise break).
#[derive(Message, Debug, Clone)]
pub struct StaggeredMessage {
    pub entity: Entity,
    pub role: CombatantRole,
    pub riposte_vulnerable: bool,
    pub position: Vec3,
}

/// Query tuple for combatants participating in [`damage_resolve_system`].
type CombatantDamageQuery<'a> = (
    &'a CombatantRole,
    &'a Transform,
    &'a mut ActionState,
    &'a mut Health,
    &'a mut Poise,
    &'a mut ActiveSwingTracker,
    Option<&'a NearMissTracker>,
    Option<&'a mut HitReaction>,
    Option<&'a mut HealingFlask>,
);

/// Bundled read-only combat tuning and clock resources for [`damage_resolve_system`].
#[derive(SystemParam)]
pub struct DamageTuningRes<'w> {
    tick: Res<'w, FixedTickCounter>,
    cfg: Res<'w, CombatConfig>,
    moves: Res<'w, MoveTable>,
    cutscene: Option<Res<'w, BossCutsceneState>>,
}

/// Bundled combat output message writers for [`damage_resolve_system`].
#[derive(SystemParam)]
pub struct DamageEventOutputs<'w> {
    damage: MessageWriter<'w, DamageAppliedMessage>,
    evade: MessageWriter<'w, DodgeEvadeMessage>,
    parry: MessageWriter<'w, ParrySuccessMessage>,
    stagger: MessageWriter<'w, StaggeredMessage>,
}

/// Central Damage Pipeline (`FixedUpdate`, `SimSet::DamageResolve`):
/// 1. Dodge/Riposte i-frames -> `DodgeEvade` (0 damage)
/// 2. Timed Parry active window (`0.07..0.28s`) & parryable -> `ParrySuccess` + Attacker `Staggered(riposte=true, 3.0s)` + `85ms` Hitstop
/// 3. Raw Hit -> Near-miss diagnostic check (`<= 150ms`) -> HP & Poise subtraction -> `Dead`, flask interrupt, poise `Staggered`, or directional `HitStun` + `HitReaction` -> `45ms` Hitstop
pub fn damage_resolve_system(
    tuning: DamageTuningRes,
    mut hitstop: ResMut<HitstopState>,
    mut recorder: ResMut<CombatFlightRecorder>,
    mut hit_reader: MessageReader<HitAttemptMessage>,
    mut writers: DamageEventOutputs,
    mut combatants: Query<CombatantDamageQuery>,
) {
    let tick = &tuning.tick;
    let cfg = &tuning.cfg;
    let moves = &tuning.moves;
    if hit_reader.is_empty() {
        return;
    }
    let damage_writer = &mut writers.damage;
    let evade_writer = &mut writers.evade;
    let parry_writer = &mut writers.parry;
    let stagger_writer = &mut writers.stagger;
    let cutscene_invuln = tuning.cutscene.as_deref().is_some_and(|c| c.active);
    let attempts: Vec<HitAttemptMessage> = hit_reader.read().cloned().collect();
    if cutscene_invuln {
        return;
    }

    for attempt in attempts {
        let attacker_name = combatants
            .get(attempt.attacker)
            .map(|(r, ..)| r.actor_name())
            .unwrap_or("Unknown");

        /// Per-attempt defender resolution before mutably updating the attacker on parry.
        enum Resolution {
            Ignored,
            Evaded,
            Parried {
                defender_name: &'static str,
                parry_elapsed: f32,
            },
            Damaged,
        }

        let resolution = {
            let Ok((
                def_role,
                def_tf,
                mut def_state,
                mut def_hp,
                mut def_poise,
                mut def_swing,
                near_miss_opt,
                mut hit_reaction_opt,
                mut flask_opt,
            )) = combatants.get_mut(attempt.defender)
            else {
                continue;
            };

            if def_state.is_dead()
                || matches!(
                    *def_state,
                    ActionState::Riposted { .. } | ActionState::Phase3Cutscene { .. }
                )
            {
                Resolution::Ignored
            } else if def_state.is_in_iframes(cfg) {
                let rem_ms = def_state.remaining_iframe_ms(cfg);
                debug!(
                    target: "ashbound::damage",
                    tick = tick.tick,
                    defender = def_role.actor_name(),
                    attacker = attacker_name,
                    move_id = attempt.move_id.as_str(),
                    remaining_iframe_ms = format_args!("{rem_ms:.1}"),
                    "Attack evaded via i-frames"
                );
                recorder.record(
                    tick.tick,
                    tick.time_s,
                    CombatLogEvent::DodgeEvade {
                        defender: def_role.actor_name().to_string(),
                        attacker: attacker_name.to_string(),
                        move_id: attempt.move_id.as_str().to_string(),
                        remaining_iframe_ms: rem_ms,
                    },
                );
                evade_writer.write(DodgeEvadeMessage {
                    defender: attempt.defender,
                    attacker: attempt.attacker,
                    move_id: attempt.move_id,
                    hit_point: attempt.hit_point,
                });
                Resolution::Evaded
            } else if attempt.parryable && !attempt.unblockable && def_state.is_in_parry_window(cfg)
            {
                let parry_elapsed = match *def_state {
                    ActionState::Parry { elapsed } => elapsed,
                    _ => 0.0,
                };
                Resolution::Parried {
                    defender_name: def_role.actor_name(),
                    parry_elapsed,
                }
            } else {
                if let Some((reason, delta_ms)) =
                    detect_near_miss(&def_state, near_miss_opt, tick.time_s, cfg)
                {
                    debug!(
                        target: "ashbound::damage",
                        tick = tick.tick,
                        defender = def_role.actor_name(),
                        move_id = attempt.move_id.as_str(),
                        reason = %reason,
                        delta_ms = format_args!("{delta_ms:.1}"),
                        "Near-miss defensive timing detected"
                    );
                    recorder.record(
                        tick.tick,
                        tick.time_s,
                        CombatLogEvent::NearMissDiagnostic {
                            defender: def_role.actor_name().to_string(),
                            attacker: attacker_name.to_string(),
                            move_id: attempt.move_id.as_str().to_string(),
                            reason,
                            delta_ms,
                        },
                    );
                }

                let (hp_before, hp_after) = def_hp.apply_damage(attempt.damage);
                let poise_broke = def_poise.apply_damage(attempt.poise_damage);
                let fatal = hp_after <= 0.0;

                debug!(
                    target: "ashbound::damage",
                    tick = tick.tick,
                    attacker = attacker_name,
                    defender = def_role.actor_name(),
                    move_id = attempt.move_id.as_str(),
                    damage = attempt.damage,
                    hp_before,
                    hp_after,
                    poise_after = def_poise.current,
                    "Damage applied"
                );
                recorder.record(
                    tick.tick,
                    tick.time_s,
                    CombatLogEvent::DamageApplied {
                        attacker: attacker_name.to_string(),
                        defender: def_role.actor_name().to_string(),
                        move_id: attempt.move_id.as_str().to_string(),
                        hp_before,
                        hp_after,
                        poise_after: def_poise.current,
                        damage: attempt.damage,
                        poise_damage: attempt.poise_damage,
                    },
                );

                damage_writer.write(DamageAppliedMessage {
                    attacker: attempt.attacker,
                    defender: attempt.defender,
                    defender_role: *def_role,
                    move_id: attempt.move_id,
                    damage: attempt.damage,
                    poise_damage: attempt.poise_damage,
                    hit_point: attempt.hit_point,
                    attack_dir: attempt.attack_dir,
                    fatal,
                });

                hitstop.trigger(cfg.hitstop_normal_s);

                let prev_label = def_state.label();
                let is_boss = matches!(*def_role, CombatantRole::Boss);
                let has_hyper = def_state.has_hyper_armor(moves);
                let is_heavy_hit = attempt.damage >= 240.0 || attempt.poise_damage >= 45.0;
                let flat_dir =
                    Vec3::new(attempt.attack_dir.x, 0.0, attempt.attack_dir.z).normalize_or_zero();

                if !fatal && let Some(ref mut react) = hit_reaction_opt {
                    let (react_dur, intensity) = if poise_broke && !has_hyper {
                        (0.45, 1.25)
                    } else if is_boss {
                        // True Dark Souls boss super-armor: armor visibly registers impact
                        // without interrupting Vaelor's AI, movement, or swing timers.
                        (0.22, if is_heavy_hit { 0.44 } else { 0.30 })
                    } else if has_hyper {
                        (0.24, if is_heavy_hit { 0.65 } else { 0.42 })
                    } else if is_heavy_hit {
                        (0.42, 1.15)
                    } else {
                        (0.30, 0.85)
                    };
                    react.trigger(flat_dir, def_tf.rotation, react_dur, intensity);
                }

                if fatal {
                    *def_state = ActionState::Dead { elapsed: 0.0 };
                    def_swing.reset();
                    if let Some(ref mut flask) = flask_opt {
                        flask.reset();
                    }
                    recorder.record(
                        tick.tick,
                        tick.time_s,
                        CombatLogEvent::StateTransition {
                            actor: def_role.actor_name().to_string(),
                            from: prev_label,
                            to: def_state.label(),
                        },
                    );
                } else if let ActionState::Heal { elapsed, applied } = *def_state {
                    let dur = cfg.poise_stagger_player_s;
                    *def_state = ActionState::Staggered {
                        remaining: dur,
                        total: dur,
                        riposte_vulnerable: false,
                    };
                    def_swing.reset();
                    info!(
                        target: "ashbound::combat",
                        tick = tick.tick,
                        actor = def_role.actor_name(),
                        elapsed_s = format_args!("{elapsed:.3}"),
                        charge_preserved = !applied,
                        "Healing Flask drink interrupted by hit"
                    );
                    recorder.record(
                        tick.tick,
                        tick.time_s,
                        CombatLogEvent::HealInterrupted {
                            actor: def_role.actor_name().to_string(),
                            elapsed_s: elapsed,
                            charge_preserved: !applied,
                        },
                    );
                    recorder.record(
                        tick.tick,
                        tick.time_s,
                        CombatLogEvent::StateTransition {
                            actor: def_role.actor_name().to_string(),
                            from: prev_label,
                            to: def_state.label(),
                        },
                    );
                } else if poise_broke && !has_hyper {
                    let dur = if is_boss {
                        cfg.poise_stagger_boss_s
                    } else {
                        cfg.poise_stagger_player_s
                    };
                    def_poise.reset();
                    *def_state = ActionState::Staggered {
                        remaining: dur,
                        total: dur,
                        riposte_vulnerable: is_boss,
                    };
                    def_swing.reset();
                    info!(
                        target: "ashbound::damage",
                        tick = tick.tick,
                        actor = def_role.actor_name(),
                        duration_s = dur,
                        riposte_vulnerable = is_boss,
                        "Poise broken -> Staggered"
                    );
                    recorder.record(
                        tick.tick,
                        tick.time_s,
                        CombatLogEvent::Staggered {
                            actor: def_role.actor_name().to_string(),
                            riposte_vulnerable: is_boss,
                            duration_s: dur,
                        },
                    );
                    recorder.record(
                        tick.tick,
                        tick.time_s,
                        CombatLogEvent::StateTransition {
                            actor: def_role.actor_name().to_string(),
                            from: prev_label,
                            to: def_state.label(),
                        },
                    );
                    stagger_writer.write(StaggeredMessage {
                        entity: attempt.defender,
                        role: *def_role,
                        riposte_vulnerable: is_boss,
                        position: def_tf.translation,
                    });
                } else if !is_boss
                    && !has_hyper
                    && !matches!(*def_state, ActionState::Staggered { .. })
                {
                    let (dur, knockback_speed) = if is_heavy_hit {
                        (cfg.hitstun_player_heavy_s, 5.4)
                    } else {
                        (cfg.hitstun_player_light_s, 3.8)
                    };
                    *def_state = ActionState::HitStun {
                        remaining: dur,
                        total: dur,
                        knockback_dir: flat_dir,
                        knockback_speed,
                    };
                    def_swing.reset();
                    debug!(
                        target: "ashbound::damage",
                        tick = tick.tick,
                        actor = def_role.actor_name(),
                        duration_s = dur,
                        knockback_speed,
                        "Hitstun applied"
                    );
                    recorder.record(
                        tick.tick,
                        tick.time_s,
                        CombatLogEvent::StateTransition {
                            actor: def_role.actor_name().to_string(),
                            from: prev_label,
                            to: def_state.label(),
                        },
                    );
                }

                Resolution::Damaged
            }
        };

        if let Resolution::Parried {
            defender_name,
            parry_elapsed,
        } = resolution
        {
            info!(
                target: "ashbound::damage",
                tick = tick.tick,
                defender = defender_name,
                attacker = attacker_name,
                move_id = attempt.move_id.as_str(),
                parry_elapsed_s = format_args!("{parry_elapsed:.3}"),
                "PARRY SUCCESS!"
            );
            recorder.record(
                tick.tick,
                tick.time_s,
                CombatLogEvent::ParrySuccess {
                    defender: defender_name.to_string(),
                    attacker: attacker_name.to_string(),
                    move_id: attempt.move_id.as_str().to_string(),
                    parry_elapsed_s: parry_elapsed,
                    window: [cfg.parry_active_start_s, cfg.parry_active_end_s],
                },
            );
            parry_writer.write(ParrySuccessMessage {
                defender: attempt.defender,
                attacker: attempt.attacker,
                move_id: attempt.move_id,
                hit_point: attempt.hit_point,
            });
            hitstop.trigger(cfg.hitstop_heavy_s);

            if let Ok((att_role, att_tf, mut att_state, _, _, mut att_swing, _, mut att_react, _)) =
                combatants.get_mut(attempt.attacker)
            {
                if let Some(ref mut react) = att_react {
                    react.trigger(-attempt.attack_dir, att_tf.rotation, 0.45, 1.30);
                }
                let prev = att_state.label();
                let dur = cfg.parry_stagger_duration_s;
                *att_state = ActionState::Staggered {
                    remaining: dur,
                    total: dur,
                    riposte_vulnerable: true,
                };
                att_swing.reset();
                recorder.record(
                    tick.tick,
                    tick.time_s,
                    CombatLogEvent::Staggered {
                        actor: att_role.actor_name().to_string(),
                        riposte_vulnerable: true,
                        duration_s: dur,
                    },
                );
                recorder.record(
                    tick.tick,
                    tick.time_s,
                    CombatLogEvent::StateTransition {
                        actor: att_role.actor_name().to_string(),
                        from: prev,
                        to: att_state.label(),
                    },
                );
                stagger_writer.write(StaggeredMessage {
                    entity: attempt.attacker,
                    role: *att_role,
                    riposte_vulnerable: true,
                    position: att_tf.translation,
                });
            }
        }
    }
}

/// Checks whether a raw hit landed within `cfg.near_miss_window_s` of a parry or dodge
/// window boundary or recent button press, returning `(reason, delta_ms)` for telemetry.
fn detect_near_miss(
    state: &ActionState,
    tracker_opt: Option<&NearMissTracker>,
    now_s: f64,
    cfg: &CombatConfig,
) -> Option<(String, f32)> {
    let window = cfg.near_miss_window_s;

    match *state {
        ActionState::Parry { elapsed } => {
            if elapsed < cfg.parry_active_start_s {
                let delta = cfg.parry_active_start_s - elapsed;
                if delta <= window {
                    let ms = delta * 1000.0;
                    return Some((format!("parry_late_by_{ms:.0}ms"), ms));
                }
            } else if elapsed > cfg.parry_active_end_s {
                let delta = elapsed - cfg.parry_active_end_s;
                if delta <= window {
                    let ms = delta * 1000.0;
                    return Some((format!("parry_early_ended_{ms:.0}ms_ago"), ms));
                }
            }
        }
        ActionState::DodgeRoll { elapsed, .. } => {
            if elapsed < cfg.dodge_iframe_start_s {
                let delta = cfg.dodge_iframe_start_s - elapsed;
                if delta <= window {
                    let ms = delta * 1000.0;
                    return Some((format!("roll_late_by_{ms:.0}ms"), ms));
                }
            } else if elapsed > cfg.dodge_iframe_end_s {
                let delta = elapsed - cfg.dodge_iframe_end_s;
                if delta <= window {
                    let ms = delta * 1000.0;
                    return Some((format!("roll_iframes_ended_{ms:.0}ms_ago"), ms));
                }
            }
        }
        _ => {}
    }

    let tracker = tracker_opt?;
    if let Some(end_s) = tracker.last_parry_window_end_s {
        let delta = (now_s - end_s) as f32;
        if delta > 0.0 && delta <= window {
            let ms = delta * 1000.0;
            return Some((format!("parry_window_ended_{ms:.0}ms_ago"), ms));
        }
    }
    if let Some(end_s) = tracker.last_roll_iframe_end_s {
        let delta = (now_s - end_s) as f32;
        if delta > 0.0 && delta <= window {
            let ms = delta * 1000.0;
            return Some((format!("roll_iframes_ended_{ms:.0}ms_ago"), ms));
        }
    }
    if let Some(press_s) = tracker.last_parry_press_s {
        let delta = (now_s - press_s) as f32;
        if delta >= 0.0 && delta <= window {
            let ms = delta * 1000.0;
            return Some((format!("parry_pressed_{ms:.0}ms_before_hit"), ms));
        }
    }
    if let Some(press_s) = tracker.last_dodge_press_s {
        let delta = (now_s - press_s) as f32;
        if delta >= 0.0 && delta <= window {
            let ms = delta * 1000.0;
            return Some((format!("roll_pressed_{ms:.0}ms_before_hit"), ms));
        }
    }

    None
}
