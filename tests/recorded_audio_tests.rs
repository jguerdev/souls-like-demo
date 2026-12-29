//! Checks the recorded sound effects, their fallbacks, and how takes and footsteps are chosen.

use std::f32::consts::{PI, TAU};
use std::path::Path;

use ashbound::animation::locomotion::LocomotionAnimState;
use ashbound::audio::ambience::heel_landed;
use ashbound::audio::recorded::{SFX_DIR, SFX_SOURCES, SfxSet, TakePicker};
use ashbound::audio::{ProceduralPcmSfx, load_wav_pcm};

fn peak(clip: &ProceduralPcmSfx) -> f32 {
    clip.samples.iter().fold(0.0, |max, s| max.max(s.abs()))
}

/// Loudest 50 ms, as a linear level.
fn level(clip: &ProceduralPcmSfx) -> f32 {
    clip.samples
        .chunks((clip.sample_rate / 20) as usize)
        .map(|part| (part.iter().map(|s| s * s).sum::<f32>() / part.len() as f32).sqrt())
        .fold(0.0, f32::max)
}

fn is_loop(set: SfxSet) -> bool {
    matches!(set, SfxSet::WindLoop | SfxSet::FireLoop)
}

fn quietest_take(set: SfxSet) -> f32 {
    let source = &SFX_SOURCES[set as usize];
    (0..source.takes)
        .map(|take| level(&load_wav_pcm(source.path(take)).unwrap()))
        .fold(f32::INFINITY, f32::min)
}

#[test]
fn every_take_ships_starts_at_once_and_never_clips() {
    let mut shipped = 0;
    for source in SFX_SOURCES {
        for take in 0..source.takes {
            let path = source.path(take);
            let clip = load_wav_pcm(&path).unwrap_or_else(|e| panic!("{e}"));
            shipped += 1;
            assert_eq!(clip.sample_rate, 44_100, "{path}");
            let peak = peak(&clip);
            assert!((0.1..=0.95).contains(&peak), "{path} peak {peak:.2}");
            let seconds = clip.samples.len() as f32 / 44_100.0;
            if is_loop(source.set) {
                assert!(seconds > 10.0, "{path} repeats too soon");
                continue;
            }
            assert!((0.1..4.0).contains(&seconds), "{path} lasts {seconds:.2} s");
            let onset = clip.samples.iter().position(|s| s.abs() > peak * 0.1);
            let onset_ms = onset.unwrap() as f32 / 44.1;
            assert!(onset_ms <= 20.0, "{path} starts after {onset_ms:.0} ms");
            let end = clip.samples.last().unwrap().abs();
            assert!(end < 0.01, "{path} ends with a click ({end:.3})");
        }
    }
    let files = std::fs::read_dir(SFX_DIR).unwrap().count();
    assert_eq!(files, shipped, "unused files in {SFX_DIR}");
}

#[test]
fn loops_join_without_a_click() {
    for set in [SfxSet::WindLoop, SfxSet::FireLoop] {
        let source = &SFX_SOURCES[set as usize];
        for clip in [load_wav_pcm(source.path(0)).unwrap(), (source.fallback)(0)] {
            let jump = (clip.samples[0] - clip.samples.last().unwrap()).abs();
            assert!(jump < 0.08, "{} jumps by {jump:.3}", source.name);
        }
    }
}

#[test]
fn sounds_that_matter_in_a_fight_are_the_loud_ones() {
    let parry = quietest_take(SfxSet::ParryClang);
    let swing = quietest_take(SfxSet::PlayerSwing);
    let step = quietest_take(SfxSet::Footstep);
    assert!(parry > swing * 1.2, "parry {parry:.3}, swing {swing:.3}");
    assert!(quietest_take(SfxSet::BossTelegraph) > step * 1.2);
    assert!(quietest_take(SfxSet::BossReady) > quietest_take(SfxSet::ArmorMove) * 1.5);
}

#[test]
fn every_sound_has_an_audible_fallback() {
    for (i, source) in SFX_SOURCES.iter().enumerate() {
        assert_eq!(source.set as usize, i, "{} is out of order", source.name);
        for take in 0..source.takes {
            let clip = (source.fallback)(take);
            assert!(clip.samples.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
            assert!(peak(&clip) > 0.02, "{} fallback is silent", source.name);
        }
    }
}

#[test]
fn licenses_list_the_recorded_sounds() {
    let text = std::fs::read_to_string("assets/audio/LICENSES.md").unwrap();
    assert!(text.contains("assets/audio/sfx/"));
    let script = std::fs::read_to_string("scripts/build_sounds.py").unwrap();
    let packs = script
        .split("PACKS = {")
        .nth(1)
        .unwrap()
        .split('}')
        .next()
        .unwrap();
    let listed = text.matches("](https://opengameart.org/content/").count();
    assert!(listed >= packs.lines().filter(|l| l.contains("\": \"")).count());
    assert!(Path::new(SFX_DIR).is_dir());
}

#[test]
fn takes_never_repeat_in_a_row_and_all_get_used() {
    let mut picker = TakePicker::default();
    for source in SFX_SOURCES.iter().filter(|s| s.takes > 1) {
        let mut used = vec![0; source.takes];
        let mut last = None;
        for _ in 0..200 {
            let take = picker.pick(source.set);
            assert_ne!(Some(take), last, "{} repeated", source.name);
            used[take] += 1;
            last = Some(take);
        }
        assert!(used.iter().all(|&n| n > 10), "{}: {used:?}", source.name);
    }
    for _ in 0..500 {
        let (speed, gain) = picker.vary();
        assert!((0.95..=1.05).contains(&speed));
        assert!(
            (0.85..=1.0).contains(&gain),
            "variation must not add clipping"
        );
    }
}

#[test]
fn heels_land_twice_per_stride_and_only_while_moving() {
    let mut walk = LocomotionAnimState {
        smooth_speed: 3.0,
        ..Default::default()
    };
    let mut side = None;
    let mut landed = 0;
    for frame in 0..=300 {
        walk.cycle_phase = (0.1 + frame as f32 * TAU / 100.0).rem_euclid(TAU);
        landed += usize::from(heel_landed(&mut side, &walk));
    }
    assert_eq!(landed, 6, "three strides are six steps");

    walk.smooth_speed = 0.2;
    walk.cycle_phase = 0.1;
    heel_landed(&mut side, &walk);
    walk.cycle_phase = PI + 0.1;
    assert!(
        !heel_landed(&mut side, &walk),
        "shuffling in place is silent"
    );
}
