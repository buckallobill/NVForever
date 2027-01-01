//! Clutter skeletons lie loose (#9288, docs/spec-notes/dead-on-spawn.md §5.1): in the
//! original walking into one, a shot or a blast moves the bones it reaches with the bones
//! joined to those, and they stay where they were left, over a cell change too [observed].
//!
//! - **Laid**: a skeleton drawn in its stored pose (`nvf_play::clutter_pose::LooseSkeleton`)
//!   has collision held where it lies (`phys::prepare::hold_jointed`). Once that is in, it
//!   is set aside and the model's bodies are put in the same pose, joined by the model's
//!   constraints and asleep (`PhysWorld::lay_object_ragdoll`), so nothing moves until it is
//!   touched [design: two of the four measured creep by themselves in the original].
//! - **Touched**: the bodies that move take their shapes along. Calm for
//!   `ragdoll::CALM_TIME`, or still moving after [`MAX_MOVING`], they sleep where they are,
//!   still loose.
//! - **Left**: drawn again after its cell was unloaded, one that was moved lies where it was
//!   left, and so it does in a game saved after that and loaded (the save's part
//!   `loose_skeletons`) [observed: #11275].
//! - **Put back**: many are placed partly in the floor. One of those stirred can be pushed
//!   out under it, or jam there while the bones joined to it go on [observed: a mirelurk
//!   nest's piles]. One with a bone over nothing at all, or torn apart at a joint, is put back
//!   where it last lay and held, until a blast sets it loose again or its cell is left (it is
//!   laid loose on the way back); then the same check holds [design]. One off its height or
//!   torn while its cell is left lies where it last lay too: nothing would wake it there.
//! - One that a script moves is held as before [design: not met].
//!
//! Log: `loose skeletons: <ref> <model>: <n> bodies laid asleep[, where they were left]`,
//! `loose skeletons: <ref> moves`, `loose skeletons: <ref> rests after <s> s: <n> of <m>
//! bodies moved, the farthest <d> units; joints apart by at most <g> units`, `loose
//! skeletons: <ref> put back and held: <why>`, `load: <n> moved clutter skeletons lie where they
//! were left`.

use crate::ragdoll::saved::{packed, unpacked};
use crate::ragdoll::{bevy_affine, game_iso, net_motion, CALM_SPEED, CALM_SPIN, CALM_TIME, CALM_WINDOW};
use bevy::prelude::*;
use fnv_collide::ragdoll::Ragdoll;
use fnv_collide::{Iso, Motion};
use fnv_phys::RagdollStart;
use fnv_sim::FormId;
use nvf_assets::data::GameData;
use nvf_assets::guard::guarded;
use nvf_play::clutter_pose::LooseSkeleton;
use nvf_play::phys::PhysState;
use nvf_play::save::SaveHook;
use nvf_play::script::ScriptState;
use nvf_play::sim::SimState;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// One still moving this long after it was touched sleeps where it is, seconds
/// [engineering choice, a cost guard as `wrecks::MAX_FALLING`].
const MAX_MOVING: f32 = 20.0;

/// A body farther than this from its place has moved, game units (the log).
const MOVED: f32 = 1.0;

/// A reference farther than this from its placement was moved by a script, game units (and
/// radians).
const SCRIPT_MOVED: f32 = 0.5;

/// A bone this far under where it last lay may have left the world, game units [design: past
/// what a bone settles by].
const DROPPED: f32 = 20.0;

/// With nothing this far under it, it has [design: deeper than any cave's drop].
const VOID: f32 = 8000.0;

/// Joined bones this far apart are torn apart, game units at scale 1 [design: a sound joint
/// stays within a unit].
const TORN: f32 = 15.0;

/// A skeleton laid down.
struct Laid {
    /// The entity its [`LooseSkeleton`] is on.
    on: Entity,
    data: Arc<Ragdoll>,
    scale: f32,
    /// Where each body's node is now, and where it was placed (game space).
    now: Vec<Iso>,
    placed: Vec<Iso>,
    /// Where they last lay at rest.
    lay: Vec<Iso>,
    /// Its shapes are not where its bodies are.
    draw: bool,
    /// Seconds it has been moving.
    moving: Option<f32>,
    since: Vec<Option<Iso>>,
    window: f32,
    calm: f32,
    /// `PhysState::refs_built` when its held collision was last set aside.
    built: u64,
}

#[derive(Resource, Default)]
struct LooseSkeletons {
    laid: HashMap<u32, Laid>,
    /// Where moved ones no longer in the world were left.
    left: HashMap<u32, Vec<Iso>>,
    /// The models' bodies (`None`: not usable, the model stays held).
    cache: HashMap<String, Option<Arc<Ragdoll>>>,
    /// The game they belong to (`ScriptRuntime`'s runtime and session).
    session: Option<(u64, u64)>,
    stepped: Option<f64>,
    count: usize,
    touched: usize,
}

pub struct LooseSkeletonsPlugin;

impl Plugin for LooseSkeletonsPlugin {
    fn build(&self, app: &mut App) {
        nvf_play::save::add_save_hook(app, SAVE_HOOK);
        app.init_resource::<LooseSkeletons>().add_systems(Update, (lay, follow).chain().after(nvf_play::PlaySet::Physics)).add_systems(Last, report);
    }
}

/// Where the moved ones lie, in saves.
const SAVE_HOOK: SaveHook = SaveHook {
    key: "loose_skeletons",
    save: |w| {
        let moved = w.get_resource::<LooseSkeletons>()?.moved();
        (!moved.is_empty()).then(|| serde_json::to_value(moved).ok()).flatten()
    },
    load: |w, v| {
        let session = w.get_resource::<ScriptState>().and_then(session_of);
        w.resource_scope(|w, mut loose: Mut<LooseSkeletons>| {
            // Those laid in the meantime are laid again, from the save.
            let laid: Vec<u32> = loose.laid.drain().map(|(id, _)| id).collect();
            if let Some(mut phys) = w.get_resource_mut::<PhysState>() {
                for id in laid {
                    phys.world.remove_ragdoll(id);
                }
            }
            match serde_json::from_value(v.clone()) {
                Ok(moved) => info!("load: {} moved clutter skeletons lie where they were left", loose.put_back(&moved, session)),
                Err(e) => warn!("load: where the clutter skeletons lay could not be read: {e}"),
            }
        });
    },
    remap: Some(|v, r| {
        let Some(m) = v.as_object_mut() else { return };
        let now = |id: &str| id.parse::<FormId>().ok().and_then(|f| r.map(f.0)).map(|f| FormId(f).to_string());
        *m = std::mem::take(m).into_iter().filter_map(|(id, pose)| Some((now(&id)?, pose))).collect();
    }),
};

/// Skeletons' poses by FormID (hex text), as a save has them ([`packed`]).
type Saved = BTreeMap<String, Vec<[f32; 7]>>;

/// The game now running (`ScriptRuntime`'s runtime and session).
fn session_of(script: &ScriptState) -> Option<(u64, u64)> {
    script.rt.as_ref().map(|rt| (rt.runtime_id, rt.session_epoch))
}

fn distance(a: &Iso, b: &Iso) -> f32 {
    (0..3).map(|i| (a.translation[i] - b.translation[i]).powi(2)).sum::<f32>().sqrt()
}

/// Whether the simulation has a reference away from where it was placed.
fn script_moved(placed: &([f32; 3], [f32; 3]), pos: [f32; 3], rot: [f32; 3]) -> bool {
    (0..3).any(|i| (placed.0[i] - pos[i]).abs() > SCRIPT_MOVED || (placed.1[i] - rot[i]).abs() > SCRIPT_MOVED)
}

/// Whether nothing is under `p`, a place on skeleton `id`: no collision but its own, and no
/// terrain either (one over it does not count). `false` while a cell near it is not loaded.
fn over_nothing(phys: &mut PhysState, id: u32, p: [f32; 3]) -> bool {
    if !phys.ready_near(p, 100.0) || phys.terrain_z(p[0], p[1]).is_some_and(|z| z < p[2] + DROPPED) {
        return false;
    }
    let filter = fnv_phys::Filter { exclude_layers: fnv_phys::layers::object_ignores(), ..fnv_phys::Filter::excluding(fnv_phys::Key::Ref(id)) };
    phys.ray(p, [0.0, 0.0, -1.0], VOID, filter).is_none()
}

/// Why a moving skeleton has to be put back, if it has to.
fn lost(phys: &mut PhysState, id: u32, l: &Laid) -> Option<String> {
    if let Some(gap) = l.torn() {
        return Some(format!("joined bones {gap:.0} units apart"));
    }
    let under: Vec<usize> = l.lay.iter().zip(&l.now).enumerate().filter(|(_, (was, is))| was.translation[2] - is.translation[2] > DROPPED).map(|(i, _)| i).collect();
    let i = under.into_iter().find(|&i| over_nothing(phys, id, l.now[i].translation))?;
    Some(format!("body {i} is over nothing, {:.0} units down", l.lay[i].translation[2] - l.now[i].translation[2]))
}

impl Laid {
    /// How far apart the pivots of its worst joint are.
    fn gap(&self) -> f32 {
        let nodes: Vec<Option<Iso>> = self.now.iter().copied().map(Some).collect();
        fnv_phys::ragdoll::widest_joint_gap(&self.data, self.scale, &[], &nodes).map_or(0.0, |g| g.1)
    }

    /// The gap of its worst joint, if that is torn apart.
    fn torn(&self) -> Option<f32> {
        Some(self.gap()).filter(|&g| g > TORN * self.scale.max(1.0))
    }

    /// Whether it is on its way down or up, or torn: no place to lay it asleep.
    fn unsettled(&self) -> bool {
        let off = |(was, is): (&Iso, &Iso)| (was.translation[2] - is.translation[2]).abs() > DROPPED;
        self.moving.is_some() && (self.lay.iter().zip(&self.now).any(off) || self.torn().is_some())
    }

    /// Where it is to lie when it is laid again, if not as placed.
    fn left(&self) -> Option<&Vec<Iso>> {
        let left = if self.unsettled() { &self.lay } else { &self.now };
        left.iter().zip(&self.placed).any(|(a, b)| distance(a, b) > MOVED).then_some(left)
    }
}

impl LooseSkeletons {
    fn data(&mut self, data: &GameData, path: &str) -> Option<Arc<Ragdoll>> {
        let key = fnv_vfs::normalize(path);
        if let Some(r) = self.cache.get(&key) {
            return r.clone();
        }
        // All its bodies move: one on a fixed part would hang from it.
        let read = crate::wrecks::read_bodies(data, &key).filter(|r| r.bodies.iter().all(|b| b.object.motion == Motion::Dynamic));
        self.cache.insert(key, read.clone());
        read
    }

    /// Take `id` out of the world, keeping where it was left.
    fn take_up(&mut self, phys: &mut PhysState, id: u32) {
        let Some(l) = self.laid.remove(&id) else { return };
        phys.world.remove_ragdoll(id);
        if let Some(left) = l.left() {
            self.left.insert(id, left.clone());
        }
    }

    /// The moved ones, in the world or not.
    fn moved(&self) -> Saved {
        let laid = self.laid.iter().filter_map(|(&id, l)| Some((id, l.left()?)));
        self.left.iter().map(|(&id, p)| (id, p)).chain(laid).map(|(id, p)| (FormId(id).to_string(), p.iter().map(packed).collect())).collect()
    }

    /// Take a save's `moved` ones for the game `session`; how many could be used.
    fn put_back(&mut self, moved: &Saved, session: Option<(u64, u64)>) -> usize {
        let pose = |p: &Vec<[f32; 7]>| p.iter().map(unpacked).collect::<Option<Vec<Iso>>>();
        self.left = moved.iter().filter_map(|(id, p)| Some((id.parse::<FormId>().ok()?.0, pose(p)?))).collect();
        self.session = session;
        self.left.len()
    }
}

/// Lay the skeletons drawn in their stored pose down once their collision is in.
#[allow(clippy::too_many_arguments)]
fn lay(
    mut loose: ResMut<LooseSkeletons>,
    data: Option<Res<GameData>>,
    phys: Option<ResMut<PhysState>>,
    script: Option<Res<ScriptState>>,
    sim: Option<Res<SimState>>,
    skeletons: Query<(Entity, Ref<LooseSkeleton>, &ChildOf)>,
    globals: Query<&GlobalTransform>,
) {
    let (Some(data), Some(mut phys), Some(sim)) = (data, phys, sim) else { return };
    let loose = &mut *loose;
    let session = script.as_deref().and_then(session_of);
    if loose.session != session {
        // Another game: everything lies as placed, unless its save says otherwise.
        for id in loose.laid.keys().copied().collect::<Vec<_>>() {
            loose.take_up(&mut phys, id);
        }
        loose.left.clear();
        loose.session = session;
    }
    // No longer drawn, without the collision it took the place of (its cell is unloaded, a
    // script disabled it), or gone with the physics world it was in.
    let gone: Vec<u32> = loose.laid.iter().filter(|(id, l)| skeletons.get(l.on).is_err() || !phys.has_collision(**id) || !phys.world.is_object_ragdoll(**id)).map(|(id, _)| *id).collect();
    for id in gone {
        loose.take_up(&mut phys, id);
    }
    for (on, s, parent) in &skeletons {
        let id = s.reference;
        // Its parent's place is known from the frame after it was spawned.
        if s.is_added() || !phys.has_collision(id) {
            continue;
        }
        let away = sim.world.peek(FormId(id)).is_some_and(|r| script_moved(&s.placed, r.pos, r.rot));
        if let Some(l) = loose.laid.get_mut(&id) {
            if away {
                info!("loose skeletons: {id:08X} was moved by a script: held from here on");
                loose.laid.remove(&id);
                phys.world.remove_ragdoll(id);
                phys.world.set_ref_keyframed_solid(id, true);
            } else if l.built != phys.refs_built {
                // Collision built again is held solid: set aside again.
                phys.world.set_ref_keyframed_solid(id, false);
                l.built = phys.refs_built;
            }
            continue;
        }
        if away {
            continue;
        }
        let Ok(parent) = globals.get(parent.parent()) else { continue };
        let at = parent.affine() * s.at;
        let placed: Vec<Iso> = s.nodes.iter().map(|n| game_iso(&(at * *n))).collect();
        if !placed.first().is_some_and(|p| phys.ready_at(p.translation)) {
            continue;
        }
        let Some(rag) = loose.data(&data, &s.path).filter(|r| r.bodies.len() == placed.len()) else { continue };
        let scale = at.matrix3.x_axis.length();
        let left = loose.left.remove(&id).filter(|l| l.len() == placed.len());
        let again = left.is_some();
        let now = left.unwrap_or_else(|| placed.clone());
        phys.world.set_ref_keyframed_solid(id, false);
        let start = RagdollStart { form_id: id, ragdoll: &rag, scale, nodes: &now, velocity: [0.0; 3], parts: &[], asleep: false };
        let built = match guarded(|| Ok(phys.world.lay_object_ragdoll(&start))) {
            Ok(b) => b,
            Err(e) => {
                warn!("loose skeletons: {id:08X}: not built ({e}); held");
                phys.world.remove_ragdoll(id);
                phys.world.set_ref_keyframed_solid(id, true);
                loose.cache.insert(fnv_vfs::normalize(&s.path), None);
                continue;
            }
        };
        info!("loose skeletons: {id:08X} {}: {} bodies laid asleep{}", s.path, built.bodies, if again { ", where they were left" } else { "" });
        loose.count += 1;
        let built = phys.refs_built;
        loose.laid.insert(id, Laid { on, data: rag, scale, lay: now.clone(), now, placed, draw: true, moving: None, since: Vec::new(), window: 0.0, calm: 0.0, built });
    }
}

/// The bodies that move take their shapes along, until they rest.
fn follow(mut loose: ResMut<LooseSkeletons>, phys: Option<ResMut<PhysState>>, skeletons: Query<(&LooseSkeleton, &ChildOf)>, globals: Query<&GlobalTransform>, mut transforms: Query<&mut Transform>) {
    let Some(mut phys) = phys else { return };
    let loose = &mut *loose;
    // The game time physics stepped since the last frame (as `wrecks::follow`).
    let stepped = phys.world.stepped_secs();
    let dt = loose.stepped.replace(stepped).map_or(0.0, |was| (stepped - was).max(0.0) as f32);
    for (&id, l) in loose.laid.iter_mut() {
        let asleep = phys.world.ragdoll_asleep(id);
        if asleep && l.moving.is_none() && !l.draw {
            continue;
        }
        let Some(bodies) = phys.world.ragdoll_nodes(id) else { continue };
        let drawn = phys.world.drawn_ragdoll_nodes(id, phys.draw_alpha());
        for (to, b) in l.now.iter_mut().zip(&bodies) {
            if let Some(b) = b {
                *to = Iso { translation: b.translation, rotation: b.rotation };
            }
        }
        if let Ok((s, parent)) = skeletons.get(l.on) {
            let up = globals.get(parent.parent()).map_or(bevy::math::Affine3A::IDENTITY, |g| g.affine().inverse());
            for (e, b, own) in &s.shapes {
                let Some(Some(pose)) = drawn.as_ref().unwrap_or(&bodies).get(*b) else { continue };
                // The node's own scale stays.
                let scale = l.scale * s.nodes[*b].matrix3.x_axis.length();
                let m = up * bevy_affine(pose.translation, &pose.rotation, scale) * *own;
                if let Ok(mut t) = transforms.get_mut(*e).map(|t| t.map_unchanged(|t| t)) {
                    if m.is_finite() {
                        t.set_if_neq(Transform::from_matrix(Mat4::from(m)));
                    }
                }
            }
        }
        l.draw = !asleep;
        if l.moving.is_none() {
            if asleep {
                continue;
            }
            info!("loose skeletons: {id:08X} moves");
            loose.touched += 1;
            (l.moving, l.calm, l.window) = (Some(0.0), 0.0, 0.0);
            l.since.clear();
        }
        let t = l.moving.get_or_insert(0.0);
        *t += dt;
        // Calm as a corpse is: by its bodies' net motion over short windows.
        let now: Vec<Option<Iso>> = l.now.iter().copied().map(Some).collect();
        l.window += dt;
        if l.since.len() != now.len() {
            (l.since, l.window) = (now, 0.0);
        } else if l.window >= CALM_WINDOW {
            let calm = net_motion(&l.since, &now, l.window).iter().all(|&(v, w)| v < CALM_SPEED && w < CALM_SPIN);
            l.calm = if calm { l.calm + l.window } else { 0.0 };
            (l.since, l.window) = (now, 0.0);
        }
        let rests = asleep || l.calm >= CALM_TIME || *t >= MAX_MOVING;
        if l.window == 0.0 || rests {
            if let Some(why) = lost(&mut phys, id, l) {
                info!("loose skeletons: {id:08X} put back and held: {why}");
                l.now = l.lay.clone();
                let start = RagdollStart { form_id: id, ragdoll: &l.data, scale: l.scale, nodes: &l.now, velocity: [0.0; 3], parts: &[], asleep: true };
                if let Err(e) = guarded(|| Ok(phys.world.add_object_ragdoll(&start))) {
                    warn!("loose skeletons: {id:08X}: not built ({e})");
                }
                (l.moving, l.draw) = (None, true);
                continue;
            }
        }
        if rests {
            let secs = l.moving.unwrap_or(0.0);
            phys.world.rest_object_ragdoll(id);
            (l.moving, l.draw) = (None, true);
            let far: Vec<f32> = l.now.iter().zip(&l.placed).map(|(a, b)| distance(a, b)).collect();
            let moved = far.iter().filter(|&&d| d > MOVED).count();
            let gap = l.gap();
            l.lay = l.now.clone();
            info!("loose skeletons: {id:08X} rests after {secs:.1} s: {moved} of {} bodies moved, the farthest {:.0} units; joints apart by at most {gap:.1} units", far.len(), far.iter().copied().fold(0.0, f32::max));
        }
    }
}

fn report(mut exit: MessageReader<AppExit>, loose: Res<LooseSkeletons>) {
    if exit.read().next().is_some() && loose.count > 0 {
        info!("loose skeletons summary: {} laid, moved {} times, {} left moved in cells not loaded", loose.count, loose.touched, loose.left.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_skeleton_a_script_moved_is_told_from_one_as_placed() {
        let placed = ([100.0, 200.0, 50.0], [0.0, 0.0, 1.0]);
        assert!(!script_moved(&placed, [100.0, 200.1, 50.0], [0.0, 0.0, 1.0]));
        assert!(script_moved(&placed, [100.0, 210.0, 50.0], [0.0, 0.0, 1.0]));
        assert!(script_moved(&placed, [100.0, 200.0, 50.0], [0.0, 0.0, 2.5]));
    }

    #[test]
    fn one_moved_is_kept_where_it_was_left_and_one_untouched_is_not() {
        let at = |x: f32| Iso { translation: [x, 0.0, 0.0], rotation: Iso::IDENTITY.rotation };
        let laid = |x: f32| Laid { on: Entity::PLACEHOLDER, data: Arc::new(Ragdoll { bodies: vec![], joints: vec![], problems: vec![] }), scale: 1.0, now: vec![at(x)], placed: vec![at(0.0)], lay: vec![at(0.0)], draw: false, moving: None, since: vec![], window: 0.0, calm: 0.0, built: 0 };
        let (mut l, mut phys) = (LooseSkeletons::default(), PhysState::default());
        l.laid.extend([(1, laid(0.0)), (2, laid(30.0))]);
        l.take_up(&mut phys, 1);
        l.take_up(&mut phys, 2);
        assert!(l.laid.is_empty() && !l.left.contains_key(&1));
        assert_eq!(l.left[&2][0].translation[0], 30.0);
    }

    /// #11275: saved and loaded, a moved one lies where it was left, in the world or not.
    #[test]
    fn a_save_keeps_where_the_moved_ones_lie() {
        let mut l = LooseSkeletons::default();
        l.laid.insert(BONES, Laid { moving: None, ..stirred(-3.0, -3.0, 0.0) });
        l.laid.insert(2, Laid { moving: None, ..stirred(0.0, 0.0, 0.0) });
        l.laid.insert(3, stirred(-10.0, -300.0, 0.0));
        l.left.insert(4, vec![at([7.0, 8.0, 9.0])]);
        let saved = serde_json::to_value(l.moved()).unwrap();
        let mut again = LooseSkeletons::default();
        assert_eq!(again.put_back(&serde_json::from_value(saved).unwrap(), Some((1, 2))), 3, "not the one that lies as placed");
        assert_eq!(again.session, Some((1, 2)), "they are this game's");
        let z = |id: u32| again.left[&id][0].translation[2];
        assert_eq!((z(BONES), z(3), z(4)), (-3.0, -10.0, 9.0), "one falling: where it last lay");
        assert!(again.left[&BONES][0].rotation.iter().zip(&Iso::IDENTITY.rotation).all(|(a, b)| (a - b).abs() < 1e-4));
        // One that cannot be read is left out.
        let broken = Saved::from([(FormId(5).to_string(), vec![[f32::NAN; 7]])]);
        assert_eq!(again.put_back(&broken, None), 0);
    }

    const BONES: u32 = 0x0015_3170;

    fn at(p: [f32; 3]) -> Iso {
        Iso { translation: p, rotation: Iso::IDENTITY.rotation }
    }

    /// Two joined bones, end to end along x, whose nodes lie inside their shapes.
    fn bones() -> Arc<Ragdoll> {
        use fnv_collide::ragdoll::{JointKind, RagdollBody, RagdollJoint};
        let bone = |x: f32| RagdollBody {
            object: fnv_collide::CollisionObject {
                node: None,
                node_block: 0,
                node_transform: at([x, 0.0, 0.0]),
                body_transform: Iso::IDENTITY,
                motion: Motion::Dynamic,
                layer: 4,
                mass: 4.0,
                friction: 0.3,
                restitution: 0.0,
                shape: fnv_collide::Shape::Capsule { a: [0.0; 3], b: [20.0, 0.0, 0.0], radius: 3.0 }.into(),
                shell: 0.0,
                material: None,
                wind: false,
            },
            linear_damping: 0.1,
            angular_damping: 0.05,
            stored: at([x, 0.0, 0.0]),
            unit: 7.0,
            inertia: None,
        };
        let joint = RagdollJoint { block: 0, a: 0, b: 1, pivot_a: [20.0, 0.0, 0.0], pivot_b: [0.0; 3], kind: JointKind::Ball, max_friction: 0.0, strength: None };
        Arc::new(Ragdoll { bodies: vec![bone(0.0), bone(20.0)], joints: vec![joint], problems: vec![] })
    }

    /// The two bones, which last lay at height `lay` and are at `now`, `apart` more than
    /// their joint allows; placed at 0.
    fn stirred(lay: f32, now: f32, apart: f32) -> Laid {
        let pair = |z: f32, apart: f32| vec![at([0.0, 0.0, z]), at([20.0 + apart, 0.0, z])];
        Laid { on: Entity::PLACEHOLDER, data: bones(), scale: 1.0, now: pair(now, apart), placed: pair(0.0, 0.0), lay: pair(lay, 0.0), draw: false, moving: Some(1.0), since: vec![], window: 0.0, calm: 0.0, built: 0 }
    }

    #[test]
    fn a_bone_does_not_lie_on_itself() {
        let world = |l: &Laid, floor: Option<f32>| {
            let mut phys = PhysState::default();
            phys.space = nvf_play::phys::cells::Space::Interior(7);
            phys.cells.insert(nvf_play::phys::cells::PhysCell::Interior(7), Default::default());
            if let Some(z) = floor {
                phys.world.add_terrain((0, 0), &vec![z; fnv_world::land::SIDE * fnv_world::land::SIDE]);
            }
            phys.world.lay_object_ragdoll(&RagdollStart { form_id: BONES, ragdoll: &l.data, scale: 1.0, nodes: &l.now, velocity: [0.0; 3], parts: &[], asleep: false });
            phys
        };
        let l = stirred(0.0, -100.0, 0.0);
        assert!(lost(&mut world(&l, None), BONES, &l).is_some(), "its own shape is no floor");
        assert!(lost(&mut world(&l, Some(-120.0)), BONES, &l).is_none(), "on a ledge below");
        let l = stirred(0.0, -5.0, 0.0);
        assert!(lost(&mut world(&l, None), BONES, &l).is_none(), "settled a little");
    }

    /// The cell is left while one still falls: nothing would wake it where it was then.
    #[test]
    fn one_falling_or_torn_as_its_cell_is_left_is_kept_where_it_last_lay() {
        let left = |l: Laid| {
            let (mut all, mut phys) = (LooseSkeletons::default(), PhysState::default());
            all.laid.insert(BONES, l);
            all.take_up(&mut phys, BONES);
            all.left.remove(&BONES).map(|n| n[1].translation)
        };
        assert_eq!(left(stirred(-10.0, -300.0, 0.0)), Some([20.0, 0.0, -10.0]), "falling");
        assert_eq!(left(stirred(-10.0, 90.0, 0.0)), Some([20.0, 0.0, -10.0]), "thrown up by a blast");
        assert_eq!(left(stirred(-10.0, -10.0, 60.0)), Some([20.0, 0.0, -10.0]), "torn");
        assert_eq!(left(stirred(0.0, -300.0, 0.0)), None, "as placed, if it was never moved before");
        assert_eq!(left(stirred(-10.0, -14.0, 2.0)), Some([22.0, 0.0, -14.0]), "sliding on the floor: where it is");
        assert_eq!(left(Laid { moving: None, ..stirred(0.0, -300.0, 0.0) }), Some([20.0, 0.0, -300.0]), "at rest down a shaft: there");
    }
}
