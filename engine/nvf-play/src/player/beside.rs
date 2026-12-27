//! Where a co-op guest is put beside the host (#9549) [design: NVForever's own co-op; the
//! original has one player].
//!
//! nvforever's co-op names the places round the host in the order to try them. A place is
//! taken when the host could walk there: a floor and room for the body all the way from the
//! host's feet ([`choose`]). A fixed step to the side went through the wall of a narrow
//! room [observed: player reports of build 0.10.1, REPCONN basement 0x0007EA61]. With no
//! such place the guest goes on the host's own spot.
//!
//! The collision a guest travels into is not loaded when the travel is asked for, so the
//! places wait in [`BesideHost`] for that travel and are tried once its cells are in
//! ([`arrive`], `crate::phys`'s travel). The interior safety net (`super::interior_net`)
//! then takes the host's spot before the cell's marker.
//!
//! Log: `co-op: beside the host: …`.

use super::safe;
use crate::phys::cells::Space;
use crate::phys::PhysState;
use crate::Travel;
use bevy::prelude::*;
use fnv_phys::{layers, Arrival, Character, CharacterParams, Filter, Owner};

/// Most the way may lie from one test of it to the next (game units): half a body's radius,
/// so no wall fits between two tests [design].
const WAY_STEP: f32 = 11.0;

/// Heights over its support a body is tried at, in shares of the step height, as
/// `PhysWorld::character_spot` tries them: on a stair it rests on the next tread's edge.
const LIFTS: [f32; 3] = [0.0, 0.5, 1.0];

/// Places round the host for a guest, first choice first.
#[derive(Debug, Clone, PartialEq)]
pub struct Beside {
    /// The host's feet.
    pub host: [f32; 3],
    pub spots: Vec<[f32; 3]>,
}

/// The travel that puts this player beside the host.
#[derive(Resource, Debug, Default)]
pub struct BesideHost {
    /// Asked for, until a travel goes out.
    asked: Option<(Travel, Beside)>,
    /// The host's feet the last travel went beside; none after any other travel.
    pub(super) arrived_by: Option<[f32; 3]>,
}

impl BesideHost {
    /// `travel` (about to be asked for) goes to one of `beside`'s places.
    pub fn ask(&mut self, travel: Travel, beside: Beside) {
        self.asked = Some((travel, beside));
    }

    #[cfg(test)]
    pub(super) fn arrived(by: Option<[f32; 3]>) -> BesideHost {
        BesideHost { arrived_by: by, asked: None }
    }
}

/// Where [`choose`] puts the guest.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Place {
    /// The place with this index.
    Spot(usize, [f32; 3]),
    /// No place will do: the host's own spot.
    Host([f32; 3]),
}

impl Place {
    pub fn feet(self) -> [f32; 3] {
        match self {
            Place::Spot(_, f) | Place::Host(f) => f,
        }
    }
}

/// The feet on a walkable floor at `at`, at most a stair's tread above or `down` below it.
/// Actors and loose things are no floor.
fn floor(phys: &mut PhysState, p: &CharacterParams, at: [f32; 3], down: f32) -> Option<[f32; 3]> {
    let filter = Filter { exclude_layers: layers::character_ignores(), no_dynamic: true, no_actors: true, ..default() };
    let up = p.stair_step_height;
    let hit = phys.ray([at[0], at[1], at[2] + up], [0.0, 0.0, -1.0], up + down, filter)?;
    (hit.normal[2] >= p.max_slope_deg.to_radians().cos()).then(|| [at[0], at[1], hit.point[2] + p.rest_gap(hit.shell)])
}

/// Whether the body `c` has room at `feet`; other characters count only with `actors` (the
/// host's own body stands at the start of the way).
fn room(phys: &mut PhysState, c: &Character, feet: [f32; 3], actors: bool) -> bool {
    let q = phys.world.queries_no_hitvol();
    LIFTS.iter().any(|share| {
        let at = [feet[0], feet[1], feet[2] + share * c.params.step_height];
        q.character_overlap(c, at).iter().all(|o| !actors && matches!(o, Owner::Character { .. } | Owner::Actor { .. }))
    })
}

/// Whether nothing solid stands on the straight lines between two bodies, low, middle and
/// high.
fn seen(phys: &mut PhysState, p: &CharacterParams, a: [f32; 3], b: [f32; 3]) -> bool {
    let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let len = d.iter().map(|v| v * v).sum::<f32>().sqrt();
    if len < 1e-3 {
        return true;
    }
    [p.stair_step_height, p.height / 2.0, p.height - p.radius].into_iter().all(|h| {
        let filter = Filter { exclude_layers: layers::character_ignores(), no_dynamic: true, no_actors: true, ..default() };
        phys.ray([a[0], a[1], a[2] + h], d.map(|v| v / len), len, filter).is_none()
    })
}

/// The feet at `to` when the way there from the floor `from` has a floor throughout and
/// room for `c`, with free room at its end. A host whose own spot has no room for a body
/// (`tight`: sitting, or crouched under something) is left by sight instead ([`seen`]).
fn walk(phys: &mut PhysState, c: &Character, from: [f32; 3], to: [f32; 3], tight: bool) -> Option<[f32; 3]> {
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    let n = (dx.hypot(dy) / WAY_STEP).ceil().max(1.0) as usize;
    let mut at = from;
    for i in 1..=n {
        let t = i as f32 / n as f32;
        at = floor(phys, &c.params, [from[0] + dx * t, from[1] + dy * t, at[2]], c.params.stair_step_height)?;
        if !tight && !room(phys, c, at, false) {
            return None;
        }
    }
    (room(phys, c, at, true) && (!tight || seen(phys, &c.params, from, at))).then_some(at)
}

/// The first of `beside`'s places the host could walk to, else the host's own spot. When
/// the host stands over no floor of this game (deep water, a missing collision) nothing can
/// be told: its own spot indoors, and the first place outdoors, where the terrain catches
/// the player and a swimming host is no reason to stand in its body.
pub fn choose(phys: &mut PhysState, beside: &Beside) -> Place {
    let blind = match (phys.space, beside.spots.first()) {
        (Space::Exterior, Some(&s)) => Place::Spot(0, s),
        _ => Place::Host(beside.host),
    };
    let Some(c) = phys.player.clone() else { return blind };
    // As far down as the arrival rule looks (physics.md §6.2): the host may be in a jump.
    let Some(host) = floor(phys, &c.params, beside.host, 4.0 * c.params.height) else { return blind };
    let tight = !room(phys, &c, host, false);
    let spot = beside.spots.iter().enumerate().find_map(|(i, &s)| walk(phys, &c, host, s, tight).map(|f| Place::Spot(i, f)));
    spot.unwrap_or(Place::Host(host))
}

/// The arrival of travel `t` once its cells are in: by the arrival rule at the travel's
/// place, or, for the travel asked for in `beside`, where [`choose`] says.
pub(crate) fn arrive(phys: &mut PhysState, beside: Option<&mut BesideHost>, t: &Travel) -> Arrival {
    let ask = beside.and_then(|b| {
        let ask = b.asked.take().filter(|(asked, _)| asked == t).map(|(_, a)| a);
        b.arrived_by = ask.as_ref().map(|a| a.host);
        ask
    });
    let Some(ask) = ask else { return phys.arrive_player(t.feet) };
    // On the host's spot first: the character is made here if there is none yet.
    let on_host = phys.arrive_player(ask.host);
    match choose(phys, &ask) {
        Place::Spot(i, feet) => {
            if i > 0 {
                info!("co-op: beside the host: ({:.0}, {:.0}) is behind a wall or has no floor: choice {} at {feet:?}", t.feet[0], t.feet[1], i + 1);
            }
            phys.arrive_player(feet)
        }
        Place::Host(_) => {
            info!("co-op: beside the host: no free place with a floor round {:?}: on the host's spot", ask.host);
            on_host
        }
    }
}

/// The interior net for a player put beside the host with nothing under it: back on the
/// host's spot, when that has a floor.
pub(super) fn back_to_host(phys: &mut PhysState, cell: u32, host: [f32; 3], from: [f32; 3], why: &str) -> Option<[f32; 3]> {
    let p = safe::params(phys);
    let at = floor(phys, &p, host, 4.0 * p.height)?;
    let feet = phys.arrive_player(at).feet;
    warn!(
        "{why} at ({:.0}, {:.0}, {:.0}) in interior {cell:08X}: moved to the host's spot, feet ({:.0}, {:.0}, {:.1})",
        from[0], from[1], from[2], feet[0], feet[1], feet[2]
    );
    Some(feet)
}

/// What the net's warnings say of a player put beside the host.
pub(super) const WHY: &str = "co-op: joining the host: the place beside it has nothing under it";

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: [f32; 3] = [0.0, 0.0, 0.0];

    fn room_of(boxes: &[([f32; 3], [f32; 3])]) -> PhysState {
        let mut phys = PhysState::default();
        phys.space = Space::Interior(7);
        for (i, (center, half)) in boxes.iter().enumerate() {
            assert!(phys.world.add_static_box(0x100 + i as u32, *center, *half));
        }
        phys
    }

    fn to(feet: [f32; 3]) -> Travel {
        Travel { world: None, interior: Some(7), feet, heading_deg: 0.0, pitch_deg: None }
    }

    fn arrive_at(phys: &mut PhysState, spots: &[[f32; 3]]) -> [f32; 3] {
        let mut b = BesideHost::default();
        b.ask(to(spots[0]), Beside { host: HOST, spots: spots.to_vec() });
        let a = arrive(phys, Some(&mut b), &to(spots[0]));
        assert_eq!(b.arrived_by, Some(HOST));
        a.feet
    }

    fn near(a: [f32; 3], b: [f32; 3]) -> bool {
        (a[0] - b[0]).abs() < 0.1 && (a[1] - b[1]).abs() < 0.1 && (a[2] - b[2]).abs() < 2.0
    }

    /// A floor 400 across whose top is at z 0.
    const FLOOR: ([f32; 3], [f32; 3]) = ([0.0, 0.0, -10.0], [200.0, 200.0, 10.0]);
    const EAST: [f32; 3] = [72.0, 0.0, 0.0];
    const SOUTH: [f32; 3] = [0.0, -72.0, 0.0];

    #[test]
    fn an_open_floor_takes_the_first_choice() {
        assert!(near(arrive_at(&mut room_of(&[FLOOR]), &[EAST, SOUTH]), EAST));
    }

    #[test]
    fn a_thin_wall_or_a_missing_floor_gives_the_next_choice() {
        // A wall 2 units thick with the floor going on behind it.
        let wall = ([45.0, 0.0, 100.0], [1.0, 200.0, 100.0]);
        assert!(near(arrive_at(&mut room_of(&[FLOOR, wall]), &[EAST, SOUTH]), SOUTH));
        // No wall, and no floor under the first choice.
        let ledge = ([0.0, 0.0, -10.0], [40.0, 200.0, 10.0]);
        assert!(near(arrive_at(&mut room_of(&[ledge]), &[EAST, SOUTH]), SOUTH));
        // A floor a storey below is not the host's.
        let below = ([0.0, 0.0, -210.0], [200.0, 200.0, 10.0]);
        assert!(near(arrive_at(&mut room_of(&[ledge, below]), &[EAST, SOUTH]), SOUTH));
    }

    #[test]
    fn a_stair_beside_the_host_is_a_place() {
        let tread = ([72.0, 0.0, 0.0], [40.0, 200.0, 16.0]);
        let at = arrive_at(&mut room_of(&[FLOOR, tread]), &[EAST, SOUTH]);
        assert!(near(at, [72.0, 0.0, 16.0]), "{at:?}");
    }

    #[test]
    fn a_host_with_no_room_for_a_body_is_left_by_sight() {
        // The host crouches under a table top; a wall stands to the east.
        let table = ([0.0, 0.0, 85.0], [30.0, 30.0, 5.0]);
        let wall = ([45.0, 0.0, 100.0], [1.0, 200.0, 100.0]);
        let at = arrive_at(&mut room_of(&[FLOOR, table]), &[EAST, SOUTH]);
        assert!(near(at, EAST), "{at:?}");
        let at = arrive_at(&mut room_of(&[FLOOR, table, wall]), &[EAST, SOUTH]);
        assert!(near(at, SOUTH), "never through the wall: {at:?}");
    }

    #[test]
    fn no_place_at_all_is_the_hosts_spot_and_no_floor_leaves_it_to_the_net() {
        let pillar = ([0.0, 0.0, -10.0], [30.0, 30.0, 10.0]);
        assert!(near(arrive_at(&mut room_of(&[pillar]), &[EAST, SOUTH]), HOST));
        assert_eq!(arrive_at(&mut room_of(&[]), &[EAST, SOUTH]), HOST);
    }

    #[test]
    fn another_travel_is_not_moved_and_forgets_the_host() {
        let mut phys = room_of(&[FLOOR]);
        let mut b = BesideHost { arrived_by: Some(HOST), ..default() };
        b.ask(to(EAST), Beside { host: HOST, spots: vec![SOUTH] });
        assert!(near(arrive(&mut phys, Some(&mut b), &to([100.0, 100.0, 0.0])).feet, [100.0, 100.0, 0.0]));
        assert!(b.asked.is_none() && b.arrived_by.is_none());
    }
}
