//! Where a knocked-down NPC lies in the host's game, on the guests' screens (#9971;
//! docs/design/coop-anim-sync.md, "Where it lies"). Each game runs its own ragdoll of it,
//! and even the same throw gives them similar falls, not the same one.
//!
//! - **The host** ([`lies_out`]) tells where the ragdoll's first body (a person's pelvis) is
//!   and how it and the chest are turned ([`Lie`]): aiming for 10 Hz as it falls, then as
//!   a state while it rests ([`Told`]), and once more as it gets up.
//! - **A guest** ([`lies_in`]) steers its own ragdoll there as it falls
//!   (`fnv_phys::PhysWorld::steer_ragdoll`), with its joints free. A body that lies in sight
//!   is left as it lies. One nobody sees, or that lay before this player came, is moved
//!   there as one piece, unless the host's whole pose comes (`replication::corpses_in`).
//! - **Getting up** the copy starts where it lies here. A trunk that came down far round
//!   keeps its own side. The way to the host's place goes while it rises (`KnockedOut::rising`).
//!
//! Without the act (an older host or guest) a copy lies where its own fall took it, as
//! before.

use super::acts::STATE_LOST;
use super::replication::{iso_of_bone, may_lay, pose_bone, AboutBodies, TICK};
use super::*;
use crate::knockouts::KnockedOut;
use crate::ragdoll::{Corpse, Ragdolls};
use fnv_collide::Iso;
use fnv_phys::{BodyState, RagdollSteer, SteerParams};
use nvf_coop::acts::{Act, Lie, What, Who};
use nvf_play::phys::PhysState;

/// How often a falling body's place is told, seconds [design].
const EVERY: f32 = 0.1;
/// How far back a guest compares its fall with the host's, seconds [design: a place told
/// [`EVERY`] so often lies on either side of that moment; what is newer it was not told]. A
/// fall without a throw is steered from as long after its start.
const BACK: f32 = 0.1;
/// A falling body told no more for this long falls on by itself, seconds [design: two lost in
/// a row; a gap measured longer ago is closed already, and would be closed twice].
const HOLD: f32 = 0.2;
/// Two places told one after the other were at least this far apart on the host, seconds
/// [design: a little under [`EVERY`], so that one that came late is made good by the next].
const APART: f32 = 0.9 * EVERY;
/// The places kept of a fall, here and as told: more than [`HOLD`] and [`BACK`] of them.
const KEPT: f32 = 0.5;
/// A body whose place told moves slower than this lies, though its ragdoll is still awake,
/// game units a second [design: `fnv_phys`' steering takes the same].
const SLOW: f32 = 20.0;
/// A body lies where the host's does when its trunk is this near it (game units) and turned
/// this little from it (radians) [design: what issue #9971 asks for, 10 units and 15°].
const NEAR: f32 = 10.0;
const TURNED: f32 = 0.26;
/// How much faster than the host's a steered body may go to catch up, game units a second
/// [design]; the steering's own cap holds for slower falls.
const CLOSING: f32 = 200.0;

/// The chest's bone, by the biped's naming [observed: the human skeleton's ragdoll has a
/// body on it].
const CHEST: &str = "Bip01 Spine2";

/// The chest's body among a ragdoll's; `None` for a skeleton without one.
fn chest_of(c: &Corpse) -> Option<usize> {
    c.data.bodies.iter().position(|b| b.object.node.as_deref() == Some(CHEST)).filter(|&i| i != 0)
}

fn iso_of(b: &BodyState) -> Iso {
    Iso { translation: b.translation, rotation: b.rotation }
}

/// A ragdoll body's bone.
fn bone_of(nodes: &[Option<BodyState>], body: usize) -> Option<Iso> {
    nodes.get(body)?.as_ref().map(iso_of)
}

/// A lying body as the guests were told it last (a host's).
#[derive(Clone, Copy, Debug)]
pub(super) struct Told {
    lie: Lie,
    /// When (seconds of `Time`).
    at: f32,
    /// Where it was at the last look, told or not: where it gets up from.
    last: Lie,
}

/// How a lying body is told now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tell {
    Not,
    /// One copy: the next place replaces it.
    Once,
    /// As a state, told as long as it lasts ([`acts::StateSent`]).
    State,
}

impl Told {
    /// It lies as `lie` has it now. A place that is told gets the next of its `counts`; one at
    /// rest keeps its own for as long as nothing of it changes.
    fn look(told: &mut Option<Self>, lie: Lie, now: f32, counts: &mut u16) -> Tell {
        let due = match told {
            None => true,
            Some(t) if lie.at_rest => t.lie != lie,
            // Within half a tick of its time, or it would wait for the tick after.
            Some(t) => t.lie.at_rest || now - t.at >= EVERY - TICK * 0.5,
        };
        if due {
            *counts = counts.wrapping_add(1);
            *told = Some(Self { lie, at: now, last: lie });
        } else if let Some(t) = told {
            t.last = lie;
        }
        match (lie.at_rest, due) {
            (true, _) => Tell::State,
            (false, true) => Tell::Once,
            (false, false) => Tell::Not,
        }
    }
}

/// How the body of `id` lies here, for the guests. `None` without a ragdoll, or for one that
/// is no place to tell.
fn lie_of(phys: &PhysState, id: u32, body: &Corpse, k: &fnv_game::unconscious::KnockOut) -> Option<Lie> {
    let nodes = phys.world.ragdoll_nodes(id)?;
    let lie = Lie {
        pelvis: pose_bone(&bone_of(&nodes, 0)?),
        chest: chest_of(body).and_then(|i| bone_of(&nodes, i)).map(|b| pose_bone(&b).turn),
        at_rest: phys.world.ragdoll_asleep(id),
        face_up: k.facing_up,
        left_up: k.left_up,
    };
    lie.valid().then_some(lie)
}

/// `Some(true)`: up, `Some(false)`: down.
fn side(up: Option<bool>) -> &'static str {
    match up {
        Some(true) => "up",
        Some(false) => "down",
        None => "unknown",
    }
}

/// The host's: where its knocked-down NPCs lie, for the guests. Looked at in the frames the
/// acts go out in, so that a place is never a tick old. The dead are `corpses_out`'s, and a
/// player's body its own game's.
pub(super) fn lies_out(time: Res<Time>, mut coop: ResMut<Coop>, script: Option<Res<nvf_play::script::ScriptState>>, phys: Option<Res<PhysState>>, bodies: Query<(&RefVisual, &KnockedOut, &Corpse)>) {
    if !coop.is_host() || coop.peers.is_empty() {
        if !coop.lying.is_empty() {
            coop.lying.clear();
        }
        return;
    }
    let now = time.elapsed_secs();
    if !coop.repl.ticks(now) || (bodies.is_empty() && coop.lying.is_empty()) {
        return;
    }
    let (Some(rt), Some(phys)) = (script.as_deref().and_then(|s| s.rt.as_ref()), phys.as_deref()) else { return };
    let Coop { peers, lying, npc_attacks, repl, .. } = &mut *coop;
    // What this found last is not told beside what it finds now.
    repl.npc_states.retain(|a| !matches!(a.what, What::Lies(_)));
    let mut down = HashSet::new();
    for (v, ko, body) in &bodies {
        let r = v.0;
        let id = FormId(r);
        if is_puppet(r) || peers.values().any(|p| p.actor == Some(id)) || rt.game.is_dead(id) {
            continue;
        }
        let Some(k) = rt.game.knockout(id).filter(|k| k.lying() && ko.lies()) else { continue };
        let Some(lie) = lie_of(phys, r, body, &k) else { continue };
        down.insert(r);
        let counts = &mut npc_attacks.entry(r).or_default().lied;
        let mut told = lying.get(&r).copied();
        let tell = Told::look(&mut told, lie, now, counts);
        let act = Act { who: Who::Npc(r), count: *counts, what: What::Lies(lie) };
        if let Some(t) = told {
            lying.insert(r, t);
        }
        match tell {
            Tell::Not => {}
            Tell::Once => repl.lies_once(act),
            Tell::State => repl.npc_states.push(act),
        }
    }
    lying.retain(|&r, t| {
        if down.contains(&r) {
            return true;
        }
        // Up again (not dead, nor out of this game's sight): where it gets up from.
        if let Some(k) = rt.game.knockout(FormId(r)).filter(|k| !k.lying() && !rt.game.is_dead(FormId(r))) {
            // The latest side reading can be newer than the last physics sample.
            let last = Lie { face_up: k.facing_up, left_up: k.left_up, ..t.last };
            let counts = &mut npc_attacks.entry(r).or_default().lied;
            *counts = counts.wrapping_add(1);
            repl.npc_acts.push(Act { who: Who::Npc(r), count: *counts, what: What::Lies(last) });
            let p = last.pelvis.at;
            info!("co-op: {r:08X} gets up here, its pelvis at ({:.0}, {:.0}, {:.0}), face {}: told to the guests", p[0], p[1], p[2], side(last.face_up));
        }
        false
    });
}

/// A body's trunk at one moment: the place of its ragdoll's first body, and how that and the
/// chest are turned (game space).
#[derive(Clone, Copy, Debug)]
struct Trunk {
    at: Vec3,
    pelvis: Quat,
    chest: Option<Quat>,
}

/// A bone's rotation as rows, as a quaternion and back.
fn quat(r: &[f32; 9]) -> Quat {
    Quat::from_mat3(&Mat3::from_cols(Vec3::new(r[0], r[3], r[6]), Vec3::new(r[1], r[4], r[7]), Vec3::new(r[2], r[5], r[8]))).normalize()
}

fn rows(q: Quat) -> [f32; 9] {
    let m = Mat3::from_quat(q.normalize());
    let (x, y, z) = (m.x_axis, m.y_axis, m.z_axis);
    [x.x, y.x, z.x, x.y, y.y, z.y, x.z, y.z, z.z]
}

impl Trunk {
    fn told(lie: &Lie) -> Self {
        let chest = lie.chest.map(|turn| quat(&iso_of_bone(&nvf_coop::repl::PoseBone { turn, ..lie.pelvis }).rotation));
        Self { at: Vec3::from_array(lie.pelvis.at), pelvis: quat(&iso_of_bone(&lie.pelvis).rotation), chest }
    }

    fn of(nodes: &[Option<BodyState>], chest: Option<usize>) -> Option<Self> {
        let pelvis = bone_of(nodes, 0)?;
        Some(Self { at: Vec3::from_array(pelvis.translation), pelvis: quat(&pelvis.rotation), chest: chest.and_then(|i| bone_of(nodes, i)).map(|c| quat(&c.rotation)) })
    }

    /// `share` of the way from this one to `to`.
    fn towards(&self, to: &Self, share: f32) -> Self {
        let chest = self.chest.zip(to.chest).map(|(a, b)| a.slerp(b, share));
        Self { at: self.at.lerp(to.at, share), pelvis: self.pelvis.slerp(to.pelvis, share), chest }
    }

    /// Whether it lies where `other` does.
    fn near(&self, other: &Self) -> bool {
        self.at.distance(other.at) <= NEAR && self.pelvis.angle_between(other.pelvis) <= TURNED
    }

    /// The larger of the two full turns, including roll (unlike `heading_gap`).
    fn turn_gap(&self, other: &Self) -> f32 {
        let chest = self.chest.zip(other.chest).map_or(0.0, |(a, b)| a.angle_between(b));
        self.pelvis.angle_between(other.pelvis).max(chest)
    }
}

/// Where a trunk was at `t` among the moments `kept`, and its velocity then; `None` for a
/// moment before or after them all.
fn trunk_at(kept: &VecDeque<(f32, Trunk)>, t: f32) -> Option<(Trunk, Vec3)> {
    let i = kept.iter().position(|(at, _)| *at >= t)?;
    let (before, a) = kept.get(i.checked_sub(1)?)?;
    let (after, b) = kept.get(i)?;
    let span = (after - before).max(1e-4);
    Some((a.towards(b, ((t - before) / span).clamp(0.0, 1.0)), (b.at - a.at) / span))
}

/// Keep the trunk of `at` with those before it, not longer than [`KEPT`].
fn keep(kept: &mut VecDeque<(f32, Trunk)>, at: f32, trunk: Trunk) {
    kept.push_back((at, trunk));
    while kept.front().is_some_and(|(first, _)| at - first > KEPT) {
        kept.pop_front();
    }
}

/// What a guest heard of where one of the host's NPCs lies.
#[derive(Debug, Default)]
pub(super) struct Heard {
    /// The places of the fall it is in, with when they were heard (seconds of `Time`).
    kept: VecDeque<(f32, Trunk)>,
    newest: Option<Lie>,
    /// Its count: the host counts each NPC's places.
    count: Option<u16>,
    /// After a rise or another push a whole pose may belong to the fall before.
    again: bool,
    /// [design] An early rest is ambiguous until a periodic resend confirms it.
    confirm_after: Option<f32>,
    /// After a push, one late copy of the old rest must not bring it back.
    need_repeat: bool,
}

impl Heard {
    pub fn told(&mut self, lie: &Lie, count: u16, now: f32) {
        if self.newest.is_none() && self.count == Some(count) {
            if !lie.at_rest || self.confirm_after.is_none_or(|at| now < at) {
                return; // A repeat of the state we just retired.
            }
            if self.need_repeat {
                self.need_repeat = false;
                self.confirm_after = Some(now + HOLD);
                return;
            }
        }
        self.confirm_after = None;
        self.need_repeat = false;
        let mut at = now;
        if let Some(&(last, _)) = self.kept.back() {
            if now - last > HOLD || (!lie.at_rest && self.newest.is_some_and(|l| l.at_rest)) {
                // The fall before, or a rest it was roused from.
                self.kept.clear();
            } else {
                // One late and the next with it: apart as they were told, or the body would
                // seem twice as fast. Never far ahead of when it came.
                let n = match count.wrapping_sub(self.count.unwrap_or(count)) {
                    n @ 1..=2 => f32::from(n),
                    _ => 1.0,
                };
                at = now.max(last + n * APART);
                if at > now + EVERY {
                    // Slide the burst back together, preserving the speeds between samples.
                    let excess = at - (now + EVERY);
                    for (t, _) in &mut self.kept {
                        *t -= excess;
                    }
                    at = now + EVERY;
                }
            }
        }
        (self.newest, self.count) = (Some(*lie), Some(count));
        keep(&mut self.kept, at, Trunk::told(lie));
    }

    /// A rise ends the fall. On another push the new motion can beat the throw here.
    pub fn restart(&mut self, pushed: bool, now: f32) {
        self.again = true;
        // The push may trail the new rest. Allow a continuing state to confirm
        // it, even across another push, but never accept a lone delayed copy.
        self.need_repeat = pushed && (self.newest.is_some_and(|l| l.at_rest) || self.confirm_after.is_some());
        self.confirm_after = self.need_repeat.then_some(now + HOLD);
        if pushed && self.kept.back().is_some_and(|(at, _)| now - at <= HOLD) && self.lies(0.0, now).is_none() {
            return;
        }
        self.kept.clear();
        self.newest = None;
    }

    /// No fall number travels with a whole pose. After a rise or shove, use the resting
    /// pelvis to identify it. An older host that never sent this tag has only whole poses.
    pub fn accepts(&self, pelvis: Option<&nvf_coop::repl::PoseBone>, now: f32) -> bool {
        if !self.needs_rest() {
            return true;
        }
        // The cached pose and the fixed ragdoll can differ by a round trip through physics.
        let Some((_, trunk, lie)) = self.newest(0.0, now) else { return false };
        lie.at_rest && pelvis.is_some_and(|&pelvis| trunk.near(&Trunk::told(&Lie { pelvis, ..*lie })))
    }

    pub fn needs_rest(&self) -> bool {
        self.again && self.count.is_some()
    }

    pub fn later_fall(&self) -> bool {
        self.again
    }

    /// A final get-up sample may have followed the standing state. It cannot confirm
    /// the next fall. Keep movement that came just ahead of the knockdown.
    pub fn began(&mut self, now: f32) {
        if self.again && self.newest.is_some_and(|l| l.at_rest) && self.kept.back().is_some_and(|(at, _)| *at < now) {
            self.restart(false, now);
            // A final get-up sample is sent once. A continuing rest is sent
            // every second with the same count. Ignore the initial burst.
            self.confirm_after = Some(now + HOLD);
        }
    }

    /// The newest word of the fall that began at `since`, unless there was none for
    /// [`STATE_LOST`]. One from longer than [`HOLD`] before is of the fall before.
    fn newest(&self, since: f32, now: f32) -> Option<(f32, &Trunk, &Lie)> {
        let (at, trunk) = self.kept.back()?;
        let lie = self.newest.as_ref()?;
        (now - at <= STATE_LOST && *at >= since - HOLD).then_some((*at, trunk, lie))
    }

    /// [design] Freeze the side before the rise retires the samples. A moving body's
    /// side ages as quickly as its steering target. Either check can be unknown.
    pub(super) fn get_up(&self, k: &mut fnv_game::unconscious::KnockOut, fall: Option<&Fall>, time: f64, now: f32) {
        let fall = fall.filter(|f| f.began == k.at);
        let since = fall.map_or(now - (time - k.at) as f32, |f| f.since);
        let Some((at, there, lie)) = self.newest(since, now) else { return };
        if lie.at_rest || now - at <= HOLD {
            // The host can settle a close call on a slope. If physics left this body
            // far round, forcing the opposite clip would roll it over in plain sight.
            // Keep each side read from the drawn bones, filling only missing answers.
            let local = fall.and_then(|f| f.own.back()).is_some_and(|(_, here)| here.turn_gap(there) > SteerParams::default().lying_turn);
            let pick = |here: Option<bool>, told: Option<bool>| if local { here.or(told) } else { told.or(here) };
            k.facing_up = pick(k.facing_up, lie.face_up);
            k.left_up = pick(k.left_up, lie.left_up);
        }
    }

    /// Where it lies, once it does: at rest, or hardly moving.
    fn lies(&self, since: f32, now: f32) -> Option<Lie> {
        let (at, trunk, lie) = self.newest(since, now)?;
        if lie.at_rest {
            return Some(*lie);
        }
        let (before, was) = self.kept.get(self.kept.len().checked_sub(2)?)?;
        (now - at <= HOLD && trunk.at.distance(was.at) <= SLOW * (at - before)).then_some(*lie)
    }
}

/// Where this game's falling trunk (`own`, its last moments) should be now to fall as the
/// host's: the newest places told are a little old, so the two are compared at a moment both
/// are known for ([`BACK`]), and the gap between them then is added to where it is now. With
/// the velocity the host's had. The fall began at `since`. `None`: not known, it falls by itself.
fn aim(heard: &Heard, own: &VecDeque<(f32, Trunk)>, since: f32, now: f32) -> Option<(Trunk, Vec3)> {
    let (last, newest, lie) = heard.newest(since, now)?;
    let t = now - BACK;
    let (t, (there, velocity)) = if lie.at_rest && t >= last {
        // It stays there until told otherwise.
        (t, (*newest, Vec3::ZERO))
    } else if now - last > HOLD {
        return None;
    } else {
        let t = t.min(last);
        (t, trunk_at(&heard.kept, t)?)
    };
    let (was, _) = trunk_at(own, t)?;
    let (_, is) = own.back()?;
    let turned = |there: Quat, was: Quat, is: Quat| (there * was.inverse() * is).normalize();
    let chest = there.chest.zip(was.chest).zip(is.chest).map(|((there, was), is)| turned(there, was, is));
    Some((Trunk { at: is.at + there.at - was.at, pelvis: turned(there.pelvis, was.pelvis, is.pelvis), chest }, velocity))
}

/// The steering for a host's body that falls at `velocity`: never slower than it goes there.
fn steering(velocity: Vec3) -> SteerParams {
    let p = SteerParams::default();
    SteerParams { max_speed: p.max_speed.max(velocity.truncate().length() + CLOSING), ..p }
}

/// One of the host's NPCs lying here, on a guest.
#[derive(Debug, Default)]
pub(super) struct Fall {
    /// When it began (`KnockOut::at`): another fall starts anew.
    began: f64,
    /// That moment in seconds of `Time`, before the body was drawn here if it lay already:
    /// what was heard before it is of another fall.
    since: f32,
    /// Its trunk's last moments (seconds of `Time`).
    own: VecDeque<(f32, Trunk)>,
    /// Since when no camera here has seen it.
    unseen: Option<f32>,
    /// It was moved to the host's place.
    laid: bool,
    /// It was steered.
    steered: bool,
    /// A large turn already in progress must not be added to the old gap again.
    direct_turn: bool,
}

impl Fall {
    pub fn pushed(&mut self) {
        self.own.clear();
        self.unseen = None;
        self.steered = false;
        self.direct_turn = false;
    }

    fn target(&mut self, heard: &Heard, now: f32) -> Option<(Trunk, Vec3)> {
        let (mut to, velocity) = aim(heard, &self.own, self.since, now)?;
        if !self.steered {
            self.direct_turn = self.own.back()?.1.turn_gap(&to) > SteerParams::default().lying_turn;
        }
        if self.direct_turn {
            // [design] In a tenth of a second at the spin cap the copy can have
            // closed 0.8 rad already. Aim at the newest known turn through braking,
            // keeping the time-matched position and velocity.
            let (_, last) = heard.kept.back()?;
            to.pelvis = last.pelvis;
            to.chest = to.chest.and(last.chest);
        }
        Some((to, velocity))
    }

    /// Whether the body may be put at the host's place now, as one at rest told whole is
    /// (`replication::corpses_in`): one that fell in sight here (`fell_here`), or was moved
    /// before, only while nobody sees where it lies or where it goes.
    fn may_move(&mut self, fell_here: bool, seen: impl FnOnce() -> bool, looted: bool, now: f32) -> bool {
        if !fell_here && !self.laid {
            return !looted;
        }
        let ok;
        (ok, self.unseen) = may_lay(seen(), looted, self.unseen, now);
        ok
    }
}

/// What turns `from` round the vertical into `to`, radians within half a turn.
fn heading_gap(from: Quat, to: Quat) -> f32 {
    let q = to * from.inverse();
    let a = 2.0 * q.z.atan2(q.w);
    (a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
}

/// A guest's: the host's knocked-down NPCs lie here where they do there (module notes).
pub(super) fn lies_in(mut coop: ResMut<Coop>, mut ragdolls: ResMut<Ragdolls>, mut phys: Option<ResMut<PhysState>>, mut bodies: Query<(&crate::limbs::ActorRig, &KnockedOut, &mut Corpse, &GlobalTransform)>, about: AboutBodies) {
    if coop.falls.is_empty() && (coop.npcs.is_empty() || bodies.is_empty()) {
        return;
    }
    let Some(phys) = phys.as_deref_mut() else { return };
    let Some(rt) = about.script.as_deref().and_then(|s| s.rt.as_ref()) else { return };
    let now = about.time.elapsed_secs();
    let Coop { npcs, falls, repl, .. } = &mut *coop;
    let mut down = HashSet::new();
    for (rig, ko, mut body, place) in &mut bodies {
        let r = rig.reference;
        let id = FormId(r);
        let Some(acts) = npcs.get(&r).map(|t| &t.acts) else { continue };
        let Some(k) = rt.game.knockout(id).filter(|k| k.lying() && ko.lies() && !rt.game.is_dead(id)) else { continue };
        down.insert(r);
        let fall = falls.entry(r).or_default();
        if fall.began != k.at {
            *fall = Fall { began: k.at, since: now - (rt.game.time - k.at) as f32, ..Fall::default() };
        }
        // Not falling yet, or built again next frame.
        let Some(nodes) = phys.world.ragdoll_nodes(r) else { continue };
        let chest = chest_of(&body);
        let Some(own) = Trunk::of(&nodes, chest) else { continue };
        if fall.own.back().is_none_or(|(last, _)| *last < now) {
            keep(&mut fall.own, now, own);
        }
        // What this player carried is where it was put down.
        if repl.is_carried(r) {
            continue;
        }
        let apart = acts.lies.lies(fall.since, now).filter(|lie| !Trunk::told(lie).near(&own) && !repl.waits_to_lay(r));
        if apart.is_none() {
            fall.unseen = None;
        }
        if let Some(lie) = apart {
            if let Some(pose) = moved_whole(&nodes, &iso_of_bone(&lie.pelvis)) {
                let seen = || {
                    let stands = nvf_play::space::to_game(place.translation());
                    let spots = nodes.iter().flatten().map(|b| b.translation).chain(pose.iter().flatten().map(|i| i.translation)).chain([stands]);
                    about.seen(&about.views.frame(), spots.map(Vec3::from_array))
                };
                if fall.may_move(body.fell_here || repl.was_laid(r), seen, about.looted(r), now) {
                    let awake = !lie.at_rest && !phys.world.ragdoll_asleep(r);
                    info!("co-op: {r:08X} lies {:.0} units from where it does on the host: put there {}", own.at.distance(Vec3::from_array(lie.pelvis.at)), if fall.unseen.is_some() { "out of sight" } else { "as it comes into view" });
                    phys.world.set_ragdoll_aside(r);
                    body.placed_by_host();
                    repl.lay_whole(&mut ragdolls, r, pose, awake);
                    fall.own.clear();
                    fall.laid = true;
                    continue;
                }
            }
        }
        // With the throw it falls by, or, told none, once it must have come.
        let started = acts.had_throw(k.at) || rt.game.time - k.at >= f64::from(BACK);
        let to = if started { fall.target(&acts.lies, now) } else { None };
        if let Some((to, velocity)) = to {
            let steer = RagdollSteer { at: to.at.to_array(), velocity: velocity.to_array(), turn: rows(to.pelvis), chest: chest.zip(to.chest).map(|(i, q)| (i, rows(q))) };
            if phys.world.steer_ragdoll(r, &steer, steering(velocity)) && !std::mem::replace(&mut fall.steered, true) {
                info!("co-op: {r:08X} falls here as on the host from now on, {:.0} units off, trunk {:.0}° off target", to.at.distance(own.at), own.turn_gap(&to).to_degrees());
            }
        } else if phys.world.ragdoll_steered(r) {
            // Told no more: it falls on by itself.
            phys.world.stop_steering(r);
        }
    }
    falls.retain(|&r, fall| {
        if down.contains(&r) {
            return true;
        }
        phys.world.stop_steering(r);
        // Getting up (the dead stay as they lie): how well the two fit.
        let up = rt.game.knockout(FormId(r)).filter(|k| !k.lying() && !rt.game.is_dead(FormId(r)));
        if let (Some(k), Some((_, own)), Some((_, there, lie))) = (up, fall.own.back(), npcs.get(&r).and_then(|t| t.acts.lies.newest(fall.since, now))) {
            info!(
                "co-op: {r:08X} gets up {:.0} units from where it does on the host, turned {:.0}° from it, face {} chosen and {} told, trunk {:.0}° off",
                own.at.truncate().distance(there.at.truncate()),
                heading_gap(own.pelvis, there.pelvis).to_degrees(),
                side(k.facing_up),
                side(lie.face_up),
                own.turn_gap(there).to_degrees(),
            );
        }
        // The next fall is not steered to where this one lay.
        if let Some(t) = npcs.get_mut(&r).filter(|_| rt.game.knockout(FormId(r)).is_none_or(|k| !k.lying())) {
            t.acts.lies.restart(false, now);
        }
        false
    });
}

/// The bodies of a ragdoll moved as one piece so that the first lies at `to`. `None` when one
/// of them was not built: such a pose is not taken up again.
fn moved_whole(nodes: &[Option<BodyState>], to: &Iso) -> Option<Vec<Option<Iso>>> {
    let by = to.compose(&bone_of(nodes, 0)?.inverse());
    nodes.iter().map(|b| b.as_ref().map(|b| Some(by.compose(&iso_of(b))))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_coop::repl::PoseBone;

    fn lie(at: [f32; 3], turn: Quat, at_rest: bool) -> Lie {
        let turn = PoseBone::new(at, turn.to_array());
        Lie { pelvis: turn, chest: Some(turn.turn), at_rest, face_up: Some(true), left_up: None }
    }

    /// A thrown body's trunk `t` seconds into its fall, `off` to the side.
    fn fall(t: f32, off: f32) -> Trunk {
        let turn = Quat::from_rotation_x(1.8 * t) * Quat::from_rotation_z(0.4);
        Trunk { at: Vec3::new(300.0 * t - 60.0 * t * t, off, 60.0 + 75.0 * t - 200.0 * t * t), pelvis: turn, chest: Some(turn * Quat::from_rotation_y(0.2)) }
    }

    fn as_told(t: &Trunk) -> Lie {
        let turn = |q: Quat| PoseBone::new(t.at.to_array(), q.to_array());
        Lie { pelvis: turn(t.pelvis), chest: t.chest.map(|c| turn(c).turn), at_rest: false, face_up: None, left_up: None }
    }

    /// Both falls until `now`: this game's each frame, the host's told each [`EVERY`].
    fn falls(now: f32, off: f32) -> (Heard, VecDeque<(f32, Trunk)>) {
        let (mut heard, mut own) = (Heard::default(), VecDeque::new());
        for i in 0..=(now * 60.0).round() as u32 {
            let t = i as f32 / 60.0;
            if i.is_multiple_of(6) {
                heard.told(&as_told(&fall(t, off)), (i / 6) as u16, t);
            }
            keep(&mut own, t, fall(t, 0.0));
        }
        (heard, own)
    }

    /// As it falls: one place after the other, ten a second at the ideal tick rate. At
    /// rest: the same state until it changes. A place given a count is never given another's.
    #[test]
    fn a_falling_body_targets_ten_updates_a_second_and_one_at_rest_is_a_state() {
        let (mut told, mut counts) = (None, 65534);
        let mut sent = Vec::new();
        for i in 0..40 {
            let now = i as f32 * TICK;
            if Told::look(&mut told, lie([i as f32, 0.0, 0.0], Quat::IDENTITY, false), now, &mut counts) == Tell::Once {
                sent.push(counts);
            }
        }
        assert_eq!(sent.len(), 20, "two seconds");
        assert_eq!(sent[..3], [65535, 0, 1], "the counts wrap");
        assert_eq!(told.unwrap().last.pelvis.at[0], 39.0, "where it gets up from is no tick old");
        let mut slower = None;
        let mut sent = 0;
        for i in 0..16 {
            Told::look(&mut slower, lie([i as f32; 3], Quat::IDENTITY, false), i as f32 / 16.0, &mut sent);
        }
        assert_eq!(sent, 8, "at 32 frames/s a tick comes every two frames");
        let rests = lie([39.0, 0.0, 0.0], Quat::IDENTITY, true);
        let before = counts;
        for i in 40..60 {
            assert_eq!(Told::look(&mut told, rests, i as f32 * TICK, &mut counts), Tell::State);
        }
        assert_eq!(counts, before.wrapping_add(1), "at rest it is one state");
        // Known only now to lie face down; then shoved.
        assert_eq!(Told::look(&mut told, Lie { face_up: Some(false), ..rests }, 3.0, &mut counts), Tell::State);
        assert_eq!(counts, before.wrapping_add(2));
        assert_eq!(Told::look(&mut told, lie([40.0, 0.0, 0.0], Quat::IDENTITY, false), 3.0 + TICK, &mut counts), Tell::Once, "at once");
    }

    /// The state goes to a guest that comes later too, and again each second.
    #[test]
    fn a_body_at_rest_is_told_again_while_it_lies() {
        let act = Act { who: Who::Npc(7), count: 5, what: What::Lies(lie([1.0; 3], Quat::IDENTITY, true)) };
        let mut sent = None;
        let due = |sent: &mut Option<acts::StateSent>, now: f32| acts::StateSent::due(sent, &act, now);
        assert_eq!([0.0, 0.05, 0.9, 1.0, 1.5, 2.0, 60.0].map(|t| due(&mut sent, t)), [true, false, false, true, false, true, true]);
        assert!(due(&mut None, 30.0), "a guest that came by");
    }

    /// Two equal falls: whatever is told lies in the past by then, and no gap is made of it.
    #[test]
    fn two_equal_falls_have_no_gap() {
        for frame in 20..60 {
            let now = frame as f32 / 60.0;
            let (heard, own) = falls(now, 0.0);
            let (to, velocity) = aim(&heard, &own, 0.0, now).unwrap_or_else(|| panic!("at {now}"));
            let is = fall(now, 0.0);
            assert!(to.at.distance(is.at) < 1.0, "at {now}: {} {}", to.at, is.at);
            assert!(to.pelvis.angle_between(is.pelvis) < 0.02 && to.chest.unwrap().angle_between(is.chest.unwrap()) < 0.02, "at {now}");
            assert!((velocity.x - (300.0 - 120.0 * (now - BACK))).abs() < 15.0, "at {now}: {velocity}");
        }
    }

    /// The host's fell to the side: that is the gap, on top of where the body is now.
    #[test]
    fn a_fall_is_aimed_at_the_hosts() {
        let now = 0.75;
        let (heard, own) = falls(now, 40.0);
        let (to, _) = aim(&heard, &own, 0.0, now).unwrap();
        assert!((to.at - fall(now, 0.0).at).distance(Vec3::Y * 40.0) < 1.0, "{}", to.at);
        // One place told gives no speed, and a fall told no more is not steered.
        let mut first = Heard::default();
        first.told(&as_told(&fall(0.7, 40.0)), 7, 0.7);
        assert!(aim(&first, &own, 0.0, now).is_none());
        let mut later = own.clone();
        for i in 46..=60 {
            keep(&mut later, i as f32 / 60.0, fall(i as f32 / 60.0, 0.0));
        }
        assert!(aim(&heard, &later, 0.0, 1.0).is_none(), "the last place is 0.3 s old");
        // Nor is one with nothing heard at all, or before its own body fell.
        assert!(aim(&Heard::default(), &own, 0.0, now).is_none() && aim(&heard, &VecDeque::new(), 0.0, now).is_none());
    }

    /// [design] Turning fast enough to have closed most of the gap since the
    /// comparison, a copy brakes for the host's turn. Small gaps keep the old aim.
    #[test]
    fn a_large_turn_does_not_repeat_the_last_tenth_of_a_second() {
        let mut heard = Heard::default();
        for i in 0..=2 {
            heard.told(&lie([0.0; 3], Quat::IDENTITY, false), i, f32::from(i) * EVERY);
        }
        for start in [1.2, 0.2] {
            let mut copy = Fall::default();
            for (at, angle) in [(0.0, start), (0.1, start), (0.2, start * 0.5)] {
                keep(&mut copy.own, at, Trunk::told(&lie([0.0; 3], Quat::from_rotation_z(angle), false)));
            }
            let (to, _) = copy.target(&heard, 0.2).unwrap();
            let expected = if start > 1.0 { Quat::IDENTITY } else { Quat::from_rotation_z(-0.1) };
            assert!(to.pelvis.angle_between(expected) < 0.002 && to.chest.unwrap().angle_between(expected) < 0.002);
            copy.steered = true;
            keep(&mut copy.own, 0.3, Trunk::told(&lie([0.0; 3], Quat::IDENTITY, false)));
            if start > 1.0 {
                assert!(copy.target(&heard, 0.3).unwrap().0.pelvis.angle_between(Quat::IDENTITY) < 0.002);
            }
            copy.pushed();
            assert!(!copy.direct_turn);
        }
    }

    /// At rest there, its place holds between the words of it, and not for good.
    #[test]
    fn a_body_at_rest_is_where_it_was_told_until_it_is_told_no_more() {
        let mut heard = Heard::default();
        heard.told(&lie([100.0, 0.0, 0.0], Quat::IDENTITY, true), 1, 1.0);
        let mut own = VecDeque::new();
        let here = Trunk { at: Vec3::new(70.0, 0.0, 0.0), pelvis: Quat::IDENTITY, chest: None };
        for i in 0..=5 {
            keep(&mut own, 1.7 + i as f32 * 0.05, here);
        }
        let (to, velocity) = aim(&heard, &own, 0.0, 1.95).unwrap();
        assert!(to.at.distance(Vec3::X * 100.0) < 1e-3 && velocity == Vec3::ZERO && to.chest.is_none());
        assert!(heard.lies(0.0, 1.0 + STATE_LOST).is_some() && heard.lies(0.0, 1.1 + STATE_LOST).is_none());
        assert!(aim(&heard, &own, 0.0, 1.1 + STATE_LOST).is_none());
    }

    /// A place still kept from the fall before is not this one's; the word that came just
    /// ahead of the lying state is, and so is all that was told of one that lay all along.
    #[test]
    fn a_fall_is_not_steered_to_where_the_last_one_lay() {
        let mut heard = Heard::default();
        heard.told(&lie([100.0, 0.0, 0.0], Quat::IDENTITY, true), 1, 1.0);
        let mut own = VecDeque::new();
        for i in 0..=5 {
            keep(&mut own, 2.5 + i as f32 * 0.05, Trunk { at: Vec3::ZERO, pelvis: Quat::IDENTITY, chest: None });
        }
        assert!(aim(&heard, &own, 2.5, 2.75).is_none() && heard.lies(2.5, 2.75).is_none());
        assert!(aim(&heard, &own, 0.5, 2.75).is_some() && heard.lies(0.5, 2.75).is_some(), "it lay there already");
        assert!(heard.lies(1.1, 2.75).is_some(), "its state came a moment later");
        heard.told(&lie([300.0, 0.0, 0.0], Quat::IDENTITY, true), 2, 2.6);
        assert_eq!(heard.lies(2.5, 2.75).map(|l| l.pelvis.at[0]), Some(300.0));
    }

    /// Places that come in one frame, the first late, were told a tenth of a second apart:
    /// the body is hardly faster for it, and no place is put far ahead of when it came.
    #[test]
    fn places_that_come_together_give_no_double_speed() {
        let mut heard = Heard::default();
        let at = |x: f32| lie([x, 0.0, 0.0], Quat::IDENTITY, false);
        // 300 units a second; the counts wrap.
        for (n, x, now) in [(65534, 0.0, 1.0), (65535, 30.0, 1.19), (0, 60.0, 1.19), (1, 90.0, 1.3), (2, 120.0, 1.4)] {
            heard.told(&at(x), n, now);
            assert!(heard.kept.back().unwrap().0 <= now + EVERY + 1e-4);
        }
        assert_eq!(heard.kept.len(), 5);
        for &(told, _) in heard.kept.iter().skip(1) {
            let (_, v) = trunk_at(&heard.kept, told - 0.01).unwrap();
            assert!((140.0..340.0).contains(&v.x), "{v}");
        }
        // One lost between two that came together: twice as far apart.
        let mut lost = Heard::default();
        lost.told(&at(0.0), 1, 1.0);
        lost.told(&at(60.0), 3, 1.1);
        assert!((lost.kept[1].0 - 1.18).abs() < 1e-3, "{}", lost.kept[1].0);
        let mut burst = Heard::default();
        for n in 0..3 {
            burst.told(&at(30.0 * f32::from(n)), n, 2.0);
        }
        assert!(burst.kept[2].0 <= 2.0 + EVERY);
        for &(t, _) in burst.kept.iter().skip(1) {
            let (_, v) = trunk_at(&burst.kept, t).unwrap();
            assert!((v.x - 30.0 / APART).abs() < 0.1, "{v}");
        }
    }

    /// It lies once it hardly moves, though the host's ragdoll is awake yet.
    #[test]
    fn a_body_that_hardly_moves_lies() {
        let mut heard = Heard::default();
        let at = |x: f32| lie([x, 0.0, 0.0], Quat::IDENTITY, false);
        heard.told(&at(0.0), 1, 0.0);
        assert!(heard.lies(0.0, 0.0).is_none(), "one place says no speed");
        heard.told(&at(30.0), 2, 0.1);
        assert!(heard.lies(0.0, 0.1).is_none(), "300 units a second");
        heard.told(&at(31.0), 3, 0.2);
        assert!(heard.lies(0.0, 0.2).is_some() && heard.lies(0.0, 0.5).is_none());
        // The next fall does not begin in this one.
        heard.told(&at(500.0), 4, 3.0);
        assert_eq!(heard.kept.len(), 1);
        // Two heard in one frame keep apart.
        heard.told(&at(510.0), 5, 3.0);
        assert!(heard.kept[1].0 > heard.kept[0].0);
    }

    /// The copy keeps only the lying bodies' words, and forgets them with the host's game.
    #[test]
    fn a_copy_keeps_the_place_it_was_told() {
        let mut c = acts::CopyActs::default();
        c.told(&Act { who: Who::Npc(7), count: 1, what: What::Lies(lie([5.0; 3], Quat::IDENTITY, true)) }, 2.0);
        assert_eq!(c.lies.lies(0.0, 2.5).map(|l| l.pelvis.at), Some([5.0; 3]));
        assert_eq!(c.next(2.5, true, true), None, "nothing to play");
        assert!(!c.had_throw(0.0));
        assert!(acts::CopyActs::default().lies.lies(0.0, 2.5).is_none());
    }

    #[test]
    fn the_final_act_uses_the_sides_at_the_rise() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_game::unconscious::{Cause, KnockOut};
        use nvf_play::script::ScriptState;
        let session = Session::host_on(Box::new(super::super::tests::NoTransport), Box::new(SharedSecret::new(7).unwrap()));
        let mut coop = Coop::new(String::new());
        coop.link = Some(Link::new(session).unwrap());
        coop.peers.insert(1, Peer::default());
        let last = lie([70.0; 3], Quat::IDENTITY, false);
        coop.lying.insert(7, Told { lie: last, last, at: 1.95 });
        coop.npc_attacks.entry(7).or_default().lied = 1;
        let mut script = ScriptState::over_plugins(&[]);
        script.rt.as_mut().unwrap().game.extra.entry(FormId(7)).or_default().knocked_out = Some(KnockOut {
            cause: Cause::KnockedDown, at: 1.0, facing_up: Some(false), left_up: Some(true),
            held: false, rising: Some(2.0), pushed: false, shove: None,
        });
        let mut w = World::new();
        w.insert_resource(coop);
        w.insert_resource(script);
        w.init_resource::<PhysState>();
        w.init_resource::<Time>();
        w.resource_mut::<Time>().advance_by(std::time::Duration::from_secs(2));
        w.run_system_once(lies_out).unwrap();
        let expected = Lie { face_up: Some(false), left_up: Some(true), ..last };
        assert_eq!(w.resource::<Coop>().repl.npc_acts, [Act { who: Who::Npc(7), count: 2, what: What::Lies(expected) }]);
    }

    #[test]
    fn only_fresh_known_sides_replace_the_local_ones() {
        use fnv_game::unconscious::{Cause, KnockOut};
        let local = KnockOut {
            cause: Cause::KnockedDown, at: 1.0, facing_up: Some(false), left_up: Some(true),
            held: false, rising: Some(2.0), pushed: false, shove: None,
        };
        let mut heard = Heard::default();
        let rest = Lie { face_up: None, left_up: Some(false), ..lie([0.0; 3], Quat::IDENTITY, true) };
        heard.told(&rest, 1, 1.5);
        let mut k = local;
        heard.get_up(&mut k, None, 2.0, 2.0);
        assert_eq!((k.facing_up, k.left_up), (Some(false), Some(false)));
        let mut k = local;
        heard.get_up(&mut k, None, 6.0, 6.0);
        assert_eq!(k, local, "expired rest");
        heard.told(&lie([0.0; 3], Quat::IDENTITY, false), 2, 6.0);
        heard.get_up(&mut k, None, 6.5, 6.5);
        assert_eq!(k, local, "old moving sample");
    }

    /// A drawn copy lying the other way must not roll over into the host's
    /// get-up clip. Equal pelvis positions alone do not establish equal sides.
    #[test]
    fn a_copy_that_landed_on_the_other_side_gets_up_as_it_lies() {
        use fnv_game::unconscious::{Cause, KnockOut};
        let mut heard = Heard::default();
        let host = Lie { left_up: Some(false), ..lie([0.0; 3], Quat::IDENTITY, false) };
        heard.told(&host, 1, 1.95);
        let mut copy = Fall { began: 1.0, since: 1.0, ..Fall::default() };
        let local = KnockOut {
            cause: Cause::KnockedDown, at: 1.0, facing_up: Some(false), left_up: Some(true),
            held: false, rising: Some(2.0), pushed: false, shove: None,
        };
        let mut here = Trunk::told(&host);
        here.chest = Some(Quat::from_rotation_x(std::f32::consts::PI));
        keep(&mut copy.own, 1.98, here);
        let mut k = local;
        heard.get_up(&mut k, Some(&copy), 2.0, 2.0);
        assert_eq!(k, local, "keep the sides the drawn bones gave");
        k.left_up = None;
        heard.get_up(&mut k, Some(&copy), 2.0, 2.0);
        assert_eq!((k.facing_up, k.left_up), (Some(false), Some(false)), "fill a missing side");
        here.chest = Some(Quat::from_rotation_x(0.1));
        keep(&mut copy.own, 1.99, here);
        let mut k = local;
        heard.get_up(&mut k, Some(&copy), 2.0, 2.0);
        assert_eq!((k.facing_up, k.left_up), (host.face_up, host.left_up), "close call");
    }

    #[test]
    fn a_repeated_rest_can_confirm_the_second_fall() {
        let mut heard = Heard::default();
        let old = lie([5.0; 3], Quat::IDENTITY, true);
        let new = lie([90.0; 3], Quat::IDENTITY, true);
        heard.told(&old, 1, 0.0);
        heard.restart(false, 0.1);
        heard.told(&new, 2, 1.0);
        heard.began(1.1);
        heard.told(&new, 2, 1.1);
        assert!(heard.lies(1.1, 1.1).is_none());
        heard.told(&new, 2, 2.0);
        assert_eq!(heard.lies(1.1, 2.0), Some(new));
        assert!(heard.accepts(Some(&new.pelvis), 2.0));
        assert!(!heard.accepts(Some(&old.pelvis), 2.0));
        heard.restart(false, 2.1);
        heard.told(&new, 2, 3.0);
        assert!(heard.lies(2.1, 3.0).is_none());
    }

    #[test]
    fn a_rest_that_beat_the_repeat_push_can_be_confirmed() {
        let mut heard = Heard::default();
        let rest = lie([90.0; 3], Quat::IDENTITY, true);
        heard.told(&rest, 6, 2.0);
        heard.restart(true, 2.05);
        heard.told(&rest, 6, 2.1);
        assert!(heard.lies(0.0, 2.1).is_none());
        heard.told(&rest, 6, 3.0);
        assert!(heard.lies(0.0, 3.0).is_none(), "one delayed copy is ambiguous");
        heard.told(&rest, 6, 4.0);
        assert_eq!(heard.lies(0.0, 4.0), Some(rest));
        assert!(heard.accepts(Some(&rest.pelvis), 4.0));
    }

    #[test]
    fn a_second_push_forgets_rest_but_keeps_movement_in_either_order() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_game::unconscious::{Cause, KnockOut};
        use nvf_play::script::ScriptState;
        for movement_first in [false, true] {
            let mut w = World::new();
            let mut script = ScriptState::over_plugins(&[]);
            let game = &mut script.rt.as_mut().unwrap().game;
            game.time = 2.0;
            game.extra.entry(FormId(7)).or_default().knocked_out = Some(KnockOut {
                cause: Cause::KnockedDown, at: 0.0, facing_up: None, left_up: None, held: false, rising: None, pushed: false, shove: None,
            });
            let mut coop = Coop::new(String::new());
            let acts = &mut coop.npcs.entry(7).or_default().acts;
            let old = lie([0.0; 3], Quat::IDENTITY, true);
            let moving = lie([30.0; 3], Quat::IDENTITY, false);
            acts.lies.told(&old, 1, 1.9);
            if movement_first {
                acts.lies.told(&moving, 2, 2.0);
            }
            acts.told(&Act { who: Who::Npc(7), count: 2, what: nvf_coop::acts::thrown([150.0, 0.0, 0.0]) }, 2.0);
            coop.falls.entry(7).or_default().own = falls(2.0, 0.0).1;
            let mut time = Time::<()>::default();
            time.advance_by(std::time::Duration::from_secs(2));
            w.insert_resource(time);
            w.insert_resource(coop);
            w.insert_resource(script);
            w.spawn((RefVisual(7), Corpse::with_bones(0)));
            w.run_system_once(late_throws).unwrap();
            let mut coop = w.resource_mut::<Coop>();
            assert!(coop.falls[&7].own.is_empty());
            let heard = &mut coop.npcs.get_mut(&7).unwrap().acts.lies;
            assert!(heard.lies(0.0, 2.0).is_none());
            if !movement_first {
                heard.told(&old, 1, 2.0);
                assert!(heard.newest(0.0, 2.0).is_none(), "a repeat of the old rest");
                heard.told(&moving, 2, 2.0);
            }
            assert_eq!(heard.kept.len(), 1);
            assert_eq!(heard.newest(0.0, 2.0).unwrap().2, &moving);
            let new = Lie { at_rest: true, ..moving };
            heard.told(&new, 3, 2.2);
            assert_eq!(heard.lies(0.0, 2.2), Some(new));
        }
    }

    /// One lying in sight is left as it lies; out of view for half a second it is moved. One
    /// that lay before this player came is moved at once, and only once.
    #[test]
    fn a_body_in_sight_is_not_moved() {
        let mut fell = Fall::default();
        assert!(!fell.may_move(true, || true, false, 1.0) && !fell.may_move(true, || true, false, 60.0));
        assert!(!fell.may_move(true, || false, false, 61.0) && !fell.may_move(true, || false, true, 62.0), "just now; looted");
        assert!(fell.may_move(true, || false, false, 62.0));
        let mut lay = Fall::default();
        assert!(!lay.may_move(false, || true, true, 1.0), "looted before its first placement");
        assert!(lay.may_move(false, || true, false, 1.0));
        lay.laid = true;
        assert!(!lay.may_move(false, || true, false, 1.1));
        // Near enough is where it lies.
        let own = Trunk::told(&lie([0.0; 3], Quat::IDENTITY, true));
        let there = |x: f32, turn: f32| Trunk::told(&lie([x, 0.0, 0.0], Quat::from_rotation_z(turn), true));
        assert!(there(9.0, 0.2).near(&own) && !there(11.0, 0.0).near(&own) && !there(0.0, 0.3).near(&own));
    }

    /// A body moved whole keeps its shape, its first body where it is wanted; one with a body
    /// missing stays.
    #[test]
    fn a_body_moved_whole_keeps_its_shape() {
        let state = |x: f32, z: f32, turn: Quat| BodyState { translation: [x, 0.0, z], rotation: rows(turn), linvel: [0.0; 3], sleeping: true };
        let nodes = [Some(state(10.0, 5.0, Quat::from_rotation_z(0.3))), Some(state(40.0, 6.0, Quat::from_rotation_x(1.0)))];
        let to = Iso { translation: [-200.0, 90.0, 12.0], rotation: rows(Quat::from_rotation_z(1.9)) };
        let pose = moved_whole(&nodes, &to).unwrap();
        let [a, b] = [pose[0].unwrap(), pose[1].unwrap()];
        assert!(Vec3::from_array(a.translation).distance(Vec3::from_array(to.translation)) < 1e-3);
        assert!(quat(&a.rotation).angle_between(quat(&to.rotation)) < 2e-3);
        let apart = |a: [f32; 3], b: [f32; 3]| Vec3::from_array(a).distance(Vec3::from_array(b));
        assert!((apart(a.translation, b.translation) - apart([10.0, 0.0, 5.0], [40.0, 0.0, 6.0])).abs() < 1e-3);
        assert!((b.translation[2] - 13.0).abs() < 1e-3, "turned along the ground only");
        assert!(moved_whole(&[nodes[0], None], &to).is_none() && moved_whole(&[None, nodes[1]], &to).is_none());
    }

    /// A body thrown faster than the steering goes by itself is not held back by it.
    #[test]
    fn a_fast_fall_is_not_braked() {
        let p = SteerParams::default();
        assert_eq!(steering(Vec3::ZERO), p);
        assert_eq!(steering(Vec3::Z * -2000.0), p, "a drop is no speed along the ground");
        assert_eq!(steering(Vec3::X * 1200.0).max_speed, 1200.0 + CLOSING);
    }

    #[test]
    fn a_heading_is_compared_round_the_vertical() {
        let lies = Quat::from_rotation_x(1.5);
        for turn in [-3.0_f32, -1.0, 0.0, 0.4, 3.0] {
            assert!((heading_gap(lies, Quat::from_rotation_z(turn) * lies) - turn).abs() < 1e-3, "{turn}");
        }
    }
}
