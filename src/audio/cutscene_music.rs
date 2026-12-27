//! Procedural dark cathedral-horror score + stone/ignition SFX for Vaelor's Phase 3 cutscene.
//!
//! Everything is synthesized with zero extra dependencies (`AGENTS.md` §1.3); an optional
//! `assets/audio/music/phase3_cutscene.wav` overrides the built-in score when present.

use std::f32::consts::TAU;

use super::{
    MetallicComb, ProceduralPcmSfx, SAMPLE_RATE_HZ, SvfFilter, asymmetric_grit, white_noise,
};
use crate::combat::state::{
    PHASE3_CUTSCENE_ASCENSION_S, PHASE3_CUTSCENE_CAMERA_RETURN_S, PHASE3_CUTSCENE_DURATION_S,
    PHASE3_CUTSCENE_RIP_LEFT_S, PHASE3_CUTSCENE_SWORD_PLANT_S, PHASE3_CUTSCENE_SWORD_PULL_S,
    PHASE3_SWORD_EXTRACT_S, PHASE3_SWORD_PLANT_IMPACT_S,
};

/// Smoothstep helper.
fn sstep(x: f32) -> f32 {
    let u = x.clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

/// Linear ramp `0 -> 1` between `a` and `b`.
fn ramp(t: f32, a: f32, b: f32) -> f32 {
    ((t - a) / (b - a).max(1e-4)).clamp(0.0, 1.0)
}

/// Additive pipe-organ voice: `partials` are `(harmonic, gain)` pairs.
fn organ(phase: f32, partials: &[(f32, f32)]) -> f32 {
    partials.iter().map(|&(h, g)| (phase * h).sin() * g).sum()
}

/// Band-limited-ish saw built from `n` harmonics (bowed strings / brass).
fn saw(phase: f32, n: u32) -> f32 {
    (1..=n)
        .map(|k| (phase * k as f32).sin() / k as f32)
        .sum::<f32>()
        * 0.64
}

/// Simple Schroeder-style comb reverb (cathedral tail).
struct CathedralReverb {
    combs: Vec<MetallicComb>,
}

impl CathedralReverb {
    fn new() -> Self {
        Self {
            combs: [1687_usize, 1931, 2203, 2477, 2851, 3163]
                .iter()
                .map(|&d| MetallicComb::new(d * 2))
                .collect(),
        }
    }

    fn process(&mut self, x: f32) -> f32 {
        let n = self.combs.len() as f32;
        self.combs
            .iter_mut()
            .map(|c| c.process(x, 0.80, 0.35))
            .sum::<f32>()
            / n
    }
}

/// Formant "choir" voice: sawtooth source through two bandpass formants.
struct ChoirVoice {
    f1: SvfFilter,
    f2: SvfFilter,
    phase: f32,
}

impl ChoirVoice {
    fn new() -> Self {
        Self {
            f1: SvfFilter::new(),
            f2: SvfFilter::new(),
            phase: 0.0,
        }
    }

    /// Steps the voice at `hz` with vowel formants `(f1, f2)` and returns one sample.
    fn step(&mut self, hz: f32, vowel: (f32, f32)) -> f32 {
        self.phase += TAU * hz / SAMPLE_RATE_HZ as f32;
        if self.phase > TAU {
            self.phase -= TAU;
        }
        let src = saw(self.phase, 10) + (self.phase * 0.5).sin() * 0.2;
        self.f1.bandpass(src, vowel.0, 5.0) * 1.6 + self.f2.bandpass(src, vowel.1, 6.0) * 1.1
    }
}

/// Synthesizes the ~18.2 s dark orchestral / gothic score for Vaelor's Phase 3 cutscene.
///
/// Section map (scaled when `duration_s` differs from the nominal cutscene length):
/// dread drone + tolling bells, sword-plant braaam + timpani, escalating liturgical choir with
/// accelerating war drums, pipe-organ / low-brass tritone climax, then a reverberant decay.
pub fn synth_phase3_cutscene_music(duration_s: f32) -> ProceduralPcmSfx {
    let duration_s = duration_s.max(1.0);
    let sr = SAMPLE_RATE_HZ as f32;
    let n = (duration_s * sr) as usize;
    let scale = PHASE3_CUTSCENE_DURATION_S / duration_s;
    let mut dry = Vec::with_capacity(n);

    let mut rng = 0xD3AD_C0DE_u32;
    // Voice state
    let (mut ped_d, mut ped_eb, mut ped_ab) = (0.0_f32, 0.0_f32, 0.0_f32);
    let (mut bass_a, mut bass_b) = (0.0_f32, 0.0_f32);
    let mut bass_lp = SvfFilter::new();
    let (mut brass_a, mut brass_b, mut brass_c) = (0.0_f32, 0.0_f32, 0.0_f32);
    let mut brass_lp = SvfFilter::new();
    let mut choir = [ChoirVoice::new(), ChoirVoice::new(), ChoirVoice::new()];
    let mut howl = [ChoirVoice::new(), ChoirVoice::new()];
    let mut organ_ph = [0.0_f32; 5];
    let mut str_a = 0.0_f32;
    let mut str_b = 0.0_f32;
    let mut str_hp = SvfFilter::new();
    let mut drum_lp = SvfFilter::new();
    let mut boom_lp = SvfFilter::new();
    let mut boom_phase = 0.0_f32;
    let mut roll_lp = SvfFilter::new();

    // Bell tolls (time, base_hz, gain)
    let bells: [(f32, f32, f32); 6] = [
        (0.45, 155.6, 0.9),
        (2.60, 155.6, 0.8),
        (4.70, 116.5, 0.9),
        (PHASE3_CUTSCENE_RIP_LEFT_S, 155.6, 0.55),
        (PHASE3_SWORD_EXTRACT_S + 0.1, 116.5, 0.9),
        (PHASE3_CUTSCENE_CAMERA_RETURN_S + 0.05, 77.8, 1.0),
    ];
    let bell_ratios: [(f32, f32); 6] = [
        (1.0, 1.0),
        (2.0, 0.6),
        (2.41, 0.5),
        (3.0, 0.38),
        (4.07, 0.25),
        (5.43, 0.16),
    ];

    // Accelerating war-drum pulse times for the "Escalating Terror" section.
    let mut drum_times: Vec<f32> = Vec::new();
    {
        let mut tt = PHASE3_CUTSCENE_RIP_LEFT_S + 0.2;
        while tt < PHASE3_CUTSCENE_ASCENSION_S {
            drum_times.push(tt);
            let k = ramp(tt, PHASE3_CUTSCENE_RIP_LEFT_S, PHASE3_CUTSCENE_ASCENSION_S);
            tt += 0.72 - 0.50 * k;
        }
    }
    // Climax thunder hits.
    let thunder: [(f32, f32); 4] = [
        (PHASE3_CUTSCENE_ASCENSION_S + 0.05, 0.85),
        (PHASE3_CUTSCENE_SWORD_PULL_S + 0.05, 0.6),
        (PHASE3_SWORD_EXTRACT_S, 1.0),
        (PHASE3_SWORD_EXTRACT_S + 0.55, 0.55),
    ];

    for i in 0..n {
        let t = i as f32 / sr;
        let ts = t * scale; // time in nominal cutscene seconds
        let nz = white_noise(&mut rng);

        // ── Global section envelopes ────────────────────────────────────────────
        let in_dread = ts < PHASE3_CUTSCENE_SWORD_PLANT_S;
        let intro = ramp(ts, 0.0, 1.6);
        let climax = sstep(ramp(
            ts,
            PHASE3_CUTSCENE_ASCENSION_S - 0.3,
            PHASE3_CUTSCENE_ASCENSION_S + 0.5,
        ));
        let tail = ramp(
            ts,
            PHASE3_CUTSCENE_CAMERA_RETURN_S,
            PHASE3_CUTSCENE_DURATION_S,
        );
        let terror = sstep(ramp(
            ts,
            PHASE3_CUTSCENE_RIP_LEFT_S - 0.2,
            PHASE3_CUTSCENE_ASCENSION_S,
        ));
        let body = 1.0 - tail * 0.92;

        // ── Pipe-organ pedal drone: D1 + minor second (Eb) + tritone (Ab) ───────────
        ped_d += TAU * 36.71 / sr;
        ped_eb += TAU * 38.89 / sr;
        ped_ab += TAU * 51.91 / sr;
        let eb_gain = sstep(ramp(ts, 1.2, 3.0)) * if in_dread { 0.7 } else { 0.55 };
        let ab_gain = sstep(ramp(ts, 3.2, 4.8)) * 0.55;
        let pedal_part: &[(f32, f32)] = &[(1.0, 1.0), (2.0, 0.55), (3.0, 0.30), (4.0, 0.18)];
        let pedal = (organ(ped_d, pedal_part)
            + organ(ped_eb, pedal_part) * eb_gain
            + organ(ped_ab, pedal_part) * ab_gain)
            * 0.085
            * intro
            * (0.9 + 0.1 * (ts * 0.35).sin());

        // ── Gritty bowed contrabass / cello tremolo (D2, with Eb2 clash) ────────────
        bass_a += TAU * 73.42 / sr;
        bass_b += TAU * 77.78 / sr;
        let trem = 0.55 + 0.45 * (ts * TAU * (7.0 + 3.0 * terror)).sin().abs();
        let bass_gate = sstep(ramp(ts, 0.8, 2.4)) * (1.0 - sstep(ramp(ts, 5.2, 5.5)) * 0.6);
        let bass_raw = saw(bass_a, 14) + saw(bass_b, 14) * 0.55 + nz * 0.04;
        let bass = bass_lp.lowpass(bass_raw, 700.0 + 900.0 * terror + 600.0 * climax, 0.9)
            * trem
            * bass_gate
            * (0.045 + 0.04 * terror)
            * body;

        // ── Bell tolls ───────────────────────────────────────────────────────────
        let mut bell = 0.0_f32;
        for &(bt, hz, g) in &bells {
            let bt_s = bt / scale;
            if t >= bt_s && t < bt_s + 6.0 {
                let dt = t - bt_s;
                for (k, &(ratio, pg)) in bell_ratios.iter().enumerate() {
                    let decay = 1.1 + 2.4 / (1.0 + k as f32 * 0.9);
                    bell += (TAU * hz * ratio * dt).sin() * pg * (-dt / decay).exp();
                }
                bell *= g * (dt / 0.004).min(1.0) * 0.03;
            }
        }

        // ── SwordPlant: dark low-brass braaam swell + sub timpani on impact ─────────
        let mut plant = 0.0_f32;
        if (PHASE3_CUTSCENE_SWORD_PLANT_S - 0.3..PHASE3_CUTSCENE_RIP_LEFT_S + 1.5).contains(&ts) {
            brass_a += TAU * 73.42 / sr;
            brass_b += TAU * 73.42 * 1.0059 / sr;
            brass_c += TAU * 103.83 / sr; // Ab2 tritone
            let swell = sstep(ramp(
                ts,
                PHASE3_CUTSCENE_SWORD_PLANT_S - 0.2,
                PHASE3_SWORD_PLANT_IMPACT_S,
            ));
            let since = (ts - PHASE3_SWORD_PLANT_IMPACT_S).max(0.0);
            let hit = if ts >= PHASE3_SWORD_PLANT_IMPACT_S {
                (-since * 1.5).exp()
            } else {
                0.0
            };
            let env = (swell * 0.55 + hit * 0.9)
                * (1.0
                    - ramp(
                        ts,
                        PHASE3_CUTSCENE_RIP_LEFT_S,
                        PHASE3_CUTSCENE_RIP_LEFT_S + 1.5,
                    ));
            let cutoff = 180.0 + 1500.0 * swell + 900.0 * hit;
            let raw = saw(brass_a, 18) + saw(brass_b, 18) * 0.8 + saw(brass_c, 14) * 0.6;
            plant += asymmetric_grit(brass_lp.lowpass(raw, cutoff, 1.2) * 1.8) * env * 0.11;
            if ts >= PHASE3_SWORD_PLANT_IMPACT_S - 0.01 {
                // Taiko / sub-bass timpani hit synced to the blade striking stone.
                let hz = 34.0 + 62.0 * (-since * 9.0).exp();
                boom_phase += TAU * hz / sr;
                let tenv = (since / 0.004).min(1.0) * (-since * 2.6).exp();
                plant += (boom_phase.sin() * 0.55
                    + boom_lp.lowpass(nz, 160.0, 0.9) * 0.9 * (-since * 7.0).exp())
                    * tenv
                    * 0.65;
            }
        }

        // ── Escalating terror: choir swells, war drums, screeching strings ──────────
        let mut terror_mix = 0.0_f32;
        if (PHASE3_CUTSCENE_RIP_LEFT_S - 0.3..PHASE3_CUTSCENE_SWORD_PULL_S + 0.3).contains(&ts) {
            // Phrygian-dominant liturgical steps climbing with each ripped piece of armor.
            let (r0, r1, r2) = if ts < 8.8 {
                (146.83, 155.56, 233.08) // D3, Eb3, Bb3
            } else if ts < 10.2 {
                (155.56, 185.0, 261.63) // Eb3, F#3, C4
            } else if ts < 12.0 {
                (185.0, 196.0, 277.18) // F#3, G3, Db4 (tritone leap)
            } else {
                (146.83, 207.65, 293.66) // D3, Ab3 tritone, D4
            };
            let vib = 1.0 + 0.007 * (ts * TAU * 5.4).sin();
            let vowel_u = 0.5 + 0.5 * (ts * 0.9).sin();
            let vowel = (
                420.0 + 280.0 * vowel_u + 120.0 * terror,
                800.0 + 380.0 * vowel_u,
            );
            let c_env = sstep(ramp(ts, PHASE3_CUTSCENE_RIP_LEFT_S - 0.2, 9.6))
                * (1.0
                    - sstep(ramp(
                        ts,
                        PHASE3_CUTSCENE_SWORD_PULL_S,
                        PHASE3_CUTSCENE_SWORD_PULL_S + 0.3,
                    )));
            let ch = choir[0].step(r0 * vib, vowel)
                + choir[1].step(r1 * vib * 1.003, vowel)
                + choir[2].step(r2 * vib, (vowel.0 * 1.2, vowel.1 * 1.1));
            terror_mix += ch * c_env * (0.020 + 0.040 * terror + 0.030 * climax);

            // Screeching high-tension string dissonance (tritone + minor second clash).
            str_a += TAU * (1480.0 + 780.0 * terror) * (1.0 + 0.012 * (ts * 6.1).sin()) / sr;
            str_b += TAU
                * (1480.0 + 780.0 * terror)
                * std::f32::consts::SQRT_2
                * (1.0 + 0.010 * (ts * 5.3).sin())
                / sr;
            let screech =
                str_hp.highpass(saw(str_a, 6) + saw(str_b, 6) * 0.8 + nz * 0.15, 900.0, 0.8);
            terror_mix += screech * terror * c_env * 0.020;
        }
        // Accelerating war drums
        for &dt0 in drum_times.iter().rev().take(40) {
            let d = ts - dt0;
            if (0.0..0.35).contains(&d) {
                let k = ramp(dt0, PHASE3_CUTSCENE_RIP_LEFT_S, PHASE3_CUTSCENE_ASCENSION_S);
                let hz = 52.0 + 38.0 * (-d * 18.0).exp();
                let env = (d / 0.002).min(1.0) * (-d * 11.0).exp();
                terror_mix += ((TAU * hz * d).sin() * 0.7 + drum_lp.lowpass(nz, 380.0, 0.9) * 0.6)
                    * env
                    * (0.22 + 0.22 * k);
                break;
            }
        }

        // ── Evil climax: full organ + distorted tritone brass + demonic howl ────────
        let mut climax_mix = 0.0_f32;
        if (PHASE3_CUTSCENE_ASCENSION_S - 0.3..PHASE3_CUTSCENE_DURATION_S + 0.01).contains(&ts) {
            // Chord progression of tritone power chords: D/Ab -> Eb/A -> D/Ab (peak at extraction)
            let chord: [f32; 5] = if ts < PHASE3_CUTSCENE_SWORD_PULL_S {
                [73.42, 103.83, 146.83, 220.0, 293.66]
            } else if ts < PHASE3_SWORD_EXTRACT_S {
                [77.78, 110.0, 155.56, 233.08, 311.13]
            } else {
                [73.42, 103.83, 146.83, 207.65, 293.66]
            };
            for (k, hz) in chord.iter().enumerate() {
                organ_ph[k] += TAU * hz / sr;
            }
            let org_part: &[(f32, f32)] = &[
                (1.0, 1.0),
                (2.0, 0.8),
                (3.0, 0.6),
                (4.0, 0.5),
                (6.0, 0.3),
                (8.0, 0.2),
            ];
            let org: f32 = organ_ph
                .iter()
                .enumerate()
                .map(|(k, p)| organ(*p, org_part) * (1.0 - k as f32 * 0.12))
                .sum();
            let org_env = climax
                * (1.0 - tail * 0.35)
                * (1.0 + 0.35 * ramp(ts, PHASE3_CUTSCENE_SWORD_PULL_S, PHASE3_SWORD_EXTRACT_S));
            climax_mix += org * 0.020 * org_env * (1.0 - tail).max(0.15);

            // Distorted low-brass tritone power chord
            let drive = 2.4 + 2.0 * ramp(ts, PHASE3_CUTSCENE_SWORD_PULL_S, PHASE3_SWORD_EXTRACT_S);
            let brass =
                (saw(organ_ph[0], 16) + saw(organ_ph[1], 16) * 0.9 + saw(organ_ph[2], 12) * 0.6)
                    * drive;
            climax_mix += asymmetric_grit(brass_lp.lowpass(brass, 1400.0, 1.0))
                * 0.085
                * climax
                * (1.0 - tail).max(0.0);

            // Howling demonic choir swells (rising glissando, wide vibrato)
            let rise = 1.0 + 0.5 * ramp(ts, PHASE3_CUTSCENE_ASCENSION_S, PHASE3_SWORD_EXTRACT_S);
            let vib = 1.0 + 0.02 * (ts * TAU * 6.3).sin();
            let vowel = (520.0 + 300.0 * (ts * 1.7).sin().abs(), 950.0);
            let how = howl[0].step(293.66 * rise * vib, vowel)
                + howl[1].step(311.13 * rise * vib * 1.5, vowel);
            let how_env = climax
                * (1.0 - tail)
                * (0.6 + 0.4 * ramp(ts, PHASE3_CUTSCENE_SWORD_PULL_S, PHASE3_SWORD_EXTRACT_S));
            climax_mix += how * 0.030 * how_env;

            // Thunderous percussion slams, peaking at the sword extraction
            for &(tt, g) in &thunder {
                let d = ts - tt;
                if (0.0..1.8).contains(&d) {
                    let hz = 30.0 + 50.0 * (-d * 8.0).exp();
                    let env = (d / 0.003).min(1.0) * (-d * 2.4).exp();
                    climax_mix += ((TAU * hz * d).sin() * 0.7
                        + roll_lp.lowpass(nz, 260.0, 0.9) * 1.1 * (-d * 5.0).exp())
                        * env
                        * g
                        * 0.55;
                }
            }
            // Rolling timpani under the climax
            let roll_phase = (ts * 4.0).fract();
            if (PHASE3_CUTSCENE_ASCENSION_S..PHASE3_CUTSCENE_CAMERA_RETURN_S).contains(&ts) {
                climax_mix += (TAU * 48.0 * ts).sin() * (-roll_phase * 6.0).exp() * 0.10 * climax;
            }
        }

        let mix = pedal + bass + bell + plant + terror_mix + climax_mix;
        dry.push(mix);
    }

    // Cathedral reverb (wet tail) + final soft saturation, fades and peak normalization.
    let mut rev = CathedralReverb::new();
    let mut out: Vec<f32> = Vec::with_capacity(n);
    for (i, &d) in dry.iter().enumerate() {
        let t = i as f32 / sr;
        let wet = rev.process(d);
        let fade_in = (t / 0.25).min(1.0);
        let fade_out = ((duration_s - t) / 1.1).clamp(0.0, 1.0);
        let fade_out = fade_out * fade_out * (3.0 - 2.0 * fade_out);
        let m = (d * 0.8 + wet * 0.55) * fade_in * fade_out;
        out.push((m * 1.1).tanh());
    }
    let peak = out.iter().fold(0.0_f32, |a, &b| a.max(b.abs())).max(1e-4);
    let norm = 0.78 / peak;
    for s in &mut out {
        *s = (*s * norm).clamp(-0.98, 0.98);
    }

    ProceduralPcmSfx {
        samples: out.into(),
        sample_rate: SAMPLE_RATE_HZ,
    }
}

/// Heavy steel-into-granite plant: metallic clang + granite fracture crunch + sub thump.
pub fn synth_sword_plant_stone() -> ProceduralPcmSfx {
    let duration_s = 1.9_f32;
    let sr = SAMPLE_RATE_HZ as f32;
    let n = (duration_s * sr) as usize;
    let mut out = Vec::with_capacity(n);
    let mut rng = 0x57A9_E0F1_u32;
    let mut crack = SvfFilter::new();
    let mut grind = SvfFilter::new();
    let mut sub = SvfFilter::new();
    let mut sub_phase = 0.0_f32;
    let partials = [
        (410.0_f32, 1.0_f32, 4.5_f32),
        (1130.0, 0.7, 6.0),
        (1870.0, 0.5, 8.0),
        (2910.0, 0.35, 11.0),
    ];
    let mut comb = MetallicComb::new(61);

    for i in 0..n {
        let t = i as f32 / sr;
        let frac = i as f32 / n as f32;
        let n1 = white_noise(&mut rng);
        let n2 = white_noise(&mut rng);

        let clang: f32 = partials
            .iter()
            .map(|&(hz, g, dec)| (TAU * hz * t).sin() * g * (-t * dec).exp())
            .sum::<f32>()
            * (t / 0.0008).min(1.0)
            * 0.30;
        let scrape = comb.process(n1, 0.7, 0.4) * (t / 0.001).min(1.0) * (-t * 14.0).exp() * 0.5;

        // Granite fracture crunch: randomized crackle pops over the first ~0.6 s
        let pop = if n2.abs() > 0.90 { n2 * 2.4 } else { n2 * 0.25 };
        let crunch_env = (t / 0.004).min(1.0) * (-t * 4.2).exp();
        let crunch =
            crack.bandpass(pop, 1_300.0 - 700.0 * frac.min(0.5) * 2.0, 1.4) * crunch_env * 1.6;
        let rumble = grind.bandpass(n1, 240.0, 1.1) * (-t * 3.2).exp() * 0.9;

        let hz = 38.0 + 58.0 * (-t * 10.0).exp();
        sub_phase += TAU * hz / sr;
        let thump = (sub_phase.sin() * 0.7 + sub.lowpass(n2, 110.0, 0.9) * 0.9)
            * (t / 0.003).min(1.0)
            * (-t * 3.6).exp();

        let fade = ((duration_s - t) / 0.15).clamp(0.0, 1.0);
        let mix = (clang + scrape + crunch + rumble + thump) * fade * 0.8;
        out.push(asymmetric_grit(mix).clamp(-0.98, 0.98));
    }
    ProceduralPcmSfx {
        samples: out.into(),
        sample_rate: SAMPLE_RATE_HZ,
    }
}

/// Gritty steel-scraping-stone extraction screech (rising for ~1.06 s) exploding into a roaring
/// inferno whoosh at the extraction frame (`PHASE3_SWORD_EXTRACT_S - PHASE3_CUTSCENE_SWORD_PULL_S`).
pub fn synth_sword_pull_ignite() -> ProceduralPcmSfx {
    let duration_s = 3.4_f32;
    let sr = SAMPLE_RATE_HZ as f32;
    let n = (duration_s * sr) as usize;
    let eruption = PHASE3_SWORD_EXTRACT_S - PHASE3_CUTSCENE_SWORD_PULL_S;
    let mut out = Vec::with_capacity(n);
    let mut rng = 0x1617_FA11_u32;
    let mut scrape_bp = SvfFilter::new();
    let mut whine_phase = 0.0_f32;
    let mut roar_bp = SvfFilter::new();
    let mut roar_lp = SvfFilter::new();
    let mut crackle_bp = SvfFilter::new();
    let mut sub = SvfFilter::new();
    let mut sub_phase = 0.0_f32;
    let mut comb = MetallicComb::new(47);

    for i in 0..n {
        let t = i as f32 / sr;
        let n1 = white_noise(&mut rng);
        let n2 = white_noise(&mut rng);

        // Pre-eruption: steel dragging up out of granite, straining and rising in pitch
        let u = (t / eruption).clamp(0.0, 1.0);
        let pre_gate = if t < eruption {
            1.0
        } else {
            (-(t - eruption) * 18.0).exp()
        };
        let strain = 0.45 + 0.55 * (t * 38.0).sin().abs();
        let scrape_in = comb.process(n1, 0.74, 0.35);
        let scrape = scrape_bp.bandpass(scrape_in, 700.0 + 3_600.0 * u * u, 2.2)
            * (0.15 + 0.85 * u)
            * strain
            * pre_gate
            * 0.9;
        whine_phase += TAU * (1_900.0 + 1_500.0 * u) / sr;
        let whine = whine_phase.sin() * 0.05 * u * pre_gate;

        // Eruption: inferno whoosh + crackle + sub boom
        let d = (t - eruption).max(0.0);
        let mut eruption_mix = 0.0;
        if t >= eruption {
            let atk = (d / 0.035).min(1.0);
            let roar_env = atk * (-d * 1.1).exp();
            let sweep = 260.0 + 1_900.0 * (-d * 2.2).exp();
            let roar = roar_bp.bandpass(n1 * 0.6 + n2 * 0.4, sweep, 0.9) * roar_env * 2.1;
            let air = roar_lp.lowpass(n2, 3_200.0, 0.8) * roar_env * 0.55;
            let pop = if n1.abs() > 0.93 { n1 * 2.2 } else { 0.0 };
            let crackle = crackle_bp.bandpass(pop, 2_600.0, 1.3) * atk * (-d * 0.9).exp() * 1.5;
            let hz = 30.0 + 48.0 * (-d * 7.0).exp();
            sub_phase += TAU * hz / sr;
            let boom =
                (sub_phase.sin() * 0.8 + sub.lowpass(n1, 95.0, 0.9) * 0.8) * atk * (-d * 2.3).exp();
            eruption_mix = roar + air + crackle + boom * 1.1;
        }

        let fade = ((duration_s - t) / 0.35).clamp(0.0, 1.0);
        let mix = (scrape + whine + eruption_mix) * fade * 0.72;
        out.push(asymmetric_grit(mix).clamp(-0.98, 0.98));
    }
    ProceduralPcmSfx {
        samples: out.into(),
        sample_rate: SAMPLE_RATE_HZ,
    }
}
