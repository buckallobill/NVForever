//! `fnvtool ai reach`'s judgement of one way: whether a traveller gets from one place to
//! another over the navmeshes and through doors, and if not, what closes it.

use fnv_nav::graph::DoorEdge;
use fnv_nav::{NavGraph, PathError, PathParams, Place, Space};
use std::collections::BTreeSet;

/// Who goes: what opens a locked door for it.
#[derive(Default)]
pub struct Traveller {
    pub keys: Vec<u32>,
    /// The locked doors opening in place that it owns.
    pub owned: Vec<u32>,
    /// A creature flagged "Can't Open Doors" (docs/spec-notes/packages.md §7.1).
    pub cant_open: bool,
}

#[derive(Debug, PartialEq)]
pub enum Way {
    /// Through these load doors.
    Open(Vec<u32>),
    /// With a key it carries.
    Keyed,
    /// Open but for these locked doors that open in place: load doors alone would let it by.
    InPlaceLock(Vec<u32>),
    /// Only through a locked load door it has no key for.
    LoadLock,
    /// Only through a load door, which it cannot open ([`Traveller::cant_open`]).
    CantOpen,
    SearchLimit,
    NoNavmesh(&'static str),
    NotJoined,
}

impl Way {
    /// How bad it is: of an actor's several targets the worst is told.
    pub fn rank(&self) -> u8 {
        match self {
            Way::Open(_) => 0,
            Way::Keyed => 1,
            Way::InPlaceLock(_) => 2,
            Way::LoadLock | Way::CantOpen => 3,
            Way::SearchLimit => 4,
            Way::NoNavmesh(_) => 5,
            Way::NotJoined => 6,
        }
    }

    pub fn text(&self) -> String {
        match self {
            Way::Open(_) => "reachable".into(),
            Way::Keyed => "reachable with a key the actor carries".into(),
            Way::InPlaceLock(_) => "only past a locked door that opens in place (shut only while a player is there)".into(),
            Way::LoadLock => "only through a locked door the actor has no key for".into(),
            Way::CantOpen => "only through a door the creature cannot open (Can't Open Doors)".into(),
            Way::SearchLimit => "search limit".into(),
            Way::NoNavmesh(which) => format!("no navmesh near the {which}"),
            Way::NotJoined => "no way there (no chain of doors joins the two places)".into(),
        }
    }
}

/// The locked doors of the graph that open in place and are in the world.
pub fn locked_in_place(nav: &NavGraph) -> BTreeSet<u32> {
    nav.in_place.keys().copied().filter(|d| nav.door_locks.contains_key(d) && !nav.disabled_doors.contains(d)).collect()
}

/// The way `from` → `to` for `who`; `locked`: [`locked_in_place`].
pub fn way(nav: &NavGraph, locked: &BTreeSet<u32>, from: Place, to: Place, who: &Traveller) -> Way {
    let open = PathParams::default();
    let with_keys = PathParams { keys: who.keys.clone(), ..PathParams::default() };
    let (route, keyed) = match nav.door_route(from, to, &open) {
        Ok(_) if who.cant_open && nav.door_route(from, to, &PathParams { opens_doors: false, ..PathParams::default() }).is_err() => return Way::CantOpen,
        Ok(route) => (route, false),
        Err(PathError::NoTriangle { which, .. }) => return Way::NoNavmesh(which),
        Err(PathError::TooFar { .. }) => return Way::SearchLimit,
        Err(PathError::Unreachable { .. }) => match nav.door_route(from, to, &with_keys) {
            Ok(route) => (route, true),
            Err(_) if nav.door_route(from, to, &PathParams { open_locked: true, ..PathParams::default() }).is_ok() => return Way::LoadLock,
            Err(_) => return Way::NotJoined,
        },
    };
    let as_routed = |route: Vec<DoorEdge>| if keyed { Way::Keyed } else { Way::Open(route.iter().map(|d| d.door).collect()) };
    // The route knows walkable areas and load doors; a door that opens in place lies inside
    // an area, and only a path over the triangles meets it. Where none of the route's spaces
    // has a locked one, no path is looked for.
    let spaces: Vec<Space> = std::iter::once(from.space).chain(route.iter().filter_map(|d| nav.space_of_tri(d.to))).collect();
    if !locked.iter().any(|d| nav.in_place.get(d).is_some_and(|d| spaces.contains(&d.space))) {
        return as_routed(route);
    }
    let owner = |keys: &[u32]| PathParams { keys: keys.to_vec(), owned_doors: who.owned.clone(), ..PathParams::default() };
    let Some(doors) = shut_in_place(nav, locked, from, to, &owner(if keyed { &who.keys } else { &[] })) else { return as_routed(route) };
    if !keyed && !who.keys.is_empty() && shut_in_place(nav, locked, from, to, &owner(&who.keys)).is_none() {
        return Way::Keyed;
    }
    Way::InPlaceLock(doors)
}

/// The `locked` doors that close the way to `p`, when it is there without their locks alone;
/// `None` when they are not what closes it (or nothing does).
fn shut_in_place(nav: &NavGraph, locked: &BTreeSet<u32>, from: Place, to: Place, p: &PathParams) -> Option<Vec<u32>> {
    if !matches!(nav.find_path(from, to, p), Err(PathError::Unreachable { .. })) {
        return None;
    }
    let unlocked = PathParams { owned_doors: locked.iter().copied().chain(p.owned_doors.iter().copied()).collect(), ..p.clone() };
    let path = nav.find_path(from, to, &unlocked).ok()?;
    let shut = |d: &u32| locked.contains(d) && !p.owned_doors.contains(d) && !nav.door_locks[d].key.is_some_and(|k| p.keys.contains(&k));
    let mut doors: Vec<u32> = path.legs.iter().flat_map(|l| &l.door_stops).map(|s| s.door).filter(shut).collect();
    if doors.is_empty() {
        // One the path passes without a stop at it.
        doors = nav.doors_closing(from, to, p).unwrap_or_default().into_iter().filter(shut).collect();
    }
    let mut seen = BTreeSet::new();
    doors.retain(|d| seen.insert(*d));
    Some(doors)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_nav::graph::DoorLock;
    use fnv_nav::{DoorLink, InPlaceDoor, NavMeshRecord, Triangle};

    const A: Space = Space::Interior(0xA);
    const B: Space = Space::Interior(0xB);
    const LOAD: u32 = 0xD0;
    const BACK: u32 = 0xD1;
    const INNER: u32 = 0xD2;
    const KEY: u32 = 0x4B;

    /// A strip of ten squares of side 100 along x from `x0`, two triangles a square.
    fn strip(form_id: u32, x0: f32) -> NavMeshRecord {
        let vertices = (0..=10).flat_map(|i| [[x0 + i as f32 * 100.0, 0.0, 0.0], [x0 + i as f32 * 100.0, 100.0, 0.0]]).collect();
        let mut triangles = Vec::new();
        for i in 0..10i16 {
            let (a, d) = (i as u16 * 2, i as u16 * 2 + 1);
            let (b, c) = (a + 2, d + 2);
            let right = if i < 9 { i * 2 + 3 } else { -1 };
            let left = if i > 0 { i * 2 - 2 } else { -1 };
            triangles.push(Triangle { v: [a, b, c], edges: [-1, right, i * 2 + 1], flags: 0, cover: 0 });
            triangles.push(Triangle { v: [a, c, d], edges: [i * 2, -1, left], flags: 0, cover: 0 });
        }
        NavMeshRecord { form_id, vertices, triangles, ..Default::default() }
    }

    /// Two rooms joined by the load door at the end of the first, with a door that opens in
    /// place across the middle of the first.
    fn rooms(load: Option<DoorLock>, inner: Option<DoorLock>) -> NavGraph {
        let (mut a, mut b) = (strip(1, 0.0), strip(2, 5000.0));
        a.door_links.push(DoorLink { door: LOAD, triangle: 18 });
        b.door_links.push(DoorLink { door: BACK, triangle: 0 });
        let input = [(&a, Some(0xA), Some(A)), (&b, Some(0xB), Some(B))];
        let mut g = NavGraph::assemble(&input);
        g.join_doors(&input, |door| match door {
            LOAD => Some((BACK, [5070.0, 30.0, 0.0], 0.0, B)),
            BACK => Some((LOAD, [970.0, 30.0, 0.0], 0.0, A)),
            _ => None,
        });
        let door = InPlaceDoor {
            door: INNER, space: A, position: [500.0, 50.0, 0.0],
            rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], scale: 1.0,
            bounds: ([-4.0, -60.0, 0.0], [4.0, 60.0, 200.0]),
        };
        g.set_in_place_doors(vec![door], |_| inner);
        g.set_door_lock(LOAD, load);
        g
    }

    fn at(space: Space, x: f32) -> Place {
        Place { space, pos: [x, 50.0, 0.0] }
    }

    fn judge(g: &NavGraph, to: Place, who: &Traveller) -> Way {
        way(g, &locked_in_place(g), at(A, 50.0), to, who)
    }

    const LOCKED: Option<DoorLock> = Some(DoorLock { level: 50, key: Some(KEY) });

    #[test]
    fn a_locked_door_that_opens_in_place_is_named() {
        let g = rooms(None, LOCKED);
        let nobody = Traveller::default();
        assert_eq!(judge(&g, at(A, 250.0), &nobody), Way::Open(vec![]), "on this side of it");
        assert_eq!(judge(&g, at(A, 850.0), &nobody), Way::InPlaceLock(vec![INNER]));
        assert_eq!(judge(&g, at(B, 5550.0), &nobody), Way::InPlaceLock(vec![INNER]), "and before the load door");
        assert_eq!(judge(&g, at(B, 5550.0), &Traveller { keys: vec![KEY], ..Default::default() }), Way::Keyed);
        assert_eq!(judge(&g, at(B, 5550.0), &Traveller { owned: vec![INNER], ..Default::default() }), Way::Open(vec![LOAD]));
        assert_eq!(judge(&rooms(None, None), at(B, 5550.0), &nobody), Way::Open(vec![LOAD]), "not locked");
    }

    #[test]
    fn a_locked_load_door_keeps_its_own_verdict() {
        let nobody = Traveller::default();
        let keyed = Traveller { keys: vec![KEY], ..Default::default() };
        let g = rooms(LOCKED, None);
        assert_eq!(judge(&g, at(B, 5550.0), &nobody), Way::LoadLock);
        assert_eq!(judge(&g, at(B, 5550.0), &keyed), Way::Keyed);
        // Both locked: the load door is what is told, and its key alone leaves the other.
        assert_eq!(judge(&rooms(LOCKED, LOCKED), at(B, 5550.0), &nobody), Way::LoadLock);
        let other = Some(DoorLock { level: 255, key: None });
        assert_eq!(judge(&rooms(LOCKED, other), at(B, 5550.0), &keyed), Way::InPlaceLock(vec![INNER]));
        assert_eq!(judge(&g, at(Space::Interior(0xC), 0.0), &nobody), Way::NoNavmesh("goal"));
    }

    #[test]
    fn a_disabled_door_closes_nothing_and_a_creature_uses_no_load_door() {
        let mut g = rooms(None, LOCKED);
        g.disabled_doors.insert(INNER);
        assert_eq!(judge(&g, at(B, 5550.0), &Traveller::default()), Way::Open(vec![LOAD]));
        assert_eq!(judge(&g, at(B, 5550.0), &Traveller { cant_open: true, ..Default::default() }), Way::CantOpen);
    }
}
