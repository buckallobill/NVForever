// A mark on a code-mod model (surface_draw/marks.rs): the model's own triangles under the mark,
// with one cell of a picture sheet on them.
//
// uv runs 0 to 1 over the mark and past it to the triangles' ends, uv_b is a cell's size in the
// sheet, color.rg its corner, color.b how strong the mark is.

import bevy_pbr::{
    render::forward_io::{VertexOutput, FragmentOutput},
    render::pbr_fragment::pbr_input_from_standard_material,
    render::pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    render::mesh_view_bindings::view,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var mark_sheet: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var mark_sampler: sampler;

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    let nearer = exp2(view.mip_bias);
    let dx = dpdx(in.uv) * in.uv_b * nearer;
    let dy = dpdy(in.uv) * in.uv_b * nearer;
    // Half a texel inside the cell, so its neighbour never shows.
    let half = 0.5 / (vec2<f32>(textureDimensions(mark_sheet)) * in.uv_b);
    let inside = clamp(in.uv, half, 1.0 - half);
    let ink = textureSampleGrad(mark_sheet, mark_sampler, in.color.rg + inside * in.uv_b, dx, dy);
    let alpha = ink.a * in.color.b;
    if any(in.uv < vec2<f32>(0.0)) || any(in.uv > vec2<f32>(1.0)) || alpha < 1.0 / 255.0 {
        discard;
    }
    var pbr_input = pbr_input_from_standard_material(in, is_front);
    pbr_input.material.base_color = vec4<f32>(ink.rgb, alpha);
    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
