import bevy_pbr::render::{
    forward_io::VertexOutput,
    mesh_view_bindings::globals,
};

struct SoftParticleUniform {
    // rgb: linear color/emissive tint, a: peak opacity
    color: vec4<f32>,
    // x: noise_amount (0 = clean soft radial mote, 1 = wispy drifting mist card)
    // y: drift_speed, z: noise_scale, w: phase_seed
    params: vec4<f32>,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(0)
var<uniform> particle: SoftParticleUniform;

@group(constants::MATERIAL_BIND_GROUP) @binding(1)
var noise_tex: texture_2d<f32>;

@group(constants::MATERIAL_BIND_GROUP) @binding(2)
var noise_sampler: sampler;

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let centered = (in.uv - vec2<f32>(0.5, 0.5)) * 2.0;
    let r2 = dot(centered, centered);
    if r2 >= 1.0 {
        discard;
    }

    // Smooth radial Gaussian-like envelope eliminating any hard quad borders
    let radial = pow(1.0 - r2, 1.9);
    let max_alpha = radial * particle.color.a;
    if max_alpha < 0.005 {
        discard;
    }

    let noise_amt = particle.params.x;
    var wisp = 1.0;
    if noise_amt > 0.01 {
        let t = globals.time * particle.params.y + particle.params.w;
        let sample_uv = in.uv * (particle.params.z * 0.22) + vec2<f32>(t * 0.055, -t * 0.032);
        let ns = textureSampleLevel(noise_tex, noise_sampler, sample_uv, 0.0);
        let n = ns.r * 0.72 + ns.g * 0.28;
        wisp = mix(1.0, smoothstep(0.18, 0.84, n), noise_amt);
    }

    let alpha = clamp(max_alpha * wisp, 0.0, 1.0);
    if alpha < 0.005 {
        discard;
    }

    return vec4<f32>(particle.color.rgb, alpha);
}
