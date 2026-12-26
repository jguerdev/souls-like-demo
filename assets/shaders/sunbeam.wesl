import bevy_pbr::render::{
    forward_io::VertexOutput,
    mesh_view_bindings::{globals, view},
};

struct SunbeamUniform {
    // rgb: warm golden-amber dusk volumetric shaft HDR tint, a: overall opacity/intensity
    color: vec4<f32>,
    // x: drift_speed, y: noise_scale, z: phase_seed, w: edge_softness
    params: vec4<f32>,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(0)
var<uniform> beam: SunbeamUniform;

@group(constants::MATERIAL_BIND_GROUP) @binding(1)
var noise_tex: texture_2d<f32>;

@group(constants::MATERIAL_BIND_GROUP) @binding(2)
var noise_sampler: sampler;

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let intensity = beam.color.a;
    if intensity <= 0.001 {
        discard;
    }

    let uv = in.uv;
    // Soft bell curve across shaft width (uv.x in 0..1) and natural taper from top (uv.y=1) to ground (uv.y=0)
    let x_dist = abs(uv.x - 0.5) * 2.0;
    let width_mask = pow(max(1.0 - x_dist, 0.0), max(beam.params.w, 1.4));
    let top_fade = 1.0 - smoothstep(0.76, 1.0, uv.y);
    let bot_fade = smoothstep(0.0, 0.24, uv.y);
    let envelope = width_mask * top_fade * bot_fade;
    if envelope < 0.004 {
        discard;
    }

    // View-angle softening so ray cards fade smoothly when viewed edge-on (zero flat-plane artifact)
    let V = normalize(view.world_position.xyz - in.world_position.xyz);
    let N = normalize(in.world_normal);
    let facing = pow(clamp(abs(dot(N, V)), 0.0, 1.0), 0.72);
    if facing < 0.02 {
        discard;
    }

    // Subtle distance attenuation so camera never clips harshly through a bright card
    let cam_dist = length(view.world_position.xyz - in.world_position.xyz);
    let near_fade = smoothstep(2.5, 8.5, cam_dist);

    // Slow drifting atmospheric dust striations via 1 bilinear texture lookup
    let t = globals.time * beam.params.x + beam.params.z;
    let sc = beam.params.y;
    let n_uv = vec2<f32>(uv.x * sc * 0.42 + beam.params.z * 0.13, uv.y * sc * 0.16 + t * 0.055);
    let ns = textureSampleLevel(noise_tex, noise_sampler, n_uv, 0.0);
    let dust = 0.62 + 0.38 * (ns.r * 0.65 + ns.b * 0.35);

    let alpha = clamp(envelope * facing * near_fade * dust * intensity, 0.0, 1.0);
    if alpha < 0.003 {
        discard;
    }

    // Slightly hotter core near the upper apse arch, cooling gently toward the cobblestones
    let grad = mix(0.68, 1.25, uv.y);
    return vec4<f32>(beam.color.rgb * grad * alpha, alpha);
}
