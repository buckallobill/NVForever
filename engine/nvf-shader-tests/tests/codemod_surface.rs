//! The `surface` look of code-mod models (nvforever surface_draw.rs): every pipeline it asks for
//! composes and passes Naga, and without its defs the code-mod shader and Bevy's mesh shader
//! hold nothing of it.

mod support;
use support::Compiler;

const FRAGMENT: &str = "nvforever/codemod_pbr.wesl";
const VERTEX: &str = "bevy_pbr/render/mesh.wesl";
/// What a part may bring of its own.
const PARTS: &[&[&str]] = &[&[], &["STANDARD_MATERIAL_NORMAL_MAP"], &["SKINNED", "STANDARD_MATERIAL_NORMAL_MAP"], &["NVF_CODEMOD_DUST", "DEPTH_PREPASS"], &["NVF_CODEMOD_DUST", "NVF_CODEMOD_DUST_FACING", "DEPTH_PREPASS"]];
/// What `SurfaceKey::defs` asks for.
const LOOKS: &[&[&str]] = &[
    &["NVF_SURFACE"],
    &["NVF_SURFACE", "NVF_REST_POSE"],
    &["NVF_SURFACE", "NVF_REST_POSE", "NVF_SURFACE_WIPE"],
    &["NVF_SURFACE", "NVF_REST_POSE", "NVF_SURFACE_TILES"],
    &["NVF_SURFACE", "NVF_REST_POSE", "NVF_SURFACE_WIPE", "NVF_SURFACE_TILES"],
    &["NVF_SURFACE", "NVF_SURFACE_INK", "VERTEX_COLORS"],
    &["NVF_SURFACE", "NVF_REST_POSE", "NVF_SURFACE_WIPE", "NVF_SURFACE_TILES", "NVF_SURFACE_INK", "VERTEX_COLORS"],
];

#[test]
fn every_look_composes_on_every_part() {
    let mut compiler = Compiler::with_ambient_occlusion_hook();
    for part in PARTS {
        for look in LOOKS {
            let defs = [*part, *look].concat();
            let wgsl = compiler.compile(FRAGMENT, &defs).wgsl.clone();
            assert!(wgsl.contains("surface_masks"), "{defs:?}");
            assert_eq!(wgsl.contains("sample_ink"), defs.contains(&"NVF_SURFACE_INK"), "{defs:?}");
            assert_eq!(wgsl.contains("surface_wipe"), defs.contains(&"NVF_SURFACE_WIPE"), "{defs:?}");
            assert_eq!(wgsl.contains("surface_tiles"), defs.contains(&"NVF_SURFACE_TILES"), "{defs:?}");
            if defs.contains(&"NVF_REST_POSE") {
                assert!(compiler.compile(VERTEX, &[*part, &["NVF_REST_POSE"]].concat()).wgsl.contains("nvf_mesh_position"));
            }
        }
    }
}

#[test]
fn a_part_without_a_look_has_nothing_of_it() {
    let mut compiler = Compiler::with_ambient_occlusion_hook();
    for part in PARTS {
        for shader in [FRAGMENT, VERTEX] {
            let wgsl = compiler.compile(shader, part).wgsl.clone();
            assert!(!wgsl.contains("nvf_mesh_") && !wgsl.contains("surface_look") && !wgsl.contains("surface_masks"), "{shader} {part:?}");
        }
    }
}

#[test]
fn a_puff_takes_the_suns_shadow_at_its_middle() {
    for mut compiler in [Compiler::with_ambient_occlusion_hook(), Compiler::with_physical_pbr()] {
        for part in [
            &["NVF_CODEMOD_DUST", "SHADE_LIGHT"][..],
            &["NVF_CODEMOD_DUST", "SHADE_LIGHT", "DEPTH_PREPASS", "MULTISAMPLED"],
            &["NVF_CODEMOD_DUST", "SHADE_LIGHT", "NVF_CODEMOD_DUST_FACING", "DEPTH_PREPASS", "MULTISAMPLED"],
            &["NVF_CODEMOD_DUST", "SHADE_LIGHT", "DEPTH_PREPASS", "TEMPORAL_JITTER"],
        ] {
            let wgsl = &compiler.compile(FRAGMENT, part).wgsl;
            assert!(wgsl.contains("shade_of_puff"), "{part:?}");
            assert!(wgsl.contains("nvf_shade_shadow >= 0"), "the lighting reads it, {part:?}");
        }
        let wgsl = &compiler.compile(FRAGMENT, &[]).wgsl;
        assert!(!wgsl.contains("shade_of_puff") && !wgsl.contains("nvf_shade_shadow"));
    }
}

#[test]
fn a_mark_composes() {
    let mut compiler = Compiler::with_ambient_occlusion_hook();
    for part in [&[][..], &["SKINNED"], &["NVF_MARK_RELIEF"], &["NVF_MARK_ORM"], &["NVF_MARK_RELIEF", "NVF_MARK_ORM"]] {
        let wgsl = &compiler.compile("nvforever/surface_mark.wesl", part).wgsl;
        assert!(wgsl.contains("mark_sheet"));
        assert_eq!(wgsl.contains("mark_relief"), part.contains(&"NVF_MARK_RELIEF"), "{part:?}");
        assert_eq!(wgsl.contains("mark_orm"), part.contains(&"NVF_MARK_ORM"), "{part:?}");
    }
}

/// The composed WGSL of a part without a look, against files written from another commit's
/// shaders: `NVF_SURFACE_WRITE=<folder>` there, `NVF_SURFACE_COMPARE=<folder>` here.
#[test]
fn a_part_without_a_look_is_what_it_was() {
    let folder = |name| std::env::var_os(name).map(std::path::PathBuf::from);
    let (write, compare) = (folder("NVF_SURFACE_WRITE"), folder("NVF_SURFACE_COMPARE"));
    if write.is_none() && compare.is_none() {
        return;
    }
    let mut compiler = Compiler::with_ambient_occlusion_hook();
    for (i, part) in PARTS.iter().enumerate() {
        for (name, shader) in [("fragment", FRAGMENT), ("vertex", VERTEX)] {
            let wgsl = compiler.compile(shader, part).wgsl.clone();
            let file = format!("{name}{i}.wgsl");
            if let Some(to) = &write {
                std::fs::write(to.join(&file), &wgsl).expect("write");
            }
            if let Some(from) = &compare {
                assert_eq!(std::fs::read_to_string(from.join(&file)).expect("read"), wgsl, "{file}");
            }
        }
    }
}
