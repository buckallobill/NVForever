//! A player's own game tells each shove where it takes it. Only the ordinary
//! lying state can start a fall. See docs/design/coop-anim-sync.md, "A player's fall".

use super::*;
use crate::knockouts::KnockedOut;
use crate::ragdoll::{Corpse, PlayerRig, Ragdolls};
use nvf_coop::acts::{player_throw, FallId, Lie, What};
use nvf_play::phys::PhysState;

/// Read at both calls to Game::take_shove, independent of the camera and rig.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct OwnFall<'w, 's> {
    coop: Option<Res<'w, Coop>>,
    loc: Option<Res<'w, Location>>,
    loading: Option<Res<'w, Loading>>,
    count: Local<'s, u16>,
}

impl OwnFall<'_, '_> {
    fn send(&mut self, number: u32, what: impl FnOnce(FallId, Place) -> Option<What>) {
        let Some(link) = self.coop.as_deref().and_then(|c| c.link.as_ref()) else { return };
        let Some(loc) = self.loc.as_deref().filter(|_| !self.loading.as_deref().is_some_and(Loading::travelling)) else { return };
        let Some(fall) = link.fall_id(number) else { return };
        if let Some(what) = what(fall, place_of(loc)) {
            *self.count = self.count.wrapping_add(1);
            link.send_own_act(*self.count, what);
        }
    }

    pub(crate) fn shove(&mut self, number: u32, v: Option<[f32; 3]>, again: bool) {
        self.send(number, |fall, place| player_throw(fall, place, again, v?));
    }
}

/// The pelvis can be still before the solver puts the body to sleep. As for
/// NPCs, two samples slower than 20 units/s count. No history of throws is sent.
pub(super) fn rest_out(
    mut tell: OwnFall,
    doing: Doing,
    bodies: Query<&Corpse, With<PlayerRig>>,
    mut last: Local<Option<(u32, f32, Vec3)>>,
) {
    let me = FormId::PLAYER_REF;
    let game = doing.script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game);
    let k = game.filter(|g| !g.is_dead(me)).and_then(|g| g.knockout(me)).filter(|k| k.lying());
    let (Some(k), Some(number)) = (k, doing.knockdown.as_deref().and_then(|d| d.fall_number())) else {
        *last = None;
        return;
    };
    let now = doing.time.as_deref().map_or(0.0, Time::elapsed_secs);
    if last.is_some_and(|(n, at, _)| n == number && now - at < 0.25) {
        return;
    }
    let (Some(phys), Ok(body)) = (doing.phys.as_deref(), bodies.single()) else { return };
    let Some(mut lie) = lies::lie_of(phys, me.0, body, &k) else { return };
    let pelvis = Vec3::from_array(lie.pelvis.at);
    let slow = last.replace((number, now, pelvis)).is_some_and(|(n, at, was)| n == number && pelvis.distance(was) <= 20.0 * (now - at));
    if lie.at_rest || slow {
        lie.at_rest = true;
        tell.send(number, |fall, place| Some(What::PlayerRest { fall, place, lie }));
    }
}

/// A relay can precede the roster, or a new generation's state can follow
/// its first act. Never create a peer or reset the current fall from an act.
#[derive(Default)]
pub(super) struct Inbox {
    queued: VecDeque<(u8, FallId, What, f32)>,
}

impl Inbox {
    pub fn hear(&mut self, id: u8, what: What, now: f32) {
        let (What::PlayerThrow { fall, .. } | What::PlayerRest { fall, .. }) = what else { return };
        self.queued.retain(|&(who, was, _, at)| now - at < acts::WAIT && (who != id || was == fall));
        if self.queued.iter().filter(|e| e.0 == id).count() < 8 {
            self.queued.push_back((id, fall, what, now));
        }
    }

    pub fn forget(&mut self, id: u8) {
        self.queued.retain(|e| e.0 != id);
    }

    pub fn deliver(&mut self, id: u8, current: &mut Fall, now: f32) {
        self.queued.retain(|&(who, fall, what, at)| {
            if now - at >= acts::WAIT {
                return false;
            }
            if who == id && Some(fall) == current.id {
                current.hear(what, at);
                return false;
            }
            true
        });
    }
}

#[derive(Default)]
pub(super) struct Fall {
    pub id: Option<FallId>,
    since: Option<(Place, f32)>,
    fell_here: bool,
    launched: bool,
    waiting: VecDeque<(Place, f32, bool, [f32; 3])>,
    rest: Option<(Place, f32, Lie)>,
    unseen: Option<f32>,
}

impl Fall {
    pub fn pending(&self) -> bool {
        !self.waiting.is_empty() || self.rest.is_some()
    }

    pub fn hear(&mut self, what: What, now: f32) {
        match what {
            What::PlayerThrow { fall, place, again, velocity } if self.id == Some(fall) => {
                // Bound the queue even while time is stopped or a rig never appears.
                if self.waiting.len() < 8 {
                    self.waiting.push_back((place, now, again, velocity.map(f32::from)));
                }
                self.rest = None;
                self.unseen = None;
            }
            What::PlayerRest { fall, place, lie } if self.id == Some(fall) => self.rest = Some((place, now, lie)),
            _ => {}
        }
    }

    /// Only the player's state can give a waiting impulse a body. In particular
    /// a revive also says lying, but can never inherit a throw.
    pub fn observe(&mut self, s: &PlayerState, here: Place, unavailable: bool, lying: bool, drawn: bool, now: f32) {
        if unavailable || !lying || s.has(flag::DOWN) || s.loading() || s.place != here || s.fall.is_none() {
            *self = default();
            return;
        }
        if self.id != s.fall || self.since.is_none_or(|(place, _)| place != here) {
            *self = Self { id: s.fall, since: Some((here, now)), fell_here: drawn, ..default() };
        }
        self.expire(s, now);
    }

    pub(super) fn expire(&mut self, s: &PlayerState, now: f32) {
        let here = s.place;
        self.waiting.retain(|&(place, at, again, _)| {
            place == here && now - at < acts::WAIT && (again || (!self.launched && self.since.is_none_or(|(_, t)| now - t < acts::WAIT)))
        });
        self.rest = self.rest.filter(|(place, at, lie)| {
            *place == here && now - at < acts::WAIT && Vec3::from_array(lie.pelvis.at).distance(Vec3::from_array(s.feet)) <= 4096.0
        });
    }

    fn may_move(&mut self, seen: impl FnOnce() -> bool, now: f32) -> bool {
        if !self.fell_here {
            return true;
        }
        let (ok, unseen) = replication::may_lay(seen(), false, self.unseen, now);
        self.unseen = unseen;
        ok
    }

    /// Consume only once the local ragdoll can actually take it. In particular
    /// an unseen or unloaded body must not store a launch until the next visit.
    fn throw(&mut self, mut give: impl FnMut(bool, [f32; 3]) -> bool) {
        if self.since.is_none() {
            return;
        }
        while let Some(&(_, _, again, v)) = self.waiting.front() {
            if again || !self.launched {
                if !give(again, v) {
                    break;
                }
                self.launched = true;
                self.fell_here = true;
            }
            self.waiting.pop_front();
        }
    }
}

/// After the physics world builds the body from the locally drawn bones. A
/// further push goes through the ordinary pelvis hit path.
pub(super) fn apply(
    mut coop: ResMut<Coop>,
    mut phys: Option<ResMut<PhysState>>,
    mut ragdolls: ResMut<Ragdolls>,
    mut bodies: Query<(&RefVisual, &KnockedOut, &mut Corpse, &InheritedVisibility)>,
    about: replication::AboutBodies,
    loading: Option<Res<Loading>>,
) {
    if loading.as_deref().is_some_and(Loading::travelling) {
        coop.fall_in = default();
        for p in coop.peers.values_mut() {
            p.fall = default();
        }
        return;
    }
    let now = about.time.elapsed_secs();
    for (&id, p) in &mut coop.peers {
        // Only consecutive eligible checks of both poses count as hidden.
        let unseen = p.fall.unseen.take();
        let Some(phys) = phys.as_deref_mut() else { continue };
        if !p.knocked || p.lost || !p.fall.pending() {
            continue;
        }
        let Some(s) = p.newest().filter(|s| s.fall == p.fall.id && s.has(flag::LYING) && !s.has(flag::DOWN) && !s.loading()) else { continue };
        p.fall.expire(&s, now);
        let r = p.reference(id);
        let Some((v, ko, mut body, vis)) = p.root.and_then(|e| bodies.get_mut(e).ok()) else { continue };
        if v.0 != r || !ko.lies() || !vis.get() || !body.live {
            continue;
        }
        p.fall.throw(|again, dv| {
            if again {
                let Some(pelvis) = phys.world.ragdoll_nodes(r).and_then(|nodes| nodes.first().copied().flatten()) else { return false };
                if !ragdolls.push(phys, &nvf_play::combat::ActorPush { form_id: r, point: pelvis.translation, dv }) {
                    return false;
                }
            } else if !phys.world.launch_ragdoll(r, dv) {
                return false;
            }
            info!("co-op: player knockdown: {} {r:08X} at {dv:?}", if again { "pushed again" } else { "thrown" });
            true
        });
        let Some((_, _, lie)) = p.fall.rest else { continue };
        if !p.fall.waiting.is_empty() {
            continue;
        }
        let Some(nodes) = phys.world.ragdoll_nodes(r) else { continue };
        let Some(pelvis) = nodes.first().copied().flatten() else { continue };
        if !phys.ready_at(lie.pelvis.at) || Vec3::from_array(pelvis.linvel).length() > 20.0 || Vec3::from_array(pelvis.translation).distance(Vec3::from_array(lie.pelvis.at)) <= 10.0 {
            continue;
        }
        let Some(pose) = lies::moved_whole(&nodes, &replication::iso_of_bone(&lie.pelvis)) else { continue };
        let seen = || {
            let spots = nodes.iter().flatten().map(|n| n.translation).chain(pose.iter().flatten().map(|n| n.translation));
            about.seen(&about.views.frame(), spots.map(Vec3::from_array))
        };
        p.fall.unseen = unseen;
        if p.fall.may_move(seen, now) {
            phys.world.set_ragdoll_aside(r);
            body.live = false;
            ragdolls.rest.insert(r, pose);
            // The sender's rest says nothing about support for this rig.
            // Use the awake rebuild path, including its local ground check.
            ragdolls.falling.insert(r);
            p.fall.rest = None;
            p.fall.fell_here = true;
        }
    }
}

/// The get-up starts in this screen's pose. Follow the shortest turn back.
pub(super) fn rising(feet: [f32; 3], yaw: f32, rise: Option<([f32; 3], f32, f32)>) -> ([f32; 3], f32) {
    let Some((laid, heading, left)) = rise else { return (feet, yaw) };
    let turn = (heading - yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
    (std::array::from_fn(|i| feet[i] + (laid[i] - feet[i]) * left), yaw + turn * left)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FALL: FallId = FallId { host: 9, run: 2, number: 1 };
    const HERE: Place = Place::Interior(7);
    const AWAY: Place = Place::Exterior(7);
    const V: [f32; 3] = [100.0, -200.0, 75.0];

    fn state(flags: u8) -> PlayerState {
        PlayerState { flags, fall: (flags & flag::LYING != 0).then_some(FALL), ..PlayerState::at(HERE, [0.0; 3], 0.0) }
    }

    fn shove(again: bool) -> What {
        player_throw(FALL, HERE, again, V).unwrap()
    }

    fn take(f: &mut Fall) -> Vec<(bool, [f32; 3])> {
        let mut took = Vec::new();
        f.throw(|again, v| {
            took.push((again, v));
            true
        });
        took
    }

    #[test]
    fn a_hidden_body_waits_then_launches_from_its_bones_and_takes_a_second_push() {
        use crate::ragdoll::tests::{killed, run_start};
        use bevy::ecs::system::RunSystemOnce;

        let (mut world, e) = killed(false, false, false);
        let r = world.get::<crate::limbs::ActorRig>(e).unwrap().reference;
        world.init_resource::<Time>();
        world.entity_mut(e).insert((RefVisual(r), KnockedOut::down(Transform::IDENTITY), InheritedVisibility::HIDDEN));
        let mut p = Peer { root: Some(e), actor: Some(FormId(r)), knocked: true, ..default() };
        p.samples.push_back((0.0, state(flag::LYING)));
        p.fall.observe(&state(flag::LYING), HERE, false, true, true, 0.0);
        p.fall.hear(shove(false), 0.0);
        let mut coop = Coop::new(String::new());
        coop.peers.insert(1, p);
        world.insert_resource(coop);
        run_start(&mut world);
        world.run_system_once(apply).unwrap();
        assert!(!world.get::<Corpse>(e).unwrap().live);
        world.entity_mut(e).insert(InheritedVisibility::VISIBLE);
        run_start(&mut world);
        let pelvis = |w: &World| w.resource::<PhysState>().world.ragdoll_nodes(r).unwrap()[0].unwrap();
        let at = pelvis(&world).translation;
        world.run_system_once(apply).unwrap();
        assert_eq!(pelvis(&world).translation, at);
        assert!(Vec3::from_array(pelvis(&world).linvel).distance(Vec3::from_array(V)) < 0.01);
        world.resource_mut::<Coop>().peers.get_mut(&1).unwrap().fall.hear(shove(true), 0.1);
        world.run_system_once(apply).unwrap();
        world.run_system_once(apply).unwrap();
        assert!(Vec3::from_array(pelvis(&world).linvel).distance(2.0 * Vec3::from_array(V)) < 0.01);
    }

    #[test]
    fn a_throw_needs_its_lying_state_and_body_in_either_order() {
        for early in [false, true] {
            let mut inbox = Inbox::default();
            if early {
                inbox.hear(2, shove(false), 0.0);
            }
            let mut f = Fall::default();
            if early {
                inbox.deliver(2, &mut f, 0.0);
                f.observe(&state(0), HERE, false, false, true, 0.0);
                assert!(take(&mut f).is_empty(), "a throw cannot knock a player down");
            }
            f.observe(&state(flag::LYING), HERE, false, true, true, 0.1);
            inbox.deliver(2, &mut f, 0.1);
            if !early {
                assert!(take(&mut f).is_empty(), "no feature or no shove");
                f.hear(shove(false), 0.2);
            }
            f.throw(|_, _| false);
            f.hear(shove(true), 0.3);
            f.observe(&state(flag::LYING), HERE, false, true, true, 0.3);
            assert_eq!(take(&mut f), [(false, V), (true, V)]);
            assert!(take(&mut f).is_empty());
            f.hear(shove(false), 0.4);
            assert!(take(&mut f).is_empty(), "only one launch");
            f.hear(shove(true), 2.0);
            f.observe(&state(flag::LYING), HERE, false, true, true, 2.0);
            assert_eq!(take(&mut f), [(true, V)], "another push while down");
        }
    }

    #[test]
    fn death_rising_travel_and_loss_cancel_even_a_waiting_push() {
        let lying = state(flag::LYING);
        for (s, here, lost) in [
            (state(flag::DOWN | flag::LYING), HERE, false),
            (state(0), HERE, false),
            (PlayerState { more: net::more_flag::LOADING, ..lying }, HERE, false),
            (PlayerState { place: AWAY, ..lying }, HERE, false),
            (lying, AWAY, false),
            (lying, HERE, true),
        ] {
            let mut f = Fall::default();
            f.observe(&lying, HERE, false, true, true, 0.0);
            f.hear(shove(true), 0.1);
            f.observe(&s, here, lost, s.has(flag::LYING), true, 0.2);
            f.observe(&lying, HERE, false, true, true, 0.3);
            assert!(take(&mut f).is_empty());
            let next = FallId { number: 2, ..FALL };
            f.observe(&PlayerState { fall: Some(next), ..lying }, HERE, false, true, true, 0.4);
            f.hear(player_throw(next, HERE, false, V).unwrap(), 0.4);
            assert_eq!(take(&mut f), [(false, V)], "a new fall");
        }
    }

    #[test]
    fn a_missing_body_does_not_store_a_throw_for_later() {
        let mut f = Fall::default();
        f.observe(&state(flag::LYING), HERE, false, true, false, 0.0);
        for _ in 0..100 {
            f.hear(shove(true), 0.0);
        }
        assert_eq!(f.waiting.len(), 8);
        let s = state(flag::LYING);
        f.observe(&s, HERE, false, true, false, 0.0);
        f.throw(|_, _| false);
        f.observe(&s, HERE, false, true, true, acts::WAIT);
        assert!(take(&mut f).is_empty());
        f.hear(shove(false), 2.0);
        f.hear(player_throw(FALL, AWAY, true, V).unwrap(), 2.0);
        f.observe(&s, HERE, false, true, true, 2.0);
        assert!(take(&mut f).is_empty(), "a stale launch and a different place");
    }

    #[test]
    fn a_late_arrival_gets_the_resting_place_without_a_launch() {
        let rest = |x| What::PlayerRest {
            fall: FALL,
            place: HERE,
            lie: Lie { pelvis: nvf_coop::repl::PoseBone::new([x, 0.0, 0.0], Quat::IDENTITY.to_array()), chest: None, at_rest: true, face_up: None, left_up: None },
        };
        for drawn in [false, true] {
            let mut f = Fall::default();
            let s = state(flag::LYING);
            f.observe(&s, HERE, false, true, drawn, 0.0);
            f.hear(rest(5000.0), 0.0);
            f.observe(&s, HERE, false, true, drawn, 0.0);
            assert!(f.rest.is_none());
            f.hear(rest(100.0), 0.1);
            f.observe(&s, HERE, false, true, true, 0.1);
            assert!(f.rest.is_some() && take(&mut f).is_empty());
            assert_eq!(f.may_move(|| true, 0.1), !drawn);
            if drawn {
                assert!(!f.may_move(|| false, 0.2));
                assert!(f.may_move(|| false, 0.8));
            }
            f.observe(&state(0), HERE, false, false, true, 0.9);
            assert!(f.rest.is_none());
        }
    }

    #[test]
    fn only_the_named_fall_can_use_an_early_or_first_time_late_act() {
        let pelvis = nvf_coop::repl::PoseBone::new(V, Quat::IDENTITY.to_array());
        let rest = What::PlayerRest { fall: FALL, place: HERE, lie: Lie { pelvis, chest: None, at_rest: true, face_up: None, left_up: None } };
        for id in [None, Some(FallId { number: 2, ..FALL }), Some(FallId { run: 3, ..FALL }), Some(FallId { host: 10, ..FALL })] {
            let mut inbox = Inbox::default();
            let mut f = Fall::default();
            let lying = state(flag::LYING);
            f.observe(&lying, HERE, false, true, true, 0.0);
            f.hear(shove(false), 0.0);
            assert_eq!(take(&mut f), [(false, V)]);
            // No intervening standing sample. Even a first delivery is stale.
            let next = PlayerState { fall: id, ..lying };
            f.observe(&next, HERE, false, true, true, 0.1);
            for what in [shove(false), shove(true), rest] {
                inbox.hear(2, what, 0.2);
            }
            inbox.deliver(2, &mut f, 0.3);
            assert!(!f.pending());
            if let Some(id) = id {
                inbox.hear(2, player_throw(id, HERE, false, V).unwrap(), 0.4);
                inbox.deliver(2, &mut f, 0.4);
                assert_eq!(take(&mut f), [(false, V)]);
            }
        }
    }

    #[test]
    fn an_act_before_the_roster_keeps_its_original_deadline() {
        let mut coop = Coop::new(String::new());
        for _ in 0..100 {
            coop.fall_in.hear(2, shove(false), 0.0);
        }
        assert!(coop.peers.is_empty());
        assert_eq!(coop.fall_in.queued.len(), 8);
        let p = coop.peers.entry(2).or_default();
        p.fall.observe(&state(flag::LYING), HERE, false, true, false, 0.7);
        coop.fall_in.deliver(2, &mut p.fall, 0.7);
        assert!(p.fall.pending());
        p.fall.observe(&state(flag::LYING), HERE, false, true, false, acts::WAIT);
        assert!(take(&mut p.fall).is_empty());
    }

    #[test]
    fn an_unloaded_target_keeps_the_live_body_and_breaks_the_hidden_interval() {
        use crate::ragdoll::tests::{killed, run_start};
        use bevy::ecs::system::RunSystemOnce;

        let (mut world, e) = killed(false, false, false);
        let r = world.get::<crate::limbs::ActorRig>(e).unwrap().reference;
        world.init_resource::<Time>();
        world.entity_mut(e).insert((RefVisual(r), KnockedOut::down(Transform::IDENTITY)));
        let mut p = Peer { root: Some(e), actor: Some(FormId(r)), knocked: true, ..default() };
        let s = state(flag::LYING);
        p.samples.push_back((0.0, s));
        p.fall.observe(&s, HERE, false, true, true, 0.0);
        let pelvis = nvf_coop::repl::PoseBone::new([0.0, 0.0, 300.0], Quat::IDENTITY.to_array());
        p.fall.hear(What::PlayerRest { fall: FALL, place: HERE, lie: Lie { pelvis, chest: None, at_rest: true, face_up: None, left_up: None } }, 0.0);
        assert!(!p.fall.may_move(|| false, 0.0));
        let mut coop = Coop::new(String::new());
        coop.peers.insert(1, p);
        world.insert_resource(coop);
        run_start(&mut world);
        let cells = std::mem::take(&mut world.resource_mut::<PhysState>().cells);
        world.run_system_once(apply).unwrap();
        assert!(world.get::<Corpse>(e).unwrap().live);
        world.resource_mut::<PhysState>().cells = cells;
        {
            let mut coop = world.resource_mut::<Coop>();
            let f = &mut coop.peers.get_mut(&1).unwrap().fall;
            assert!(!f.may_move(|| false, 0.7));
            assert!(f.may_move(|| false, 1.3));
            // A late arrival need not wait for visibility, but still needs gravity.
            f.fell_here = false;
        }
        world.run_system_once(apply).unwrap();
        assert!(!world.get::<Corpse>(e).unwrap().live);
        assert!(world.resource::<Ragdolls>().falling.contains(&r));
        run_start(&mut world);
        let phys = world.resource::<PhysState>();
        assert!(phys.world.ragdoll_nodes(r).is_some());
        assert!(!phys.world.ragdoll_asleep(r));
    }

    #[test]
    fn rising_closes_the_gap_to_the_players_feet_and_yaw() {
        let feet = [30.0, 20.0, 10.0];
        let at = |left| rising(feet, 0.1, Some((V, std::f32::consts::TAU - 0.1, left)));
        assert_eq!(at(1.0).0, V);
        assert_eq!(at(0.5).0, [65.0, -90.0, 42.5]);
        assert!(at(0.5).1.abs() < 1e-5);
        assert_eq!(at(0.0), (feet, 0.1));
        assert_eq!(rising(feet, 0.1, None), (feet, 0.1));
    }
}
