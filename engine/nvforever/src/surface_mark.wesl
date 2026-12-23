// A mark on a code-mod model (surface_draw/marks.rs): the model's own triangles under the mark,
// with one cell of a picture sheet on them.
//
// uv runs 0 to 1 over the mark and past it to the triangles' ends, uv_b is a cell's size in the
// sheet, color.rg its corner, color.b how strong the mark is. The other pictures have the sheet's
// cells: NVF_MARK_RELIEF a glTF normal map (green is up the picture), NVF_MARK_ORM shade, roughness
// and metal.

import bevy_pbr::{
    render::forward_io::{VertexOutput, FragmentOutput},
    render::pbr_fragment::pbr_input_from_standard_material,
    render::pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    render::mesh_view_bindings::view,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var mark_sheet: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var mark_sampler: sampler;
@if(NVF_MARK_RELIEF)
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var mark_relief: texture_2d<f32>;
@if(NVF_MARK_ORM)
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var mark_orm: texture_2d<f32>;

// The surface's normal bent by the relief. A mark's triangles have no tangents: the picture's
// axes come from how it lies on the screen.
@if(NVF_MARK_RELIEF)
fn bend(relief: vec3<f32>, normal: vec3<f32>, world: vec3<f32>, uv: vec2<f32>) -> vec3<f32> {
    let px = dpdx(world);
    let py = dpdy(world);
    let ux = dpdx(uv);
    let uy = dpdy(uv);
    let a = cross(py, normal);
    let b = cross(normal, px);
    let facing = select(-1.0, 1.0, dot(px, a) >= 0.0);
    let right = (a * ux.x + b * uy.x) * facing;
    let down = (a * ux.y + b * uy.y) * facing;
    let size = max(dot(right, right), dot(down, down));
    if size <= 0.0 {
        return normal;
    }
    return normalize((right * relief.x - down * relief.y) * inverseSqrt(size) + normal * max(relief.z, 0.1));
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    let nearer = exp2(view.mip_bias);
    let dx = dpdx(in.uv) * in.uv_b * nearer;
    let dy = dpdy(in.uv) * in.uv_b * nearer;
    // Half a texel inside the cell, so its neighbour never shows.
    let half = 0.5 / (vec2<f32>(textureDimensions(mark_sheet)) * in.uv_b);
    let inside = clamp(in.uv, half, 1.0 - half);
    let at = in.color.rg + inside * in.uv_b;
    let ink = textureSampleGrad(mark_sheet, mark_sampler, at, dx, dy);
    let alpha = ink.a * in.color.b;
    if any(in.uv < vec2<f32>(0.0)) || any(in.uv > vec2<f32>(1.0)) || alpha < 1.0 / 255.0 {
        discard;
    }
    var pbr_input = pbr_input_from_standard_material(in, is_front);
    pbr_input.material.base_color = vec4<f32>(ink.rgb, alpha);
@if(NVF_MARK_RELIEF) {
        let relief = textureSampleGrad(mark_relief, mark_sampler, at, dx, dy).xyz * 2.0 - 1.0;
        pbr_input.N = bend(relief, pbr_input.N, in.world_position.xyz, in.uv);
    }
@if(NVF_MARK_ORM) {
        let orm = textureSampleGrad(mark_orm, mark_sampler, at, dx, dy).rgb;
        pbr_input.diffuse_occlusion *= orm.r;
        pbr_input.material.perceptual_roughness = orm.g;
        pbr_input.material.metallic = orm.b;
    }
    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
