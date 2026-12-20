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
@group(0) @binding(1) var previous_history: texture_2d<f32>;
@group(0) @binding(2) var motion_depth_scale: texture_2d<f32>;
@group(0) @binding(3) var packed_color: texture_2d<u32>;
@group(0) @binding(4) var linear_sampler: sampler;
@group(0) @binding(5) var scene: texture_storage_2d<rgba16float, write>;
@group(0) @binding(6) var history: texture_storage_2d<rgba16float, write>;

const TAP_OFFSETS = array(
    vec2(0, 1), vec2(1, 0), vec2(-1, 0), vec2(0, 0), vec2(0, -1),
    vec2(1, 1), vec2(-1, 1), vec2(1, -1), vec2(-1, -1),
);

fn lanczos(base: f32) -> f32 {
    let y = base - 1.0;
    let square = y * y;
    return (0.75 * y + square) * square;
}

fn decode(packed: u32) -> vec3<f32> {
    let channels = vec3(packed >> 21u, (packed >> 10u) & 2047u, packed & 1023u);
    return vec3<f32>(channels) / vec3(2047.5, 2047.5, 1023.5) - vec3(0.0, 0.5, 0.5);
}

@compute @workgroup_size(8, 8)
fn upscale(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= params.output_size) {
        return;
    }
    let render_size = vec2<f32>(params.render_size);
    let output_size = vec2<f32>(params.output_size);
    let ratio = output_size / render_size;
    let uv = (vec2<f32>(id.xy) + 0.5) / output_size;
    let jittered_uv = clamp(uv + params.jitter / render_size, vec2(0.0), vec2(1.0));
    let last_pixel = vec2<i32>(params.render_size) - 1;
    let input_pixel = min(vec2<i32>(jittered_uv * render_size), last_pixel);
    let guides = textureSampleLevel(motion_depth_scale, linear_sampler, jittered_uv, 0.0);
    let motion = guides.xy;
    let depth_clip = guides.z;
    let previous_uv = uv - 0.5 * motion;
    let reset = (params.flags & 1u) != 0u || any(previous_uv < vec2(0.0)) || any(previous_uv > vec2(1.0));
    var previous = vec4(0.0);
    if !reset {
        previous = textureSampleLevel(previous_history, linear_sampler, previous_uv, 0.0);
    }

    let certainty = clamp(abs(previous.w), 0.0, 1.0);
    let kernel_factor = clamp(certainty + select(0.0, 1.0, reset), 0.0, 1.0);
    let bias_max = min(ratio.x, 1.99) * (1.0 - kernel_factor);
    let bias_min = max(1.0, 0.3 + 0.3 * bias_max);
    let kernel = 0.5 * mix(bias_max, bias_min, max(0.25 * depth_clip, kernel_factor));
    let motion_length = length(motion * output_size);
    let curve_bias = mix(-2.0, -3.0, clamp(motion_length * 0.02, 0.0, 1.0));

    let source_offset = vec2<f32>(input_pixel) + 0.5 - params.jitter - uv * render_size;
    var sample_sum = vec3(0.0);
    var sample_weight = 0.0;
    var box_center = vec3(0.0);
    var box_variance = vec3(0.0);
    var box_weight = 0.0;
    var box_min = vec3(1.0);
    var box_max = vec3(-1.0);
    let taps = select(5u, 9u, (params.flags & 2u) != 0u);
    for (var i = 0u; i < taps; i++) {
        let offset = TAP_OFFSETS[i];
        let tap_pixel = clamp(input_pixel + offset, vec2(0), last_pixel);
        let tap = decode(textureLoad(packed_color, tap_pixel, 0).x);
        let delta = source_offset + vec2<f32>(offset);
        let distance_sq = dot(delta, delta);
        let weight = lanczos(clamp(distance_sq * kernel * kernel, 0.0, 1.0));
        sample_sum += tap * weight;
        sample_weight += weight;
        let moment_weight = exp(distance_sq * curve_bias);
        let moment = tap * moment_weight;
        box_center += moment;
        box_variance += tap * moment;
        box_weight += moment_weight;
        box_min = min(box_min, tap);
        box_max = max(box_max, tap);
    }

    box_center /= box_weight;
    let deviation = sqrt(abs(box_variance / box_weight - box_center * box_center));
    let current = clamp(sample_sum / max(sample_weight, 1.192e-7), box_min - 0.05, box_max + 0.05);
    sample_weight /= 3.0;
    var upscaled = current;
    if !reset {
        var history_weight = (1.0 - certainty) * (1.0 - depth_clip);
        history_weight = min(history_weight, mix(history_weight, sample_weight * 10.0, clamp(motion_length * 10.0, 0.0, 1.0)));
        history_weight = min(history_weight, mix(history_weight, sample_weight, clamp(motion_length * 0.05, 0.0, 1.0)));
        let area = ratio.x * ratio.y;
        let box_scale = mix(min(20.0, area * area * area), 1.0, max(depth_clip, clamp(motion_length * 0.05, 0.0, 1.0)));
        let low = max(box_min, box_center - deviation * box_scale);
        let high = min(box_max, box_center + deviation * box_scale);
        let history_color = clamp(previous.rgb, low, high);
        if any(previous.rgb < low) || any(previous.rgb > high) {
            history_weight = min(history_weight, 0.1);
        }
        let alpha = clamp(sample_weight / max(1.192e-7, history_weight + sample_weight), 0.0, 1.0);
        upscaled = mix(history_color, current, alpha);
    }

    let pixel = vec2<i32>(id.xy);
    textureStore(history, pixel, vec4(upscaled, certainty));
    let y_minus_cg = upscaled.x - upscaled.z;
    let rgb = clamp(vec3(y_minus_cg + upscaled.y, upscaled.x + upscaled.z, y_minus_cg - upscaled.y), vec3(0.0), vec3(1.0));
    let peak = max(max(rgb.r, rgb.g), rgb.b);
    let scale = select(1.0 / (1.0 + 600.0 / 65504.0 - peak), guides.w, guides.w > 4000.0);
    textureStore(scene, pixel, vec4(rgb * scale, 1.0));
}
