//! #10999: a weapon that breaks, or is knocked out of the hand, partway through a frame's
//! hits is gone for the rest of them. Real shots at an actor's weapon volume; made-up
//! records.
use super::critical_damage_hit_tests::{app, query, tick};
use super::*;
use crate::hitvol::{PartSegment, PosedParts};
use fnv_phys::PartCapsule;

/// The scene's records (`critical_hit_records.rs`): a pistol no one uses there, here the
/// weapon in the target's hand, and the actor shot at.
const NEIGHBOR: FormId = FormId(0xa42);
const TARGET: FormId = FormId(0xa46);

/// The target's weapon in hand, one carried and in use, with `health` points in all, its
/// volume between the player and the body.
fn armed(health: i32) -> App {
    let mut a = app();
    a.world_mut().resource_mut::<Combat>().forms.weapons.get_mut(&NEIGHBOR).unwrap().health = health;
    {
        let mut sim = a.world_mut().resource_mut::<SimState>();
        sim.world.add_item(TARGET, NEIGHBOR, 1).unwrap();
        sim.world.equip(TARGET, NEIGHBOR).unwrap();
    }
    let (lo, hi) = ([0.0, 45.0, 10.0], [0.0, 45.0, 110.0]);
    a.world_mut().resource_mut::<ActorParts>().by_ref.insert(TARGET.0, PosedParts {
        data: FormId(0),
        segments: vec![PartSegment { part: WEAPON_PART, limb: fnv_combat::data::Limb::Other, a: lo, b: hi, radius: None, fitted: false }],
        weapon: Some(NEIGHBOR),
    });
    let mut phys = a.world_mut().resource_mut::<PhysState>();
    let volume = crate::hitvol::volume_for([-15.0, 65.0, 0.0], [15.0, 95.0, 100.0], false);
    phys.world.set_actor_parts(TARGET.0, volume, &[PartCapsule { part: WEAPON_PART, a: lo, b: hi, radius: 12.0 }]);
    phys.world.update_queries();
    a
}

/// How many of the weapon the target carries, and how many lie in the world.
fn weapons(a: &App) -> (i32, usize) {
    let sim = a.world().resource::<SimState>();
    let carried = sim.world.peek(TARGET).and_then(|s| s.inventory.as_ref()).map_or(0, |i| i.count(NEIGHBOR));
    (carried, sim.world.created().filter(|(_, s)| s.base == NEIGHBOR && !s.deleted()).count())
}

/// `n` shots of the player's in one frame, as a shotgun's pellets, followed until they land.
fn volley(a: &mut App, n: usize) {
    query(a, &format!("Player.AddItem CriticalHitGun 1 1\n{}", "Player.FireWeapon CriticalHitGun\n".repeat(n)));
    tick(a);
    for _ in 0..30 {
        tick(a);
    }
    assert!(a.world().resource::<Combat>().flying.is_empty(), "every shot has landed");
    assert_eq!(a.world().resource::<CombatStats>().actor_hits, n as u32, "every shot struck the actor's volumes");
}

#[test]
fn a_weapon_broken_partway_through_a_shot_falls_once() {
    let mut a = armed(30);
    volley(&mut a, 8);
    assert_eq!(weapons(&a), (0, 1), "one weapon on the ground, none on the actor");
    let stats = a.world().resource::<CombatStats>();
    assert_eq!(stats.weapons_broken, 1);
    assert!((1..8).contains(&stats.weapon_hits), "the pellets after the breaking one do nothing: {}", stats.weapon_hits);
}

#[test]
fn a_weapon_that_does_not_break_takes_every_pellet() {
    let mut a = armed(100_000);
    volley(&mut a, 8);
    assert_eq!(weapons(&a), (1, 0));
    let stats = a.world().resource::<CombatStats>();
    assert_eq!((stats.weapon_hits, stats.weapons_broken), (8, 0));
}

/// A spare of the same weapon in the pack is not in the hand: the pellets left over do
/// not wear it.
#[test]
fn a_spare_in_the_pack_is_not_hit_by_the_rest_of_the_shot() {
    let mut a = armed(30);
    a.world_mut().resource_mut::<SimState>().world.add_item(TARGET, NEIGHBOR, 1).unwrap();
    volley(&mut a, 8);
    assert_eq!(weapons(&a), (1, 1));
    let sim = a.world().resource::<SimState>();
    let inventory = sim.world.peek(TARGET).unwrap().inventory.as_ref().unwrap();
    assert!(!inventory.is_equipped(NEIGHBOR), "the spare was taken for the one in the hand");
}

/// Both arms crippled in one frame, and a weapon hit after it: one weapon falls.
#[test]
fn a_disarmed_actor_drops_one_weapon_however_often_it_is_disarmed_that_frame() {
    let mut a = armed(100_000);
    a.add_systems(Update, disarm);
    a.world_mut().resource_mut::<HitFeedback>().disarms.extend([TARGET, TARGET]);
    tick(&mut a);
    assert_eq!(a.world().resource::<CombatStats>().disarmed, 1);
    assert_eq!(weapons(&a), (0, 1));
    volley(&mut a, 3);
    assert_eq!(weapons(&a), (0, 1), "the weapon volume of the last drawn frame gives it another");
}
