//! Recorded sound effects from `assets/audio/sfx/`, each with several takes and a synthesized
//! fallback. `scripts/build_sounds.py` mixes the files.

use super::*;

/// Folder of the recorded sound effects.
pub const SFX_DIR: &str = "assets/audio/sfx";

/// Random pitch change of a take, as a fraction in both directions.
const PITCH_SPREAD: f32 = 0.04;
/// Random volume change of a take: at most this fraction quieter.
const VOLUME_SPREAD: f32 = 0.14;

/// One kind of sound effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SfxSet {
    PlayerSwing,
    BossCleave,
    BossThrust,
    BossPommel,
    BossOverhead,
    BossSpin,
    BossFlameSlash,
    FlameIgnite,
    BossTelegraph,
    BossReady,
    AxeHit,
    GreatswordHit,
    HeavySlam,
    ParryAttempt,
    ParryClang,
    RiposteStab,
    RipostePullout,
    DodgeRoll,
    Heal,
    HealEmpty,
    Footstep,
    BossFootstep,
    ArmorMove,
    ArmorRip,
    EarthShatter,
    SwordPlant,
    SwordPull,
    WindLoop,
    FireLoop,
}

/// File name, number of takes, and the fallback for a take.
pub struct SfxSource {
    pub set: SfxSet,
    pub name: &'static str,
    pub takes: usize,
    pub fallback: fn(usize) -> ProceduralPcmSfx,
}

impl SfxSource {
    /// Path of a take, counted from zero.
    pub fn path(&self, take: usize) -> String {
        format!("{SFX_DIR}/{}_{}.wav", self.name, take + 1)
    }
}

macro_rules! sources {
    ($($set:ident $name:literal x $takes:literal => $fallback:expr;)*) => {
        /// Every recorded sound, in the order of [`SfxSet`].
        pub const SFX_SOURCES: &[SfxSource] = &[$(SfxSource {
            set: SfxSet::$set,
            name: $name,
            takes: $takes,
            fallback: $fallback,
        }),*];
    };
}

sources! {
    PlayerSwing "player_swing" x 4 => |_| synth_swing_whoosh(0.25, 1340.0, 290.0, 0.68);
    BossCleave "boss_cleave" x 4 => |_| synth_swing_whoosh(0.42, 680.0, 140.0, 0.78);
    BossThrust "boss_thrust" x 3 => |_| synth_boss_thrust_whoosh();
    BossPommel "boss_pommel" x 3 => |_| synth_boss_pommel_bash();
    BossOverhead "boss_overhead" x 3 => |_| synth_boss_overhead_whoosh();
    BossSpin "boss_spin" x 3 => |_| synth_boss_spin_whoosh();
    BossFlameSlash "boss_flame_slash" x 3 => |_| synth_boss_flame_slash();
    FlameIgnite "flame_ignite" x 2 => |_| synth_flame_charge_ignite();
    BossTelegraph "boss_telegraph" x 3 => |_| synth_boss_telegraph();
    BossReady "boss_ready" x 4 => |_| synth_parry_attempt();
    AxeHit "axe_hit" x 4 => |take| match take {
        0 => synth_axe_cleave_hit(),
        1 => synth_dark_souls_flesh_slash_variant(0.28, 1.04, 0.94, 0xA8E0_51B7),
        _ => synth_dark_souls_flesh_slash_variant(0.31, 0.94, 0.96, 0xA8E0_51C9),
    };
    GreatswordHit "greatsword_hit" x 4 => |take| match take {
        0 => synth_greatsword_slash_hit(),
        1 => synth_dark_souls_flesh_slash_variant(0.34, 0.86, 0.96, 0xB055_51B3),
        _ => synth_dark_souls_flesh_slash_variant(0.37, 0.80, 0.98, 0xB055_51D5),
    };
    HeavySlam "heavy_slam" x 3 => |take| synth_hit_impact(0.42 + take as f32 * 0.02, 118.0 - take as f32 * 5.0, 0.96);
    ParryAttempt "parry_attempt" x 3 => |_| synth_parry_attempt();
    ParryClang "parry_clang" x 4 => |_| synth_parry_clang();
    RiposteStab "riposte_stab" x 2 => |_| synth_riposte_boom();
    RipostePullout "riposte_pullout" x 2 => |_| synth_riposte_pullout();
    DodgeRoll "dodge_roll" x 4 => |_| synth_dodge_armor_roll();
    Heal "heal" x 1 => |_| synth_heal_chime();
    HealEmpty "heal_empty" x 2 => |_| synth_heal_empty_clink();
    Footstep "footstep" x 6 => |take| synth_hit_impact(0.12, 150.0 + take as f32 * 9.0, 0.16);
    BossFootstep "boss_footstep" x 4 => |take| synth_hit_impact(0.26, 70.0 + take as f32 * 6.0, 0.55);
    ArmorMove "armor_move" x 5 => |_| scaled(synth_parry_attempt(), 0.3);
    ArmorRip "armor_rip" x 2 => |_| synth_armor_rip_clatter();
    EarthShatter "earth_shatter" x 2 => |_| synth_earth_shatter_boom();
    SwordPlant "sword_plant" x 1 => |_| synth_sword_plant_stone();
    SwordPull "sword_pull" x 1 => |_| synth_sword_pull_ignite();
    WindLoop "wind_loop" x 1 => |_| synth_wind_loop();
    FireLoop "fire_loop" x 1 => |_| synth_fire_loop();
}

fn scaled(clip: ProceduralPcmSfx, gain: f32) -> ProceduralPcmSfx {
    ProceduralPcmSfx {
        samples: clip.samples.iter().map(|s| s * gain).collect(),
        sample_rate: clip.sample_rate,
    }
}

/// Builds a loop by blending the end of a longer clip into its start.
fn seamless(samples: Vec<f32>, overlap: usize) -> ProceduralPcmSfx {
    let kept = samples.len() - overlap;
    let samples = (0..kept)
        .map(|i| {
            if i < overlap {
                let t = i as f32 / overlap as f32;
                samples[i] * t + samples[kept + i] * (1.0 - t)
            } else {
                samples[i]
            }
        })
        .collect();
    ProceduralPcmSfx {
        samples,
        sample_rate: SAMPLE_RATE_HZ,
    }
}

/// Fallback wind: noise through a slowly moving filter.
pub fn synth_wind_loop() -> ProceduralPcmSfx {
    let mut rng = 0x51D3_77A1_u32;
    let mut filter = SvfFilter::new();
    let samples = (0..SAMPLE_RATE_HZ * 9)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE_HZ as f32;
            let gust = 0.5 + 0.3 * (t * 0.9).sin() + 0.2 * (t * 2.3).sin();
            let noise = filter.bandpass(white_noise(&mut rng), 260.0 + 240.0 * gust, 1.4);
            (noise * 0.16 * (0.4 + gust)).clamp(-0.5, 0.5)
        })
        .collect();
    seamless(samples, SAMPLE_RATE_HZ as usize)
}

/// Fallback fire: a low rush with random crackles.
pub fn synth_fire_loop() -> ProceduralPcmSfx {
    let mut rng = 0x0F1A_3E05_u32;
    let mut filter = SvfFilter::new();
    let mut pop = 0.0_f32;
    let samples = (0..SAMPLE_RATE_HZ * 7)
        .map(|_| {
            if white_noise(&mut rng) > 0.9996 {
                pop = 0.55;
            }
            pop *= 0.994;
            let rush = filter.lowpass(white_noise(&mut rng), 420.0, 0.8) * 0.10;
            (rush + white_noise(&mut rng) * pop).clamp(-0.8, 0.8)
        })
        .collect();
    seamless(samples, SAMPLE_RATE_HZ as usize / 2)
}

/// Loads or synthesizes every take, in the order of [`SFX_SOURCES`].
pub(super) fn load_recorded_sfx() -> Vec<Vec<ProceduralPcmSfx>> {
    SFX_SOURCES
        .iter()
        .map(|source| {
            (0..source.takes)
                .map(|take| load_wav_or_fallback(source.path(take), || (source.fallback)(take)))
                .collect()
        })
        .collect()
}

/// Chooses takes so that a sound never plays the same take twice in a row, and varies them a
/// little.
#[derive(Resource, Debug)]
pub struct TakePicker {
    last: [usize; SFX_SOURCES.len()],
    noise: u32,
}

impl Default for TakePicker {
    fn default() -> Self {
        Self {
            last: [0; SFX_SOURCES.len()],
            noise: 0x7A6B_1C2D,
        }
    }
}

impl TakePicker {
    /// The next take of `set`.
    pub fn pick(&mut self, set: SfxSet) -> usize {
        let takes = SFX_SOURCES[set as usize].takes;
        let last = &mut self.last[set as usize];
        if takes > 1 {
            let roll = (white_noise(&mut self.noise) * 0.5 + 0.5) * (takes - 1) as f32;
            *last = (*last + 1 + (roll as usize).min(takes - 2)) % takes;
        }
        *last
    }

    /// Playback speed and volume factor for one play.
    pub fn vary(&mut self) -> (f32, f32) {
        (
            1.0 + white_noise(&mut self.noise) * PITCH_SPREAD,
            1.0 - (white_noise(&mut self.noise) * 0.5 + 0.5) * VOLUME_SPREAD,
        )
    }
}
