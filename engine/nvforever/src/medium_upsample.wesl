// The volumetric medium's composition helpers (medium.rs; #3032, stage 1), imported by the
// sky proxy's material (volumetric_clouds.wesl) as `nvforever::medium_upsample`. Plain WGSL
// on purpose: no imports, no conditions, no bindings (the caller passes its own texture and
// sampler), so the engine's tests parse and validate this very file with naga. An
// engineering choice for the enhanced look, not the original game's.

// Where the world point `world_pos` lies in the far buffer, 0..1 from the top left: its
// position through the view's unjittered projection (`clip_from_world`, Bevy's
// `view.unjittered_clip_from_world`), Y flipped as Bevy's NDC to UV. The buffer is traced
// with the same unjittered projection (medium_trace.wesl), so a fragment rasterised with a
// jittered projection (TAA, FSR, DLSS) reads the buffer where its own ray lies, whatever the
// jitter's sign [design].
fn medium_screen_uv(clip_from_world: mat4x4<f32>, world_pos: vec3<f32>) -> vec2<f32> {
    let clip = clip_from_world * vec4<f32>(world_pos, 1.0);
    let ndc = clip.xy / max(clip.w, 1e-6);
    return vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
}

// The far buffer at uv, bilinear (the sampler's linear filter, clamped to the edge): the
// stored premultiplied colour and transmittance turned into premultiplied colour and alpha
// (1 - transmittance), ready to blend premultiplied over the sky. Filtering the stored
// values is exact for premultiplied blending: colour and transmittance are both linear in
// the share of each texel.
// A sample whose transmittance rounds to one hides nothing, so it adds no light either: a very
// thin edge's colour would otherwise be added at zero alpha.
fn medium_far(far_tex: texture_2d<f32>, far_samp: sampler, uv: vec2<f32>) -> vec4<f32> {
    let s = textureSampleLevel(far_tex, far_samp, uv, 0.0);
    let alpha = clamp(1.0 - s.a, 0.0, 1.0);
    if alpha <= 0.0 {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(max(s.rgb, vec3<f32>(0.0)), alpha);
}

// Detail-restoring 4-tap Cubic B-Spline clarity upsampling (unsharp detail restoration against
// the smooth B-spline envelope). Restores crisp fine Worley cloud puff silhouettes from the
// sub-resolution far buffer without Catmull-Rom staircasing, ringing halos, or MSAA dither grain;
// used exclusively under Physical lighting (display-value mode keeps `medium_far` bilinear).
fn medium_far_bicubic(far_tex: texture_2d<f32>, far_samp: sampler, uv: vec2<f32>) -> vec4<f32> {
    let tex_size = vec2<f32>(textureDimensions(far_tex, 0));
    let inv_size = 1.0 / max(tex_size, vec2<f32>(1.0));
    let coord = uv * tex_size - 0.5;
    let f = fract(coord);
    let base = coord - f;
    let f2 = f * f;
    let f3 = f2 * f;

    let omf = 1.0 - f;
    let w0 = (omf * omf * omf) / 6.0;
    let w1 = (3.0 * f3 - 6.0 * f2 + 4.0) / 6.0;
    let w2 = (-3.0 * f3 + 3.0 * f2 + 3.0 * f + 1.0) / 6.0;
    let w3 = f3 / 6.0;

    let s0 = w0 + w1;
    let s1 = w2 + w3;
    let t0 = (base - 0.5 + w1 / max(s0, vec2<f32>(1e-5))) * inv_size;
    let t1 = (base + 1.5 + w3 / max(s1, vec2<f32>(1e-5))) * inv_size;

    let c00 = textureSampleLevel(far_tex, far_samp, vec2<f32>(t0.x, t0.y), 0.0);
    let c10 = textureSampleLevel(far_tex, far_samp, vec2<f32>(t1.x, t0.y), 0.0);
    let c01 = textureSampleLevel(far_tex, far_samp, vec2<f32>(t0.x, t1.y), 0.0);
    let c11 = textureSampleLevel(far_tex, far_samp, vec2<f32>(t1.x, t1.y), 0.0);

    let bspline = (c00 * s0.x + c10 * s1.x) * s0.y + (c01 * s0.x + c11 * s1.x) * s1.y;
    let linear = textureSampleLevel(far_tex, far_samp, uv, 0.0);
    // Gentle unsharp clarity lift clamped to the 4-tap neighbourhood box so bright HDR
    // silver-lined cloud rims never undershoot or ring against darker cores.
    let lo = min(min(c00, c10), min(c01, min(c11, linear)));
    let hi = max(max(c00, c10), max(c01, max(c11, linear)));
    let s = clamp(linear + (linear - bspline) * 0.08, lo, hi);

    let alpha = clamp(1.0 - s.a, 0.0, 1.0);
    if alpha <= 0.0 {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(max(s.rgb, vec3<f32>(0.0)), alpha);
}
