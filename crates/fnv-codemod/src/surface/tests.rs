use super::*;

const BOX: Bounds = Bounds { min: [-1.0; 3], max: [1.0; 3] };

fn layer(name: &str, strength: f32, wipe: Option<u8>) -> Layer {
    Layer { name: name.into(), strength, wipe, ..Layer::default() }
}

fn look(layers: Vec<Layer>) -> Material {
    Material { layers, ..Material::default() }
}

fn set(materials: Vec<(&str, Option<Material>)>, strengths: &[(&str, f32)]) -> SurfacePatch {
    SurfacePatch {
        materials: materials.into_iter().map(|(n, m)| (n.to_owned(), m)).collect(),
        layers: strengths.iter().map(|&(n, v)| (n.to_owned(), LayerPatch { strength: Some(v), ..LayerPatch::default() })).collect(),
    }
}

fn sample() -> SurfaceState {
    let mut s = SurfaceState::default();
    s.patch(&set(vec![
        ("skin", Some(look(vec![layer("one", 0.5, Some(0)), layer("two", 0.5, None)]))),
        ("trim", Some(look(vec![layer("two", 0.25, None)]))),
    ], &[])).unwrap();
    s
}

fn mark(at: [f32; 3]) -> Mark {
    Mark {
        id: 0, sheet: "assets/marks.png".into(), grid: [2, 2], cell: [1, 0], at,
        normal: [0.0, 1.0, 0.0], angle: 0.0, size: 0.1, strength: 1.0,
        normal_map: None, orm: None, parts: vec![],
        area: None, background: None, tint: None, brightness: 1.0, painted: false,
    }
}

/// A mark with everything one can have.
fn sign() -> Mark {
    Mark {
        sheet: r"textures\signs\a.dds".into(), grid: [1, 1], cell: [0, 0], parts: names(&["lid"]), area: Some([0.1, 0.2, 0.6, 0.9]),
        background: Some(Background { of: Ground::Color([0.5, 0.1, 0.0]), low: 0.1, high: 0.3 }), tint: Some([0.8, 0.5, 0.1]), brightness: 1.5, painted: true,
        ..mark([0.4; 3])
    }
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|&n| n.to_owned()).collect()
}

fn cell(state: &SurfaceState, at: [usize; 3]) -> [u8; GROUPS] {
    let grid = state.wipe.as_ref().unwrap();
    let Some(local) = &grid.local else { return grid.fill };
    let i = (at[0] + GRID * (at[1] + GRID * at[2])) * GROUPS;
    local.bytes()[i..i + GROUPS].try_into().unwrap()
}

#[test]
fn a_new_look_keeps_the_strengths_the_object_has() {
    let mut s = sample();
    assert_eq!(s.patch(&set(vec![], &[("two", 0.9)])).unwrap(), Dirty { strengths: true, ..Dirty::default() });
    let again = set(vec![("skin", Some(look(vec![layer("two", 0.0, None), layer("three", 0.3, None)])))], &[]);
    let dirty = s.patch(&again).unwrap();
    assert!(dirty.look && dirty.strengths);
    let strengths: Vec<_> = s.materials["skin"].layers.iter().map(|l| l.strength).collect();
    assert_eq!(strengths, [0.9, 0.3]);
    assert_eq!(s.materials["trim"].layers[0].strength, 0.9, "a name counts in every material");
    assert!(!s.patch(&again).unwrap().any(), "nothing new, nothing to draw");
    s.patch(&set(vec![("skin", None), ("trim", None)], &[])).unwrap();
    assert!(s.is_empty());
}

#[test]
fn a_layers_values_change_and_travel_without_the_look() {
    let mut s = sample();
    let before = s.clone();
    let now = LayerPatch { cutoff: Some(0.2), color: Some([0.1, 0.2, 0.3]), roughness: Some(0.9), ..LayerPatch::default() };
    let change = |now| SurfacePatch { materials: vec![], layers: vec![("two".to_owned(), now)] };
    assert_eq!(s.patch(&change(now)).unwrap(), Dirty { strengths: true, ..Dirty::default() });
    let two = &s.materials["trim"].layers[0];
    assert_eq!((two.strength, two.cutoff, two.color, two.roughness), (0.25, 0.2, [0.1, 0.2, 0.3], Some(0.9)));
    let delta = SurfaceDelta::between(&before, &s).unwrap();
    assert!(delta.materials.is_none() && delta.live.len() == 2);
    let mut copy = before.clone();
    let dirty = SurfaceDelta::unpack(&delta.pack()).unwrap().apply(&mut copy).unwrap();
    assert_eq!((dirty, &copy), (Dirty { strengths: true, ..Dirty::default() }, &s));
    for bad in [
        LayerPatch { strength: Some(1.5), ..now },
        LayerPatch { cutoff: Some(f32::NAN), ..now },
        LayerPatch { color: Some([9.0; 3]), ..now },
        LayerPatch { roughness: Some(-0.1), ..now },
    ] {
        assert!(s.patch(&change(bad)).is_err());
    }
    // A look given again brings its own values, but for the strength.
    s.patch(&set(vec![("trim", Some(look(vec![layer("two", 1.0, None)])))], &[])).unwrap();
    let two = &s.materials["trim"].layers[0];
    assert_eq!((two.strength, two.cutoff, two.roughness), (0.25, 0.5, None));
}

#[test]
fn another_base_picture_is_another_look() {
    let mut s = sample();
    let base = |path: &str| {
        let layers = vec![layer("two", 0.25, None)];
        set(vec![("trim", Some(Material { base_map: Some(path.into()), ..look(layers) }))], &[])
    };
    assert!(s.patch(&base("assets/base.png")).unwrap().look);
    assert!(!s.patch(&base("assets/base.png")).unwrap().any());
    assert!(s.patch(&base("assets/other.png")).unwrap().look);
    assert!(s.patch(&base("../base.png")).is_err());
}

#[test]
fn a_parts_marks_go_together() {
    let mut s = SurfaceState::default();
    for parts in [&["body"][..], &["body", "lid"], &["body", "lid", "latch"], &[]] {
        s.add_mark(Mark { parts: names(parts), ..mark([0.0; 3]) }).unwrap();
    }
    assert!(!s.remove_marks(&MarkFilter::Part("li".into())).unwrap().any());
    assert!(s.remove_marks(&MarkFilter::Part("lid".into())).unwrap().marks);
    assert_eq!(s.marks.iter().map(|m| m.id).collect::<Vec<_>>(), [1, 4]);
    assert!(s.remove_marks(&MarkFilter::Part(String::new())).is_err());
}

#[test]
fn a_mark_keeps_the_innermost_names_that_are_good() {
    let mut parts: Vec<String> = (0..10).map(|i| format!("n{i}")).collect();
    parts.insert(9, "x".repeat(MAX_NAME_BYTES + 1));
    let hit = SpaceHit { at: [0.0; 3], normal: [0.0, 1.0, 0.0], per_unit: 1.0, bounds: BOX, parts };
    assert_eq!(hit.mark_parts(), (2..10).map(|i| format!("n{i}")).collect::<Vec<_>>());
}

#[test]
fn a_refused_call_changes_nothing() {
    let mut s = sample();
    let before = s.clone();
    let e = s.patch(&set(vec![("skin", None)], &[("one", 0.1)])).unwrap_err();
    assert_eq!(e.kind, SurfaceErrorKind::NotFound);
    let crowd = (0..MAX_LAYERS_PER_MATERIAL).map(|i| layer(&format!("l{i}"), 1.0, None)).collect::<Vec<_>>();
    let many: Vec<String> = (0..5).map(|i| format!("m{i}")).collect();
    let e = s.patch(&set(many.iter().map(|m| (m.as_str(), Some(look(crowd.clone())))).collect(), &[])).unwrap_err();
    assert_eq!(e.kind, SurfaceErrorKind::Invalid);
    assert_eq!(s, before);
}

#[test]
fn values_out_of_bounds_are_refused() {
    let map = |i: usize| Mask::Map { map: format!("assets/m{i}.png"), channel: 0, uv: 0 };
    let tile = Tile { color: "assets/t.png".into(), normal: None, roughness: None, size: 1.0 };
    let base = layer("a", 1.0, None);
    let bad = [
        Layer { name: String::new(), ..base.clone() },
        Layer { name: "a\n".into(), ..base.clone() },
        Layer { strength: f32::NAN, ..base.clone() },
        Layer { strength: 1.5, ..base.clone() },
        Layer { softness: 0.0, ..base.clone() },
        Layer { color: [-1.0, 0.0, 0.0], ..base.clone() },
        Layer { wipe: Some(4), ..base.clone() },
        Layer { mask: Mask::Map { map: "../m.png".into(), channel: 0, uv: 0 }, ..base.clone() },
        Layer { mask: Mask::Map { map: "assets/m.png".into(), channel: 4, uv: 0 }, ..base.clone() },
        Layer { mask: Mask::Height { low: 1.0, high: 1.0 }, ..base.clone() },
        Layer { tile: Some(Tile { size: 0.0, ..tile.clone() }), ..base.clone() },
    ];
    for l in bad {
        assert!(l.validate().is_err(), "{l:?}");
    }
    assert!(look(vec![base.clone(), base.clone()]).validate().is_err(), "one name twice");
    let maps = |n| look((0..n).map(|i| Layer { mask: map(i), ..layer(&i.to_string(), 1.0, None) }).collect());
    assert!(maps(MAX_MASK_MAPS).validate().is_ok());
    assert!(maps(MAX_MASK_MAPS + 1).validate().is_err());
    let tiles = |n: usize| look((0..n).map(|i| Layer { tile: Some(tile.clone()), ..layer(&i.to_string(), 1.0, None) }).collect());
    assert!(tiles(MAX_TILES).validate().is_ok());
    assert!(tiles(MAX_TILES + 1).validate().is_err());
    for m in [
        Mark { cell: [2, 0], ..mark([0.0; 3]) },
        Mark { normal: [0.0; 3], ..mark([0.0; 3]) },
        Mark { at: [f32::INFINITY, 0.0, 0.0], ..mark([0.0; 3]) },
        Mark { sheet: "marks.png".into(), ..mark([0.0; 3]) },
        Mark { normal_map: Some("../relief.png".into()), ..mark([0.0; 3]) },
        Mark { orm: Some("assets/orm.txt".into()), ..mark([0.0; 3]) },
        Mark { parts: vec![String::new()], ..mark([0.0; 3]) },
        Mark { parts: vec!["p".into(); MAX_MARK_PARTS + 1], ..mark([0.0; 3]) },
    ] {
        assert!(m.validate().is_err(), "{m:?}");
    }
    let dark = |low, high| Some(Background { of: Ground::Dark, low, high });
    let game = Mark { sheet: "Textures/signs/a.DDS".into(), grid: [1, 1], cell: [0, 0], ..mark([0.0; 3]) };
    let cut = Mark { area: Some([0.1, 0.0, 0.5, 1.0]), background: dark(0.2, 0.4), tint: Some([0.5; 3]), painted: true, ..game.clone() };
    assert_eq!((game.validate(), cut.validate()), (Ok(()), Ok(())));
    for m in [
        Mark { sheet: r"textures\..\a.dds".into(), ..game.clone() },
        Mark { sheet: r"textures\\a.dds".into(), ..game.clone() },
        Mark { sheet: r"textures\a.png".into(), ..game.clone() },
        Mark { sheet: r"textures\c:a.dds".into(), ..game.clone() },
        Mark { sheet: r"meshes\a.dds".into(), ..game.clone() },
        Mark { orm: Some("assets/orm.png".into()), ..game.clone() },
        Mark { area: Some([0.5, 0.0, 0.5, 1.0]), ..game.clone() },
        Mark { area: Some([0.0, 0.0, 1.0, 1.5]), ..game.clone() },
        Mark { grid: [2, 2], ..cut.clone() },
        Mark { background: dark(0.4, 0.4), ..game.clone() },
        Mark { tint: Some([f32::NAN; 3]), ..game.clone() },
        Mark { brightness: 5.0, ..game },
    ] {
        assert!(m.validate().is_err(), "{m:?}");
    }
    assert_eq!(direction([0.0; 3]), None);
    assert_eq!(direction([0.0, 0.0, 1e30]), Some([0.0, 0.0, 1.0]));
}

#[test]
fn a_spot_wipes_its_group_where_it_is_and_nowhere_else() {
    let mut s = sample();
    let dirty = s.wipe_spot(1, [0.5, 0.0, 0.0], 0.3, 0.25, BOX).unwrap();
    let part = dirty.wipe.unwrap();
    assert!(part.min[0] > 16 && part.max[0] < 31, "{part:?}");
    assert_eq!(cell(&s, [24, 16, 16]), [191, 255, 255, 255]);
    assert_eq!(cell(&s, [7, 16, 16]), [255; 4], "the other side is untouched");
    for _ in 0..4 {
        s.wipe_spot(1, [0.5, 0.0, 0.0], 0.3, 0.25, BOX).unwrap();
    }
    assert_eq!(cell(&s, [24, 16, 16])[0], 0);
    assert!(!s.wipe_spot(1, [0.5, 0.0, 0.0], 0.01, 0.25, BOX).unwrap().any(), "already clean");
    s.wipe_all(&names(&["one"]), -1.0).unwrap();
    assert_eq!(s.wipe, None, "all back: no grid to keep or draw");
    assert!(!s.wipe_spot(1, [0.0; 3], 0.3, -0.5, BOX).unwrap().any(), "nothing to put back");
    assert_eq!(s.wipe, None);
    s.wipe_spot(1, [0.0; 3], 0.001, 1.0, BOX).unwrap();
    assert_eq!(cell(&s, [16; 3])[0], 0, "a spot smaller than a cell still wipes the one it is in");
    assert!(s.wipe_spot(1 << 4, [0.0; 3], 0.3, 0.5, BOX).is_err());
    assert!(s.wipe_spot(1, [0.0; 3], 0.3, 0.5, Bounds { min: [0.0; 3], max: [0.0; 3] }).is_err());
}

#[test]
fn wiping_it_all_uses_the_grid_for_grouped_layers_and_the_strength_for_others() {
    let mut s = sample();
    let dirty = s.wipe_all(&names(&["one", "two"]), 0.2).unwrap();
    assert!(dirty.strengths && dirty.wipe == Some(CellBox::ALL));
    assert_eq!(s.wipe.as_ref().unwrap().fill, [204, 255, 255, 255]);
    assert!(s.wipe.as_ref().unwrap().local.is_none(), "no cells for a whole object");
    assert_eq!(s.materials["skin"].layers[0].strength, 0.5);
    assert!((s.materials["skin"].layers[1].strength - 0.3).abs() < 1e-6);
    assert!((s.materials["trim"].layers[0].strength - 0.05).abs() < 1e-6);
    assert_eq!(s.wipe_all(&names(&["none"]), 0.2).unwrap_err().kind, SurfaceErrorKind::NotFound);
    s.wipe_spot(1, [0.5; 3], 0.2, 1.0, BOX).unwrap();
    assert_eq!(cell(&s, [0; 3])[0], 204, "cells start from what was left");
    s.wipe_all(&names(&["one"]), 1.0).unwrap();
    assert_eq!(*s.wipe.as_ref().unwrap(), WipeGrid { fill: [0, 255, 255, 255], local: None });
}

#[test]
fn a_painted_mark_outlives_those_that_pass_over_it() {
    let mut s = SurfaceState::default();
    s.add_mark(Mark { painted: true, ..mark([0.0; 3]) }).unwrap();
    for _ in 0..MAX_MARKS + 1 {
        s.add_mark(mark([0.0; 3])).unwrap();
    }
    assert_eq!(s.marks.len(), MAX_MARKS);
    assert_eq!((s.marks[0].id, s.marks[0].painted, s.marks[1].id), (1, true, 4));
    assert_eq!(SurfaceState::unpack(&s.pack()).unwrap(), s);
    // Where all are painted, a new one still finds room.
    let mut s = SurfaceState::default();
    for _ in 0..MAX_MARKS {
        s.add_mark(Mark { painted: true, ..mark([0.0; 3]) }).unwrap();
    }
    let (id, _) = s.add_mark(mark([0.0; 3])).unwrap();
    assert_eq!((s.marks.len(), s.marks[0].id, s.marks.last().map(|m| m.id)), (MAX_MARKS, 2, Some(id)));
}

#[test]
fn marks_count_up_and_the_oldest_goes() {
    let mut s = SurfaceState::default();
    for i in 1..=MAX_MARKS as u32 + 2 {
        assert_eq!(s.add_mark(mark([i as f32, 0.0, 0.0])).unwrap().0, i);
    }
    assert_eq!(s.marks.len(), MAX_MARKS);
    assert_eq!(s.marks[0].id, 3);
    assert_eq!(s.set_mark(1, &MarkPatch::default()).unwrap_err().kind, SurfaceErrorKind::NotFound);
    assert!(s.set_mark(3, &MarkPatch { strength: Some(0.5), ..MarkPatch::default() }).unwrap().marks);
    assert!(s.set_mark(3, &MarkPatch { strength: Some(5.0), ..MarkPatch::default() }).is_err());
    s.remove_marks(&MarkFilter::Near { at: [4.0, 0.0, 0.0], radius: 1.0 }).unwrap();
    assert_eq!(s.marks[0].id, 6);
    s.remove_marks(&MarkFilter::Id(6)).unwrap();
    assert!(s.remove_marks(&MarkFilter::Id(6)).is_err());
    s.remove_marks(&MarkFilter::All).unwrap();
    assert!(s.is_empty());
    assert_eq!(s.add_mark(mark([0.0; 3])).unwrap().0, MAX_MARKS as u32 + 3, "an id is never used again");
}

fn busy() -> SurfaceState {
    let mut s = sample();
    s.wipe_spot(1, [0.5, 0.1, 0.0], 0.4, 0.37, BOX).unwrap();
    s.wipe_spot(1, [0.2, 0.1, 0.3], 0.3, 0.8, BOX).unwrap();
    s.add_mark(mark([0.1; 3])).unwrap();
    s.add_mark(mark([0.2; 3])).unwrap();
    s
}

fn signed() -> SurfaceState {
    let mut s = SurfaceState::default();
    s.add_mark(sign()).unwrap();
    s
}

#[test]
fn a_packed_state_comes_back_and_stays_small() {
    let s = busy();
    let bytes = s.pack();
    assert!(bytes.len() < 5000, "{}", bytes.len());
    assert_eq!(SurfaceState::unpack(&bytes).unwrap(), s);
    let s = signed();
    assert_eq!(SurfaceState::unpack(&s.pack()).unwrap(), s);
    let mut there = SurfaceState::default();
    let delta = SurfaceDelta::between(&there, &s).unwrap().pack();
    SurfaceDelta::unpack(&delta).unwrap().apply(&mut there).unwrap();
    assert_eq!(there, s);
}

#[test]
fn the_worst_grid_fits_and_comes_back() {
    let mut s = sample();
    s.wipe_spot(1, [0.0; 3], 0.5, 0.5, BOX).unwrap();
    // No two neighbours alike: nothing to shorten.
    let noise: Vec<u8> = (0..GRID.pow(3) * GROUPS).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    s.wipe.as_mut().unwrap().local.as_mut().unwrap().set_bytes(noise);
    let bytes = s.pack();
    assert!(bytes.len() <= MAX_PACKED_BYTES, "{}", bytes.len());
    assert_eq!(SurfaceState::unpack(&bytes).unwrap(), s);
}

#[test]
fn bytes_that_are_not_a_state_are_refused() {
    let good = busy().pack();
    assert!(SurfaceState::unpack(&[]).is_err());
    assert!(SurfaceState::unpack(&[9, 0, 0]).is_err(), "another version");
    for cut in (0..good.len()).step_by(7) {
        assert!(SurfaceState::unpack(&good[..cut]).is_err(), "cut at {cut}");
    }
    let mut long = good.clone();
    long.push(0);
    assert!(SurfaceState::unpack(&long).is_err());
    // One byte changed: refused, or a state inside every bound. Never a panic.
    for (i, v, base) in [busy(), signed()].iter().flat_map(|base| {
        let places = (0..base.pack().len()).filter(|i| *i < 400 || i % 17 == 0);
        places.flat_map(move |i| [0, 1, 127, 128, 255].map(|v| (i, v, base)))
    }) {
        let mut bytes = base.pack();
        bytes[i] = v;
        if let Ok(s) = SurfaceState::unpack(&bytes) {
            s.validate().unwrap();
        }
        if let Ok(d) = SurfaceDelta::unpack(&bytes) {
            let mut s = base.clone();
            if d.apply(&mut s).is_ok() {
                s.validate().unwrap();
            }
        }
    }
}

#[test]
fn deltas_carry_every_change_and_little_else() {
    let mut now = SurfaceState::default();
    let mut there = SurfaceState::default();
    let mut send = |now: &SurfaceState| {
        let delta = SurfaceDelta::between(&there, now)?;
        let bytes = delta.pack();
        let dirty = SurfaceDelta::unpack(&bytes).unwrap().apply(&mut there).unwrap();
        assert_eq!(&there, now);
        Some((bytes.len(), dirty))
    };
    assert_eq!(send(&now), None);
    now = busy();
    assert_eq!(send(&now).unwrap().1, Dirty::ALL);
    assert_eq!(send(&now), None);
    now.patch(&set(vec![], &[("two", 0.7)])).unwrap();
    let (len, dirty) = send(&now).unwrap();
    // A layer's live values are 23 bytes: strength, cutoff, colour, whether it has a roughness,
    // and which layer it is. Two layers changed.
    assert!(len < 64, "{len}");
    assert_eq!(dirty, Dirty { strengths: true, ..Dirty::default() });
    let hit = now.wipe_spot(1, [-0.5, 0.0, 0.0], 0.15, 0.3, BOX).unwrap().wipe;
    let (len, dirty) = send(&now).unwrap();
    assert!(len < 900, "a brush stroke is one message: {len}");
    assert_eq!(dirty.wipe, hit);
    now.remove_marks(&MarkFilter::Id(1)).unwrap();
    now.set_mark(2, &MarkPatch { strength: Some(0.1), ..MarkPatch::default() }).unwrap();
    now.add_mark(mark([0.3; 3])).unwrap();
    assert_eq!(send(&now).unwrap().1, Dirty { marks: true, ..Dirty::default() });
    now.wipe_all(&names(&["one"]), -1.0).unwrap();
    assert_eq!(send(&now).unwrap().1.wipe, Some(CellBox::ALL));
    now = SurfaceState { last_mark: now.last_mark, ..SurfaceState::default() };
    send(&now).unwrap();
}

#[test]
fn a_delta_that_does_not_fit_leaves_the_state_alone() {
    let mut other = busy();
    other.wipe_spot(1, [-0.5; 3], 0.2, 0.5, BOX).unwrap();
    let delta = SurfaceDelta::between(&busy(), &other).unwrap();
    let mut s = SurfaceState::default();
    assert!(delta.apply(&mut s).is_err());
    assert_eq!(s, SurfaceState::default());
}

#[test]
fn news_for_the_renderer_adds_up() {
    let marks = Dirty { marks: true, ..Dirty::default() };
    let one = Dirty { wipe: Some(CellBox { min: [1; 3], max: [2; 3] }), ..Dirty::default() };
    let two = Dirty { wipe: Some(CellBox { min: [4; 3], max: [5; 3] }), ..Dirty::default() };
    assert_eq!(one.then(two).wipe, Some(CellBox { min: [1; 3], max: [5; 3] }));
    assert_eq!(marks.then(Dirty::GONE), Dirty::GONE);
    assert_eq!(Dirty::GONE.then(marks), Dirty::ALL, "gone and back between two frames: all of it");
}
