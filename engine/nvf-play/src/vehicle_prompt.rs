//! Label the nearest available seat or trunk. The mod handles the key press, and sets per
//! vehicle what the prompt offers (`vehicles.set-use-prompt`): the engine's verb, no prompt,
//! or its own label.

use bevy::prelude::*;
use fnv_codemod::phase2d::{SeatRole, VehicleUsePrompt};
use fnv_util::words::{tr, trf};

use crate::activate::{Target, Targeted, outcome::Action, pick::Source};
use crate::codemod_p2d::{Phase2dBridge, VehicleSeatSnapshot};
use crate::furniture::PlayerSeat;
use crate::player::Player;

/// How close to a vehicle's chassis box (game units) the player must stand to use it.
pub const USE_RANGE: f32 = 150.0;
/// How far behind the chassis box the trunk point sits (game units, 0.25 m).
const TRUNK_BEHIND: f32 = 17.5;

/// What E does to a vehicle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VehicleUse {
    Driver,
    Passenger,
    BackSeat,
    Trunk,
}

impl VehicleUse {
    fn verb(self) -> &'static str {
        match self {
            VehicleUse::Driver => tr("Drive"),
            VehicleUse::Passenger => tr("Passenger Seat"),
            VehicleUse::BackSeat => tr("Back Seat"),
            VehicleUse::Trunk => tr("Open Trunk"),
        }
    }
}

/// The vehicle's rotation; a degenerate one (zero length) counts as none, as the bridge
/// places the seats (`codemod_p2d`'s `rotate_vec3_by_quat`).
fn rotation(v: &VehicleSeatSnapshot) -> Quat {
    let raw = Quat::from_array(v.rot);
    if raw.length_squared() > 1e-8 {
        raw.normalize()
    } else {
        Quat::IDENTITY
    }
}

fn local_point(v: &VehicleSeatSnapshot, world: Vec3) -> Vec3 {
    rotation(v).inverse() * (world - Vec3::from_array(v.pos))
}

/// Distance from the local player position to the vehicle's chassis box (0 inside it).
/// A half extent's sign does not matter (`clamp` needs min <= max).
fn chassis_distance(v: &VehicleSeatSnapshot, p: Vec3) -> f32 {
    let he = Vec3::from_array(v.half_extents).abs();
    (p - p.clamp(-he, he)).length()
}

/// Distance from `player` (world) to the vehicle's chassis box (0 inside it).
pub fn distance_to(v: &VehicleSeatSnapshot, player: Vec3) -> f32 {
    chassis_distance(v, local_point(v, player))
}

/// The use E takes on `v` for a player standing at `player`, and the chassis distance;
/// `None` when its mod turned the prompt off, it is out of range or has no free seat and no trunk.
fn choose_use(v: &VehicleSeatSnapshot, player: Vec3) -> Option<(VehicleUse, f32)> {
    if v.use_prompt == VehicleUsePrompt::None {
        return None;
    }
    let p = local_point(v, player);
    let d = chassis_distance(v, p);
    if !d.is_finite() || d > USE_RANGE {
        return None;
    }
    let mut best: Option<(VehicleUse, f32)> = None;
    let mut consider = |u: VehicleUse, at: Vec3| {
        let dist = p.distance(at);
        if best.is_none_or(|(_, b)| dist < b) {
            best = Some((u, dist));
        }
    };
    // The first passenger seat in the mod's list is the front one, the others are back
    // seats, whatever other seats (a gunner's) come between them.
    let mut passengers = 0;
    for s in &v.seats {
        let usage = match s.role {
            SeatRole::Driver => VehicleUse::Driver,
            SeatRole::Passenger => {
                passengers += 1;
                if passengers > 1 {
                    VehicleUse::BackSeat
                } else {
                    VehicleUse::Passenger
                }
            }
            SeatRole::Gunner => continue,
        };
        if s.occupant.is_none() {
            consider(usage, Vec3::from_array(s.local_pos));
        }
    }
    if v.has_trunk {
        consider(VehicleUse::Trunk, trunk_point(v));
    }
    // Keep the mod's nearest-use choice. A disabled seat must not turn into a
    // trunk prompt on the other side of the vehicle.
    best.filter(|(u, _)| !v.parked || *u == VehicleUse::Trunk).map(|(u, _)| (u, d))
}

/// A mod's label with its optional parts after [`crate::hud_widget::MARK`]:
/// `verb MARK name MARK word MARK key MARK pad key`, the last three once for each added
/// action. The name stands for the vehicle's own; each word is an action on a line of its
/// own, kept after the verb for [`added_lines`] [design: "Drive" and, under it, by the
/// wheel's key, "Actions"].
fn labelled(own: &str, label: &str) -> (String, String) {
    let mut parts = label.split(crate::hud_widget::MARK);
    let verb = parts.next().unwrap_or_default();
    let name = parts.next().filter(|n| !n.is_empty()).unwrap_or(own);
    let rest: Vec<&str> = parts.collect();
    let mut action = verb.to_string();
    if rest.len().is_multiple_of(3) {
        for p in rest {
            action.push(crate::hud_widget::MARK);
            action.push_str(p);
        }
    }
    (name.to_string(), action)
}

/// The verb and added lines of a prompt's action word, `verb MARK word MARK key MARK pad
/// key` with the last three once for each line: each line's key, named for the device in
/// use, and word. `None` for an ordinary word. The verb may be empty: the lines alone.
pub fn added_lines(action: &str, pad: bool) -> Option<(String, Vec<(String, String)>)> {
    if !action.contains(crate::hud_widget::MARK) {
        return None;
    }
    let parts: Vec<&str> = action.split(crate::hud_widget::MARK).collect();
    let (verb, rest) = parts.split_first()?;
    if rest.is_empty() || !rest.len().is_multiple_of(3) {
        return None;
    }
    let lines = rest.as_chunks::<3>().0.iter().map(|c| (format!("{})", if pad { c[2] } else { c[1] }), c[0].to_string()));
    Some((verb.to_string(), lines.collect()))
}

/// Whether a player at `feet` who looks at `other`, another player, gets the prompt of the
/// vehicle `other` sits in: while a seat is left there, and at the trunk. With every seat
/// taken they keep their own prompt anywhere nearer to them than to the trunk, and always
/// for somebody who sits in a vehicle too.
pub(crate) fn over_seated(vehicles: &[VehicleSeatSnapshot], feet: Vec3, other: u32) -> bool {
    !in_a_seat(vehicles) && vehicles.iter().any(|v| {
        let Some(sat) = v.seats.iter().find(|s| s.occupant == Some(other)) else { return false };
        choose_use(v, feet).is_some_and(|(u, _)| {
            let p = local_point(v, feet);
            u != VehicleUse::Trunk || p.distance(trunk_point(v)) < p.distance(Vec3::from_array(sat.local_pos))
        })
    })
}

/// Whether the local player sits in one of `vehicles`.
fn in_a_seat(vehicles: &[VehicleSeatSnapshot]) -> bool {
    vehicles.iter().any(|v| v.seats.iter().any(|s| s.occupant == Some(fnv_sim::FormId::PLAYER_REF.0)))
}

fn trunk_point(v: &VehicleSeatSnapshot) -> Vec3 {
    Vec3::new(0.0, -(v.half_extents[1].abs() + TRUNK_BEHIND), 0.0)
}

fn prompt_for(v: &VehicleSeatSnapshot, u: VehicleUse, distance: f32) -> Targeted {
    let (name, verb) = match (&v.use_prompt, u) {
        (VehicleUsePrompt::Label(label), _) => {
            let (name, mut action) = labelled(&v.name, label);
            // A mod can put its seat verb first and trunk access on an
            // additional binding. Leave those bindings and the name intact.
            if v.parked {
                if let Some(start) = action.find(crate::hud_widget::MARK) {
                    action.replace_range(..start, "");
                }
            }
            (name, action)
        }
        (_, VehicleUse::Trunk) => (trf("{name} Trunk", &[("name", &v.name)]), u.verb().into()),
        _ => (v.name.clone(), u.verb().into()),
    };
    // Not a reference: `Source::Mod` keeps activation off it, the mod takes the key.
    Targeted {
        form_id: u32::default(),
        name,
        action: Action::Custom(verb),
        distance,
        source: Source::Mod,
        crime: false,
        empty: false,
        through: None,
    }
}

/// Shows the vehicle prompt when nothing else is targeted, or only another player who sits
/// in a vehicle this one can use ([`over_seated`]).
pub(crate) fn show_vehicle_prompt(
    bridge: Option<Res<Phase2dBridge>>,
    player: Option<Res<Player>>,
    seat: Option<Res<PlayerSeat>>,
    mates: Option<Res<crate::coop_social::SocialMates>>,
    mut target: ResMut<Target>,
) {
    let other = match target.0.as_ref() {
        None => None,
        Some(t) if mates.is_some_and(|m| crate::coop_social::is_stand_in_target(t, &m)) => Some(t.form_id),
        Some(_) => return,
    };
    let (Some(bridge), Some(player)) = (bridge, player) else {
        return;
    };
    if seat.is_some_and(|s| s.hold.is_some() || s.on.is_some()) {
        return;
    }
    let feet = Vec3::from_array(player.feet);
    let vehicles = bridge.vehicle_snapshots(true);
    if in_a_seat(&vehicles) {
        return;
    }
    if other.is_some_and(|other| !over_seated(&vehicles, feet, other)) {
        return;
    }
    let best = vehicles
        .iter()
        .filter_map(|v| choose_use(v, feet).map(|(u, d)| (v, u, d)))
        .min_by(|a, b| a.2.total_cmp(&b.2));
    if let Some((v, u, d)) = best {
        target.0 = Some(prompt_for(v, u, d));
    }
}

pub(crate) struct VehiclePromptPlugin;

impl Plugin for VehiclePromptPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            show_vehicle_prompt
                .in_set(crate::PlaySet::Activation)
                .after(crate::activate::find_target)
                .before(crate::quick_loot::follow)
                .run_if(crate::codemods::host_active_or_standalone).run_if(in_state(crate::PlayState::Playing)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codemod_p2d::SeatSnapshot;
    use fnv_codemod::owned_handles::HandleToken;

    fn car() -> VehicleSeatSnapshot {
        let seat = |role, x, y| SeatSnapshot {
            index: 0,
            role,
            local_pos: [x, y, 60.0],
            exit_offset: [0.0; 3],
            occupant: None,
        };
        VehicleSeatSnapshot {
            token: HandleToken::new(1).unwrap(),
            mod_id: "m".into(),
            vehicle_key: "k".into(),
            asset: "a".into(),
            linear_vel: [0.0; 3],
            speed_kmh: 0.0,
            parked: false,
            use_prompt: VehicleUsePrompt::Default,
            seat_motions: Default::default(),
            seat_exits: Default::default(),
            seat_moves: Default::default(),
            name: "Test Car".into(),
            pos: [1000.0, 2000.0, 0.0],
            rot: Quat::IDENTITY.to_array(),
            half_extents: [75.0, 180.0, 30.0],
            has_trunk: true,
            seats: vec![
                seat(SeatRole::Driver, -34.0, 24.0),
                seat(SeatRole::Passenger, 34.0, 24.0),
                seat(SeatRole::Passenger, -30.0, -36.0),
            ],
        }
    }

    #[test]
    fn a_parked_proxy_only_offers_the_trunk_at_the_trunk() {
        let mut v = car();
        v.parked = true;
        assert_eq!(choose_use(&v, Vec3::new(880., 2024., 0.)), None);
        assert_eq!(choose_use(&v, Vec3::new(1000., 1800., 0.)).unwrap().0, VehicleUse::Trunk);
    }

    #[test]
    fn a_parked_car_keeps_the_actions_key_without_advertising_a_seat() {
        let mut v = car();
        let m = crate::hud_widget::MARK;
        v.use_prompt = VehicleUsePrompt::Label(format!("Drive{m}Car{m}Actions{m}G{m}Up"));
        v.parked = true;
        let (u, d) = choose_use(&v, Vec3::new(1000., 1800., 0.)).unwrap();
        let t = prompt_for(&v, u, d);
        assert_eq!(t.name, "Car");
        let Action::Custom(word) = t.action else { panic!("missing action") };
        assert_eq!(added_lines(&word, false), Some((String::new(), vec![("G)".into(), "Actions".into())])));
        v.parked = false;
        let Action::Custom(word) = prompt_for(&v, u, d).action else { panic!("missing action") };
        assert_eq!(added_lines(&word, false).unwrap().0, "Drive");
    }

    #[test]
    fn prompt_names_the_vehicle_and_nearest_use() {
        let v = car();
        for (x, y, verb, name) in [
            (880., 2024., "Drive", "Test Car"),
            (1120., 2024., "Passenger Seat", "Test Car"),
            (880., 1964., "Back Seat", "Test Car"),
            (1000., 1760., "Open Trunk", "Test Car Trunk"),
        ] {
            let (usage, distance) = choose_use(&v, Vec3::new(x, y, 0.)).unwrap();
            let prompt = prompt_for(&v, usage, distance);
            assert_eq!(prompt.action, Action::Custom(verb.into()));
            assert_eq!(prompt.name, name);
        }
    }

    #[test]
    fn skips_taken_seats_and_missing_trunk() {
        let mut v = car();
        v.has_trunk = false;
        v.seats[0].occupant = Some(fnv_sim::FormId::PLAYER_REF.0);
        let feet = Vec3::new(880., 2024., 0.);
        assert_eq!(choose_use(&v, feet).unwrap().0, VehicleUse::BackSeat);
        v.seats.truncate(1);
        assert!(choose_use(&v, feet).is_none());
    }

    #[test]
    fn a_seated_players_car_keeps_its_prompt_while_a_seat_is_left() {
        let mut v = car();
        v.seats[1].occupant = Some(77);
        let (door, behind) = (Vec3::new(1120., 2024., 0.), Vec3::new(1000., 1760., 0.));
        let over = |v: &VehicleSeatSnapshot, at, who| over_seated(std::slice::from_ref(v), at, who);
        assert!(over(&v, door, 77) && over(&v, behind, 77));
        assert!(!over(&v, door, 78), "somebody beside the car");
        assert!(!over(&v, Vec3::new(1400., 2024., 0.), 77), "out of reach");
        v.seats[0].occupant = Some(fnv_sim::FormId::PLAYER_REF.0);
        assert!(!over(&v, door, 77), "side by side in the car");
        v.seats[0].occupant = None;
        for s in &mut v.seats {
            s.occupant.get_or_insert(5);
        }
        assert!(!over(&v, door, 77), "full: they can be spoken to at the door");
        assert!(over(&v, behind, 77));
        v.has_trunk = false;
        assert!(!over(&v, behind, 77));
        v.use_prompt = VehicleUsePrompt::None;
        v.seats[0].occupant = None;
        assert!(!over(&v, door, 77));
    }

    #[test]
    fn rotated_chassis_controls_range_and_trunk_position() {
        let mut v = car();
        v.rot = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2).to_array();
        let (usage, distance) = choose_use(&v, Vec3::new(1240., 2000., 0.)).unwrap();
        assert_eq!(usage, VehicleUse::Trunk);
        assert!((distance - 60.).abs() < 0.01);
        assert!(choose_use(&v, Vec3::new(1340., 2000., 0.)).is_none());
    }

    /// jojokengly's review of #8889: a zero rotation is no rotation (as the bridge places
    /// the seats), and a negative half extent measures like its positive one.
    #[test]
    fn degenerate_rotation_and_negative_extents_still_prompt() {
        let mut v = car();
        v.rot = [0.0; 4];
        let (usage, _) = choose_use(&v, Vec3::new(880., 2024., 0.)).expect("prompted");
        assert_eq!(usage, VehicleUse::Driver);
        let mut v = car();
        v.half_extents = [-75.0, -180.0, -30.0];
        let (usage, distance) = choose_use(&v, Vec3::new(880., 2024., 0.)).expect("prompted");
        assert_eq!(usage, VehicleUse::Driver);
        assert!((distance - 45.).abs() < 0.01);
        assert_eq!(choose_use(&v, Vec3::new(1000., 1760., 0.)).unwrap().0, VehicleUse::Trunk);
    }

    /// A gunner's seat between the driver's and the first passenger's does not make the
    /// front passenger seat a back seat.
    #[test]
    fn back_seats_count_passenger_seats_only() {
        let mut v = car();
        v.seats.insert(
            1,
            SeatSnapshot { index: 0, role: SeatRole::Gunner, local_pos: [0.0, -60.0, 90.0], exit_offset: [0.0; 3], occupant: None },
        );
        assert_eq!(choose_use(&v, Vec3::new(1120., 2024., 0.)).unwrap().0, VehicleUse::Passenger);
        assert_eq!(choose_use(&v, Vec3::new(880., 1964., 0.)).unwrap().0, VehicleUse::BackSeat);
        // A taken front seat still counts: the next passenger seat stays a back seat.
        v.seats[2].occupant = Some(1);
        assert_eq!(choose_use(&v, Vec3::new(880., 1964., 0.)).unwrap().0, VehicleUse::BackSeat);
    }

    /// The prompt is a mod's own: activation must leave it alone (no `FormId(0)` reference).
    #[test]
    fn the_prompt_is_marked_as_the_mods() {
        let v = car();
        let (usage, distance) = choose_use(&v, Vec3::new(880., 2024., 0.)).unwrap();
        assert_eq!(prompt_for(&v, usage, distance).source, Source::Mod);
    }

    /// Each word of the prompt has a line in every shipped language file (`lang/`).
    #[test]
    fn prompt_words_are_translated() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lang");
        let mut files = 0;
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let p = e.path();
            if p.extension().is_none_or(|x| x != "toml") {
                continue;
            }
            files += 1;
            let id = p.file_stem().unwrap().to_string_lossy().to_string();
            let table = fnv_util::words::Table::parse(&id, &std::fs::read_to_string(&p).unwrap()).unwrap();
            for en in ["Drive", "Passenger Seat", "Back Seat", "Open Trunk", "{name} Trunk"] {
                assert!(table.get(en).is_some_and(|t| !t.is_empty()), "{id}: no line for {en:?}");
            }
        }
        assert!(files > 1, "no language files in {}", dir.display());
    }

    #[test]
    fn prompt_none_hides_every_use() {
        let mut v = car();
        v.use_prompt = VehicleUsePrompt::None;
        let driver_door = Vec3::new(1000.0 - 120.0, 2024.0, 0.0);
        let trunk = Vec3::new(1000.0, 2000.0 - 240.0, 0.0);
        assert!(choose_use(&v, driver_door).is_none());
        assert!(choose_use(&v, trunk).is_none());
        v.use_prompt = VehicleUsePrompt::Default;
        assert!(choose_use(&v, driver_door).is_some());
    }

    #[test]
    fn seatless_trunkless_body_shows_no_prompt() {
        let mut v = car();
        v.seats.clear();
        v.has_trunk = false;
        assert!(choose_use(&v, Vec3::new(1000.0 - 120.0, 2024.0, 0.0)).is_none());
    }

    #[test]
    fn prompt_label_replaces_the_verb_but_keeps_the_choice() {
        let mut v = car();
        v.use_prompt = VehicleUsePrompt::Label("Pick Up".into());
        let (u, d) = choose_use(&v, Vec3::new(1000.0, 2000.0 - 240.0, 0.0)).unwrap();
        assert_eq!(u, VehicleUse::Trunk);
        let t = prompt_for(&v, u, d);
        assert_eq!(t.action, Action::Custom("Pick Up".into()));
        assert_eq!(t.name, "Test Car");
    }

    #[test]
    fn a_label_may_name_the_vehicle_and_added_lines() {
        let m = crate::hud_widget::MARK;
        let mut v = car();
        v.use_prompt = VehicleUsePrompt::Label(format!("Drive{m}Dusty{m}Actions{m}G{m}D-Pad Up"));
        let t = prompt_for(&v, VehicleUse::Driver, 1.0);
        assert_eq!(t.name, "Dusty");
        let Action::Custom(word) = &t.action else { panic!("a custom action") };
        assert_eq!(added_lines(word, false), Some(("Drive".into(), vec![("G)".into(), "Actions".into())])));
        assert_eq!(added_lines(word, true).unwrap().1[0].0, "D-Pad Up)");
        assert_eq!(added_lines("Drive", false), None);
        // Two lines, no verb of its own, and a word cut short.
        let two = format!("{m}Actions{m}G{m}D-Pad Up{m}Brush{m}H{m}D-Pad Down");
        let (verb, lines) = added_lines(&two, false).unwrap();
        assert_eq!((verb.as_str(), lines.len(), lines[1].1.as_str()), ("", 2, "Brush"));
        assert_eq!(added_lines(&format!("Ride{m}Actions{m}G"), false), None);
    }
}
