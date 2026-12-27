import package::{
    render::{
        forward_io::VertexOutput,
        mesh_functions::get_world_from_local,
        mesh_view_bindings::view,
        view_transformations::depth_ndc_to_view_z,
    },
    prepass::utils::prepass_depth,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(200)
var<uniform> forward_decal_fade: ForwardDecalFade;

// NVForever decal front fade (forward.rs `front_fade_factor`): a surface in front of the
// decal's plane fades out over its own distance.
// NVForever decal cut (forward.rs `facing_limit`): 1 to leave off what is turned away from the
// decal's plane, else 0.
struct ForwardDecalFade {
    inv_depth_fade_factor: f32,
    inv_front_fade_factor: f32,
    facing_limit: f32,
}

// NVForever decal cut [design, #10155]: the cosine of the angle between a surface and the
// decal's plane from which the decal shows whole (60 degrees), and under which it does not
// show (about 75).
const FACING_FULL: f32 = 0.5;
const FACING_NONE: f32 = 0.25;

struct ForwardDecalInformation {
    world_position: vec4<f32>,
    uv: vec2<f32>,
    alpha: f32,
}

// NVForever decal cut (#10155): what the depth prepass holds at the fragment is carried along
// the plane's normal onto the decal's square, and the decal shows there only inside the square.
// Upstream has the same rule in the depth alone: the decal's UV was carried on past 0..1 with no
// end, so where the square stood in front of something far off but near its endless plane (past a
// rock's edge, seen flat along it) a repeated texture went on there; and its step was right only
// for a decal not turned (it took the sum of the turned axes as the scale).
// decal_cut.rs in nvf-shader-tests mirrors these lines on the CPU.
fn get_forward_decal_info(in: VertexOutput) -> ForwardDecalInformation {
    let world_from_local = get_world_from_local(in.instance_index);
    let across = world_from_local[0].xyz;
    let along = world_from_local[2].xyz;
    let N = normalize(in.world_normal);

    let surface_ndc = prepass_depth(in.position, 0u);
    let frag_depth = depth_ndc_to_view_z(in.position.z);
    // Nothing is drawn there (the far plane, infinitely far off): no surface to show it on.
    // The fragment's own depth stands in, so that nothing below is infinite.
    let empty = surface_ndc <= 0.0;
    let surface_depth = depth_ndc_to_view_z(select(surface_ndc, in.position.z, empty));

    // From the decal's fragment to the surface behind (or before) it, along the view ray.
    var to_surface = (in.world_position.xyz - view.world_position) * ((surface_depth - frag_depth) / frag_depth);
    if view.clip_from_view[3].w == 1.0 {
        to_surface = view.world_from_view[2].xyz * (surface_depth - frag_depth);
    }

    let uv = in.uv + vec2(dot(to_surface, across) / dot(across, across), dot(to_surface, along) / dot(along, along));
    let inside = all(uv >= vec2(0.0)) && all(uv <= vec2(1.0));

    // The surface's height over the decal's plane: negative behind it, positive before it.
    let height = dot(to_surface, N);
    let inv_fade = select(forward_decal_fade.inv_depth_fade_factor, forward_decal_fade.inv_front_fade_factor, height > 0.0);
    var alpha = saturate(1.0 - abs(height) * inv_fade);

    // How far the surface is turned from the decal's plane, from its place at the neighbouring
    // pixels. Measured from the square's corner: a world position's steps are too coarse far
    // from the origin.
    let place = across * in.uv.x + along * in.uv.y + to_surface;
    let turned = cross(dpdx(place), dpdy(place));
    let facing = abs(dot(turned, N)) / max(length(turned), 1e-20);
    alpha *= mix(1.0, smoothstep(FACING_NONE, FACING_FULL, facing), forward_decal_fade.facing_limit);

    alpha = select(0.0, alpha, inside && !empty);
    return ForwardDecalInformation(vec4(in.world_position.xyz + to_surface, in.world_position.w), uv, alpha);
}
