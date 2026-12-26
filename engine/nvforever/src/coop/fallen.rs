//! Another player's body, knocked down, kept where their own game has it (with careful falls:
//! code mods, or Experimental ragdolls).
//!
//! Each game drops its own ragdoll of a thrown player. One that catches on a parked car in
//! the player's game slides past it in another: a rider thrown at 60 mph lay 3,000 units from
//! their copy, which was gone for most of a second and then got up beside them [observed in
//! NVForever, 2026-12-26]. So a player who lies sends where the body is ([`super::send`]), and
//! the copies follow it from the start of the fall ([`fnv_phys::PhysWorld::follow_ragdoll`]).
//! A game from before that sends the place the player stood at all the while: its player's
//! copy falls on its own, as it did.

use super::{label, place_of, Coop, Peer};
use bevy::prelude::*;
use nvf_coop::net::{flag, PlayerState};
use nvf_play::phys::PhysState;
use nvf_play::Location;

/// How far, level, the place sent moves while its player lies before it is known to be the
/// body's, game units [design: a player who lies is not moved otherwise].
const BODY_MOVES: f32 = 8.0;
/// Farther than this from its player's body for [`LOST_SECONDS`], a copy is held up by
/// something its player's body passed, and is put there [design].
const LOST: f32 = 192.0;
const LOST_SECONDS: f32 = 0.6;
/// This far off it is put there at once [design].
const LOST_FAR: f32 = 1024.0;
/// Over how much of the newest states a body's speed is read, seconds, and how far ahead of
/// the last one it is carried on [design].
const SPEED_WINDOW: f32 = 0.08;
const AHEAD: f32 = 0.15;
/// The fastest a body is taken to go, game units a second [design: above any throw].
const FASTEST: f32 = 3000.0;

/// What a fall of another player told here so far.
#[derive(Default)]
pub(super) struct Fallen {
    first: Option<[f32; 3]>,
    /// The place it sends is its body's, from the state of this time on.
    pub(super) told: Option<f32>,
    /// Seconds its copy has been [`LOST`].
    lost: f32,
}

impl Fallen {
    /// The state of `at` says `feet`: since when that is the body's place, if it is.
    fn hear(&mut self, at: f32, feet: [f32; 3]) -> Option<f32> {
        let first = *self.first.get_or_insert(feet);
        if self.told.is_none() && (feet[0] - first[0]).hypot(feet[1] - first[1]) > BODY_MOVES {
            self.told = Some(at);
        }
        self.told
    }

    /// Whether the copy, `gap` from the body, is to be put there now.
    fn lost(&mut self, gap: f32, dt: f32) -> bool {
        self.lost = if gap > LOST { self.lost + dt } else { 0.0 };
        let now = gap > LOST_FAR || self.lost > LOST_SECONDS;
        if now {
            self.lost = 0.0;
        }
        now
    }
}

/// Where a lying player's body is at `now`, and how fast it goes, by the states that came
/// from `since` on. `None` until two of them tell its speed: the one before says where the
/// character was put, beside the vehicle.
fn body_at<'a>(samples: impl DoubleEndedIterator<Item = &'a (f32, PlayerState)>, since: f32, now: f32) -> Option<([f32; 3], [f32; 3])> {
    let mut back = samples.rev();
    let &(at, last) = back.next()?;
    let feet = Vec3::from_array(last.feet);
    let (t, s) = back.take_while(|(t, s)| *t >= since && s.has(flag::LYING) && s.place == last.place).find(|(t, _)| at - t >= SPEED_WINDOW)?;
    let velocity = ((feet - Vec3::from_array(s.feet)) / (at - t)).clamp_length_max(FASTEST);
    Some(((feet + velocity * (now - at).clamp(0.0, AHEAD)).to_array(), velocity.to_array()))
}

/// The copies of the players who lie follow their bodies. After [`super::downed`], for the
/// next step of the physics.
pub(super) fn follow(time: Res<Time>, mut coop: ResMut<Coop>, phys: Option<ResMut<PhysState>>, loc: Option<Res<Location>>) {
    let (Some(mut phys), Some(loc)) = (phys, loc) else { return };
    let (now, dt) = (time.elapsed_secs(), time.delta_secs());
    if dt <= 0.0 || !coop.peers.values().any(|p| p.knocked) || !phys.world.careful_falls() {
        return;
    }
    let here = place_of(&loc);
    for (&id, p) in &mut coop.peers {
        step(id, p, here, &mut phys.world, now, dt);
    }
}

fn step(id: u8, p: &mut Peer, here: nvf_coop::net::Place, world: &mut fnv_phys::PhysWorld, now: f32, dt: f32) {
    let Some(&(at, newest)) = p.samples.back().filter(|_| p.knocked && !p.lost) else { return };
    if newest.place != here || newest.loading() {
        return;
    }
    let Some(since) = p.fallen.hear(at, newest.feet) else { return };
    let Some((place, velocity)) = body_at(p.samples.iter(), since, now) else { return };
    let body = p.reference(id);
    let Some(gap) = world.follow_ragdoll(body, place, velocity, dt) else { return };
    if p.fallen.lost(gap, dt) && world.place_ragdoll(body, place, velocity) {
        info!("co-op: {}'s body was {gap:.0} units from where its own game has it: put there", label(id, &p.name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_coop::net::Place;

    fn lies(x: f32) -> PlayerState {
        PlayerState { flags: flag::LYING, ..PlayerState::at(Place::Exterior(1), [x, 0.0, 0.0], 0.0) }
    }

    #[test]
    fn a_place_that_never_moves_is_not_the_bodys() {
        let mut old = Fallen::default();
        assert!((0..60).all(|i| old.hear(i as f32, [100.0, 50.0, 8.0]).is_none()));
        assert_eq!(old.hear(60.0, [100.0, 50.0, 60.0]), None, "nor one that only comes down");
        let mut new = Fallen::default();
        assert_eq!(new.hear(1.0, [100.0, 50.0, 8.0]), None);
        assert_eq!(new.hear(1.1, [140.0, 50.0, 8.0]), Some(1.1));
        assert_eq!(new.hear(1.2, [100.0, 50.0, 8.0]), Some(1.1), "known for the rest of the fall");
    }

    #[test]
    fn a_body_is_carried_on_at_its_speed_only_for_a_moment() {
        let states: Vec<_> = (0..6).map(|i| (i as f32 * 0.05, lies(i as f32 * 50.0))).collect();
        let (at, v) = body_at(states.iter(), 0.0, 0.3).unwrap();
        assert!((v[0] - 1000.0).abs() < 1.0 && (at[0] - 300.0).abs() < 1.0, "{at:?} {v:?}");
        let (at, _) = body_at(states.iter(), 0.0, 9.0).unwrap();
        assert!((at[0] - 400.0).abs() < 1.0, "none came for long: {at:?}");
        // Where it stood before the fall says nothing about how fast it goes.
        let stood = [(0.0, PlayerState { flags: 0, ..lies(-900.0) }), (0.1, lies(0.0))];
        assert_eq!(body_at(stood.iter(), 0.0, 0.1), None);
        assert_eq!(body_at(states.iter(), 0.2, 0.3), None, "one state of the body's own place");
        assert_eq!(body_at([].iter(), 0.0, 0.0), None);
    }

    #[test]
    fn a_copy_held_up_is_put_at_its_player_once() {
        let mut f = Fallen::default();
        assert!((0..100).all(|_| !f.lost(LOST - 1.0, 0.1)));
        assert!(f.lost(LOST_FAR + 1.0, 0.016));
        let held = (0..100).position(|_| f.lost(LOST + 1.0, 0.1)).unwrap();
        assert!((6..=7).contains(&held), "{held}");
        assert!(!f.lost(LOST + 1.0, 0.1), "counted again from there");
    }
}
