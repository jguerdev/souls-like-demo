// GPU-animated, camera-billboarded batched ambient weather particle shader.
// Renders all Ambient Ash, Brazier Embers, Dusk Drizzle, and Ground Mist particles in 4 total
// static draw calls with zero per-frame CPU transform updates or ECS extraction churn.

import bevy_pbr::render::{
    forward_io::{Vertex, VertexOutput, decompress_vertex},
    mesh_view_bindings::{globals, view},
    view_transformations::position_world_to_clip,
};

struct AmbientParticleUniform {
    // rgb: linear emissive/mist color, a: peak opacity
    color: vec4<f32>,
    // x: mode (0=Ash, 1=Ember, 2=Drizzle, 3=Mist)
    // y: max_detail_tier (particles with vertex.color.r > y collapse to zero area)
    // z: noise_amount (0=clean radial mote, 1=wispy mist)
    // w: noise_scale / drift_speed
    params: vec4<f32>,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(0)
var<uniform> particle: AmbientParticleUniform;

@group(constants::MATERIAL_BIND_GROUP) @binding(1)
var noise_tex: texture_2d<f32>;

@group(constants::MATERIAL_BIND_GROUP) @binding(2)
var noise_sampler: sampler;

@vertex
fn vertex(vertex_no_morph: Vertex) -> VertexOutput {
    var out: VertexOutput;
    let v = decompress_vertex(vertex_no_morph, vertex_no_morph.instance_index);

    let anchor = v.position;
    let p_speed = v.normal.x;
    let p_range = v.normal.y;
    let p_phase = v.normal.z;

@if(VERTEX_UVS_A)
    let uv = v.uv;
@else
    let uv = vec2<f32>(0.5, 0.5);

@if(VERTEX_UVS_B)
    let half_size = v.uv_b;
@else
    let half_size = vec2<f32>(0.04, 0.04);

@if(VERTEX_COLORS)
    let p_meta = v.color;
@else
    let p_meta = vec4<f32>(0.0, 0.0, 0.0, 1.0);

    let detail_tier = p_meta.x;
    let aux0 = p_meta.y;
    let aux1 = p_meta.z;
    let base_scale = p_meta.w;

    let mode = particle.params.x;
    let max_tier = particle.params.y;

    // GPU-cull particles above the active GraphicsQuality tier by collapsing quad area to 0
    if detail_tier > max_tier + 0.01 {
        out.world_position = vec4<f32>(anchor, 1.0);
        out.position = vec4<f32>(2.0, 2.0, 2.0, 1.0);
@if(VERTEX_UVS_A)
        out.uv = uv;
@if(VERTEX_COLORS)
        out.color = vec4<f32>(0.0);
        return out;
    }

    let t = globals.time;
    let corner = (uv - vec2<f32>(0.5, 0.5)) * 2.0;

    let cam_right = normalize(view.world_from_view[0].xyz);
    let cam_up = normalize(view.world_from_view[1].xyz);

    var center = anchor;
    var right_axis = cam_right;
    var up_axis = cam_up;
    var scale = base_scale;

    if mode < 0.5 {
        // 0: Ambient Ash — continuous downward drift + sinusoidal horizontal sway + Z-spin
        let span = 11.45;
        let fall = (aux0 - t * p_speed) % span;
        let y_pos = select(fall + span, fall, fall >= 0.0) + 0.05;
        center = vec3<f32>(
            anchor.x + sin(t * 0.7 + p_phase) * p_range,
            y_pos,
            anchor.z + cos(t * 0.55 + p_phase * 1.3) * p_range,
        );
        let spin = t * 0.9 + p_phase;
        let cs = cos(spin);
        let sn = sin(spin);
        right_axis = cam_right * cs + cam_up * sn;
        up_axis = -cam_right * sn + cam_up * cs;
    } else if mode < 1.5 {
        // 1: Brazier Embers — rising thermal spiral tapering off near max_height
        let max_h = max(p_range, 0.5);
        let cycle = (t * p_speed + p_phase) % max_h;
        let frac = clamp(cycle / max_h, 0.0, 1.0);
        let swirl = t * 1.8 + p_phase;
        let rad = aux0 * (0.4 + 1.2 * frac);
        center = vec3<f32>(
            anchor.x + cos(swirl) * rad + frac * 0.45,
            anchor.y + cycle,
            anchor.z + sin(swirl) * rad + frac * 0.30,
        );
        scale = max(pow(1.0 - frac, 0.8) * 1.02 * base_scale, 0.05);
    } else if mode < 2.5 {
        // 2: Dusk Drizzle Streaks — diagonal wind-driven fall, Y-billboarded & slanted
        let span = 12.0;
        let cycle_t = (t + p_phase) % (span / max(p_speed, 0.5));
        let drop = cycle_t * p_speed;
        center = vec3<f32>(
            anchor.x + aux0 * cycle_t,
            12.2 - drop,
            anchor.z + aux1 * cycle_t,
        );
        let to_cam = vec3<f32>(view.world_position.x - center.x, 0.0, view.world_position.z - center.z);
        let fwd_len = max(length(to_cam), 0.001);
        let y_right = normalize(vec3<f32>(to_cam.z / fwd_len, 0.0, -to_cam.x / fwd_len));
        // Slant -0.22 rad along wind
        let cs = 0.975897;
        let sn = -0.218230;
        right_axis = y_right * cs + vec3<f32>(0.0, 1.0, 0.0) * sn;
        up_axis = -y_right * sn + vec3<f32>(0.0, 1.0, 0.0) * cs;
    } else {
        // 3: Ground Mist — slow outer-ring orbital drift, gentle vertical bob, Y-billboarded
        let angle = aux0 + t * p_speed;
        let orbit_r = aux1;
        center = vec3<f32>(
            sin(angle) * orbit_r,
            anchor.y + sin(t * 0.45 + p_phase) * 0.14,
            cos(angle) * orbit_r,
        );
        let to_cam = vec3<f32>(view.world_position.x - center.x, 0.0, view.world_position.z - center.z);
        let fwd_len = max(length(to_cam), 0.001);
        right_axis = normalize(vec3<f32>(to_cam.z / fwd_len, 0.0, -to_cam.x / fwd_len));
        up_axis = vec3<f32>(0.0, 1.0, 0.0);
    }

    let world_pos = center
        + right_axis * (corner.x * half_size.x * scale)
        + up_axis * (corner.y * half_size.y * scale);

    out.world_position = vec4<f32>(world_pos, 1.0);
    out.position = position_world_to_clip(world_pos);
@if(VERTEX_UVS_A)
    out.uv = uv;
@if(VERTEX_COLORS)
    out.color = vec4<f32>(p_phase, 0.0, 0.0, 1.0);
    return out;
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let centered = (in.uv - vec2<f32>(0.5, 0.5)) * 2.0;
    let r2 = dot(centered, centered);
    if r2 >= 1.0 {
        discard;
    }

    let radial = pow(1.0 - r2, 1.9);
    let max_alpha = radial * particle.color.a;
    if max_alpha < 0.005 {
        discard;
    }

    let noise_amt = particle.params.z;
    var wisp = 1.0;
    if noise_amt > 0.01 {
@if(VERTEX_COLORS)
        let phase = in.color.r;
@else
        let phase = 0.0;
        let t = globals.time * 0.38 + phase;
        let n_scale = max(particle.params.w, 1.0);
        let sample_uv = in.uv * (n_scale * 0.22) + vec2<f32>(t * 0.055, -t * 0.032);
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
