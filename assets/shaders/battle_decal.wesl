import bevy_pbr::render::forward_io::VertexOutput;

struct BattleDecalUniform {
    // rgb: primary decal color (dark basalt crack / charred soot / arterial blood), a: opacity
    color_primary: vec4<f32>,
    // rgb: secondary accent (glowing molten ember / wet specular crimson rim), a: ember_glow
    color_secondary: vec4<f32>,
    // x: kind (0 = slam crack, 1 = ember scorch, 2 = blood splatter), y: fade [0..1], z: seed, w: radial_scale
    params: vec4<f32>,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(0)
var<uniform> decal: BattleDecalUniform;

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

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let fade = decal.params.y;
    if fade <= 0.005 {
        discard;
    }

    let c = (in.uv - vec2<f32>(0.5, 0.5)) * 2.0;
    let r = length(c);
    if r >= 0.99 {
        discard;
    }

    let seed = decal.params.z;
    let kind = decal.params.x;
    let ang = atan2(c.y, c.x);

    var alpha = 0.0;
    var rgb = decal.color_primary.rgb;

    if kind < 0.5 {
        // 0: Heavy weapon slam stone-shatter crack crater
        let n1 = value_noise(c * 4.2 + vec2<f32>(seed, -seed * 0.7));
        let n2 = value_noise(c * 9.5 + vec2<f32>(-seed * 1.3, seed * 0.5));
        let spoke_wave = abs(sin(ang * 5.0 + seed * 3.1 + (n1 - 0.5) * 2.2));
        let crack_line = (1.0 - smoothstep(0.0, 0.16 + 0.08 * n2, spoke_wave)) * (1.0 - smoothstep(0.18, 0.92, r));
        let center_pit = (1.0 - smoothstep(0.12, 0.52 + n1 * 0.16, r)) * 0.78;
        let dust_ring = (1.0 - smoothstep(0.45, 0.92, r)) * n1 * 0.35;
        alpha = clamp((crack_line * 0.92 + center_pit + dust_ring) * decal.color_primary.a, 0.0, 0.92);
        let rim = smoothstep(0.45, 0.85, crack_line) * decal.color_secondary.a;
        rgb = mix(decal.color_primary.rgb, decal.color_secondary.rgb, rim);
    } else if kind < 1.5 {
        // 1: Fiery Phase 2/3 charred scorch mark with cooling ember veins
        let n1 = value_noise(c * 3.6 + vec2<f32>(seed, seed * 0.6));
        let n2 = value_noise(c * 8.4 + vec2<f32>(-seed, seed * 1.4));
        let charred = 1.0 - smoothstep(0.22, 0.88 + (n1 - 0.5) * 0.25, r);
        let ember_veins = smoothstep(0.56, 0.84, n2) * (1.0 - smoothstep(0.08, 0.68, r)) * decal.color_secondary.a;
        alpha = clamp(charred * decal.color_primary.a, 0.0, 0.90);
        rgb = mix(decal.color_primary.rgb, decal.color_secondary.rgb, clamp(ember_veins, 0.0, 1.0));
    } else {
        // 2: Organic ragged arterial blood splatter with peripheral droplets
        let n1 = value_noise(c * 3.8 + vec2<f32>(seed * 1.7, -seed));
        let n2 = value_noise(c * 9.2 + vec2<f32>(seed * 0.4, seed * 2.1));
        let lobes = 0.52 + 0.24 * sin(ang * 4.0 + seed) + 0.18 * (n1 - 0.5);
        let main_pool = 1.0 - smoothstep(lobes - 0.14, lobes + 0.08, r);
        let droplets = smoothstep(0.68, 0.86, n2) * (1.0 - smoothstep(0.35, 0.92, r)) * 0.85;
        alpha = clamp((main_pool + droplets) * decal.color_primary.a, 0.0, 0.88);
        let wet_sheen = smoothstep(0.30, 0.72, n1) * main_pool * 0.45;
        rgb = mix(decal.color_primary.rgb, decal.color_secondary.rgb, wet_sheen);
    }

    let final_alpha = alpha * fade;
    if final_alpha < 0.01 {
        discard;
    }
    return vec4<f32>(rgb, final_alpha);
}
