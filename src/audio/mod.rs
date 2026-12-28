use std::f32::consts::{PI, TAU};
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bevy::audio::{
    AddAudioSource, AudioSink, AudioSinkPlayback, ChannelCount, Decodable, PlaybackMode, Sample,
    SampleRate, Source, SpatialScale, Volume,
};
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use tracing::{info, warn};

use crate::boss::{BossPhaseTransitionMessage, BossVaelor};
use crate::combat::combatant::CombatantKind;
use crate::combat::damage::{
    DamageAppliedMessage, HealAppliedMessage, ParrySuccessMessage, RiposteImpactMessage,
    RipostePulloutMessage, StaggeredMessage,
};
use crate::combat::state::{
    ActionState, AttackId, BossCutsceneBeat, BossCutsceneBeatMessage, BossCutsceneState,
    BossCutsceneSwordMessage, CutsceneSwordEvent, PHASE3_CUTSCENE_DURATION_S,
};
use crate::combat::{
    DodgeStartedMessage, FlameIgnitionMessage, HealEmptyMessage, ParryStartedMessage,
    PrayerSpokenMessage, SwingReleaseMessage, SwingStartedMessage,
};

mod cutscene_music;
pub use cutscene_music::{
    synth_phase3_cutscene_music, synth_sword_plant_stone, synth_sword_pull_ignite,
};

/// Optional external Phase 3 cutscene score; the procedural score is used when absent.
pub const PHASE3_CUTSCENE_MUSIC_PATH: &str = "assets/audio/music/phase3_cutscene.wav";

/// Nominal playback gain of the cutscene score (kept well under the spoken line).
pub const CUTSCENE_MUSIC_BASE_VOLUME: f32 = 0.50;

/// Marks the single live cutscene music entity so volume tracks live [`AudioSettings`] and an
/// instant rematch can despawn it.
#[derive(Component, Debug, Clone, Copy)]
pub struct CutsceneMusicPlayer {
    pub base_volume: f32,
}

/// Canonical disk paths for all 6 spoken Paladin prayer voice clips (`prayer_1.wav`..`prayer_6.wav`),
/// ordered 1:1 with [`crate::combat::PRAYER_LINES`].
pub const PRAYER_VOICE_ASSET_PATHS: [&str; 6] = [
    "assets/audio/voice/prayer_1.wav",
    "assets/audio/voice/prayer_2.wav",
    "assets/audio/voice/prayer_3.wav",
    "assets/audio/voice/prayer_4.wav",
    "assets/audio/voice/prayer_5.wav",
    "assets/audio/voice/prayer_6.wav",
];

/// Canonical disk paths for all shipped CC0 human male & Phase 3 demonic-human boss vocal clips.
pub const BOSS_VOICE_ASSET_PATHS: &[&str] = &[
    "assets/audio/voice/grunt_1.wav",
    "assets/audio/voice/grunt_2.wav",
    "assets/audio/voice/grunt_3.wav",
    "assets/audio/voice/grunt_4.wav",
    "assets/audio/voice/scream_1.wav",
    "assets/audio/voice/scream_2.wav",
    "assets/audio/voice/scream_3.wav",
    "assets/audio/voice/scream_4.wav",
    "assets/audio/voice/charge_roar.wav",
    "assets/audio/voice/pain_1.wav",
    "assets/audio/voice/pain_2.wav",
    "assets/audio/voice/death.wav",
    "assets/audio/voice/cutscene_line.wav",
    "assets/audio/voice/phase3_roar.wav",
    "assets/audio/voice/phase3_scream_1.wav",
    "assets/audio/voice/phase3_scream_2.wav",
    "assets/audio/voice/phase3_scream_3.wav",
    "assets/audio/voice/phase3_grunt_1.wav",
    "assets/audio/voice/phase3_grunt_2.wav",
];

/// Persistent audio mixer settings applied to all combat and UI sound effects.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct AudioSettings {
    pub master_volume: f32,
    pub sfx_volume: f32,
    pub muted: bool,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            master_volume: 0.8,
            sfx_volume: 1.0,
            muted: false,
        }
    }
}

impl AudioSettings {
    /// Returns the effective linear playback volume for a clip with nominal `base_vol`.
    /// Returns `0.0` when muted or when either gain is `0.0`.
    pub fn effective_sfx_volume(&self, base_vol: f32) -> f32 {
        if self.muted {
            return 0.0;
        }
        (base_vol.max(0.0) * self.master_volume.clamp(0.0, 1.0) * self.sfx_volume.clamp(0.0, 1.0))
            .clamp(0.0, 1.0)
    }

    /// Adjusts `master_volume` by `delta` (e.g. `±0.10`), clamped to `0.0..=1.0` in clean 10% steps.
    pub fn step_master(&mut self, delta: f32) {
        self.master_volume = (((self.master_volume + delta) * 10.0).round() / 10.0).clamp(0.0, 1.0);
    }

    /// Adjusts `sfx_volume` by `delta` (e.g. `±0.10`), clamped to `0.0..=1.0` in clean 10% steps.
    pub fn step_sfx(&mut self, delta: f32) {
        self.sfx_volume = (((self.sfx_volume + delta) * 10.0).round() / 10.0).clamp(0.0, 1.0);
    }

    /// Returns `master_volume` as an integer percentage `0..=100`.
    pub fn master_percent(&self) -> u32 {
        (self.master_volume.clamp(0.0, 1.0) * 100.0).round() as u32
    }

    /// Returns `sfx_volume` as an integer percentage `0..=100`.
    pub fn sfx_percent(&self) -> u32 {
        (self.sfx_volume.clamp(0.0, 1.0) * 100.0).round() as u32
    }
}

/// Emitted by the Settings -> Audio "Test Sound" button to preview current volume levels.
#[derive(Message, Debug, Clone, Default)]
pub struct TestAudioSoundMessage;

/// Output sample rate in Hz for all procedurally synthesized mono SFX clips.
const SAMPLE_RATE_HZ: u32 = 44_100;

/// Procedural mono f32 PCM audio asset — requires zero external `.wav`/`.ogg` files
/// and zero extra codec dependencies while playing natively through `bevy_audio`.
#[derive(Asset, TypePath, Clone, Debug)]
pub struct ProceduralPcmSfx {
    pub samples: Arc<[f32]>,
    pub sample_rate: u32,
}

/// Iterator + [`Source`] decoder over [`ProceduralPcmSfx`].
pub struct PcmDecoder {
    samples: Arc<[f32]>,
    index: usize,
    sample_rate: SampleRate,
    channels: ChannelCount,
    duration: Duration,
}

impl Iterator for PcmDecoder {
    type Item = Sample;

    fn next(&mut self) -> Option<Self::Item> {
        let s = *self.samples.get(self.index)?;
        self.index += 1;
        Some(s)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let rem = self.samples.len().saturating_sub(self.index);
        (rem, Some(rem))
    }
}

impl Source for PcmDecoder {
    fn current_span_len(&self) -> Option<usize> {
        Some(self.samples.len().saturating_sub(self.index))
    }

    fn channels(&self) -> ChannelCount {
        self.channels
    }

    fn sample_rate(&self) -> SampleRate {
        self.sample_rate
    }

    fn total_duration(&self) -> Option<Duration> {
        Some(self.duration)
    }
}

impl Decodable for ProceduralPcmSfx {
    type Decoder = PcmDecoder;

    fn decoder(&self) -> Self::Decoder {
        let duration = Duration::from_secs_f32(self.samples.len() as f32 / self.sample_rate as f32);
        PcmDecoder {
            samples: Arc::clone(&self.samples),
            index: 0,
            sample_rate: SampleRate::new(self.sample_rate.max(8_000)).unwrap(),
            channels: ChannelCount::new(1).unwrap(),
            duration,
        }
    }
}

/// Decodes a standard RIFF/WAVE PCM file (16-bit, 24-bit, 32-bit int, or 32-bit IEEE float;
/// mono or multi-channel downmixed cleanly to mono) into a [`ProceduralPcmSfx`] bounded in `[-1.0, 1.0]`.
pub fn load_wav_pcm(path: impl AsRef<Path>) -> Result<ProceduralPcmSfx, String> {
    let path = path.as_ref();
    let bytes = fs::read(path).map_err(|e| format!("failed reading {}: {e}", path.display()))?;
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(format!("invalid RIFF/WAVE header in {}", path.display()));
    }

    let mut pos = 12usize;
    let mut audio_fmt: Option<u16> = None;
    let mut channels: Option<u16> = None;
    let mut sample_rate: Option<u32> = None;
    let mut bits_per_sample: Option<u16> = None;
    let mut data_slice: Option<&[u8]> = None;

    while pos + 8 <= bytes.len() {
        let chunk_id = &bytes[pos..pos + 4];
        let chunk_len = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        pos += 8;
        if pos + chunk_len > bytes.len() {
            return Err(format!("truncated WAV chunk in {}", path.display()));
        }
        let chunk = &bytes[pos..pos + chunk_len];
        if chunk_id == b"fmt " && chunk.len() >= 16 {
            audio_fmt = Some(u16::from_le_bytes([chunk[0], chunk[1]]));
            channels = Some(u16::from_le_bytes([chunk[2], chunk[3]]));
            sample_rate = Some(u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]));
            bits_per_sample = Some(u16::from_le_bytes([chunk[14], chunk[15]]));
        } else if chunk_id == b"data" {
            data_slice = Some(chunk);
        }
        pos += chunk_len + (chunk_len & 1);
    }

    let fmt = audio_fmt.ok_or_else(|| format!("missing fmt chunk in {}", path.display()))?;
    let ch = channels.unwrap_or(1).max(1) as usize;
    let sr = sample_rate.unwrap_or(SAMPLE_RATE_HZ).max(8_000);
    let bps = bits_per_sample.unwrap_or(16);
    let data = data_slice.ok_or_else(|| format!("missing data chunk in {}", path.display()))?;

    let bytes_per_sample = (bps as usize) / 8;
    if bytes_per_sample == 0 {
        return Err(format!(
            "invalid bits_per_sample={bps} in {}",
            path.display()
        ));
    }
    let frame_bytes = bytes_per_sample * ch;
    let frame_count = data.len() / frame_bytes;
    let mut mono = Vec::with_capacity(frame_count);

    for f in 0..frame_count {
        let mut sum = 0.0_f32;
        for c in 0..ch {
            let off = f * frame_bytes + c * bytes_per_sample;
            let sample = match (fmt, bps) {
                (1, 16) => i16::from_le_bytes([data[off], data[off + 1]]) as f32 / 32768.0,
                (1, 24) => {
                    let b0 = data[off] as i32;
                    let b1 = (data[off + 1] as i32) << 8;
                    let b2 = (data[off + 2] as i32) << 16;
                    let mut v = b0 | b1 | b2;
                    if v & 0x80_0000 != 0 {
                        v |= !0xFF_FFFF;
                    }
                    v as f32 / 8_388_608.0
                }
                (1, 32) => {
                    i32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
                        as f32
                        / 2_147_483_648.0
                }
                (3, 32) => {
                    f32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
                }
                _ => {
                    return Err(format!(
                        "unsupported WAV format={fmt} bps={bps} in {}",
                        path.display()
                    ));
                }
            };
            sum += if sample.is_finite() { sample } else { 0.0 };
        }
        mono.push((sum / ch as f32).clamp(-1.0, 1.0));
    }

    if mono.is_empty() {
        return Err(format!("empty PCM data in {}", path.display()));
    }

    Ok(ProceduralPcmSfx {
        samples: mono.into(),
        sample_rate: sr,
    })
}

/// Loads a shipped human voice `.wav` file into [`ProceduralPcmSfx`], falling back gracefully
/// to a procedural synthesizer if external audio files are absent (`AGENTS.md` §1.3).
pub fn load_wav_or_fallback(
    path: impl AsRef<Path>,
    fallback: impl FnOnce() -> ProceduralPcmSfx,
) -> ProceduralPcmSfx {
    let path = path.as_ref();
    match load_wav_pcm(path) {
        Ok(clip) => clip,
        Err(err) => {
            warn!(
                target: "ashbound::assets",
                path = %path.display(),
                error = %err,
                "Voice WAV unavailable; using procedural vocal fallback"
            );
            fallback()
        }
    }
}

/// Two-pole state-variable filter providing bandpass, lowpass, and highpass outputs
/// for sculpting broadband steel slashes, tearing cleaves, and non-tonal impact weight.
struct SvfFilter {
    low: f32,
    band: f32,
}

impl SvfFilter {
    /// Creates a zeroed state-variable filter.
    fn new() -> Self {
        Self {
            low: 0.0,
            band: 0.0,
        }
    }

    /// Steps the filter and returns `(lowpass, bandpass, highpass)` at `freq_hz` and quality `q`.
    fn step(&mut self, input: f32, freq_hz: f32, q: f32) -> (f32, f32, f32) {
        let f = (2.0 * (PI * freq_hz.clamp(30.0, 15_500.0) / SAMPLE_RATE_HZ as f32).sin())
            .clamp(0.001, 0.96);
        let damp = (1.0 / q.max(0.5)).clamp(0.06, 1.9);
        self.low += f * self.band;
        let high = input - self.low - damp * self.band;
        self.band += f * high;
        (self.low, self.band, high)
    }

    /// Processes one sample and returns the bandpass output.
    fn bandpass(&mut self, input: f32, freq_hz: f32, q: f32) -> f32 {
        self.step(input, freq_hz, q).1
    }

    /// Processes one sample and returns the lowpass output.
    fn lowpass(&mut self, input: f32, freq_hz: f32, q: f32) -> f32 {
        self.step(input, freq_hz, q).0
    }

    /// Processes one sample and returns the highpass output.
    fn highpass(&mut self, input: f32, freq_hz: f32, q: f32) -> f32 {
        self.step(input, freq_hz, q).2
    }
}

/// Short damped feedback comb filter used to impart razor-steel metallic scraping timbre
/// onto broadband noise without introducing artificial pitched sine "bonk" tones.
struct MetallicComb {
    buf: Vec<f32>,
    idx: usize,
    lp_state: f32,
}

impl MetallicComb {
    /// Creates a comb filter tuned to `delay_samples` (clamped to `>= 4`).
    fn new(delay_samples: usize) -> Self {
        Self {
            buf: vec![0.0; delay_samples.max(4)],
            idx: 0,
            lp_state: 0.0,
        }
    }

    /// Processes one sample with feedback `fb` in `[0.0, 0.85]` and high-frequency damping `damp`.
    fn process(&mut self, input: f32, fb: f32, damp: f32) -> f32 {
        let delayed = self.buf[self.idx];
        self.lp_state += damp.clamp(0.05, 0.95) * (delayed - self.lp_state);
        let out = input + self.lp_state * fb.clamp(0.0, 0.85);
        self.buf[self.idx] = out;
        self.idx = (self.idx + 1) % self.buf.len();
        out
    }
}

/// Tracks boss vocal cooldown gating and deterministic variant cycling so two boss vocals
/// never awkwardly overlap on top of each other.
#[derive(Resource, Default, Debug)]
struct BossVocalTracker {
    next_allowed_time_s: f32,
    last_pain_time_s: f32,
    grunt_idx: usize,
    scream_idx: usize,
    pain_idx: usize,
    p3_grunt_idx: usize,
    p3_scream_idx: usize,
    hit_variant_idx: usize,
    death_played: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CombatSfxClip {
    PlayerSwing,
    BossCleaveWhoosh,
    BossThrustWhoosh,
    BossPommelWhoosh,
    BossOverheadWhoosh,
    BossSpinWhoosh,
    BossFlameSlash,
    FlameChargeIgnite,
    BossTelegraph,
    BossGrunt(usize),
    BossScream(usize),
    BossChargeScream,
    BossPain(usize),
    BossDeath,
    BossCutsceneLine,
    BossPhase3Roar,
    BossPhase3Scream(usize),
    BossPhase3Grunt(usize),
    ArmorRipClatter,
    EarthShatterBoom,
    PlayerAxeSlashHit(usize),
    BossSwordSlashHit(usize),
    HeavyCleaveSlam(usize),
    ParryAttempt,
    ParryClang,
    RiposteBoom,
    RipostePullout,
    DodgeRoll,
    PrayerVoice(usize),
    HealChime,
    HealEmpty,
    Phase2Roar,
    Phase3CutsceneMusic,
    SwordPlantStone,
    SwordPullIgnite,
}

/// Raw PCM clips synthesized/decoded on the background task pool before asset handles are created.
struct SynthesizedCombatSfx {
    player_swing: ProceduralPcmSfx,
    boss_cleave_whoosh: ProceduralPcmSfx,
    boss_thrust_whoosh: ProceduralPcmSfx,
    boss_pommel_whoosh: ProceduralPcmSfx,
    boss_overhead_whoosh: ProceduralPcmSfx,
    boss_spin_whoosh: ProceduralPcmSfx,
    boss_flame_slash: ProceduralPcmSfx,
    flame_charge_ignite: ProceduralPcmSfx,
    boss_telegraph: ProceduralPcmSfx,
    boss_grunts: [ProceduralPcmSfx; 4],
    boss_screams: [ProceduralPcmSfx; 4],
    boss_charge_scream: ProceduralPcmSfx,
    boss_pains: [ProceduralPcmSfx; 2],
    boss_death: ProceduralPcmSfx,
    boss_cutscene_line: ProceduralPcmSfx,
    boss_phase3_roar: ProceduralPcmSfx,
    boss_phase3_screams: [ProceduralPcmSfx; 3],
    boss_phase3_grunts: [ProceduralPcmSfx; 2],
    armor_rip_clatter: ProceduralPcmSfx,
    earth_shatter_boom: ProceduralPcmSfx,
    player_axe_slash_hits: [ProceduralPcmSfx; 3],
    boss_sword_slash_hits: [ProceduralPcmSfx; 3],
    heavy_cleave_slams: [ProceduralPcmSfx; 2],
    parry_attempt: ProceduralPcmSfx,
    parry_clang: ProceduralPcmSfx,
    riposte_boom: ProceduralPcmSfx,
    riposte_pullout: ProceduralPcmSfx,
    dodge_roll: ProceduralPcmSfx,
    prayer_voices: [ProceduralPcmSfx; 6],
    heal_chime: ProceduralPcmSfx,
    heal_empty: ProceduralPcmSfx,
    phase2_roar: ProceduralPcmSfx,
    phase3_cutscene_music: ProceduralPcmSfx,
    sword_plant_stone: ProceduralPcmSfx,
    sword_pull_ignite: ProceduralPcmSfx,
}

impl SynthesizedCombatSfx {
    fn into_library(self, assets: &mut Assets<ProceduralPcmSfx>) -> CombatSfxLibrary {
        let Self {
            player_swing,
            boss_cleave_whoosh,
            boss_thrust_whoosh,
            boss_pommel_whoosh,
            boss_overhead_whoosh,
            boss_spin_whoosh,
            boss_flame_slash,
            flame_charge_ignite,
            boss_telegraph,
            boss_grunts,
            boss_screams,
            boss_charge_scream,
            boss_pains,
            boss_death,
            boss_cutscene_line,
            boss_phase3_roar,
            boss_phase3_screams,
            boss_phase3_grunts,
            armor_rip_clatter,
            earth_shatter_boom,
            player_axe_slash_hits,
            boss_sword_slash_hits,
            heavy_cleave_slams,
            parry_attempt,
            parry_clang,
            riposte_boom,
            riposte_pullout,
            dodge_roll,
            prayer_voices,
            heal_chime,
            heal_empty,
            phase2_roar,
            phase3_cutscene_music,
            sword_plant_stone,
            sword_pull_ignite,
        } = self;
        CombatSfxLibrary {
            player_swing: assets.add(player_swing),
            boss_cleave_whoosh: assets.add(boss_cleave_whoosh),
            boss_thrust_whoosh: assets.add(boss_thrust_whoosh),
            boss_pommel_whoosh: assets.add(boss_pommel_whoosh),
            boss_overhead_whoosh: assets.add(boss_overhead_whoosh),
            boss_spin_whoosh: assets.add(boss_spin_whoosh),
            boss_flame_slash: assets.add(boss_flame_slash),
            flame_charge_ignite: assets.add(flame_charge_ignite),
            boss_telegraph: assets.add(boss_telegraph),
            boss_grunts: boss_grunts.map(|clip| assets.add(clip)),
            boss_screams: boss_screams.map(|clip| assets.add(clip)),
            boss_charge_scream: assets.add(boss_charge_scream),
            boss_pains: boss_pains.map(|clip| assets.add(clip)),
            boss_death: assets.add(boss_death),
            boss_cutscene_line: assets.add(boss_cutscene_line),
            boss_phase3_roar: assets.add(boss_phase3_roar),
            boss_phase3_screams: boss_phase3_screams.map(|clip| assets.add(clip)),
            boss_phase3_grunts: boss_phase3_grunts.map(|clip| assets.add(clip)),
            armor_rip_clatter: assets.add(armor_rip_clatter),
            earth_shatter_boom: assets.add(earth_shatter_boom),
            player_axe_slash_hits: player_axe_slash_hits.map(|clip| assets.add(clip)),
            boss_sword_slash_hits: boss_sword_slash_hits.map(|clip| assets.add(clip)),
            heavy_cleave_slams: heavy_cleave_slams.map(|clip| assets.add(clip)),
            parry_attempt: assets.add(parry_attempt),
            parry_clang: assets.add(parry_clang),
            riposte_boom: assets.add(riposte_boom),
            riposte_pullout: assets.add(riposte_pullout),
            dodge_roll: assets.add(dodge_roll),
            prayer_voices: prayer_voices.map(|clip| assets.add(clip)),
            heal_chime: assets.add(heal_chime),
            heal_empty: assets.add(heal_empty),
            phase2_roar: assets.add(phase2_roar),
            phase3_cutscene_music: assets.add(phase3_cutscene_music),
            sword_plant_stone: assets.add(sword_plant_stone),
            sword_pull_ignite: assets.add(sword_pull_ignite),
        }
    }
}

/// Pre-loaded human boss vocal clips & pre-synthesized combat SFX library held in ECS `Resource`.
#[derive(Resource)]
struct CombatSfxLibrary {
    player_swing: Handle<ProceduralPcmSfx>,
    boss_cleave_whoosh: Handle<ProceduralPcmSfx>,
    boss_thrust_whoosh: Handle<ProceduralPcmSfx>,
    boss_pommel_whoosh: Handle<ProceduralPcmSfx>,
    boss_overhead_whoosh: Handle<ProceduralPcmSfx>,
    boss_spin_whoosh: Handle<ProceduralPcmSfx>,
    boss_flame_slash: Handle<ProceduralPcmSfx>,
    flame_charge_ignite: Handle<ProceduralPcmSfx>,
    boss_telegraph: Handle<ProceduralPcmSfx>,
    boss_grunts: [Handle<ProceduralPcmSfx>; 4],
    boss_screams: [Handle<ProceduralPcmSfx>; 4],
    boss_charge_scream: Handle<ProceduralPcmSfx>,
    boss_pains: [Handle<ProceduralPcmSfx>; 2],
    boss_death: Handle<ProceduralPcmSfx>,
    boss_cutscene_line: Handle<ProceduralPcmSfx>,
    boss_phase3_roar: Handle<ProceduralPcmSfx>,
    boss_phase3_screams: [Handle<ProceduralPcmSfx>; 3],
    boss_phase3_grunts: [Handle<ProceduralPcmSfx>; 2],
    armor_rip_clatter: Handle<ProceduralPcmSfx>,
    earth_shatter_boom: Handle<ProceduralPcmSfx>,
    player_axe_slash_hits: [Handle<ProceduralPcmSfx>; 3],
    boss_sword_slash_hits: [Handle<ProceduralPcmSfx>; 3],
    heavy_cleave_slams: [Handle<ProceduralPcmSfx>; 2],
    parry_attempt: Handle<ProceduralPcmSfx>,
    parry_clang: Handle<ProceduralPcmSfx>,
    riposte_boom: Handle<ProceduralPcmSfx>,
    riposte_pullout: Handle<ProceduralPcmSfx>,
    dodge_roll: Handle<ProceduralPcmSfx>,
    prayer_voices: [Handle<ProceduralPcmSfx>; 6],
    heal_chime: Handle<ProceduralPcmSfx>,
    heal_empty: Handle<ProceduralPcmSfx>,
    phase2_roar: Handle<ProceduralPcmSfx>,
    phase3_cutscene_music: Handle<ProceduralPcmSfx>,
    sword_plant_stone: Handle<ProceduralPcmSfx>,
    sword_pull_ignite: Handle<ProceduralPcmSfx>,
}

impl CombatSfxLibrary {
    fn handle(&self, clip: CombatSfxClip) -> Handle<ProceduralPcmSfx> {
        match clip {
            CombatSfxClip::PlayerSwing => self.player_swing.clone(),
            CombatSfxClip::BossCleaveWhoosh => self.boss_cleave_whoosh.clone(),
            CombatSfxClip::BossThrustWhoosh => self.boss_thrust_whoosh.clone(),
            CombatSfxClip::BossPommelWhoosh => self.boss_pommel_whoosh.clone(),
            CombatSfxClip::BossOverheadWhoosh => self.boss_overhead_whoosh.clone(),
            CombatSfxClip::BossSpinWhoosh => self.boss_spin_whoosh.clone(),
            CombatSfxClip::BossFlameSlash => self.boss_flame_slash.clone(),
            CombatSfxClip::FlameChargeIgnite => self.flame_charge_ignite.clone(),
            CombatSfxClip::BossTelegraph => self.boss_telegraph.clone(),
            CombatSfxClip::BossGrunt(i) => self.boss_grunts[i % self.boss_grunts.len()].clone(),
            CombatSfxClip::BossScream(i) => self.boss_screams[i % self.boss_screams.len()].clone(),
            CombatSfxClip::BossChargeScream => self.boss_charge_scream.clone(),
            CombatSfxClip::BossPain(i) => self.boss_pains[i % self.boss_pains.len()].clone(),
            CombatSfxClip::BossDeath => self.boss_death.clone(),
            CombatSfxClip::BossCutsceneLine => self.boss_cutscene_line.clone(),
            CombatSfxClip::BossPhase3Roar => self.boss_phase3_roar.clone(),
            CombatSfxClip::BossPhase3Scream(i) => {
                self.boss_phase3_screams[i % self.boss_phase3_screams.len()].clone()
            }
            CombatSfxClip::BossPhase3Grunt(i) => {
                self.boss_phase3_grunts[i % self.boss_phase3_grunts.len()].clone()
            }
            CombatSfxClip::ArmorRipClatter => self.armor_rip_clatter.clone(),
            CombatSfxClip::EarthShatterBoom => self.earth_shatter_boom.clone(),
            CombatSfxClip::PlayerAxeSlashHit(i) => {
                self.player_axe_slash_hits[i % self.player_axe_slash_hits.len()].clone()
            }
            CombatSfxClip::BossSwordSlashHit(i) => {
                self.boss_sword_slash_hits[i % self.boss_sword_slash_hits.len()].clone()
            }
            CombatSfxClip::HeavyCleaveSlam(i) => {
                self.heavy_cleave_slams[i % self.heavy_cleave_slams.len()].clone()
            }
            CombatSfxClip::ParryAttempt => self.parry_attempt.clone(),
            CombatSfxClip::ParryClang => self.parry_clang.clone(),
            CombatSfxClip::RiposteBoom => self.riposte_boom.clone(),
            CombatSfxClip::RipostePullout => self.riposte_pullout.clone(),
            CombatSfxClip::DodgeRoll => self.dodge_roll.clone(),
            CombatSfxClip::PrayerVoice(i) => {
                self.prayer_voices[i % self.prayer_voices.len()].clone()
            }
            CombatSfxClip::HealChime => self.heal_chime.clone(),
            CombatSfxClip::HealEmpty => self.heal_empty.clone(),
            CombatSfxClip::Phase2Roar => self.phase2_roar.clone(),
            CombatSfxClip::Phase3CutsceneMusic => self.phase3_cutscene_music.clone(),
            CombatSfxClip::SwordPlantStone => self.sword_plant_stone.clone(),
            CombatSfxClip::SwordPullIgnite => self.sword_pull_ignite.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct SfxPlayback {
    clip: CombatSfxClip,
    volume: f32,
}

#[derive(Resource, Default)]
struct QueuedCombatSfxRequests {
    requests: Vec<SfxPlayback>,
}

#[derive(SystemParam)]
struct CombatAudioPlayback<'w> {
    settings: Res<'w, AudioSettings>,
    queued: ResMut<'w, QueuedCombatSfxRequests>,
}

#[derive(Resource)]
struct PendingCombatSfxTask {
    task: Task<SynthesizedCombatSfx>,
    started_at: Instant,
}

/// Procedural Souls combat audio plugin (windowed mode only; silent no-op in headless).
pub struct CombatAudioPlugin;

impl Plugin for CombatAudioPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AudioSettings>()
            .init_resource::<BossVocalTracker>()
            .init_resource::<QueuedCombatSfxRequests>()
            .add_message::<TestAudioSoundMessage>()
            .add_audio_source::<ProceduralPcmSfx>()
            .add_systems(Startup, setup_combat_sfx)
            .add_systems(
                Update,
                (
                    poll_combat_sfx_setup,
                    play_combat_sfx_system,
                    play_minion_sfx_system,
                    sync_cutscene_music_system,
                )
                    .chain(),
            );
    }
}

/// Dispatches synthesis and WAV decoding of the full combat audio library to the compute pool.
fn setup_combat_sfx(mut commands: Commands) {
    let started_at = Instant::now();
    let task = AsyncComputeTaskPool::get().spawn(async move { synthesize_combat_sfx_clips() });
    commands.insert_resource(PendingCombatSfxTask { task, started_at });
    info!(
        target: "ashbound::startup",
        elapsed_ms = format_args!("{:.2}", started_at.elapsed().as_secs_f64() * 1000.0),
        "Queued combat SFX synthesis off main thread"
    );
}

/// Polls the background SFX task and installs the asset library on the main thread once ready.
fn poll_combat_sfx_setup(
    mut commands: Commands,
    pending: Option<ResMut<PendingCombatSfxTask>>,
    mut assets: ResMut<Assets<ProceduralPcmSfx>>,
) {
    let Some(mut pending) = pending else {
        return;
    };
    let Some(clips) = block_on(poll_once(&mut pending.task)) else {
        return;
    };
    let elapsed_ms = pending.started_at.elapsed().as_secs_f64() * 1000.0;
    let install_started = Instant::now();
    let lib = clips.into_library(&mut assets);
    let install_ms = install_started.elapsed().as_secs_f64() * 1000.0;
    commands.remove_resource::<PendingCombatSfxTask>();
    commands.insert_resource(lib);
    info!(
        target: "ashbound::startup",
        elapsed_ms = format_args!("{elapsed_ms:.1}"),
        install_ms = format_args!("{install_ms:.2}"),
        voice_clips = BOSS_VOICE_ASSET_PATHS.len(),
        prayer_clips = PRAYER_VOICE_ASSET_PATHS.len(),
        "Loaded authentic human boss vocal library, Paladin prayer voices & combat SFX"
    );
}

fn spawn_sfx_playback(commands: &mut Commands, lib: &CombatSfxLibrary, playback: SfxPlayback) {
    let handle = lib.handle(playback.clip);
    if matches!(playback.clip, CombatSfxClip::Phase3CutsceneMusic) {
        commands.spawn((
            CutsceneMusicPlayer {
                base_volume: CUTSCENE_MUSIC_BASE_VOLUME,
            },
            AudioPlayer(handle),
            PlaybackSettings {
                mode: PlaybackMode::Despawn,
                volume: Volume::Linear(playback.volume),
                ..default()
            },
        ));
    } else {
        commands.spawn((
            AudioPlayer(handle),
            PlaybackSettings {
                mode: PlaybackMode::Despawn,
                volume: Volume::Linear(playback.volume),
                ..default()
            },
        ));
    }
}

fn synthesize_combat_sfx_clips() -> SynthesizedCombatSfx {
    SynthesizedCombatSfx {
        player_swing: synth_swing_whoosh(0.25, 1340.0, 290.0, 0.68),
        boss_cleave_whoosh: synth_swing_whoosh(0.42, 680.0, 140.0, 0.78),
        boss_thrust_whoosh: synth_boss_thrust_whoosh(),
        boss_pommel_whoosh: synth_boss_pommel_bash(),
        boss_overhead_whoosh: synth_boss_overhead_whoosh(),
        boss_spin_whoosh: synth_boss_spin_whoosh(),
        boss_flame_slash: synth_boss_flame_slash(),
        flame_charge_ignite: synth_flame_charge_ignite(),
        boss_telegraph: synth_boss_telegraph(),
        boss_grunts: [
            load_wav_or_fallback("assets/audio/voice/grunt_1.wav", synth_boss_grunt_a),
            load_wav_or_fallback("assets/audio/voice/grunt_2.wav", synth_boss_grunt_b),
            load_wav_or_fallback("assets/audio/voice/grunt_3.wav", synth_boss_grunt_a),
            load_wav_or_fallback("assets/audio/voice/grunt_4.wav", synth_boss_grunt_b),
        ],
        boss_screams: [
            load_wav_or_fallback("assets/audio/voice/scream_1.wav", synth_boss_scream_a),
            load_wav_or_fallback("assets/audio/voice/scream_2.wav", synth_boss_scream_b),
            load_wav_or_fallback("assets/audio/voice/scream_3.wav", synth_boss_scream_a),
            load_wav_or_fallback("assets/audio/voice/scream_4.wav", synth_boss_scream_b),
        ],
        boss_charge_scream: load_wav_or_fallback(
            "assets/audio/voice/charge_roar.wav",
            synth_boss_charge_scream,
        ),
        boss_pains: [
            load_wav_or_fallback("assets/audio/voice/pain_1.wav", synth_boss_pain_grunt),
            load_wav_or_fallback("assets/audio/voice/pain_2.wav", synth_boss_pain_grunt),
        ],
        boss_death: load_wav_or_fallback("assets/audio/voice/death.wav", synth_boss_pain_grunt),
        boss_cutscene_line: load_wav_or_fallback(
            "assets/audio/voice/cutscene_line.wav",
            synth_boss_charge_scream,
        ),
        boss_phase3_roar: load_wav_or_fallback(
            "assets/audio/voice/phase3_roar.wav",
            synth_boss_charge_scream,
        ),
        boss_phase3_screams: [
            load_wav_or_fallback(
                "assets/audio/voice/phase3_scream_1.wav",
                synth_boss_scream_a,
            ),
            load_wav_or_fallback(
                "assets/audio/voice/phase3_scream_2.wav",
                synth_boss_scream_b,
            ),
            load_wav_or_fallback(
                "assets/audio/voice/phase3_scream_3.wav",
                synth_boss_charge_scream,
            ),
        ],
        boss_phase3_grunts: [
            load_wav_or_fallback("assets/audio/voice/phase3_grunt_1.wav", synth_boss_grunt_a),
            load_wav_or_fallback("assets/audio/voice/phase3_grunt_2.wav", synth_boss_grunt_b),
        ],
        armor_rip_clatter: synth_armor_rip_clatter(),
        earth_shatter_boom: synth_earth_shatter_boom(),
        player_axe_slash_hits: [
            synth_axe_cleave_hit(),
            synth_dark_souls_flesh_slash_variant(0.28, 1.04, 0.94, 0xA8E0_51B7_u32),
            synth_dark_souls_flesh_slash_variant(0.31, 0.94, 0.96, 0xA8E0_51C9_u32),
        ],
        boss_sword_slash_hits: [
            synth_greatsword_slash_hit(),
            synth_dark_souls_flesh_slash_variant(0.34, 0.86, 0.96, 0xB055_51B3_u32),
            synth_dark_souls_flesh_slash_variant(0.37, 0.80, 0.98, 0xB055_51D5_u32),
        ],
        heavy_cleave_slams: [
            synth_hit_impact(0.42, 118.0, 0.96),
            synth_hit_impact(0.45, 108.0, 0.98),
        ],
        parry_attempt: synth_parry_attempt(),
        parry_clang: synth_parry_clang(),
        riposte_boom: synth_riposte_boom(),
        riposte_pullout: synth_riposte_pullout(),
        dodge_roll: synth_dodge_armor_roll(),
        prayer_voices: [
            load_wav_or_fallback(PRAYER_VOICE_ASSET_PATHS[0], || {
                synth_prayer_choral_fallback(0)
            }),
            load_wav_or_fallback(PRAYER_VOICE_ASSET_PATHS[1], || {
                synth_prayer_choral_fallback(1)
            }),
            load_wav_or_fallback(PRAYER_VOICE_ASSET_PATHS[2], || {
                synth_prayer_choral_fallback(2)
            }),
            load_wav_or_fallback(PRAYER_VOICE_ASSET_PATHS[3], || {
                synth_prayer_choral_fallback(3)
            }),
            load_wav_or_fallback(PRAYER_VOICE_ASSET_PATHS[4], || {
                synth_prayer_choral_fallback(4)
            }),
            load_wav_or_fallback(PRAYER_VOICE_ASSET_PATHS[5], || {
                synth_prayer_choral_fallback(5)
            }),
        ],
        heal_chime: synth_heal_chime(),
        heal_empty: synth_heal_empty_clink(),
        phase2_roar: synth_phase2_roar(),
        phase3_cutscene_music: if Path::new(PHASE3_CUTSCENE_MUSIC_PATH).exists() {
            load_wav_or_fallback(PHASE3_CUTSCENE_MUSIC_PATH, || {
                synth_phase3_cutscene_music(PHASE3_CUTSCENE_DURATION_S)
            })
        } else {
            synth_phase3_cutscene_music(PHASE3_CUTSCENE_DURATION_S)
        },
        sword_plant_stone: synth_sword_plant_stone(),
        sword_pull_ignite: synth_sword_pull_ignite(),
    }
}

/// Bundled combat message readers driving procedural combat audio playback.
#[derive(SystemParam)]
struct CombatAudioReaders<'w, 's> {
    swing_start: MessageReader<'w, 's, SwingStartedMessage>,
    swing_release: MessageReader<'w, 's, SwingReleaseMessage>,
    flame_ignite: MessageReader<'w, 's, FlameIgnitionMessage>,
    parry_start: MessageReader<'w, 's, ParryStartedMessage>,
    damage: MessageReader<'w, 's, DamageAppliedMessage>,
    parry_success: MessageReader<'w, 's, ParrySuccessMessage>,
    staggered: MessageReader<'w, 's, StaggeredMessage>,
    riposte: MessageReader<'w, 's, RiposteImpactMessage>,
    riposte_pullout: MessageReader<'w, 's, RipostePulloutMessage>,
    dodge: MessageReader<'w, 's, DodgeStartedMessage>,
    prayer_spoken: MessageReader<'w, 's, PrayerSpokenMessage>,
    heal: MessageReader<'w, 's, HealAppliedMessage>,
    heal_empty: MessageReader<'w, 's, HealEmptyMessage>,
    phase: MessageReader<'w, 's, BossPhaseTransitionMessage>,
    cutscene_beat: MessageReader<'w, 's, BossCutsceneBeatMessage>,
    cutscene_sword: MessageReader<'w, 's, BossCutsceneSwordMessage>,
    test_sound: MessageReader<'w, 's, TestAudioSoundMessage>,
    music_q: Query<'w, 's, Entity, With<CutsceneMusicPlayer>>,
}

/// Distance scale for positional sounds: full volume within about 8 m of the camera, then fading
/// with the square of the distance.
const MINION_SPATIAL_SCALE: f32 = 0.12;

/// Plays regular enemies' sounds from where they happen, so off-screen threats can be heard.
fn play_minion_sfx_system(
    mut commands: Commands,
    lib: Option<Res<CombatSfxLibrary>>,
    settings: Res<AudioSettings>,
    mut swings: MessageReader<SwingReleaseMessage>,
    mut hits: MessageReader<DamageAppliedMessage>,
    mut hit_variant: Local<usize>,
) {
    let swing_sounds = swings
        .read()
        .filter(|ev| matches!(ev.kind, CombatantKind::Minion))
        .map(|ev| (CombatSfxClip::PlayerSwing, 0.60, ev.position));
    let hit_sounds = hits
        .read()
        .filter(|ev| matches!(ev.defender_kind, CombatantKind::Minion))
        .map(|ev| {
            *hit_variant = hit_variant.wrapping_add(1);
            let (clip, volume) = if ev.damage >= 280.0 {
                (CombatSfxClip::HeavyCleaveSlam(*hit_variant), 0.90)
            } else {
                (CombatSfxClip::PlayerAxeSlashHit(*hit_variant), 0.86)
            };
            (clip, volume, ev.hit_point)
        });
    for (clip, base_volume, position) in swing_sounds.chain(hit_sounds) {
        let volume = settings.effective_sfx_volume(base_volume);
        let Some(lib) = lib.as_deref().filter(|_| volume > 0.0001) else {
            continue;
        };
        commands.spawn((
            AudioPlayer(lib.handle(clip)),
            PlaybackSettings {
                mode: PlaybackMode::Despawn,
                volume: Volume::Linear(volume),
                spatial: true,
                spatial_scale: Some(SpatialScale::new(MINION_SPATIAL_SCALE)),
                ..default()
            },
            Transform::from_translation(position),
        ));
    }
}

/// Spawns auto-despawning one-shot `AudioPlayer` entities in response to combat & cutscene messages.
fn play_combat_sfx_system(
    mut commands: Commands,
    time: Res<Time>,
    lib: Option<Res<CombatSfxLibrary>>,
    playback: CombatAudioPlayback,
    mut vocal: ResMut<BossVocalTracker>,
    boss_q: Query<(&BossVaelor, &ActionState)>,
    mut events: CombatAudioReaders,
) {
    let CombatAudioPlayback {
        settings: audio_settings,
        mut queued,
    } = playback;
    let lib = lib.as_deref();
    if let Some(lib) = lib {
        let requests = std::mem::take(&mut queued.requests);
        for playback in requests {
            spawn_sfx_playback(&mut commands, lib, playback);
        }
    }

    let now = time.elapsed_secs();
    let (boss_phase, boss_dead) = boss_q
        .single()
        .map(|(b, s)| (b.phase, s.is_dead()))
        .unwrap_or((1, false));

    let mut play_sfx = |commands: &mut Commands, clip: CombatSfxClip, base_vol: f32| {
        let volume = audio_settings.effective_sfx_volume(base_vol);
        if volume <= 0.0001 {
            return;
        }
        let playback = SfxPlayback { clip, volume };
        if let Some(lib) = lib {
            spawn_sfx_playback(commands, lib, playback);
        } else {
            queued.requests.push(playback);
        }
    };

    if boss_dead && !vocal.death_played {
        vocal.death_played = true;
        play_sfx(&mut commands, CombatSfxClip::BossDeath, 0.92);
        vocal.next_allowed_time_s = now + 2.0;
    } else if !boss_dead && vocal.death_played {
        vocal.death_played = false;
    }

    for ev in events.cutscene_beat.read() {
        match ev.beat {
            BossCutsceneBeat::KneelDialogue => {
                // Dark cathedral score under the spoken line (single instance; tracked for
                // live volume sync and instant-rematch despawn).
                for e in &events.music_q {
                    commands.entity(e).despawn();
                }
                play_sfx(
                    &mut commands,
                    CombatSfxClip::Phase3CutsceneMusic,
                    CUTSCENE_MUSIC_BASE_VOLUME,
                );
                play_sfx(&mut commands, CombatSfxClip::BossCutsceneLine, 0.96);
                vocal.next_allowed_time_s = now + 5.00;
            }
            BossCutsceneBeat::RipLeftPauldron | BossCutsceneBeat::RipRightPauldron => {
                play_sfx(&mut commands, CombatSfxClip::ArmorRipClatter, 0.88);
                play_sfx(
                    &mut commands,
                    CombatSfxClip::BossGrunt(vocal.grunt_idx),
                    0.78,
                );
                vocal.grunt_idx = vocal.grunt_idx.wrapping_add(1);
                vocal.next_allowed_time_s = now + 0.85;
            }
            BossCutsceneBeat::RipCuirass => {
                play_sfx(&mut commands, CombatSfxClip::ArmorRipClatter, 0.96);
                play_sfx(
                    &mut commands,
                    CombatSfxClip::BossScream(vocal.scream_idx),
                    0.88,
                );
                vocal.scream_idx = vocal.scream_idx.wrapping_add(1);
                vocal.next_allowed_time_s = now + 1.00;
            }
            BossCutsceneBeat::MuscularAscension => {
                play_sfx(&mut commands, CombatSfxClip::BossPhase3Roar, 0.98);
                play_sfx(&mut commands, CombatSfxClip::EarthShatterBoom, 0.86);
                vocal.next_allowed_time_s = now + 2.40;
            }
            BossCutsceneBeat::SwordPullAndIgnite => {
                // Steel-on-stone extraction screech building to the roaring inferno whoosh.
                play_sfx(&mut commands, CombatSfxClip::SwordPullIgnite, 0.98);
                vocal.next_allowed_time_s = now + 1.20;
            }
            _ => {}
        }
    }

    for ev in events.cutscene_sword.read() {
        match ev.event {
            CutsceneSwordEvent::PlantImpact => {
                play_sfx(&mut commands, CombatSfxClip::SwordPlantStone, 1.0);
            }
            CutsceneSwordEvent::Extraction => {
                play_sfx(&mut commands, CombatSfxClip::FlameChargeIgnite, 0.92);
            }
        }
    }

    for ev in events.flame_ignite.read() {
        play_sfx(&mut commands, CombatSfxClip::FlameChargeIgnite, 0.90);
        if matches!(ev.kind, CombatantKind::Boss) {
            if boss_phase >= 3 {
                play_sfx(
                    &mut commands,
                    CombatSfxClip::BossPhase3Scream(vocal.p3_scream_idx),
                    0.92,
                );
                vocal.p3_scream_idx = vocal.p3_scream_idx.wrapping_add(1);
            } else {
                play_sfx(&mut commands, CombatSfxClip::BossChargeScream, 0.88);
            }
            vocal.next_allowed_time_s = now + 1.05;
        }
    }

    for ev in events.swing_start.read() {
        if matches!(ev.kind, CombatantKind::Boss) {
            if matches!(
                ev.move_id,
                AttackId::OverheadSlam
                    | AttackId::AshJumpSlam
                    | AttackId::LungingThrust
                    | AttackId::ExecutionerUppercut
                    | AttackId::WhirlwindTempest
                    | AttackId::FeintBackhopThrust
                    | AttackId::EarthshakerSweep
                    | AttackId::CinderChargeSlash
                    | AttackId::InfernoExecutionSlam
                    | AttackId::CataclysmicFlameFissure
                    | AttackId::TectonicInfernoSlam
                    | AttackId::DemonicEmberRampage
                    | AttackId::VolcanicUproot
            ) {
                play_sfx(&mut commands, CombatSfxClip::BossTelegraph, 0.48);
            }
            if ev.move_id == AttackId::AshJumpSlam && now >= vocal.next_allowed_time_s {
                let clip = if boss_phase >= 3 {
                    CombatSfxClip::BossPhase3Roar
                } else {
                    CombatSfxClip::BossChargeScream
                };
                play_sfx(&mut commands, clip, 0.86);
                vocal.next_allowed_time_s = now + 1.10;
            }
        }
    }

    for ev in events.swing_release.read() {
        match ev.kind {
            // Handled by `play_minion_sfx_system`.
            CombatantKind::Minion => {}
            CombatantKind::Player => {
                play_sfx(&mut commands, CombatSfxClip::PlayerSwing, 0.60);
            }
            CombatantKind::Boss => {
                let (whoosh_clip, whoosh_vol) = match ev.move_id {
                    AttackId::LungingThrust | AttackId::FeintBackhopThrust => {
                        (CombatSfxClip::BossThrustWhoosh, 0.78)
                    }
                    AttackId::PommelBash => (CombatSfxClip::BossPommelWhoosh, 0.78),
                    AttackId::OverheadSlam
                    | AttackId::ExecutionerUppercut
                    | AttackId::AshJumpSlam => (CombatSfxClip::BossOverheadWhoosh, 0.82),
                    AttackId::BackstepSweep
                    | AttackId::WhirlwindTempest
                    | AttackId::EarthshakerSweep => (CombatSfxClip::BossSpinWhoosh, 0.80),
                    AttackId::CinderChargeSlash
                    | AttackId::InfernoExecutionSlam
                    | AttackId::CataclysmicFlameFissure
                    | AttackId::TectonicInfernoSlam
                    | AttackId::DemonicEmberRampage
                    | AttackId::VolcanicUproot => (CombatSfxClip::BossFlameSlash, 0.90),
                    _ if boss_phase >= 3 => (CombatSfxClip::BossFlameSlash, 0.84),
                    _ => (CombatSfxClip::BossCleaveWhoosh, 0.76),
                };
                play_sfx(&mut commands, whoosh_clip, whoosh_vol);

                if matches!(
                    ev.move_id,
                    AttackId::CataclysmicFlameFissure
                        | AttackId::TectonicInfernoSlam
                        | AttackId::VolcanicUproot
                ) {
                    play_sfx(&mut commands, CombatSfxClip::EarthShatterBoom, 0.92);
                }

                if now >= vocal.next_allowed_time_s {
                    if boss_phase >= 3 {
                        match ev.move_id {
                            AttackId::Cleave1
                            | AttackId::Cleave2
                            | AttackId::PommelBash
                            | AttackId::SidestepSlash
                            | AttackId::BackstepSweep
                            | AttackId::DemonicEmberRampage => {
                                play_sfx(
                                    &mut commands,
                                    CombatSfxClip::BossPhase3Grunt(vocal.p3_grunt_idx),
                                    0.86,
                                );
                                vocal.p3_grunt_idx = vocal.p3_grunt_idx.wrapping_add(1);
                                vocal.next_allowed_time_s = now + 0.52;
                            }
                            _ => {
                                play_sfx(
                                    &mut commands,
                                    CombatSfxClip::BossPhase3Scream(vocal.p3_scream_idx),
                                    0.92,
                                );
                                vocal.p3_scream_idx = vocal.p3_scream_idx.wrapping_add(1);
                                vocal.next_allowed_time_s = now + 0.90;
                            }
                        }
                    } else {
                        match ev.move_id {
                            AttackId::Cleave1
                            | AttackId::Cleave2
                            | AttackId::PommelBash
                            | AttackId::SidestepSlash
                            | AttackId::BackstepSweep => {
                                play_sfx(
                                    &mut commands,
                                    CombatSfxClip::BossGrunt(vocal.grunt_idx),
                                    0.80,
                                );
                                vocal.grunt_idx = vocal.grunt_idx.wrapping_add(1);
                                vocal.next_allowed_time_s = now + 0.44;
                            }
                            AttackId::OverheadSlam
                            | AttackId::LungingThrust
                            | AttackId::ExecutionerUppercut
                            | AttackId::WhirlwindTempest
                            | AttackId::FeintBackhopThrust
                            | AttackId::EarthshakerSweep => {
                                play_sfx(
                                    &mut commands,
                                    CombatSfxClip::BossScream(vocal.scream_idx),
                                    0.86,
                                );
                                vocal.scream_idx = vocal.scream_idx.wrapping_add(1);
                                vocal.next_allowed_time_s = now + 0.82;
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }

    for _ in events.parry_start.read() {
        play_sfx(&mut commands, CombatSfxClip::ParryAttempt, 0.62);
    }

    for ev in events.damage.read() {
        if matches!(ev.defender_kind, CombatantKind::Minion) {
            continue;
        }
        let idx = vocal.hit_variant_idx;
        vocal.hit_variant_idx = vocal.hit_variant_idx.wrapping_add(1);
        let (clip, vol) = if ev.damage >= 280.0 {
            (CombatSfxClip::HeavyCleaveSlam(idx), 0.90)
        } else if matches!(ev.defender_kind, CombatantKind::Boss) {
            (CombatSfxClip::PlayerAxeSlashHit(idx), 0.86)
        } else {
            (CombatSfxClip::BossSwordSlashHit(idx), 0.88)
        };
        play_sfx(&mut commands, clip, vol);
    }

    for _ in events.parry_success.read() {
        play_sfx(&mut commands, CombatSfxClip::ParryClang, 0.92);
    }

    for ev in events.staggered.read() {
        if matches!(ev.kind, CombatantKind::Boss) && now - vocal.last_pain_time_s >= 0.30 {
            play_sfx(&mut commands, CombatSfxClip::BossPain(vocal.pain_idx), 0.88);
            vocal.pain_idx = vocal.pain_idx.wrapping_add(1);
            vocal.last_pain_time_s = now;
            vocal.next_allowed_time_s = now + 0.65;
        }
    }

    for ev in events.riposte.read() {
        play_sfx(&mut commands, CombatSfxClip::RiposteBoom, 0.94);
        if boss_q.contains(ev.defender) && now - vocal.last_pain_time_s >= 0.25 {
            play_sfx(&mut commands, CombatSfxClip::BossPain(vocal.pain_idx), 0.90);
            vocal.pain_idx = vocal.pain_idx.wrapping_add(1);
            vocal.last_pain_time_s = now;
            vocal.next_allowed_time_s = now + 0.72;
        }
    }

    for _ in events.riposte_pullout.read() {
        play_sfx(&mut commands, CombatSfxClip::RipostePullout, 0.86);
    }

    for _ in events.dodge.read() {
        play_sfx(&mut commands, CombatSfxClip::DodgeRoll, 0.48);
    }

    for ev in events.prayer_spoken.read() {
        play_sfx(
            &mut commands,
            CombatSfxClip::PrayerVoice(ev.line_index),
            0.92,
        );
    }

    for _ in events.heal.read() {
        play_sfx(&mut commands, CombatSfxClip::HealChime, 0.50);
    }

    for _ in events.heal_empty.read() {
        play_sfx(&mut commands, CombatSfxClip::HealEmpty, 0.60);
    }

    for ev in events.phase.read() {
        if ev.to_phase == 2 {
            play_sfx(&mut commands, CombatSfxClip::Phase2Roar, 0.82);
            play_sfx(&mut commands, CombatSfxClip::BossChargeScream, 0.88);
            vocal.next_allowed_time_s = now + 1.25;
        }
    }

    for _ in events.test_sound.read() {
        play_sfx(&mut commands, CombatSfxClip::HealChime, 0.72);
    }
}

/// Keeps the cutscene score synced with live [`AudioSettings`] (mute / master / SFX volume) and
/// despawns it the instant the cutscene stops (rematch reset or natural end).
fn sync_cutscene_music_system(
    mut commands: Commands,
    settings: Res<AudioSettings>,
    cutscene: Option<Res<BossCutsceneState>>,
    mut music_q: Query<(Entity, &CutsceneMusicPlayer, Option<&mut AudioSink>)>,
) {
    let active = cutscene.as_deref().map(|c| c.active);
    for (e, music, sink) in &mut music_q {
        if active == Some(false) {
            commands.entity(e).despawn();
            continue;
        }
        if let Some(mut sink) = sink {
            let want = settings.effective_sfx_volume(music.base_volume);
            if (sink.volume().to_linear() - want).abs() > 1e-4 {
                sink.set_volume(Volume::Linear(want));
            }
        }
    }
}

/// Generates deterministic uniform white noise in `[-1.0, 1.0]` using an LCG PRNG.
fn white_noise(seed: &mut u32) -> f32 {
    *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    ((*seed >> 9) as f32 / (1_u32 << 23) as f32) * 2.0 - 1.0
}

/// Asymmetric soft saturation that gives steel slashes and tearing impacts gritty bite.
fn asymmetric_grit(x: f32) -> f32 {
    if x >= 0.0 {
        (x * 1.18).tanh()
    } else {
        (x * 0.92).tanh()
    }
}

/// Synthesizes a realistic steel weapon air-cut whoosh using:
/// 1. Subtle leather/gauntlet grip-shift transient at release (`0..32ms`),
/// 2. Wide low-Q turbulent Doppler air-displacement rush with organic vortex flutter,
/// 3. Low-level velocity-coupled aerodynamic blade-edge shimmer (zero tonal synth whistle).
pub fn synth_swing_whoosh(
    duration_s: f32,
    start_hz: f32,
    end_hz: f32,
    gain: f32,
) -> ProceduralPcmSfx {
    let n = (duration_s * SAMPLE_RATE_HZ as f32) as usize;
    let mut out = Vec::with_capacity(n);
    let mut rng = 0x5A17_1234_u32;
    let mut svf_body = SvfFilter::new();
    let mut svf_vortex = SvfFilter::new();
    let mut svf_edge = SvfFilter::new();
    let mut svf_grip = SvfFilter::new();
    let mut svf_flutter = SvfFilter::new();
    let mut svf_tame = SvfFilter::new();

    // Scale acoustic character smoothly between crisp battleaxe (`start_hz > 1000`) and massive greatsword
    let weight_factor = ((1400.0 - start_hz).max(0.0) / 950.0).clamp(0.0, 1.0);

    for i in 0..n {
        let t = i as f32 / SAMPLE_RATE_HZ as f32;
        let frac = i as f32 / n.max(1) as f32;

        // Realistic accelerating swing velocity envelope peaking around 32% of the arc
        let vel_curve = if frac < 0.32 {
            let u = frac / 0.32;
            u * u * (3.0 - 2.0 * u)
        } else {
            let u = (frac - 0.32) / 0.68;
            (1.0 - u).powf(1.65)
        };
        let fade_tail = ((1.0 - frac) / 0.12).min(1.0);

        let n1 = white_noise(&mut rng);
        let n2 = white_noise(&mut rng);
        let n3 = white_noise(&mut rng);

        // Organic aerodynamic turbulence flutter (25..70 Hz low-passed noise envelope)
        let flutter_lfo =
            0.72 + 0.56 * svf_flutter.lowpass(n3, 38.0 + 26.0 * vel_curve, 0.75).abs();

        // Layer 1: Brief leather/gauntlet grip & steel-heft shift at onset (0..32ms)
        let grip_env = (t / 0.004).min(1.0) * (-t * 78.0).exp();
        let grip = svf_grip.bandpass(n2, 720.0 - 240.0 * weight_factor, 1.4) * grip_env * 0.42;

        // Layer 2: Wide-band Doppler air pressure displacement (low Q so it sounds like real air)
        let doppler_t = frac.powf(0.68);
        let body_hz = ((start_hz * 0.68) + (end_hz * 0.82 - start_hz * 0.68) * doppler_t)
            * (0.86 + 0.32 * vel_curve);
        let air_mass = svf_body.bandpass(n1, body_hz.clamp(85.0, 1_800.0), 0.92)
            * vel_curve
            * flutter_lfo
            * (1.35 + 0.30 * weight_factor);

        // Layer 3: Turbulent trailing vortex wake behind broad steel flat
        let vortex_hz = (body_hz * 2.15 + 260.0).clamp(320.0, 4_200.0);
        let vortex = svf_vortex.bandpass(n2, vortex_hz, 1.55)
            * (vel_curve * vel_curve)
            * (0.82 + 0.36 * flutter_lfo)
            * 0.82;

        // Layer 4: Subtle low-harshness aerodynamic edge cut (warm steel air slice, no shrill hiss)
        let edge_hz =
            (1_950.0 + 1_650.0 * vel_curve - 550.0 * weight_factor).clamp(1_150.0, 3_750.0);
        let edge_shimmer =
            svf_edge.bandpass(n1 * 0.6 + n3 * 0.4, edge_hz, 1.8) * vel_curve.powi(3) * 0.18;

        let raw_mix = (grip + air_mass + vortex + edge_shimmer) * fade_tail * gain;
        let sculpted = svf_tame.lowpass(raw_mix, 5_200.0, 0.72);
        out.push((sculpted * 0.96).tanh().clamp(-1.0, 1.0));
    }

    ProceduralPcmSfx {
        samples: out.into(),
        sample_rate: SAMPLE_RATE_HZ,
    }
}

/// Physical synthesis parameters for [`synth_dark_souls_slash_core`].
struct SlashImpactParams {
    duration_s: f32,
    /// Initial flesh-entry slicing sweep center (Hz, warm mid-band `1.5..2.3 kHz` — never shrill).
    slice_start_hz: f32,
    /// Trailing slash sweep floor (Hz, `280..480 Hz`).
    slice_end_hz: f32,
    /// Primary wet flesh-rend formant center (Hz, `420..680 Hz`).
    flesh_formant_lo_hz: f32,
    /// Secondary tissue/sinew tear formant center (Hz, `820..1250 Hz`).
    flesh_formant_hi_hz: f32,
    /// Brief initial body-impact membrane pitch start -> end (Hz).
    thump_start_hz: f32,
    thump_end_hz: f32,
    /// Weight multiplier for visceral low-end chest/flesh impact (`0.7..1.4`).
    low_weight: f32,
    /// Subtle crisp blade-entry edge bite (`0.0..0.45`, strictly short & non-screechy).
    edge_bite: f32,
    /// Smooth 24 dB/oct master lowpass ceiling (Hz, `2_800..3_800 Hz`) removing harsh fizz.
    post_cutoff_hz: f32,
    gain: f32,
    seed: u32,
}

/// Core Dark Souls realistic blade-slashing-through-flesh impact generator:
/// 1. Meaty, heavily damped flesh/chest impact thwack (`50..260 Hz`, `0..58ms`) with real physical mass,
/// 2. Iconic Dark Souls sweeping razor-slash through flesh & leather (`2.1 kHz -> 340 Hz`, `0..150ms`)
///    with fibrous grain modulation (no screechy metallic comb filters, no shrill >4 kHz hiss),
/// 3. Visceral wet flesh rend & tissue tear (`8..235ms`) with organic fluid-modulated dual formants,
/// 4. Subtle brief (`<16ms`) blade-edge entry cut + warm 24 dB/oct lowpass rolloff + short stone room reflection.
fn synth_dark_souls_slash_core(p: SlashImpactParams) -> ProceduralPcmSfx {
    let n = (p.duration_s * SAMPLE_RATE_HZ as f32) as usize;
    let mut out = vec![0.0_f32; n];
    let mut dry_buf = vec![0.0_f32; n];
    let mut rng = p.seed;

    // Pre-shape noise so raw excitation has natural organic tilt instead of harsh white hiss
    let mut svf_pink_a = SvfFilter::new();
    let mut svf_pink_b = SvfFilter::new();
    let mut svf_slap = SvfFilter::new();
    let mut svf_slice_a = SvfFilter::new();
    let mut svf_slice_b = SvfFilter::new();
    let mut svf_flesh_lo = SvfFilter::new();
    let mut svf_flesh_hi = SvfFilter::new();
    let mut svf_fluid_mod = SvfFilter::new();
    let mut svf_fiber_mod = SvfFilter::new();
    let mut svf_micro_tear = SvfFilter::new();
    let mut svf_edge_tick = SvfFilter::new();
    let mut svf_weight_lp = SvfFilter::new();
    let mut svf_post_lp1 = SvfFilter::new();
    let mut svf_post_lp2 = SvfFilter::new();
    let mut svf_room_lp = SvfFilter::new();

    let mut thump_phase = 0.0_f32;
    let room_tap_1 = (0.029 * SAMPLE_RATE_HZ as f32) as usize;
    let room_tap_2 = (0.064 * SAMPLE_RATE_HZ as f32) as usize;

    for i in 0..n {
        let t = i as f32 / SAMPLE_RATE_HZ as f32;
        let frac = i as f32 / n.max(1) as f32;

        let raw1 = white_noise(&mut rng);
        let raw2 = white_noise(&mut rng);
        let raw3 = white_noise(&mut rng);

        // Warm broadband organic excitation (rolls off harsh digital top-end before filtering)
        let warm1 = svf_pink_a.lowpass(raw1, 3_600.0, 0.70);
        let warm2 = svf_pink_b.lowpass(raw2, 3_100.0, 0.70);

        // Layer 1 (0..58ms): Heavy meaty flesh-impact thwack & body-mass thump (no hollow sine bonk)
        let thump_hz = p.thump_end_hz + (p.thump_start_hz - p.thump_end_hz) * (-t * 48.0).exp();
        thump_phase += TAU * thump_hz / SAMPLE_RATE_HZ as f32;
        let thump_env = (t / 0.0012).min(1.0) * (-t * 34.0).exp();
        let body_thump = (thump_phase.sin() * 0.52
            + svf_weight_lp.lowpass(raw3, 145.0, 0.85) * 1.95)
            * thump_env
            * p.low_weight;

        // Wet leather/flesh initial surface smack ("THWK", 160..460 Hz, 0..36ms)
        let slap_env = (t / 0.0006).min(1.0) * (-t * 46.0).exp();
        let slap_hz = (460.0 * (0.34 + 0.66 * (-t * 42.0).exp())).clamp(145.0, 520.0);
        let flesh_slap = svf_slap.bandpass(warm1, slap_hz, 1.15) * slap_env * 2.15 * p.low_weight;

        // Layer 2 (0..150ms): Iconic Dark Souls sweeping blade-through-flesh SLASH ("KSHHK!")
        let slash_attack = (t / 0.0018).min(1.0);
        let slash_env = slash_attack * (-t * 17.5).exp();
        // Fast fibrous tearing micro-modulation (50..90 Hz) gives tactile cutting rip instead of smooth hiss
        let fiber_grain = 0.68 + 0.62 * svf_fiber_mod.lowpass(raw3, 76.0, 0.80).abs() * 2.2;
        let sweep_u = (t / 0.14).min(1.0).powf(0.58);
        let slice_a_hz = (p.slice_start_hz + (p.slice_end_hz - p.slice_start_hz) * sweep_u)
            .clamp(240.0, 2_550.0);
        let slice_b_hz = (slice_a_hz * 0.56).clamp(180.0, 1_450.0);
        let slash_cut = (svf_slice_a.bandpass(warm1, slice_a_hz, 1.32) * 1.75
            + svf_slice_b.bandpass(warm2, slice_b_hz, 1.45) * 1.45)
            * slash_env
            * fiber_grain;

        // Layer 3 (6..235ms): Visceral wet flesh rend & sinew tear (organic fluid formants)
        let rend_t = (t - 0.006).max(0.0);
        let rend_gate = ((t - 0.004) / 0.011).clamp(0.0, 1.0);
        let rend_env = rend_gate * (-rend_t * 11.2).exp();
        let fluid_mod = svf_fluid_mod.lowpass(raw3, 29.0, 0.88);
        let lo_hz = (p.flesh_formant_lo_hz * (0.72 + 0.58 * fluid_mod.abs())
            + 180.0 * (-rend_t * 12.0).exp())
        .clamp(220.0, 1_100.0);
        let hi_hz =
            (p.flesh_formant_hi_hz * (0.78 + 0.44 * (0.5 + 0.5 * fluid_mod))).clamp(560.0, 1_950.0);
        let wet_body = svf_flesh_lo.bandpass(warm1 * 0.6 + warm2 * 0.4, lo_hz, 2.3) * 1.65;
        let sinew_rip = svf_flesh_hi.bandpass(warm2, hi_hz, 2.0) * 1.05;
        // Subtle organic tissue-separation micro-snaps (kept warm in 480..1250 Hz, zero crackly hiss)
        let tear_gate = if raw3.abs() > 0.85 { 1.0 } else { 0.0 };
        let micro_tear =
            svf_micro_tear.bandpass(warm1 * tear_gate, 540.0 + 580.0 * raw2.abs(), 3.2) * 1.35;
        let flesh_rend = (wet_body + sinew_rip + micro_tear) * rend_env * 0.92;

        // Layer 4 (0..16ms): Ultra-brief crisp blade-edge entry cut (no comb resonance, no shrill whine)
        let edge_env = (t / 0.0005).min(1.0) * (-t * 110.0).exp();
        let edge_hz = (2_650.0 - 1_150.0 * (t / 0.018).min(1.0)).clamp(1_350.0, 2_750.0);
        let blade_entry = svf_edge_tick.bandpass(warm2, edge_hz, 1.55) * edge_env * p.edge_bite;

        let dry = body_thump + flesh_slap + slash_cut + flesh_rend + blade_entry;
        dry_buf[i] = dry;

        // Subtle dark stone sanctuary early reflection for grounded physical space
        let refl_1 = if i >= room_tap_1 {
            dry_buf[i - room_tap_1] * 0.15
        } else {
            0.0
        };
        let refl_2 = if i >= room_tap_2 {
            dry_buf[i - room_tap_2] * 0.07
        } else {
            0.0
        };
        let room = svf_room_lp.lowpass(refl_1 + refl_2, 1_650.0, 0.72);

        let fade_out = ((1.0 - frac) / 0.12).min(1.0);
        let combined = (dry + room) * fade_out * p.gain;

        // Smooth 24 dB/oct warm rolloff eliminates any artificial high-frequency hiss/screech
        let lp1 = svf_post_lp1.lowpass(combined, p.post_cutoff_hz, 0.72);
        let lp2 = svf_post_lp2.lowpass(lp1, p.post_cutoff_hz * 1.08, 0.72);
        out[i] = asymmetric_grit(lp2 * 0.95).clamp(-1.0, 1.0);
    }

    ProceduralPcmSfx {
        samples: out.into(),
        sample_rate: SAMPLE_RATE_HZ,
    }
}

/// Generates a pitch/texture variant of the Dark Souls flesh-slashing hit so consecutive combo
/// strikes feel organic and visceral rather than repeating an identical sample.
fn synth_dark_souls_flesh_slash_variant(
    duration_s: f32,
    pitch_scale: f32,
    gain: f32,
    seed: u32,
) -> ProceduralPcmSfx {
    let s = pitch_scale.clamp(0.72, 1.25);
    synth_dark_souls_slash_core(SlashImpactParams {
        duration_s,
        slice_start_hz: (2_050.0 * s).clamp(1_400.0, 2_450.0),
        slice_end_hz: (370.0 * s).clamp(250.0, 490.0),
        flesh_formant_lo_hz: (520.0 * s).clamp(340.0, 680.0),
        flesh_formant_hi_hz: (1_040.0 * s).clamp(720.0, 1_320.0),
        thump_start_hz: (136.0 * s.sqrt()).clamp(98.0, 165.0),
        thump_end_hz: (48.0 * s.sqrt()).clamp(38.0, 62.0),
        low_weight: (1.05 / s.sqrt()).clamp(0.82, 1.32),
        edge_bite: 0.36,
        post_cutoff_hz: (3_350.0 * s.sqrt()).clamp(2_750.0, 3_750.0),
        gain,
        seed,
    })
}

/// Synthesizes a heavy Dark Souls slashing cleave impact (e.g. overhead slams and heavy hits):
/// deep meaty chest thump, thick visceral flesh-rending slash, and warm stone resonance.
pub fn synth_hit_impact(duration_s: f32, base_hz: f32, gain: f32) -> ProceduralPcmSfx {
    let scale = (base_hz / 155.0).clamp(0.65, 1.30);
    synth_dark_souls_slash_core(SlashImpactParams {
        duration_s,
        slice_start_hz: (1_780.0 * scale).clamp(1_250.0, 2_250.0),
        slice_end_hz: (310.0 * scale).clamp(220.0, 440.0),
        flesh_formant_lo_hz: (440.0 * scale).clamp(300.0, 620.0),
        flesh_formant_hi_hz: (920.0 * scale).clamp(640.0, 1_240.0),
        thump_start_hz: (122.0 * scale.sqrt()).clamp(88.0, 152.0),
        thump_end_hz: (42.0 * scale.sqrt()).clamp(34.0, 56.0),
        low_weight: (1.28 / scale.sqrt()).clamp(0.95, 1.50),
        edge_bite: 0.32,
        post_cutoff_hz: (3_050.0 * scale.sqrt()).clamp(2_550.0, 3_550.0),
        gain,
        seed: 0xDEAD_BEEF_u32,
    })
}

/// Synthesizes the Paladin player's bearded battleaxe slashing into flesh & mail:
/// crisp meaty cleave impact, gritty Dark Souls slicing cut, and warm low-mid weight (zero shrill hiss).
pub fn synth_axe_cleave_hit() -> ProceduralPcmSfx {
    synth_dark_souls_flesh_slash_variant(0.29, 1.0, 0.94, 0xA8E0_51A5_u32)
}

/// Synthesizes Vaelor's massive blackened greatsword slashing deeply through flesh:
/// sweeping heavy blade cut, visceral meaty rend, and deep physical body impact.
pub fn synth_greatsword_slash_hit() -> ProceduralPcmSfx {
    synth_dark_souls_flesh_slash_variant(0.35, 0.84, 0.96, 0xB055_51A5_u32)
}

/// Synthesizes a crisp metallic buckler/edge deflect flourish played when the player initiates Parry.
pub fn synth_parry_attempt() -> ProceduralPcmSfx {
    let duration_s = 0.24;
    let n = (duration_s * SAMPLE_RATE_HZ as f32) as usize;
    let mut out = Vec::with_capacity(n);
    let mut rng = 0x9182_7364_u32;
    let mut svf_swish = SvfFilter::new();
    let mut svf_edge = SvfFilter::new();
    let mut comb = MetallicComb::new(19);

    for i in 0..n {
        let t = i as f32 / SAMPLE_RATE_HZ as f32;
        let frac = i as f32 / n.max(1) as f32;
        let env = (t / 0.008).min(1.0) * (1.0 - frac).powf(1.35);

        let raw = white_noise(&mut rng);
        let swish_hz = 1150.0 + 2100.0 * frac.powf(0.65);
        let metallic_swish = svf_swish.bandpass(raw, swish_hz, 3.6) * 1.25;
        let edge_flick = svf_edge.bandpass(raw, 4200.0 - 1100.0 * frac, 4.5) * (-t * 22.0).exp();
        let iron_comb = comb.process(metallic_swish * 0.52 + edge_flick * 0.65, 0.54, 0.42);

        let sample = asymmetric_grit((metallic_swish * 0.55 + iron_comb) * env * 0.90);
        out.push(sample.clamp(-1.0, 1.0));
    }

    ProceduralPcmSfx {
        samples: out.into(),
        sample_rate: SAMPLE_RATE_HZ,
    }
}

/// Synthesizes a realistic steel-on-steel Parry deflect fused with an unmistakable
/// *Bloodborne*-style haunting resonant parry ping:
/// 1. Hardened steel-on-steel impact clash + blade-glancing scrape (`0.00..0.18s`),
/// 2. Crystal-clear singing-steel / pale-bell visceral-opening chime with subtle detuned beating
///    and dark cathedral echo reflections (`0.014..1.04s`) cutting cleanly through combat.
pub fn synth_parry_clang() -> ProceduralPcmSfx {
    let duration_s = 1.04;
    let n = (duration_s * SAMPLE_RATE_HZ as f32) as usize;
    let mut out = vec![0.0_f32; n];
    let mut rng = 0xCAFE_BABE_u32;
    let mut svf_clash = SvfFilter::new();
    let mut svf_scrape = SvfFilter::new();
    let mut svf_punch = SvfFilter::new();
    let mut comb_steel = MetallicComb::new(15);

    // Bloodborne-inspired crystalline visceral-opening chime partials:
    // haunting clear C6 singing-steel ping + detuned twin + fifth/octave/glassy shimmer + dark C5 body
    let ping_partials: [(f32, f32, f32); 7] = [
        (523.25, 3.0, 0.16),  // C5 solemn undertone
        (1046.50, 2.7, 0.36), // C6 unmistakable primary ping
        (1051.20, 2.9, 0.24), // +4.7 Hz beating twin for haunting resonance
        (1567.98, 3.5, 0.22), // G6 crystalline fifth
        (2093.00, 4.4, 0.19), // C7 high singing-steel sheen
        (3135.96, 6.2, 0.12), // G7 glassy edge brilliance
        (4186.01, 8.8, 0.07), // C8 air sparkle
    ];

    let mut chime_buf = vec![0.0_f32; n];
    let echo_delay_1 = (0.135 * SAMPLE_RATE_HZ as f32) as usize;
    let echo_delay_2 = (0.275 * SAMPLE_RATE_HZ as f32) as usize;

    for i in 0..n {
        let t = i as f32 / SAMPLE_RATE_HZ as f32;
        let frac = i as f32 / n.max(1) as f32;
        let attack = (t / 0.0005).min(1.0);

        let raw = white_noise(&mut rng);
        let raw_b = white_noise(&mut rng);

        // Layer 1 (0..180ms): Dry hardened-steel impact + sharp blade-glancing scrape
        let clash_env = attack * (-t * 74.0).exp();
        let clash = svf_clash.bandpass(raw, 3_650.0, 1.8) * clash_env * 2.15;
        let scrape_hz = (5_200.0 - 2_400.0 * (t / 0.18).min(1.0)).clamp(1_600.0, 5_400.0);
        let scrape_raw = svf_scrape.bandpass(raw, scrape_hz, 3.2) * (-t * 21.0).exp();
        let blade_scrape = comb_steel.process(scrape_raw, 0.56, 0.44) * 0.92;
        let low_shock = svf_punch.lowpass(raw_b, 98.0, 0.80) * (-t * 26.0).exp() * 1.95;

        // Layer 2 (14ms..1.04s): Crystal-clear Bloodborne-style resonant parry ping
        let ping_t = (t - 0.014).max(0.0);
        let ping_gate = ((t - 0.012) / 0.008).clamp(0.0, 1.0);
        let mut ping = 0.0_f32;
        if ping_gate > 0.0 {
            for &(freq, decay, amp) in &ping_partials {
                ping += (TAU * freq * ping_t).sin() * (-ping_t * decay).exp() * amp;
            }
            ping *= ping_gate;
        }
        chime_buf[i] = ping;

        // Subtle dark cathedral echo tail on the ping so it lingers hauntingly
        let echo_1 = if i >= echo_delay_1 {
            chime_buf[i - echo_delay_1] * 0.28
        } else {
            0.0
        };
        let echo_2 = if i >= echo_delay_2 {
            chime_buf[i - echo_delay_2] * 0.13
        } else {
            0.0
        };

        let fade_out = ((1.0 - frac) / 0.08).min(1.0);
        let dry_steel = (clash + blade_scrape + low_shock) * 0.68;
        let resonant_ping = (ping + echo_1 + echo_2) * 0.96;
        out[i] = ((dry_steel + resonant_ping) * fade_out * 0.92)
            .tanh()
            .clamp(-1.0, 1.0);
    }

    ProceduralPcmSfx {
        samples: out.into(),
        sample_rate: SAMPLE_RATE_HZ,
    }
}

/// Synthesizes an ominous greatsword iron-scrape / blade-heft audio cue for Vaelor's heavy wind-ups.
pub fn synth_boss_telegraph() -> ProceduralPcmSfx {
    let duration_s = 0.44;
    let n = (duration_s * SAMPLE_RATE_HZ as f32) as usize;
    let mut out = Vec::with_capacity(n);
    let mut rng = 0xB055_7E1E_u32;
    let mut svf_scrape = SvfFilter::new();
    let mut svf_air = SvfFilter::new();
    let mut comb = MetallicComb::new(31);

    for i in 0..n {
        let frac = i as f32 / n.max(1) as f32;
        let env = (frac * PI).sin().powf(0.8);
        let raw = white_noise(&mut rng);
        let raw_b = white_noise(&mut rng);

        // Rising dark-iron blade drag/scrape + ominous low wind swell (no clean sine drone)
        let scrape_hz = 520.0 + 1150.0 * frac.powf(0.85);
        let scrape = svf_scrape.bandpass(raw, scrape_hz, 4.6) * 0.95;
        let iron_rasp = comb.process(scrape, 0.58, 0.40) * 0.72;
        let air_swell = svf_air.lowpass(raw_b, 140.0 + 90.0 * frac, 0.9) * 1.15;

        let sample = asymmetric_grit((iron_rasp + air_swell) * env * 0.78);
        out.push(sample.clamp(-1.0, 1.0));
    }

    ProceduralPcmSfx {
        samples: out.into(),
        sample_rate: SAMPLE_RATE_HZ,
    }
}

/// Synthesizes an armored knight dodge roll: cloth/air rush layered with crisp mail-plate clinks
/// and soft stone-scuff landing (no low sine landing bonk).
pub fn synth_dodge_armor_roll() -> ProceduralPcmSfx {
    let duration_s = 0.40;
    let n = (duration_s * SAMPLE_RATE_HZ as f32) as usize;
    let mut out = Vec::with_capacity(n);
    let mut rng = 0xD0D6_E001_u32;
    let mut svf_cloth = SvfFilter::new();
    let mut svf_scuff = SvfFilter::new();

    for i in 0..n {
        let t = i as f32 / SAMPLE_RATE_HZ as f32;
        let frac = i as f32 / n.max(1) as f32;
        let raw = white_noise(&mut rng);
        let raw_b = white_noise(&mut rng);
        let cloth = svf_cloth.bandpass(raw, 540.0 - 210.0 * frac, 1.7) * (frac * PI).sin() * 0.85;

        let clink1 = if t >= 0.03 {
            let dt = t - 0.03;
            ((TAU * 1760.0 * dt).sin() * 0.12 + (TAU * 2680.0 * dt).sin() * 0.09)
                * (-dt * 42.0).exp()
        } else {
            0.0
        };
        let scuff_env = if t >= 0.21 {
            let dt = t - 0.21;
            (dt / 0.008).min(1.0) * (-dt * 26.0).exp()
        } else {
            0.0
        };
        let landing_scuff = svf_scuff.bandpass(raw_b, 380.0, 1.2) * scuff_env * 0.95;
        let clink2 = if t >= 0.22 {
            let dt = t - 0.22;
            ((TAU * 1540.0 * dt).sin() * 0.11 + (TAU * 2410.0 * dt).sin() * 0.08)
                * (-dt * 38.0).exp()
        } else {
            0.0
        };

        let sample = ((cloth + clink1 + clink2 + landing_scuff) * 0.68).tanh();
        out.push(sample.clamp(-1.0, 1.0));
    }

    ProceduralPcmSfx {
        samples: out.into(),
        sample_rate: SAMPLE_RATE_HZ,
    }
}

/// Synthesizes a dramatic Dark Souls 3 / Elden Ring chest-stab critical Riposte impact:
/// 1. Armor-piercing hardened-steel impale biting cleanly through dark iron plate (`0.00..0.14s`),
/// 2. Visceral wet slashing & crimson gush (`0.06..0.52s`, modulated resonant fluid/flesh rending
///    with organic bubble/tear micro-transients),
/// 3. Dramatic dark-fantasy cinematic sub-impact drop (`94 -> 35 Hz`) & solemn cathedral reverb tail
///    (`0.03..0.96s`) giving the critical execution unmistakable gravity.
pub fn synth_riposte_boom() -> ProceduralPcmSfx {
    let duration_s = 0.96;
    let n = (duration_s * SAMPLE_RATE_HZ as f32) as usize;
    let mut out = vec![0.0_f32; n];
    let mut rng = 0x7777_1337_u32;

    let mut svf_impale_hi = SvfFilter::new();
    let mut svf_impale_mid = SvfFilter::new();
    let mut svf_gush_lo = SvfFilter::new();
    let mut svf_gush_hi = SvfFilter::new();
    let mut svf_gush_mod = SvfFilter::new();
    let mut svf_bubble = SvfFilter::new();
    let mut svf_sub_body = SvfFilter::new();
    let mut comb_plate_a = MetallicComb::new(14);
    let mut comb_plate_b = MetallicComb::new(23);

    // Subtle cavernous cathedral delay buffer for the solemn dark-bell & sub tail
    let mut rev_buf = vec![0.0_f32; n];
    let rev_tap_1 = (0.095 * SAMPLE_RATE_HZ as f32) as usize;
    let rev_tap_2 = (0.195 * SAMPLE_RATE_HZ as f32) as usize;
    let mut sub_phase = 0.0_f32;

    for i in 0..n {
        let t = i as f32 / SAMPLE_RATE_HZ as f32;
        let frac = i as f32 / n.max(1) as f32;
        let n1 = white_noise(&mut rng);
        let n2 = white_noise(&mut rng);
        let n3 = white_noise(&mut rng);

        // Stage 1 (0..140ms): Crisp armor-piercing steel thrust biting through iron cuirass
        let impale_env = (t / 0.0005).min(1.0) * (-t * 28.0).exp();
        let hi_hz = (6_200.0 * (0.28 + 0.72 * (-t * 34.0).exp())).clamp(1_400.0, 6_400.0);
        let mid_hz = (3_200.0 * (0.30 + 0.70 * (-t * 24.0).exp())).clamp(800.0, 3_400.0);
        let steel_bite = svf_impale_hi.bandpass(n1, hi_hz, 2.0) * impale_env * 2.1
            + svf_impale_mid.bandpass(n2, mid_hz, 2.3) * (-t * 22.0).exp() * 1.45;
        let plate_shear = (comb_plate_a.process(steel_bite * 0.42, 0.56, 0.46)
            + comb_plate_b.process(steel_bite * 0.34, 0.48, 0.40))
            * (-t * 18.0).exp();

        // Stage 2 (60..520ms): Visceral wet slashing & crimson gush
        let gush_t = (t - 0.055).max(0.0);
        let gush_gate = ((t - 0.048) / 0.022).clamp(0.0, 1.0);
        let gush_env = gush_gate * (-gush_t * 6.8).exp();
        // Stochastic fluid modulation creates organic wet squelch & arterial spray surges
        let fluid_mod = svf_gush_mod.lowpass(n3, 28.0, 0.9);
        let gush_lo_hz =
            (440.0 + 520.0 * fluid_mod.abs() + 260.0 * (-gush_t * 8.0).exp()).clamp(240.0, 1_450.0);
        let gush_hi_hz = (1_450.0 + 1_350.0 * (0.5 + 0.5 * fluid_mod)).clamp(950.0, 3_200.0);
        let wet_tear = svf_gush_lo.bandpass(n1 * 0.6 + n2 * 0.4, gush_lo_hz, 2.9) * 1.45;
        let crimson_spray = svf_gush_hi.bandpass(n2, gush_hi_hz, 2.4) * 1.05;
        // Organic wet tear/bubble micro-transients
        let bubble_gate = if n3.abs() > 0.84 { 1.0 } else { 0.0 };
        let micro_wet = svf_bubble.bandpass(n1 * bubble_gate, 920.0 + 680.0 * n2.abs(), 4.2) * 1.65;
        let wet_gush = (wet_tear + crimson_spray + micro_wet) * gush_env * 0.95;

        // Stage 3 (30..960ms): Dramatic cinematic sub-impact drop + solemn cathedral bell tail
        let sub_t = (t - 0.025).max(0.0);
        let sub_gate = ((t - 0.020) / 0.014).clamp(0.0, 1.0);
        let sub_hz = 35.0 + 60.0 * (-sub_t * 8.2).exp();
        sub_phase += TAU * sub_hz / SAMPLE_RATE_HZ as f32;
        let sub_env = sub_gate * (-sub_t * 2.85).exp();
        let sub_drop = (sub_phase.sin() * 0.68 + (sub_phase * 0.5).sin() * 0.24) * sub_env;
        let low_weight =
            svf_sub_body.lowpass(n2, 115.0, 0.85) * sub_gate * (-sub_t * 11.0).exp() * 1.65;

        // Solemn muted dark-cathedral bell overtones (D3 / A3 / F3 dark minor solemnity)
        let bell_env = sub_gate * (-sub_t * 2.3).exp();
        let dark_bell = ((TAU * 146.83 * sub_t).sin() * 0.14
            + (TAU * 220.00 * sub_t).sin() * 0.10
            + (TAU * 261.63 * sub_t).sin() * 0.07)
            * bell_env;

        let cathedral_dry = sub_drop * 0.85 + dark_bell + wet_gush * 0.25;
        rev_buf[i] = cathedral_dry;
        let rev_1 = if i >= rev_tap_1 {
            rev_buf[i - rev_tap_1] * 0.30
        } else {
            0.0
        };
        let rev_2 = if i >= rev_tap_2 {
            rev_buf[i - rev_tap_2] * 0.16
        } else {
            0.0
        };

        let fade_out = ((1.0 - frac) / 0.10).min(1.0);
        let mix = (steel_bite * 0.58
            + plate_shear * 0.55
            + wet_gush
            + sub_drop * 0.92
            + low_weight * 0.72
            + dark_bell
            + rev_1
            + rev_2)
            * fade_out
            * 0.86;
        out[i] = asymmetric_grit(mix).clamp(-1.0, 1.0);
    }

    ProceduralPcmSfx {
        samples: out.into(),
        sample_rate: SAMPLE_RATE_HZ,
    }
}

/// Synthesizes the stage-3 Riposte violent weapon wrench-out & arterial splash onto flagstones:
/// metallic blade-drag withdrawal, sharp wet flesh-release tear, and heavy crimson splatter.
pub fn synth_riposte_pullout() -> ProceduralPcmSfx {
    let duration_s = 0.48;
    let n = (duration_s * SAMPLE_RATE_HZ as f32) as usize;
    let mut out = Vec::with_capacity(n);
    let mut rng = 0x7777_9011_u32;
    let mut svf_drag = SvfFilter::new();
    let mut svf_wet = SvfFilter::new();
    let mut svf_splash = SvfFilter::new();
    let mut svf_mod = SvfFilter::new();
    let mut svf_thud = SvfFilter::new();
    let mut comb = MetallicComb::new(19);

    for i in 0..n {
        let t = i as f32 / SAMPLE_RATE_HZ as f32;
        let frac = i as f32 / n.max(1) as f32;
        let n1 = white_noise(&mut rng);
        let n2 = white_noise(&mut rng);
        let n3 = white_noise(&mut rng);

        // Rising steel blade withdrawal scrape (0..110ms)
        let drag_env = (t / 0.005).min(1.0) * (-t * 21.0).exp();
        let drag_hz = 1_650.0 + 2_250.0 * (t / 0.11).min(1.0);
        let drag_raw = svf_drag.bandpass(n1, drag_hz, 2.8) * drag_env;
        let blade_slide = comb.process(drag_raw, 0.54, 0.45) * 1.15;

        // Visceral wrench-out wet tear & blood splash hitting stone (0.015..0.46s)
        let wet_t = (t - 0.015).max(0.0);
        let wet_gate = ((t - 0.010) / 0.016).clamp(0.0, 1.0);
        let wet_env = wet_gate * (-wet_t * 7.8).exp();
        let mod_val = svf_mod.lowpass(n3, 34.0, 0.85);
        let wet_hz = (580.0 + 780.0 * mod_val.abs()).clamp(320.0, 1_850.0);
        let wet_rip = svf_wet.bandpass(n1 * 0.55 + n2 * 0.45, wet_hz, 2.6) * wet_env * 1.55;

        let splash_hz = (1_950.0 + 1_450.0 * (0.5 + 0.5 * mod_val)).clamp(1_100.0, 3_900.0);
        let droplet = if n3.abs() > 0.78 { 1.45 } else { 0.65 };
        let splash = svf_splash.bandpass(n2, splash_hz, 2.1) * wet_env * droplet * 0.95;

        // Heavy low chest-release thud
        let thud_env = (t / 0.003).min(1.0) * (-t * 18.0).exp();
        let thud = svf_thud.lowpass(n2, 105.0, 0.82) * thud_env * 1.85;

        let fade_out = ((1.0 - frac) / 0.10).min(1.0);
        let mix = (blade_slide + wet_rip + splash + thud) * fade_out * 0.84;
        out.push(asymmetric_grit(mix).clamp(-1.0, 1.0));
    }

    ProceduralPcmSfx {
        samples: out.into(),
        sample_rate: SAMPLE_RATE_HZ,
    }
}

/// Synthesizes a subtle procedural uncork + warm Estus liquid sip cue played when drinking starts.
pub fn synth_heal_sip() -> ProceduralPcmSfx {
    let duration_s = 0.38;
    let n = (duration_s * SAMPLE_RATE_HZ as f32) as usize;
    let mut out = Vec::with_capacity(n);
    let mut rng = 0xE570_5101_u32;
    let mut svf_glass = SvfFilter::new();
    let mut svf_sip = SvfFilter::new();

    for i in 0..n {
        let t = i as f32 / SAMPLE_RATE_HZ as f32;
        let raw = white_noise(&mut rng);
        let raw_b = white_noise(&mut rng);

        // Quick soft uncork/glass lift at 0..90ms
        let pop_env = (t / 0.008).min(1.0) * (-t * 34.0).exp();
        let pop_hz = 620.0 + 980.0 * (-t * 40.0).exp();
        let uncork = (TAU * pop_hz * t).sin() * pop_env * 0.28
            + svf_glass.bandpass(raw, 2150.0, 4.0) * pop_env * 0.35;

        // Soft warm liquid swallow / Estus shimmer leading into the chime (0.09..0.36s)
        let sip_t = (t - 0.08).max(0.0);
        let sip_gate = ((t - 0.07) / 0.04).clamp(0.0, 1.0);
        let sip_env = sip_gate * (-sip_t * 9.5).exp();
        let sip_hz = 460.0 + 420.0 * (sip_t * 18.0).sin().abs();
        let liquid = svf_sip.bandpass(raw_b, sip_hz, 2.8) * sip_env * 0.72;
        let warm_glow = (TAU * 392.0 * t).sin() * sip_env * 0.14;

        let sample = ((uncork + liquid + warm_glow) * 0.85).tanh();
        out.push(sample.clamp(-1.0, 1.0));
    }

    ProceduralPcmSfx {
        samples: out.into(),
        sample_rate: SAMPLE_RATE_HZ,
    }
}

/// Synthesizes a brief hollow glass-and-iron dry clink played when pressing Heal at 0 charges.
pub fn synth_heal_empty_clink() -> ProceduralPcmSfx {
    let duration_s = 0.20;
    let n = (duration_s * SAMPLE_RATE_HZ as f32) as usize;
    let mut out = Vec::with_capacity(n);
    let mut rng = 0xE570_0000_u32;
    let mut svf = SvfFilter::new();

    for i in 0..n {
        let t = i as f32 / SAMPLE_RATE_HZ as f32;
        let env = (t / 0.002).min(1.0) * (-t * 24.0).exp();
        let raw = white_noise(&mut rng);
        let tap = svf.bandpass(raw, 2800.0, 3.2) * (-t * 48.0).exp() * 0.65;
        let hollow_a = (TAU * 1120.0 * t).sin() * 0.28;
        let hollow_b = (TAU * 1685.0 * t).sin() * 0.20;
        let dry_rattle = if t >= 0.065 {
            let dt = t - 0.065;
            (TAU * 980.0 * dt).sin() * (-dt * 36.0).exp() * 0.18
        } else {
            0.0
        };
        let sample = ((tap + (hollow_a + hollow_b) * env + dry_rattle) * 0.82).tanh();
        out.push(sample.clamp(-1.0, 1.0));
    }

    ProceduralPcmSfx {
        samples: out.into(),
        sample_rate: SAMPLE_RATE_HZ,
    }
}

/// Synthesizes a reverent procedural cathedral choral & sanctuary bell fallback clip played
/// whenever any spoken `assets/audio/voice/prayer_*.wav` asset is absent (`AGENTS.md` §1.3).
pub fn synth_prayer_choral_fallback(variant: usize) -> ProceduralPcmSfx {
    let duration_s = 1.15;
    let n = (duration_s * SAMPLE_RATE_HZ as f32) as usize;
    let mut out = Vec::with_capacity(n);
    let roots_hz = [220.0_f32, 246.94, 261.63, 293.66, 220.0, 261.63];
    let root = roots_hz[variant % roots_hz.len()];
    let fifth = root * 1.498_3;
    let octave = root * 2.0;
    let bell_hi = root * 3.0;
    let mut svf_pad = SvfFilter::new();

    for i in 0..n {
        let t = i as f32 / SAMPLE_RATE_HZ as f32;
        let frac = i as f32 / n.max(1) as f32;
        // Soft choral swell + warm sanctuary bell overtone
        let pad_env = (t / 0.14).min(1.0) * (1.0 - frac).powf(1.35);
        let bell_env = (t / 0.012).min(1.0) * (-t * 4.2).exp();
        let vibrato = 1.0 + 0.004 * (TAU * 4.8 * t).sin();

        let voice_raw = (TAU * root * vibrato * t).sin() * 0.42
            + (TAU * fifth * t).sin() * 0.30
            + (TAU * octave * t).sin() * 0.18
            + (TAU * root * 1.259_9 * t).sin() * 0.14;
        let choral = svf_pad.lowpass(voice_raw, 920.0 + 380.0 * (frac * PI).sin(), 1.2) * pad_env;
        let bell = ((TAU * octave * t).sin() * 0.34 + (TAU * bell_hi * t).sin() * 0.16) * bell_env;

        out.push(((choral + bell) * 0.72).clamp(-1.0, 1.0));
    }

    ProceduralPcmSfx {
        samples: out.into(),
        sample_rate: SAMPLE_RATE_HZ,
    }
}

/// Synthesizes a reverent cathedral sanctuary blessing chime played at `flask_trigger_s` when
/// the Paladin's prayer restores vitality.
pub fn synth_heal_chime() -> ProceduralPcmSfx {
    let duration_s = 0.72;
    let n = (duration_s * SAMPLE_RATE_HZ as f32) as usize;
    let mut out = Vec::with_capacity(n);

    for i in 0..n {
        let t = i as f32 / SAMPLE_RATE_HZ as f32;
        let bell_env = (t / 0.018).min(1.0) * (-t * 4.1).exp();
        let shimmer_env = (t / 0.08).min(1.0) * (-t * 3.0).exp();
        // Warm D-major / sanctuary fifth bell voicing (D5, A5, D6 + gentle F#5 warmth)
        let d5 = (TAU * 587.33 * t).sin() * 0.34;
        let f5 = (TAU * 739.99 * t).sin() * 0.22;
        let a5 = (TAU * 880.00 * t).sin() * 0.24;
        let d6 = (TAU * 1174.66 * t).sin() * 0.14;
        let sample = (d5 + a5) * bell_env + (f5 + d6) * shimmer_env * 0.65;
        out.push((sample * 0.68).clamp(-1.0, 1.0));
    }

    ProceduralPcmSfx {
        samples: out.into(),
        sample_rate: SAMPLE_RATE_HZ,
    }
}

/// Synthesizes Vaelor's Phase 2 ember roar & blade ignition rumble.
pub fn synth_phase2_roar() -> ProceduralPcmSfx {
    let duration_s = 1.10;
    let n = (duration_s * SAMPLE_RATE_HZ as f32) as usize;
    let mut out = Vec::with_capacity(n);
    let mut rng = 0xFA02_9911_u32;
    let mut svf_flame = SvfFilter::new();
    let mut svf_sub = SvfFilter::new();

    for i in 0..n {
        let t = i as f32 / SAMPLE_RATE_HZ as f32;
        let frac = t / duration_s;
        let env = (frac * PI).sin().powf(0.8);
        let raw = white_noise(&mut rng);
        let raw_b = white_noise(&mut rng);
        let sub_roar = svf_sub.lowpass(raw, 110.0 + 50.0 * (t * 5.0).sin(), 1.1) * 1.65;
        let flame_rush = svf_flame.bandpass(raw_b, 480.0 + 720.0 * frac, 1.5) * 0.85;
        out.push(asymmetric_grit((sub_roar + flame_rush) * env * 0.85).clamp(-1.0, 1.0));
    }

    ProceduralPcmSfx {
        samples: out.into(),
        sample_rate: SAMPLE_RATE_HZ,
    }
}

/// Synthesizes a sharp, high-velocity piercing thrust whoosh for `LungingThrust` and `FeintBackhopThrust`.
pub fn synth_boss_thrust_whoosh() -> ProceduralPcmSfx {
    let duration_s = 0.34;
    let n = (duration_s * SAMPLE_RATE_HZ as f32) as usize;
    let mut out = Vec::with_capacity(n);
    let mut rng = 0x7410_5701_u32;
    let mut svf_pierce = SvfFilter::new();
    let mut svf_edge = SvfFilter::new();
    let mut svf_sub = SvfFilter::new();
    let mut comb = MetallicComb::new(21);

    for i in 0..n {
        let t = i as f32 / SAMPLE_RATE_HZ as f32;
        let frac = i as f32 / n.max(1) as f32;
        let env = (t / 0.016).min(1.0) * (1.0 - frac).powf(1.85);

        let n1 = white_noise(&mut rng);
        let n2 = white_noise(&mut rng);

        let pierce_hz = (2_450.0 - 1_650.0 * frac.powf(0.62)).clamp(520.0, 2_800.0);
        let air_lance = svf_pierce.bandpass(n1, pierce_hz, 2.2) * 1.45;
        let edge_cut = svf_edge.bandpass(n2, 4_600.0 - 2_200.0 * frac, 2.8) * (-t * 14.0).exp();
        let steel_zip = comb.process(edge_cut * 0.45, 0.46, 0.50);
        let thrust_body = svf_sub.lowpass(n2, 220.0, 0.85) * 1.15;

        let mix = (air_lance + steel_zip + thrust_body) * env * 0.84;
        out.push(asymmetric_grit(mix).clamp(-1.0, 1.0));
    }

    ProceduralPcmSfx {
        samples: out.into(),
        sample_rate: SAMPLE_RATE_HZ,
    }
}

/// Synthesizes a heavy blunt iron-pommel bash & armored shoulder-drive rush for `PommelBash`.
pub fn synth_boss_pommel_bash() -> ProceduralPcmSfx {
    let duration_s = 0.28;
    let n = (duration_s * SAMPLE_RATE_HZ as f32) as usize;
    let mut out = Vec::with_capacity(n);
    let mut rng = 0x90AA_BA54_u32;
    let mut svf_heft = SvfFilter::new();
    let mut svf_iron = SvfFilter::new();
    let mut svf_low = SvfFilter::new();

    for i in 0..n {
        let t = i as f32 / SAMPLE_RATE_HZ as f32;
        let frac = i as f32 / n.max(1) as f32;
        let env = (t / 0.008).min(1.0) * (-t * 11.5).exp();

        let n1 = white_noise(&mut rng);
        let n2 = white_noise(&mut rng);

        let plate_snap =
            svf_iron.bandpass(n1, 1_450.0 - 650.0 * frac, 2.4) * (-t * 28.0).exp() * 1.3;
        let blunt_rush = svf_heft.bandpass(n1 * 0.6 + n2 * 0.4, 380.0 - 170.0 * frac, 1.1) * 1.5;
        let heavy_thump = svf_low.lowpass(n2, 130.0, 0.9) * 2.1;

        let mix = (plate_snap + blunt_rush + heavy_thump) * env * 0.88;
        out.push(asymmetric_grit(mix).clamp(-1.0, 1.0));
    }

    ProceduralPcmSfx {
        samples: out.into(),
        sample_rate: SAMPLE_RATE_HZ,
    }
}

/// Synthesizes a roaring vertical greatsword overhead rush for `OverheadSlam`, `ExecutionerUppercut`, and `AshJumpSlam`.
pub fn synth_boss_overhead_whoosh() -> ProceduralPcmSfx {
    let duration_s = 0.56;
    let n = (duration_s * SAMPLE_RATE_HZ as f32) as usize;
    let mut out = Vec::with_capacity(n);
    let mut rng = 0x0FE4_51A4_u32;
    let mut svf_roar = SvfFilter::new();
    let mut svf_vortex = SvfFilter::new();
    let mut svf_sub = SvfFilter::new();

    for i in 0..n {
        let frac = i as f32 / n.max(1) as f32;
        let vel = if frac < 0.36 {
            let u = frac / 0.36;
            u * u
        } else {
            (1.0 - (frac - 0.36) / 0.64).powf(1.55)
        };
        let fade = ((1.0 - frac) / 0.12).min(1.0);

        let n1 = white_noise(&mut rng);
        let n2 = white_noise(&mut rng);

        let body_hz = (520.0 - 380.0 * frac.powf(0.75)).clamp(95.0, 620.0);
        let roar = svf_roar.bandpass(n1, body_hz, 0.88) * vel * 1.95;
        let wake = svf_vortex.bandpass(n2, body_hz * 2.6 + 220.0, 1.65) * vel * vel * 1.15;
        let sub_air = svf_sub.lowpass(n1 * 0.5 + n2 * 0.5, 115.0, 0.80) * vel * 1.85;

        let mix = (roar + wake + sub_air) * fade * 0.86;
        out.push(asymmetric_grit(mix).clamp(-1.0, 1.0));
    }

    ProceduralPcmSfx {
        samples: out.into(),
        sample_rate: SAMPLE_RATE_HZ,
    }
}

/// Synthesizes a whistling spinning cyclone greatsword cleave for `BackstepSweep`, `WhirlwindTempest`, and `EarthshakerSweep`.
pub fn synth_boss_spin_whoosh() -> ProceduralPcmSfx {
    let duration_s = 0.62;
    let n = (duration_s * SAMPLE_RATE_HZ as f32) as usize;
    let mut out = Vec::with_capacity(n);
    let mut rng = 0x5912_C1C0_u32;
    let mut svf_spin = SvfFilter::new();
    let mut svf_whistle = SvfFilter::new();
    let mut svf_low = SvfFilter::new();

    for i in 0..n {
        let t = i as f32 / SAMPLE_RATE_HZ as f32;
        let frac = i as f32 / n.max(1) as f32;
        let env = (frac * PI).sin().powf(0.65);
        // Dual rotational Doppler pulses across the 360°/720° sweep
        let pulse = 0.58 + 0.42 * (TAU * 3.4 * t).sin().abs();

        let n1 = white_noise(&mut rng);
        let n2 = white_noise(&mut rng);

        let spin_hz = 460.0 + 480.0 * pulse - 180.0 * frac;
        let air = svf_spin.bandpass(n1, spin_hz, 1.25) * pulse * 1.55;
        let whistle = svf_whistle.bandpass(n2, 1_450.0 + 950.0 * pulse, 3.2) * pulse * 0.72;
        let bass_sweep = svf_low.lowpass(n1, 165.0, 0.82) * 1.45;

        let mix = (air + whistle + bass_sweep) * env * 0.84;
        out.push(asymmetric_grit(mix).clamp(-1.0, 1.0));
    }

    ProceduralPcmSfx {
        samples: out.into(),
        sample_rate: SAMPLE_RATE_HZ,
    }
}

/// Synthesizes the unmistakable sword-ignition flare & rising roaring fire-whoosh played right
/// before Vaelor's unblockable flame-charged special attacks strike.
pub fn synth_flame_charge_ignite() -> ProceduralPcmSfx {
    let duration_s = 0.58;
    let n = (duration_s * SAMPLE_RATE_HZ as f32) as usize;
    let mut out = Vec::with_capacity(n);
    let mut rng = 0xF1A3_1617_u32;
    let mut svf_spark = SvfFilter::new();
    let mut svf_flame = SvfFilter::new();
    let mut svf_hiss = SvfFilter::new();
    let mut svf_sub = SvfFilter::new();
    let mut svf_crackle = SvfFilter::new();
    let mut comb_steel = MetallicComb::new(16);

    for i in 0..n {
        let t = i as f32 / SAMPLE_RATE_HZ as f32;
        let frac = i as f32 / n.max(1) as f32;
        let n1 = white_noise(&mut rng);
        let n2 = white_noise(&mut rng);
        let n3 = white_noise(&mut rng);

        // Layer 1 (0..75ms): Sharp incandescent flint-and-steel ignition flash crack
        let spark_env = (t / 0.002).min(1.0) * (-t * 26.0).exp();
        let spark_raw =
            svf_spark.bandpass(n1, 3_600.0 + 2_200.0 * (-t * 24.0).exp(), 2.2) * spark_env * 1.85;
        let steel_flare = comb_steel.process(spark_raw * 0.48, 0.56, 0.42);

        // Layer 2 (10..560ms): Explosive rising fire bloom & turbulent flame-blade roar
        let flame_env = (t / 0.032).min(1.0) * (1.0 - frac).powf(0.85);
        let flame_hz = 280.0 + 1_250.0 * frac.powf(0.75);
        let flame_rush =
            svf_flame.bandpass(n1 * 0.55 + n2 * 0.45, flame_hz, 1.15) * flame_env * 1.75;
        let hot_hiss = svf_hiss.highpass(n2, 2_800.0, 0.85) * flame_env * 0.65;
        let fire_bloom = svf_sub.lowpass(n3, 145.0 + 70.0 * (1.0 - frac), 0.9) * flame_env * 2.05;

        // Layer 3: Organic fire crackle pops along the burning greatsword fuller
        let pop = if n3.abs() > 0.88 { n3 * 2.2 } else { 0.0 };
        let crackle =
            svf_crackle.bandpass(pop, 2_100.0 + 1_600.0 * n1.abs(), 3.0) * flame_env * 0.72;

        let fade = ((1.0 - frac) / 0.12).min(1.0);
        let mix = (spark_raw * 0.55 + steel_flare + flame_rush + hot_hiss + fire_bloom + crackle)
            * fade
            * 0.88;
        out.push(asymmetric_grit(mix).clamp(-1.0, 1.0));
    }

    ProceduralPcmSfx {
        samples: out.into(),
        sample_rate: SAMPLE_RATE_HZ,
    }
}

/// Synthesizes a blazing fire-wreathed greatsword cleave release for `CinderChargeSlash` and `InfernoExecutionSlam`.
pub fn synth_boss_flame_slash() -> ProceduralPcmSfx {
    let duration_s = 0.54;
    let n = (duration_s * SAMPLE_RATE_HZ as f32) as usize;
    let mut out = Vec::with_capacity(n);
    let mut rng = 0xF1A3_51A5_u32;
    let mut svf_air = SvfFilter::new();
    let mut svf_fire = SvfFilter::new();
    let mut svf_sub = SvfFilter::new();
    let mut svf_pop = SvfFilter::new();

    for i in 0..n {
        let frac = i as f32 / n.max(1) as f32;
        let vel = if frac < 0.28 {
            let u = frac / 0.28;
            u * u * (3.0 - 2.0 * u)
        } else {
            (1.0 - (frac - 0.28) / 0.72).powf(1.45)
        };
        let fade = ((1.0 - frac) / 0.10).min(1.0);

        let n1 = white_noise(&mut rng);
        let n2 = white_noise(&mut rng);
        let n3 = white_noise(&mut rng);

        let air_hz = (640.0 - 460.0 * frac.powf(0.70)).clamp(110.0, 720.0);
        let steel_wave = svf_air.bandpass(n1, air_hz, 0.92) * vel * 1.75;
        let fire_wave = svf_fire.bandpass(n2, 1_350.0 - 780.0 * frac, 1.25) * vel * 1.45;
        let sub_roar = svf_sub.lowpass(n1 * 0.5 + n3 * 0.5, 130.0, 0.85) * vel * 2.05;
        let ember_pop =
            svf_pop.bandpass(if n3.abs() > 0.87 { n3 * 1.8 } else { 0.0 }, 2_900.0, 2.8)
                * vel
                * 0.65;

        let mix = (steel_wave + fire_wave + sub_roar + ember_pop) * fade * 0.88;
        out.push(asymmetric_grit(mix).clamp(-1.0, 1.0));
    }

    ProceduralPcmSfx {
        samples: out.into(),
        sample_rate: SAMPLE_RATE_HZ,
    }
}

/// Synthesis parameters for realistic procedural male armored warrior vocalizations
/// (Rosenberg-style glottal excitation + false-fold subharmonic rasp + dynamic 4-formant tract +
/// greathelm/cathedral stone acoustic reflections).
struct WarriorVocalParams {
    duration_s: f32,
    /// Pitch contour `[start, peak, end]` in Hz (deep male warrior baritone-bass register).
    f0_hz: [f32; 3],
    /// Time fraction `[0..1]` where vocal strain pitch peaks.
    peak_frac: f32,
    /// Dynamic formant center frequencies `[start, peak, end]` in Hz.
    f1_hz: [f32; 3],
    f2_hz: [f32; 3],
    f3_hz: [f32; 3],
    /// False vocal-fold period-doubling grit intensity `[0.0..1.0]`.
    subharmonic_grit: f32,
    /// Pitch jitter amount `[0.0..0.10]` for organic screaming strain.
    jitter: f32,
    /// Breathy aspiration / throat friction noise mix.
    aspiration: f32,
    /// Guttural rolled-R / uvular snarl modulation frequency (0.0 = none) and end fraction.
    trill_hz: f32,
    trill_end_frac: f32,
    /// Explosive onset consonant/exhale burst duration in seconds.
    onset_burst_s: f32,
    /// Overall gain multiplier.
    gain: f32,
    seed: u32,
}

/// Evaluates a 3-point piecewise smooth contour `[a, b, c]` with midpoint at `peak_frac`.
#[inline]
fn contour3(pts: [f32; 3], frac: f32, peak_frac: f32) -> f32 {
    let pf = peak_frac.clamp(0.08, 0.92);
    if frac < pf {
        let u = (frac / pf).clamp(0.0, 1.0);
        let s = u * u * (3.0 - 2.0 * u);
        pts[0] + (pts[1] - pts[0]) * s
    } else {
        let u = ((frac - pf) / (1.0 - pf)).clamp(0.0, 1.0);
        let s = u * u * (3.0 - 2.0 * u);
        pts[1] + (pts[2] - pts[1]) * s
    }
}

/// Generates a realistic armored male warrior grunt, war-scream, berserk roar, or pain groan
/// using Rosenberg-style glottal pulse differentiation, ventricular false-fold subharmonic grit,
/// turbulent breath aspiration, 4 parallel dynamic vocal-tract formants, and subtle greathelm +
/// stone-cathedral reflections (100% procedural, finite, bounded in `[-1.0, 1.0]`).
fn synth_warrior_vocal_core(p: WarriorVocalParams) -> ProceduralPcmSfx {
    let n = (p.duration_s * SAMPLE_RATE_HZ as f32) as usize;
    let mut out = vec![0.0_f32; n];
    let mut dry_buf = vec![0.0_f32; n];
    let mut rng = p.seed;

    let mut svf_jitter = SvfFilter::new();
    let mut svf_shimmer = SvfFilter::new();
    let mut svf_breath = SvfFilter::new();
    let mut svf_onset = SvfFilter::new();
    let mut svf_f1 = SvfFilter::new();
    let mut svf_f2 = SvfFilter::new();
    let mut svf_f3 = SvfFilter::new();
    let mut svf_f4 = SvfFilter::new();
    let mut svf_chest = SvfFilter::new();
    let mut svf_helm_a = SvfFilter::new();
    let mut svf_helm_b = SvfFilter::new();
    let mut svf_rev_lp = SvfFilter::new();
    let mut svf_post = SvfFilter::new();

    let mut glottal_phase = 0.0_f32;
    let mut sub_phase = 0.0_f32;
    let mut prev_glottal = 0.0_f32;

    let tap_1 = (0.058 * SAMPLE_RATE_HZ as f32) as usize;
    let tap_2 = (0.128 * SAMPLE_RATE_HZ as f32) as usize;

    for i in 0..n {
        let t = i as f32 / SAMPLE_RATE_HZ as f32;
        let frac = i as f32 / n.max(1) as f32;

        let n1 = white_noise(&mut rng);
        let n2 = white_noise(&mut rng);
        let n3 = white_noise(&mut rng);

        // Organic human vocal-fold pitch jitter & amplitude shimmer
        let jitter_mod = svf_jitter.lowpass(n1, 34.0, 0.75) * p.jitter;
        let shimmer_mod = 1.0 + svf_shimmer.lowpass(n2, 42.0, 0.75) * 0.16;

        let f0 = (contour3(p.f0_hz, frac, p.peak_frac) * (1.0 + jitter_mod)).clamp(58.0, 320.0);
        let dp = f0 / SAMPLE_RATE_HZ as f32;
        glottal_phase = (glottal_phase + dp) % 1.0;
        sub_phase = (sub_phase + dp * 0.5) % 1.0;

        // Rosenberg-style asymmetric glottal pulse (smooth rise -> sharp closing snap -> closed phase)
        let open_q = 0.44;
        let close_q = 0.62;
        let glottal_flow = if glottal_phase < open_q {
            let u = glottal_phase / open_q;
            0.5 * (1.0 - (PI * u).cos())
        } else if glottal_phase < close_q {
            let u = (glottal_phase - open_q) / (close_q - open_q);
            (0.5 * PI * u).cos()
        } else {
            0.0
        };
        // Vocal-tract excitation is primarily the glottal derivative (sharp impulse at closure)
        let glottal_deriv = (glottal_flow - prev_glottal) * 9.5;
        prev_glottal = glottal_flow;

        // Ventricular (false vocal fold) period-doubling & subharmonic tearing rasp
        let sub_wave = (TAU * sub_phase).sin();
        let false_fold_mod = 1.0 - p.subharmonic_grit * (0.42 + 0.42 * sub_wave);
        let sub_rasp = (glottal_deriv * false_fold_mod
            + sub_wave * glottal_flow * p.subharmonic_grit * 0.75)
            * shimmer_mod;
        // Nonlinear throat-wall saturation adds dense screaming upper harmonics
        let voiced = asymmetric_grit(sub_rasp * (1.15 + 1.35 * p.subharmonic_grit));

        // Optional guttural uvular/rolled-R snarl modulation during early vocal attack
        let trill_mod = if p.trill_hz > 0.0 && frac < p.trill_end_frac {
            let fade = 1.0 - (frac / p.trill_end_frac.max(0.01));
            1.0 - 0.52 * fade * (0.5 + 0.5 * (TAU * p.trill_hz * t).sin())
        } else {
            1.0
        };

        // Glottal-modulated breathy aspiration & explosive onset throat friction ("H-" / "G-" / "R-")
        let breath_raw = svf_breath.bandpass(n3, 1_950.0 + 650.0 * frac, 1.05);
        let aspiration = breath_raw * (0.35 + 0.65 * glottal_flow) * p.aspiration;
        let onset_env = if p.onset_burst_s > 0.0 {
            (t / 0.006).min(1.0) * (-t / p.onset_burst_s.max(0.01)).exp()
        } else {
            0.0
        };
        let onset_burst = svf_onset.bandpass(n1 * 0.5 + n3 * 0.5, 1_150.0, 1.3) * onset_env * 1.15;

        // Global breath & exertion envelope
        let attack_env = (t / 0.024).min(1.0);
        let release_env = if frac > p.peak_frac {
            let u = ((frac - p.peak_frac) / (1.0 - p.peak_frac).max(0.05)).clamp(0.0, 1.0);
            (1.0 - u).powf(1.25)
        } else {
            0.68 + 0.32 * (frac / p.peak_frac.max(0.05)).min(1.0)
        };
        let env = attack_env * release_env * ((1.0 - frac) / 0.08).min(1.0);

        let excitation = (voiced * trill_mod + aspiration + onset_burst) * env;

        // Parallel dynamic vocal-tract formant resonators (F1..F4) + deep chest resonance
        let f1 = contour3(p.f1_hz, frac, p.peak_frac);
        let f2 = contour3(p.f2_hz, frac, p.peak_frac);
        let f3 = contour3(p.f3_hz, frac, p.peak_frac);
        let form1 = svf_f1.bandpass(excitation, f1, 4.6) * 1.65;
        let form2 = svf_f2.bandpass(excitation, f2, 6.2) * 1.25;
        let form3 = svf_f3.bandpass(excitation, f3, 7.5) * 0.72;
        let form4 = svf_f4.bandpass(excitation, 3_350.0, 8.0) * 0.34;
        let chest = svf_chest.lowpass(excitation, 210.0, 0.85) * 0.88;

        let vocal_dry = form1 + form2 + form3 + form4 + chest;

        // Subtle enclosed iron greathelm chamber resonance
        let helm_box = (svf_helm_a.bandpass(vocal_dry, 880.0, 3.8) * 0.55
            + svf_helm_b.bandpass(vocal_dry, 1_860.0, 4.4) * 0.45)
            * 0.18;

        let voice_with_helm = vocal_dry + helm_box;
        dry_buf[i] = voice_with_helm;

        // Subtle stone cathedral sanctuary reflections
        let r1 = if i >= tap_1 {
            dry_buf[i - tap_1] * 0.24
        } else {
            0.0
        };
        let r2 = if i >= tap_2 {
            dry_buf[i - tap_2] * 0.12
        } else {
            0.0
        };
        let stone_rev = svf_rev_lp.lowpass(r1 + r2, 2_400.0, 0.75);

        let sculpted = svf_post.lowpass((voice_with_helm + stone_rev) * p.gain, 6_800.0, 0.72);
        out[i] = asymmetric_grit(sculpted * 0.92).clamp(-1.0, 1.0);
    }

    ProceduralPcmSfx {
        samples: out.into(),
        sample_rate: SAMPLE_RATE_HZ,
    }
}

/// Synthesizes Vaelor's sharp guttural effort grunt A (`"HRRGH!"`) for fast/medium melee swings.
pub fn synth_boss_grunt_a() -> ProceduralPcmSfx {
    synth_warrior_vocal_core(WarriorVocalParams {
        duration_s: 0.34,
        f0_hz: [108.0, 134.0, 92.0],
        peak_frac: 0.28,
        f1_hz: [520.0, 560.0, 410.0],
        f2_hz: [1_180.0, 1_120.0, 900.0],
        f3_hz: [2_420.0, 2_480.0, 2_280.0],
        subharmonic_grit: 0.58,
        jitter: 0.045,
        aspiration: 0.42,
        trill_hz: 28.0,
        trill_end_frac: 0.35,
        onset_burst_s: 0.042,
        gain: 0.92,
        seed: 0xB055_6A01_u32,
    })
}

/// Synthesizes Vaelor's percussive chest effort grunt B (`"HAAH!"`) cycled for combo variety.
pub fn synth_boss_grunt_b() -> ProceduralPcmSfx {
    synth_warrior_vocal_core(WarriorVocalParams {
        duration_s: 0.30,
        f0_hz: [122.0, 152.0, 102.0],
        peak_frac: 0.24,
        f1_hz: [660.0, 710.0, 480.0],
        f2_hz: [1_280.0, 1_320.0, 1_020.0],
        f3_hz: [2_540.0, 2_600.0, 2_380.0],
        subharmonic_grit: 0.48,
        jitter: 0.040,
        aspiration: 0.50,
        trill_hz: 0.0,
        trill_end_frac: 0.0,
        onset_burst_s: 0.050,
        gain: 0.90,
        seed: 0xB055_6A02_u32,
    })
}

/// Synthesizes Vaelor's ferocious straining battle scream A (`"RRAAAAH!"`) for heavy strikes & finishers.
pub fn synth_boss_scream_a() -> ProceduralPcmSfx {
    synth_warrior_vocal_core(WarriorVocalParams {
        duration_s: 0.76,
        f0_hz: [132.0, 194.0, 142.0],
        peak_frac: 0.34,
        f1_hz: [600.0, 790.0, 620.0],
        f2_hz: [1_140.0, 1_340.0, 1_080.0],
        f3_hz: [2_520.0, 2_760.0, 2_480.0],
        subharmonic_grit: 0.74,
        jitter: 0.062,
        aspiration: 0.56,
        trill_hz: 26.0,
        trill_end_frac: 0.22,
        onset_burst_s: 0.065,
        gain: 0.96,
        seed: 0xB055_5C01_u32,
    })
}

/// Synthesizes Vaelor's deeper tearing war-scream B (`"GRRAAAH!"`) cycled across heavy attacks.
pub fn synth_boss_scream_b() -> ProceduralPcmSfx {
    synth_warrior_vocal_core(WarriorVocalParams {
        duration_s: 0.82,
        f0_hz: [114.0, 176.0, 118.0],
        peak_frac: 0.38,
        f1_hz: [540.0, 740.0, 510.0],
        f2_hz: [1_020.0, 1_240.0, 960.0],
        f3_hz: [2_380.0, 2_620.0, 2_320.0],
        subharmonic_grit: 0.82,
        jitter: 0.068,
        aspiration: 0.52,
        trill_hz: 24.0,
        trill_end_frac: 0.28,
        onset_burst_s: 0.072,
        gain: 0.96,
        seed: 0xB055_5C02_u32,
    })
}

/// Synthesizes Vaelor's rising guttural snarl erupting into a violent berserk roar timed with
/// unblockable flame-charged special attacks, `AshJumpSlam`, and Phase 2 awakening.
pub fn synth_boss_charge_scream() -> ProceduralPcmSfx {
    synth_warrior_vocal_core(WarriorVocalParams {
        duration_s: 1.14,
        f0_hz: [96.0, 206.0, 138.0],
        peak_frac: 0.48,
        f1_hz: [460.0, 810.0, 610.0],
        f2_hz: [960.0, 1_320.0, 1_040.0],
        f3_hz: [2_320.0, 2_780.0, 2_440.0],
        subharmonic_grit: 0.88,
        jitter: 0.075,
        aspiration: 0.62,
        trill_hz: 25.0,
        trill_end_frac: 0.42,
        onset_burst_s: 0.085,
        gain: 0.98,
        seed: 0xB055_C4A6_u32,
    })
}

/// Synthesizes Vaelor's raw, strained armored pain gasp/groan (`"UUURGH!"`) when poise-broken,
/// parried, or chest-impaled by a Riposte.
pub fn synth_boss_pain_grunt() -> ProceduralPcmSfx {
    synth_warrior_vocal_core(WarriorVocalParams {
        duration_s: 0.66,
        f0_hz: [144.0, 118.0, 82.0],
        peak_frac: 0.22,
        f1_hz: [480.0, 420.0, 330.0],
        f2_hz: [1_040.0, 940.0, 760.0],
        f3_hz: [2_360.0, 2_240.0, 2_120.0],
        subharmonic_grit: 0.68,
        jitter: 0.055,
        aspiration: 0.68,
        trill_hz: 21.0,
        trill_end_frac: 0.30,
        onset_burst_s: 0.060,
        gain: 0.94,
        seed: 0xB055_9A12_u32,
    })
}

/// Synthesizes violent leather-strap snapping, iron-plate tearing, and heavy clattering iron
/// bouncing on sanctuary flagstones for Beat 2 of Vaelor's Phase 3 armor rip.
pub fn synth_armor_rip_clatter() -> ProceduralPcmSfx {
    let duration_s = 0.72;
    let n = (duration_s * SAMPLE_RATE_HZ as f32) as usize;
    let mut out = Vec::with_capacity(n);
    let mut rng = 0xA830_2199_u32;
    let mut svf_snap = SvfFilter::new();
    let mut svf_scrape = SvfFilter::new();
    let mut svf_clatter = SvfFilter::new();
    let mut svf_thud = SvfFilter::new();
    let mut comb_a = MetallicComb::new(17);
    let mut comb_b = MetallicComb::new(29);

    let bounces: [(f32, f32, f32); 3] = [
        (0.24, 1.0, 1_950.0),
        (0.42, 0.62, 2_280.0),
        (0.56, 0.34, 2_520.0),
    ];

    for i in 0..n {
        let t = i as f32 / SAMPLE_RATE_HZ as f32;
        let frac = i as f32 / n.max(1) as f32;
        let n1 = white_noise(&mut rng);
        let n2 = white_noise(&mut rng);

        // Stage 1 (0..180ms): Leather strap snap & iron buckle wrenching loose
        let snap_env = (t / 0.003).min(1.0) * (-t * 28.0).exp();
        let strap_snap =
            svf_snap.bandpass(n1, 1_450.0 + 1_200.0 * (-t * 24.0).exp(), 1.8) * snap_env * 1.9;
        let wrench =
            svf_scrape.bandpass(n2, 2_400.0 - 950.0 * (t / 0.22).min(1.0), 2.6) * (-t * 14.0).exp();
        let iron_tear = (comb_a.process(wrench * 0.65, 0.56, 0.44)
            + comb_b.process(wrench * 0.45, 0.50, 0.40))
            * 1.1;

        // Stage 2 (0.24..0.70s): Heavy iron plate bouncing & clattering across cobblestones
        let mut clatter = 0.0_f32;
        for &(bt, amp, hz) in &bounces {
            if t >= bt {
                let dt = t - bt;
                let b_env = (dt / 0.002).min(1.0) * (-dt * 26.0).exp() * amp;
                let ring =
                    ((TAU * hz * dt).sin() * 0.22 + (TAU * hz * 1.43 * dt).sin() * 0.16) * b_env;
                let impact = svf_clatter.bandpass(n1, hz, 2.2) * b_env * 1.45;
                let stone_thud = svf_thud.lowpass(n2, 160.0, 0.85) * b_env * 1.35;
                clatter += ring + impact + stone_thud;
            }
        }

        let fade = ((1.0 - frac) / 0.08).min(1.0);
        let mix = (strap_snap + iron_tear + clatter) * fade * 0.88;
        out.push(asymmetric_grit(mix).clamp(-1.0, 1.0));
    }

    ProceduralPcmSfx {
        samples: out.into(),
        sample_rate: SAMPLE_RATE_HZ,
    }
}

/// Synthesizes a cataclysmic earth-shattering stone fracture & volcanic magma eruption boom
/// for Phase 3 signature slams (`CataclysmicFlameFissure`, `TectonicInfernoSlam`, `VolcanicUproot`).
pub fn synth_earth_shatter_boom() -> ProceduralPcmSfx {
    let duration_s = 1.05;
    let n = (duration_s * SAMPLE_RATE_HZ as f32) as usize;
    let mut out = Vec::with_capacity(n);
    let mut rng = 0xEA27_54A7_u32;
    let mut svf_crack = SvfFilter::new();
    let mut svf_rubble = SvfFilter::new();
    let mut svf_magma = SvfFilter::new();
    let mut svf_sub = SvfFilter::new();
    let mut sub_phase = 0.0_f32;

    for i in 0..n {
        let t = i as f32 / SAMPLE_RATE_HZ as f32;
        let frac = i as f32 / n.max(1) as f32;
        let n1 = white_noise(&mut rng);
        let n2 = white_noise(&mut rng);
        let n3 = white_noise(&mut rng);

        // Tectonic sub-bass shock drop (88 -> 28 Hz)
        let sub_hz = 28.0 + 60.0 * (-t * 6.5).exp();
        sub_phase += TAU * sub_hz / SAMPLE_RATE_HZ as f32;
        let sub_env = (t / 0.008).min(1.0) * (-t * 2.8).exp();
        let sub_boom = (sub_phase.sin() * 0.72 + svf_sub.lowpass(n1, 105.0, 0.85) * 1.45) * sub_env;

        // Sharp basalt stone-splitting fracture crackle (0..220ms)
        let crack_env = (t / 0.001).min(1.0) * (-t * 16.0).exp();
        let crack = svf_crack.bandpass(n2, 2_200.0 - 1_400.0 * frac, 1.6) * crack_env * 2.05;

        // Crumbling stone slabs & erupting fire/magma roar (0.04..1.00s)
        let rub_gate = ((t - 0.025) / 0.025).clamp(0.0, 1.0);
        let rub_env = rub_gate * (1.0 - frac).powf(1.25);
        let grit_pop = if n3.abs() > 0.82 { n3 * 2.1 } else { n3 * 0.45 };
        let rubble = svf_rubble.bandpass(grit_pop, 620.0 - 320.0 * frac, 1.4) * rub_env * 1.45;
        let magma_roar = svf_magma.bandpass(n1 * 0.5 + n2 * 0.5, 420.0 + 480.0 * (1.0 - frac), 1.1)
            * rub_env
            * 1.35;

        let fade = ((1.0 - frac) / 0.10).min(1.0);
        let mix = (sub_boom + crack + rubble + magma_roar) * fade * 0.86;
        out.push(asymmetric_grit(mix).clamp(-1.0, 1.0));
    }

    ProceduralPcmSfx {
        samples: out.into(),
        sample_rate: SAMPLE_RATE_HZ,
    }
}
