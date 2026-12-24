// The `surface` look of a code-mod model (surface_draw.rs): colour map, ordered layers and the wipe grid.
//
// Only the surface material's pipelines take this in (codemod_pbr.wesl under `NVF_SURFACE`).

import bevy_pbr::render::mesh_view_bindings::view;

struct SurfaceLayer {
    // rgb linear, a = strength
    color: vec4<f32>,
    // cutoff, softness, edge_detail, cover
    shape: vec4<f32>,
    // roughness, metallic (below 0: left as they are), the height rule's low and high
    finish: vec4<f32>,
    // x = where from (0 everywhere, 1 picture, 2 height, 3 facing up), y = picture slot * 4 + channel,
    // z = 1 to multiply, w = wipe group (1 to 4, 0 none) + 8 * (tile slot + 1)
    source: vec4<u32>,
}

struct SurfaceUniform {
    // The file's own rest space from this mesh's vertices, by rows.
    rest_x: vec4<f32>,
    rest_y: vec4<f32>,
    rest_z: vec4<f32>,
    // The wipe grid's box: xyz = its corner, w unused; xyz = 1 / its size.
    grid_min: vec4<f32>,
    grid_scale: vec4<f32>,
    // rgb = what twice the base is multiplied by, a > 0.5: at all
    tint: vec4<f32>,
    // roughness, metallic for the whole material (below 0: the file's own)
    finish: vec4<f32>,
    // One repeat of each tile, in rest units.
    tile_size: vec4<f32>,
    // x = layers, y = picture slots, from bit 4 on each slot's slice (4 bits), z = the slots (bit 0 to 3) and the colour map (bit 4) on the
    // second texture layout, w: bit 0 = colour map, bit 1 = a painted mark is drawn, bit 2 = the base picture's alpha is where paint is left, bits 8 to 11 = tiles with relief
    counts: vec4<u32>,
    layers: array<SurfaceLayer, 16>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(103) var<uniform> surface: SurfaceUniform;
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var surface_masks: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(105) var surface_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(106) var surface_color_map: texture_2d<f32>;
@if(NVF_SURFACE_WIPE)
@group(constants::MATERIAL_BIND_GROUP) @binding(107) var surface_wipe: texture_3d<f32>;
@if(NVF_SURFACE_TILES)
@group(constants::MATERIAL_BIND_GROUP) @binding(108) var surface_tiles: texture_2d_array<f32>;
@if(NVF_SURFACE_TILES)
@group(constants::MATERIAL_BIND_GROUP) @binding(109) var surface_tile_normals: texture_2d_array<f32>;

// What a pixel looks like, before and after.
struct Look {
    color: vec3<f32>,
    roughness: f32,
    metallic: f32,
    // Relief of the tiles: a slope in rest space, taken off the normal.
    slope: vec3<f32>,
}

struct Pixel {
    uv: vec2<f32>,
    uv_b: vec2<f32>,
    // The vertex's own position and normal, before bones and morphs moved it.
    mesh_position: vec3<f32>,
    mesh_normal: vec3<f32>,
    // A painted mark's colour where a > 0.5.
    ink: vec4<f32>,
}

// A painted mark's picture takes the colour map's place.
@if(NVF_SURFACE_INK)
fn sample_ink(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleBias(surface_color_map, surface_sampler, uv, view.mip_bias);
}

@if(NVF_SURFACE_INK)
fn paint_left(alpha: f32) -> f32 {
    return select(1.0, alpha, (surface.counts.w & 4u) != 0u);
}

fn rest_position(p: vec3<f32>) -> vec3<f32> {
    let q = vec4<f32>(p, 1.0);
    return vec3<f32>(dot(surface.rest_x, q), dot(surface.rest_y, q), dot(surface.rest_z, q));
}

fn rest_normal(n: vec3<f32>) -> vec3<f32> {
    let r = vec3<f32>(dot(surface.rest_x.xyz, n), dot(surface.rest_y.xyz, n), dot(surface.rest_z.xyz, n));
    return r / max(length(r), 1e-6);
}

fn layer_weight(mask: f32, luma: f32, shape: vec4<f32>, strength: f32) -> f32 {
    let w = clamp((mask - shape.x + (luma - 0.5) * shape.z) / shape.y + 0.5, 0.0, 1.0);
    return select(0.0, strength * w, mask > 0.0);
}

fn layer_color(under: vec3<f32>, base: vec3<f32>, color: vec3<f32>, cover: f32, multiply: bool, w: f32) -> vec3<f32> {
    let over = color * mix(2.0 * base, vec3<f32>(1.0), cover);
    return mix(under, select(over, under * color, multiply), w);
}

@if(NVF_SURFACE_TILES)
struct Tile {
    // rgb linear, a = roughness
    color: vec4<f32>,
    slope: vec3<f32>,
}

// A tile laid on from the three axes of the rest pose. Explicit derivatives: a face that adds
// nothing is not read.
@if(NVF_SURFACE_TILES)
fn sample_tile(slot: u32, p: vec3<f32>, dx: vec3<f32>, dy: vec3<f32>, n: vec3<f32>) -> Tile {
    var out: Tile;
    var weight = pow(abs(n), vec3<f32>(6.0));
    weight = weight / max(weight.x + weight.y + weight.z, 1e-6);
    weight = max(weight - vec3<f32>(0.04), vec3<f32>(0.0));
    weight = weight / max(weight.x + weight.y + weight.z, 1e-6);
    let relief = (surface.counts.w & (256u << slot)) != 0u;
    for (var axis = 0u; axis < 3u; axis++) {
        let w = weight[axis];
        if w <= 0.0 {
            continue;
        }
        let u = (axis + 1u) % 3u;
        let v = (axis + 2u) % 3u;
        let at = vec2<f32>(p[u], p[v]);
        let gx = vec2<f32>(dx[u], dx[v]);
        let gy = vec2<f32>(dy[u], dy[v]);
        out.color += w * textureSampleGrad(surface_tiles, surface_sampler, at, slot, gx, gy);
        if relief {
            let t = textureSampleGrad(surface_tile_normals, surface_sampler, at, slot, gx, gy).xyz * 2.0 - 1.0;
            let s = -t.xy / max(t.z, 0.1);
            out.slope[u] += w * s.x;
            out.slope[v] += w * s.y;
        }
    }
    return out;
}

fn apply(start: Look, pixel: Pixel) -> Look {
    var look = start;
    let base = start.color;
    let luma = dot(base, vec3<f32>(0.2126, 0.7152, 0.0722));
    let second = surface.counts.z;

    if surface.tint.a > 0.5 {
        var tint = surface.tint.rgb;
        if (surface.counts.w & 1u) != 0u {
            let uv = select(pixel.uv, pixel.uv_b, (second & 16u) != 0u);
            tint *= textureSampleBias(surface_color_map, surface_sampler, uv, view.mip_bias).rgb;
        }
        look.color = 2.0 * base * tint;
    }
@if(NVF_SURFACE_INK) {
    if pixel.ink.a > 0.5 {
        look.color = pixel.ink.rgb;
    }
}
    if surface.finish.x >= 0.0 {
        look.roughness = surface.finish.x;
    }
    if surface.finish.y >= 0.0 {
        look.metallic = surface.finish.y;
    }

    // Each picture is read once, whatever number of layers takes a channel of it.
    var masks: array<vec4<f32>, 4>;
    for (var i = 0u; i < (surface.counts.y & 15u); i++) {
        let uv = select(pixel.uv, pixel.uv_b, (second & (1u << i)) != 0u);
        masks[i] = textureSampleBias(surface_masks, surface_sampler, uv, (surface.counts.y >> (4u + 4u * i)) & 15u, view.mip_bias);
    }

@if(NVF_REST_POSE)
    let rest = rest_position(pixel.mesh_position);
@if(NVF_REST_POSE)
    let up = rest_normal(pixel.mesh_normal);
@if(NVF_SURFACE_TILES)
    let rest_dx = dpdx(rest);
@if(NVF_SURFACE_TILES)
    let rest_dy = dpdy(rest);
@if(NVF_SURFACE_WIPE)
    let left = textureSampleLevel(surface_wipe, surface_sampler, clamp((rest - surface.grid_min.xyz) * surface.grid_scale.xyz, vec3<f32>(1.0 / 64.0), vec3<f32>(63.0 / 64.0)), 0.0);

    for (var i = 0u; i < surface.counts.x; i++) {
        let layer = surface.layers[i];
        var mask = 1.0;
        if layer.source.x == 1u {
            mask = masks[layer.source.y >> 2u][layer.source.y & 3u];
        }
@if(NVF_REST_POSE) {
        if layer.source.x == 2u {
            let span = layer.finish.w - layer.finish.z;
            mask = clamp((layer.finish.w - rest.y) / select(span, 1e-6, abs(span) < 1e-6), 0.0, 1.0);
        } else if layer.source.x == 3u {
            mask = clamp(up.y, 0.0, 1.0);
        }
}
        var w = layer_weight(mask, luma, layer.shape, layer.color.a);
@if(NVF_SURFACE_WIPE) {
        let group = layer.source.w & 7u;
        if group > 0u {
            w *= left[group - 1u];
        }
}
        if w <= 0.0 {
            continue;
        }
        var color = layer.color.rgb;
        var roughness = layer.finish.x;
@if(NVF_SURFACE_TILES) {
        let tile = layer.source.w >> 3u;
        if tile > 0u {
            let slot = tile - 1u;
            let per = 1.0 / surface.tile_size[slot];
            let t = sample_tile(slot, rest * per, rest_dx * per, rest_dy * per, up);
            color *= t.color.rgb;
            roughness = select(t.color.a, roughness * t.color.a, roughness >= 0.0);
            look.slope = mix(look.slope, t.slope, w);
        }
}
        look.color = layer_color(look.color, base, color, layer.shape.w, layer.source.z == 1u, w);
        if roughness >= 0.0 {
            look.roughness = mix(look.roughness, roughness, w);
        }
        if layer.finish.y >= 0.0 {
            look.metallic = mix(look.metallic, layer.finish.y, w);
        }
    }
    look.color = clamp(look.color, vec3<f32>(0.0), vec3<f32>(1.0));
    return look;
}

// A slope in rest space as one in the world: the two are the same surface, so the pixel's step
// across it is known in both.
@if(NVF_SURFACE_TILES)
fn slope_to_world(slope: vec3<f32>, mesh_position: vec3<f32>, world_position: vec3<f32>) -> vec3<f32> {
    let rest = rest_position(mesh_position);
    let rx = dpdx(rest);
    let ry = dpdy(rest);
    let wx = dpdx(world_position);
    let wy = dpdy(world_position);
    let xx = dot(rx, rx);
    let xy = dot(rx, ry);
    let yy = dot(ry, ry);
    let det = xx * yy - xy * xy;
    if det <= 1e-20 * xx * yy || xx <= 0.0 {
        return vec3<f32>(0.0);
    }
    let sx = dot(slope, rx);
    let sy = dot(slope, ry);
    let a = (sx * yy - sy * xy) / det;
    let b = (sy * xx - sx * xy) / det;
    let scale = sqrt(xx / max(dot(wx, wx), 1e-20));
    return (wx * a + wy * b) * scale;
}
