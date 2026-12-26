import bevy_pbr::render::{
    forward_io::VertexOutput,
    mesh_view_bindings::{globals, view},
};

struct BrazierFlameUniform {
    // rgb: white-gold core HDR color, a: overall intensity multiplier
    color_core: vec4<f32>,
    // rgb: molten amber mid-flame HDR color, a: unused
    color_mid: vec4<f32>,
    // rgb: deep crimson ember outer HDR color, a: unused
    color_tip: vec4<f32>,
    // x: phase seed, y: base flicker gain, z: rise speed, w: warp strength
    params: vec4<f32>,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(0)
var<uniform> flame: BrazierFlameUniform;

@group(constants::MATERIAL_BIND_GROUP) @binding(1)
var noise_tex: texture_2d<f32>;

@group(constants::MATERIAL_BIND_GROUP) @binding(2)
var noise_sampler: sampler;

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let uv = in.uv;
    let h = clamp(uv.y, 0.0, 1.0);
    if h < 0.002 {
        discard;
    }

    let cx = (uv.x - 0.5) * 2.0;
    let half_width = mix(0.86, 0.16, pow(h, 0.72)) * (1.0 - 0.28 * smoothstep(0.70, 1.0, h));
    let warp_amp = flame.params.w;

    // Early reject pixels outside the maximum possible swayed flame envelope before texture lookups.
    let max_reach = half_width * 1.25 + (0.14 + warp_amp) * smoothstep(0.0, 0.55, h);
    if abs(cx) > max_reach {
        discard;
    }

    let phase = flame.params.x;
    let t = globals.time * flame.params.z + phase * 3.7;

    // Two-stage prebaked noise lookup replacing 3x procedural 3-octave FBM loops (~6x less ALU)
    let q_uv = vec2<f32>(uv.x * 0.52 + phase * 0.17, h * 0.48 - t * 0.22);
    let warp_sample = textureSampleLevel(noise_tex, noise_sampler, q_uv, 0.0);
    let warp_x = (warp_sample.r - 0.5) * 2.0;
    let warp_y = (warp_sample.a - 0.5) * 2.0;

    let sway = (sin(t * 2.3 + h * 4.0) * 0.14 + warp_x * warp_amp) * smoothstep(0.0, 0.55, h);
    let shifted_x = cx - sway;
    let radial = abs(shifted_x) / max(half_width, 0.08);
    if radial > 1.24 {
        discard;
    }

    let flame_uv = vec2<f32>(
        shifted_x * 0.36 + warp_x * 0.12 + 0.5,
        h * 0.58 - t * 0.34 + warp_y * 0.08,
    );
    let flame_sample = textureSampleLevel(noise_tex, noise_sampler, flame_uv, 0.0);
    let flame_noise = flame_sample.r;
    let base_fade = smoothstep(0.0, 0.12, h);
    let top_fade = 1.0 - smoothstep(0.45, 0.98, h + (0.48 - flame_noise) * 0.58);
    let radial_mask = 1.0 - smoothstep(0.12, 1.0, radial + (0.45 - flame_noise) * 0.48);

    let pre_density = radial_mask * top_fade * base_fade;
    if pre_density < 0.006 {
        discard;
    }

    let fine_licks = flame_sample.b;
    let density = clamp(pre_density * (0.72 + 0.45 * fine_licks), 0.0, 1.0);
    if density < 0.008 {
        discard;
    }

    // Soft grazing fade so crossed flame planes blend volumetrically with no visible sharp card edges
    let V = normalize(view.world_position.xyz - in.world_position.xyz);
    let N = normalize(in.world_normal);
    let grazing = pow(clamp(abs(dot(N, V)), 0.0, 1.0), 0.35);
    let plane_weight = mix(0.32, 1.0, grazing);

    // Physical blackbody temperature field: hottest near core & coal bed, cooling toward tips
    let core_temp = clamp(
        (1.0 - radial * 0.92) * (1.0 - h * 0.78) * (0.65 + 0.55 * flame_noise),
        0.0,
        1.0,
    );

    let mid_col = mix(flame.color_tip.rgb, flame.color_mid.rgb, smoothstep(0.08, 0.52, core_temp));
    let rgb = mix(mid_col, flame.color_core.rgb, smoothstep(0.46, 0.88, core_temp));

    // GPU-driven flicker matching BrazierLight cadence (zero per-frame CPU material mutations)
    let gt = globals.time;
    let wave = sin(gt * 7.3 + phase) * 0.12
        + sin(gt * 13.7 + phase * 1.7) * 0.07
        + cos(gt * 3.4 + phase * 0.5) * 0.04;
    let live_flicker = clamp(1.0 + wave * 1.15, 0.72, 1.32);
    let flicker = flame.params.y * live_flicker * flame.color_core.a;
    let alpha = smoothstep(0.02, 0.82, density) * plane_weight;

    return vec4<f32>(rgb * flicker * alpha, alpha);
}
