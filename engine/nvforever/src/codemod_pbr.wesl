// Code Mods 0.3.1 extended PBR fragment shader (codemod_gltf.rs, A1).
//
// Delegates base material setup, alpha discard, lighting, and post-lighting
// processing to Bevy's StandardMaterial pipeline while supporting:
// - independent per-slot KHR_texture_transform affine matrices and UV channels
// - normalTexture.scale
// - occlusionTexture.strength

import bevy_pbr::{
    render::pbr_fragment::pbr_input_from_standard_material,
    render::pbr_functions,
    render::pbr_functions::{alpha_discard, winding_corrected_front_facing},
    render::pbr_bindings,
    render::pbr_types,
    render::mesh_bindings::mesh,
    render::mesh_view_bindings::view,
};
@if(PREPASS_PIPELINE) import bevy_pbr::{
    prepass::io::{VertexOutput, FragmentOutput},
    pbr_deferred_functions::deferred_output,
};
@else import bevy_pbr::{
    render::forward_io::{VertexOutput, FragmentOutput},
    render::pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    render::pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
};
import bevy_render::bindless::{bindless_samplers_filtering, bindless_textures_2d};
@if(VISIBILITY_RANGE_DITHER) import bevy_pbr::render::pbr_functions::visibility_range_dither;
@if(BINDLESS) import bevy_pbr::render::pbr_bindings::material_indices;
@if(SCREEN_SPACE_AMBIENT_OCCLUSION && !PREPASS_PIPELINE) import bevy_pbr::render::mesh_view_bindings::screen_space_ambient_occlusion_texture;
@if(SCREEN_SPACE_AMBIENT_OCCLUSION && !PREPASS_PIPELINE) import bevy_pbr::ssao::utils::ssao_multibounce;
// NVForever surface buffer, the general writer's encoding (#8634).
@if(NVF_SURFACE_BUFFER && !PREPASS_PIPELINE) import nvf_assets::surface_buffer::{nvf_surface_0, nvf_surface_1, MARK_NONE, KIND_SOLID};

@if(NVF_CODEMOD_DUST && DEPTH_PREPASS && !PREPASS_PIPELINE) import bevy_pbr::{
    prepass::utils::prepass_depth,
    render::view_transformations::depth_ndc_to_view_z,
};
@if(NVF_CODEMOD_DUST && SHADE_LIGHT && !PREPASS_PIPELINE) import bevy_pbr::{
    render::pbr_types::PbrInput,
    render::mesh_view_bindings::lights,
    render::mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT,
    render::shadows::fetch_directional_shadow,
};
@if(NVF_SURFACE) import nvforever::codemod_surface;

struct CodemodPbrUniform {
    // Each slot packs affine columns + translation + channel:
    // uv0 = (c0.x, c0.y, c1.x, c1.y)
    // uv1 = (tx, ty, uv_channel (0.0 or 1.0), 0.0)
    normal_uv0: vec4<f32>,
    normal_uv1: vec4<f32>,
    mr_uv0: vec4<f32>,
    mr_uv1: vec4<f32>,
    occlusion_uv0: vec4<f32>,
    occlusion_uv1: vec4<f32>,
    emissive_uv0: vec4<f32>,
    emissive_uv1: vec4<f32>,
    // x = normal_scale, y = occlusion_strength, z = bitflags, w = dust fade distance
    // bit 0 (1): normal custom uv / scale
    // bit 1 (2): mr custom uv
    // bit 2 (4): occlusion custom uv / strength
    // bit 3 (8): emissive custom uv
    scalars: vec4<f32>,
    // Vehicle paint shader uniform: xyz = sRGB 0..255 paint color, w > 0.5 when painted (0.0 = off).
    paint: vec4<f32>,
    // Dust only: xyz = the middle of the whole puff in the world.
    dust_middle: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> codemod_pbr: CodemodPbrUniform;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var paint_kw_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var paint_kw_sampler: sampler;

fn srgb_to_linear_channel(u: f32) -> f32 {
    let c = clamp(u, 0.0, 1.0);
    if c <= 0.04045 {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

fn srgb_to_linear_vec3(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        srgb_to_linear_channel(c.x),
        srgb_to_linear_channel(c.y),
        srgb_to_linear_channel(c.z),
    );
}

@if(NVF_SURFACE_INK)
fn linear_to_srgb_vec3(c: vec3<f32>) -> vec3<f32> {
    let high = 1.055 * pow(max(c, vec3<f32>(0.0031308)), vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(high, c * 12.92, c <= vec3<f32>(0.0031308));
}

fn select_raw_uv(in: VertexOutput, channel: f32) -> vec2<f32> {
@if(VERTEX_UVS && VERTEX_UVS_B)
    if channel >= 0.5 {
        return in.uv_b;
    }
@if(VERTEX_UVS && VERTEX_UVS_A)
    return in.uv;
@else
    return vec2<f32>(0.0, 0.0);
}

fn transform_slot_uv(in: VertexOutput, uv0: vec4<f32>, uv1: vec4<f32>) -> vec2<f32> {
    let raw = select_raw_uv(in, uv1.z);
    return vec2<f32>(
        uv0.x * raw.x + uv0.z * raw.y + uv1.x,
        uv0.y * raw.x + uv0.w * raw.y + uv1.y,
    );
}

// A puff has no solid surface for a shadow's edge to lie on: the sun's shadow, looked up once at
// its middle, holds for all of its slices, through the override the first-person arms use
// (nvf_assets nif_material.wesl `apply_shade_light`). The sun is the brightest light with shadows.
@if(NVF_CODEMOD_DUST && SHADE_LIGHT && !PREPASS_PIPELINE)
fn shade_of_puff(in: PbrInput) -> PbrInput {
    let none = lights.n_directional_lights;
    var sun = none;
    var sun_amount = 0.0;
    for (var i = 0u; i < none; i += 1u) {
        if (lights.directional_lights[i].flags & DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) == 0u {
            continue;
        }
        let colour = lights.directional_lights[i].color.rgb;
        let amount = max(colour.r, max(colour.g, colour.b));
        if sun == none || amount > sun_amount {
            sun = i;
            sun_amount = amount;
        }
    }
    if sun == none {
        return in;
    }
    let middle = vec4(codemod_pbr.dust_middle.xyz, 1.0);
    // As in apply_pbr_lighting.
    let view_z = dot(vec4(
        view.view_from_world[0].z,
        view.view_from_world[1].z,
        view.view_from_world[2].z,
        view.view_from_world[3].z
    ), middle);
    // The filter turns its samples by the pixel, and with a temporal one by the frame too: only
    // then has the grain to differ over the puff, or all of it would pulse.
    @if(TEMPORAL_JITTER || SHADOW_FILTER_METHOD_TEMPORAL)
    let grain = in.frag_coord.xy;
    @else
    let grain = vec2<f32>(0.5);
    var out = in;
    out.nvf_shade_sun = sun;
    out.nvf_shade_aux = sun;
    out.nvf_shade_shadow = fetch_directional_shadow(sun, middle, vec3<f32>(0.0, 1.0, 0.0), view_z, grain);
    return out;
}

@fragment
fn fragment(
    in: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
@if(VISIBILITY_RANGE_DITHER) {
    visibility_range_dither(in.position, in.visibility_range_dither);
}
    var pbr_input = pbr_input_from_standard_material(in, is_front);
@if(BINDLESS)
    let slot = mesh[in.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let flags = pbr_input.material.flags;
    let double_sided = (flags & pbr_types::STANDARD_MATERIAL_FLAGS_DOUBLE_SIDED_BIT) != 0u;
    let is_logically_front = winding_corrected_front_facing(pbr_input.flags, is_front);
    let extra_flags = u32(codemod_pbr.scalars.z + 0.5);
    let mip_bias = view.mip_bias;

// A painted mark (surface_draw/marks.rs): its place in the picture and its strength come in the
// vertex colour, each with 1 added, and the picture is the paint where the part has any.
@if(NVF_SURFACE_INK)
    let ink_uv = in.color.xy - 1.0;
@if(NVF_SURFACE_INK)
    var ink = codemod_surface::sample_ink(ink_uv);
@if(NVF_SURFACE_INK)
    var ink_in_paint = false;
@if(NVF_SURFACE_INK) {
    ink.a *= in.color.z - 1.0;
    if any(ink_uv < vec2<f32>(0.0)) || any(ink_uv > vec2<f32>(1.0)) || ink.a < 1.0 / 255.0 {
        discard;
    }
    pbr_input.material.base_color = vec4<f32>(pbr_input.material.base_color.rgb / in.color.rgb, pbr_input.material.base_color.a);
}

@if(VERTEX_UVS) {
    // Vehicle paint pass: sRGB-space recolor with color-independent wear/rust/steel (K) and paint weight (W).
    // Off (paint.w <= 0.5) leaves base_color bit-for-bit untouched.
    if codemod_pbr.paint.w > 0.5
        && (flags & pbr_types::STANDARD_MATERIAL_FLAGS_METALLIC_ROUGHNESS_TEXTURE_BIT) != 0u
    {
        @if(BINDLESS)
        let std_mat = pbr_bindings::material_array[material_indices[slot].material];
        @else
        let std_mat = pbr_bindings::material;
        let raw_paint_uv = select_raw_uv(in, 0.0);
        let paint_uv = (std_mat.uv_transform * vec3<f32>(raw_paint_uv, 1.0)).xy;
        let kw = textureSampleBias(paint_kw_texture, paint_kw_sampler, paint_uv, mip_bias);
        @if(BINDLESS)
        let mr_tex = bindless_textures_2d[material_indices[slot].metallic_roughness_texture];
        @else
        let mr_tex = pbr_bindings::metallic_roughness_texture;
        @if(BINDLESS)
        let mr_smp = bindless_samplers_filtering[material_indices[slot].metallic_roughness_sampler];
        @else
        let mr_smp = pbr_bindings::metallic_roughness_sampler;
        let shade = textureSampleBias(mr_tex, mr_smp, paint_uv, mip_bias).a * 1.45;
        @if(NVF_SURFACE_INK)
        let paint_color = linear_to_srgb_vec3(ink.rgb) * 255.0;
        @if(NVF_SURFACE_INK)
        ink_in_paint = true;
        @if(NVF_SURFACE_INK)
        let tinted = clamp(shade * paint_color, vec3<f32>(0.0), vec3<f32>(255.0));
        @else
        let tinted = clamp(shade * codemod_pbr.paint.xyz, vec3<f32>(0.0), vec3<f32>(255.0));
        let srgb255 = clamp(kw.rgb * 255.0 + kw.a * tinted, vec3<f32>(0.0), vec3<f32>(255.0));
        let painted_lin = srgb_to_linear_vec3(srgb255 / 255.0);
        pbr_input.material.base_color = vec4<f32>(painted_lin * std_mat.base_color.rgb, 1.0);
    }

    // Emissive custom UV transform
    if (extra_flags & 8u) != 0u
        && (flags & pbr_types::STANDARD_MATERIAL_FLAGS_EMISSIVE_TEXTURE_BIT) != 0u
    {
        @if(BINDLESS)
        var emissive = pbr_bindings::material_array[material_indices[slot].material].emissive;
        @else
        var emissive = pbr_bindings::material.emissive;
        @if(BINDLESS)
        let tex = bindless_textures_2d[material_indices[slot].emissive_texture];
        @else
        let tex = pbr_bindings::emissive_texture;
        @if(BINDLESS)
        let smp = bindless_samplers_filtering[material_indices[slot].emissive_sampler];
        @else
        let smp = pbr_bindings::emissive_sampler;
        let coords = transform_slot_uv(in, codemod_pbr.emissive_uv0, codemod_pbr.emissive_uv1);
        let sample_rgb = textureSampleBias(tex, smp, coords, mip_bias).rgb;
        pbr_input.material.emissive = vec4<f32>(emissive.rgb * sample_rgb, emissive.a);
    }

    // Metallic/Roughness custom UV transform
    if (extra_flags & 2u) != 0u
        && (flags & pbr_types::STANDARD_MATERIAL_FLAGS_METALLIC_ROUGHNESS_TEXTURE_BIT) != 0u
    {
        @if(BINDLESS)
        var metallic = pbr_bindings::material_array[material_indices[slot].material].metallic;
        @else
        var metallic = pbr_bindings::material.metallic;
        @if(BINDLESS)
        var roughness = pbr_bindings::material_array[material_indices[slot].material].perceptual_roughness;
        @else
        var roughness = pbr_bindings::material.perceptual_roughness;
        @if(BINDLESS)
        let tex = bindless_textures_2d[material_indices[slot].metallic_roughness_texture];
        @else
        let tex = pbr_bindings::metallic_roughness_texture;
        @if(BINDLESS)
        let smp = bindless_samplers_filtering[material_indices[slot].metallic_roughness_sampler];
        @else
        let smp = pbr_bindings::metallic_roughness_sampler;
        let coords = transform_slot_uv(in, codemod_pbr.mr_uv0, codemod_pbr.mr_uv1);
        let mr = textureSampleBias(tex, smp, coords, mip_bias);
        pbr_input.material.perceptual_roughness = roughness * mr.g;
        pbr_input.material.metallic = metallic * mr.b;
    }

    // Occlusion custom UV transform and/or occlusion_strength
    if (extra_flags & 4u) != 0u
        && (flags & pbr_types::STANDARD_MATERIAL_FLAGS_OCCLUSION_TEXTURE_BIT) != 0u
    {
        @if(BINDLESS)
        let tex = bindless_textures_2d[material_indices[slot].occlusion_texture];
        @else
        let tex = pbr_bindings::occlusion_texture;
        @if(BINDLESS)
        let smp = bindless_samplers_filtering[material_indices[slot].occlusion_sampler];
        @else
        let smp = pbr_bindings::occlusion_sampler;
        let coords = transform_slot_uv(in, codemod_pbr.occlusion_uv0, codemod_pbr.occlusion_uv1);
        let raw_occ = textureSampleBias(tex, smp, coords, mip_bias).r;
        let scaled_occ = mix(1.0, raw_occ, codemod_pbr.scalars.y);
        var diffuse_occ = vec3<f32>(scaled_occ);
@if(SCREEN_SPACE_AMBIENT_OCCLUSION && !PREPASS_PIPELINE) {
        let ssao_tex_pos = vec2<i32>(in.position.xy - view.viewport.xy);
        let ssao = textureLoad(screen_space_ambient_occlusion_texture, ssao_tex_pos, 0i).r;
        let ssao_mb = ssao_multibounce(ssao, pbr_input.material.base_color.rgb);
        diffuse_occ = min(diffuse_occ, ssao_mb);
}
        pbr_input.diffuse_occlusion = diffuse_occ;
    }
}

@if(NVF_SURFACE)
    var surface_look: codemod_surface::Look;
@if(NVF_SURFACE) {
    var surface_pixel: codemod_surface::Pixel;
    @if(VERTEX_UVS_A)
    surface_pixel.uv = in.uv;
    @if(VERTEX_UVS_B)
    surface_pixel.uv_b = in.uv_b;
    @if(NVF_REST_POSE)
    surface_pixel.mesh_position = in.nvf_mesh_position;
    @if(NVF_REST_POSE)
    surface_pixel.mesh_normal = in.nvf_mesh_normal;
    @if(NVF_SURFACE_INK)
    surface_pixel.ink = vec4<f32>(ink.rgb, select(1.0, 0.0, ink_in_paint));
    surface_look.color = pbr_input.material.base_color.rgb;
    surface_look.roughness = pbr_input.material.perceptual_roughness;
    surface_look.metallic = pbr_input.material.metallic;
    surface_look = codemod_surface::apply(surface_look, surface_pixel);
    pbr_input.material.base_color = vec4<f32>(surface_look.color, pbr_input.material.base_color.a);
    pbr_input.material.perceptual_roughness = surface_look.roughness;
    pbr_input.material.metallic = surface_look.metallic;
}
// Where the part's own picture has no paint left, neither has the mark.
@if(NVF_SURFACE_INK)
    pbr_input.material.base_color.a = ink.a * codemod_surface::paint_left(pbr_input.material.base_color.a);

@if(VERTEX_UVS && VERTEX_TANGENTS && STANDARD_MATERIAL_NORMAL_MAP && (!PREPASS_PIPELINE || NORMAL_PREPASS_OR_DEFERRED_PREPASS)) {
    if (extra_flags & 1u) != 0u {
        @if(BINDLESS)
        let tex = bindless_textures_2d[material_indices[slot].normal_map_texture];
        @else
        let tex = pbr_bindings::normal_map_texture;
        @if(BINDLESS)
        let smp = bindless_samplers_filtering[material_indices[slot].normal_map_sampler];
        @else
        let smp = pbr_bindings::normal_map_sampler;
        let coords = transform_slot_uv(in, codemod_pbr.normal_uv0, codemod_pbr.normal_uv1);
        var nt = textureSampleBias(tex, smp, coords, mip_bias).rgb * 2.0 - 1.0;
        nt = normalize(vec3<f32>(nt.xy * codemod_pbr.scalars.x, nt.z));
        let TBN = pbr_functions::calculate_tbn_mikktspace(pbr_input.world_normal, in.world_tangent);
        pbr_input.N = pbr_functions::apply_normal_mapping(
            flags,
            TBN,
            double_sided,
            is_logically_front,
            nt * 0.5 + 0.5,
        );
    }
}

@if(NVF_SURFACE_TILES) {
    let surface_slope = codemod_surface::slope_to_world(surface_look.slope, in.nvf_mesh_position, in.world_position.xyz);
    pbr_input.N = normalize(pbr_input.N - surface_slope);
}

@if(NVF_CODEMOD_DUST && !NVF_CODEMOD_DUST_FACING && !PREPASS_PIPELINE) {
    // A puff is a card turned to the camera: lit by its own facing, it is grey against the sun and
    // bright with it. Lit like the open ground, it is the same from every side.
    pbr_input.N = vec3<f32>(0.0, 1.0, 0.0);
}

@if(NVF_CODEMOD_DUST && SHADE_LIGHT && !PREPASS_PIPELINE)
    pbr_input = shade_of_puff(pbr_input);

@if(NVF_CODEMOD_DUST && DEPTH_PREPASS && !PREPASS_PIPELINE) {
    let scene = prepass_depth(in.position, 0u);
    let gap = depth_ndc_to_view_z(max(in.position.z, 1e-7)) - depth_ndc_to_view_z(max(scene, 1e-7));
    pbr_input.material.base_color.a *= smoothstep(0.0, codemod_pbr.scalars.w, gap);
}

    pbr_input.material.base_color = alpha_discard(
        pbr_input.material.flags,
        pbr_input.material.alpha_cutoff,
        pbr_input.material.base_color,
    );

@if(PREPASS_PIPELINE)
    let out = deferred_output(in, pbr_input);
@if(!PREPASS_PIPELINE)
    var out: FragmentOutput;
@if(!PREPASS_PIPELINE)
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u {
        out.color = apply_pbr_lighting(pbr_input);
        // [design, #8634] NVForever surface buffer, the general writer (nvf_assets
        // surface_buffer.wesl): the normal and perceptual roughness the call above lit with, mark
        // 0, W 0; solid. Unlit: no data.
        @if(NVF_SURFACE_BUFFER && !PREPASS_PIPELINE) {
            out.nvf_surface_0 = nvf_surface_0(pbr_input.N, pbr_input.material.perceptual_roughness, MARK_NONE);
            out.nvf_surface_1 = nvf_surface_1(vec3(0.0), KIND_SOLID);
        }
    } else {
        out.color = pbr_input.material.base_color;
    }
@if(!PREPASS_PIPELINE)
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
