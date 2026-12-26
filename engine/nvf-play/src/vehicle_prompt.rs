//! The `[E]` prompt for a mod's wheeled vehicle: what E would do and to which vehicle.
//!
//! Standing by a car shows its name and the use E takes: "Drive", "Passenger Seat",
//! "Back Seat" or "Open Trunk". The use is whichever is nearest the player, a free seat
//! or the trunk point just behind the chassis. A vehicle counts as near when the player
//! stands within [`USE_RANGE`] of its chassis box. The vehicle mod makes the same choice
//! when E is pressed (`moto-test`'s `try_enter_nearest_car`), so the prompt and the
//! action agree. The prompt only labels: entering and opening stay with the mod. A mod sets
//! per vehicle what the prompt offers (`vehicles.set-use-prompt`): the engine's verb, no
//! prompt, or its own label.

use bevy::prelude::*;

use crate::activate::{outcome::Action, pick::Source, Target, Targeted};
use crate::codemod_p2d::{Phase2dBridge, VehicleSeatSnapshot};
use crate::furniture::PlayerSeat;
use crate::player::Player;
use fnv_codemod::phase2d::VehicleUsePrompt;

/// How close to a vehicle's chassis box (game units) the player must stand to use it.
pub const USE_RANGE: f32 = 150.0;
/// How far behind the chassis box the trunk point sits (game units, 0.25 m).
pub const TRUNK_BEHIND: f32 = 17.5;
const PLAYER_REF: u32 = 0x14;

/// What E does to a vehicle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VehicleUse {
    Seat(usize),
    Trunk,
}

impl VehicleUse {
    pub fn verb(self) -> &'static str {
        match self {
            VehicleUse::Seat(0) => "Drive",
            VehicleUse::Seat(1) => "Passenger Seat",
            VehicleUse::Seat(_) => "Back Seat",
            VehicleUse::Trunk => "Open Trunk",
        }
    }
}

fn local_point(v: &VehicleSeatSnapshot, world: Vec3) -> Vec3 {
    let rot = Quat::from_array(v.rot).normalize();
    rot.inverse() * (world - Vec3::from_array(v.pos))
}

/// Distance from `player` to the vehicle's chassis box (0 inside it).
pub fn chassis_distance(v: &VehicleSeatSnapshot, player: Vec3) -> f32 {
    let p = local_point(v, player);
    let he = Vec3::from_array(v.half_extents);
    (p - p.clamp(-he, he)).length()
}

/// The use E takes on `v` for a player standing at `player`, and the chassis distance;
/// `None` when its mod turned the prompt off, it is out of range, or it has no free seat and
/// no trunk.
pub fn choose_use(v: &VehicleSeatSnapshot, player: Vec3) -> Option<(VehicleUse, f32)> {
    if v.use_prompt == VehicleUsePrompt::None {
        return None;
    }
    let d = chassis_distance(v, player);
    if !d.is_finite() || d > USE_RANGE {
        return None;
    }
    let p = local_point(v, player);
    let mut best: Option<(VehicleUse, f32)> = None;
    let mut consider = |u: VehicleUse, at: Vec3| {
        let dist = p.distance(at);
        if best.is_none_or(|(_, b)| dist < b) {
            best = Some((u, dist));
        }
    };
    for s in v.seats.iter().filter(|s| s.occupant.is_none()) {
        consider(VehicleUse::Seat(s.index), Vec3::from_array(s.local_pos));
    }
    if v.has_trunk {
        consider(VehicleUse::Trunk, Vec3::new(0.0, -(v.half_extents[1] + TRUNK_BEHIND), 0.0));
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
    let parts: Vec<&str> = action.split(crate::hud_widget::MARK).collect();
    let (verb, rest) = parts.split_first()?;
    if rest.is_empty() || !rest.len().is_multiple_of(3) {
        return None;
    }
    let lines = rest.as_chunks::<3>().0.iter().map(|c| (format!("{})", if pad { c[2] } else { c[1] }), c[0].to_string()));
    Some((verb.to_string(), lines.collect()))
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
        (_, VehicleUse::Trunk) => (format!("{} Trunk", v.name), u.verb().into()),
        (_, VehicleUse::Seat(_)) => (v.name.clone(), u.verb().into()),
    };
    Targeted {
        form_id: 0,
        name,
        action: Action::Custom(verb),
        distance,
        source: Source::Bounds,
        crime: false,
        empty: false,
        through: None,
    }
}

/// Shows the vehicle prompt when nothing else is targeted.
pub fn show_vehicle_prompt(
    bridge: Option<Res<Phase2dBridge>>,
    player: Option<Res<Player>>,
    seat: Option<Res<PlayerSeat>>,
    mut target: ResMut<Target>,
) {
    if target.0.is_some() {
        return;
    }
    let (Some(bridge), Some(player)) = (bridge, player) else { return };
    if seat.is_some_and(|s| s.hold.is_some() || s.on.is_some()) {
        return;
    }
    let feet = Vec3::from_array(player.feet);
    let vehicles = bridge.vehicle_snapshots(true);
    if vehicles
        .iter()
        .any(|v| v.seats.iter().any(|s| s.occupant == Some(PLAYER_REF)))
    {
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

pub struct VehiclePromptPlugin;

impl Plugin for VehiclePromptPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            show_vehicle_prompt
                .in_set(crate::PlaySet::Activation)
                .after(crate::activate::find_target)
                .before(crate::quick_loot::follow)
                .run_if(in_state(crate::PlayState::Playing)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codemod_p2d::SeatSnapshot;
    use fnv_codemod::phase2d::SeatRole;
    use fnv_codemod::owned_handles::HandleToken;

    fn car(occupied_driver: bool) -> VehicleSeatSnapshot {
        let seat = |index: usize, role, x: f32, y: f32, occupant| SeatSnapshot {
            index,
            role,
            local_pos: [x, y, 60.0],
            exit_offset: [0.0; 3],
            occupant,
        };
        VehicleSeatSnapshot {
            token: HandleToken::new(1).unwrap(),
            mod_id: "m".into(),
            vehicle_key: "k".into(),
            asset: "a".into(),
            pos: [1000.0, 2000.0, 0.0],
            rot: [0.0, 0.0, 0.0, 1.0],
            linear_vel: [0.0; 3],
            speed_kmh: 0.0,
            name: "Chryslus Highwayman".into(),
            half_extents: [75.0, 180.0, 30.0],
            has_trunk: true,
            parked: false,
            use_prompt: VehicleUsePrompt::Default,
            seat_motions: Default::default(),
            seat_exits: Default::default(),
            seat_moves: Default::default(),
            seats: vec![
                seat(0, SeatRole::Driver, -34.0, 24.0, occupied_driver.then_some(7)),
                seat(1, SeatRole::Passenger, 34.0, 24.0, None),
                seat(2, SeatRole::Passenger, -30.0, -36.0, None),
            ],
        }
    }

    #[test]
    fn a_parked_proxy_only_offers_the_trunk_at_the_trunk() {
        let mut v = car(false);
        v.parked = true;
        assert_eq!(choose_use(&v, Vec3::new(880., 2024., 0.)), None);
        assert_eq!(choose_use(&v, Vec3::new(1000., 1800., 0.)).unwrap().0, VehicleUse::Trunk);
    }

    #[test]
    fn a_parked_car_keeps_the_actions_key_without_advertising_a_seat() {
        let mut v = car(false);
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
    fn driver_door_says_drive_with_the_car_name() {
        let v = car(false);
        let (u, d) = choose_use(&v, Vec3::new(1000.0 - 120.0, 2024.0, 0.0)).unwrap();
        assert_eq!(u, VehicleUse::Seat(0));
        assert!((d - 45.0).abs() < 0.01);
        let t = prompt_for(&v, u, d);
        assert_eq!(t.action, Action::Custom("Drive".into()));
        assert_eq!(t.name, "Chryslus Highwayman");
    }

    #[test]
    fn passenger_side_back_and_trunk_pick_their_own_use() {
        let v = car(false);
        assert_eq!(choose_use(&v, Vec3::new(1120.0, 2024.0, 0.0)).unwrap().0, VehicleUse::Seat(1));
        assert_eq!(choose_use(&v, Vec3::new(880.0, 1964.0, 0.0)).unwrap().0, VehicleUse::Seat(2));
        let (u, _) = choose_use(&v, Vec3::new(1000.0, 2000.0 - 240.0, 0.0)).unwrap();
        assert_eq!(u, VehicleUse::Trunk);
        assert_eq!(prompt_for(&v, u, 0.0).name, "Chryslus Highwayman Trunk");
    }

    #[test]
    fn prompt_none_hides_every_use() {
        let mut v = car(false);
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
        let mut v = car(false);
        v.seats.clear();
        v.has_trunk = false;
        assert!(choose_use(&v, Vec3::new(1000.0 - 120.0, 2024.0, 0.0)).is_none());
    }

    #[test]
    fn prompt_label_replaces_the_verb_but_keeps_the_choice() {
        let mut v = car(false);
        v.use_prompt = VehicleUsePrompt::Label("Pick Up".into());
        let (u, d) = choose_use(&v, Vec3::new(1000.0, 2000.0 - 240.0, 0.0)).unwrap();
        assert_eq!(u, VehicleUse::Trunk);
        let t = prompt_for(&v, u, d);
        assert_eq!(t.action, Action::Custom("Pick Up".into()));
        assert_eq!(t.name, "Chryslus Highwayman");
    }

    #[test]
    fn a_label_may_name_the_vehicle_and_added_lines() {
        let m = crate::hud_widget::MARK;
        let mut v = car(false);
        v.use_prompt = VehicleUsePrompt::Label(format!("Drive{m}Dusty{m}Actions{m}G{m}D-Pad Up"));
        let t = prompt_for(&v, VehicleUse::Seat(0), 1.0);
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

    #[test]
    fn taken_seat_is_skipped_and_far_away_shows_nothing() {
        let v = car(true);
        assert_eq!(choose_use(&v, Vec3::new(880.0, 2024.0, 0.0)).unwrap().0, VehicleUse::Seat(2));
        assert!(choose_use(&v, Vec3::new(1000.0 - 300.0, 2000.0, 0.0)).is_none());
    }

    #[test]
    fn rotated_car_uses_its_own_frame() {
        let mut v = car(false);
        // Turned 90 degrees: forward (+Y local) now points along -X world.
        v.rot = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2).to_array();
        // Behind the car is +X world.
        let (u, _) = choose_use(&v, Vec3::new(1000.0 + 240.0, 2000.0, 0.0)).unwrap();
        assert_eq!(u, VehicleUse::Trunk);
    }
}
