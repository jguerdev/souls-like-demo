import bevy_pbr::render::{
    forward_io::VertexOutput,
    mesh_view_bindings::{globals, view},
};

struct FogGateUniform {
    // rgb: cool spectral ash-silver base color, a: base opacity
    base_color: vec4<f32>,
    // rgb: luminous Fresnel / swirling crest HDR color, a: pulse intensity
    glow_color: vec4<f32>,
    // x: drift speed, y: swirl scale, z: fresnel power, w: edge softness
    params: vec4<f32>,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(0)
var<uniform> gate: FogGateUniform;

fn hash21(p: vec2<f32>) -> f32 {
    let p3 = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    let d = dot(p3, p3.yzx + vec3<f32>(33.33));
    return fract((p3.x + p3.y) * d);
}

fn value_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    return mix(
        mix(hash21(i), hash21(i + vec2<f32>(1.0, 0.0)), u.x),
        mix(hash21(i + vec2<f32>(0.0, 1.0)), hash21(i + vec2<f32>(1.0, 1.0)), u.x),
        u.y,
    );
}

fn fbm3(p_in: vec2<f32>) -> f32 {
    let rot = mat2x2<f32>(0.80, -0.60, 0.60, 0.80);
    let n0 = value_noise(p_in);
    let p1 = rot * p_in * 2.03 + vec2<f32>(11.7, -7.3);
    let n1 = value_noise(p1);
    let p2 = rot * p1 * 2.03 + vec2<f32>(11.7, -7.3);
    let n2 = value_noise(p2);
    return n0 * 0.5714286 + n1 * 0.2857143 + n2 * 0.1428571;
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let uv = in.uv;

    // Evaluate pointed gothic arch + border mask first so clipped corners skip all FBM ALU.
    let dx = abs(uv.x - 0.5) * 2.0;
    let arch_limit = mix(1.0, 0.05, smoothstep(0.54, 1.0, uv.y));
    let edge_x = 1.0 - smoothstep(arch_limit * 0.72, arch_limit, dx);
    let edge_bot = smoothstep(0.0, 0.08, uv.y);
    let edge_top = 1.0 - smoothstep(0.84, 1.0, uv.y);
    let portal_mask = edge_x * edge_bot * edge_top;
    if portal_mask < 0.005 {
        discard;
    }

    let t = globals.time * gate.params.x;
    let scale = gate.params.y;

    // Multi-octave counter-scrolling domain-warped curl/FBM spectral mist
    let p0 = uv * scale;
    let warp_a = fbm3(p0 + vec2<f32>(t * 0.24, -t * 0.36));
    let warp_b = fbm3(p0 * 1.45 + vec2<f32>(-t * 0.31, -t * 0.19) + vec2<f32>(warp_a * 1.6, -warp_a * 1.2));
    let mist_a = fbm3(p0 * 1.8 + vec2<f32>(warp_b * 1.9, -t * 0.45 + warp_a * 1.2));
    let mist_b = fbm3(p0 * 3.1 + vec2<f32>(-warp_a * 1.4, -t * 0.68 - warp_b * 1.1));

    let swirl = clamp(mist_a * 0.62 + mist_b * 0.38, 0.0, 1.0);
    let crest = smoothstep(0.46, 0.84, swirl);

    // Fresnel edge luminance for ghostly translucent depth
    let V = normalize(view.world_position.xyz - in.world_position.xyz);
    let N = normalize(in.world_normal);
    let fresnel = pow(1.0 - clamp(abs(dot(N, V)), 0.0, 1.0), gate.params.z);

    let alpha = clamp(
        portal_mask * gate.base_color.a * (0.45 + 0.68 * swirl + 0.45 * fresnel),
        0.0,
        0.92,
    );
    if alpha < 0.01 {
        discard;
    }

    let pulse = 0.88 + 0.14 * sin(globals.time * 1.5 + swirl * 3.0);
    let color = mix(gate.base_color.rgb, gate.glow_color.rgb, clamp(crest * 0.85 + fresnel * 0.65, 0.0, 1.0)) * pulse;

    return vec4<f32>(color * gate.glow_color.a, alpha);
}
