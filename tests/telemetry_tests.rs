use std::fs;
use std::path::PathBuf;

use ashbound::build_headless_test_app;
use ashbound::telemetry::{
    CombatFlightRecorder, CombatLogEvent, CombatLogRecord, FixedTickCounter, FramePerfMonitor,
    RunConfig, STEADY_SAMPLE_CAPACITY, SmokeTestState,
};
use bevy::prelude::*;

/// Verifies CLI parsing for both space-separated and `=` flags as well as default values.
#[test]
fn cli_flag_parsing_handles_all_flags_and_variants() {
    let cfg = RunConfig::parse_from_args([
        "--headless",
        "--smoke-ticks",
        "600",
        "--smoke-frames=120",
        "--combat-trace",
        "--width",
        "3840",
        "--height=2160",
        "--quality",
        "ultra",
        "--no-vsync",
        "--fullscreen",
        "--fsr3=performance",
        "--log-dir",
        "custom_logs",
    ]);

    assert!(cfg.headless);
    assert_eq!(cfg.smoke_ticks, Some(600));
    assert_eq!(cfg.smoke_frames, Some(120));
    assert!(cfg.combat_trace);
    assert_eq!(cfg.width, Some(3840));
    assert_eq!(cfg.height, Some(2160));
    assert_eq!(cfg.quality.as_deref(), Some("ultra"));
    assert!(cfg.no_vsync);
    assert!(cfg.fullscreen);
    assert_eq!(cfg.fsr3_mode.as_deref(), Some("performance"));
    assert_eq!(cfg.log_dir, PathBuf::from("custom_logs"));
    assert!(cfg.log_filter().contains("ashbound::combat=trace"));

    let default_cfg = RunConfig::parse_from_args(std::iter::empty::<&str>());
    assert!(!default_cfg.headless);
    assert_eq!(default_cfg.smoke_ticks, None);
    assert_eq!(default_cfg.smoke_frames, None);
    assert!(!default_cfg.combat_trace);
    assert_eq!(default_cfg.width, None);
    assert_eq!(default_cfg.height, None);
    assert_eq!(default_cfg.quality, None);
    assert!(!default_cfg.no_vsync);
    assert!(!default_cfg.fullscreen);
    assert!(!default_cfg.log_filter().contains("ashbound::combat=trace"));
}

/// Verifies the steady-state frame ring evicts old samples in O(1) while preserving statistics.
#[test]
fn frame_perf_monitor_ring_buffer_wraps_with_preserved_stats() {
    assert_eq!(STEADY_SAMPLE_CAPACITY, 4096);
    let mut perf = FramePerfMonitor::default();

    for _ in 0..100 {
        perf.record_steady_sample(999.0);
    }
    for _ in 0..100 {
        perf.record_steady_sample(40.0);
    }
    for _ in 0..(STEADY_SAMPLE_CAPACITY - 100) {
        perf.record_steady_sample(10.0);
    }

    assert_eq!(perf.steady_samples_ms.len(), STEADY_SAMPLE_CAPACITY);
    assert_eq!(perf.steady_samples_ms.front(), Some(&40.0));
    assert_eq!(perf.steady_samples_ms.back(), Some(&10.0));
    assert!(
        perf.steady_samples_ms.iter().all(|&ms| ms <= 40.0),
        "wrapped-out samples must not remain in the ring"
    );

    let stats = perf.steady_stats();
    let expected_avg_ms = (100.0 * 40.0 + (STEADY_SAMPLE_CAPACITY - 100) as f64 * 10.0)
        / STEADY_SAMPLE_CAPACITY as f64;
    assert_eq!(stats.sample_count, STEADY_SAMPLE_CAPACITY);
    assert_eq!(stats.max_ms, 40.0);
    assert_eq!(stats.p50_ms, 10.0);
    assert_eq!(stats.p95_ms, 10.0);
    assert_eq!(stats.p99_ms, 40.0);
    assert_eq!(stats.spikes_over_33ms, 100);
    assert!((stats.avg_frame_ms - expected_avg_ms).abs() < 1e-9);
    assert!((stats.avg_fps - 1000.0 / expected_avg_ms).abs() < 1e-9);
}

/// Verifies recent flight-recorder summaries are formatted lazily from the structured 32-entry ring.
#[test]
fn flight_recorder_recent_entries_format_structured_ring_on_demand() {
    let mut recorder = CombatFlightRecorder::in_memory();
    let events = [
        (
            7_u64,
            CombatLogEvent::StateTransition {
                actor: "Player".to_string(),
                from: "Locomotion".to_string(),
                to: "Attack(Light1)".to_string(),
            },
        ),
        (
            9_u64,
            CombatLogEvent::DamageApplied {
                attacker: "Player".to_string(),
                defender: "Vaelor".to_string(),
                move_id: "Light1".to_string(),
                hp_before: 2600.0,
                hp_after: 2490.0,
                poise_after: 92.0,
                damage: 110.0,
                poise_damage: 28.0,
            },
        ),
    ];
    for (tick, event) in &events {
        recorder.record(*tick, *tick as f64 / 60.0, event.clone());
    }

    let recent: Vec<String> = recorder.recent_entries().into_iter().collect();
    let expected: Vec<String> = events
        .iter()
        .map(|(tick, event)| event.short_summary(*tick))
        .collect();
    assert_eq!(recent, expected);
    assert_eq!(recorder.total_events(), 2);
}

/// Verifies [`CombatFlightRecorder`] caps its HUD ring buffer at 32 entries while persisting all valid JSONL lines.
#[test]
fn flight_recorder_writes_valid_jsonl_and_caps_ring_buffer() {
    let tmp_path = std::env::temp_dir().join(format!(
        "ashbound_test_combat_events_{}.jsonl",
        std::process::id()
    ));

    {
        let mut recorder = CombatFlightRecorder::to_file(&tmp_path);
        for i in 0..40_u64 {
            recorder.record(
                i,
                i as f64 / 60.0,
                CombatLogEvent::InputBuffered {
                    actor: "Player".to_string(),
                    action: format!("Light{i}"),
                    ttl_s: 0.22,
                },
            );
        }
        recorder.flush();
        assert_eq!(recorder.total_events(), 40);
        assert_eq!(recorder.recent_entries().len(), 32);
        assert!(
            recorder
                .recent_entries()
                .back()
                .unwrap()
                .contains("Light39")
        );
    }

    let raw = fs::read_to_string(&tmp_path).expect("jsonl file should exist");
    let lines: Vec<&str> = raw.lines().collect();
    assert_eq!(lines.len(), 40);

    let first: CombatLogRecord = serde_json::from_str(lines[0]).expect("valid json line 0");
    assert_eq!(first.tick, 0);
    assert_eq!(
        first.event,
        CombatLogEvent::InputBuffered {
            actor: "Player".to_string(),
            action: "Light0".to_string(),
            ttl_s: 0.22,
        }
    );

    let _ = fs::remove_file(&tmp_path);
}

/// Verifies deterministic 60 Hz headless stepping reaches `smoke_ticks` after 1 startup + 60 fixed updates and logs session events.
#[test]
fn headless_fixed_sim_advances_deterministically_and_completes_smoke_ticks() {
    let mut app = build_headless_test_app(RunConfig {
        headless: true,
        smoke_ticks: Some(60),
        smoke_frames: None,
        combat_trace: true,
        write_files: false,
        ..default()
    });

    app.update();
    for _ in 0..60 {
        app.update();
    }

    let counter = app.world().resource::<FixedTickCounter>();
    assert_eq!(counter.tick, 60);
    assert!(
        (counter.time_s - 1.0).abs() < 1e-3,
        "expected ~1.0s sim time, got {}",
        counter.time_s
    );

    let smoke = app.world().resource::<SmokeTestState>();
    assert!(smoke.completed);
    assert_eq!(smoke.ticks_run, 60);

    let recorder = app.world().resource::<CombatFlightRecorder>();
    assert!(recorder.total_events() >= 3);
}

/// Computes normalized DFT magnitude at `target_hz` over a slice of PCM samples.
fn dft_magnitude_at(samples: &[f32], sample_rate: u32, target_hz: f32) -> f32 {
    use std::f32::consts::TAU;
    if samples.is_empty() {
        return 0.0;
    }
    let mut re = 0.0_f64;
    let mut im = 0.0_f64;
    let w = TAU as f64 * target_hz as f64 / sample_rate as f64;
    for (i, &s) in samples.iter().enumerate() {
        let angle = w * i as f64;
        re += s as f64 * angle.cos();
        im += s as f64 * angle.sin();
    }
    ((re * re + im * im).sqrt() / samples.len() as f64) as f32
}

/// Verifies every procedural PCM synthesizer emits non-empty, finite, non-silent samples in `[-1.0, 1.0]`
/// with non-zero spectral energy (including Bloodborne-style parry ping, DS3/Elden Ring riposte,
/// flame-charge ignition, differentiated boss weapon families, and male warrior vocalizations).
#[test]
fn procedural_audio_synthesizers_produce_valid_finite_waveforms() {
    use ashbound::audio::{
        synth_armor_rip_clatter, synth_axe_cleave_hit, synth_boss_charge_scream,
        synth_boss_flame_slash, synth_boss_grunt_a, synth_boss_grunt_b, synth_boss_overhead_whoosh,
        synth_boss_pain_grunt, synth_boss_pommel_bash, synth_boss_scream_a, synth_boss_scream_b,
        synth_boss_spin_whoosh, synth_boss_telegraph, synth_boss_thrust_whoosh,
        synth_dodge_armor_roll, synth_earth_shatter_boom, synth_flame_charge_ignite,
        synth_greatsword_slash_hit, synth_heal_chime, synth_heal_empty_clink, synth_heal_sip,
        synth_hit_impact, synth_parry_attempt, synth_parry_clang, synth_phase2_roar,
        synth_prayer_choral_fallback, synth_riposte_boom, synth_riposte_pullout,
        synth_swing_whoosh,
    };

    let axe_hit = synth_axe_cleave_hit();
    let sword_hit = synth_greatsword_slash_hit();
    let heavy_hit = synth_hit_impact(0.44, 118.0, 0.94);
    assert_ne!(
        axe_hit.samples.len(),
        sword_hit.samples.len(),
        "Paladin axe cleave and Vaelor greatsword slash should have distinct profiles"
    );

    // Verify Dark Souls flesh-slash hits concentrate energy in warm low/mid flesh+slash bands
    // (80..2200 Hz) rather than shrill synthetic high-pitched noise (5000..9000 Hz).
    for (label, clip) in [
        ("axe_hit", &axe_hit),
        ("sword_hit", &sword_hit),
        ("heavy_hit", &heavy_hit),
    ] {
        let win = &clip.samples[..clip.samples.len().min(10_000)];
        let flesh_slash_energy: f32 = [100.0, 240.0, 520.0, 950.0, 1_550.0]
            .iter()
            .map(|&hz| dft_magnitude_at(win, clip.sample_rate, hz))
            .sum();
        let shrill_hi_energy: f32 = [5_200.0, 6_400.0, 7_600.0, 8_800.0]
            .iter()
            .map(|&hz| dft_magnitude_at(win, clip.sample_rate, hz))
            .sum();
        assert!(
            flesh_slash_energy > shrill_hi_energy * 4.0,
            "{label} must be warm meaty flesh-slash dominant, not high-pitched noise (flesh={flesh_slash_energy:.4}, hi={shrill_hi_energy:.4})"
        );
    }

    let parry_clang = synth_parry_clang();
    // Verify unmistakable Bloodborne-style resonant parry ping energy around C6 (1046.5 Hz)
    // in the sustain window (0.04..0.55s)
    let ping_slice = &parry_clang.samples[1_800..24_000];
    let ping_mag = dft_magnitude_at(ping_slice, parry_clang.sample_rate, 1046.5);
    assert!(
        ping_mag > 0.015,
        "Parry clang must carry clear resonant Bloodborne-style ping energy at ~1046.5 Hz, got {ping_mag:.5}"
    );

    let riposte_boom = synth_riposte_boom();
    let riposte_pullout = synth_riposte_pullout();
    assert!(
        riposte_boom.samples.len() >= 38_000,
        "Cinematic Riposte clip should span >= 0.85s for plunge + gush + sub tail"
    );
    // Verify non-zero sub-impact + wet-gush spectral energy
    let rip_sub = dft_magnitude_at(
        &riposte_boom.samples[2_000..26_000],
        riposte_boom.sample_rate,
        48.0,
    );
    assert!(
        rip_sub > 0.005,
        "Riposte must include cinematic low sub-impact weight, got {rip_sub:.5}"
    );

    let grunt_a = synth_boss_grunt_a();
    let grunt_b = synth_boss_grunt_b();
    let scream_a = synth_boss_scream_a();
    let scream_b = synth_boss_scream_b();
    let charge_scream = synth_boss_charge_scream();
    let pain_grunt = synth_boss_pain_grunt();
    assert_ne!(
        grunt_a.samples.len(),
        grunt_b.samples.len(),
        "Grunt A and Grunt B should be distinct vocal clips"
    );
    assert!(
        scream_a.samples.len() > grunt_a.samples.len() * 2
            && charge_scream.samples.len() > scream_a.samples.len(),
        "War-screams and flame-charge berserk roar must sustain longer than short effort grunts"
    );

    let clips = [
        synth_swing_whoosh(0.25, 1340.0, 290.0, 0.68),
        synth_swing_whoosh(0.54, 490.0, 92.0, 0.85),
        synth_boss_thrust_whoosh(),
        synth_boss_pommel_bash(),
        synth_boss_overhead_whoosh(),
        synth_boss_spin_whoosh(),
        synth_flame_charge_ignite(),
        synth_boss_flame_slash(),
        grunt_a,
        grunt_b,
        scream_a,
        scream_b,
        charge_scream,
        pain_grunt,
        synth_hit_impact(0.44, 118.0, 0.94),
        axe_hit,
        sword_hit,
        synth_parry_attempt(),
        parry_clang,
        synth_boss_telegraph(),
        synth_dodge_armor_roll(),
        riposte_boom,
        riposte_pullout,
        synth_heal_sip(),
        synth_prayer_choral_fallback(0),
        synth_prayer_choral_fallback(3),
        synth_heal_chime(),
        synth_heal_empty_clink(),
        synth_phase2_roar(),
        synth_armor_rip_clatter(),
        synth_earth_shatter_boom(),
    ];

    for clip in clips {
        assert!(!clip.samples.is_empty());
        let mut sum_sq = 0.0_f64;
        let max_amp = clip.samples.iter().fold(0.0_f32, |acc, &s| {
            assert!(s.is_finite() && (-1.0..=1.0).contains(&s));
            sum_sq += (s as f64) * (s as f64);
            acc.max(s.abs())
        });
        let rms = (sum_sq / clip.samples.len() as f64).sqrt();
        assert!(max_amp > 0.05, "synthesized SFX should not be silent");
        assert!(
            rms > 0.005,
            "synthesized SFX must have non-zero spectral/RMS energy"
        );
    }
}

/// Verifies all shipped real human & Phase 3 demonic-human boss voice WAV assets
/// (including the spoken cutscene line `"You made me do this. I need your foams."`) load/decode
/// cleanly, are finite and bounded in `[-1.0, 1.0]`, non-silent, have tight onset latency (zero
/// dead leading silence), and respect [`AudioSettings`].
#[test]
fn real_human_and_phase3_boss_voice_assets_load_cleanly_with_tight_onset() {
    use ashbound::audio::{AudioSettings, BOSS_VOICE_ASSET_PATHS, load_wav_pcm};
    use std::path::Path;

    assert!(
        Path::new("assets/audio/LICENSES.md").exists(),
        "assets/audio/LICENSES.md must document CC0 human vocal sources"
    );
    assert!(
        BOSS_VOICE_ASSET_PATHS.len() >= 19,
        "Expected full set of human & Phase 3 boss voice clips"
    );

    for rel_path in BOSS_VOICE_ASSET_PATHS {
        let clip = load_wav_pcm(rel_path)
            .unwrap_or_else(|e| panic!("Voice WAV {rel_path} failed to decode: {e}"));
        assert!(
            !clip.samples.is_empty(),
            "Voice WAV {rel_path} must not be empty"
        );
        assert!(clip.sample_rate >= 22_050);

        let mut sum_sq = 0.0_f64;
        let max_amp = clip.samples.iter().fold(0.0_f32, |acc, &s| {
            assert!(
                s.is_finite() && (-1.0..=1.0).contains(&s),
                "Voice WAV {rel_path} sample out of bounds: {s}"
            );
            sum_sq += (s as f64) * (s as f64);
            acc.max(s.abs())
        });
        let rms = (sum_sq / clip.samples.len() as f64).sqrt();
        assert!(
            max_amp > 0.40,
            "Voice WAV {rel_path} peak amplitude too quiet: {max_amp:.3}"
        );
        assert!(
            rms > 0.04,
            "Voice WAV {rel_path} RMS energy too low: {rms:.4}"
        );

        // Verify tight onset latency (first sample >= 10% of peak arrives within <= 45ms!)
        let onset_thresh = max_amp * 0.10;
        let onset_idx = clip
            .samples
            .iter()
            .position(|&s| s.abs() >= onset_thresh)
            .unwrap_or(clip.samples.len());
        let onset_ms = (onset_idx as f32 / clip.sample_rate as f32) * 1000.0;
        assert!(
            onset_ms <= 45.0,
            "Voice WAV {rel_path} has excessive leading silence ({onset_ms:.1}ms > 45ms)"
        );
    }

    // Verify slower, methodical cutscene spoken line duration fits cleanly inside extended Beat 1 (0.0..5.2s)
    let cutscene_line = load_wav_pcm("assets/audio/voice/cutscene_line.wav").unwrap();
    let dur_s = cutscene_line.samples.len() as f32 / cutscene_line.sample_rate as f32;
    assert!(
        (3.8..=5.0).contains(&dur_s),
        "cutscene_line.wav slower methodical duration should be in 3.8..=5.0s, got {dur_s:.2}s"
    );

    // Verify AudioSettings mute & volume scaling
    let mut settings = AudioSettings::default();
    assert!(settings.effective_sfx_volume(0.95) > 0.5);
    settings.muted = true;
    assert_eq!(settings.effective_sfx_volume(0.95), 0.0);
    settings.muted = false;
    settings.master_volume = 0.5;
    settings.sfx_volume = 0.5;
    assert!((settings.effective_sfx_volume(0.8) - 0.2).abs() < 1e-4);
}

/// Verifies all 6 exact Paladin prayer lines, non-repeating deck cycling (zero immediate
/// back-to-back repeats across multiple full shuffles), tight-onset WAV loading for all 6
/// `assets/audio/voice/prayer_*.wav` files, and procedural choral fallback when a WAV is missing.
#[test]
fn paladin_prayer_lines_non_repeating_deck_and_voice_assets_load_with_fallback() {
    use ashbound::audio::{
        PRAYER_VOICE_ASSET_PATHS, load_wav_or_fallback, load_wav_pcm, synth_prayer_choral_fallback,
    };
    use ashbound::combat::{PRAYER_LINES, PrayerLineDeck};
    use std::collections::HashSet;

    let expected_lines = [
        "Our father in heaven",
        "Hallowed be thy name",
        "May your kingdom come",
        "Lead us not into temptation",
        "Deliver us from the evil one",
        "May your will be done",
    ];
    assert_eq!(PRAYER_LINES, expected_lines);
    assert_eq!(PRAYER_VOICE_ASSET_PATHS.len(), 6);

    // Verify non-repeating shuffled bag across 60 draws (10 full cycles) and multiple seeds
    for seed in [1_u64, 42, 1337, 99_999] {
        let mut deck = PrayerLineDeck::with_seed(seed);
        let mut prev_idx: Option<usize> = None;
        let mut seen = HashSet::new();
        for draw in 0..60 {
            let (idx, text) = deck.next_line();
            assert_eq!(text, expected_lines[idx]);
            if let Some(p) = prev_idx {
                assert_ne!(
                    idx, p,
                    "PrayerLineDeck repeated line {idx} back-to-back on draw {draw} (seed={seed})"
                );
            }
            prev_idx = Some(idx);
            seen.insert(idx);
        }
        assert_eq!(
            seen.len(),
            6,
            "All 6 prayer lines must be visited across draws (seed={seed})"
        );
    }

    // Verify all 6 prayer_*.wav clips decode cleanly with strong volume and tight onset (<= 45ms)
    for rel_path in PRAYER_VOICE_ASSET_PATHS {
        let clip = load_wav_pcm(rel_path)
            .unwrap_or_else(|e| panic!("Prayer WAV {rel_path} failed to decode: {e}"));
        assert!(!clip.samples.is_empty(), "{rel_path} must not be empty");
        assert!(
            clip.sample_rate >= 44_100,
            "{rel_path} sample rate >= 44.1 kHz"
        );

        let mut sum_sq = 0.0_f64;
        let max_amp = clip.samples.iter().fold(0.0_f32, |acc, &s| {
            assert!(
                s.is_finite() && (-1.0..=1.0).contains(&s),
                "{rel_path} sample out of bounds: {s}"
            );
            sum_sq += (s as f64) * (s as f64);
            acc.max(s.abs())
        });
        let rms = (sum_sq / clip.samples.len() as f64).sqrt();
        assert!(max_amp > 0.50, "{rel_path} peak too quiet: {max_amp:.3}");
        assert!(rms > 0.05, "{rel_path} RMS too low: {rms:.4}");

        let onset_thresh = max_amp * 0.10;
        let onset_idx = clip
            .samples
            .iter()
            .position(|&s| s.abs() >= onset_thresh)
            .unwrap_or(clip.samples.len());
        let onset_ms = (onset_idx as f32 / clip.sample_rate as f32) * 1000.0;
        assert!(
            onset_ms <= 45.0,
            "{rel_path} has excessive leading silence ({onset_ms:.1}ms > 45ms)"
        );
    }

    // Verify graceful procedural choral fallback when a WAV file is missing (AGENTS.md §1.3)
    let fallback = load_wav_or_fallback("assets/audio/voice/does_not_exist_prayer.wav", || {
        synth_prayer_choral_fallback(2)
    });
    assert!(fallback.samples.len() >= 40_000);
    let fb_peak = fallback
        .samples
        .iter()
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(fb_peak > 0.10, "procedural prayer fallback must be audible");
}

/// Phase 3 cutscene score + stone-plant + sword-pull SFX must be non-empty, finite, non-clipping
/// and the score must match the cutscene duration.
#[test]
fn phase3_cutscene_music_and_sword_sfx_are_finite_non_clipping_and_sized() {
    use ashbound::audio::{
        synth_phase3_cutscene_music, synth_sword_plant_stone, synth_sword_pull_ignite,
    };
    use ashbound::combat::state::PHASE3_CUTSCENE_DURATION_S;

    let music = synth_phase3_cutscene_music(PHASE3_CUTSCENE_DURATION_S);
    let expected = (PHASE3_CUTSCENE_DURATION_S * music.sample_rate as f32) as usize;
    assert_eq!(
        music.samples.len(),
        expected,
        "music must match cutscene duration"
    );

    for (name, clip) in [
        ("music", &music),
        ("plant", &synth_sword_plant_stone()),
        ("pull", &synth_sword_pull_ignite()),
    ] {
        assert!(!clip.samples.is_empty(), "{name} must not be empty");
        let mut peak = 0.0_f32;
        let mut energy = 0.0_f64;
        for &s in clip.samples.iter() {
            assert!(s.is_finite(), "{name} contains non-finite sample");
            peak = peak.max(s.abs());
            energy += (s * s) as f64;
        }
        assert!(peak <= 0.98 + 1e-4, "{name} clips: peak {peak}");
        assert!(peak > 0.1, "{name} is nearly silent: peak {peak}");
        assert!(energy > 1.0, "{name} has no energy");
    }
    // Score must fade out cleanly at the tail.
    let tail = &music.samples[music.samples.len() - 64..];
    assert!(
        tail.iter().all(|s| s.abs() < 0.02),
        "music tail must fade to silence"
    );
}
