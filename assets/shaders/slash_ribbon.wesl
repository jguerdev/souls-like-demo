import bevy_pbr::render::{
    forward_io::VertexOutput,
    mesh_view_bindings::globals,
};

struct SlashRibbonUniform {
    // rgb: razor-bright leading blade edge HDR color, a: overall brightness
    edge_color: vec4<f32>,
    // rgb: cooler/deeper trailing wake HDR color, a: erosion progress in [0, 1]
    trail_color: vec4<f32>,
    // x: noise frequency, y: scroll speed, z: edge sharpness, w: phase seed
    params: vec4<f32>,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(0)
var<uniform> slash: SlashRibbonUniform;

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

fn fbm(p_in: vec2<f32>) -> f32 {
    let n0 = value_noise(p_in);
    let p1 = p_in * 2.1 + vec2<f32>(7.3, -5.1);
    let n1 = value_noise(p1);
    let p2 = p1 * 2.1 + vec2<f32>(7.3, -5.1);
    let n2 = value_noise(p2);
    return n0 * 0.5 + n1 * 0.25 + n2 * 0.125;
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    // uv.x: 0 (trailing tail) -> 1 (leading tip along arc)
    // uv.y: 0 (inner wake) -> 1 (outer blade cutting edge)
    let uv = in.uv;
    let erosion = clamp(slash.trail_color.a, 0.0, 1.0);
    let low_edge = 0.12 + erosion * 0.56;

    // Velocity-tapered silhouette: narrows gracefully toward the trailing tail
    let arc_fade = smoothstep(0.0, 0.30, uv.x) * (1.0 - smoothstep(0.88, 1.0, uv.x));
    let tail_taper = mix(0.45, 1.0, smoothstep(0.0, 0.45, uv.x));
    let width_fade = smoothstep(1.0 - tail_taper, 0.42, uv.y) * (1.0 - smoothstep(0.94, 1.0, uv.y));
    let leading_edge = pow(clamp(uv.y, 0.0, 1.0), slash.params.z) * smoothstep(0.14, 0.88, uv.x);

    let env = arc_fade * width_fade;
    if env + leading_edge * 0.65 <= low_edge {
        discard;
    }

    let t = globals.time * slash.params.y + slash.params.w;
    let freq = slash.params.x;

    // Blade-air heat/slipstream distortion warping the trailing energy wake
    let heat_warp = (value_noise(vec2<f32>(uv.x * freq * 2.4 - t * 3.8, uv.y * freq * 1.5)) - 0.5) * 0.24;
    let warped_uv = vec2<f32>(uv.x * freq * 1.9 - t * 2.8 + heat_warp, uv.y * freq * 0.95 + 1.7 + heat_warp * 0.7);

    let streak = fbm(warped_uv);
    let fine = value_noise(vec2<f32>(uv.x * freq * 5.6 - t * 4.6, uv.y * freq * 2.6 + heat_warp * 1.6));

    // Crisp incandescent razor-thin core right on the blade cutting rim
    let razor_core = smoothstep(0.80, 0.96, uv.y) * smoothstep(0.28, 0.88, uv.x) * (1.0 - erosion * 0.72);
    let trail_field = (streak * 0.68 + fine * 0.32) * env;
    let eroded = smoothstep(low_edge, 0.60 + erosion * 0.36, trail_field + leading_edge * 0.58 + razor_core * 0.42);

    if eroded < 0.01 {
        discard;
    }

    let base_rgb = mix(slash.trail_color.rgb, slash.edge_color.rgb, clamp(leading_edge * 1.18 + fine * 0.24, 0.0, 1.0));
    let rgb = base_rgb + slash.edge_color.rgb * (razor_core * 0.85);
    let brightness = slash.edge_color.a * (1.0 - erosion * 0.62);

    return vec4<f32>(rgb * brightness * eroded, eroded);
}
