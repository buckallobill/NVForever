//! Code Mods 0.4 `physical-rig` on the engine side (powered bodies on living
//! actors). docs/design/code-mods-0.4-animation.md §6.5, §14.
//!
//! - **Built** for every actor a mod holds a rig on
//!   ([`Phase4aBridge::rig_actors`]): the skeleton's own ragdoll with the worn
//!   armour's Ragdoll Templates laid over it, as its corpse would have
//!   ([`Ragdolls::corpse`]), every body kinematic and on the living hit layer
//!   (`PhysWorld::add_living_ragdoll`). Its layout (bones, joint parents) is
//!   published for the mod's `layout` read.
//! - **Each frame, after the transforms are propagated**: the frame's rig
//!   commands ([`MotionFrame::drain_rig`]) are applied in order (modes, motor
//!   targets, impulses), then every kinematic body is moved to its bone as the
//!   animation (and the mods' poses) left it. They take effect at the next
//!   physics step: a frame late [design]. The bodies' states after the step
//!   are published for `body-states`.
//! - **Bones follow the bodies that are not kinematic**: after the bone
//!   overrides are written and before the transforms are propagated, each such
//!   body's bone is set where the body is drawn.
//! - **Stunned** while the rig's root body (the pelvis) is not kinematic: the
//!   mods see the actor `ragdolled`, it does not walk and it does not attack
//!   ([`MotionFrame::stunned`]). When the root body is made kinematic again the
//!   actor's character is moved under the pelvis (the get-up's place; the clip
//!   is the mod's).
//! - **Handed over**: an actor that gets a corpse (dies, is knocked out) leaves
//!   its rig to the engine's ragdoll, which is built again from the pose its
//!   bones have then.
//! - **Let go**: when the last handle on a living actor's rig goes (destroyed,
//!   its mod unloaded or failed), the rig stays until its bodies have eased
//!   back into the pose, then leaves the physics world; a stunned actor's
//!   character is moved under the pelvis first, as above.
//! - **Its walk waits** while stunned (`residents::Core::who_stands`), and goes on
//!   from where it stood up (`residents::Core::go_on_from_body`).
//! - **Put elsewhere** while stunned (a travel, a script's move): the body lies
//!   where the actor no longer is, so the rig is dropped and nobody is moved;
//!   one still held is built again where the actor stands.
//! - **Nothing is saved** of a rig: a save made during it loads the actor standing.
//! - **Impacts hurt** a stunned actor (design §6.5, §24): the root body's
//!   velocity lost between frames beyond what gravity gave it is an impact of
//!   that speed, charged as the landing of a fall reaching it
//!   (`nvf_play::falls::Fell`, height `v²/2g`): the fall-damage rule, its
//!   leg damage, god mode and its hook. A frame a mod's impulse moved the
//!   rig counts no impact.

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use fnv_collide::Iso;
use fnv_phys::{BodyMode as PhysMode, MotorTarget as PhysTarget, RagdollStart};
use nvf_assets::bone_overrides::BoneOverrideSystems;
use nvf_assets::data::GameData;
use nvf_codemods::codemod_p4a::fnv_codemod::phase4a::{BodyMode, RigBalance, RigBodyState, RigCommand, RigContact, RigInfo};
use nvf_codemods::codemod_p4a::{MotionFrame, Phase4aBridge, RigHandle, PLAYER};
use nvf_play::coop_progress::{CoopProgress, Role};
use nvf_play::phys::{NpcSpotRefused, PhysState};
use nvf_play::player::Player;
use nvf_play::DrawOnly;

use crate::limbs::{ActorRig, LimbRig};
use crate::player_body::PlayerBody;
use crate::ragdoll::{body_parts, game_iso, worn_templates, write_bones, Corpse, Ragdolls};
use crate::residents::Residents;

pub struct CodemodRigPlugin;

impl Plugin for CodemodRigPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PoweredRigs>()
            .add_systems(
                PostUpdate,
                drive_rigs
                    .after(bevy::transform::TransformSystems::Propagate)
                    .run_if(resource_exists::<PhysState>),
            )
            .add_systems(
                PostUpdate,
                pose_rigs
                    .after(BoneOverrideSystems::Apply)
                    .before(bevy::transform::TransformSystems::Propagate)
                    .run_if(resource_exists::<PhysState>),
            );
    }
}

/// The living actors' rigs in the physics world, by reference.
#[derive(Resource, Default)]
pub struct PoweredRigs {
    rigs: HashMap<u32, Powered>,
    /// Actors whose rig could not be built (no ragdoll for the skeleton, no
    /// body built): not tried again while the mod holds the rig.
    failed: HashSet<u32>,
    pub built: usize,
    pub handed_over: usize,
}

impl PoweredRigs {
    /// Whether `actor`'s ragdoll is a living rig of this system's (no corpse's).
    pub fn holds(&self, actor: u32) -> bool {
        self.rigs.contains_key(&actor)
    }
}

struct Powered {
    rig: ActorRig,
    /// The skeleton's ragdoll and its bones, as a corpse holds them.
    corpse: Corpse,
    modes: Vec<BodyMode>,
    /// The body with no joint parent the actor stands on: the pelvis.
    root: usize,
    /// The handle that successfully put this root under physics.
    driver: Option<RigHandle>,
    /// The engine plays its hit reactions on the actor (`set-hit-reactions`).
    engine_reactions: bool,
    /// Seconds a killing hit leaves the rig the mod's (`set-death-hold`; 0 none).
    death_hold: f32,
    /// The root body's velocity last frame while stunned (none the frame it
    /// went limp or a mod's impulse moved it): impacts are measured from it.
    last_root_vel: Option<[f32; 3]>,
    /// Whether skipped motor targets were logged (once an actor).
    motors_told: bool,
    /// Seconds since the rig was last stunned (its root not kinematic), up to
    /// [`RISE_GRACE`]: the mod's get-up after a fall.
    since_stunned: f32,
    /// Per body, the seconds left of its bone's ease back into the pose after
    /// it turned kinematic, and the bone's world transform as physics last
    /// drew it (where the ease starts). World, not local: the get-up moves and
    /// turns the actor's root and the pose changes the bones above the body's
    /// (`Bip01`) in the same frame, and a local start drew the body where it lay
    /// moved and turned with them for the ease's first frames [observed: owner
    /// 2026-12-12, Easy Pete getting up "from a different pose ... a frame or two"].
    ease: Vec<(f32, Option<bevy::math::Affine3A>)>,
    /// Where the actor stood when it went limp (none on its feet).
    stood: Option<Stood>,
}

/// Where the game has an actor, whatever its limp body does.
struct Stood {
    /// The place whose collision is loaded.
    place: (nvf_play::phys::cells::Space, u32),
    /// The place a resident's walker is in.
    space: Option<fnv_nav::Space>,
    feet: Option<[f32; 3]>,
}

/// An actor whose feet are further than this along the ground from where it went limp
/// was put there, game units: it does not walk while it is stunned [design: over a
/// knockback or a script's small correction].
const PUT_AWAY: f32 = 256.0;

impl Stood {
    fn of(phys: &PhysState, residents: Option<&Residents>, actor: u32) -> Stood {
        let walker = residents.and_then(|r| r.walker_of(actor));
        let feet = if actor == PLAYER {
            phys.player.as_ref().map(|c| c.feet)
        } else {
            walker.map(|w| w.1).or_else(|| phys.npcs.get(&actor).map(|b| b.ch.feet))
        };
        Stood { place: (phys.space, phys.worldspace), space: walker.map(|w| w.0), feet }
    }

    /// Whether the game put the actor somewhere else since: in another place, or away from
    /// where it stood and not to its `body` (a mod keeps an actor by its body so).
    fn put_elsewhere(&self, now: &Stood, body: Option<[f32; 3]>) -> bool {
        let away = |a: Option<[f32; 3]>, b: Option<[f32; 3]>| a.zip(b).is_some_and(|(a, b)| (a[0] - b[0]).hypot(a[1] - b[1]) > PUT_AWAY);
        // (One the residents have let go of has no walker: that says nothing.)
        let left = self.space.zip(now.space).is_some_and(|(a, b)| a != b);
        self.place != now.place || left || (away(self.feet, now.feet) && away(body, now.feet))
    }
}

/// Seconds over which a body set kinematic again eases from where physics
/// left its bone to the animated pose, rather than jumping there: the pose
/// the motors reach can be some way off the one they were sent (joint limits,
/// a joint's pivot apart from the bone's) [design; observed 10 to 35 degrees
/// on the forearms, hands and neck, 2026-12-11, motion-flinch smoke].
const EASE_BACK: f32 = 0.2;

/// The speed of the impact a body took between frames: the velocity it lost
/// beyond what `gravity` (units/s², downward) gave it over `dt`, when it
/// slowed; 0 when it kept or gained speed (a push, a fall) [design §24].
pub(crate) fn impact_speed(last: [f32; 3], now: [f32; 3], gravity: f32, dt: f32) -> f32 {
    let free = [last[0], last[1], last[2] - gravity * dt];
    let len = |v: [f32; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len(now) >= len(free) {
        return 0.0;
    }
    len([free[0] - now[0], free[1] - now[1], free[2] - now[2]])
}

/// The fall height whose landing has the impact's speed: `v²/2g`.
pub(crate) fn impact_height(speed: f32, gravity: f32) -> f32 {
    if gravity <= 0.0 {
        return 0.0;
    }
    speed * speed / (2.0 * gravity)
}

impl Powered {
    fn stunned(&self) -> bool {
        self.modes.get(self.root).is_some_and(|m| *m != BodyMode::Kinematic)
    }

    fn set_mode(&mut self, phys: &mut PhysState, actor: u32, body: usize, mode: BodyMode) -> bool {
        if body >= self.modes.len() || !phys.world.set_ragdoll_body_mode(actor, body, phys_mode(mode)) {
            return false;
        }
        if mode == BodyMode::Kinematic && self.modes[body] != BodyMode::Kinematic {
            self.ease.resize(self.modes.len(), (0.0, None));
            self.ease[body].0 = EASE_BACK;
        }
        self.modes[body] = mode;
        true
    }

    /// The last handle is gone: every body the animation's again (easing back) and the
    /// mod's switches off. True when that took a stunned actor out of the physics' hands.
    fn let_go(&mut self, phys: &mut PhysState, actor: u32) -> bool {
        let was_stunned = self.stunned();
        for body in 0..self.modes.len() {
            if self.modes[body] != BodyMode::Kinematic {
                self.set_mode(phys, actor, body, BodyMode::Kinematic);
            }
        }
        self.driver = None;
        self.engine_reactions = true;
        self.death_hold = 0.0;
        was_stunned && !self.stunned()
    }

    /// Whether a body's bone is still easing back into the pose ([`EASE_BACK`]).
    fn easing(&self) -> bool {
        self.ease.iter().any(|e| e.0 > 0.0)
    }
}

/// Seconds after a rig stops being stunned during which the actor still counts as
/// getting up from the mod's fall (`nvf_codemods::codemod_p4a::MotionFrame::rising`): the engine's own
/// idles do not take its pose (a cower started as it fell held a settler down for its
/// 12 s; observed: owner, 2026-12-13, a Goodsprings settler that never got up)
/// [design: longer than the mod's get-up clips, at most 2.5 s].
pub(crate) const RISE_GRACE: f32 = 3.0;

/// Impacts faster than this are logged (units/s; about the speed of a
/// 120-unit fall) [design].
const IMPACT_LOG_SPEED: f32 = 400.0;

/// Each body's bone name and its joint parent body (-1 for none).
pub(crate) fn layout_of(ragdoll: &fnv_collide::ragdoll::Ragdoll) -> RigInfo {
    let names = ragdoll.bodies.iter().map(|b| b.object.node.clone().unwrap_or_default()).collect();
    let joints: Vec<(usize, usize)> = ragdoll.joints.iter().map(|j| (j.a, j.b)).collect();
    layout(names, &joints)
}

/// [`layout_of`] from the bodies' bone names and the joints' (body, parent).
fn layout(bodies: Vec<String>, joints: &[(usize, usize)]) -> RigInfo {
    let parents = (0..bodies.len())
        .map(|i| joints.iter().find(|j| j.0 == i).map_or(-1, |j| j.1 as i32))
        .collect();
    RigInfo { bodies, parents, masses: Vec::new() }
}

/// The body the actor stands on: the pelvis's, else the first with no parent.
pub(crate) fn root_body(layout: &RigInfo) -> usize {
    let parentless = |i: &usize| layout.parents.get(*i) == Some(&-1);
    (0..layout.bodies.len())
        .find(|i| parentless(i) && layout.bodies[*i].eq_ignore_ascii_case("Bip01 Pelvis"))
        .or_else(|| (0..layout.bodies.len()).find(parentless))
        .unwrap_or(0)
}

fn phys_mode(m: BodyMode) -> PhysMode {
    match m {
        BodyMode::Kinematic => PhysMode::Kinematic,
        BodyMode::Powered => PhysMode::Powered,
        BodyMode::Limp => PhysMode::Limp,
    }
}

/// A game-space row-major rotation as a quaternion `[x, y, z, w]`.
pub(crate) fn quat_of(r: &[f32; 9]) -> [f32; 4] {
    Quat::from_mat3(&Mat3::from_cols_array(r).transpose()).normalize().to_array()
}

/// The data a rig is built from: the game's files, the armour, the player's body.
type Sources<'w> = (
    Option<Res<'w, GameData>>,
    Option<Res<'w, crate::actors::ActorWorld>>,
    Option<Res<'w, PlayerBody>>,
    Option<ResMut<'w, Player>>,
);

type Living<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static ActorRig, Option<&'static crate::outfits::Dressed>, Has<Corpse>),
    Without<DrawOnly>,
>;

/// Build, drop, command and move the rigs (module notes).
#[allow(clippy::too_many_arguments)]
fn drive_rigs(
    bridge: Option<Res<Phase4aBridge>>,
    coop: Option<Res<CoopProgress>>,
    frame: Option<ResMut<MotionFrame>>,
    mut phys: ResMut<PhysState>,
    mut rigs: ResMut<PoweredRigs>,
    mut ragdolls: ResMut<Ragdolls>,
    (data, actor_world, body, mut player): Sources,
    actors: Living,
    player_corpse: Query<(), With<Corpse>>,
    limbs: Query<&LimbRig>,
    globals: Query<&GlobalTransform>,
    (time, mut fell): (Res<Time>, Option<ResMut<bevy::ecs::message::Messages<nvf_play::falls::Fell>>>),
    (script, mut residents): (Option<Res<nvf_play::script::ScriptState>>, Option<ResMut<Residents>>),
) {
    let Some(mut frame) = frame else { return };
    let dt = time.delta_secs();
    let guest = coop.is_some_and(|p| p.role == Role::Guest);
    let wanted: HashSet<u32> = bridge.as_deref().map(|b| {
        b.rig_actors().into_iter().filter(|&id| !guest || id == PLAYER).collect()
    }).unwrap_or_default();
    if wanted.is_empty() && rigs.rigs.is_empty() {
        frame.stunned.clear();
        frame.own_reactions.clear();
        frame.death_holds.clear();
        rigs.failed.clear();
        return;
    }
    // Who each actor wanted or still held is now: its rig, armour and whether it is a corpse.
    let mut found: HashMap<u32, (ActorRig, Vec<fnv_sim::FormId>, bool)> = HashMap::new();
    for (_, rig, dressed, corpse) in &actors {
        if wanted.contains(&rig.reference) || rigs.holds(rig.reference) {
            found.insert(rig.reference, (rig.clone(), dressed.map(|d| d.worn.clone()).unwrap_or_default(), corpse));
        }
    }
    if wanted.contains(&PLAYER) || rigs.holds(PLAYER) {
        if let Some((root, rig)) = body.as_deref().and_then(PlayerBody::third_rig) {
            let worn = body.as_deref().map(|b| b.worn().to_vec()).unwrap_or_default();
            found.insert(PLAYER, (rig, worn, player_corpse.contains(root)));
        }
    }
    // Drop rigs no longer wanted, handed over, or taken out of the world.
    let ids: Vec<u32> = rigs.rigs.keys().copied().collect();
    let mut put: HashSet<u32> = HashSet::new();
    for id in ids {
        let state = found.get(&id);
        let same_body = state.is_some_and(|(rig, _, _)| rigs.rigs[&id].rig.nodes.first() == rig.nodes.first());
        let corpse = state.is_some_and(|s| s.2);
        // A corpse may already have replaced the living ragdoll under this
        // reference, even when joining as a guest removed it from 'wanted'.
        let living = phys.world.has_living_ragdoll(id);
        let held = wanted.contains(&id);
        let elsewhere = rigs.rigs[&id].stood.as_ref().is_some_and(|s| {
            let body = phys.world.ragdoll_nodes(id).and_then(|n| n.get(rigs.rigs[&id].root).copied().flatten());
            s.put_elsewhere(&Stood::of(&phys, residents.as_deref(), id), body.map(|b| b.translation))
        });
        if elsewhere {
            put.insert(id);
        }
        let own = same_body && !corpse && living && !elsewhere;
        if held && own {
            continue;
        }
        // The last handle let go of a living actor: a stunned one stands up where its body
        // lies, and the rig stays until its bones are back in the pose. Not one dead or
        // knocked out whose corpse is still to come, nor a co-op guest's copy of an NPC,
        // which is the host's to place.
        let down = nvf_play::combat::is_dead(script.as_deref(), id) || nvf_play::combat::is_out_cold(script.as_deref(), id);
        if own && !down && (!guest || id == PLAYER) {
            if let Some(p) = rigs.rigs.get_mut(&id) {
                if p.let_go(&mut phys, id) {
                    stand_up(&mut phys, player.as_deref_mut(), residents.as_deref_mut(), id, p.root);
                }
                if p.easing() {
                    continue;
                }
            }
        }
        let why = if !held {
            "released"
        } else if corpse {
            "a corpse now"
        } else if state.is_none() {
            "out of the world"
        } else if !same_body {
            "its body was built again"
        } else if elsewhere {
            "it was put elsewhere while it lay"
        } else {
            "its ragdoll was taken out of the physics world"
        };
        info!("codemod rig: actor {id:08X}: dropped, {why}");
        rigs.rigs.remove(&id);
        if held && corpse {
            // The engine's ragdoll takes over from the bones' pose (`ragdoll.rs`).
            rigs.handed_over += 1;
        } else if living {
            phys.world.remove_ragdoll(id);
        }
        if let Some(b) = bridge.as_deref() {
            b.set_rig_layout(id, None);
        }
    }
    rigs.failed.retain(|id| wanted.contains(id));
    // Build the new ones.
    for &id in &wanted {
        // (One put elsewhere: its bones are still drawn where its body lay.)
        if rigs.rigs.contains_key(&id) || rigs.failed.contains(&id) || put.contains(&id) {
            continue;
        }
        let Some((rig, worn, false)) = found.get(&id) else { continue };
        // Another system's ragdoll (a corpse being handed back): not ours to replace.
        if phys.world.has_ragdoll(id) {
            continue;
        }
        let Some(data) = data.as_deref() else { continue };
        let templates = worn_templates(actor_world.as_deref(), worn);
        let Some(corpse) = ragdolls.corpse(data, rig, &templates) else {
            info!("codemod rig: actor {id:08X}: its skeleton has no ragdoll; no rig");
            rigs.failed.insert(id);
            continue;
        };
        let Some(root_global) = globals.get(rig.nodes[0]).ok() else { continue };
        let scale = root_global.affine().matrix3.x_axis.length();
        let nodes: Option<Vec<Iso>> = corpse.body_bones().iter().map(|&b| globals.get(rig.nodes[b]).ok().map(|g| game_iso(&g.affine()))).collect();
        let Some(nodes) = nodes.filter(|n| !n.is_empty()) else { continue };
        if !phys.ready_at(nodes[0].translation) {
            continue;
        }
        let parts = body_parts(rig, &corpse, limbs.get(rig.nodes[0]).ok());
        let start = RagdollStart { form_id: id, ragdoll: &corpse.data, scale, nodes: &nodes, velocity: [0.0; 3], parts: &parts, asleep: false };
        let report = phys.world.add_living_ragdoll(&start);
        if report.bodies == 0 {
            phys.world.remove_ragdoll(id);
            warn!("codemod rig: actor {id:08X}: no body built ({} shape errors); no rig", report.errors.len());
            rigs.failed.insert(id);
            continue;
        }
        let mut layout = layout_of(&corpse.data);
        layout.masses = phys.world.ragdoll_masses(id).unwrap_or_default();
        let root = root_body(&layout);
        info!("codemod rig: actor {id:08X}: {} bodies, {} joints, kinematic", report.bodies, report.joints);
        if let Some(b) = bridge.as_deref() {
            b.set_rig_layout(id, Some(layout));
        }
        let modes = vec![BodyMode::Kinematic; corpse.data.bodies.len()];
        rigs.rigs.insert(id, Powered { rig: rig.clone(), corpse, modes, root, driver: None, engine_reactions: true, death_hold: 0.0, last_root_vel: None, motors_told: false, ease: Vec::new(), since_stunned: RISE_GRACE, stood: None });
        rigs.built += 1;
    }
    // The frame's commands, in order.
    let commands = bridge.as_deref().map(|b| frame.drain_rig(b)).unwrap_or_default();
    for (handle, command) in commands {
        match command {
            RigCommand::SetModes { actor, modes } => {
                let Some(p) = rigs.rigs.get_mut(&actor) else { continue };
                let was_stunned = p.stunned();
                for (index, mode) in modes {
                    let body = usize::from(index);
                    if p.set_mode(&mut phys, actor, body, mode) && body == p.root {
                        p.driver = (mode != BodyMode::Kinematic).then(|| handle.clone());
                        if let Some(b) = bridge.as_deref() {
                            b.set_root_driver(actor, &handle, p.driver.as_ref().map(|_| index));
                        }
                    }
                }
                if was_stunned && !p.stunned() {
                    stand_up(&mut phys, player.as_deref_mut(), residents.as_deref_mut(), actor, p.root);
                    p.stood = None;
                }
            }
            RigCommand::SetTargets { actor, targets } => {
                if !rigs.rigs.contains_key(&actor) {
                    continue;
                }
                let targets: Vec<PhysTarget> = targets
                    .iter()
                    .map(|t| PhysTarget { body: usize::from(t.body), rel: t.rot, stiffness: t.stiffness, damping: t.damping, max_torque: t.max_torque })
                    .collect();
                let set = phys.world.set_ragdoll_motors(actor, &targets);
                if let Some(p) = rigs.rigs.get_mut(&actor).filter(|p| !p.motors_told && set < targets.len()) {
                    p.motors_told = true;
                    info!("codemod rig: actor {actor:08X}: {set} of {} motor targets set (the others' bodies are not powered or their joints have no frames to turn)", targets.len());
                }
            }
            RigCommand::Impulse { actor, body, point, impulse } => {
                if let Some(p) = rigs.rigs.get_mut(&actor) {
                    phys.world.ragdoll_impulse(actor, usize::from(body), point, impulse);
                    p.last_root_vel = None;
                }
            }
            RigCommand::HitReactions { actor, engine } => {
                if let Some(p) = rigs.rigs.get_mut(&actor) {
                    p.engine_reactions = engine;
                }
            }
            RigCommand::DeathHold { actor, seconds } => {
                if let Some(p) = rigs.rigs.get_mut(&actor) {
                    if p.death_hold != seconds {
                        info!("codemod rig: actor {actor:08X}: a killing hit leaves the rig the mod's for {seconds:.1} s");
                    }
                    p.death_hold = seconds;
                }
            }
        }
    }
    // Kinematic bodies to their bones; the states for the mods; who is stunned.
    frame.stunned.clear();
    frame.rising.clear();
    frame.own_reactions = rigs.rigs.iter().filter(|(_, p)| !p.engine_reactions).map(|(&id, _)| id).collect();
    frame.death_holds = rigs.rigs.iter().filter(|(_, p)| p.death_hold > 0.0).map(|(&id, p)| (id, p.death_hold)).collect();
    let gravity = phys.world.params.gravity;
    for (&id, p) in &mut rigs.rigs {
        // A second handle can keep the rig alive. Give its commands a chance
        // to take over before returning an abandoned root to animation.
        if let (Some(b), Some(driver)) = (bridge.as_deref(), p.driver.as_ref()) {
            if !b.is_root_driver(id, driver) && p.set_mode(&mut phys, id, p.root, BodyMode::Kinematic) {
                p.driver = None;
                stand_up(&mut phys, player.as_deref_mut(), residents.as_deref_mut(), id, p.root);
                p.stood = None;
            }
        }
        for (i, &b) in p.corpse.body_bones().iter().enumerate() {
            if p.modes.get(i) != Some(&BodyMode::Kinematic) {
                continue;
            }
            if let Some(g) = p.rig.nodes.get(b).and_then(|&e| globals.get(e).ok()) {
                phys.world.set_ragdoll_kinematic_pose(id, i, &game_iso(&g.affine()));
            }
        }
        p.since_stunned = if p.stunned() { 0.0 } else { (p.since_stunned + dt).min(RISE_GRACE) };
        if p.since_stunned < RISE_GRACE {
            frame.rising.insert(id);
        }
        if p.stunned() {
            frame.stunned.insert(id);
            if p.stood.is_none() {
                p.stood = Some(Stood::of(&phys, residents.as_deref(), id));
            }
            let root = phys.world.ragdoll_nodes(id).and_then(|n| n.get(p.root).copied().flatten());
            if let (Some(last), Some(now)) = (p.last_root_vel, root) {
                let speed = impact_speed(last, now.linvel, gravity, dt);
                let height = impact_height(speed, gravity);
                if let Some(fell) = fell.as_deref_mut().filter(|_| height > 0.0 && dt > 0.0) {
                    if speed > IMPACT_LOG_SPEED {
                        info!("codemod rig: actor {id:08X} hits at {speed:.0} units/s (a fall of {height:.0} units)");
                    }
                    fell.write(nvf_play::falls::Fell { actor: fnv_sim::FormId(id), height, air_time: 0.0, feet: now.translation });
                }
            }
            p.last_root_vel = root.map(|r| r.linvel);
        } else {
            p.last_root_vel = None;
            p.stood = None;
        }
        if let (Some(b), Some(nodes)) = (bridge.as_deref(), phys.world.ragdoll_nodes(id)) {
            let spins = phys.world.ragdoll_spins(id).unwrap_or_default();
            b.set_rig_body_states(id, body_states(&nodes, &spins));
            if let Some((center, velocity, mass)) = phys.world.ragdoll_mass_center(id) {
                let contacts = phys.world.ragdoll_touches(id).into_iter().filter_map(rig_contact).collect();
                b.set_rig_balance(id, RigBalance { center, velocity, mass, contacts });
            }
        }
    }
}

/// A body's touch as a mod reads it (none past the 65 535th body).
fn rig_contact(t: fnv_phys::RigTouch) -> Option<RigContact> {
    Some(RigContact { body: u16::try_from(t.body).ok()?, point: t.point, normal: t.normal, impulse: t.impulse, other: t.other })
}

/// The published state of each built body.
pub(crate) fn body_states(nodes: &[Option<fnv_phys::BodyState>], spins: &[Option<[f32; 3]>]) -> Vec<RigBodyState> {
    nodes
        .iter()
        .enumerate()
        .filter_map(|(i, n)| {
            let n = n.as_ref()?;
            Some(RigBodyState {
                body: u16::try_from(i).ok()?,
                pos: n.translation,
                rot: quat_of(&n.rotation),
                lin_vel: n.linvel,
                ang_vel: spins.get(i).copied().flatten().unwrap_or([0.0; 3]),
            })
        })
        .collect()
}

/// How far around its body an NPC with no room to stand there is stood up, game units, the
/// nearest first [design: the first is enough beside a wall, the third beside whoever stands
/// over the body, the last two from under a table or a bed].
const BESIDE_BODY: [f32; 5] = [16.0, 32.0, 48.0, 64.0, 80.0];

/// How far under a body its ground is looked for, game units [design].
const GROUND_UNDER_BODY: f32 = 256.0;

/// The places [`stand_up`] tries around `spot`, eight on each ring, every other ring turned
/// by half the angle between two.
fn places_beside(spot: [f32; 3]) -> Vec<[f32; 3]> {
    let ring = |(i, r): (usize, f32)| {
        (0..8).map(move |k| {
            let (s, c) = ((k as f32 + 0.5 * (i % 2) as f32) * std::f32::consts::FRAC_PI_4).sin_cos();
            [spot[0] + r * c, spot[1] + r * s, spot[2]]
        })
    };
    BESIDE_BODY.into_iter().enumerate().flat_map(ring).collect()
}

/// The root body is the animation's again: the character stands under it. An NPC that cannot
/// stand there stands at the nearest place beside it that it could walk to
/// ([`PhysState::npc_way_out`]), so on the body's side of a wall; with none, where it fell.
fn stand_up(phys: &mut PhysState, player: Option<&mut Player>, residents: Option<&mut Residents>, actor: u32, root: usize) {
    let Some(pelvis) = phys.world.ragdoll_nodes(actor).and_then(|n| n.get(root).copied().flatten()).map(|b| b.translation) else { return };
    let Some(ground) = phys.ground_below(pelvis, 0.0, GROUND_UNDER_BODY) else {
        info!("codemod rig: actor {actor:08X} stands up where it fell: no ground within {GROUND_UNDER_BODY:.0} units under its body at ({:.0}, {:.0}, {:.0})", pelvis[0], pelvis[1], pelvis[2]);
        return;
    };
    let spot = [pelvis[0], pelvis[1], ground.point[2]];
    if actor == PLAYER {
        let Some(player) = player else { return };
        phys.place_player(spot, 32.0, 64.0);
        player.feet = phys.player.as_ref().map_or(spot, |c| c.feet);
        info!("codemod rig: actor {actor:08X} stands up at ({:.0}, {:.0}, {:.0})", spot[0], spot[1], spot[2]);
        return;
    }
    // An NPC not on its way has no character (`residents`): one is made to find room
    // with, and its walker, where it is drawn, is moved.
    let made = !phys.npcs.contains_key(&actor) && phys.add_npc(actor, spot);
    let under = phys.npc_spot(actor, spot);
    let why = match under {
        Ok(_) => "",
        Err(NpcSpotRefused::NotLoaded) => "the collision there is not loaded",
        Err(NpcSpotRefused::NoSupport) => "the ground there is too steep to stand on",
        Err(NpcSpotRefused::NoRoom) => "no room there",
    };
    let feet = match under {
        Ok(feet) => Some(feet),
        Err(NpcSpotRefused::NotLoaded) => None,
        Err(_) => phys.npc_way_out(actor, spot, &places_beside(spot)).map(|(_, feet)| feet),
    };
    if let Some(feet) = feet {
        phys.place_npc(actor, feet);
    }
    if made {
        phys.remove_npc(actor);
    }
    let Some(feet) = feet else {
        let beside = if under == Err(NpcSpotRefused::NotLoaded) { "" } else { ", nor a place beside it to walk to" };
        info!("codemod rig: actor {actor:08X} stands up where it fell, not by its body at ({:.0}, {:.0}, {:.0}): {why}{beside}", spot[0], spot[1], spot[2]);
        return;
    };
    if let Some(r) = residents {
        r.move_walker(fnv_sim::FormId(actor), feet);
    }
    if under.is_ok() {
        info!("codemod rig: actor {actor:08X} stands up at ({:.0}, {:.0}, {:.0})", feet[0], feet[1], feet[2]);
    } else {
        info!("codemod rig: actor {actor:08X} stands up at ({:.0}, {:.0}, {:.0}), beside its body at ({:.0}, {:.0}, {:.0}): {why}", feet[0], feet[1], feet[2], spot[0], spot[1], spot[2]);
    }
}

/// Bones of bodies that are not kinematic, where the bodies are drawn; bones
/// of bodies just set kinematic eased from there into the pose ([`EASE_BACK`]).
pub(crate) fn pose_rigs(
    mut rigs: ResMut<PoweredRigs>,
    time: Res<Time>,
    phys: Res<PhysState>,
    globals: Query<&GlobalTransform>,
    mut transforms: Query<&mut Transform>,
    parents: Query<&ChildOf>,
    coop: Option<Res<CoopProgress>>,
) {
    let guest = coop.is_some_and(|p| p.role == Role::Guest);
    let dt = time.delta_secs();
    for (&id, p) in &mut rigs.rigs {
        // On the join frame drive_rigs has not dropped the old local rigs yet.
        if guest && id != PLAYER {
            continue;
        }
        ease_back(p, dt, &mut transforms, &parents);
        if p.modes.iter().all(|m| *m == BodyMode::Kinematic) {
            continue;
        }
        let Some(mut bodies) = phys.world.drawn_ragdoll_nodes(id, phys.draw_alpha()) else { continue };
        for (i, b) in bodies.iter_mut().enumerate() {
            if p.modes.get(i) == Some(&BodyMode::Kinematic) {
                *b = None;
            }
        }
        write_bones(&p.rig, &p.corpse, &bodies, &globals, &mut transforms);
        // Where physics drew each bone, in the world: an ease back starts there.
        p.ease.resize(p.modes.len(), (0.0, None));
        let world = rig_world(&p.rig, &transforms, &parents);
        for (bone, body) in p.corpse.body_of.iter().enumerate() {
            let Some(b) = *body else { continue };
            if p.modes.get(b).is_some_and(|m| *m != BodyMode::Kinematic) {
                p.ease[b].1 = world.get(bone).copied();
            }
        }
    }
}

/// An entity's world transform from the local transforms up its parents, as
/// this frame's propagation will make it (`GlobalTransform` is the last
/// frame's until then).
fn world_now(entity: Entity, transforms: &Query<&mut Transform>, parents: &Query<&ChildOf>) -> bevy::math::Affine3A {
    let mut world = bevy::math::Affine3A::IDENTITY;
    let mut at = Some(entity);
    for _ in 0..128 {
        let Some(e) = at else { break };
        if let Ok(t) = transforms.get(e) {
            world = t.compute_affine() * world;
        }
        at = parents.get(e).ok().map(ChildOf::parent);
    }
    world
}

/// Each bone of the rig in the world, from this frame's local transforms.
fn rig_world(rig: &ActorRig, transforms: &Query<&mut Transform>, parents: &Query<&ChildOf>) -> Vec<bevy::math::Affine3A> {
    let n = rig.nodes.len().min(rig.skel.parents.len());
    let mut world = Vec::with_capacity(n);
    if n == 0 {
        return world;
    }
    world.push(world_now(rig.nodes[0], transforms, parents));
    for i in 1..n {
        let parent = world[rig.skel.parents[i].filter(|&p| p < i).unwrap_or(0)];
        world.push(parent * transforms.get(rig.nodes[i]).map_or(bevy::math::Affine3A::IDENTITY, |t| t.compute_affine()));
    }
    world
}

/// Blend the bones of bodies easing back from where physics left them, in
/// the world, toward the animated pose already in their transforms: the
/// start is turned into each bone's parent as it stands this frame.
fn ease_back(p: &mut Powered, dt: f32, transforms: &mut Query<&mut Transform>, parents: &Query<&ChildOf>) {
    let easing = |b: usize| matches!((p.ease.get(b), p.modes.get(b)), (Some(&(left, Some(_))), Some(BodyMode::Kinematic)) if left > 0.0);
    if p.corpse.body_of.iter().flatten().any(|&b| easing(b)) {
        let n = p.rig.nodes.len().min(p.rig.skel.parents.len());
        let mut world: Vec<bevy::math::Affine3A> = Vec::with_capacity(n);
        for i in 0..n {
            let parent = if i == 0 {
                let node = p.rig.nodes[0];
                let local = transforms.get(node).map_or(bevy::math::Affine3A::IDENTITY, |t| t.compute_affine());
                world_now(node, transforms, parents) * local.inverse()
            } else {
                world[p.rig.skel.parents[i].filter(|&q| q < i).unwrap_or(0)]
            };
            let body = p.corpse.body_of.get(i).copied().flatten().filter(|&b| easing(b));
            if let (Some(b), Ok(mut t)) = (body, transforms.get_mut(p.rig.nodes[i])) {
                let (left, from) = (p.ease[b].0, p.ease[b].1.unwrap_or_default());
                let (_, rotation, translation) = (parent.inverse() * from).to_scale_rotation_translation();
                if rotation.is_finite() && translation.is_finite() {
                    let w = ease_weight(left);
                    t.rotation = t.rotation.slerp(rotation.normalize(), w).normalize();
                    t.translation = t.translation.lerp(translation, w);
                }
            }
            world.push(parent * transforms.get(p.rig.nodes[i]).map_or(bevy::math::Affine3A::IDENTITY, |t| t.compute_affine()));
        }
    }
    for e in &mut p.ease {
        e.0 = (e.0 - dt).max(0.0);
    }
}

/// How much of physics' pose a bone easing back still shows with `left`
/// seconds to go: 1 at the start, 0 at the end, smoothly.
fn ease_weight(left: f32) -> f32 {
    let t = (left / EASE_BACK).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ragdoll(names: &[&str], joints: &[(usize, usize)]) -> RigInfo {
        layout(names.iter().map(|n| (*n).to_owned()).collect(), joints)
    }

    #[test]
    fn the_layout_follows_the_joints_and_the_pelvis_is_the_root() {
        let r = ragdoll(&["Bip01 Spine", "Bip01 Pelvis", "Bip01 Head"], &[(0, 1), (2, 0)]);
        let l = r;
        assert_eq!(l.bodies, vec!["Bip01 Spine", "Bip01 Pelvis", "Bip01 Head"]);
        assert_eq!(l.parents, vec![1, -1, 0]);
        assert_eq!(root_body(&l), 1);
        let loose = ragdoll(&["A", "B"], &[(1, 0)]);
        assert_eq!(root_body(&loose), 0, "no pelvis: the first without a parent");
    }

    #[test]
    fn rotations_become_quaternions_in_game_space() {
        // 90° about +Z, row-major: x → y.
        let r = [0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
        let q = quat_of(&r);
        let v = Quat::from_array(q) * Vec3::X;
        assert!((v - Vec3::Y).length() < 1e-5, "{v:?}");
        let states = body_states(
            &[None, Some(fnv_phys::BodyState { translation: [1.0, 2.0, 3.0], rotation: r, linvel: [4.0, 0.0, 0.0], sleeping: false })],
            &[None, Some([0.0, 0.0, 2.0])],
        );
        assert_eq!(states.len(), 1);
        assert_eq!(states[0].body, 1);
        assert_eq!(states[0].ang_vel, [0.0, 0.0, 2.0]);
    }

    #[test]
    fn a_bone_eases_back_from_physics_smoothly() {
        assert_eq!(ease_weight(EASE_BACK), 1.0);
        assert_eq!(ease_weight(0.0), 0.0);
        let half = ease_weight(EASE_BACK * 0.5);
        assert!((half - 0.5).abs() < 1e-6, "{half}");
        assert!(ease_weight(EASE_BACK * 0.9) > ease_weight(EASE_BACK * 0.1));
    }

    #[test]
    fn stunned_follows_the_root_body() {
        let mut p = Powered { rig: test_rig(), corpse: Corpse::default(), modes: vec![BodyMode::Kinematic; 3], root: 1, driver: None, engine_reactions: true, death_hold: 0.0, last_root_vel: None, motors_told: false, ease: Vec::new(), since_stunned: RISE_GRACE, stood: None };
        assert!(!p.stunned());
        p.modes[0] = BodyMode::Powered;
        assert!(!p.stunned(), "an arm powered: still on its feet");
        p.modes[1] = BodyMode::Limp;
        assert!(p.stunned());
    }

    /// The one-body fixture as a living actor's rig, its body at `at`: no corpse on it.
    fn living_rig(at: Iso) -> (World, Entity, u32, Phase4aBridge) {
        let (mut world, entity) = crate::ragdoll::tests::killed(false, false, false);
        let corpse = world.entity_mut(entity).take::<Corpse>().unwrap();
        let rig = world.get::<ActorRig>(entity).unwrap().clone();
        let actor = rig.reference;
        let start = RagdollStart {
            form_id: actor, ragdoll: &corpse.data, scale: 1.0, nodes: &[at],
            velocity: [0.0; 3], parts: &[], asleep: false,
        };
        assert_eq!(world.resource_mut::<PhysState>().world.add_living_ragdoll(&start).bodies, 1);
        world.init_resource::<Time>();
        world.init_resource::<MotionFrame>();
        world.init_resource::<PoweredRigs>();
        world.resource_mut::<PoweredRigs>().rigs.insert(actor, Powered {
            rig, corpse, root: 0, modes: vec![BodyMode::Kinematic], driver: None,
            engine_reactions: true, death_hold: 0.0, last_root_vel: None, motors_told: false,
            ease: Vec::new(), since_stunned: RISE_GRACE, stood: None,
        });
        let bridge = Phase4aBridge::new();
        world.insert_resource(bridge.clone());
        (world, entity, actor, bridge)
    }

    /// [`living_rig`] over flat ground, its limp body 400 units from the feet of its
    /// character, held by one mod; and what destroys that mod's rig.
    fn felled() -> (World, Entity, u32, Phase4aBridge, nvf_codemods::codemod_p4a::fnv_codemod::phase4a::Phase4aAction) {
        use bevy::ecs::system::RunSystemOnce;
        use nvf_codemods::codemod_p4a::fnv_codemod::{
            modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind},
            owned_handles::HandleToken,
            phase4a::{Phase4aAction, Phase4aCommand, Phase4aHost},
        };
        let (mut world, entity, actor, bridge) = living_rig(Iso { translation: [1000.0, 1000.0, 20.0], ..Iso::IDENTITY });
        {
            let mut phys = world.resource_mut::<PhysState>();
            phys.world.add_terrain((0, 0), &vec![0.0; fnv_world::land::SIDE * fnv_world::land::SIDE]);
            phys.world.update_queries();
            assert!(phys.add_npc_in_air(actor, [600.0, 1000.0, 0.0]));
        }
        let owner = OwnerScope::new(SessionEpoch::FIRST, "a", InstanceGeneration(1), TierKind::Gameplay);
        let token = HandleToken::new(1).unwrap();
        bridge.apply_actions(&[Phase4aAction::Command { owner: owner.clone(), command: Phase4aCommand::CreateRig { token, actor } }]);
        world.run_system_once(drive_rigs).unwrap(); // Publish the built body.
        world.resource_mut::<MotionFrame>().take_rig(&bridge, "a", vec![
            RigCommand::SetModes { actor, modes: vec![(0, BodyMode::Limp)] },
        ]);
        world.run_system_once(drive_rigs).unwrap();
        assert!(world.resource::<MotionFrame>().stunned.contains(&actor));
        (world, entity, actor, bridge, Phase4aAction::Command { owner, command: Phase4aCommand::DestroyRig { token } })
    }

    /// The residents with `actor`'s walker where [`felled`] has its character.
    fn resident(actor: u32) -> Residents {
        use crate::outfits::tests::{actor_forms, empty_world_data, game, placed_ref};
        use fnv_sim::FormId;
        let cell = FormId(0x810);
        let mut placed = placed_ref(actor, *b"ACHR");
        placed.cell = Some(cell);
        placed.pos = [600.0, 1000.0, 0.0];
        let mut refs = fnv_sim::RefTable::default();
        refs.refs.insert(FormId(actor), placed);
        refs.cell_world.insert(cell, FormId(0x811));
        let forms = Box::leak(Box::new(actor_forms(vec![])));
        let refs = Box::leak(Box::new(refs));
        let game = game(fnv_sim::World::new(forms, refs, Default::default()));
        crate::residents::tests::with_test_walker(&empty_world_data(), &game, FormId(actor))
    }

    fn feet(world: &World, actor: u32) -> [f32; 3] {
        world.resource::<PhysState>().npcs[&actor].ch.feet
    }

    #[test]
    fn a_limp_actor_whose_last_rig_goes_stands_up_where_its_body_lies() {
        use bevy::ecs::system::RunSystemOnce;
        use nvf_codemods::codemod_p4a::fnv_codemod::phase4a::{Phase4aAction, Phase4aCommand, Phase4aHost};
        let (mut world, _, actor, bridge, release) = felled();
        let Phase4aAction::Command { owner, command: Phase4aCommand::DestroyRig { token } } = release.clone() else { unreachable!() };
        let again = Phase4aAction::Command { owner, command: Phase4aCommand::CreateRig { token, actor } };
        bridge.apply_actions(std::slice::from_ref(&release));
        world.run_system_once(drive_rigs).unwrap();
        assert!(bridge.rig_actors().is_empty());
        let at = feet(&world, actor);
        assert!((at[0] - 1000.0).abs() < 1.0 && (at[1] - 1000.0).abs() < 1.0, "{at:?}");
        assert!(!world.resource::<MotionFrame>().stunned.contains(&actor));
        // The rig stays while its bone eases back into the pose, then leaves.
        assert_eq!(world.resource::<PoweredRigs>().rigs[&actor].ease[0].0, EASE_BACK);
        assert_eq!(world.resource::<PhysState>().world.ragdoll_body_kinematic(actor, 0), Some(true));
        // A rig made again meanwhile starts with nothing of the last one's.
        bridge.apply_actions(&[again]);
        world.run_system_once(drive_rigs).unwrap();
        assert!(!world.resource::<PoweredRigs>().rigs[&actor].stunned());
        assert!(!world.resource::<MotionFrame>().stunned.contains(&actor));
        assert_eq!(feet(&world, actor), at);
        bridge.apply_actions(&[release]);
        world.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(EASE_BACK * 2.0));
        world.run_system_once(pose_rigs).unwrap();
        world.run_system_once(drive_rigs).unwrap();
        assert!(!world.resource::<PoweredRigs>().holds(actor));
        assert!(!world.resource::<PhysState>().world.has_ragdoll(actor));
        assert_eq!(feet(&world, actor), at, "stood up once");
    }

    #[test]
    fn a_residents_walker_comes_along_with_or_without_a_character() {
        use bevy::ecs::system::RunSystemOnce;
        use nvf_codemods::codemod_p4a::fnv_codemod::phase4a::Phase4aHost;
        for (walks, rises) in [(false, false), (true, false), (false, true), (true, true)] {
            let (mut world, _, actor, bridge, release) = felled();
            let residents = resident(actor);
            let (_, fell, heading) = residents.walker_of(actor).unwrap();
            assert_eq!(fell, [600.0, 1000.0, 0.0]);
            world.insert_resource(residents);
            if !walks {
                // Nobody walks it on: the residents keep no character for it.
                world.resource_mut::<PhysState>().remove_npc(actor);
            }
            // Let go, or stood up by the mod that goes on holding it.
            if rises {
                world.resource_mut::<MotionFrame>().take_rig(&bridge, "a", vec![RigCommand::SetModes { actor, modes: vec![(0, BodyMode::Kinematic)] }]);
            } else {
                bridge.apply_actions(&[release]);
            }
            world.run_system_once(drive_rigs).unwrap();
            assert!(world.resource::<PoweredRigs>().holds(actor), "until it has eased back");
            assert!(!world.resource::<MotionFrame>().stunned.contains(&actor));
            let (_, at, faces) = world.resource::<Residents>().walker_of(actor).unwrap();
            assert!((at[0] - 1000.0).abs() < 1.0 && (at[1] - 1000.0).abs() < 1.0, "{at:?}");
            assert_eq!(faces, heading);
            // One on its way keeps its character. When that goes (it dies, say) it is drawn at
            // its walker, so the walker may not be left where it fell.
            assert_eq!(world.resource::<PhysState>().npcs.contains_key(&actor), walks);
        }
    }

    /// [`felled`] with `solid` boxes (centre, half extents) about its body, its rig then let
    /// go or made kinematic: where it stands.
    fn stood_up_among(solid: &[([f32; 3], [f32; 3])], walks: bool, rises: bool, player: bool) -> [f32; 3] {
        use bevy::ecs::system::RunSystemOnce;
        use nvf_codemods::codemod_p4a::fnv_codemod::phase4a::Phase4aHost;
        let (mut world, _, actor, bridge, release) = felled();
        let residents = resident(actor);
        world.insert_resource(residents);
        {
            let mut phys = world.resource_mut::<PhysState>();
            for (i, (center, half)) in solid.iter().enumerate() {
                assert!(phys.world.add_static_box(0x900 + i as u32, *center, *half));
            }
            phys.world.update_queries();
            if player {
                phys.place_player([1000.0, 1000.0, 0.0], 32.0, 64.0);
            }
            if !walks {
                phys.remove_npc(actor);
            }
        }
        if rises {
            world.resource_mut::<MotionFrame>().take_rig(&bridge, "a", vec![RigCommand::SetModes { actor, modes: vec![(0, BodyMode::Kinematic)] }]);
        } else {
            bridge.apply_actions(&[release]);
        }
        world.run_system_once(drive_rigs).unwrap();
        assert!(!world.resource::<MotionFrame>().stunned.contains(&actor));
        let (_, at, _) = world.resource::<Residents>().walker_of(actor).unwrap();
        assert_eq!(world.resource::<PhysState>().npcs.contains_key(&actor), walks);
        if walks {
            assert_eq!(feet(&world, actor), at, "its character and its walker");
        }
        at
    }

    /// Every way [`stood_up_among`] stands an actor up, all to the same place.
    fn stands_among(solid: &[([f32; 3], [f32; 3])], player: bool) -> [f32; 3] {
        let at = stood_up_among(solid, true, false, player);
        for (walks, rises) in [(true, true), (false, false), (false, true)] {
            let other = stood_up_among(solid, walks, rises, player);
            assert!((0..3).all(|i| (other[i] - at[i]).abs() < 0.01), "walks {walks}, rises {rises}: {other:?}, {at:?}");
        }
        at
    }

    /// How far `at` is from the body of [`felled`], along the ground.
    fn from_body(at: [f32; 3]) -> f32 {
        (at[0] - 1000.0).hypot(at[1] - 1000.0)
    }

    #[test]
    fn a_body_by_a_wall_stands_up_on_its_side_of_it() {
        // A thin wall 10 units from the body, on each side of it; the first is between the
        // body and where the actor fell, 400 units off.
        for (x, y) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
            let half = if y == 0.0 { [1.0, 300.0, 100.0] } else { [300.0, 1.0, 100.0] };
            let at = stands_among(&[([1000.0 + 11.0 * x, 1000.0 + 11.0 * y, 100.0], half)], false);
            let off = 10.0 - (at[0] - 1000.0) * x - (at[1] - 1000.0) * y;
            assert!(off >= 22.0, "{off} units from the wall, on the body's side: {at:?}");
            assert!(from_body(at) < BESIDE_BODY[0] + 0.1, "the nearest place: {at:?}");
        }
        // In a corner, 10 units from both walls.
        let at = stands_among(&[([989.0, 1000.0, 100.0], [1.0, 300.0, 100.0]), ([1000.0, 989.0, 100.0], [300.0, 1.0, 100.0])], false);
        assert!(at[0] >= 1012.0 && at[1] >= 1012.0 && from_body(at) < 33.0, "{at:?}");
    }

    #[test]
    fn a_body_under_a_table_or_a_person_stands_up_beside_them() {
        // The top 40 units up, 60 by 100 units.
        let at = stands_among(&[([1000.0, 1000.0, 42.0], [30.0, 50.0, 2.0])], false);
        assert!(at[2] < 10.0 && ((at[0] - 1000.0).abs() >= 52.0 || (at[1] - 1000.0).abs() >= 72.0), "{at:?}");
        assert!(from_body(at) < 65.0, "{at:?}");
        // The player over it.
        let at = stands_among(&[], true);
        assert!((44.0..49.0).contains(&from_body(at)), "{at:?}");
    }

    #[test]
    fn a_body_does_not_stand_up_beyond_a_railing() {
        // Bars at 25, 60 and 95 units up, 10 units from the body; the other three sides are
        // walled off closer than a person is wide, so only beyond the railing is there room.
        let bar = |z: f32| ([989.0, 1000.0, z], [1.0, 300.0, 2.0]);
        let shut = [bar(25.0), bar(60.0), bar(95.0), ([1021.0, 1000.0, 100.0], [1.0, 300.0, 100.0])];
        assert_eq!(stands_among(&shut, false), [600.0, 1000.0, 0.0]);
        let at = stands_among(&shut[..3], false);
        assert!(at[0] >= 1012.0 && from_body(at) < 17.0, "{at:?}");
    }

    #[test]
    fn a_body_with_no_place_beside_it_stands_up_where_it_fell() {
        // Walls 15 units off on all four sides, with room behind each.
        let shaft = [
            ([984.0, 1000.0, 100.0], [1.0, 17.0, 100.0]),
            ([1016.0, 1000.0, 100.0], [1.0, 17.0, 100.0]),
            ([1000.0, 984.0, 100.0], [17.0, 1.0, 100.0]),
            ([1000.0, 1016.0, 100.0], [17.0, 1.0, 100.0]),
        ];
        assert_eq!(stands_among(&shaft, false), [600.0, 1000.0, 0.0]);
    }

    #[test]
    fn a_body_on_ground_too_steep_stands_up_at_its_foot() {
        // Down 1.75 for 1 along x (60 degrees) from x = 896 to 1024, level on both sides of it.
        let (mut phys, actor) = (PhysState::default(), 7);
        phys.cells.insert(phys.cell_at([0.0; 3]), nvf_play::phys::LoadedCell::default());
        let side = fnv_world::land::SIDE;
        let height = |x: usize| 350.0 - 1.75 * (x as f32 * 128.0 - 896.0).clamp(0.0, 128.0);
        let land: Vec<f32> = (0..side * side).map(|i| height(i % side)).collect();
        phys.world.add_terrain((0, 0), &land);
        phys.world.update_queries();
        assert!(phys.add_npc_in_air(actor, [600.0, 1000.0, 350.0]));
        let spot = [990.0, 1000.0, 350.0 - 1.75 * 94.0];
        assert_eq!(phys.npc_spot(actor, spot), Err(NpcSpotRefused::NoSupport));
        let (_, at) = phys.npc_way_out(actor, spot, &places_beside(spot)).expect("the foot of the slope");
        assert!(at[0] > 1024.0 && (at[2] - 126.0).abs() < 26.0, "{at:?}");
        // Its edge is climbed a step high, no more, though there is room on top.
        let edge = |x: f32| [x, 1000.0, 350.0 - 1.75 * (x - 896.0)];
        assert!(phys.npc_way_out(actor, edge(905.0), &[[865.0, 1000.0, 334.0]]).is_some());
        assert!(phys.npc_spot(actor, [865.0, 1000.0, 308.0]).is_ok());
        assert_eq!(phys.npc_way_out(actor, edge(920.0), &[[865.0, 1000.0, 308.0]]), None);
    }

    #[test]
    fn a_limp_actor_put_elsewhere_is_not_brought_back_to_its_body() {
        use bevy::ecs::system::RunSystemOnce;
        use nvf_codemods::codemod_p4a::fnv_codemod::phase4a::Phase4aHost;
        for (case, release_it) in [("travel", true), ("travel", false), ("moved", true), ("moved", false), ("to its body", true)] {
            let (mut world, _, actor, bridge, release) = felled();
            {
                let mut phys = world.resource_mut::<PhysState>();
                match case {
                    "travel" => phys.worldspace ^= 1,
                    "moved" => assert!(phys.place_npc(actor, [3000.0, 3000.0, 0.0])),
                    _ => assert!(phys.place_npc(actor, [1100.0, 1000.0, 0.0])),
                }
            }
            let before = feet(&world, actor);
            if release_it {
                bridge.apply_actions(&[release]);
            }
            world.run_system_once(drive_rigs).unwrap();
            let after = feet(&world, actor);
            if case == "to its body" {
                assert!((after[0] - 1000.0).abs() < 1.0, "{after:?}");
                continue;
            }
            assert_eq!(after, before, "{case}, released {release_it}");
            assert!(!world.resource::<PoweredRigs>().holds(actor), "{case}, released {release_it}");
            assert!(!world.resource::<PhysState>().world.has_ragdoll(actor), "{case}, released {release_it}");
            assert!(!world.resource::<MotionFrame>().stunned.contains(&actor), "{case}, released {release_it}");
        }
    }

    #[test]
    fn a_released_corpse_one_gone_and_a_guests_npc_are_not_stood_up() {
        use bevy::ecs::system::RunSystemOnce;
        use nvf_codemods::codemod_p4a::fnv_codemod::phase4a::Phase4aHost;
        for case in ["corpse", "gone", "guest"] {
            let (mut world, entity, actor, bridge, release) = felled();
            let before = feet(&world, actor);
            match case {
                "corpse" => {
                    world.entity_mut(entity).insert(Corpse::default());
                }
                "gone" => {
                    world.despawn(entity);
                }
                _ => world.insert_resource(CoopProgress { role: Role::Guest, ..Default::default() }),
            }
            // A guest loses the NPC without its mod letting go.
            if case != "guest" {
                bridge.apply_actions(&[release]);
            }
            world.run_system_once(drive_rigs).unwrap();
            assert_eq!(feet(&world, actor), before, "{case}");
            assert!(!world.resource::<PoweredRigs>().holds(actor), "{case}");
            assert!(!world.resource::<PhysState>().world.has_ragdoll(actor), "{case}");
        }
    }

    #[test]
    fn a_shared_root_recovers_on_release_unless_a_live_driver_takes_over() {
        use bevy::ecs::system::RunSystemOnce;
        use nvf_codemods::codemod_p4a::fnv_codemod::{
            modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind},
            owned_handles::HandleToken,
            phase4a::{Phase4aAction, Phase4aCommand, Phase4aHost},
            RetireReason, ScopeEvent,
        };

        let (mut world, _, actor, bridge) = living_rig(Iso::IDENTITY);
        let owner = |id: &str| OwnerScope::new(SessionEpoch::FIRST, id, InstanceGeneration(1), TierKind::Gameplay);
        let token = HandleToken::new(1).unwrap();
        let create = |id: &str| Phase4aAction::Command {
            owner: owner(id), command: Phase4aCommand::CreateRig { token, actor },
        };
        let release = Phase4aAction::Command {
            owner: owner("a"), command: Phase4aCommand::DestroyRig { token },
        };
        let queue = |world: &mut World, id: &str, mode| {
            world.resource_mut::<MotionFrame>().take_rig(&bridge, id, vec![
                RigCommand::SetModes { actor, modes: vec![(0, mode)] },
            ]);
        };
        bridge.apply_actions(&[create("a"), create("b")]);
        world.run_system_once(drive_rigs).unwrap(); // Publish the built body.
        queue(&mut world, "a", BodyMode::Limp);
        world.run_system_once(drive_rigs).unwrap();
        assert!(world.resource::<MotionFrame>().stunned.contains(&actor));

        bridge.apply_actions(std::slice::from_ref(&release));
        world.run_system_once(drive_rigs).unwrap();
        assert_eq!(bridge.rig_actors(), [actor]);
        assert_eq!(world.resource::<PhysState>().world.ragdoll_body_kinematic(actor, 0), Some(true));
        assert!(!world.resource::<MotionFrame>().stunned.contains(&actor));
        assert!(world.resource::<MotionFrame>().rising.contains(&actor));
        assert_eq!(world.resource::<PoweredRigs>().rigs[&actor].ease[0].0, EASE_BACK);

        bridge.apply_actions(&[create("a")]);
        queue(&mut world, "a", BodyMode::Limp);
        world.run_system_once(drive_rigs).unwrap();
        queue(&mut world, "b", BodyMode::Powered);
        bridge.apply_actions(&[release]);
        world.run_system_once(drive_rigs).unwrap();
        assert_eq!(world.resource::<PoweredRigs>().rigs[&actor].modes[0], BodyMode::Powered);
        assert!(world.resource::<MotionFrame>().stunned.contains(&actor));

        bridge.apply_actions(&[create("a"), Phase4aAction::Scope(ScopeEvent::OwnerRetired {
            owner: owner("b"), reason: RetireReason::Unload, targets: Vec::new(), released: Vec::new(),
        })]);
        world.run_system_once(drive_rigs).unwrap();
        assert_eq!(world.resource::<PhysState>().world.ragdoll_body_kinematic(actor, 0), Some(true));
        assert!(!world.resource::<MotionFrame>().stunned.contains(&actor));
    }

    #[test]
    fn impacts_are_the_speed_lost_beyond_gravity() {
        let g = 685.0;
        let dt = 1.0 / 60.0;
        // Falling freely: no impact.
        let falling = [0.0, 0.0, -500.0];
        let next = [0.0, 0.0, -500.0 - g * dt];
        assert_eq!(impact_speed(falling, next, g, dt), 0.0);
        // Stopped by the ground: the speed it had, gravity's share added.
        let hit = impact_speed(falling, [0.0; 3], g, dt);
        assert!((hit - (500.0 + g * dt)).abs() < 1e-3, "{hit}");
        // Pushed faster sideways: no impact.
        assert_eq!(impact_speed([100.0, 0.0, 0.0], [400.0, 0.0, -g * dt], g, dt), 0.0);
        // A wall: the sideways speed lost.
        let wall = impact_speed([900.0, 0.0, 0.0], [0.0, 0.0, -g * dt], g, dt);
        assert!((wall - 900.0).abs() < 1e-3, "{wall}");
        // The fall that lands at that speed: v²/2g; 600 units (fJumpFallHeightMin) at about 907.
        assert!((impact_height((2.0 * g * 600.0f32).sqrt(), g) - 600.0).abs() < 1e-2);
        assert_eq!(impact_height(900.0, 0.0), 0.0);
    }

    fn test_rig() -> ActorRig {
        ActorRig {
            reference: 7,
            base: 0,
            body: 0,
            skeleton: String::new(),
            skel: std::sync::Arc::new(Default::default()),
            nodes: Vec::new(),
            base_scale: 1.0,
        }
    }
}
