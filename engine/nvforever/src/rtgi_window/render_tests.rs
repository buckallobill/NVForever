use super::*;
use crate::rtgi_window::jobs::pack_lamps;
use nvf_rtgi::{Directional, Lamp, LightState, V3};

const HERE: Place = Place { cell: 0x000D_A726, travels: 1, game: Some(3) };
const OTHER: Place = Place { cell: 0x0001_6D71, travels: 1, game: Some(3) };

/// What the render world makes of the points handed on, by what is bound: taken on only with their
/// own texture bound (solved, made for live writes) and the kernel there; waited for while their
/// texture is not bound yet or the kernel not made; dropped where they are another visit's, of a
/// scene let go, or older than the texture bound.
#[test]
fn points_are_taken_on_only_with_their_texture_bound() {
    let bound = |place: Place, revision: u64, solved: bool, live: bool| Some(((place, revision, solved), live));
    let mine = (HERE, 4, 2);
    assert_eq!(decide(mine, HERE, 2, bound(HERE, 4, true, true), true), Decide::Take);
    assert_eq!(decide(mine, HERE, 2, bound(HERE, 4, true, true), false), Decide::Wait, "the kernel not made yet");
    assert_eq!(decide(mine, HERE, 2, bound(HERE, 3, true, true), true), Decide::Wait, "the last texture still bound: theirs comes");
    assert_eq!(decide(mine, HERE, 2, bound(HERE, 1, false, false), true), Decide::Wait, "the empty texture bound");
    assert_eq!(decide(mine, HERE, 2, bound(HERE, 4, true, false), true), Decide::Wait, "not made for live writes");
    assert_eq!(decide(mine, HERE, 2, bound(HERE, 4, false, true), true), Decide::Wait, "not a solved one");
    assert_eq!(decide(mine, HERE, 2, None, true), Decide::Wait, "nothing bound");
    assert_eq!(decide(mine, HERE, 2, bound(OTHER, 4, true, true), true), Decide::Wait, "another visit's bound: theirs comes");
    assert_eq!(decide(mine, HERE, 2, bound(HERE, 5, true, true), true), Decide::Drop, "older than the texture bound");
    assert_eq!(decide(mine, OTHER, 2, bound(HERE, 4, true, true), true), Decide::Drop, "of a visit no longer driven");
    assert_eq!(decide(mine, HERE, 3, bound(HERE, 4, true, true), true), Decide::Drop, "of a scene let go");
}

/// Of the kernel's words, one a point by its number (0 written, 1 not held, 2 inside), only those
/// of the points solved are counted: valid, not held, inside.
#[test]
fn the_kernels_words_are_counted_over_the_points_solved() {
    let words: Vec<u8> = [0u32, 2, 1, 0, 7, 2, 0, 0].iter().flat_map(|w| w.to_le_bytes()).collect();
    let all = [true; 8];
    assert_eq!(count(&words, &all), [4, 2, 2], "an unknown word counts as not held");
    let some = [true, true, false, false, true, false, true, false];
    assert_eq!(count(&words, &some), [2, 1, 1]);
    assert_eq!(count(&words, &[false; 8]), [0, 0, 0]);
    assert_eq!(count(&words[..12], &all), [1, 1, 1], "no more than the words there are");
    assert_eq!(count(&words, &[true; 3]), [1, 1, 1], "no more than the points known");
}

fn light_grid(gen: u64, revision: u64, lamps: &[Lamp]) -> Arc<LampLight> {
    let light = LightState { lamps: lamps.to_vec(), ..LightState::default() };
    Arc::new(pack_lamps(gen, revision, &light, &|| false).unwrap())
}

fn sky(number: u64, display: f32) -> SkyLight {
    SkyLight { number, ambient: V3([display; 3]), directionals: vec![Directional { display: V3([display; 3]), to_source: V3([0.0, 1.0, 0.0]) }] }
}

#[test]
fn a_moving_sky_uses_the_latest_grid_including_an_empty_grid() {
    let lamp = Lamp { position: V3([100.0, 200.0, -500.0]), range: 256.0, display: V3([0.9; 3]), cone: None };
    let lamplit = light_grid(7, 1, &[lamp]);
    let base = WindowLight { lamps: light_grid(7, 0, &[]), sky: Some(sky(1, 0.1)) };
    let applied = base.next(Some(&lamplit), Some(sky(2, 0.2))).unwrap();
    assert_eq!(applied.packed().unwrap().lamps(), 1);
    let moved = applied.next(None, Some(sky(3, 0.3))).unwrap();
    let combined = LightState { lamps: vec![lamp], ambient: V3([0.3; 3]), directionals: sky(3, 0.3).directionals, ..LightState::default() };
    assert_eq!(moved.packed().unwrap().words(), PackedLight::of(&combined).unwrap().words(), "a later sky-only update kept the new lamp grid");
    let dark = light_grid(7, 2, &[]);
    let off = moved.next(Some(&dark), Some(sky(4, 0.4))).unwrap();
    assert_eq!(off.packed().unwrap().lamps(), 0);
    assert_eq!(off.packed().unwrap().directionals(), 1);
    assert!(off.next(Some(&lamplit), Some(sky(4, 0.4))).is_none(), "an older fixture revision cannot relight the window");
    assert!(off.next(Some(&light_grid(8, 1, &[lamp])), Some(sky(4, 0.4))).is_none(), "a grid in another scene's frame is never used");
}
