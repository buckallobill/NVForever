//! Path mapping, classification, the index and scalar files (fork design §9 "Path mapping
//! and index", as the format was settled for #2981). Every name is invented for the tests.

use super::*;

const P: &str = "textures\\pbr\\";

fn p(rest: &str) -> String {
    format!("{P}{rest}")
}

#[test]
fn stem_drops_the_extension_whatever_it_is() {
    assert_eq!(stem_for(r"textures\walls\brick07.dds").as_deref(), Some(r"textures\pbr\walls\brick07"));
    assert_eq!(stem_for(r"textures\walls\brick07.tga").as_deref(), Some(r"textures\pbr\walls\brick07"));
    // Only the last extension goes; a dot inside the name stays.
    assert_eq!(stem_for(r"textures\walls\brick.v2.dds").as_deref(), Some(r"textures\pbr\walls\brick.v2"));
    // No extension at all: the whole name is the stem.
    assert_eq!(stem_for(r"textures\walls\brick07").as_deref(), Some(r"textures\pbr\walls\brick07"));
    // Nothing left of the name.
    assert_eq!(stem_for(r"textures\walls\.dds"), None);
    assert_eq!(stem_for(r"textures\walls\"), None);
    assert_eq!(stem_for(""), None);
}

#[test]
fn stem_takes_every_path_form_the_engine_takes() {
    let want = Some(r"textures\pbr\props\crate_a".to_string());
    for raw in [
        r"textures\props\crate_a.dds",
        r"Textures\Props\Crate_A.DDS",
        "textures/props/crate_a.dds",
        r"textures\\props\crate_a.dds",
        r"\textures\props\crate_a.dds",
        r"data\textures\props\crate_a.dds",
        r"C:\Games\Somewhere\Data\Textures\props\crate_a.dds",
        // As a NIF may name it, without the `textures` folder.
        r"props\crate_a.dds",
    ] {
        assert_eq!(stem_for(raw), want, "{raw}");
    }
}

#[test]
fn console_paths_are_kept_as_given() {
    // The `\xbox\` -> `\pc\` rewrite is the caller's (resolved_path, only when the PC
    // diffuse exists); the stem follows the key it is handed.
    assert_eq!(stem_for(r"textures\signs\xbox\board01.dds").as_deref(), Some(r"textures\pbr\signs\xbox\board01"));
    assert_eq!(stem_for(r"textures\signs\pc\board01.dds").as_deref(), Some(r"textures\pbr\signs\pc\board01"));
    let index = PbrIndex::build([p(r"signs\pc\board01_orm.dds")]);
    assert_eq!(index.lookup(r"textures\signs\pc\board01.dds").map(|f| f.stem), Some(p(r"signs\pc\board01")));
    // An unresolved console key (its PC diffuse absent) is not redirected by a PC set.
    assert_eq!(index.lookup(r"textures\signs\xbox\board01.dds"), None);
}

#[test]
fn member_paths_and_the_diffuse_stem() {
    let stem = stem_for(r"textures\walls\brick07.dds").unwrap();
    assert_eq!(member_path(&stem, Member::Orm), p(r"walls\brick07_orm.dds"));
    assert_eq!(member_path(&stem, Member::Normal), p(r"walls\brick07_n.dds"));
    assert_eq!(member_path(&stem, Member::Height), p(r"walls\brick07_p.dds"));
    assert_eq!(member_path(&stem, Member::Scalars), p(r"walls\brick07.toml"));
    assert_eq!(member_path(&stem, Member::Albedo), p(r"walls\brick07_albedo.dds"));
    assert_eq!(diffuse_stem(&stem).as_deref(), Some(r"textures\walls\brick07"));
    assert_eq!(diffuse_stem(r"textures\walls\brick07"), None);
    // Every member classifies back to its stem.
    for m in Member::ALL {
        assert_eq!(classify(&member_path(&stem, m)), Some((stem.clone(), m)));
    }
}

#[test]
fn classification_peels_exactly_one_suffix() {
    let c = |rest: &str| classify(&p(rest));
    assert_eq!(c("foo_orm.dds"), Some((p("foo"), Member::Orm)));
    assert_eq!(c("foo_n.dds"), Some((p("foo"), Member::Normal)));
    assert_eq!(c("foo_p.dds"), Some((p("foo"), Member::Height)));
    assert_eq!(c("foo.toml"), Some((p("foo"), Member::Scalars)));
    assert_eq!(c("foo_albedo.dds"), Some((p("foo"), Member::Albedo)));
    // Never twice: these belong to a diffuse whose own name ends `_n`.
    assert_eq!(c("foo_n_orm.dds"), Some((p("foo_n"), Member::Orm)));
    assert_eq!(c("foo_n_n.dds"), Some((p("foo_n"), Member::Normal)));
    assert_eq!(c("foo_orm_p.dds"), Some((p("foo_orm"), Member::Height)));
    assert_eq!(c("foo_p.toml"), Some((p("foo_p"), Member::Scalars)));
    // Case and slashes of the path do not matter.
    assert_eq!(classify("Textures/PBR/Walls/Foo_ORM.DDS"), Some((p(r"walls\foo"), Member::Orm)));
    // Unmatched: a bare name (no plain-name albedo), other extensions, empty names, other
    // folders.
    for rest in ["foo.dds", "foo.tga", "foo_orm.png", "foo_n.tga", "_orm.dds", "_n.dds", r"walls\_p.dds", ".toml", "foo_orm.dds.bak", "foo_s.dds"] {
        assert_eq!(c(rest), None, "{rest}");
    }
    assert_eq!(classify(r"textures\walls\foo_orm.dds"), None);
    assert_eq!(classify(r"textures\pbrx\foo_orm.dds"), None);
}

#[test]
fn folders_whose_names_end_in_a_suffix_are_left_alone() {
    // Only the final path component is peeled; a folder named like a member is a folder.
    for (diffuse, stem) in [
        (r"textures\walls_n\brick.dds", r"textures\pbr\walls_n\brick"),
        (r"textures\walls_orm.dds\brick.dds", r"textures\pbr\walls_orm.dds\brick"),
        (r"textures\a.toml\b_p\brick_n.tga", r"textures\pbr\a.toml\b_p\brick_n"),
    ] {
        assert_eq!(stem_for(diffuse).as_deref(), Some(stem), "{diffuse}");
        for m in Member::ALL {
            assert_eq!(classify(&member_path(stem, m)), Some((stem.to_string(), m)), "{stem} {m:?}");
        }
    }
    let index = PbrIndex::build([p(r"walls_n\brick_orm.dds")]);
    assert_eq!(index.lookup(r"textures\walls_n\brick.dds").map(|f| f.stem), Some(p(r"walls_n\brick")));
    // A file directly under such a folder with no suffix of its own is unmatched.
    assert_eq!(classify(&p(r"walls_n\brick.dds")), None);
    assert_eq!(classify(&p(r"walls_orm.dds\")), None);
}

#[test]
fn index_states_and_counts() {
    let index = PbrIndex::build([
        // Full set.
        p(r"walls\a_orm.dds"),
        p(r"walls\a_n.dds"),
        p(r"walls\a_p.dds"),
        p(r"walls\a.toml"),
        // ORM only: authored.
        p(r"walls\b_orm.dds"),
        // Height only: valid.
        p(r"walls\c_p.dds"),
        // These alone activate nothing.
        p(r"walls\d_n.dds"),
        p(r"walls\e.toml"),
        p(r"walls\f_albedo.dds"),
        // Unmatched.
        p(r"walls\g.dds"),
        p(r"readme.txt"),
        // Outside the folder: not counted at all.
        r"textures\walls\a.dds".to_string(),
        r"meshes\walls\a.nif".to_string(),
    ]);
    let c = index.counts();
    assert_eq!(
        c,
        Counts { files: 11, sets: 6, authored: 2, height_only: 1, incomplete: 3, orm: 2, normal: 2, height: 2, scalars: 2, albedo: 1, unmatched: 2 }
    );
    assert_eq!(c.active(), 3);
    assert_eq!(index.unmatched(), [p("readme.txt"), p(r"walls\g.dds")].as_slice());
    let state = |stem: &str| index.get(&p(stem)).map(|f| f.state());
    assert_eq!(state(r"walls\a"), Some(SetState::Authored));
    assert_eq!(state(r"walls\b"), Some(SetState::Authored));
    assert_eq!(state(r"walls\c"), Some(SetState::HeightOnly));
    assert_eq!(state(r"walls\d"), Some(SetState::Incomplete));
    assert_eq!(state(r"walls\f"), Some(SetState::Incomplete));
    assert_eq!(state(r"walls\g"), None);
    let a = index.get(&p(r"walls\a")).unwrap();
    assert_eq!(a.members().collect::<Vec<_>>(), [Member::Orm, Member::Normal, Member::Height, Member::Scalars]);
    assert!(!index.is_empty());
    assert_eq!(
        index.summary(),
        "authored materials: 3 sets under textures\\pbr\\ (2 with _orm, 1 height only; files: 2 _orm, 2 _n, 2 _p, 2 .toml, 1 _albedo reserved), 3 incomplete sets and 2 unmatched files ignored"
    );
}

#[test]
fn index_normalises_and_counts_a_path_once() {
    let index = PbrIndex::build(["Textures/PBR/Walls/A_ORM.dds", r"textures\pbr\walls\a_orm.dds", r"textures\\pbr\walls\a_n.dds"]);
    assert_eq!(index.counts().files, 2);
    assert_eq!(index.counts().orm, 1);
    assert_eq!(index.sets().map(|(s, f)| (s.to_string(), f.state())).collect::<Vec<_>>(), [(p(r"walls\a"), SetState::Authored)]);
    assert!(PbrIndex::build(Vec::<String>::new()).is_empty());
    assert!(PbrIndex::default().lookup(r"textures\walls\a.dds").is_none());
}

#[test]
fn lookup_finds_active_sets_only() {
    let index = PbrIndex::build([p(r"walls\a_orm.dds"), p(r"walls\a_n.dds"), p(r"walls\c_p.dds"), p(r"walls\d_n.dds"), p(r"walls\d.toml"), p(r"walls\f_albedo.dds")]);
    let a = index.lookup(r"Textures\Walls\A.dds").unwrap();
    assert_eq!(a.stem, p(r"walls\a"));
    assert_eq!(a.state(), SetState::Authored);
    assert!(!a.first_person_fallback);
    assert_eq!(a.path(Member::Orm), Some(p(r"walls\a_orm.dds")));
    assert_eq!(a.path(Member::Normal), Some(p(r"walls\a_n.dds")));
    assert_eq!(a.path(Member::Height), None);
    // A `.tga` diffuse shares the extension-less stem.
    assert_eq!(index.lookup(r"textures\walls\a.tga").map(|f| f.stem), Some(p(r"walls\a")));
    assert_eq!(index.lookup(r"textures\walls\c.dds").map(|f| f.state()), Some(SetState::HeightOnly));
    // `_n`, `.toml` or the reserved `_albedo` alone: nothing.
    assert_eq!(index.lookup(r"textures\walls\d.dds"), None);
    assert_eq!(index.lookup(r"textures\walls\f.dds"), None);
    assert_eq!(index.lookup(r"textures\walls\none.dds"), None);
}

#[test]
fn first_person_falls_back_to_the_plain_set() {
    let index = PbrIndex::build([p(r"weapons\gun\blaster01_orm.dds"), p(r"weapons\gun\1stpersonrifle02_orm.dds"), p(r"weapons\gun\rifle02_orm.dds"), p(r"weapons\gun\1stpersonpistol03_n.dds"), p(r"weapons\gun\pistol03_p.dds")]);
    // No twin set: the plain one.
    let f = index.lookup(r"textures\weapons\gun\1stPersonBlaster01.dds").unwrap();
    assert_eq!((f.stem.as_str(), f.first_person_fallback), (p(r"weapons\gun\blaster01").as_str(), true));
    // The twin has its own set: that one.
    let f = index.lookup(r"textures\weapons\gun\1stpersonrifle02.dds").unwrap();
    assert_eq!((f.stem.as_str(), f.first_person_fallback), (p(r"weapons\gun\1stpersonrifle02").as_str(), false));
    // The twin's set is incomplete: the plain set is used.
    let f = index.lookup(r"textures\weapons\gun\1stpersonpistol03.dds").unwrap();
    assert_eq!((f.stem.as_str(), f.state(), f.first_person_fallback), (p(r"weapons\gun\pistol03").as_str(), SetState::HeightOnly, true));
    // Neither: nothing. A plain diffuse never takes a twin's set.
    assert_eq!(index.lookup(r"textures\weapons\gun\1stpersonother.dds"), None);
    assert_eq!(index.lookup(r"textures\weapons\gun\1stperson.dds"), None);
    let twin_only = PbrIndex::build([p(r"weapons\gun\1stpersonsmg04_orm.dds")]);
    assert_eq!(twin_only.lookup(r"textures\weapons\gun\smg04.dds"), None);
}

#[test]
fn scalars_valid() {
    let f = parse_scalars(b"parallax_depth = 0.05\nroughness_scale = 0.8\nreflectance = 0\n");
    assert_eq!(f.scalars, Scalars { parallax_depth: Some(0.05), roughness_scale: Some(0.8), reflectance: Some(0.0), metal_gain: None });
    assert!(f.warnings.is_empty(), "{:?}", f.warnings);
    // An empty file, and one with a byte order mark and a comment.
    let empty = parse_scalars(b"");
    assert_eq!((empty.scalars, empty.warnings.len()), (Scalars::default(), 0));
    assert_eq!(empty.scalars.roughness_scale_or_default(), DEFAULT_ROUGHNESS_SCALE);
    assert_eq!(empty.scalars.reflectance_or_default(), DEFAULT_REFLECTANCE);
    assert_eq!(empty.scalars.parallax_depth_or_default(), DEFAULT_PARALLAX_DEPTH);
    assert_eq!(f.scalars.parallax_depth_or_default(), 0.05);
    assert!(PARALLAX_DEPTH_RANGE.contains(&DEFAULT_PARALLAX_DEPTH));
    let bom = parse_scalars(b"\xEF\xBB\xBF# metal sheet\nreflectance = 0.25\n");
    assert_eq!((bom.scalars.reflectance, bom.warnings.len()), (Some(0.25), 0));
}

#[test]
fn scalars_unknown_keys_and_wrong_types_warn() {
    let f = parse_scalars(b"normal_strength = 2.0\nReflectance = 0.3\nroughness_scale = \"rough\"\nreflectance = 0.4\n[extra]\nx = 1\n");
    assert_eq!(f.scalars, Scalars { parallax_depth: None, roughness_scale: None, reflectance: Some(0.4), metal_gain: None });
    assert_eq!(
        f.warnings,
        [
            "unknown key `Reflectance`: ignored",
            "unknown key `extra`: ignored",
            "unknown key `normal_strength`: ignored",
            "`roughness_scale` is a string, not a number: ignored",
        ]
    );
    let nan = parse_scalars(b"parallax_depth = nan\nreflectance = inf\n");
    assert_eq!(nan.scalars, Scalars::default());
    assert_eq!(nan.warnings.len(), 2);
}

#[test]
fn scalars_out_of_range_are_clamped() {
    let f = parse_scalars(b"parallax_depth = 1.5\nroughness_scale = -1\nreflectance = 1.2\n");
    assert_eq!(f.scalars, Scalars { parallax_depth: Some(0.08), roughness_scale: Some(0.0), reflectance: Some(1.0), metal_gain: None });
    assert_eq!(
        f.warnings,
        ["`parallax_depth` = 1.5 is outside 0 to 0.08: clamped to 0.08", "`reflectance` = 1.2 is outside 0 to 1: clamped to 1", "`roughness_scale` = -1 is outside 0 to 2: clamped to 0",]
    );
    // The ends of a range are inside it, 0.08 too (judged in f32, the type it is kept in).
    let ends = parse_scalars(b"parallax_depth = 0.08\nroughness_scale = 2\nreflectance = 1.0\n");
    assert!(ends.warnings.is_empty(), "{:?}", ends.warnings);
    assert_eq!(ends.scalars.parallax_depth, Some(0.08));
    // The old upper end (0.25) and the depths between are clamped now.
    for text in ["0.25", "0.1"] {
        let f = parse_scalars(format!("parallax_depth = {text}\n").as_bytes());
        assert_eq!(f.scalars.parallax_depth, Some(0.08), "{text}");
        assert_eq!(f.warnings, [format!("`parallax_depth` = {text} is outside 0 to 0.08: clamped to 0.08")], "{text}");
    }
    assert_eq!(*PARALLAX_DEPTH_RANGE.end(), 0.08);
}

#[test]
fn scalars_not_toml_are_ignored() {
    for bytes in [&b"reflectance: 0.5"[..], b"reflectance = = 1", b"{\"reflectance\": 0.5}"] {
        let f = parse_scalars(bytes);
        assert_eq!(f.scalars, Scalars::default());
        assert_eq!(f.warnings.len(), 1);
        assert!(f.warnings[0].starts_with("not TOML ("), "{:?}", f.warnings);
        assert!(f.warnings[0].ends_with("): ignored"), "{:?}", f.warnings);
        assert!(f.unreadable);
    }
    // Read files are not unreadable, warnings or not.
    assert!(!parse_scalars(b"normal_strength = 2.0\n").unreadable);
    assert!(!parse_scalars(b"").unreadable);
    let f = parse_scalars(b"reflectance = 0.5\xff\n");
    assert!(f.unreadable);
    assert_eq!((f.scalars, f.warnings), (Scalars::default(), vec!["not UTF-8 text: ignored".to_string()]));
}

#[test]
fn scalars_metal_gain_reads_clamps_and_defaults() {
    let f = parse_scalars(b"metal_gain = 6\n");
    assert_eq!((f.scalars.metal_gain, f.warnings.len()), (Some(6.0), 0));
    // Set in the file: the file's; unset: 12.
    assert_eq!(f.scalars.metal_gain_or_default(), 6.0);
    assert_eq!(Scalars::default().metal_gain_or_default(), DEFAULT_METAL_GAIN);
    assert_eq!(DEFAULT_METAL_GAIN, 12.0);
    assert!(METAL_GAIN_RANGE.contains(&DEFAULT_METAL_GAIN));
    // Out of range: clamped with a warning; the ends are inside.
    let low = parse_scalars(b"metal_gain = 0.5\n");
    assert_eq!(low.scalars.metal_gain, Some(1.0));
    assert_eq!(low.warnings, ["`metal_gain` = 0.5 is outside 1 to 40: clamped to 1"]);
    let high = parse_scalars(b"metal_gain = 100\n");
    assert_eq!(high.scalars.metal_gain, Some(40.0));
    assert_eq!(high.warnings, ["`metal_gain` = 100 is outside 1 to 40: clamped to 40"]);
    let ends = parse_scalars(b"metal_gain = 1\n");
    assert!(ends.warnings.is_empty() && ends.scalars.metal_gain == Some(1.0));
    assert!(parse_scalars(b"metal_gain = 40.0\n").warnings.is_empty());
    // Not a number: ignored with a warning, so the default applies.
    let word = parse_scalars(b"metal_gain = \"steel\"\n");
    assert_eq!(word.scalars.metal_gain, None);
    assert_eq!(word.warnings, ["`metal_gain` is a string, not a number: ignored"]);
}

// The shared decisions (`height`, `shape`, `ground`, `orm_refusal`). Files built here, no
// game data.

use crate::ground::{ground_alpha, GroundAlpha, ALPHA_HEIGHT_RANGE};
use crate::height::{height_alpha, height_gate, AlphaClass, HeightInputs, HeightSkip};
use crate::shape::{game_height_slot, is_decal, nif_alpha, parallax_flag, refracts, stencil_double_sided, NifAlpha};

fn opaque_inputs() -> HeightInputs {
    HeightInputs { unlit: false, refract: false, holes: false, alpha: AlphaClass::Opaque, mask_switch: false, double_sided: false, decal: false, tangents: true }
}

#[test]
fn the_height_gate_names_the_first_failing_test() {
    let ok = opaque_inputs();
    assert_eq!(height_gate(&ok), Ok(()));
    for (i, why) in [
        (HeightInputs { unlit: true, ..ok }, HeightSkip::Other),
        (HeightInputs { refract: true, ..ok }, HeightSkip::Other),
        (HeightInputs { holes: true, ..ok }, HeightSkip::Other),
        (HeightInputs { alpha: AlphaClass::Tested, ..ok }, HeightSkip::AlphaTested),
        (HeightInputs { alpha: AlphaClass::Blended, ..ok }, HeightSkip::Blended),
        (HeightInputs { double_sided: true, ..ok }, HeightSkip::DoubleSided),
        (HeightInputs { decal: true, ..ok }, HeightSkip::Decal),
        (HeightInputs { tangents: false, ..ok }, HeightSkip::NoTangents),
        // The order: refraction before the alpha, the alpha before double-sided and decal.
        (HeightInputs { refract: true, alpha: AlphaClass::Blended, ..ok }, HeightSkip::Other),
        (HeightInputs { alpha: AlphaClass::Blended, double_sided: true, decal: true, ..ok }, HeightSkip::Blended),
        (HeightInputs { double_sided: true, decal: true, tangents: false, ..ok }, HeightSkip::DoubleSided),
    ] {
        assert_eq!(height_gate(&i), Err(why), "{i:?}");
    }
    // The alpha-tested switch lets cut-outs through, never blends.
    assert_eq!(height_gate(&HeightInputs { alpha: AlphaClass::Tested, mask_switch: true, ..ok }), Ok(()));
    assert_eq!(height_alpha(AlphaClass::Blended, true), Err(HeightSkip::Blended));
    let names: std::collections::BTreeSet<&str> = HeightSkip::ALL.iter().map(|s| s.name()).collect();
    assert_eq!(names.len(), HeightSkip::ALL.len(), "names are distinct");
}

#[test]
fn nif_alpha_flags_map_to_modes() {
    // 0x10ED: blend SRC_ALPHA / INV_SRC_ALPHA, no test; 0x12EC: test GREATER, no blend.
    assert_eq!(nif_alpha(0x10ED, 0), NifAlpha::Blend);
    assert_eq!(nif_alpha(0x12EC, 128), NifAlpha::Mask(128.5 / 255.0));
    // GREATER_EQUAL (6) keeps the threshold.
    assert_eq!(nif_alpha(0x200 | 6 << 10, 128), NifAlpha::Mask(128.0 / 255.0));
    // Test function GREATER (4 in bits 10-12) moves the cut half a step up.
    assert_eq!(nif_alpha(0x200 | 4 << 10, 127), NifAlpha::Mask(127.5 / 255.0));
    // Blend and test: tested from the cut up, blended below.
    assert_eq!(nif_alpha(0x12ED, 64), NifAlpha::Mask(64.5 / 255.0));
    assert_eq!(nif_alpha(0x12ED, 63), NifAlpha::Blend);
    // Destination ONE adds; a source of ZERO or DEST_COLOR multiplies.
    assert_eq!(nif_alpha(1 | 6 << 1, 0), NifAlpha::Add);
    assert_eq!(nif_alpha(1 | 1 << 1 | 2 << 5, 0), NifAlpha::Multiply);
    assert_eq!(nif_alpha(1 | 4 << 1 | 2 << 5, 0), NifAlpha::Multiply);
    assert_eq!(nif_alpha(0, 0), NifAlpha::Opaque);
    assert_eq!(NifAlpha::Mask(0.5).class(), AlphaClass::Tested);
    assert_eq!(NifAlpha::Add.class(), AlphaClass::Blended);
}

#[test]
fn shader_flags_and_slot_three() {
    assert!(parallax_flag(1 << 11) && !parallax_flag(1 << 28));
    assert!(is_decal(1 << 26) && is_decal(1 << 27) && !is_decal(1 << 25));
    assert!(refracts(1 << 15) && !refracts(1 << 16));
    let slots: Vec<String> = ["d.dds", "d_n.dds", "", "d_p.dds"].iter().map(|s| s.to_string()).collect();
    assert_eq!(game_height_slot(&slots, true, false), Some("d_p.dds"));
    assert_eq!(game_height_slot(&slots, false, false), None);
    assert_eq!(game_height_slot(&slots, true, true), None, "an unlit shape draws none");
    assert_eq!(game_height_slot(&slots[..3], true, false), None);
    assert!(stencil_double_sided(3) && !stencil_double_sided(2) && stencil_double_sided(7));
}

#[test]
fn skin_eyes_and_hair_are_read_and_take_no_game_height_map() {
    use crate::height::{game_height_part, ActorPart};
    use crate::shape::{hair_flag, is_eye_shape, skin_shader};
    // The readers: shader type 14, flag 18, flag 17 or an eye path in slot 0 or 4.
    assert!(skin_shader(Some(14)) && !skin_shader(Some(1)) && !skin_shader(None));
    assert!(hair_flag(1 << 18) && !hair_flag(1 << 17));
    assert!(is_eye_shape(1 << 17, &[]));
    assert!(is_eye_shape(0, &[r"Textures\Characters\Eyes\EyeBrown.dds".into()]));
    let slots: Vec<String> = ["", "", "", "", r"textures\effects\eyecubemap.dds"].iter().map(|s| s.to_string()).collect();
    assert!(is_eye_shape(0, &slots));
    assert!(!is_eye_shape(1 << 7, &[r"textures\clutter\metal\tincan.dds".into()]));
    // The rule (#5134): none of the three draws the game's height map, named in this order.
    assert_eq!(game_height_part(false, false, false), Ok(()));
    assert_eq!(game_height_part(true, false, false), Err(ActorPart::Skin));
    assert_eq!(game_height_part(false, true, false), Err(ActorPart::Eye));
    assert_eq!(game_height_part(false, false, true), Err(ActorPart::Hair));
    assert_eq!(game_height_part(true, true, true), Err(ActorPart::Skin));
    assert_eq!(game_height_part(false, true, true), Err(ActorPart::Eye));
    // Their names are distinct from each other and from the gate's.
    let names: std::collections::BTreeSet<&str> = ActorPart::ALL.iter().map(|p| p.name()).chain(HeightSkip::ALL.iter().map(|s| s.name())).collect();
    assert_eq!(names.len(), ActorPart::ALL.len() + HeightSkip::ALL.len());
}

#[test]
fn orm_refusal_takes_formats_with_three_colours() {
    use fnv_dds::Format;
    for f in [Format::Dxt1, Format::Dxt3, Format::Dxt5, Format::Bc7, Format::A8R8G8B8, Format::R5G6B5] {
        assert_eq!(orm_refusal(f), None, "{f:?}");
    }
    for f in [Format::Bc4U, Format::Bc4S, Format::Bc5U, Format::Bc5S, Format::L8, Format::A8L8] {
        assert!(orm_refusal(f).is_some(), "{f:?}");
    }
}

/// A legacy DDS file of one level: FourCC `fourcc`, `w`×`h`, then `payload`.
fn legacy_dds(fourcc: &[u8; 4], w: u32, h: u32, payload: &[u8]) -> Vec<u8> {
    let mut b = vec![0u8; 128];
    b[..4].copy_from_slice(b"DDS ");
    for (at, v) in [(4usize, 124u32), (8, 0x1007), (12, h), (16, w), (28, 1), (76, 32), (80, 4), (108, 0x1000)] {
        b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    b[84..88].copy_from_slice(fourcc);
    b.extend_from_slice(payload);
    b
}

/// A DXT5 block whose alpha endpoints are `a0` and `a1`, every texel on `a0` but the last on
/// `a1` (index 1).
fn dxt5_block(a0: u8, a1: u8) -> [u8; 16] {
    let mut blk = [0u8; 16];
    blk[0] = a0;
    blk[1] = a1;
    // Texel 15's 3-bit index sits in bits 45-47 of the 48-bit index field.
    blk[7] = 0b0010_0000;
    blk
}

#[test]
fn ground_alpha_reads_a_varying_dxt5_alpha_only() {
    let two = |a: u8, b: u8| legacy_dds(b"DXT5", 4, 4, &dxt5_block(a, b));
    assert_eq!(ground_alpha(&two(200, 200 + ALPHA_HEIGHT_RANGE)), GroundAlpha::Height { level: 0, least: 200, most: 216 });
    assert_eq!(ground_alpha(&two(200, 215)), GroundAlpha::Flat { least: 200, most: 215 });
    assert_eq!(ground_alpha(&legacy_dds(b"DXT1", 4, 4, &[0; 8])), GroundAlpha::NoAlpha);
    assert!(matches!(ground_alpha(&legacy_dds(b"DXT3", 4, 4, &[0; 16])), GroundAlpha::Refused(_)));
    assert_eq!(ground_alpha(&legacy_dds(b"DXT3", 4, 4, &[0xFF; 16])), GroundAlpha::Opaque);
    assert!(matches!(ground_alpha(&legacy_dds(b"DXT5", 6, 4, &[0; 32])), GroundAlpha::Refused(_)), "sides off the 4-texel grid");
    assert_eq!(ground_alpha(b"not a dds"), GroundAlpha::Unreadable);
}

#[test]
fn shape_alpha_rules() {
    use crate::shape::{base_alpha, blend_cut, blend_is_opaque, glow_map, Thinning, LOD_BUILDING_CUT};
    // The property wins; object LOD without one is tested; else the unlit branch, or opaque.
    assert_eq!(base_alpha(Some((0x10ED, 0)), true, None), NifAlpha::Blend);
    assert_eq!(base_alpha(None, true, Some(NifAlpha::Blend)), NifAlpha::Mask(LOD_BUILDING_CUT));
    assert_eq!(base_alpha(None, false, Some(NifAlpha::Blend)), NifAlpha::Blend);
    assert_eq!(base_alpha(None, false, None), NifAlpha::Opaque);
    // Blend and test from the cut up, vertex alpha, some vertex below 1: the cut.
    assert_eq!(blend_cut(Some((0x12ED, 128)), true, || true), Some(128.5 / 255.0));
    assert_eq!(blend_cut(Some((0x12ED, 128)), true, || false), None);
    assert_eq!(blend_cut(Some((0x12ED, 128)), false, || true), None);
    assert_eq!(blend_cut(Some((0x12EC, 128)), true, || true), None, "not blended");
    assert_eq!(blend_cut(Some((0x10ED, 0)), true, || true), None, "blended, not tested");
    // SRC_ALPHA / INV_SRC_ALPHA, nothing thinning it, an opaque texture: opaque.
    let clean = Thinning { material_alpha: 1.0, ..Thinning::default() };
    assert!(blend_is_opaque(Some((0x10ED, 0)), true, &clean, || true));
    assert!(!blend_is_opaque(Some((0x10ED, 0)), true, &clean, || false));
    assert!(!blend_is_opaque(Some((0x10ED, 0)), false, &clean, || true));
    assert!(!blend_is_opaque(Some((0x000D, 0)), true, &clean, || true), "additive");
    for t in [
        Thinning { cut: true, ..clean },
        Thinning { vertex_alpha: true, ..clean },
        Thinning { material_alpha: 0.5, ..clean },
        Thinning { animated_alpha: true, ..clean },
        Thinning { window_env: true, ..clean },
        Thinning { hair: true, ..clean },
    ] {
        assert!(!blend_is_opaque(Some((0x10ED, 0)), true, &t, || true), "{t:?}");
    }
    let slots: Vec<String> = ["d.dds", "d_n.dds", "d_g.dds"].iter().map(|s| s.to_string()).collect();
    assert_eq!(glow_map(0, &slots).as_deref(), Some("d_g.dds"));
    assert_eq!(glow_map(1 << 10, &slots), None);
    assert_eq!(glow_map(1 << 18, &slots), None);
}
