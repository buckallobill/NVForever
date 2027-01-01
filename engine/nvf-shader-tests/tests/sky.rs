//! The sky parts' shader (nvforever sky.wesl, with the night sky detail of night_sky.rs,
//! #2995): composed through Bevy's shader cache with Bevy's own imports and validated by
//! Naga for each alpha mode the sky parts use, with the definitions Bevy's mesh pipeline
//! sets for it (bevy_pbr render/mesh.rs `specialize`): none for the opaque dome and the
//! blended clouds and moon (`AlphaMode::Blend`), `PREMULTIPLY_ALPHA` with
//! `BLEND_PREMULTIPLIED_ALPHA` for the additive stars (`AlphaMode::Add`). No render device is
//! created; only a run of the game proves the pipeline.

use crate::support;
use support::{Compiled, Compiler};

/// The material's uniform (group 3, binding 100: sky.rs `SkyDisplay::light`).
fn sky_light_members(compiled: &Compiled) -> (Vec<String>, u32) {
    let (_, var) = compiled
        .module
        .global_variables
        .iter()
        .find(|(_, g)| g.binding.as_ref().is_some_and(|b| b.group == 3 && b.binding == 100))
        .expect("the SkyLight uniform at group 3, binding 100");
    let naga::TypeInner::Struct { members, span } = &compiled.module.types[var.ty].inner else {
        panic!("SkyLight is a struct");
    };
    (members.iter().map(|m| m.name.clone().unwrap_or_default()).collect(), *span)
}

#[test]
fn the_sky_shader_compiles_with_the_night_sky_detail() {
    // The view's shadow linear samplers (Bevy's `experimental_pbr_pcss`, which the game builds with):
    // the sky reads its textures with one (#7096).
    let mut compiler = Compiler::new(&[]);
    for extra in [&["PCSS_SAMPLERS_AVAILABLE"][..], &["PCSS_SAMPLERS_AVAILABLE", "PREMULTIPLY_ALPHA", "BLEND_PREMULTIPLIED_ALPHA"][..]] {
        let compiled = compiler.compile("nvforever/sky.wesl", extra);
        assert!(
            compiled.module.entry_points.iter().any(|e| e.stage == naga::ShaderStage::Fragment),
            "{extra:?}: a fragment entry point"
        );
        // sky.rs `SkyLight`: eleven vec4s in the Rust struct's order (ShaderType, std140).
        let (names, span) = sky_light_members(&compiled);
        assert_eq!(names, ["params", "glow", "sun_dir", "sun", "glare", "moon", "night", "disc", "twilight", "twilight_upper", "preset"], "{extra:?}");
        assert_eq!(span, 11 * 16, "{extra:?}");
        // The live per-frame sun direction buffer (group 3, binding 107: sky.rs `SkyDisplay::smooth_sun`).
        assert!(
            compiled
                .module
                .global_variables
                .iter()
                .any(|(_, g)| g.binding.as_ref().is_some_and(|b| b.group == 3 && b.binding == 107)),
            "{extra:?}: the smooth_sun storage buffer at group 3, binding 107"
        );
        // No sampler of its own: StandardMaterial's and the view's fill Metal's 16 (#7096).
        let own = compiled
            .module
            .global_variables
            .iter()
            .filter(|(_, g)| matches!(compiled.module.types[g.ty].inner, naga::TypeInner::Sampler { .. }))
            .filter(|(_, g)| g.binding.as_ref().is_some_and(|b| b.group == 3 && b.binding >= 100))
            .count();
        assert_eq!(own, 0, "{extra:?}: the sky's own samplers");
        // The twinkle's clock: the view's globals (group 0, binding 11).
        assert!(
            compiled
                .module
                .global_variables
                .iter()
                .any(|(_, g)| g.binding.as_ref().is_some_and(|b| b.group == 0 && b.binding == 11)),
            "{extra:?}: the globals uniform"
        );
        // The night sky detail's helpers, which both of the fragment's paths call (the Physical
        // branch too, #6478), are in the composed module (names may carry the composer's suffix).
        for helper in ["night_moon_part", "night_star_factor"] {
            assert!(
                compiled.module.functions.iter().any(|(_, f)| f.name.as_deref().is_some_and(|n| n.contains(helper))),
                "{extra:?}: {helper} is compiled"
            );
        }
    }
}

/// #2916: seen from under water the sky takes the camera's fog. A view with a fog
/// (`DISTANCE_FOG`: every world view) reads it (group 0, binding 13) in each alpha mode;
/// a view without one compiles without it.
#[test]
fn the_sky_reads_the_views_fog() {
    let mut compiler = Compiler::new(&[]);
    for blend in [&[][..], &["PREMULTIPLY_ALPHA", "BLEND_PREMULTIPLIED_ALPHA"][..]] {
        for fogged in [true, false] {
            let mut defs = blend.to_vec();
            defs.push("PCSS_SAMPLERS_AVAILABLE"); // the sky's sampler, as in the game's builds (#7096)
            if fogged {
                defs.push("DISTANCE_FOG");
            }
            let compiled = compiler.compile("nvforever/sky.wesl", &defs);
            let reads = compiled.module.global_variables.iter().any(|(handle, g)| {
                g.binding.as_ref().is_some_and(|b| b.group == 0 && b.binding == 13)
                    && (0..compiled.module.entry_points.len()).any(|i| !compiled.info.get_entry_point(i)[handle].is_empty())
            });
            assert_eq!(reads, fogged, "{defs:?}");
        }
    }
}
