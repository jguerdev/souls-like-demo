import bevy_pbr::{
    render::{
        mesh_view_bindings::view,
        pbr_types,
        pbr_functions::alpha_discard,
        pbr_fragment::pbr_input_from_standard_material,
    },
    decal::clustered::apply_decals,
};

@if(PREPASS_PIPELINE && DEFERRED_PREPASS)
import bevy_pbr::{
    prepass::io::{VertexOutput, FragmentOutput},
    deferred::functions::deferred_output,
};
@if(PREPASS_PIPELINE && DEFERRED_PREPASS)
import bevy_render::globals::Globals;

@if(!PREPASS_PIPELINE)
import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::globals,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
};

@if(VISIBILITY_RANGE_DITHER)
import bevy_pbr::render::pbr_functions::visibility_range_dither;

@if(PREPASS_PIPELINE && DEFERRED_PREPASS)
@group(0) @binding(1) var<uniform> prepass_globals: Globals;

struct SanctuaryStoneUniform {
    // x: macro_strength, y: puddle_strength, z: grime_height, w: wear_and_scorch
    flags_and_macro: vec4<f32>,
    // rgb: base contact moss/grime linear color, a: grime strength
    grime_tint: vec4<f32>,
    // x: puddle_threshold, y: puddle_roughness, z: damp_rim_darken, w: arena_radius
    puddle_params: vec4<f32>,
    // x: ripple_strength, y: micro_normal_strength, z: contact_ao_strength, w: pillar_ring_radius
    detail_and_ripples: vec4<f32>,
    // Packed XZ coordinates of the 6 perimeter braziers: (b0.x, b0.z, b1.x, b1.z), ...
    brazier_xz: array<vec4<f32>, 3>,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var<uniform> stone_ext: SanctuaryStoneUniform;

// Shared prebaked 256x256 tileable RGBA8 noise atlas:
// R = 3-octave macro FBM, G = 2-octave mid FBM, B = high-freq grain, A = secondary basin FBM
@group(constants::MATERIAL_BIND_GROUP) @binding(101)
var stone_noise_tex: texture_2d<f32>;

@group(constants::MATERIAL_BIND_GROUP) @binding(102)
var stone_noise_sampler: sampler;

fn hash21(p: vec2<f32>) -> f32 {
    let p3 = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    let d = dot(p3, p3.yzx + vec3<f32>(33.33));
    return fract((p3.x + p3.y) * d);
}

fn hash22(p: vec2<f32>) -> vec2<f32> {
    let h1 = hash21(p);
    let h2 = hash21(p + vec2<f32>(37.2, 17.9));
    return vec2<f32>(h1, h2);
}

// Height-based material blend: crisp transition biased by stone height/crevice cue.
fn height_blend_mask(blend_amount: f32, crevice_depth: f32, sharpness: f32) -> f32 {
    let biased = blend_amount + (crevice_depth - 0.35) * 0.42;
    return smoothstep(0.5 - sharpness, 0.5 + sharpness, biased);
}

// Single-sqrt nearest brazier distance across all 6 braziers.
fn nearest_brazier_dist(xz: vec2<f32>) -> f32 {
    var best_sq = 1e6;
    for (var i = 0u; i < 3u; i = i + 1u) {
        let pair = stone_ext.brazier_xz[i];
        let v0 = xz - pair.xy;
        let v1 = xz - pair.zw;
        best_sq = min(best_sq, min(dot(v0, v0), dot(v1, v1)));
    }
    return sqrt(best_sq);
}

// Analytic distance to the nearest of the 8 symmetric Gothic pillars arranged at half-step
// octants (`(k + 0.5) * TAU / 8`) on `PILLAR_RING_RADIUS` — zero extra uniforms required.
fn nearest_pillar_dist(xz: vec2<f32>, ring_r: f32) -> f32 {
    let r = length(xz);
    if abs(r - ring_r) > 4.2 {
        return 10.0;
    }
    let ang = atan2(xz.x, xz.y);
    let sector = 0.78539816; // TAU / 8
    let idx = floor(ang / sector);
    let center_ang = (idx + 0.5) * sector;
    let p_xz = vec2<f32>(sin(center_ang), cos(center_ang)) * ring_r;
    return length(xz - p_xz);
}

// Cheap procedural rain-drop expanding concentric ripple normal offset inside wet puddles.
fn eval_rain_ripple_grad(xz: vec2<f32>, t: f32) -> vec2<f32> {
    let cell_scale = 0.72;
    let p = xz * cell_scale;
    let cell = floor(p);
    let local = fract(p) - vec2<f32>(0.5);
    let rnd = hash22(cell);
    let cycle = fract(t * 0.42 + rnd.x * 3.7);
    let drop_center = (rnd - vec2<f32>(0.5)) * 0.48;
    let dvec = local - drop_center;
    let dist = length(dvec);
    let ring_r = cycle * 0.46;
    let ring_delta = dist - ring_r;
    let env = exp(-ring_delta * ring_delta * 165.0) * (1.0 - cycle) * smoothstep(0.0, 0.08, cycle);
    let wave = sin(ring_delta * 44.0) * env;
    let dir = dvec / max(dist, 0.001);
    return dir * wave;
}

@fragment
fn fragment(
    vertex_output: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    var in = vertex_output;

@if(VISIBILITY_RANGE_DITHER)
    visibility_range_dither(in.position, in.visibility_range_dither);

    var pbr_input = pbr_input_from_standard_material(in, is_front);
    pbr_input.material.base_color = alpha_discard(
        pbr_input.material.flags,
        pbr_input.material.alpha_cutoff,
        pbr_input.material.base_color,
    );

@if(PREPASS_PIPELINE && DEFERRED_PREPASS)
    let cur_time = prepass_globals.time;
@else
    let cur_time = globals.time;

    let wp = pbr_input.world_position.xyz;
    let cam_dist = length(view.world_position.xyz - wp);
    let macro_strength = stone_ext.flags_and_macro.x;
    let puddle_strength = stone_ext.flags_and_macro.y;
    let grime_height = stone_ext.flags_and_macro.z;
    let wear_and_scorch = stone_ext.flags_and_macro.w;
    let ripple_strength = stone_ext.detail_and_ripples.x;
    let micro_norm_strength = stone_ext.detail_and_ripples.y;
    let contact_ao_strength = stone_ext.detail_and_ripples.z;
    let pillar_ring_r = stone_ext.detail_and_ripples.w;

    // Height/crevice cue derived directly from baked ARM occlusion (0 = deep mortar, 1 = raised stone face)
    let height_cue = clamp(pbr_input.diffuse_occlusion.r, 0.0, 1.0);
    let crevice_depth = 1.0 - height_cue;

    // Single bilinear fetch from our prebaked 256x256 tileable noise atlas covers macro/mid/fine/basin
    let proj = wp.xz + vec2<f32>(wp.y * 0.73, -wp.y * 0.61);
    let n_primary = textureSampleLevel(
        stone_noise_tex,
        stone_noise_sampler,
        proj * 0.032 + vec2<f32>(0.29, 0.71),
        0.0,
    );
    let n_detail = textureSampleLevel(
        stone_noise_tex,
        stone_noise_sampler,
        proj * 0.082 + vec2<f32>(0.63, 0.19),
        0.0,
    );

    // 1. World-space anti-tiling macro albedo & roughness variation
    let shared_macro_med = n_detail.g;
    if macro_strength > 0.001 {
        let macro_broad = n_primary.r;
        let macro_med = shared_macro_med;
        let macro_fine = n_detail.b;

        let luma_mod = 1.0 + ((macro_broad - 0.5) * 0.58 + (macro_med - 0.5) * 0.30) * macro_strength;
        let mineral_tint = mix(
            vec3<f32>(0.84, 0.90, 1.06),
            vec3<f32>(1.06, 0.97, 0.86),
            clamp(macro_med * 1.15 - 0.08, 0.0, 1.0),
        );
        let tinted = pbr_input.material.base_color.rgb * mix(vec3<f32>(1.0), mineral_tint, macro_strength * 0.78) * luma_mod;
        pbr_input.material.base_color = vec4<f32>(max(tinted, vec3<f32>(0.012)), pbr_input.material.base_color.a);

        let rough_shift = ((macro_broad - 0.5) * 0.24 + (macro_fine - 0.5) * 0.12) * macro_strength;
        pbr_input.material.perceptual_roughness = clamp(
            pbr_input.material.perceptual_roughness + rough_shift,
            0.08,
            0.98,
        );
    }

    // 2. Close-range prebaked micro-detail normal perturbation (2 fast texture lookups, distance-culled)
    if micro_norm_strength > 0.001 && cam_dist < 13.5 {
        let close_fade = (1.0 - smoothstep(5.5, 13.5, cam_dist)) * micro_norm_strength;
        if close_fade > 0.01 {
            let mp = (wp.xz * 0.26 + vec2<f32>(wp.y * 0.21, -wp.y * 0.18));
            let s0 = textureSampleLevel(stone_noise_tex, stone_noise_sampler, mp, 0.0);
            let s1 = textureSampleLevel(stone_noise_tex, stone_noise_sampler, mp + vec2<f32>(0.008, 0.008), 0.0);
            let micro_amp = 0.24 * close_fade;
            let perturb = vec3<f32>((s0.b - s1.b) * micro_amp, 0.0, (s0.g - s1.g) * micro_amp);
            pbr_input.N = normalize(pbr_input.N + perturb);
        }
    }

    // 3. Floor-specific weathering: height-blended crevice moss, windblown ash, brazier scorch & contact AO skirts
    var brazier_dryness = 0.0;
    if wear_and_scorch > 0.001 {
        let arena_r = max(stone_ext.puddle_params.w, 1.0);
        let r_world = length(wp.xz);
        let r_norm = r_world / arena_r;
        let drift_noise = shared_macro_med;

        let moss_zone = smoothstep(0.54, 0.96, r_norm + (drift_noise - 0.5) * 0.30);
        let moss_mask = height_blend_mask(moss_zone * stone_ext.grime_tint.a * 1.15, crevice_depth, 0.14) * moss_zone;
        let after_moss = mix(pbr_input.material.base_color.rgb, stone_ext.grime_tint.rgb, moss_mask * 0.72);
        pbr_input.material.perceptual_roughness = mix(pbr_input.material.perceptual_roughness, 0.95, moss_mask * 0.65);

        let ash_zone = smoothstep(0.62, 0.98, r_norm + (0.5 - drift_noise) * 0.26) * 0.42 * wear_and_scorch;
        let ash_mask = height_blend_mask(ash_zone * 1.15, crevice_depth * 0.85, 0.18) * (1.0 - moss_mask * 0.6);
        let ash_col = vec3<f32>(0.13, 0.14, 0.165);
        let after_ash = mix(after_moss, ash_col, ash_mask * 0.55);
        pbr_input.material.perceptual_roughness = mix(pbr_input.material.perceptual_roughness, 0.96, ash_mask * 0.5);

        let b_dist = nearest_brazier_dist(wp.xz);
        var scorch = 0.0;
        if b_dist < 2.45 {
            let scorch_noise = n_detail.b * 0.35;
            scorch = (1.0 - smoothstep(0.42, 2.05 + scorch_noise, b_dist)) * 0.62 * wear_and_scorch;
        }
        brazier_dryness = 1.0 - smoothstep(1.25, 3.15, b_dist);

        var contact_ao = 1.0;
        if contact_ao_strength > 0.001 {
            let p_dist = nearest_pillar_dist(wp.xz, pillar_ring_r);
            let pillar_skirt = 1.0 - smoothstep(1.35, 2.85, p_dist);
            let wall_skirt = smoothstep(arena_r - 2.15, arena_r - 0.15, r_world);
            let brazier_skirt = 1.0 - smoothstep(0.32, 1.35, b_dist);
            let total_skirt = clamp(pillar_skirt * 0.58 + wall_skirt * 0.52 + brazier_skirt * 0.46, 0.0, 0.72);
            contact_ao = 1.0 - total_skirt * contact_ao_strength;
        }

        let after_scorch = after_ash * (1.0 - scorch) * contact_ao;
        pbr_input.material.base_color = vec4<f32>(max(after_scorch, vec3<f32>(0.010)), pbr_input.material.base_color.a);
    }

    // 4. Height-blended rain-slicked cobblestone puddles + lean animated rain/wind ripples
    if puddle_strength > 0.001 && pbr_input.world_normal.y > 0.65 {
        let up_weight = smoothstep(0.65, 0.92, pbr_input.world_normal.y);
        // Reuse prebaked tileable A (basin low-freq FBM) and detail A (mid-freq FBM) — 0 extra ALU!
        let basin_low = n_primary.a;
        let basin_mid = n_detail.a;
        let crevice_bias = crevice_depth * 0.22;
        let center_drain = mix(0.86, 1.0, smoothstep(2.5, 8.5, length(wp.xz)));
        let wetness_field = (basin_low * 0.64 + basin_mid * 0.36 + crevice_bias)
            * center_drain
            * (1.0 - brazier_dryness * 0.88);

        let thresh = stone_ext.puddle_params.x;
        let damp_mask = smoothstep(thresh - 0.14, thresh + 0.01, wetness_field) * puddle_strength * up_weight;

        if damp_mask > 0.001 {
            let target_rough = stone_ext.puddle_params.y;
            let rim_darken = stone_ext.puddle_params.z;
            let puddle_mask = smoothstep(thresh - 0.005, thresh + 0.052, wetness_field) * puddle_strength * up_weight;

            let damp_factor = 1.0 - damp_mask * rim_darken - puddle_mask * 0.16;
            pbr_input.material.base_color = vec4<f32>(
                pbr_input.material.base_color.rgb * clamp(damp_factor, 0.36, 1.0),
                pbr_input.material.base_color.a,
            );

            let damp_rough = mix(pbr_input.material.perceptual_roughness, 0.44, damp_mask * 0.72);
            pbr_input.material.perceptual_roughness = mix(damp_rough, target_rough, puddle_mask);

            if puddle_mask > 0.05 {
                pbr_input.material.reflectance = mix(pbr_input.material.reflectance, vec3<f32>(0.38), puddle_mask);
                pbr_input.material.clearcoat = max(pbr_input.material.clearcoat, puddle_mask * 0.18);
                pbr_input.material.clearcoat_perceptual_roughness = mix(
                    pbr_input.material.clearcoat_perceptual_roughness,
                    0.2,
                    pbr_input.material.clearcoat,
                );

                // Subtle wind shimmer via 1 prebaked lookup + 1-layer (High) / 2-layer (Ultra) rain ripples
                let wind_s = textureSampleLevel(
                    stone_noise_tex,
                    stone_noise_sampler,
                    wp.xz * 0.16 + vec2<f32>(cur_time * 0.014, -cur_time * 0.011),
                    0.0,
                );
                var ripple_xz = (wind_s.gb - vec2<f32>(0.5)) * 0.012;
                if ripple_strength > 0.001 && cam_dist < 22.0 {
                    let dist_fade = (1.0 - smoothstep(12.0, 22.0, cam_dist)) * ripple_strength;
                    var r_sum = eval_rain_ripple_grad(wp.xz, cur_time);
                    if ripple_strength > 0.92 {
                        r_sum = r_sum + eval_rain_ripple_grad(wp.xz * 1.35 + vec2<f32>(11.4, -7.2), cur_time + 1.17) * 0.75;
                    }
                    ripple_xz = ripple_xz + r_sum * (0.048 * dist_fade);
                }
                let water_n = normalize(vec3<f32>(ripple_xz.x, 1.0, ripple_xz.y));
                pbr_input.N = normalize(mix(pbr_input.N, water_n, puddle_mask * 0.95));
            }
        }
    }

    // 5. Base contact grime, rising dampness & height-blended moss gradient on pillars, plinths & parapets
    if grime_height > 0.001 && wp.y < grime_height + 0.45 {
        let h_noise = (n_detail.g - 0.5) * 0.80;
        let effective_y = max(wp.y + h_noise, 0.0);
        // Moss climbs walls from the ground; foot traffic and rain keep upward faces mostly clean.
        let wall_facing = 1.0 - 0.8 * smoothstep(0.55, 0.90, pbr_input.world_normal.y);
        let grime_t = (1.0 - smoothstep(0.0, grime_height, effective_y)) * stone_ext.grime_tint.a * wall_facing;
        let damp_base = (1.0 - smoothstep(0.0, 0.62, max(wp.y + h_noise * 0.32, 0.0))) * 0.48 * max(contact_ao_strength, 0.5);

        if grime_t > 0.001 || damp_base > 0.001 {
            let moss_noise = n_detail.r;
            let moss_patch = height_blend_mask(moss_noise, crevice_depth * 0.9, 0.16);
            let moss_blend = grime_t * (0.42 + 0.58 * moss_patch);

            let grounded_rgb = mix(pbr_input.material.base_color.rgb, stone_ext.grime_tint.rgb, moss_blend) * (1.0 - damp_base);
            pbr_input.material.base_color = vec4<f32>(max(grounded_rgb, vec3<f32>(0.010)), pbr_input.material.base_color.a);
            pbr_input.material.perceptual_roughness = mix(
                pbr_input.material.perceptual_roughness,
                0.95,
                moss_blend * 0.68,
            );
            pbr_input.material.perceptual_roughness = mix(
                pbr_input.material.perceptual_roughness,
                0.42,
                damp_base * (1.0 - moss_patch) * 0.50,
            );
        }
    }

    apply_decals(&pbr_input);

@if(PREPASS_PIPELINE && DEFERRED_PREPASS)
    let out = deferred_output(in, pbr_input);
@if(!PREPASS_PIPELINE)
    var out: FragmentOutput;
@if(!PREPASS_PIPELINE)
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u {
        out.color = apply_pbr_lighting(pbr_input);
    } else {
        out.color = pbr_input.material.base_color;
    }
@if(!PREPASS_PIPELINE)
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);

    return out;
}
