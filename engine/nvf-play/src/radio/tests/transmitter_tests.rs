//! A station with several transmitters (#9937, Galaxy News Radio's shape): one with a
//! radius, one that reaches everywhere and starts disabled, and a script that swaps them.

use super::*;
use crate::sim::placed_ref;

const STATION: u32 = 0x800;
const NEAR: u32 = 0x801;
const FAR: u32 = 0x802;
const WORLD: u32 = 0x3C;

fn setup() -> (RadioPlaces, SimState) {
    let mut places = RadioPlaces::default();
    places.forms.stations.insert(STATION, radio::Station { form_id: STATION, flags: 0x4002_0000, ..Default::default() });
    places.transmitters.insert(STATION, vec![NEAR, FAR]);
    for (r, range, off) in [(NEAR, radio::BroadcastRange::Radius, false), (FAR, radio::BroadcastRange::Everywhere, true)] {
        let broadcast = Broadcast { range, radius: 1000.0, static_percent: 50.0, cell: 1, world: Some(WORLD), exterior: Some((WORLD, [0.0; 3])) };
        places.sites.insert(r, Site { base: STATION, initially_disabled: off, broadcast: Some(broadcast) });
    }
    let far = fnv_sim::refs::PlacedRef { flags: fnv_sim::refs::FLAG_INITIALLY_DISABLED, ..placed_ref(FAR) };
    (places, SimState::over_placed([placed_ref(NEAR), far]))
}

fn at(x: f32) -> Listener {
    Listener { world: WORLD, interior: None, position: [x, 0.0, 0.0], parent: None }
}

fn switch(sim: &mut SimState, r: u32, on: bool) {
    sim.world.set_enabled(FormId(r), on).unwrap();
}

#[test]
fn a_swapped_transmitter_widens_the_station() {
    let (places, mut sim) = setup();
    let list = |sim: &SimState, x| pipboy_list(sim, &places, None, &at(x), None);
    assert_eq!(list(&sim, 100.0), [STATION]);
    assert_eq!(list(&sim, 5000.0), [0u32; 0], "out of the first one's radius");
    switch(&mut sim, NEAR, false);
    assert_eq!(list(&sim, 100.0), [0u32; 0], "no transmitter at all");
    switch(&mut sim, FAR, true);
    assert_eq!(list(&sim, 100.0), [STATION]);
    assert_eq!(list(&sim, 5000.0), [STATION], "the second one reaches everywhere");
    // A Pip-Boy tuned to the first goes on with the second, and the station speaks by it.
    assert_eq!(clearest(&sim, &places, None, STATION, Some(NEAR), &at(5000.0)), Some((FAR, 0.0)));
    assert_eq!(speaker(&sim, &places, None, STATION), Some(FAR));
}

/// Both on, as the add-ons' travel scripts leave them: the radius of the first decides
/// neither whether the station is received nor its static.
#[test]
fn with_both_on_the_clearest_is_received() {
    let (places, mut sim) = setup();
    assert_eq!(clearest(&sim, &places, None, STATION, Some(NEAR), &at(750.0)), Some((NEAR, 0.5)));
    switch(&mut sim, FAR, true);
    assert_eq!(clearest(&sim, &places, None, STATION, Some(NEAR), &at(750.0)), Some((FAR, 0.0)));
    assert_eq!(clearest(&sim, &places, None, STATION, Some(NEAR), &at(5000.0)), Some((FAR, 0.0)));
    // Equally clear: the one tuned to stays.
    assert_eq!(clearest(&sim, &places, None, STATION, Some(NEAR), &at(100.0)), Some((NEAR, 0.0)));
    assert_eq!(clearest(&sim, &places, None, STATION, Some(FAR), &at(100.0)), Some((FAR, 0.0)));
}

#[test]
fn a_switched_transmitter_is_noted_once() {
    let (places, mut sim) = setup();
    let mut was = HashMap::new();
    assert!(transmitters_switched(&sim, &places, None, &mut was).is_empty(), "nothing at the start");
    switch(&mut sim, NEAR, false);
    switch(&mut sim, FAR, true);
    assert_eq!(transmitters_switched(&sim, &places, None, &mut was), [(STATION, vec![FAR])]);
    assert!(transmitters_switched(&sim, &places, None, &mut was).is_empty());
    assert_eq!(reach(&places, FAR), "00000802 (Everywhere)");
    assert_eq!(reach(&places, NEAR), "00000801 (radius 1000)");
    switch(&mut sim, FAR, false);
    assert_eq!(transmitters_switched(&sim, &places, None, &mut was), [(STATION, vec![])]);
}

/// A co-op guest receives the station from the transmitters the host's world has on,
/// whatever its own world says.
#[test]
fn a_guest_takes_the_hosts_transmitters() {
    let (places, sim) = setup();
    let host = BTreeSet::from([FAR]);
    assert_eq!(pipboy_list(&sim, &places, Some(&host), &at(5000.0), None), [STATION]);
    assert_eq!(clearest(&sim, &places, Some(&host), STATION, Some(NEAR), &at(100.0)), Some((FAR, 0.0)));
    assert_eq!(speaker(&sim, &places, Some(&host), STATION), Some(FAR));
    assert_eq!(clearest(&sim, &places, Some(&BTreeSet::new()), STATION, Some(NEAR), &at(100.0)), None, "the host has both off");
}
