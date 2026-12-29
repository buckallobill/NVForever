//! One opt-in, player-owned local controller per machine. World feet remain
//! available to streaming and quests. No fake cell, no global solver or clock.
use super::{HandleToken, OwnerScope, Phase2dBridge};
use crate::phys::PhysState;
use crate::player::{velocity, MoveIntent, MoveSpeeds, Player};
use bevy::prelude::{Quat, Vec3};
use fnv_codemod::phase2d::{SpaceBox, SpaceEdit, Walker};
use fnv_phys::{Character, CharacterInput, PhysWorld};

type Pose = ([f32; 3], [f32; 4], f32);

#[derive(Clone, Copy)]
struct Root(Vec3, Quat);

fn usable(p: Vec3) -> bool {
    p.is_finite() && p.abs().max_element() < 1.0e7 && p != Vec3::ZERO
}

fn wrap(x: f32) -> f32 { x.sin().atan2(x.cos()) }

impl Root {
    fn read((p, q, scale): Pose) -> Option<Self> {
        if !scale.is_finite() || (scale - 1.).abs() > 1e-4 { return None; }
        let (p, q) = (Vec3::from_array(p), Quat::from_array(q));
        if !usable(p) || !q.is_finite() || (q.length_squared() - 1.).abs() > 0.02 { return None; }
        Some(Self(p, q.normalize()))
    }

    fn point(self, x: Vec3) -> Vec3 { self.0 + self.1 * x }

    fn heading(self, yaw: f32) -> f32 {
        let f = self.1 * Vec3::new(yaw.sin(), yaw.cos(), 0.);
        f.x.atan2(f.y)
    }

    fn release(self, x: Vec3, local: Vec3, v: Vec3, omega: Vec3) -> Vec3 {
        v + omega.cross(self.1 * x) + self.1 * local
    }
}

struct Room {
    world: PhysWorld,
    actor: Character,
    prev: Vec3,
    standing: f32,
    closed: u8,
}

impl Room {
    fn new(boxes: &[SpaceBox], feet: [f32; 3], mut params: fnv_phys::CharacterParams) -> Option<Self> {
        let mut world = PhysWorld::new(Default::default());
        for (i, b) in boxes.iter().enumerate() {
            if !world.add_static_box(i as u32 + 1, b.center, b.half) { return None; }
        }
        params.height = fnv_phys::character::HEIGHT;
        let mut actor = world.add_character(0, params, feet);
        let nearby = |spot: &[f32; 3]| (spot[2] - feet[2]).abs() <= params.step_height + 2.;
        let spot = match world.character_spot(&actor, feet).ok().filter(nearby) {
            Some(spot) => spot,
            None => {
                if !world.set_character_height(&mut actor, params.height * fnv_phys::character::CROUCH_HEIGHT_SCALE) {
                    return None;
                }
                world.character_spot(&actor, feet).ok().filter(nearby)?
            }
        };
        world.place_character(&mut actor, spot);
        actor.grounded = true;
        actor.ground_gap = Some(0.);
        Some(Self { world, actor, prev: Vec3::from_array(spot), standing: params.height, closed: 255 })
    }

    // Never close a panel through the player. Retry a blocked group next frame.
    fn gates(&mut self, boxes: &[SpaceBox], want: u8) {
        let changed = self.closed ^ want;
        if changed == 0 { return; }
        for gate in 1..=8 {
            let bit = 1u8 << (gate - 1);
            if changed & bit == 0 { continue; }
            let panels = || boxes.iter().enumerate().filter(|(_, b)| b.gate == gate);
            if want & bit != 0 {
                for (i, b) in panels() { self.world.add_static_box(i as u32 + 1, b.center, b.half); }
                if !self.world.queries().character_overlap(&self.actor, self.actor.feet).is_empty() {
                    for (i, _) in panels() { self.world.remove_ref(i as u32 + 1); }
                    continue;
                }
            } else {
                for (i, _) in panels() { self.world.remove_ref(i as u32 + 1); }
            }
            self.closed ^= bit;
        }
    }

    fn low(&self) -> bool { self.actor.params.height < self.standing - 0.1 }

    fn step(&mut self, mut input: CharacterInput, sneak: bool, dt: f32, shove: Vec3) -> fnv_phys::CharacterStep {
        self.world.set_step(dt);
        let height = if sneak { self.standing * fnv_phys::character::CROUCH_HEIGHT_SCALE } else { self.standing };
        self.world.set_character_height(&mut self.actor, height);
        self.prev = Vec3::from_array(self.actor.feet);
        input.velocity[0] += shove.x;
        input.velocity[1] += shove.y;
        let step = self.world.move_character(&mut self.actor, input);
        self.world.step();
        step
    }
}

pub(super) struct Space {
    pub(super) owner: OwnerScope,
    pub(super) token: HandleToken,
    boxes: Vec<SpaceBox>,
    spawn: [f32; 3],
    yaw: f32,
    shown: Option<f32>,
    root: Option<Root>,
    room: Option<Room>,
    location: Option<(u64, u32, crate::phys::cells::Space)>,
    ground: Option<[f32; 3]>,
    v: Vec3,
    omega: Vec3,
    shove: Vec3,
    closed: u8,
    last_drive: f32,
    last_root: f32,
    pending: f32,
    ticket: Option<u32>,
    exit: Option<(Option<[f32; 3]>, bool)>,
}

pub(super) fn edit(slot: &mut Option<Box<Space>>, owner: OwnerScope, token: HandleToken, edit: SpaceEdit) {
    if let SpaceEdit::Enter(boxes, spawn, yaw) = edit {
        if slot.is_none() {
            *slot = Some(Box::new(Space {
                owner, token, boxes, spawn, yaw, shown: None, root: None, room: None, location: None, ground: None,
                v: Vec3::ZERO, omega: Vec3::ZERO, shove: Vec3::ZERO, closed: 255,
                last_drive: 0., last_root: 0., pending: 0., ticket: None, exit: None,
            }));
        }
        return;
    }
    let Some(w) = slot.as_mut().filter(|w| w.owner == owner && w.token == token) else { return };
    if matches!(w.exit, Some((None, _))) { return; }
    match edit {
        SpaceEdit::Drive(v, omega, closed) => {
            let v = Vec3::from_array(v);
            if let Some(root) = w.root.filter(|_| w.room.is_some() && w.last_drive > 0.) {
                let a = root.1.inverse() * ((w.v - v) / w.last_drive.max(0.016));
                let a = Vec3::new(a.x, a.y, 0.);
                // Small accelerations are balanced by the feet.
                w.shove = ((a - a.clamp_length_max(210.)) * 0.15).clamp_length_max(100.);
            }
            w.v = v;
            w.omega = Vec3::from_array(omega);
            w.last_drive = 0.;
            w.closed = closed;
        }
        SpaceEdit::Leave(at, air) => w.exit = Some((at, air)),
        SpaceEdit::Draw { .. } | SpaceEdit::Enter(..) => {}
    }
}

impl Space {
    pub(super) fn abort(&mut self) { self.exit = Some((None, true)); }

    pub(super) fn snapshot(&self) -> Option<Walker> {
        let r = self.room.as_ref()?;
        if matches!(self.exit, Some((None, _))) { return None; }
        Some(Walker { feet: r.actor.feet, yaw: self.yaw, grounded: r.actor.grounded, crouched: r.low(), closed: r.closed })
    }

    fn prepare(&mut self, p: &mut PhysState, player: &mut Player, dt: f32, conflict: bool) -> bool {
        self.last_drive += dt;
        self.last_root += dt;
        if conflict || p.player.is_none() { return false; }
        if self.last_drive > 0.75 || self.last_root > 0.5 { self.abort(); }
        let Some(root) = self.root else { return false };
        if self.room.is_none() {
            if self.exit.is_some() { return false; }
            let c = p.player.as_ref().expect("placed");
            let target = root.point(Vec3::from_array(self.spawn));
            if !usable(target) || !usable(Vec3::from_array(c.feet)) || target.distance(Vec3::from_array(c.feet)) > 384. { return false; }
            if c.grounded && p.ready_near(c.feet, 32.) {
                self.ground = p.world.character_spot(c, c.feet).ok().filter(|q| usable(Vec3::from_array(*q)));
            }
            self.room = Room::new(&self.boxes, self.spawn, c.params);
        }
        let Some(r) = self.room.as_mut() else { return false };
        r.gates(&self.boxes, self.closed);
        if let Some(last) = self.shown { self.yaw = wrap(self.yaw + wrap(player.heading - last)); }
        player.heading = root.heading(self.yaw);
        self.shown = Some(player.heading);
        let local = Vec3::from_array(r.actor.feet);
        if let Some((at, air)) = self.exit.take() {
            let x = at.map(Vec3::from_array).unwrap_or(local);
            let pos = root.point(x);
            let emergency = at.is_none();
            let checked = usable(pos) && x.distance(local) <= 256. && p.ready_near(pos.to_array(), 32.);
            let ground = self.ground.filter(|&q| p.ready_near(q, 32.));
            let c = p.player.as_mut().expect("placed");
            let clear = if !checked { None } else if air {
                p.world.queries().character_overlap(c, pos.to_array()).is_empty().then_some(pos.to_array())
            } else {
                p.world.character_spot(c, pos.to_array()).ok()
            };
            if let Some(feet) = clear {
                p.world.place_character(c, feet);
                c.grounded = !air;
                c.ground_gap = (!air).then_some(0.);
                c.swimming = false;
                if air {
                    c.set_velocity(root.release(x, Vec3::from_array(r.actor.get_velocity()), self.v, self.omega).to_array());
                }
                p.prev_feet = feet;
                player.feet = feet;
                return false;
            }
            if emergency {
                // If the release point is in rubble, search nearby in the same loaded
                // square, then try the original landing only if still loaded and clear.
                let near = [(64., 0.), (-64., 0.), (0., 64.), (0., -64.)].into_iter()
                    .map(|(x, y)| pos + Vec3::new(x, y, 0.))
                    .filter(|&q| usable(q) && p.ready_near(q.to_array(), 32.))
                    .map(|q| q.to_array()).collect::<Vec<_>>();
                let c = p.player.as_mut().expect("placed");
                if let Some(feet) = near.into_iter().chain(ground).find_map(|q| p.world.character_spot(c, q).ok()) {
                    p.world.place_character(c, feet);
                    c.grounded = true;
                    c.ground_gap = Some(0.);
                    c.swimming = false;
                    p.prev_feet = feet;
                    player.feet = feet;
                    return false;
                }
                // Never substitute local feet for world feet, even on owner loss.
                let feet = c.feet;
                p.world.place_character(c, feet);
                c.grounded = false;
                c.ground_gap = None;
                c.swimming = false;
                c.set_velocity(root.release(local, Vec3::from_array(r.actor.get_velocity()), self.v, self.omega).to_array());
                p.prev_feet = feet;
                player.feet = feet;
                return false;
            }
        }
        true
    }
}

impl Phase2dBridge {
    #[cfg(test)]
    pub(crate) fn pending_walk_for_test() -> Self {
        let bridge = Self::new();
        let mut st = bridge.lock();
        edit(&mut st.walking, super::tests::owner("deck"), HandleToken::new(1).unwrap(),
            SpaceEdit::Enter(Vec::new(), [0.; 3], 0.));
        bridge.publish_activity(&st);
        drop(st);
        bridge
    }

    pub fn walking_active(&self) -> bool {
        self.inner.active.load(std::sync::atomic::Ordering::Acquire) & 128 != 0
    }

    pub(crate) fn begin_walk(&self, p: &mut PhysState, player: &mut Player, dt: f32, conflict: bool, attached: bool) -> bool {
        let mut st = self.lock();
        let Some(current) = st.walking.as_ref() else { return false };
        let guest = st.coop_guest_mode;
        let grant = st.walkers.local_ticket(&current.owner, current.token);
        let Some(w) = st.walking.as_mut() else { return false };
        if guest && w.room.is_some() && (grant.is_none() || w.ticket != grant) { w.abort(); }
        let waiting = guest && grant.is_none() && w.room.is_none();
        // A crew grant can arrive before the old attachment's release. Keep
        // the seat in charge while pending, with a deadline independent of drive.
        let here = (p.travel_serial, p.worldspace, p.space);
        let moved = *w.location.get_or_insert(here) != here;
        if !conflict && !moved && w.room.is_none() && w.exit.is_none() && (waiting || attached || w.root.is_none()) {
            w.pending += dt;
            if w.pending <= 0.5 {
                w.last_root += dt;
                w.last_drive += dt;
                return false;
            }
        }
        if w.prepare(p, player, dt, conflict || attached || moved || waiting) {
            w.ticket = grant;
            return true;
        }
        st.walking = None;
        self.publish_activity(&st);
        false
    }

    pub(crate) fn walk_step(&self, intent: &MoveIntent, speeds: MoveSpeeds, dt: f32, first: bool) -> Option<(fnv_phys::CharacterStep, bool, [f32; 3])> {
        let mut st = self.lock();
        let w = st.walking.as_mut()?;
        if w.exit.is_some() { return None; }
        let root = w.root?;
        let r = w.room.as_mut()?;
        let mut step = r.step(CharacterInput {
            velocity: velocity(intent, w.yaw, speeds), jump: first && intent.jump,
            view: Some([w.yaw.sin(), w.yaw.cos()]), ..Default::default()
        }, intent.sneak, dt, w.shove);
        let local = Vec3::from_array(r.actor.feet);
        let feet = root.point(local);
        if !usable(feet) || local.abs().max_element() > 8192. || local.z < w.spawn[2] - 256. {
            w.abort();
            return None;
        }
        // Local box numbers are not world references. Never publish them as contacts.
        step.touched.clear();
        step.feet = feet.to_array();
        let v = root.release(local, Vec3::from_array(r.actor.get_velocity()), w.v, w.omega);
        Some((step, r.low(), v.to_array()))
    }

    /// Record simulation root separately. Only the exact drawn root places the body.
    pub fn draw_walk(&self, owner: &OwnerScope, token: HandleToken, latest: Pose, drawn: Pose, alpha: f32, p: &mut Player) -> bool {
        let mut st = self.lock();
        let Some(w) = st.walking.as_mut().filter(|w| &w.owner == owner && w.token == token) else { return false };
        if matches!(w.exit, Some((None, _))) { return false; }
        let (Some(sim), Some(show)) = (Root::read(latest), Root::read(drawn)) else { w.abort(); return false };
        if w.root.is_some_and(|old| old.0.distance(sim.0) > 512.) { w.abort(); return false; }
        w.root = Some(sim);
        w.last_root = 0.;
        let Some(r) = w.room.as_ref() else { return false };
        let feet = show.point(r.prev.lerp(Vec3::from_array(r.actor.feet), alpha.clamp(0., 1.)));
        if !usable(feet) { w.abort(); return false; }
        p.feet = feet.to_array();
        p.heading = show.heading(w.yaw);
        w.shown = Some(p.heading);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deck() -> Vec<SpaceBox> {
        vec![
            SpaceBox { center: [0., 0., -5.], half: [250., 160., 5.], gate: 0 },
            SpaceBox { center: [100., 0., 80.], half: [5., 160., 80.], gate: 1 },
        ]
    }

    #[test]
    fn local_gravity_walk_jump_and_gate() {
        let boxes = deck();
        let mut r = Room::new(&boxes, [0.; 3], Default::default()).unwrap();
        let go = CharacterInput { velocity: [120., 0.], ..Default::default() };
        for _ in 0..90 { r.step(go, false, 1. / 60., Vec3::ZERO); }
        assert!(r.actor.grounded && (65.0..85.0).contains(&r.actor.feet[0]));
        r.gates(&boxes, 0);
        for _ in 0..12 { r.step(go, false, 1. / 60., Vec3::ZERO); }
        r.gates(&boxes, 1);
        assert_eq!(r.closed & 1, 0, "cannot close through player");
        for _ in 0..27 { r.step(go, true, 1. / 60., Vec3::ZERO); }
        assert!(r.low() && r.actor.feet[0] > 135.);
        r.gates(&boxes, 1);
        assert_eq!(r.closed & 1, 1);
        r.step(CharacterInput { jump: true, ..Default::default() }, false, 1. / 60., Vec3::ZERO);
        assert!(!r.low() && !r.actor.grounded && r.actor.vertical_speed > 0.);
    }

    #[test]
    fn rotate_after_blending_and_inherit_point_speed() {
        let r = Root(Vec3::new(400., 500., 600.), Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2));
        let x = Vec3::ZERO.lerp(Vec3::Y * 200., 0.5);
        assert!((r.heading(0.) - std::f32::consts::FRAC_PI_2).abs() < 0.001);
        assert!((wrap(std::f32::consts::TAU + 0.01) - 0.01).abs() < 0.001);
        assert!(r.point(x).distance(Vec3::new(500., 500., 600.)) < 0.001);
        let v = r.release(x, Vec3::Y * 40., Vec3::X * 4200., -Vec3::Z);
        assert!(v.distance(Vec3::new(4240., -100., 0.)) < 0.001);
        assert!(Root::read(([0.; 3], Quat::IDENTITY.to_array(), 1.)).is_none());
        assert!(Root::read(([10.; 3], [f32::NAN; 4], 1.)).is_none());
        assert!(Root::read(([10.; 3], Quat::IDENTITY.to_array(), 2.)).is_none());
        assert!(Root::read(([0., 0., 30.], Quat::IDENTITY.to_array(), 1.)).is_some());
        assert!(Room::new(&deck(), [600., 0., 0.], Default::default()).is_none());
    }

    #[test]
    fn low_entry_cannot_stand_through_lintel() {
        let mut boxes = deck();
        boxes.push(SpaceBox { center: [0., 0., 115.], half: [60., 60., 5.], gate: 0 });
        let mut r = Room::new(&boxes, [0.; 3], Default::default()).unwrap();
        assert!(r.low());
        r.step(Default::default(), false, 1. / 60., Vec3::ZERO);
        assert!(r.low());
    }

    #[test]
    fn host_and_guest_follow_drawn_root_then_expire_in_world_space() {
        use super::super::{Phase2dAction, Phase2dCommand, Phase2dHost};
        for guest in [false, true] {
            let bridge = Phase2dBridge::new();
            bridge.set_coop_guest_mode(guest);
            assert!(!bridge.walking_active());
            let owner = super::super::tests::owner("walking");
            let token = HandleToken::new(77).unwrap();
            let mut phys = PhysState::default();
            let at = [900., 800., 700.];
            phys.place_player(at, 1., 1.);
            let mut player = Player { feet: at, pitch: 0., heading: 0., eye_height: 112.,
                body_eye: None, body_view: None, placed: None };
            bridge.apply_actions(&[Phase2dAction::Command { owner: owner.clone(), command:
                Phase2dCommand::Space { token, edit: SpaceEdit::Enter(deck(), [0., 50., 0.], 0.) }
            }]);
            assert!(bridge.walking_active());
            assert!(!bridge.vehicle_materials_active() && !bridge.walkers_active());
            let latest = (at, Quat::IDENTITY.to_array(), 1.);
            assert!(!bridge.draw_walk(&owner, token, latest, latest, 0., &mut player));
            assert!(!bridge.begin_walk(&mut phys, &mut player, 0.016, false, true));
            assert!(bridge.walking_active() && bridge.space_state(&owner, token).is_none());
            if guest {
                use crate::coop_vehicle_seats::WalkerGrant;
                let pose = fnv_codemod::phase2d::WalkerPose { feet: [0., 50., 0.], yaw: 0., grounded: true, crouched: false };
                bridge.apply_actions(&[Phase2dAction::Command { owner: owner.clone(), command:
                    Phase2dCommand::Space { token, edit: SpaceEdit::Draw { peer: 2, ticket: 9, pose: Some(pose) } }
                }]);
                bridge.sync_walkers(Some((2, 5, 0)), 0.01, |_| true);
                assert!(!bridge.begin_walk(&mut phys, &mut player, 0.016, false, false));
                bridge.grant_walker(WalkerGrant { space: 5, peer: 2, ticket: 9, owner: "walking".into(), active: true });
            }
            assert!(bridge.begin_walk(&mut phys, &mut player, 0.016, false, false));
            assert!(bridge.space_state(&owner, token).unwrap().grounded);
            let drawn = ([870., 800., 700.], Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2).to_array(), 1.);
            assert!(bridge.draw_walk(&owner, token, latest, drawn, 0.25, &mut player));
            assert!((player.feet[0] - 920.).abs() < 0.001);
            assert!((player.feet[1] - 800.).abs() < 0.001);
            let intent = MoveIntent { sneak: true, ..Default::default() };
            let speeds = MoveSpeeds { walk: 100., run: 200. };
            let (step, low, _) = bridge.walk_step(&intent, speeds, 1. / 60., true).unwrap();
            assert!(low && bridge.space_state(&owner, token).unwrap().crouched);
            assert!(step.touched.is_empty());
            assert!((step.feet[1] - 850.).abs() < 0.01);
            if guest {
                bridge.grant_walker(crate::coop_vehicle_seats::WalkerGrant {
                    space: 5, peer: 2, ticket: 9, owner: "walking".into(), active: false,
                });
            }
            assert!(!bridge.begin_walk(&mut phys, &mut player, if guest { 0.01 } else { 1. }, false, false));
            assert!(!bridge.walking_active());
            assert_eq!(player.feet, at, "no loaded cell, preserve actual world proxy");
        }
    }

    #[test]
    fn retire_restore_and_travel_invalidate_a_pending_entry() {
        use super::super::{Phase2dAction, Phase2dCommand, Phase2dHost, ScopeEvent};
        let bridge = Phase2dBridge::new();
        let owner = super::super::tests::owner("pending");
        let token = HandleToken::new(82).unwrap();
        let enter = || bridge.apply_actions(&[Phase2dAction::Command {
            owner: owner.clone(),
            command: Phase2dCommand::Space { token, edit: SpaceEdit::Enter(deck(), [0.; 3], 0.) },
        }]);
        let mut phys = PhysState::default();
        let at = [900., 800., 700.];
        phys.place_player(at, 1., 1.);
        let mut player = Player { feet: at, pitch: 0., heading: 0., eye_height: 112.,
            body_eye: None, body_view: None, placed: None };
        enter();
        assert!(bridge.walking_active());
        bridge.restore_from_save(None);
        assert!(!bridge.walking_active());
        enter();
        assert!(!bridge.begin_walk(&mut phys, &mut player, 0.016, false, false));
        phys.travel_serial += 1;
        let pose = (at, Quat::IDENTITY.to_array(), 1.);
        assert!(!bridge.draw_walk(&owner, token, pose, pose, 0., &mut player));
        assert!(!bridge.begin_walk(&mut phys, &mut player, 0.016, false, false));
        assert!(!bridge.walking_active());
        enter();
        bridge.apply_actions(&[Phase2dAction::Scope(ScopeEvent::OwnerRetired {
            owner: owner.clone(), reason: fnv_codemod::RetireReason::Unload,
            targets: vec![], released: vec![],
        })]);
        assert!(!bridge.begin_walk(&mut phys, &mut player, 0.016, false, false));
        assert!(!bridge.walking_active());
        assert_eq!(player.feet, at);
    }

    #[test]
    fn drive_balances_small_changes_and_bounds_the_opposite_drift() {
        let token = HandleToken::new(18).unwrap();
        let owner = super::super::tests::owner("drift");
        let mut slot = None;
        edit(&mut slot, owner.clone(), token, SpaceEdit::Enter(deck(), [0.; 3], 0.));
        let w = slot.as_mut().unwrap();
        w.room = Room::new(&w.boxes, w.spawn, Default::default());
        w.root = Some(Root(Vec3::X, Quat::IDENTITY));
        w.last_drive = 0.1;
        edit(&mut slot, owner.clone(), token, SpaceEdit::Drive([10., 0., 0.], [0.; 3], 0));
        let w = slot.as_mut().unwrap();
        assert_eq!(w.shove, Vec3::ZERO);
        w.last_drive = 0.1;
        edit(&mut slot, owner, token, SpaceEdit::Drive([300., 0., 100.], [0.; 3], 1));
        let w = slot.unwrap();
        assert!(w.shove.distance(-Vec3::X * 100.) < 0.001);
        assert_eq!(w.closed, 1);
    }

    #[test]
    fn one_owner_and_no_stale_drive() {
        let token = HandleToken::new(19).unwrap();
        let owner = super::super::tests::owner;
        let mut slot = None;
        edit(&mut slot, owner("a"), token, SpaceEdit::Enter(deck(), [0.; 3], 0.));
        edit(&mut slot, owner("b"), token, SpaceEdit::Leave(None, true));
        let w = slot.as_mut().unwrap();
        assert!(w.exit.is_none());
        w.abort();
        edit(&mut slot, owner("a"), token, SpaceEdit::Leave(Some([0.; 3]), false));
        assert_eq!(slot.unwrap().exit, Some((None, true)));
    }
}
