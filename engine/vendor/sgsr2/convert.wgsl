// Copyright (c) 2024, Qualcomm Innovation Center, Inc. All rights reserved.
// SPDX-License-Identifier: BSD-3-Clause
// WGSL port of the two-pass compute reference. See LICENSE and reference/.

struct Params {
    render_size: vec2<u32>,
    output_size: vec2<u32>,
    jitter: vec2<f32>,
    horizontal_fov: f32,
    flags: u32,
    clip_to_previous_clip: mat4x4<f32>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var color: texture_2d<f32>;
@group(0) @binding(2) var depth: texture_depth_2d;
@group(0) @binding(3) var velocity: texture_2d<f32>;
@group(0) @binding(4) var clamp_sampler: sampler;
@group(0) @binding(5) var motion_depth_scale: texture_storage_2d<rgba16float, write>;
@group(0) @binding(6) var packed_color: texture_storage_2d<r32uint, write>;

fn nearest_reverse_z(values: vec4<f32>) -> f32 {
    return max(max(values.x, values.y), max(values.z, values.w));
}

@compute @workgroup_size(8, 8)
fn convert(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= params.render_size) {
        return;
    }
    let pixel = vec2<i32>(id.xy);
    let size = vec2<f32>(params.render_size);
    let uv = vec2<f32>(pixel) / size;
    let top_left = textureGather(depth, clamp_sampler, uv);
    let top_right = textureGather(depth, clamp_sampler, uv, vec2(2, 0));
    let bottom_left = textureGather(depth, clamp_sampler, uv, vec2(0, 2));
    let bottom_right = textureGather(depth, clamp_sampler, uv, vec2(2, 2));
    // The reference compares forward-Z; take maxima in reverse-Z. Depth differences
    // have the same magnitude and 1 - forward_z is reverse_z itself.
    let nearest = max(max(top_left.y, top_right.x), max(bottom_left.z, bottom_right.w));
    var depth_clip = 0.0;
    if nearest > 1.0e-5 {
        let separation = 1.37e-5 * params.horizontal_fov * length(size) * nearest;
        let neighbors = vec4(nearest_reverse_z(top_left), nearest_reverse_z(top_right),
            nearest_reverse_z(bottom_left), nearest_reverse_z(bottom_right));
        let weights = clamp(separation / (abs(nearest - neighbors) + 1.19e-7), vec4(0.0), vec4(1.0));
        depth_clip = clamp(1.0 - dot(weights, vec4(0.25)), 0.0, 1.0);
    }

    // Bevy stores current minus previous UV, free of projection jitter. The
    // reference expects twice that displacement (Y down). Sky has no prepass motion.
    var motion = 2.0 * textureLoad(velocity, pixel, 0).xy;
    if nearest == 0.0 && all(motion == vec2(0.0)) && (params.flags & 2u) == 0u {
        let ndc = (vec2<f32>(pixel) + 0.5 - params.jitter) / size * vec2(2.0, -2.0) + vec2(-1.0, 1.0);
        let previous = params.clip_to_previous_clip * vec4(ndc, 0.0, 1.0);
        if previous.w > 0.0 {
            motion = (ndc - previous.xy / previous.w) * vec2(1.0, -1.0);
        }
    }
    let rgb = max(textureLoad(color, pixel, 0).rgb, vec3(0.0));
    let color_max = max(max(rgb.r, rgb.g), rgb.b) + 1.0;
    let compressed = rgb / color_max;
    let y = dot(compressed, vec3(0.25, 0.5, 0.25));
    let co = clamp(0.5 * (compressed.r - compressed.b) + 0.5, 0.0, 1.0);
    let cg = clamp(y + co - compressed.r, 0.0, 1.0);
    let quantized = vec3<u32>(vec3(y, co, cg) * vec3(2047.5, 2047.5, 1023.5));
    let packed = (quantized.x << 21u) | (quantized.y << 10u) | quantized.z;
    textureStore(packed_color, pixel, vec4(packed, 0u, 0u, 0u));
    textureStore(motion_depth_scale, pixel, vec4(clamp(motion, vec2(-65504.0), vec2(65504.0)), depth_clip, min(color_max, 65504.0)));
}
