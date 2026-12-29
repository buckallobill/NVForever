import package::{
    render::{
        forward_io::VertexOutput,
        mesh_functions::get_world_from_local,
        mesh_view_bindings::view,
        pbr_functions::calculate_tbn_mikktspace,
        pbr_types::PbrInput,
        view_transformations::{depth_ndc_to_view_z, frag_coord_to_ndc, position_ndc_to_world},
    },
    prepass::utils::prepass_depth,
};
import bevy_render::maths::project_onto;

@group(constants::MATERIAL_BIND_GROUP) @binding(200)
var<uniform> forward_decal_fade: ForwardDecalFade;

// NVForever decal front fade (forward.rs `front_fade_factor`): a surface in front of the
// decal's plane fades out over its own distance.
struct ForwardDecalFade {
    inv_depth_fade_factor: f32,
    inv_front_fade_factor: f32,
    // NVForever liquid decal (forward.rs `liquid_depth`): 0 for a plain decal.
    liquid_depth: f32,
}

struct ForwardDecalInformation {
    world_position: vec4<f32>,
    uv: vec2<f32>,
    alpha: f32,
    // NVForever liquid decal: height of the surface above the decal's plane.
    height: f32,
}

fn get_forward_decal_info(in: VertexOutput) -> ForwardDecalInformation {
    let world_from_local = get_world_from_local(in.instance_index);
    let scale = (world_from_local * vec4(1.0, 1.0, 1.0, 0.0)).xyz;
    let scaled_tangent = vec4(in.world_tangent.xyz / scale, in.world_tangent.w);

    if forward_decal_fade.liquid_depth > 0.0 {
        // The point of the surface itself, looked up straight above or below it on the plane.
        let ndc = vec3(frag_coord_to_ndc(in.position).xy, prepass_depth(in.position, 0u));
        let surface = position_ndc_to_world(ndc);
        let offset = surface - in.world_position.xyz;
        let height = dot(offset, in.world_normal);
        let flat_offset = offset - height * in.world_normal;
        let tbn = calculate_tbn_mikktspace(in.world_normal, scaled_tangent);
        let liquid_uv = in.uv + vec2(dot(flat_offset, tbn[0]), -dot(flat_offset, tbn[1]));
        let limit = forward_decal_fade.liquid_depth;
        let inside = all(liquid_uv >= vec2(0.0)) && all(liquid_uv <= vec2(1.0));
        // Too far down for the liquid to have filled, or standing out of it.
        let reach = (1.0 - smoothstep(limit, limit * 1.6, -height))
            * (1.0 - smoothstep(limit * 0.35, limit * 0.55, height));
        return ForwardDecalInformation(vec4(surface, 1.0), liquid_uv, select(0.0, reach, inside), height);
    }

    let V = normalize(view.world_position - in.world_position.xyz);

    // Transform V from fragment to camera in world space to tangent space.
    let TBN = calculate_tbn_mikktspace(in.world_normal, scaled_tangent);
    let T = TBN[0];
    let B = TBN[1];
    let N = TBN[2];
    let Vt = vec3(dot(V, T), dot(V, B), dot(V, N));

    let frag_depth = depth_ndc_to_view_z(in.position.z);
    let depth_pass_depth = depth_ndc_to_view_z(prepass_depth(in.position, 0u));
    let diff_depth = frag_depth - depth_pass_depth;
    let diff_depth_abs = abs(diff_depth);

    // Apply UV parallax
    let contact_on_decal = project_onto(V * diff_depth, in.world_normal);
    let normal_depth = length(contact_on_decal);
    let view_steepness = abs(Vt.z);
    let delta_uv = normal_depth * Vt.xy * vec2(1.0, -1.0) / view_steepness;
    let uv = in.uv + delta_uv;

    let world_position = vec4(in.world_position.xyz + V * diff_depth_abs, in.world_position.w);
    // The surface lies at the decal's fragment moved diff_depth away from the camera
    // (against V), so its height above the decal's plane along the normal is
    // -dot(V * diff_depth, N): negative behind the plane, positive in front of it.
    let in_front = dot(V * diff_depth, in.world_normal) < 0.0;
    let inv_fade = select(forward_decal_fade.inv_depth_fade_factor, forward_decal_fade.inv_front_fade_factor, in_front);
    let alpha = saturate(1.0 - (normal_depth * inv_fade));

    return ForwardDecalInformation(world_position, uv, alpha, 0.0);
}

// NVForever liquid decal: one flat, glossy level where it is deep, a thin film that follows
// the ground elsewhere. Light is absorbed on its way through, so depth darkens the colour.
fn apply_liquid(pbr_input: ptr<function, PbrInput>, info: ForwardDecalInformation) {
    // Taken outside the branch: derivatives need uniform control flow.
    let ground = cross(dpdy(info.world_position.xyz), dpdx(info.world_position.xyz));
    let limit = forward_decal_fade.liquid_depth;
    if limit <= 0.0 {
        return;
    }
    // The mask thins the liquid towards its rim, so it ends in a rounded edge.
    let mask = (*pbr_input).material.base_color.a;
    let level = limit * 0.22 * smoothstep(0.25, 1.0, mask);
    let depth = max(level - info.height, 0.0);
    let pooled = smoothstep(0.0, limit * 0.12, depth);

    var ground_normal = (*pbr_input).N;
    if dot(ground, ground) > 1e-12 {
        ground_normal = normalize(ground);
        ground_normal *= select(-1.0, 1.0, dot(ground_normal, (*pbr_input).V) >= 0.0);
    }
    let film_normal = normalize(mix((*pbr_input).N, ground_normal, 0.6));
    let normal = normalize(mix(film_normal, (*pbr_input).N, pooled));
    (*pbr_input).N = normal;
    (*pbr_input).clearcoat_N = normal;
    (*pbr_input).world_normal = normal;

    let through = exp(-depth * 3.2 / limit);
    let colour = (*pbr_input).material.base_color.rgb;
    (*pbr_input).material.base_color = vec4(
        colour * mix(0.3, 1.0, through),
        smoothstep(0.12, 0.5, mask) * mix(0.8, 0.985, pooled),
    );
    let gloss_roughness = (*pbr_input).material.perceptual_roughness;
    (*pbr_input).material.perceptual_roughness = mix(max(gloss_roughness, 0.34), gloss_roughness, pooled);
}
