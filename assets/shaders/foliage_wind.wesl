// GPU wind-sway vertex + backlit subsurface fragment extension for dark-fantasy foliage
// (crevice grass, withered ferns, hanging ivy, damp moss) and tattered sanctuary banners.
// Compatible with Forward, Deferred G-buffer, Depth/Shadow Prepass, and TAA/FSR3 Motion Vectors.

import bevy_pbr::{
    render::{
        mesh_bindings::mesh,
        mesh_functions,
        pbr_functions::alpha_discard,
        pbr_fragment::pbr_input_from_standard_material,
        view_transformations::position_world_to_clip,
    },
    decal::clustered::apply_decals,
};

@if(PREPASS_PIPELINE)
import bevy_pbr::prepass::io::{Vertex, VertexOutput, decompress_vertex};
@if(PREPASS_PIPELINE && DEFERRED_PREPASS)
import bevy_pbr::{
    prepass::io::FragmentOutput,
    deferred::functions::deferred_output,
};
@if(PREPASS_PIPELINE)
import bevy_render::globals::Globals;

@if(!PREPASS_PIPELINE)
import bevy_pbr::render::{
    forward_io::{Vertex, VertexOutput, FragmentOutput, decompress_vertex},
    mesh_view_bindings::globals,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
};

@if(VISIBILITY_RANGE_DITHER)
import bevy_pbr::render::pbr_functions::visibility_range_dither;

@if(PREPASS_PIPELINE)
@group(0) @binding(1) var<uniform> prepass_globals: Globals;

struct FoliageWindUniform {
    // x: sway_amplitude_m, y: wind_speed, z: spatial_freq, w: flutter_amp
    wind_params: vec4<f32>,
    // xyz: world wind direction (normalized), w: translucency_strength
    wind_dir_and_sss: vec4<f32>,
    // rgb: warm backlit subsurface tint (dusk sun), a: tip_color_variation
    sss_tint: vec4<f32>,
    // xyz: normalized dusk sun direction for backlit translucency, w: is_banner (0=foliage, 1=banner)
    sun_dir_and_mode: vec4<f32>,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var<uniform> wind_ext: FoliageWindUniform;

fn eval_wind_offset(world_pos: vec3<f32>, uv: vec2<f32>, t: f32) -> vec3<f32> {
    let amp = wind_ext.wind_params.x;
    if amp <= 0.0001 {
        return vec3<f32>(0.0);
    }
    let speed = wind_ext.wind_params.y;
    let freq = wind_ext.wind_params.z;
    let flutter = wind_ext.wind_params.w;
    let wind_dir = wind_ext.wind_dir_and_sss.xyz;
    let cross_dir = vec3<f32>(-wind_dir.z, 0.0, wind_dir.x);

    // uv.y = 0 at root/rod anchor, uv.y = 1 at free blade tip / banner bottom hem
    let flex = pow(clamp(uv.y, 0.0, 1.0), 1.55);
    let phase = dot(world_pos.xz, wind_dir.xz) * freq + world_pos.y * 0.45;
    let gust = sin(t * speed + phase) * 0.65 + sin(t * speed * 1.93 + phase * 1.7 + 1.3) * 0.35;
    let micro = sin(t * speed * 3.7 + world_pos.x * 3.4 - world_pos.z * 2.9 + uv.x * 5.0) * flutter;

    let is_banner = wind_ext.sun_dir_and_mode.w;
    if is_banner > 0.5 {
        // Traveling vertical cloth billow wave running down the banner hem
        let billow = sin(t * speed * 1.65 - uv.y * 5.2 + phase) * 0.72
            + cos(t * speed * 2.8 - uv.y * 8.4 + uv.x * 3.1) * 0.28;
        let lat = (billow * amp + micro * 0.5) * flex;
        return wind_dir * lat + cross_dir * (micro * 0.35 * flex);
    }

    let push = (gust * amp + micro) * flex;
    let sway_side = cos(t * speed * 1.3 + phase * 1.3) * amp * 0.32 * flex;
    // Slight downward arc when bending so blades preserve length instead of stretching
    let dip = -abs(push) * 0.16 * flex;
    return wind_dir * push + cross_dir * sway_side + vec3<f32>(0.0, dip, 0.0);
}

@vertex
fn vertex(vertex_no_morph: Vertex) -> VertexOutput {
    var out: VertexOutput;
    let vertex = decompress_vertex(vertex_no_morph, vertex_no_morph.instance_index);
    let world_from_local = mesh_functions::get_world_from_local(vertex_no_morph.instance_index);

@if(VERTEX_UVS_A)
    let uv_a = vertex.uv;
@else
    let uv_a = vec2<f32>(0.5, 0.0);

@if(PREPASS_PIPELINE)
    let cur_time = prepass_globals.time;
@else
    let cur_time = globals.time;

    var world_pos = mesh_functions::mesh_position_local_to_world(
        world_from_local,
        vec4<f32>(vertex.position, 1.0),
    );
    let disp = eval_wind_offset(world_pos.xyz, uv_a, cur_time);
    world_pos = vec4<f32>(world_pos.xyz + disp, world_pos.w);

    out.world_position = world_pos;
    out.position = position_world_to_clip(out.world_position.xyz);

@if(PREPASS_PIPELINE && UNCLIPPED_DEPTH_ORTHO_EMULATION) {
    out.unclipped_depth = out.position.z;
    out.position.z = min(out.position.z, 1.0);
}

@if(VERTEX_UVS_A)
    out.uv = vertex.uv;
@if(VERTEX_UVS_B)
    out.uv_b = vertex.uv_b;

@if(PREPASS_PIPELINE) {
@if(NORMAL_PREPASS_OR_DEFERRED_PREPASS) {
@if(VERTEX_NORMALS)
    out.world_normal = mesh_functions::mesh_normal_local_to_world(
        vertex.normal,
        vertex_no_morph.instance_index,
    );
@if(VERTEX_TANGENTS)
    out.world_tangent = mesh_functions::mesh_tangent_local_to_world(
        world_from_local,
        vertex.tangent,
        vertex_no_morph.instance_index,
    );
}
@if(MOTION_VECTOR_PREPASS) {
    let prev_model = mesh_functions::get_previous_world_from_local(vertex_no_morph.instance_index);
    let prev_base = mesh_functions::mesh_position_local_to_world(
        prev_model,
        vec4<f32>(vertex.position, 1.0),
    );
    let prev_time = prepass_globals.time - prepass_globals.delta_time;
    let prev_disp = eval_wind_offset(prev_base.xyz, uv_a, prev_time);
    out.previous_world_position = vec4<f32>(prev_base.xyz + prev_disp, prev_base.w);
}
}

@if(!PREPASS_PIPELINE) {
@if(VERTEX_NORMALS)
    out.world_normal = mesh_functions::mesh_normal_local_to_world(
        vertex.normal,
        vertex_no_morph.instance_index,
    );
@if(VERTEX_TANGENTS)
    out.world_tangent = mesh_functions::mesh_tangent_local_to_world(
        world_from_local,
        vertex.tangent,
        vertex_no_morph.instance_index,
    );
}

@if(VERTEX_COLORS)
    out.color = vertex.color;

@if(VERTEX_OUTPUT_INSTANCE_INDEX)
    out.instance_index = vertex_no_morph.instance_index;

@if(VISIBILITY_RANGE_DITHER)
    out.visibility_range_dither = mesh_functions::get_visibility_range_dither_level(
        vertex_no_morph.instance_index,
        world_from_local[3],
    );

    return out;
}

@if(!PREPASS_PIPELINE || DEFERRED_PREPASS)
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

    let wp = pbr_input.world_position.xyz;
    let is_banner = wind_ext.sun_dir_and_mode.w;

    // World-space organic tint & root-to-tip shading variation
    let patch_wave = sin(wp.x * 0.43 + wp.z * 0.37) * 0.5 + 0.5;
    if is_banner < 0.5 {
        let tip_t = clamp(in.uv.y, 0.0, 1.0);
        // Dark mossy root grounding -> weathered olive-slate blade tips
        let root_ao = mix(0.32, 0.92, smoothstep(0.0, 0.72, tip_t));
        let dried_tint = mix(vec3<f32>(0.74, 0.86, 0.68), vec3<f32>(0.96, 0.82, 0.58), patch_wave * wind_ext.sss_tint.a);
        pbr_input.material.base_color = vec4<f32>(
            pbr_input.material.base_color.rgb * root_ao * dried_tint,
            pbr_input.material.base_color.a,
        );
    } else {
        // Subtle weathered grime toward the bottom tattered hem of sanctuary banners
        let grime = smoothstep(0.55, 1.0, in.uv.y) * 0.34;
        pbr_input.material.base_color = vec4<f32>(
            pbr_input.material.base_color.rgb * (1.0 - grime),
            pbr_input.material.base_color.a,
        );
    }

    // Subtle backlit subsurface rim only when looking toward the low dusk sun (never glowing in shadow)
    let sss_strength = wind_ext.wind_dir_and_sss.w;
    if sss_strength > 0.001 {
        let sun_dir = normalize(wind_ext.sun_dir_and_mode.xyz);
        let back_lit = pow(clamp(dot(-pbr_input.V, sun_dir), 0.0, 1.0), 4.0);
        let thin_mask = mix(0.20, 1.0, clamp(in.uv.y, 0.0, 1.0));
        let sss = wind_ext.sss_tint.rgb * back_lit * thin_mask * sss_strength;
        pbr_input.material.emissive = vec4<f32>(
            pbr_input.material.emissive.rgb + sss,
            pbr_input.material.emissive.a,
        );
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
