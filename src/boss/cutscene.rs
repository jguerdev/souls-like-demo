//! Deterministic timeline of Vaelor's Phase 3 transformation cutscene.

use bevy::prelude::*;
use tracing::info;

use crate::boss::BOSS_SPAWN_YAW;
use crate::boss::brain::{BossActorItem, BossWriters};
use crate::combat::CameraBasis;
use crate::combat::state::{
    ActionState, BossCutsceneBeat, BossCutsceneBeatMessage, BossCutsceneMessage, BossCutsceneState,
    BossCutsceneSwordMessage, CutsceneSwordEvent, PHASE3_CUTSCENE_ASCENSION_S,
    PHASE3_CUTSCENE_RIP_CUIRASS_S, PHASE3_CUTSCENE_RIP_LEFT_S, PHASE3_CUTSCENE_RIP_RIGHT_S,
    PHASE3_SWORD_EXTRACT_S, PHASE3_SWORD_PLANT_IMPACT_S,
};
use crate::telemetry::{CombatFlightRecorder, CombatLogEvent, FixedTickCounter};

/// Advances the cutscene by `dt`, firing beats and sword events. Returns `true` on the tick it
/// finishes and hands control back to combat. Does nothing outside `Phase3Cutscene`.
#[allow(clippy::too_many_arguments)]
pub(super) fn tick_phase3_cutscene(
    boss: &mut BossActorItem,
    cutscene: &mut BossCutsceneState,
    basis: &mut CameraBasis,
    recorder: &mut CombatFlightRecorder,
    writers: &mut BossWriters,
    tick: &FixedTickCounter,
    dir_to_player: Vec3,
    dt: f32,
) -> bool {
    let ActionState::Phase3Cutscene {
        ref mut elapsed,
        duration,
    } = *boss.state
    else {
        return false;
    };
    *elapsed += dt;
    boss.body.facing_yaw = BOSS_SPAWN_YAW;
    boss.body.desired_velocity = Vec3::ZERO;
    boss.body.velocity = Vec3::ZERO;
    basis.locked_target = None;
    cutscene.active = true;
    cutscene.boss = Some(boss.entity);
    cutscene.elapsed = *elapsed;
    cutscene.duration = duration;

    let next_beat = BossCutsceneBeat::from_elapsed(*elapsed);
    if *elapsed >= PHASE3_CUTSCENE_RIP_LEFT_S {
        cutscene.left_pauldron_ripped = true;
    }
    if *elapsed >= PHASE3_CUTSCENE_RIP_RIGHT_S {
        cutscene.right_pauldron_ripped = true;
    }
    if *elapsed >= PHASE3_CUTSCENE_RIP_CUIRASS_S {
        cutscene.cuirass_ripped = true;
    }
    if *elapsed >= PHASE3_CUTSCENE_ASCENSION_S {
        cutscene.phase3_form_active = true;
        let swell_u = ((*elapsed - PHASE3_CUTSCENE_ASCENSION_S) / 2.0).clamp(0.0, 1.0);
        let eased = swell_u * swell_u * (3.0 - 2.0 * swell_u);
        cutscene.boss_scale_factor = 1.0 + 0.16 * eased;
    }

    let sword_fwd = Vec3::new(
        -boss.body.facing_yaw.sin(),
        0.0,
        -boss.body.facing_yaw.cos(),
    )
    .normalize_or_zero();
    if *elapsed >= PHASE3_SWORD_PLANT_IMPACT_S
        && *elapsed < PHASE3_SWORD_EXTRACT_S
        && !cutscene.sword_planted
    {
        cutscene.sword_planted = true;
        recorder.record(
            tick.tick,
            tick.time_s,
            CombatLogEvent::BossCutsceneBeat {
                beat: "SwordPlantImpact".to_string(),
            },
        );
        writers.cutscene_sword.write(BossCutsceneSwordMessage {
            boss: boss.entity,
            event: CutsceneSwordEvent::PlantImpact,
            position: boss.tf.translation,
            forward: sword_fwd,
        });
    }
    if *elapsed >= PHASE3_SWORD_EXTRACT_S && !cutscene.sword_ignited {
        cutscene.sword_planted = false;
        cutscene.sword_ignited = true;
        boss.brain.flame_ignited = true;
        recorder.record(
            tick.tick,
            tick.time_s,
            CombatLogEvent::BossCutsceneBeat {
                beat: "SwordExtractionIgnite".to_string(),
            },
        );
        writers.cutscene_sword.write(BossCutsceneSwordMessage {
            boss: boss.entity,
            event: CutsceneSwordEvent::Extraction,
            position: boss.tf.translation,
            forward: sword_fwd,
        });
    }

    if cutscene.current_beat != Some(next_beat) {
        cutscene.current_beat = Some(next_beat);
        let boss_fwd_now = Vec3::new(
            -boss.body.facing_yaw.sin(),
            0.0,
            -boss.body.facing_yaw.cos(),
        )
        .normalize_or_zero();
        info!(
            target: "ashbound::boss_ai",
            tick = tick.tick,
            elapsed_s = format_args!("{:.2}", *elapsed),
            beat = next_beat.as_str(),
            "Vaelor Phase 3 cutscene beat"
        );
        recorder.record(
            tick.tick,
            tick.time_s,
            CombatLogEvent::BossCutsceneBeat {
                beat: next_beat.as_str().to_string(),
            },
        );
        writers.cutscene_beat.write(BossCutsceneBeatMessage {
            boss: boss.entity,
            beat: next_beat,
            position: boss.tf.translation,
            forward: boss_fwd_now,
        });
    }

    if *elapsed >= duration {
        cutscene.active = false;
        cutscene.elapsed = duration;
        cutscene.boss_scale_factor = 1.16;
        cutscene.phase3_form_active = true;
        cutscene.sword_planted = false;
        cutscene.sword_ignited = true;
        boss.brain.flame_ignited = true;
        if cutscene.current_beat != Some(BossCutsceneBeat::Finished) {
            cutscene.current_beat = Some(BossCutsceneBeat::Finished);
            writers.cutscene_beat.write(BossCutsceneBeatMessage {
                boss: boss.entity,
                beat: BossCutsceneBeat::Finished,
                position: boss.tf.translation,
                forward: dir_to_player,
            });
        }
        writers.cutscene.write(BossCutsceneMessage {
            boss: boss.entity,
            started: false,
            position: boss.tf.translation,
        });
        *boss.state = ActionState::Locomotion;
        boss.brain.decision_cooldown = 0.25;
        return true;
    }

    false
}
