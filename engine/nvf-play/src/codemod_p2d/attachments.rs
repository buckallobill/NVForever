//! The vehicle seat lock also accepts evaluated rig nodes and world references.
use super::*;
use crate::{
    control::{PlayerControl, Pov},
    furniture::PlayerSeat,
    phys::PhysState,
    player::Player,
    sim::SimState,
};
use fnv_codemod::phase2d::{ActorAnchor, AttachmentPatch, AttachmentSpec};

#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AttachmentFrame;

#[derive(Clone, Copy, Debug)]
pub struct AttachmentPose {
    pub actor: u32,
    pub pos: [f32; 3],
    pub rot: [f32; 4],
    pub sit: bool,
}

#[derive(Clone, Copy, Debug)]
struct Frame {
    pos: [f32; 3],
    rot: [f32; 4],
}

impl Frame {
    fn apply(self, options: AttachmentPatch) -> Self {
        let offset = options
            .actor_offset
            .or(options.local_offset)
            .unwrap_or_default();
        let rot = Quat::from_array(self.rot)
            * options
                .local_rot
                .map(Quat::from_array)
                .unwrap_or(Quat::IDENTITY);
        Self {
            pos: transform_point(self.pos, self.rot, offset),
            rot: rot.to_array(),
        }
    }
    fn valid(self) -> bool {
        Vec3::from_array(self.pos).is_finite() && Quat::from_array(self.rot).is_normalized()
    }
}

const DROP: AttachmentExit = AttachmentExit {
    exit_offset: None,
    safe_drop: true,
    impulse: None,
};

struct Live {
    owner: OwnerScope,
    spec: AttachmentSpec,
    actor: u32,
    sample: Option<Frame>,
    last: Option<Frame>,
    velocity: Vec3,
    origin: Option<[f32; 3]>,
    exit: Option<(&'static str, AttachmentExit)>,
    old_pov: Option<Pov>,
    retired: bool,
    /// The mod has heard already that the seat ended.
    told: bool,
    /// A door has put the mount down, and its pose is not read there yet: where the rider
    /// waits until it is.
    landing: Option<[f32; 3]>,
    /// Where the rider is kept this frame instead of at the mount's pose (a door trip).
    held: Option<[f32; 3]>,
}

impl Live {
    /// The rig or vehicle the seat is on.
    fn mount(&self) -> Option<HandleToken> {
        match &self.spec.anchor {
            ActorAnchor::Rig(t, _) | ActorAnchor::Vehicle(t, _) => Some(*t),
            ActorAnchor::Reference(_) => None,
        }
    }
    /// A travel put the player down at `feet`: the seat ends there, whatever else was to end it.
    fn travel(&mut self, feet: [f32; 3]) {
        self.origin = Some(feet);
        self.exit = Some(("travel", DROP));
    }
    fn travelled(&self) -> bool {
        matches!(self.exit, Some(("travel", _)))
    }
    fn offset(&self) -> [f32; 3] {
        self.spec.options.exit_offset.unwrap_or([-90., 0., 24.])
    }
    fn pose(&self) -> Option<AttachmentPose> {
        let frame = self.last?.apply(self.spec.options);
        Some(AttachmentPose {
            actor: self.actor,
            pos: frame.pos,
            rot: frame.rot,
            sit: self.spec.pose.as_deref() == Some("sit"),
        })
    }
    fn stop(&mut self, reason: &'static str) {
        self.exit.get_or_insert((reason, DROP));
    }
    fn event(&self, attached: bool, position: [f32; 3], reason: &'static str) -> AttachmentEvent {
        AttachmentEvent {
            actor: self.spec.actor,
            attached,
            position,
            reason,
            pose: self.spec.pose.clone(),
        }
    }
}

/// Whether somebody put down at `feet` arrives at the seat at `seat`: within 256 game units
/// (3.7 m) [design].
pub(super) fn arrives_at(seat: [f32; 3], feet: [f32; 3]) -> bool {
    Vec3::from_array(seat).distance(Vec3::from_array(feet)) < 256.
}

#[derive(Default)]
pub(super) struct Seats {
    live: BTreeMap<HandleToken, Live>,
    pub(super) events: BTreeMap<OwnerScope, Vec<AttachmentEvent>>,
    camera: Option<(HandleToken, f32, Vec3, Vec3)>,
}

impl Seats {
    #[cfg(test)]
    pub(super) fn landing_for_test(&self, token: HandleToken) -> Option<[f32; 3]> {
        self.live.get(&token)?.landing
    }

    pub(super) fn active(&self) -> bool { !self.live.is_empty() }
    pub(super) fn smoothing(&self) -> bool { self.camera.is_some() }

    fn emit(&mut self, owner: OwnerScope, event: AttachmentEvent) {
        let events = self.events.entry(owner).or_default();
        if events.len() == 128 {
            events.remove(0);
        }
        events.push(event);
    }
    pub(super) fn rig_riders(&self, rig: HandleToken) -> impl Iterator<Item = u32> + '_ {
        self.live.values().filter_map(move |a| {
            matches!(a.spec.anchor, ActorAnchor::Rig(id, _) if id == rig).then_some(a.actor)
        })
    }

    pub(super) fn occupied(&self, actor: u32) -> bool {
        self.active() && self.live.values().any(|a| a.actor == actor && !a.travelled())
    }
    pub(super) fn update(
        &mut self,
        owner: &OwnerScope,
        token: HandleToken,
        patch: AttachmentPatch,
    ) {
        let Some(a) = self
            .live
            .get_mut(&token)
            .filter(|a| &a.owner == owner && a.exit.is_none())
        else {
            return;
        };
        let p = &mut a.spec.options;
        p.local_offset = patch.local_offset.or(p.local_offset);
        p.actor_offset = patch.actor_offset.or(p.actor_offset);
        p.local_rot = patch.local_rot.or(p.local_rot);
        p.camera_smoothing = patch.camera_smoothing.or(p.camera_smoothing);
        p.first_person = patch.first_person.or(p.first_person);
        if let Some(exit) = patch.exit_offset {
            p.exit_offset = Some(exit);
        }
    }
    pub(super) fn landing(
        &self,
        owner: &OwnerScope,
        token: HandleToken,
        exit: AttachmentExit,
    ) -> Option<[f32; 3]> {
        let a = self.live.get(&token).filter(|a| &a.owner == owner)?;
        let frame = a.last?;
        let offset = exit.exit_offset.unwrap_or_else(|| a.offset());
        if !exit.safe_drop {
            return Some(transform_point(frame.pos, frame.rot, offset));
        }
        dismount_candidates(frame.pos, frame.rot, offset)
            .into_iter()
            .chain(a.origin)
            .find_map(|at| crate::codemod_p2b::attachment_spot(a.actor, at))
    }
    pub(super) fn detach(&mut self, owner: &OwnerScope, token: HandleToken, exit: AttachmentExit) {
        // A travel has ended it already: the player is not put back beside the seat.
        if let Some(a) = self.live.get_mut(&token).filter(|a| &a.owner == owner && !a.travelled()) {
            a.exit = Some(("explicit", exit));
        }
    }
    pub(super) fn release_riders(&mut self, actors: [u32; 2]) {
        for a in self.live.values_mut().filter(|a| actors.contains(&a.actor)) {
            a.stop("released");
        }
    }

    pub(super) fn release(&mut self, token: HandleToken) {
        if let Some(a) = self.live.get_mut(&token) {
            a.stop("released");
        }
        for a in self.live.values_mut() {
            if matches!(a.spec.anchor, ActorAnchor::Rig(t, _) | ActorAnchor::Vehicle(t, _) if t == token)
            {
                a.stop("anchor-gone");
            }
        }
    }
    /// A travel put the player down at `feet`: their seat ends there. The mod hears it now,
    /// before its first movement tick at the new place. Whether there was a seat.
    pub(super) fn player_travels(&mut self, feet: [f32; 3], scripted: bool) -> bool {
        let mut left = false;
        let mut events = Vec::new();
        for a in self.live.values_mut().filter(|a| a.actor == PLAYER_REF) {
            if !scripted && a.last.is_some_and(|f| arrives_at(f.pos, feet)) {
                continue;
            }
            a.travel(feet);
            if !a.retired && !std::mem::replace(&mut a.told, true) {
                events.push((a.owner.clone(), a.event(false, feet, "travel")));
            }
            left = true;
        }
        for (owner, event) in events {
            self.emit(owner, event);
        }
        left
    }
    pub(super) fn retire(&mut self, owner: &OwnerScope) {
        self.events.remove(owner);
        for a in self.live.values_mut().filter(|a| &a.owner == owner) {
            a.retired = true;
            a.stop("unload");
        }
    }
    pub(super) fn reset(&mut self) {
        self.events.clear();
        for a in self.live.values_mut() {
            a.stop("load");
        }
    }
    /// A door has put `mount` down: the pose read before that is of the place left. Each
    /// rider waits at `feet` until the mount's pose is read at the arrival.
    pub(super) fn mount_moved(&mut self, mount: HandleToken, feet: impl Fn(u32) -> [f32; 3]) {
        for a in self.live.values_mut().filter(|a| a.mount() == Some(mount)) {
            a.sample = None;
            a.landing = Some(feet(a.actor));
        }
    }
    pub(super) fn post_physics(
        &self,
        phys: &mut PhysState,
        updates: &mut Vec<(u32, [f32; 3])>,
        doors: &super::doors::State,
    ) -> Option<([f32; 3], [f32; 3], bool)> {
        let mut player = None;
        for a in self.live.values() {
            // The player who travelled away is not at the seat any more.
            if matches!(a.spec.anchor, ActorAnchor::Vehicle(..)) || a.travelled() {
                continue;
            }
            let Some(pose) = a.pose() else { continue };
            // As in `follow`: nobody is put back at the place a door trip has left.
            let wait = doors.waiting(a.actor, a.mount()).or(a.held);
            let pos = wait.unwrap_or(pose.pos);
            let velocity = if a.spec.carry_velocity && wait.is_none() {
                a.velocity.to_array()
            } else {
                [0.; 3]
            };
            if a.actor == PLAYER_REF {
                if let Some(ch) = phys.player.as_mut() {
                    ch.set_velocity(velocity);
                }
                player = Some((pos, velocity, true));
            } else {
                if let Some(npc) = phys.npcs.get_mut(&a.actor) {
                    phys.world.place_character(&mut npc.ch, pos);
                    npc.ch.set_velocity(velocity);
                }
                // Between the two places the door writes where they are.
                if wait.is_none() {
                    updates.push((a.actor, pos));
                }
            }
        }
        player
    }

    pub(super) fn vehicle_pose(
        &self,
        actor: u32,
        frame: ([f32; 3], [f32; 4]),
    ) -> Option<AttachmentPose> {
        let a = self
            .live
            .values()
            .find(|a| a.actor == actor && matches!(a.spec.anchor, ActorAnchor::Vehicle(..)))?;
        let f = Frame {
            pos: frame.0,
            rot: frame.1,
        }
        .apply(a.spec.options);
        Some(AttachmentPose {
            actor,
            pos: f.pos,
            rot: f.rot,
            sit: a.spec.pose.as_deref() == Some("sit"),
        })
    }
}

impl Phase2dState {
    pub(super) fn attach(
        &mut self,
        owner: OwnerScope,
        token: HandleToken,
        mut spec: AttachmentSpec,
    ) {
        let actor = spec.actor;
        let mut available = !self.coop_guest_mode
            && !self.mesh.live.contains_key(&actor)
            && !self.doors.rider_frozen(actor)
            && !self.attachments.occupied(actor)
            && !self
                .vehicles
                .values()
                .any(|v| v.seats.contains(&Some(actor)));
        if let ActorAnchor::Vehicle(id, index) = spec.anchor {
            available &= !self.doors.frozen(id);
            let slot = self
                .vehicles
                .get_mut(&id)
                .filter(|v| v.owner == owner && !v.parked)
                .and_then(|v| {
                    v.seats
                        .get_mut(index as usize)
                        .zip(v.spec.seats.get(index as usize))
                });
            if let Some((slot, seat)) = slot.filter(|(s, _)| s.is_none() && available) {
                *slot = Some(actor);
                spec.options.local_offset.get_or_insert(seat.local_pos);
                spec.options.exit_offset.get_or_insert(seat.exit_offset);
            } else {
                available = false;
            }
        }
        if !available {
            self.attachments.emit(
                owner.clone(),
                AttachmentEvent {
                    actor,
                    attached: false,
                    position: [0.; 3],
                    reason: "unavailable",
                    pose: spec.pose,
                },
            );
            self.finished_handles.push((owner, token));
            return;
        }
        self.attachments.live.insert(
            token,
            Live {
                owner,
                spec,
                actor,
                sample: None,
                last: None,
                velocity: Vec3::ZERO,
                origin: None,
                exit: None,
                old_pov: None,
                retired: false,
                told: false,
                landing: None,
                held: None,
            },
        );
    }
}

impl Phase2dBridge {
    /// The host's socket in joint-local game units. Do not transmit the handle.
    pub fn rig_seat(&self, actor: u32) -> Option<(OwnerScope, HandleToken, crate::coop_vehicle_seats::RigSeat, bool)> {
        let st = self.lock();
        let a = st.attachments.live.values().find(|a| a.actor == actor)?;
        let ActorAnchor::Rig(token, bone) = &a.spec.anchor else { return None };
        if a.exit.is_some() || a.last.is_none() || a.held.is_some() || a.landing.is_some()
            || st.doors.frozen(*token) {
            return None;
        }
        let local = Frame { pos: [0.; 3], rot: Quat::IDENTITY.to_array() }.apply(a.spec.options);
        Some((a.owner.clone(), *token, crate::coop_vehicle_seats::RigSeat {
            owner: a.owner.mod_id.to_string(), bone: bone.clone(), offset: local.pos, turn: local.rot,
        }, a.spec.gunner))
    }

    /// The rig `owner` carries `actor` on, on the host or as a guest's own copy of it.
    pub fn rig_under(&self, actor: u32, owner: &OwnerScope) -> Option<HandleToken> {
        let held = self.lock().attachments.live.values().find_map(|a| match &a.spec.anchor {
            ActorAnchor::Rig(token, _) if a.actor == actor && &a.owner == owner && a.exit.is_none() => Some(*token),
            _ => None,
        });
        held.or_else(|| self.replica_rig(actor, owner.mod_id.as_ref()).filter(|(o, _)| o == owner).map(|(_, t)| t))
    }

    /// Only the corresponding mod on this machine may identify its local copy.
    pub fn replica_rig(&self, actor: u32, owner: &str) -> Option<(OwnerScope, HandleToken)> {
        let st = self.lock();
        if !st.coop_guest_mode || st.doors.waiting(actor, None).is_some() { return None; }
        st.doors.declared_rig(actor, owner)
    }

    /// Visual seat in game space. `offset` gets the socket-space offset the player's `feet`
    /// stand at, not the one set last: a mod that moves its offset this frame has not moved
    /// the feet yet, and its pose is laid from them. It returns the offset to draw. Physics
    /// and replication retain the authoritative sample.
    pub fn drawn_player_seat(
        &self, owner: &OwnerScope, token: HandleToken, feet: [f32; 3],
        sample: impl FnOnce(Option<&str>) -> Option<([f32; 3], [f32; 4])>,
        offset: impl FnOnce(Vec3) -> Vec3,
    ) -> Option<[f32; 3]> {
        let st = self.lock();
        let a = st.attachments.live.values().find(|a| {
            a.actor == PLAYER_REF && &a.owner == owner && a.exit.is_none() && a.last.is_some()
                && a.held.is_none() && a.landing.is_none() && !st.doors.frozen(token)
                && matches!(a.spec.anchor, ActorAnchor::Rig(id, _) if id == token)
        })?;
        let ActorAnchor::Rig(_, bone) = &a.spec.anchor else { return None };
        let (pos, rot) = sample(bone.as_deref())?;
        let last = a.last?;
        let stood = Quat::from_array(last.rot).inverse() * (Vec3::from_array(feet) - Vec3::from_array(last.pos));
        Some(transform_point(pos, rot, offset(stood).to_array()))
    }

    /// Sample only requested joints, after the same IK pass that drives the mesh.
    pub fn sample_attachment_rig(
        &self,
        owner: &OwnerScope,
        token: HandleToken,
        root_inverted: bool,
        mut sample: impl FnMut(Option<&str>) -> Option<([f32; 3], [f32; 4])>,
    ) -> bool {
        let mut st = self.lock();
        let guest = st.coop_guest_mode;
        let Phase2dState { rig_collision, local_rig_collision, attachments, .. } = &mut *st;
        // For the own player alone: it does not make the rig a target.
        local_rig_collision.sample(owner, token, attachments, &mut sample);
        let solid = !guest && rig_collision.sample(owner, token, attachments, &mut sample);
        for a in attachments.live.values_mut() {
            if let ActorAnchor::Rig(id, bone) = &a.spec.anchor {
                if *id == token && &a.owner == owner {
                    a.sample = sample(bone.as_deref()).map(|(pos, rot)| Frame { pos, rot });
                    // A joint's bind orientation need not match the rig's up axis.
                    if root_inverted {
                        a.stop("flip");
                    }
                }
            }
        }
        solid
    }
    /// Where a door trip keeps `actor` while it is between the two places.
    pub fn door_wait(&self, actor: u32) -> Option<[f32; 3]> {
        self.lock().doors.waiting(actor, None)
    }
    /// A summon puts a guest (its `actors`) down at `feet`: what a mod attached it to ends
    /// there, with no getting off beside it. Not a vehicle's seat, which the guest itself
    /// leaves, nor while a door trip takes it along.
    pub fn summon_rider(&self, actors: [u32; 2], feet: [f32; 3]) {
        let mut st = self.lock();
        if actors.iter().any(|&actor| st.doors.rider_frozen(actor)) {
            return;
        }
        for a in st.attachments.live.values_mut() {
            if actors.contains(&a.actor) && !matches!(a.spec.anchor, ActorAnchor::Vehicle(..)) {
                a.travel(feet);
            }
        }
    }

    pub fn attachment_poses(&self) -> Vec<AttachmentPose> {
        let st = self.lock();
        st.attachments
            .live
            .values()
            .filter(|a| !a.travelled())
            .filter_map(|a| {
                if let ActorAnchor::Vehicle(id, _) = a.spec.anchor {
                    let v = st.vehicles.get(&id)?;
                    return st
                        .attachments
                        .vehicle_pose(a.actor, (v.last_state.pos, v.last_state.rot));
                }
                let mut pose = a.pose()?;
                // Just put down by a door: the pose read is still of the place left.
                let arrived = st.doors.waiting(a.actor, a.mount()).is_none();
                if let Some(at) = a.landing.or(a.held.filter(|_| arrived)) {
                    pose.pos = at;
                }
                Some(pose)
            })
            .collect()
    }
    pub(crate) fn camera_pivot(&self, pivot: [f32; 3], dt: f32) -> [f32; 3] {
        let mut st = self.lock();
        let Some((_, seconds, x, v)) = &mut st.attachments.camera else {
            return pivot;
        };
        let goal = Vec3::from_array(pivot);
        if x.distance(goal) > crate::tick_interp::TELEPORT_UNITS {
            *x = goal;
            *v = Vec3::ZERO;
            return pivot;
        }
        let w = 2.0 / seconds.max(0.001);
        let decay = (-w * dt).exp();
        let delta = *x - goal;
        let j = *v + w * delta;
        *x = goal + (delta + dt * j) * decay;
        *v = (*v - w * dt * j) * decay;
        x.to_array()
    }
}

pub(super) fn lock_player(
    phys: &mut PhysState,
    player: &mut Player,
    seat: &mut PlayerSeat,
    pos: [f32; 3],
) {
    seat.hold = Some(pos);
    player.feet = pos;
    if let Some(c) = phys.player.as_mut() {
        phys.world.place_character(c, pos);
        // `place_character` leaves it off the ground; what holds it says whether it is.
        seat.ground(c);
    }
    phys.prev_feet = pos;
}

pub(crate) fn dry_spot(phys: &mut PhysState, actor: u32, candidate: [f32; 3]) -> Option<[f32; 3]> {
    let ch = if actor == PLAYER_REF {
        phys.player.as_ref()?
    } else {
        phys.npcs
            .get(&actor)
            .map(|npc| &npc.ch)
            .or(phys.player.as_ref())?
    };
    let p = phys.world.character_spot(ch, candidate).ok()?;
    (!phys.world.under_water(p)).then_some(p)
}

fn landing(phys: &mut PhysState, a: &Live, frame: Frame, exit: AttachmentExit) -> Option<[f32; 3]> {
    let offset = exit.exit_offset.unwrap_or_else(|| a.offset());
    let candidates = dismount_candidates(frame.pos, frame.rot, offset);
    if !exit.safe_drop {
        return Some(candidates[0]);
    }
    candidates
        .into_iter()
        .chain(a.origin)
        .find_map(|p| dry_spot(phys, a.actor, p))
}

fn resolve(
    a: &mut Live,
    vehicles: &BTreeMap<HandleToken, LiveVehicle>,
    sim: Option<&SimState>,
    player: &Player,
    phys: &PhysState,
    refs: Option<&crate::codemod_p2c::Phase2cBridge>,
) -> Option<Frame> {
    match a.spec.anchor {
        ActorAnchor::Rig(..) => a.sample.take(),
        ActorAnchor::Reference(raw) => {
            let id = FormId(refs.map_or(raw, |b| b.resolve_world_ref(raw)));
            if id.0 == a.actor {
                return None;
            }
            if id.0 == PLAYER_REF {
                return Some(Frame {
                    pos: player.feet,
                    rot: Quat::from_rotation_z(-player.heading).to_array(),
                });
            }
            let sim = sim?;
            if !sim.present(id.0) {
                return None;
            }
            let (pos, angles) = sim
                .world
                .peek(id)
                .map(|r| (r.pos, r.rot))
                .or_else(|| sim.refs.get(id).map(|r| (r.pos, r.rot)))?;
            let pos = phys.npcs.get(&id.0).map_or(pos, |npc| npc.ch.feet);
            let (_, rot, _) =
                crate::moved::ref_affine(pos, angles, 1.).to_scale_rotation_translation();
            Some(Frame {
                pos,
                rot: rot.to_array(),
            })
        }
        ActorAnchor::Vehicle(id, index) => {
            let v = vehicles.get(&id)?;
            if v.parked || v.seats.get(index as usize) != Some(&Some(a.actor)) {
                return None;
            }
            Some(Frame {
                pos: v.last_state.pos,
                rot: v.last_state.rot,
            })
        }
    }
}

/// Whether the seat holds the look within its limits: not while a player waits for a place,
/// and not while the classic VATS turns it onto its target, or a narrow saddle would undo
/// each frame's turn.
fn seat_controls_aim(waiting: bool, vats: Option<&crate::vats_mode::VatsMode>) -> bool {
    !waiting && !vats.is_some_and(crate::vats_mode::VatsMode::holds_view)
}

#[test]
fn the_seat_yields_the_turn_to_classic_vats_only() {
    use crate::vats_mode::{Phase, VatsMode};
    assert!(seat_controls_aim(false, None));
    assert!(!seat_controls_aim(true, None));
    for phase in [Phase::Marking, Phase::Firing] {
        let classic = VatsMode::for_test_classic(phase, None);
        assert!(!seat_controls_aim(false, Some(&classic)));
        let dead_eye = VatsMode::for_test_dead_eye(phase);
        assert!(seat_controls_aim(false, Some(&dead_eye)));
    }
}

fn aim(player: &mut Player, rot: [f32; 4], spec: &AttachmentSpec) {
    let forward = Quat::from_array(rot) * Vec3::Y;
    let heading = forward.x.atan2(forward.y);
    let diff = player.heading - heading;
    let limit = if spec.gunner { spec.yaw_limit } else { 0. };
    player.heading = (heading + diff.sin().atan2(diff.cos()).clamp(-limit, limit))
        .rem_euclid(std::f32::consts::TAU);
    player.pitch = player.pitch.clamp(-spec.pitch_limit, spec.pitch_limit);
}

#[allow(clippy::too_many_arguments)]
pub(super) fn follow(
    bridge: Option<Res<Phase2dBridge>>,
    time: Res<Time>,
    refs: Option<Res<crate::codemod_p2c::Phase2cBridge>>,
    phys: Option<ResMut<PhysState>>,
    mut sim: Option<ResMut<SimState>>,
    mut script: Option<ResMut<crate::script::ScriptState>>,
    mut player: ResMut<Player>,
    mut seat: ResMut<PlayerSeat>,
    mut control: Option<ResMut<PlayerControl>>,
    vats: Option<Res<crate::vats_mode::VatsMode>>,
    mut falls: Option<ResMut<crate::falls::Falls>>,
) {
    let (Some(bridge), Some(mut phys)) = (bridge, phys) else {
        return;
    };
    let mut st = bridge.lock();
    if st.attachments.live.is_empty() {
        return;
    }
    let dt = time.delta_secs();
    let mut live = std::mem::take(&mut st.attachments.live);
    live.retain(|&token, a| {
        let first = a.last.is_none();
        if first {
            a.actor = refs
                .as_deref()
                .map_or(a.spec.actor, |b| b.resolve_world_ref(a.spec.actor));
            if let ActorAnchor::Vehicle(id, index) = a.spec.anchor {
                if let Some(slot) = st
                    .vehicles
                    .get_mut(&id)
                    .and_then(|v| v.seats.get_mut(index as usize))
                    .filter(|s| **s == Some(a.spec.actor))
                {
                    *slot = Some(a.actor);
                }
            }
            if a.actor == PLAYER_REF {
                if seat.on.is_some()
                    || (seat.hold.is_some() && !matches!(a.spec.anchor, ActorAnchor::Vehicle(..)))
                {
                    a.stop("occupied");
                }
                a.origin = Some(player.feet);
            } else {
                a.origin = sim.as_deref().and_then(|s| {
                    if !s.is_actor(a.actor) || !s.present(a.actor) {
                        return None;
                    }
                    let id = FormId(a.actor);
                    s.world
                        .peek(id)
                        .map(|r| r.pos)
                        .or_else(|| s.refs.get(id).map(|r| r.pos))
                });
                if a.origin.is_none() {
                    a.stop("invalid-actor");
                }
            }
        }
        if !first && a.actor != PLAYER_REF && sim.as_deref().is_none_or(|s| !s.present(a.actor)) {
            a.stop("actor-gone");
        }
        let dead = crate::combat::is_dead(script.as_deref(), a.actor);
        if dead {
            a.stop("dead");
        }
        if st.coop_guest_mode {
            a.stop("guest");
        }
        // Between the two places of a door trip the mount still stands at the place left.
        let between = st.doors.waiting(a.actor, a.mount());
        if a.actor == PLAYER_REF && seat.moved_away {
            seat.moved_away = false;
            // The trip's own travel takes the seat along.
            if between.is_none() {
                a.travel(player.feet);
            }
        }
        let sample = resolve(
            a,
            &st.vehicles,
            sim.as_deref(),
            &player,
            &phys,
            refs.as_deref(),
        )
        .filter(|f| f.valid());
        // The frame after a door put the mount down its pose is not read there yet.
        let wait = between.or_else(|| a.landing.take().filter(|_| sample.is_none()));
        a.held = wait;
        if let Some(frame) = sample.or(a.last.filter(|_| wait.is_some())) {
            if let Some(last) = a.last.filter(|_| dt > 0. && a.exit.is_none()) {
                let delta = Vec3::from_array(frame.pos) - Vec3::from_array(last.pos);
                a.velocity = if delta.length() > crate::tick_interp::TELEPORT_UNITS {
                    Vec3::ZERO
                } else {
                    delta / dt
                };
            }
            if wait.is_none() {
                if matches!(a.spec.anchor, ActorAnchor::Reference(_))
                    && !phys.cells.is_empty()
                    && !phys.ready_at(frame.pos)
                {
                    a.stop("anchor-gone");
                }
                if !matches!(a.spec.anchor, ActorAnchor::Rig(..))
                    && (Quat::from_array(frame.rot) * Vec3::Z).z < 0.
                {
                    a.stop("flip");
                }
                if a.spec.fall_speed.is_some_and(|speed| a.velocity.z < -speed) {
                    a.stop("fall");
                }
            }
            if a.exit.is_none() {
                a.last = Some(frame);
            }
        } else {
            a.stop("anchor-gone");
        }
        if let Some(falls) = falls.as_deref_mut() {
            falls.seated(FormId(a.actor));
        }
        if let Some((reason, exit)) = a.exit {
            if let ActorAnchor::Vehicle(id, index) = a.spec.anchor {
                if let Some(slot) = st
                    .vehicles
                    .get_mut(&id)
                    .and_then(|v| v.seats.get_mut(index as usize))
                    .filter(|s| **s == Some(a.actor))
                {
                    *slot = None;
                }
            }
            let mut spot = wait.or(a.origin).unwrap_or_default();
            if let Some(frame) = a.last {
                if a.actor == PLAYER_REF {
                    seat.attached = false;
                    st.attachments.camera = None;
                    if let (Some(c), Some(old)) = (control.as_deref_mut(), a.old_pov) {
                        c.pov = old;
                    }
                    if seat.on.is_none() {
                        seat.hold = None;
                        seat.seated = false;
                        seat.leave = false;
                        seat.look = [0.; 2];
                    }
                }
                if !dead && wait.is_none() && !matches!(reason, "travel" | "load" | "actor-gone") {
                    let verified = landing(&mut phys, a, frame, exit);
                    spot = verified.unwrap_or_else(|| frame.apply(a.spec.options).pos);
                    let p = &mut *phys;
                    if a.actor == PLAYER_REF {
                        place_dismounted_player(p, &mut player, spot);
                        if verified.is_none() {
                            if let Some(ch) = p.player.as_mut() {
                                ch.grounded = false;
                                ch.ground_gap = None;
                            }
                        }
                    } else {
                        if let Some(npc) = p.npcs.get_mut(&a.actor) {
                            p.world.place_character(&mut npc.ch, spot);
                        }
                        if let Some(r) = sim
                            .as_deref_mut()
                            .and_then(|s| s.world.get(FormId(a.actor)).ok())
                        {
                            r.pos = spot;
                        }
                    }
                    if let (Some(impulse), Some(rt)) = (
                        exit.impulse,
                        script.as_deref_mut().and_then(|s| s.rt.as_mut()),
                    ) {
                        let inherited = if a.spec.carry_velocity {
                            a.velocity
                        } else {
                            Vec3::ZERO
                        };
                        let shove =
                            (inherited + Vec3::from_array(impulse)).clamp_length_max(100_000.);
                        let thrown = rt.game.knock_down(FormId(a.actor), None, shove.to_array());
                        if let Some(falls) = falls.as_deref_mut().filter(|_| thrown) {
                            falls.came_off(FormId(a.actor));
                        }
                    }
                }
            }
            if !a.retired && !a.told {
                st.attachments
                    .emit(a.owner.clone(), a.event(false, spot, reason));
            }
            st.finished_handles.push((a.owner.clone(), token));
            return false;
        }
        let frame = a.last.expect("validated anchor");
        let pose = frame.apply(a.spec.options);
        if first {
            st.attachments
                .emit(a.owner.clone(), a.event(true, pose.pos, "attached"));
        }
        if a.actor == PLAYER_REF {
            // A mount is on the ground unless its mod says otherwise; `seated` first, so the
            // lock knows the player rides.
            seat.seated = true;
            seat.aloft = false;
            seat.speed = a.velocity.length();
            lock_player(&mut phys, &mut player, &mut seat, wait.unwrap_or(pose.pos));
            seat.attached = true;
            seat.seated = true;
            seat.leave = false;
            seat.look = [0.; 2];
            if seat_controls_aim(wait.is_some(), vats.as_deref()) {
                aim(&mut player, pose.rot, &a.spec);
            }
            if let Some(c) = control.as_deref_mut() {
                if !a.spec.gunner {
                    c.trigger = false;
                    c.drop_aim();
                }
                if let Some(first) = a.spec.options.first_person {
                    a.old_pov.get_or_insert(c.pov);
                    c.pov = if first { Pov::First } else { Pov::Third };
                }
            }
            let seconds = a.spec.options.camera_smoothing.unwrap_or_default();
            let camera = &mut st.attachments.camera;
            if seconds <= 0. || control.as_deref().is_some_and(|c| c.pov == Pov::First) {
                *camera = None;
            } else if let Some((_, s, _, _)) = camera {
                *s = seconds;
            } else {
                *camera = Some((token, seconds, Vec3::from_array(player.eye()), Vec3::ZERO));
            }
        } else {
            let p = &mut *phys;
            if let Some(npc) = p.npcs.get_mut(&a.actor) {
                p.world.place_character(&mut npc.ch, wait.unwrap_or(pose.pos));
            }
            if let Some(r) = sim
                .as_deref_mut()
                .filter(|_| wait.is_none())
                .and_then(|s| s.world.get(FormId(a.actor)).ok())
            {
                r.pos = pose.pos;
                let f = Quat::from_array(pose.rot) * Vec3::Y;
                r.rot[2] = f.x.atan2(f.y);
            }
        }
        true
    });
    st.attachments.live = live;
    bridge.publish_activity(&st);
}
