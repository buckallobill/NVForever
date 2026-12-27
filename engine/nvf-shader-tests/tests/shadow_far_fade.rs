//! The last directional cascade's far fade (#8996, vendored bevy_pbr `shadows.wesl`
//! `fetch_directional_shadow`, light.rs `NvfShadowFarFade`): the production PBR shader
//! compiles and validates through WESL and Naga under both shadow filters, and the composed
//! `fetch_directional_shadow` tests the light's far-fade flag bit (bit 6) and fades towards
//! unshadowed with the overlap share past the last cascade's far bound.

use crate::support;
use support::Compiler;

/// The composed WGSL of `fetch_directional_shadow` (its name carries WESL's module prefix),
/// from its signature to the next function.
fn fetch_directional_shadow(wgsl: &str) -> &str {
    let start = wgsl
        .match_indices("fn ")
        .map(|(i, _)| i)
        .find(|&i| {
            let name = wgsl[i + 3..].split('(').next().unwrap_or("");
            name.ends_with("fetch_directional_shadow")
        })
        .expect("fetch_directional_shadow defined in the composed shader");
    let from = &wgsl[start..];
    let end = from[3..].find("\nfn ").map_or(from.len(), |i| i + 3);
    &from[..end]
}

#[test]
fn the_last_cascade_fades_out_under_the_far_fade_flag() {
    let mut compiler = Compiler::new(&[]);
    for defs in [&[][..], &["SHADOW_FILTER_METHOD_HARDWARE_2X2"][..]] {
        let compiled = compiler.compile("bevy_pbr/render/pbr.wesl", defs);
        assert!(
            compiled.module.functions.iter().any(|(_, f)| f
                .name
                .as_deref()
                .is_some_and(|n| n.contains("fetch_directional_shadow"))),
            "{defs:?}: fetch_directional_shadow is in the validated module"
        );
        let body = fetch_directional_shadow(&compiled.wgsl);
        assert!(body.contains("flags"), "{defs:?}: the fade reads the light's flags:\n{body}");
        assert!(
            body.contains("64u") || body.contains("1u << 6u") || body.contains("NVF_FAR_FADE"),
            "{defs:?}: the fade tests flag bit 6:\n{body}"
        );
        assert!(body.contains("cascades_overlap_proportion"), "{defs:?}: the fade spans the overlap share");
        assert!(body.contains("far_bound"), "{defs:?}: the fade ends at the last far bound");
    }
}
