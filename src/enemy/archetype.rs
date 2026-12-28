//! Data-driven regular enemies (`assets/config/enemies.ron`).

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use bevy::prelude::*;
use serde::Deserialize;
use tracing::{info, warn};

use crate::boss::ai::next_rand_f32;
use crate::combat::combatant::CombatTraits;
use crate::combat::state::AttackId;

/// Runtime path of the archetype file, relative to the working directory.
pub const ENEMIES_PATH: &str = "assets/config/enemies.ron";

/// Copy compiled into the binary, so the game and tests never depend on the filesystem.
const EMBEDDED_ENEMIES: &str = include_str!("../../assets/config/enemies.ron");

/// Every regular enemy type, by key.
#[derive(Resource, Debug, Clone, Default, Deserialize)]
pub struct EnemyTable {
    pub archetypes: HashMap<String, EnemyArchetype>,
}

/// Stats and temperament of one enemy type.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct EnemyArchetype {
    pub name: String,
    pub max_hp: f32,
    pub max_poise: f32,
    pub poise_reset_s: f32,
    pub super_armor: bool,
    pub riposte_on_poise_break: bool,
    pub poise_stagger_s: f32,
    pub hitstun_light_s: f32,
    pub hitstun_heavy_s: f32,
    /// Speed when returning home or circling (m/s).
    pub walk_speed: f32,
    pub chase_speed: f32,
    /// How quickly it turns toward its target (1/s).
    pub turn_rate: f32,
    /// Distance at which it notices a visible player inside `sight_angle_deg`.
    pub sight_range: f32,
    pub sight_angle_deg: f32,
    /// Distance at which it notices a player in any direction.
    pub hearing_range: f32,
    /// Distance from home at which it gives up the chase.
    pub leash_range: f32,
    pub attack_range: f32,
    /// Shortest and longest pause between attacks (seconds).
    pub attack_cooldown_s: (f32, f32),
    /// Moves with their relative weights.
    pub attacks: Vec<(AttackId, f32)>,
}

impl EnemyArchetype {
    pub fn traits(&self) -> CombatTraits {
        CombatTraits {
            super_armor: self.super_armor,
            riposte_on_poise_break: self.riposte_on_poise_break,
            poise_stagger_s: self.poise_stagger_s,
            hitstun_light_s: self.hitstun_light_s,
            hitstun_heavy_s: self.hitstun_heavy_s,
        }
    }

    /// Picks an attack at random, respecting weights.
    pub fn pick_attack(&self, rng: &mut u64) -> Option<AttackId> {
        let total: f32 = self.attacks.iter().map(|(_, w)| w.max(0.0)).sum();
        let mut roll = next_rand_f32(rng) * total;
        for (id, weight) in &self.attacks {
            roll -= weight.max(0.0);
            if roll < 0.0 {
                return Some(*id);
            }
        }
        self.attacks.last().map(|(id, _)| *id)
    }

    /// Picks the pause before the next attack.
    pub fn pick_cooldown(&self, rng: &mut u64) -> f32 {
        let (min, max) = self.attack_cooldown_s;
        min + (max - min) * next_rand_f32(rng)
    }
}

impl EnemyTable {
    /// Parses the table compiled into the binary.
    pub fn embedded() -> Self {
        ron::from_str(EMBEDDED_ENEMIES).unwrap_or_else(|err| {
            warn!(target: "ashbound::assets", error = %err, "Embedded enemy table is invalid");
            Self::default()
        })
    }

    /// Loads the table from `path`, falling back to [`EnemyTable::embedded`].
    pub fn load_or_embedded(path: impl AsRef<Path>) -> Self {
        let path = path.as_ref();
        let Ok(raw) = fs::read_to_string(path) else {
            info!(target: "ashbound::assets", path = %path.display(), "No enemy file; using embedded enemies");
            return Self::embedded();
        };
        ron::from_str(&raw).unwrap_or_else(|err| {
            warn!(target: "ashbound::assets", path = %path.display(), error = %err, "Failed parsing enemies; using embedded enemies");
            Self::embedded()
        })
    }
}
