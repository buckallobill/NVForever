// Optional post-tonemap 3D LUT pass (lut.rs, docs/design/tonemapping-presets.md stage 3) [design].
// Runs after tonemapping and before ImageSpaceGrade so Pip-Boy screen pixels (SCREEN_MARK = 0.25),
// IMAD fades, VATS, and letterbox bars are untouched. HDR output: a channel above 1.0 is held to
// 1 for the lookup (read at 1 on that axis) and the excess is added back unchanged, so a LUT mapping
// white to off-white tints highlights too; continuous at 1.0, like ImageSpaceGrade's held picture.

import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;

struct LutParams {
    // xyz = DOMAIN_MIN, w = blend strength (0..1)
    domain_min: vec4<f32>,
    // xyz = 1.0 / (DOMAIN_MAX - DOMAIN_MIN), w = 3D LUT cube size N (2..65)
    domain_inv_span: vec4<f32>,
}

@group(0) @binding(0) var screen: texture_2d<f32>;
@group(0) @binding(1) var screen_sampler: sampler;
@group(0) @binding(2) var lut_tex: texture_3d<f32>;
@group(0) @binding(3) var lut_sampler: sampler;
@group(0) @binding(4) var<uniform> params: LutParams;

// Same Pip-Boy screen marker written by nif_material.wesl and consumed by imagespace.wesl.
const SCREEN_MARK: f32 = 0.25;

fn to_srgb(c: vec3<f32>) -> vec3<f32> {
    return select(1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3(0.0031308));
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3(2.4)), c / 12.92, c <= vec3(0.04045));
}

@fragment
fn fragment(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let src = textureSample(screen, screen_sampler, in.uv);
    let strength = clamp(params.domain_min.w, 0.0, 1.0);
    let marked = abs(src.a - SCREEN_MARK) < 0.02;
    if marked || strength <= 0.0 {
        return src;
    }
    let lin = src.rgb;
    let excess = max(lin - vec3(1.0), vec3(0.0));
    let srgb = to_srgb(clamp(lin, vec3(0.0), vec3(1.0)));
    let norm = clamp((srgb - params.domain_min.xyz) * params.domain_inv_span.xyz, vec3(0.0), vec3(1.0));
    let n = max(params.domain_inv_span.w, 2.0);
    let uvw = (norm * (n - 1.0) + 0.5) / n;
    let mapped = clamp(textureSampleLevel(lut_tex, lut_sampler, uvw, 0.0).rgb, vec3(0.0), vec3(1.0));
    let out_srgb = mix(srgb, mapped, strength);
    return vec4(to_linear(clamp(out_srgb, vec3(0.0), vec3(1.0))) + excess, src.a);
}
