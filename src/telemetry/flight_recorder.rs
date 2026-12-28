use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;

use bevy::prelude::*;
use serde::{Deserialize, Serialize};
use tracing::{error, info};

/// Structured combat telemetry events serialized as single-line JSONL records
/// in `logs/combat_events.jsonl` and summarized into an in-memory ring buffer
/// for the live `F4` combat log overlay.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "event")]
pub enum CombatLogEvent {
    SessionStart {
        mode: String,
        combat_trace: bool,
    },
    SessionEnd {
        ticks: u64,
        frames: u64,
    },
    InputBuffered {
        actor: String,
        action: String,
        ttl_s: f32,
    },
    InputConsumed {
        actor: String,
        action: String,
        age_s: f32,
    },
    InputExpired {
        actor: String,
        action: String,
    },
    StateTransition {
        actor: String,
        from: String,
        to: String,
    },
    HitboxWindow {
        actor: String,
        move_id: String,
        open: bool,
    },
    DodgeEvade {
        defender: String,
        attacker: String,
        move_id: String,
        remaining_iframe_ms: f32,
    },
    ParrySuccess {
        defender: String,
        attacker: String,
        move_id: String,
        parry_elapsed_s: f32,
        window: [f32; 2],
    },
    NearMissDiagnostic {
        defender: String,
        attacker: String,
        move_id: String,
        reason: String,
        delta_ms: f32,
    },
    DamageApplied {
        attacker: String,
        defender: String,
        move_id: String,
        hp_before: f32,
        hp_after: f32,
        poise_after: f32,
        damage: f32,
        poise_damage: f32,
    },
    StaminaChanged {
        actor: String,
        current: f32,
        max: f32,
        exhausted: bool,
    },
    Staggered {
        actor: String,
        riposte_vulnerable: bool,
        duration_s: f32,
    },
    RiposteExecuted {
        attacker: String,
        defender: String,
        damage: f32,
    },
    HealStarted {
        actor: String,
        charges_remaining: u32,
    },
    HealApplied {
        actor: String,
        amount: f32,
        charges_remaining: u32,
    },
    HealInterrupted {
        actor: String,
        elapsed_s: f32,
        charge_preserved: bool,
    },
    HealEmpty {
        actor: String,
    },
    BossAiDecision {
        distance_m: f32,
        angle_deg: f32,
        phase: u8,
        chosen_move: String,
        weights_summary: String,
    },
    BossPhaseTransition {
        from_phase: u8,
        to_phase: u8,
        hp: f32,
    },
    BossCutsceneBeat {
        beat: String,
    },
}

impl CombatLogEvent {
    /// Compact human-readable summary for the in-game `F4` Combat Event Feed.
    pub fn short_summary(&self, tick: u64) -> String {
        match self {
            Self::SessionStart { mode, .. } => format!("[{tick:05}] Session start ({mode})"),
            Self::SessionEnd { ticks, frames } => {
                format!("[{tick:05}] Session end (ticks={ticks}, frames={frames})")
            }
            Self::InputBuffered {
                actor,
                action,
                ttl_s,
            } => format!("[{tick:05}] {actor} buffered {action} (ttl={ttl_s:.2}s)"),
            Self::InputConsumed {
                actor,
                action,
                age_s,
            } => format!("[{tick:05}] {actor} consumed {action} (age={age_s:.3}s)"),
            Self::InputExpired { actor, action } => {
                format!("[{tick:05}] {actor} buffer expired: {action}")
            }
            Self::StateTransition { actor, from, to } => {
                format!("[{tick:05}] {actor}: {from} -> {to}")
            }
            Self::HitboxWindow {
                actor,
                move_id,
                open,
            } => {
                let state = if *open { "OPEN" } else { "CLOSE" };
                format!("[{tick:05}] {actor} hitbox {move_id} {state}")
            }
            Self::DodgeEvade {
                defender,
                attacker,
                move_id,
                remaining_iframe_ms,
            } => format!(
                "[{tick:05}] {defender} EVADED {attacker}.{move_id} ({remaining_iframe_ms:.0}ms i-frames left)"
            ),
            Self::ParrySuccess {
                defender,
                attacker,
                move_id,
                parry_elapsed_s,
                ..
            } => format!(
                "[{tick:05}] {defender} PARRIED {attacker}.{move_id} at {parry_elapsed_s:.3}s!"
            ),
            Self::NearMissDiagnostic {
                defender,
                move_id,
                reason,
                delta_ms,
                ..
            } => format!(
                "[{tick:05}] NEAR MISS ({defender} vs {move_id}): {reason} ({delta_ms:.1}ms)"
            ),
            Self::DamageApplied {
                attacker,
                defender,
                move_id,
                hp_after,
                damage,
                poise_after,
                ..
            } => format!(
                "[{tick:05}] {attacker}.{move_id} -> {defender} -{damage:.0} HP (hp={hp_after:.0}, poise={poise_after:.0})"
            ),
            Self::StaminaChanged {
                actor,
                current,
                max,
                exhausted,
            } => {
                let tag = if *exhausted { " [EXHAUSTED]" } else { "" };
                format!("[{tick:05}] {actor} stamina {current:.0}/{max:.0}{tag}")
            }
            Self::Staggered {
                actor,
                riposte_vulnerable,
                duration_s,
            } => format!(
                "[{tick:05}] {actor} STAGGERED ({duration_s:.1}s, riposte={riposte_vulnerable})"
            ),
            Self::RiposteExecuted {
                attacker,
                defender,
                damage,
            } => format!("[{tick:05}] {attacker} RIPOSTE {defender} for {damage:.0}!"),
            Self::HealStarted {
                actor,
                charges_remaining,
            } => format!("[{tick:05}] {actor} started drinking flask ({charges_remaining} left)"),
            Self::HealApplied {
                actor,
                amount,
                charges_remaining,
            } => format!(
                "[{tick:05}] {actor} healed +{amount:.0} HP ({charges_remaining} flasks left)"
            ),
            Self::HealInterrupted {
                actor,
                elapsed_s,
                charge_preserved,
            } => format!(
                "[{tick:05}] {actor} heal INTERRUPTED at {elapsed_s:.2}s (charge_preserved={charge_preserved})"
            ),
            Self::HealEmpty { actor } => {
                format!("[{tick:05}] {actor} tried drinking empty flask (0 charges)")
            }
            Self::BossAiDecision {
                distance_m,
                phase,
                chosen_move,
                ..
            } => format!("[{tick:05}] Vaelor P{phase} ({distance_m:.1}m) -> {chosen_move}"),
            Self::BossPhaseTransition {
                from_phase,
                to_phase,
                hp,
            } => format!("[{tick:05}] Vaelor PHASE {from_phase} -> {to_phase} (hp={hp:.0})"),
            Self::BossCutsceneBeat { beat } => {
                format!("[{tick:05}] Vaelor Phase 3 Cutscene: {beat}")
            }
        }
    }
}

/// Top-level JSONL record emitted by [`CombatFlightRecorder`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CombatLogRecord {
    pub tick: u64,
    pub time_s: f64,
    #[serde(flatten)]
    pub event: CombatLogEvent,
}

/// Maximum number of recent records retained for the live `F4` overlay.
const MAX_RECENT_ENTRIES: usize = 32;

/// Tick-indexed JSONL combat telemetry writer & in-memory 32-entry ring buffer.
#[derive(Resource)]
pub struct CombatFlightRecorder {
    writer: Option<BufWriter<File>>,
    recent: VecDeque<CombatLogRecord>,
    total_events: u64,
    unflushed_count: u64,
}

impl Default for CombatFlightRecorder {
    fn default() -> Self {
        Self::in_memory()
    }
}

impl CombatFlightRecorder {
    /// Creates an in-memory-only recorder (ideal for isolated unit tests).
    pub fn in_memory() -> Self {
        Self {
            writer: None,
            recent: VecDeque::with_capacity(MAX_RECENT_ENTRIES),
            total_events: 0,
            unflushed_count: 0,
        }
    }

    /// Creates a recorder writing JSONL lines to `path` (truncating previous session).
    pub fn to_file(path: &Path) -> Self {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
            && let Err(err) = fs::create_dir_all(parent)
        {
            error!(
                target: "ashbound::startup",
                path = %parent.display(),
                error = %err,
                "Failed to create combat telemetry log directory"
            );
            return Self::in_memory();
        }

        match File::create(path) {
            Ok(file) => {
                info!(
                    target: "ashbound::startup",
                    path = %path.display(),
                    "CombatFlightRecorder initialized"
                );
                Self {
                    writer: Some(BufWriter::new(file)),
                    recent: VecDeque::with_capacity(MAX_RECENT_ENTRIES),
                    total_events: 0,
                    unflushed_count: 0,
                }
            }
            Err(err) => {
                error!(
                    target: "ashbound::startup",
                    path = %path.display(),
                    error = %err,
                    "Failed to open combat_events.jsonl; falling back to in-memory telemetry"
                );
                Self::in_memory()
            }
        }
    }

    /// Appends a [`CombatLogEvent::StateTransition`] for `actor` at the current tick.
    pub fn record_transition(
        &mut self,
        tick: &super::FixedTickCounter,
        actor: &str,
        from: String,
        to: String,
    ) {
        self.record(
            tick.tick,
            tick.time_s,
            CombatLogEvent::StateTransition {
                actor: actor.to_string(),
                from,
                to,
            },
        );
    }

    /// Appends a combat event record to both the in-memory ring buffer and the JSONL file.
    pub fn record(&mut self, tick: u64, time_s: f64, event: CombatLogEvent) {
        let record = CombatLogRecord {
            tick,
            time_s: (time_s * 1000.0).round() / 1000.0,
            event,
        };
        self.total_events += 1;
        if self.recent.len() >= MAX_RECENT_ENTRIES {
            self.recent.pop_front();
        }

        if let Some(writer) = self.writer.as_mut() {
            if let Err(err) = serde_json::to_writer(&mut *writer, &record)
                .map_err(std::io::Error::other)
                .and_then(|()| writeln!(writer))
            {
                error!(
                    target: "ashbound::combat",
                    error = %err,
                    "Failed writing JSONL combat record"
                );
            } else {
                self.unflushed_count += 1;
                if self.unflushed_count >= 16 {
                    let _ = writer.flush();
                    self.unflushed_count = 0;
                }
            }
        }
        self.recent.push_back(record);
    }

    /// Explicitly flushes buffered JSONL bytes to disk.
    pub fn flush(&mut self) {
        if let Some(writer) = self.writer.as_mut() {
            if let Err(err) = writer.flush() {
                error!(
                    target: "ashbound::combat",
                    error = %err,
                    "Failed flushing combat_events.jsonl"
                );
            }
            self.unflushed_count = 0;
        }
    }

    /// Returns the most recent human-readable summaries (up to 32 entries), formatted on demand.
    pub fn recent_entries(&self) -> VecDeque<String> {
        self.recent
            .iter()
            .map(|record| record.event.short_summary(record.tick))
            .collect()
    }

    /// Total number of events recorded during this session.
    pub fn total_events(&self) -> u64 {
        self.total_events
    }
}

impl Drop for CombatFlightRecorder {
    fn drop(&mut self) {
        self.flush();
    }
}
