//! The player knocked down (docs/spec-notes/unconscious.md §5.4): PushActorAway and
//! explosions lay the player down as they do anyone (`fnv_game::unconscious`); here the
//! body drops, the camera watches it, and the player gets up with the game's clip.
//!
//! - **Falling**: the third-person rig is handed to its ragdoll ([`PlayerRig`] and a
//!   [`Corpse`], as for a death, `death_cam.rs`) and thrown with the knockdown's velocity
//!   (`Game::take_shove`); `player_body.rs` leaves the body to the ragdoll meanwhile
//!   ([`PlayerKnockdown::ragdolled`]). A push while the body lies shoves it again.
//! - **The view** [observed: capture `kd_player_knockdown` 2026-10-18, unconscious.md
//!   §5.4]: while the body flies and lies the camera stays exactly where it was when the
//!   player fell, not turning: at the eye in first person, which then shows the body from
//!   outside (the view leaves first person), and where the third-person camera was in third
//!   person. For the getting up the view is the third-person camera behind the player (in
//!   first person too), and a first-person view comes back once the player stands. The view
//!   stays while the body's pose eases from how it lay into the get-up clip's, laid over
//!   the body ([`PoseHold`]); then the view changes in one cut. A bike crash has one camera of its own
//!   from the throw to the rider standing ([`CrashCamera`]), as does someone thrown out of a
//!   vehicle; a view change asked for as they left the seat is not eased then. Once up, the camera eases back
//!   to the player's view [design]. A code mod that asks (`SetKnockdownView`) has the view with its own camera layer
//!   for as long as that gives a place; when it lets go the view goes on from where it was ([`PlayerKnockdown::lend`]).
//! - **Controls**: all held from the fall until the get-up clip is over
//!   (`nvf_play::script::ScriptState::locks`).
//! - **Lying**: the side the body lies on (the knocked-out NPCs' rule, `knockouts.rs`) is
//!   told to the game (IsFacingUp).
//! - **Getting up**: when the game says the knockdown is over (`KnockOut::rising`), the
//!   ragdoll leaves the world, the character stands where the ragdoll's pelvis lies and
//!   the idle of that side plays on the body (`GetUpFaceUp` / `GetUpFaceDown`, FalloutNV.esm
//!   0x00003BD9 / 0x00003BDA, `MT_KnockDownFaceUp.kf` / `…FaceDown.kf`, as PlayIdle would
//!   ask, `idles.rs`). Once its first pose is on the bones the character is turned and
//!   moved so that the clip's pelvis and pelvis → head line lie where the ragdoll's did
//!   (the NPCs' rule). When the idle has played, the game is told (`finish_getting_up`)
//!   and the view and the controls are the player's again.
//! - Without a body or a ragdoll for its skeleton the player stays where they are, the
//!   controls held until the knockdown's time is over.
//! - The player killed while down: the death camera takes over (`death_cam.rs`).
//!
//! Log lines: `player knockdown: the player falls (…)`, `player knockdown: the player gets
//! up face up|down …`, `player knockdown: laid over the ragdoll: …`, `player knockdown:
//! the player is up …`.

use crate::limbs::ActorRig;
use crate::player_body::PlayerBody;
use crate::ragdoll::{Corpse, PlayerRig, Ragdolls};
use bevy::ecs::system::ParamSet;
use bevy::prelude::*;
use bevy::transform::helper::TransformHelper;
use bevy::transform::TransformSystems;
use fnv_game::idles::IdleSource;
use fnv_sim::FormId;
use nvf_assets::data::GameData;
use nvf_play::codemod_ride::{CameraBlock, CrashCamera, RidePose, RideToggle};
use nvf_play::control::{PlayerControl, Pov};
use nvf_play::coop_tables::{game, Tables};
use nvf_play::coop_vehicle_seats::Msg as SeatMsg;
use nvf_play::phys::PhysState;
use nvf_play::player::Player;
use nvf_play::script::ScriptState;
use nvf_play::{space, PlayerCamera};
use std::collections::HashMap;

/// Seconds (clip time for careful falls) the getting up may take before the game is told it is over
/// anyway (a clip that never started) [design: the clips last 2 s].
pub const RISE_MAX: f32 = 4.0;

/// How much of a frame of `dt` seconds the get-up clip plays (`idles.rs`): none while a menu holds the world, unless the
/// body plays on under it, and at most a tenth of a second.
fn rise_step(dt: f32, held: bool, under_menu: bool) -> f32 {
    if held && !under_menu { 0.0 } else { dt.min(0.1) }
}

/// The get-up idles, by side (face up, face down) [observed: FalloutNV.esm IDLE records,
/// unconscious.md §1].
pub const GETUP_IDLES: [&str; 2] = ["GetUpFaceUp", "GetUpFaceDown"];

/// Trunk speed (game units/s) below which a bike-crash ragdoll counts as stopped by
/// friction so the knockdown's normal lying timer can begin [design].
const CRASH_STOP_SPEED: f32 = 35.0;
/// Earliest game seconds after a bike crash before the slide-hold can release [design].
const CRASH_MIN_FLIGHT: f32 = 0.25;
// [design] A rider who comes down on their head: how far the hips stand over it, the spin that tips them on, and how
// long before they are tipped again.
const HEADSTAND_RISE: f32 = 28.0;
const TIP_SPIN: f32 = 4.0;
const TIP_AGAIN: f32 = 0.6;

/// The spin that tips over a thrown rider who has come down on their head, too straight to fold by themselves: about a
/// level axis, carrying the hips on the way they were going (or lean, if they have stopped).
fn tip_over(pelvis: [f32; 3], head: [f32; 3], velocity: Vec2) -> Option<[f32; 3]> {
    if pelvis[2] - head[2] < HEADSTAND_RISE {
        return None;
    }
    let lean = Vec2::new(pelvis[0] - head[0], pelvis[1] - head[1]);
    let way = if velocity.length() > 60.0 { velocity } else { lean };
    let way = way.try_normalize().unwrap_or(Vec2::X);
    Some((Vec3::Z.cross(way.extend(0.0)) * TIP_SPIN).to_array())
}
/// Longest game seconds a bike crash delays the lying timer while sliding [design].
const CRASH_MAX_SLIDE: f32 = crate::ragdoll::MAX_AWAKE;

/// The player's knockdown on screen.
#[derive(Resource, Default)]
pub struct PlayerKnockdown {
    down: Option<Down>,
    /// The view was from outside (third person, circling) in the last frame the player
    /// was not knocked down. The fall reads this, not the view at the fall: the controls
    /// held while the player is down (`ScriptState::locks`) put the view in first person,
    /// and they may be applied before this notices the knockdown.
    outside_before: bool,
    /// Knockdowns shown and get-up clips played, for the exit report.
    shown: u32,
    clips: u32,
    /// Co-op: another player revived this one where the body lies (`coop.rs`). The next
    /// frame knocks the player down in that pose, so they get up from it, the camera
    /// following the body.
    pub revived: bool,
    /// The knockdown being started is that revive's.
    reviving: bool,
    /// One-shot seated riding pose (and bike root) for the frame a bike crash starts,
    /// consumed by `player_body::drive_body` so the ragdoll begins from the seat pose.
    crash_pose: Option<(RidePose, Entity)>,
    /// Whether the knockdown has logged hiding the first-person rig (so hidden / shown
    /// log once each per knockdown).
    first_rig_hidden: bool,
    /// The lying pose kept on the body at the start of a get-up.
    hold: Option<PoseHold>,
    /// The get-up clip lying where the ragdoll lay, while it shows: its last pose eases into the body's own.
    clip: Option<FormId>,
    /// The get-up has just turned and moved the player under the body: see [`Self::take_relaid`].
    relaid: bool,
    /// A thrown rider's pelvis last frame, for the way it goes, and when (the knockdown's own seconds) they were last
    /// tipped off their head.
    thrown: (Option<[f32; 3]>, f32),
    /// Keeps the rising head out of a wall.
    off_wall: Option<OffWall>,
    /// The player is up and the camera is still on its way back to their own view.
    leaving: Option<Leave>,
    /// The view the player had of the get-up that a second fall ended: that fall goes on from it.
    fell_from_view: Option<Transform>,
    /// A code mod asked for the view of the knockdown (`SetKnockdownView`).
    lends_view: bool,
}

/// Seconds a code mod may keep the view once the player stands, before the way back is called off.
const LEND_MAX: f32 = 2.0;
/// Seconds the camera takes back to the player's view once they stand.
const LEAVE_SECONDS: f32 = 0.7;
/// Nearer the player's eye than this the view has arrived: the body is put away and the first-person arms come back.
const LEAVE_NEAR: f32 = 45.0;

/// The way back from the knockdown's view.
#[derive(Clone, Copy)]
struct Leave {
    from: Transform,
    age: f32,
    /// Still far enough from the player's eye to see them from outside.
    outside: bool,
    /// Seconds a code mod has had the view on the way.
    lent: f32,
}

/// `share` of the way from `from` to `to`, going round the player's `eye` rather than through the body, and ending
/// behind it: position and view turn the same way about. Between two places at the eye itself there is nothing to go
/// round: straight over then, and the view the short way.
fn leave_view(eye: Vec3, from: Transform, to: Transform, share: f32) -> Transform {
    let wrap = |a: f32| a.sin().atan2(a.cos());
    let (a, b) = (from.translation - eye, to.translation - eye);
    let back = -(to.rotation * Vec3::NEG_Z);
    let angle = |v: Vec3, or: Vec3| {
        let v = if v.xz().length() > 1.0 { v } else { or };
        v.x.atan2(v.z)
    };
    let start = angle(a, back);
    let at_eye = a.xz().length().max(b.xz().length()) < LEAVE_NEAR;
    let turn = if at_eye { 0.0 } else { wrap(angle(b, back) - start) };
    let at = start + turn * share;
    let reach = a.xz().length() * (1.0 - share) + b.xz().length() * share;
    let translation = if at_eye {
        from.translation.lerp(to.translation, share)
    } else {
        eye + Vec3::new(at.sin() * reach, a.y * (1.0 - share) + b.y * share, at.cos() * reach)
    };
    let (yaw, pitch, roll) = from.rotation.to_euler(EulerRot::YXZ);
    let (to_yaw, to_pitch, to_roll) = to.rotation.to_euler(EulerRot::YXZ);
    // The view's turn that goes the same way round as the camera does.
    let turned = turn + wrap(to_yaw - yaw - turn);
    let rotation = Quat::from_euler(EulerRot::YXZ, yaw + turned * share, pitch + (to_pitch - pitch) * share, roll + wrap(to_roll - roll) * share);
    Transform { translation, rotation, scale: to.scale }
}

/// Seconds the lying pose is held at most: the clip is laid over it in about a quarter of one.
const HOLD_MAX: f32 = 1.0;
/// Seconds the lying pose takes to become the get-up clip's.
const BLEND: f32 = 0.45;
/// Seconds the get-up clip's last pose takes to become the body's own.
const HANDOVER: f32 = 0.25;
/// The longest step of that hand-over, so a slow frame does not take it all at once.
const HANDOVER_STEP: f32 = 1.0 / 30.0;

/// The pose the ragdoll lay in, kept on the third-person body while the get-up clip fades in from the standing
/// pose and is turned to lie over it, so that none of that is seen: the view then changes and the body eases over.
struct PoseHold {
    /// The body's bones and where each was drawn as the ragdoll lay.
    bones: Vec<(Entity, GlobalTransform)>,
    /// For each bone, what it was last given here and what it had of its own then.
    given: Vec<Option<(Transform, Transform)>>,
    /// The pelvis and head bones, and where the clip has them (game space) under the hold.
    ends: Option<(Entity, Entity)>,
    got: Option<([f32; 3], [f32; 3])>,
    age: f32,
    /// The clip is laid over: give the bones back.
    release: bool,
    /// Seconds into easing from the lying pose to the clip's.
    blend: Option<f32>,
    /// Seconds the easing takes, and the longest step of it.
    over: f32,
    step: f32,
    /// The feet of a hand-over.
    feet: Option<(Entity, Entity)>,
    /// The first picture has picked the foot to keep.
    picked: bool,
    plant: Option<Plant>,
    /// Bones and the joint below each that the easing may not take under the ground.
    legs: Vec<(Entity, Entity)>,
    /// The turn each bone was on its way through, from how it lay to the clip's ([`turn_toward`]).
    ways: Vec<Option<Quat>>,
}

/// The front foot over a hand-over: it stays on its spot while the player goes where the standing pose has it there.
/// Left where the player was, that pose slid the foot half a metre.
#[derive(Clone, Copy)]
struct Plant {
    foot: Entity,
    /// Where it stays, as drawn.
    at: Vec3,
    /// The player's move over the ground, game units, and what of it has been asked for.
    go: Vec2,
    asked: Vec2,
}

/// The longest such move, game units: the two poses do not stand farther apart.
const PLANT_MAX: f32 = 60.0;

/// The other foot's step over the hand-over: how high it goes (game units, about 10 cm), how far it must have to go
/// to be lifted at all, and from how far the step is a full one.
const STEP_LIFT: f32 = 7.0;
const STEP_MIN: f32 = 6.0;
const STEP_FULL: f32 = 20.0;

/// How high a foot with `travel` to go over the ground is, `share` of the way there.
fn step_lift(travel: f32, share: f32) -> f32 {
    if travel <= STEP_MIN {
        return 0.0;
    }
    STEP_LIFT * (travel / STEP_FULL).min(1.0) * (std::f32::consts::PI * share.clamp(0.0, 1.0)).sin()
}

impl PoseHold {
    fn new(bones: impl Iterator<Item = (Entity, GlobalTransform)>, ends: Option<(Entity, Entity)>) -> Self {
        let bones: Vec<_> = bones.collect();
        Self { given: vec![None; bones.len()], ways: vec![None; bones.len()], bones, ends, got: None, age: 0.0, release: false, blend: None, over: BLEND, step: f32::INFINITY, feet: None, picked: false, plant: None, legs: Vec::new() }
    }

    fn of(root: Entity, rig: &ActorRig, globals: &Query<&GlobalTransform>) -> Self {
        let bone = |name: &str| rig.skel.by_name.get(name).and_then(|&i| rig.nodes.get(i)).copied();
        // The root stays with the character: the bones are held in the world whatever it does.
        let bones = rig.nodes.iter().filter(|&&e| e != root).filter_map(|&e| Some((e, *globals.get(e).ok()?)));
        let legs = ["L", "R"].into_iter().flat_map(|side| [("Thigh", "Calf"), ("Calf", "Foot"), ("Foot", "Toe0")].map(|(over, under)| (format!("Bip01 {side} {over}"), format!("Bip01 {side} {under}"))));
        let legs = legs.filter_map(|(over, under)| bone(&over).zip(bone(&under))).collect();
        Self { legs, ..Self::new(bones, bone("Bip01 Pelvis").zip(bone("Bip01 Head"))) }
    }

    /// Let go of at once: the pose held is the get-up clip's last, eased into what the body does next.
    fn hand_over(self, feet: Option<(Entity, Entity)>) -> Self {
        Self { release: true, over: HANDOVER, step: HANDOVER_STEP, feet, ..self }
    }

    /// Bones nothing has posed since they were held get their own transform back.
    fn give_back(&self, transforms: &mut Query<&mut Transform>) {
        for ((bone, _), given) in self.bones.iter().zip(&self.given) {
            if let (Some((given, own)), Ok(mut t)) = (given, transforms.get_mut(*bone)) {
                if *t == *given {
                    *t = *own;
                }
            }
        }
    }

    /// `dt` seconds on: the share of the clip's pose in what is drawn, 0 as it lay to 1.
    fn pass(&mut self, dt: f32) -> f32 {
        self.age += dt;
        // Given back by degrees: in one picture the knees dropped flat and the arm flew out.
        if self.release || self.age > HOLD_MAX {
            let step = dt.min(self.step);
            self.blend = Some(self.blend.map_or(0.0, |b| b + step));
        }
        self.blend.map_or(0.0, |b| {
            let u = (b / self.over).clamp(0.0, 1.0);
            u * u * (3.0 - 2.0 * u)
        })
    }

    /// Pose the bones so, noting what they had of their own.
    fn give(&mut self, locals: Vec<Option<Transform>>, transforms: &mut Query<&mut Transform>) {
        for (((bone, _), given), local) in self.bones.iter().zip(&mut self.given).zip(locals) {
            if let (Some(local), Ok(mut t)) = (local, transforms.get_mut(*bone)) {
                *given = Some((local, *t));
                *t = local;
            }
        }
    }
}

/// An actor getting up, on its root: the pose its ragdoll lay in becomes its get-up clip's by degrees, as the player's
/// own does ([`PoseHold`]), over the clip's first moments. The clip plays on under it at its own time and length
/// (`knockouts.rs`; a revived player's body on the others' screens: `coop/revive.rs`). In one picture, as before, arms
/// and legs jumped from how they lay to how the clip has them.
#[derive(Component)]
pub(crate) struct GetUpEase {
    hold: PoseHold,
    /// The pictures it has been in.
    pictures: u32,
}

/// The pictures in which a get-up clip comes to be laid over the ragdoll, and how far from it, game units, the clip's
/// pelvis may be after that [engineering choice: over the height of a flight of stairs under a body]. Farther (a
/// script moved it, it was still falling), it is drawn where it is at once and not flown there.
const LAID_IN: u32 = 2;
const EASE_MAX: f32 = 128.0;

impl GetUpEase {
    /// From how the actor is drawn (`globals`: the last picture's), for a get-up clip of `length` seconds.
    pub(crate) fn of(root: Entity, rig: &ActorRig, globals: &Query<&GlobalTransform>, length: f32) -> Self {
        Self::new(PoseHold::of(root, rig, globals), length)
    }

    fn new(hold: PoseHold, length: f32) -> Self {
        Self { hold: PoseHold { release: true, over: BLEND.min(length * 0.5).max(1e-3), ..hold }, pictures: 0 }
    }

    /// Where the clip has the pelvis and the head (world space), once seen: the bones themselves are drawn as they lay.
    pub(crate) fn clip_ends(&self) -> Option<(Vec3, Vec3)> {
        self.hold.got.map(|(pelvis, head)| (space::to_bevy(pelvis), space::to_bevy(head)))
    }
}

/// An actor getting up: whether its clip still plays, and whether it is limp again (dead, or held by a mod's rig).
type GettingUp = (Entity, &'static mut GetUpEase, Has<crate::locomotion::Dying>, Has<Corpse>, Has<crate::codemod_rig::RigDown>);

/// After the actors are posed: ease those getting up ([`GetUpEase`]).
pub(crate) fn ease_get_ups(
    time: Res<Time>,
    mut commands: Commands,
    mut rising: Query<GettingUp>,
    parents: Query<&ChildOf>,
    mut set: ParamSet<(TransformHelper, Query<&mut Transform>)>,
) {
    for (e, mut ease, gets_up, corpse, in_rig) in &mut rising {
        let limp = corpse || in_rig;
        ease.pictures += 1;
        let laid = ease.pictures > LAID_IN;
        let hold = &mut ease.hold;
        // Down again, its ragdoll has the bones, from how they are drawn.
        if !limp {
            hold.give_back(&mut set.p1());
        }
        let share = hold.pass(time.delta_secs());
        if limp || !gets_up || share >= 1.0 {
            commands.entity(e).remove::<GetUpEase>();
            continue;
        }
        let helper = set.p0();
        let world = |e| helper.compute_global_transform(e).ok();
        let at = |e| world(e).map(|g| space::to_game(g.translation()));
        hold.got = hold.ends.and_then(|(pelvis, head)| Some((at(pelvis)?, at(head)?)));
        let lay = hold.ends.and_then(|(pelvis, _)| hold.bones.iter().find(|(bone, _)| *bone == pelvis)).map(|(_, g)| g.translation());
        let off = hold.got.zip(lay).map_or(0.0, |((pelvis, _), lay)| space::to_bevy(pelvis).distance(lay));
        if laid && off > EASE_MAX {
            commands.entity(e).remove::<GetUpEase>();
            continue;
        }
        let (locals, _) = eased_pose(hold, share, &parents, world);
        hold.give(locals, &mut set.p1());
    }
}

/// After the body is posed: hold it as it lay, noting where the clip would have it.
fn hold_pose(
    time: Res<Time>,
    mut kd: ResMut<PlayerKnockdown>,
    (idles, body): (Option<Res<crate::idles::PlayerIdles>>, Option<Res<PlayerBody>>),
    (parents, drawn): (Query<&ChildOf>, Query<&GlobalTransform>),
    (mut player, mut phys): (Option<ResMut<Player>>, Option<ResMut<PhysState>>),
    mut set: ParamSet<(TransformHelper, Query<&mut Transform>)>,
) {
    if crate::joint_trace::enabled() && (kd.clip.is_some() || kd.hold.is_some()) {
        // Which idles show at which weight, and where the hold stands, beside the joint trace's pictures.
        let shown: Vec<(u32, f32)> = idles.as_deref().map_or_else(Vec::new, |i| i.third.shown().map(|(p, w)| (p.idle, w)).collect());
        let hold = kd.hold.as_ref().map(|h| (h.age, h.release, h.blend, h.plant.map(|p| (p.go, p.asked))));
        info!("knockdown-trace at={:.3} clip={:?} idles={shown:?} hold(age, release, blend, plant)={hold:?}", time.elapsed_secs_f64(), kd.clip);
    }
    // The get-up clip has stopped showing: ease from its last picture (the propagated transforms are still that
    // frame's), or the standing pose, and the turn to it, arrive all at once.
    if kd.hold.is_none() && kd.clip.is_some() && !in_full(idles.as_deref(), kd.clip) {
        kd.clip = None;
        kd.hold = body.as_deref().and_then(PlayerBody::third_rig).map(|(root, rig)| {
            let foot = |name: &str| rig.skel.by_name.get(name).and_then(|&i| rig.nodes.get(i)).copied();
            PoseHold::of(root, &rig, &drawn).hand_over(foot("Bip01 L Foot").zip(foot("Bip01 R Foot")))
        });
    }
    let Some(hold) = kd.hold.as_mut() else { return };
    hold.give_back(&mut set.p1());
    let share = hold.pass(time.delta_secs());
    if share >= 1.0 && hold.plant.is_none_or(|p| p.asked == p.go) {
        kd.hold = None;
        return;
    }
    let helper = set.p0();
    let at = |e| helper.compute_global_transform(e).ok().map(|g| space::to_game(g.translation()));
    hold.got = hold.ends.and_then(|(pelvis, head)| Some((at(pelvis)?, at(head)?)));
    let world = |e| helper.compute_global_transform(e).ok();
    let held: HashMap<Entity, GlobalTransform> = hold.bones.iter().copied().collect();
    // The front foot of the hand-over, picked while the standing pose is still where the player is.
    if let (Some((left, right)), Some(player), false) = (hold.feet, player.as_deref(), hold.picked) {
        hold.picked = true;
        let ahead = Vec2::new(player.heading.sin(), player.heading.cos());
        let along = |e: &Entity| held.get(e).map(|g| Vec2::from_slice(&space::to_game(g.translation())).dot(ahead));
        let foot = if along(&left) >= along(&right) { left } else { right };
        if let (Some(at), Some(standing)) = (held.get(&foot).map(GlobalTransform::translation), world(foot)) {
            let go = Vec2::from_slice(&space::to_game(at - standing.translation()));
            if go.length() <= PLANT_MAX {
                hold.plant = Some(Plant { foot, at, go, asked: Vec2::ZERO });
            }
        }
    }
    let (mut locals, drawn) = eased_pose(hold, share, &parents, world);
    // The foot with ground to cover steps there: dragged along it, it ploughed most of a metre.
    if let Some((left, right)) = hold.feet {
        let travel = |foot: Entity| match (held.get(&foot), world(foot)) {
            (Some(was), Some(to)) => ((to.translation() - was.translation()) * Vec3::new(1.0, 0.0, 1.0)).length(),
            _ => 0.0,
        };
        let kept = hold.plant.map(|p| p.foot);
        let stepping = [left, right].into_iter().filter(|&f| Some(f) != kept).map(|f| (f, travel(f))).max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((foot, far)) = stepping {
            let lift = step_lift(far, share);
            if lift > 0.0 {
                let ahead = player.as_deref().map_or(Vec3::Z, |p| space::to_bevy([p.heading.sin(), p.heading.cos(), 0.0]));
                raise_foot(foot, Vec3::Y * lift, ahead, &parents, &drawn, &hold.bones, &mut locals);
            }
        }
    }
    // The foot goes back on its spot: everything moves with it, which the topmost bones carry.
    if let Some(plant) = hold.plant {
        if let Some(now) = drawn.get(&plant.foot) {
            let back = (plant.at - now.translation()) * Vec3::new(1.0, 0.0, 1.0);
            for (i, &(bone, _)) in hold.bones.iter().enumerate() {
                let Ok(parent) = parents.get(bone).map(ChildOf::parent) else { continue };
                let (false, Some(over), Some(now)) = (drawn.contains_key(&parent), world(parent), drawn.get(&bone)) else { continue };
                let moved = GlobalTransform::from(Transform { translation: now.translation() + back, ..now.compute_transform() });
                locals[i] = Some(moved.reparented_to(&over));
            }
        }
    }
    // The player goes there by degrees, a picture ahead: the move shows with the next one.
    if let (Some(plant), Some(player)) = (hold.plant.as_mut(), player.as_deref_mut()) {
        let u = ((hold.blend.map_or(0.0, |b| b + time.delta_secs().min(hold.step))) / hold.over).clamp(0.0, 1.0);
        let asked = if u >= 1.0 { plant.go } else { plant.go * (u * u * (3.0 - 2.0 * u)) };
        let step = asked - plant.asked;
        plant.asked = asked;
        match phys.as_deref_mut() {
            Some(p) => {
                let from = p.player.as_ref().map_or(player.feet, |c| c.feet);
                let to = [from[0] + step.x, from[1] + step.y, from[2]];
                if !move_on_support(p, player, to) {
                    // No ground or no room there: the player stays, and the foot slides that much instead.
                    plant.at -= space::to_bevy([step.x, step.y, 0.0]);
                }
            }
            None => player.feet = [player.feet[0] + step.x, player.feet[1] + step.y, player.feet[2]],
        }
    }
    hold.give(locals, &mut set.p1());
}

/// The pose `share` of the way from how the bones of `hold` were drawn as it lay to what the clip has now (`world`: a
/// bone's place as the clip has it): each bone's local transform, in the order of [`PoseHold::bones`], and where each
/// is drawn. Each bone turns from how it lay in the world to the clip's, the way that is short as it begins. Bone by bone
/// of its parent's, two poses holding a turn in different bones met half way with the body standing up.
fn eased_pose(hold: &mut PoseHold, share: f32, parents: &Query<&ChildOf>, world: impl Fn(Entity) -> Option<GlobalTransform>) -> (Vec<Option<Transform>>, HashMap<Entity, GlobalTransform>) {
    let held: HashMap<Entity, GlobalTransform> = hold.bones.iter().copied().collect();
    // The pelvis and the bones above it carry the body's place; the others keep their joints' places.
    let mut carries = Vec::new();
    let mut above = hold.ends.map(|(pelvis, _)| pelvis);
    while let Some(bone) = above {
        carries.push(bone);
        above = parents.get(bone).ok().map(ChildOf::parent);
    }
    let mut order: Vec<usize> = (0..hold.bones.len()).collect();
    order.sort_by_cached_key(|&i| parents.iter_ancestors(hold.bones[i].0).count());
    let mut drawn: HashMap<Entity, GlobalTransform> = HashMap::new();
    let mut locals: Vec<Option<Transform>> = vec![None; hold.bones.len()];
    for i in order {
        let (bone, was) = hold.bones[i];
        let Ok(parent) = parents.get(bone).map(ChildOf::parent) else { continue };
        let (Some(clip), Some(clip_over)) = (world(bone), world(parent)) else { continue };
        let over = drawn.get(&parent).copied().unwrap_or(clip_over);
        let was_over = held.get(&parent).copied().unwrap_or(clip_over);
        let ((was_scale, was_turn, was_at), (scale, turn, at)) = (was.to_scale_rotation_translation(), clip.to_scale_rotation_translation());
        let place = if carries.contains(&bone) {
            was_at.lerp(at, share)
        } else {
            over.transform_point(was.reparented_to(&was_over).translation.lerp(clip.reparented_to(&clip_over).translation, share))
        };
        let mut shown = Transform { translation: place, rotation: turn_toward(&mut hold.ways[i], was_turn, turn, share), scale: was_scale.lerp(scale, share) };
        // Turned the short way from how it lay to the clip's, a leg can pass through the ground, where neither pose
        // has it: a shin sank 14 cm on the way up.
        if let Some(&(_, under)) = hold.legs.iter().find(|(leg, _)| *leg == bone) {
            if let (Some(lay), Some(to)) = (held.get(&under), world(under)) {
                let joint = lay.reparented_to(&was).translation.lerp(to.reparented_to(&clip).translation, share);
                if let Some(swing) = keep_up(place, shown.transform_point(joint), lay.translation().y.min(to.translation().y)) {
                    shown.rotation = swing * shown.rotation;
                }
            }
        }
        let now = GlobalTransform::from(shown);
        let local = now.reparented_to(&over);
        // Under a bone scaled away nothing has a place.
        if !(local.translation.is_finite() && local.rotation.is_finite() && local.scale.is_finite()) {
            continue;
        }
        locals[i] = Some(local);
        drawn.insert(bone, now);
    }
    (locals, drawn)
}

/// `share` of the turn from `was` to `to`: the short way the first time, and that way round from then on (`way`: the
/// whole turn, last time). `to` moves as the clip plays: with the short way taken anew each time, a bone lying nearly
/// opposite to it changed sides on the way, and a hand crossed half its circle in one picture.
fn turn_toward(way: &mut Option<Quat>, was: Quat, to: Quat, share: f32) -> Quat {
    let turn = (to * was.inverse()).normalize();
    let turn = if way.map_or(turn.w, |last| turn.dot(last)) < 0.0 { -turn } else { turn };
    *way = Some(turn);
    let about = Vec3::new(turn.x, turn.y, turn.z);
    let sine = about.length();
    if sine < 1e-4 {
        return was.slerp(to, share);
    }
    (Quat::from_axis_angle(about / sine, 2.0 * sine.atan2(turn.w) * share) * was).normalize()
}

/// The turn of a bone at `at` that brings the joint below it, at `under`, up to the height `floor` (Bevy's y), the
/// way it points over the ground unchanged. None if it is that high already.
fn keep_up(at: Vec3, under: Vec3, floor: f32) -> Option<Quat> {
    let along = under - at;
    let level = Vec3::new(along.x, 0.0, along.z);
    let (length, out) = (along.length(), level.length());
    if under.y >= floor || out < 1e-3 {
        return None;
    }
    let up = (floor - at.y).min(length);
    let wanted = level / out * (length * length - up * up).max(0.0).sqrt() + Vec3::Y * up;
    Some(Quat::from_rotation_arc(along / length, wanted / length))
}

/// Bend the leg that ends in `foot` so that it is `lift` higher than drawn, the foot turned as it was. A straight
/// leg bends its knee towards `ahead`.
fn raise_foot(foot: Entity, lift: Vec3, ahead: Vec3, parents: &Query<&ChildOf>, drawn: &HashMap<Entity, GlobalTransform>, bones: &[(Entity, GlobalTransform)], locals: &mut [Option<Transform>]) {
    let above = |e: Entity| parents.get(e).ok().map(ChildOf::parent);
    let Some(calf) = above(foot) else { return };
    let Some(thigh) = above(calf) else { return };
    let (Some(h), Some(k), Some(a), Some(hips)) = (drawn.get(&thigh), drawn.get(&calf), drawn.get(&foot), above(thigh).and_then(|e| drawn.get(&e))) else { return };
    let (leg, bend) = crate::foot_ik::two_bone(h.translation(), k.translation(), a.translation(), a.translation() + lift, ahead);
    let thigh_turn = leg * h.rotation();
    let calf_turn = leg * bend * k.rotation();
    for (bone, turn) in [(thigh, hips.rotation().inverse() * thigh_turn), (calf, thigh_turn.inverse() * calf_turn), (foot, calf_turn.inverse() * a.rotation())] {
        if let Some(local) = bones.iter().position(|(e, _)| *e == bone).and_then(|i| locals.get_mut(i)).and_then(Option::as_mut) {
            local.rotation = turn.normalize();
        }
    }
}

/// Room kept past the head bone to a wall, over [`crate::death_cam::WALL_MARGIN`] (game units).
const HEAD_ROOM: f32 = 8.0;
/// The head nearer over the hips than this points nowhere to speak of.
const HEAD_OUT: f32 = 6.0;
/// The furthest the rising body is moved off a wall.
const OFF_WALL_MOST: f32 = 50.0;

/// The get-up clip bends the body well past the character's own collision, so a rider thrown against a wall rose
/// with head and shoulder inside it: the body as drawn is moved off the wall while that lasts, and eased back.
struct OffWall {
    root: Entity,
    pelvis: Entity,
    head: Entity,
    shift: Vec3,
    /// What the root was last given here and what it had of its own then.
    given: Option<(Transform, Transform)>,
}

/// The level move that brings a head at `head`, bent out from the hips at `hips`, clear of a wall between them.
/// `reach` gives how far along a line from over the hips is free.
fn off_wall(hips: Vec3, head: Vec3, reach: impl FnOnce(Vec3, Vec3) -> Vec3) -> Vec3 {
    let from = Vec3::new(hips.x, head.y, hips.z);
    let out = head - from;
    let len = out.length();
    if len < HEAD_OUT {
        return Vec3::ZERO;
    }
    let want = from + out / len * (len + HEAD_ROOM);
    let back = reach(from, want) - want;
    Vec3::new(back.x, 0.0, back.z).clamp_length_max(OFF_WALL_MOST)
}

/// After the get-up is posed: keep the head out of walls. Quick to move off, slow to come back, so no step shows.
fn keep_head_out(time: Res<Time>, mut kd: ResMut<PlayerKnockdown>, mut phys: ResMut<PhysState>, mut set: ParamSet<(TransformHelper, Query<&mut Transform>)>) {
    let kd = &mut *kd;
    let Some(off) = kd.off_wall.as_mut() else { return };
    let mut transforms = set.p1();
    if let (Some((given, own)), Ok(mut t)) = (off.given.take(), transforms.get_mut(off.root)) {
        if *t == given {
            *t = own;
        }
    }
    // Knocked down again: the ragdoll has the body.
    if kd.down.as_ref().is_some_and(|d| matches!(d.phase, Phase::Lying)) && kd.hold.is_none() {
        kd.off_wall = None;
        return;
    }
    // Still held as it lay.
    if kd.hold.as_ref().is_some_and(|h| h.blend.is_none()) {
        return;
    }
    let rising = kd.down.as_ref().is_some_and(|d| matches!(d.phase, Phase::Rising { .. }));
    let helper = set.p0();
    let at = |e| helper.compute_global_transform(e).ok().map(|g| g.translation());
    let want = match (rising, at(off.pelvis), at(off.head)) {
        (true, Some(hips), Some(head)) => off_wall(hips, head, |from, to| crate::death_cam::clear(&mut phys, from, to)),
        _ => Vec3::ZERO,
    };
    let tau = if want.length_squared() > off.shift.length_squared() { 0.08 } else { 0.25 };
    off.shift += (want - off.shift) * (1.0 - (-time.delta_secs() / tau).exp());
    if !rising && off.shift.length() < 0.1 {
        kd.off_wall = None;
        return;
    }
    let mut transforms = set.p1();
    if let Ok(mut t) = transforms.get_mut(off.root) {
        let own = *t;
        t.translation += off.shift;
        off.given = Some((*t, own));
    }
}

impl PlayerKnockdown {
    /// The ragdoll has the bones from now on, from how they are drawn. What keeps the head out of a wall lets go
    /// itself ([`keep_head_out`]).
    fn cancel_rise(&mut self) {
        self.clip = None;
        self.hold = None;
        self.relaid = false;
        self.leaving = None;
        self.fell_from_view = None;
    }

    /// A new knockdown: a get-up under way ends (whether one did), and the fall starts afresh. One
    /// that still lies goes on. Without careful falls the get-up plays on, as in the plain game.
    fn fall_again(&mut self, careful: bool) -> bool {
        if !careful {
            return false;
        }
        let rising = self.down.as_ref().is_some_and(|d| matches!(d.phase, Phase::Rising { .. }));
        // What was on the screen: by now the third-person camera has its own place again.
        let view = self.down.as_ref().filter(|_| rising).and_then(|d| match d.chase {
            Some((_, last)) => last,
            None => d.rising_view(self.hold.is_some()),
        });
        if rising {
            self.down = None;
        }
        if self.down.is_none() {
            self.cancel_rise();
            self.fell_from_view = view;
        }
        rising
    }

    /// Whether a hand-over is moving the player under a foot that stays where it is.
    pub(crate) fn planting(&self) -> bool {
        self.hold.as_ref().is_some_and(|h| h.plant.is_some())
    }

    /// Whether the get-up has turned and moved the player since last asked: the third-person body counts that as
    /// being put there, else it played a standing turn and step over the clip.
    pub(crate) fn take_relaid(&mut self) -> bool {
        std::mem::take(&mut self.relaid)
    }

    /// Revived in co-op, the body still lies: about to get up (`coop.rs`; the others'
    /// copies of this player wait for it, `coop/revive.rs`).
    pub fn revive_lying(&self) -> bool {
        self.revived || self.reviving || self.down.as_ref().is_some_and(|d| d.revive && matches!(d.phase, Phase::Lying))
    }

    /// The body lies, about to get up: knocked down and not yet rising. Co-op tells the
    /// others (`flag::LYING`), whose copies of this player get up when it does
    /// (`coop/revive.rs`).
    pub fn lying(&self) -> bool {
        self.revive_lying() || self.down.as_ref().is_some_and(|d| matches!(d.phase, Phase::Lying))
    }

    /// The side the body was seen lying on, and gets up from: for the others' copies of it
    /// (`PlayerState::face_up`).
    pub(crate) fn face_up(&self) -> Option<bool> {
        self.down.as_ref().and_then(|d| d.face_up)
    }

    /// Whether a code mod asked for the view of the player's knockdowns.
    pub(crate) fn lends_view(&self) -> bool {
        self.lends_view
    }

    /// A code mod's camera layer has placed the camera at `t` this frame (`placed`) and asked to keep it there: true if
    /// it does, in a knockdown that has no moving camera of its own. The engine's views then go on from there, so
    /// nothing jumps when the mod lets go. `eye` is the player's own.
    fn lend(&mut self, placed: bool, t: &Transform, eye: Option<Vec3>, dt: f32) -> bool {
        if !placed || !self.lends_view {
            return false;
        }
        if let Some(d) = self.down.as_mut() {
            if d.revive || d.crash_cam.is_some() {
                return false;
            }
            if let Some((_, last)) = d.chase.as_mut() {
                *last = Some(*t);
            }
            (d.held, d.view, d.lent) = (Some(*t), Some(*t), true);
            return true;
        }
        let (Some(mut leave), Some(eye)) = (self.leaving, eye) else { return false };
        leave.lent += dt;
        (leave.from, leave.age) = (*t, 0.0);
        leave.outside = t.translation.distance(eye) > LEAVE_NEAR;
        self.leaving = (leave.lent < LEND_MAX).then_some(leave);
        true
    }

    /// The body lies as a ragdoll: `player_body.rs` leaves it alone.
    pub fn ragdolled(&self) -> bool {
        self.down.as_ref().is_some_and(|d| matches!(d.phase, Phase::Lying) && d.body.is_some())
    }

    /// A player lying as the ragdoll `rig` under `root`, for other modules' tests.
    #[cfg(test)]
    pub(crate) fn lying_for_test(root: Entity, rig: ActorRig) -> PlayerKnockdown {
        let mut kd = tests::down(None, true, Phase::Lying);
        if let Some(down) = kd.down.as_mut() {
            down.body = Some((root, rig));
        }
        kd
    }

    /// The car the player was thrown out of, until the body has got well away from it.
    pub fn leaving_car(&self) -> Option<Entity> {
        self.down.as_ref().filter(|d| !d.off_car).and_then(|d| d.own_car)
    }

    /// The player is knocked down and this has the camera.
    pub fn active(&self) -> bool {
        self.down.is_some()
    }

    /// Whether the camera views the player from outside during this knockdown (fall, lie
    /// and get-up: solo, co-op duel loser, co-op revive and bike crash). The controls held
    /// while the player is down (`ScriptState::locks` → `ControlLocks::ALL`) force
    /// `PlayerControl::pov` to `Pov::First` every frame, so `player_body.rs` asks this
    /// too: the body is seen from outside, never with the first-person arms drawn over it
    /// (#7449).
    pub fn camera_outside(&self) -> bool {
        self.down.as_ref().is_some_and(|d| d.outside_view) || self.leaving.is_some_and(|l| l.outside)
    }

    /// The player is up and the camera is on its way back to their view.
    pub(crate) fn coming_back(&self) -> bool {
        self.leaving.is_some()
    }

    /// Whether the first-person rig (arms and weapon) must stay hidden for this knockdown,
    /// from the fall through lying and getting up until the player stands again.
    pub fn hides_first_person(&self) -> bool {
        self.down.as_ref().is_some_and(|d| d.modded || d.outside_view) || self.leaving.is_some_and(|l| l.outside)
    }

    /// Whether the camera shows the player from outside this frame: the player's own view
    /// (`PlayerControl::third_person_view`) or an active knockdown's outside view
    /// ([`Self::camera_outside`]).
    pub fn third_person_view(&self, control: &PlayerControl) -> bool {
        control.third_person_view() || self.camera_outside()
    }

    /// Log hiding / showing the first-person rig once per knockdown transition.
    fn sync_first_rig_log(&mut self, dead: bool) {
        let hide = self.hides_first_person();
        if hide != self.first_rig_hidden {
            self.first_rig_hidden = hide;
            if hide {
                info!("player knockdown: first-person rig hidden");
            } else if !dead {
                info!("player knockdown: first-person rig shown");
            }
        }
    }

    pub(crate) fn take_crash_pose(&mut self) -> Option<(RidePose, Entity)> {
        self.crash_pose.take()
    }
}

struct Down {
    /// The player's feet as they were thrown from a ride: where they get up if the body
    /// ends up in the air. `None` for any other knockdown.
    fell_from_ride: Option<[f32; 3]>,
    /// The physics body of what threw them: they do not get up standing on it.
    ridden: Option<u32>,
    /// The view was first person when the player fell.
    was_first: bool,
    /// The view was from outside when the player fell: the third-person view comes back
    /// once the player is up (the controls held while down put it in first person).
    outside: bool,
    /// The camera views the player from outside throughout this knockdown (any knockdown
    /// with a body/ragdoll, a co-op revive, or one started in third person).
    outside_view: bool,
    /// Code mods run in this game: the smooth get-up and its camera, the clear spot to
    /// stand on, and no first-person arms while down. Off, the get-up is the game's own.
    modded: bool,
    /// The third-person rig's root and the rig, when its ragdoll took it.
    body: Option<(Entity, ActorRig)>,
    phase: Phase,
    /// Real seconds since the fall.
    real: f32,
    /// The camera as it was when the player fell: it stays there while the body lies.
    held: Option<Transform>,
    /// The last view of the body lying: it stays through the get-up until the clip is laid over.
    view: Option<Transform>,
    /// A co-op revive: the camera follows the body from this side (game space, flat,
    /// unit), and its last place.
    chase: Option<(Vec2, Option<Transform>)>,
    /// Bike crash only: third-person follow camera tracking the ragdoll pelvis while
    /// lying/sliding; hands back to the knockdown's get-up view on [`Phase::Rising`].
    crash_cam: Option<CrashCamera>,
    /// Thrown out of a car, the body has got well away from it: see [`leave_own_car`].
    off_car: bool,
    /// The car they were thrown out of; not a bike.
    own_car: Option<Entity>,
    /// The side the body was seen lying on.
    face_up: Option<bool>,
    /// A co-op revive's knockdown.
    revive: bool,
    /// Bike crash: hold the knockdown timer until friction stops the sliding body.
    slide_hold: bool,
    /// Game seconds spent in the bike-crash flight/slide.
    slide_time: f32,
    /// A code mod has had the view: it stays where that left it until the player is up.
    lent: bool,
}

impl Down {
    /// The view that stays while the player gets up, before the third-person camera has it: of the body lying while the
    /// pose is `holding`, and a code mod's last one throughout.
    fn rising_view(&self, holding: bool) -> Option<Transform> {
        self.view.filter(|_| holding || self.lent)
    }

    /// Give the player the view they had before the fall.
    fn view_back(&self, control: &mut PlayerControl) {
        if self.was_first {
            control.pov = Pov::First;
        } else if self.outside {
            control.pov = Pov::Third;
        }
    }
}

/// Whether the camera goes along with the lying body: in a co-op revive, and in any fall with Experimental ragdolls
/// on. A crash has a camera of its own.
fn follow_body(revive: bool, experimental: bool, crash: bool) -> bool {
    revive || (experimental && !crash)
}

enum Phase {
    Lying,
    /// The get-up idle is asked for: the ragdoll's pelvis and head (game space), whether
    /// the clip's first pose was laid over them, when it began (real seconds), and the
    /// idle once it is seen playing.
    Rising { idle: Option<FormId>, lay: Option<([f32; 3], [f32; 3])>, aligned: bool, frames: u32, since: f32, seen: bool },
}

pub struct PlayerKnockdownPlugin;

impl Plugin for PlayerKnockdownPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PlayerKnockdown>()
            .add_systems(
                Update,
                watch
                    .before(nvf_play::player::BodySet)
                    .after(crate::death_cam::watch)
                    .after(nvf_play::control::enforce_locks),
            )
            .add_systems(Update, follow.after(crate::ragdoll::pose).after(nvf_play::control::place_camera).run_if(resource_exists::<PhysState>))
            .add_systems(PostUpdate, cut_to_crash_camera.before(nvf_play::view_ease::ViewEaseSet))
            .add_systems(PostUpdate, (hold_pose, keep_head_out.run_if(resource_exists::<PhysState>)).chain().before(TransformSystems::Propagate))
            .add_systems(Last, report);
    }
}

/// A bone's world position (Bevy space) by name, from the propagated transforms.
fn bone_at(rig: &ActorRig, globals: &Query<&GlobalTransform>, name: &str) -> Option<Vec3> {
    let &i = rig.skel.by_name.get(name)?;
    globals.get(*rig.nodes.get(i)?).ok().map(|g| g.translation())
}

/// The pelvis and the head, game space.
fn pelvis_head(rig: &ActorRig, globals: &Query<&GlobalTransform>) -> Option<([f32; 3], [f32; 3])> {
    Some((space::to_game(bone_at(rig, globals, "Bip01 Pelvis")?), space::to_game(bone_at(rig, globals, "Bip01 Head")?)))
}

/// Whether the body lies face up (`knockouts.rs`'s rule): its front, (left upper arm −
/// right upper arm) × (head − pelvis) in game space, points up.
fn face_up(rig: &ActorRig, globals: &Query<&GlobalTransform>) -> Option<bool> {
    let g = |n: &str| bone_at(rig, globals, n).map(|p| Vec3::from(space::to_game(p)));
    let (l, r) = (g("Bip01 L UpperArm")?, g("Bip01 R UpperArm")?);
    let (p, h) = (g("Bip01 Pelvis")?, g("Bip01 Head")?);
    Some((l - r).cross(h - p).z > 0.0)
}

/// How much of a get-up clip is left once the body stands (GetUpFaceUp, 2 s: the hips are
/// full height at about 1.65 s, then the arms rise and the feet move apart) [observed: the
/// joint trace of a laptop film, 2026-12-23].
const GETUP_TAIL: f32 = 0.35;

/// Whether a get-up clip `length` seconds long, `time` seconds in, has the body standing.
fn stood(time: f32, length: f32) -> bool {
    length > GETUP_TAIL && time >= length - GETUP_TAIL
}

/// Whether `idle` plays on the player's third-person body and shows in full: faded in, so
/// the bones hold its own pose, not a mix with what the body showed before.
fn in_full(idles: Option<&crate::idles::PlayerIdles>, idle: Option<FormId>) -> bool {
    shown_in_full(idles.and_then(|i| i.third.playing()).map(|p| (p.idle, p.group, p.play.weight())), idle)
}

/// [`in_full`] over what the body plays: (IDLE record, script group, weight).
fn shown_in_full(playing: Option<(u32, Option<u16>, f32)>, idle: Option<FormId>) -> bool {
    matches!((playing, idle), (Some((id, None, weight)), Some(idle)) if id == idle.0 && weight >= 1.0)
}

/// How the character is to stand so that a pose whose pelvis and head are `got` lies
/// with them on `want` (game space): the new heading (compass, radians) and feet. The
/// pose turns with the character about its feet; heights are left alone.
pub fn lay_over(feet: [f32; 3], heading: f32, got: ([f32; 3], [f32; 3]), want: ([f32; 3], [f32; 3])) -> Option<(f32, [f32; 3])> {
    let flat = |a: [f32; 3], b: [f32; 3]| Vec2::new(b[0] - a[0], b[1] - a[1]);
    let (g, w) = (flat(got.0, got.1), flat(want.0, want.1));
    if g.length() < 1.0 || w.length() < 1.0 {
        return None;
    }
    // Counter-clockwise from above (game z up); a compass heading turns the other way.
    let angle = g.angle_to(w);
    let rel = Vec2::new(got.0[0] - feet[0], got.0[1] - feet[1]);
    let moved = Vec2::from_angle(angle).rotate(rel);
    let shift = Vec2::new(want.0[0] - feet[0], want.0[1] - feet[1]) - moved;
    Some(((heading - angle).rem_euclid(std::f32::consts::TAU), [feet[0] + shift.x, feet[1] + shift.y, feet[2]]))
}

/// How far out from a body lying where there is no room the player looks for somewhere to
/// get up [design].
const UP_SPOTS_OUT: [f32; 5] = [35.0, 70.0, 105.0, 150.0, 210.0];

/// The places round `feet` to try, nearest first: back toward `from`, where the body was
/// thrown from (so never past what it hit), or all round when it was not thrown.
fn up_spots(feet: [f32; 3], from: Option<[f32; 3]>) -> Vec<[f32; 3]> {
    let back = from.map(|f| Vec2::new(f[0] - feet[0], f[1] - feet[1])).filter(|b| b.length() > 1.0);
    let turns: &[f32] = match back {
        Some(_) => &[0.0, 30.0, -30.0, 60.0, -60.0],
        None => &[0.0, 45.0, -45.0, 90.0, -90.0, 135.0, -135.0, 180.0],
    };
    let way = back.map_or(Vec2::X, Vec2::normalize);
    UP_SPOTS_OUT
        .iter()
        .flat_map(|&out| {
            turns.iter().map(move |&turn| {
                let at = Vec2::from_angle(turn.to_radians()).rotate(way) * out;
                [feet[0] + at.x, feet[1] + at.y, feet[2]]
            })
        })
        .collect()
}

/// Put the player at `to` if they can stand there, on the very ground that was found: no higher or lower than a step,
/// or than a slope of 45 degrees over that way. Looked for again from higher and farther, it could be another storey's.
fn move_on_support(p: &mut PhysState, player: &mut Player, to: [f32; 3]) -> bool {
    let Some(c) = p.player.as_ref() else { return false };
    let Ok(spot) = p.world.character_spot(c, to) else { return false };
    let way = (to[0] - c.feet[0]).hypot(to[1] - c.feet[1]);
    if (spot[2] - c.feet[2]).abs() > c.params.step_height.max(way) {
        return false;
    }
    nvf_play::codemod_p2d::place_dismounted_player(p, player, spot);
    true
}

/// Whether the player's shape has somewhere to stand at `feet`. Nothing to stand on there
/// counts as room: there is no saying, so the player is left where they are.
fn has_room(p: &mut PhysState, feet: [f32; 3]) -> bool {
    let Some(c) = p.player.as_ref() else { return true };
    !matches!(p.world.character_spot(c, feet), Err(fnv_phys::SpotRefused::NoRoom))
}

/// Whether somebody with their feet at `feet` would stand on `ridden`, or with a foot on it.
fn stands_on(p: &mut PhysState, feet: [f32; 3], ridden: Option<u32>) -> bool {
    const FOOT: f32 = 15.0;
    ridden.is_some_and(|id| {
        [[0.0, 0.0], [FOOT, 0.0], [-FOOT, 0.0], [0.0, FOOT], [0.0, -FOOT]].into_iter().any(|[x, y]| {
            p.ground_below([feet[0] + x, feet[1] + y, feet[2]], 60.0, 60.0)
                .is_some_and(|h| matches!(h.owner, fnv_phys::Owner::Ref { form_id, .. } if form_id == id))
        })
    })
}

/// The player, just put down under the body, moved to where there is room to stand if
/// what the body lies in leaves none (a truck's grille, a wall), and off the bike or car
/// that threw them (`ridden`). How far, along the ground.
fn stand_clear(p: &mut PhysState, player: &mut Player, from: Option<[f32; 3]>, ridden: Option<u32>) -> Option<Vec2> {
    let feet = player.feet;
    let on_it = stands_on(p, feet, ridden);
    if !on_it && has_room(p, feet) {
        return None;
    }
    // Back the way they came is over the thing itself: all round then.
    let from = from.filter(|_| !on_it);
    let chest = |at: [f32; 3]| Vec3::new(at[0], at[1], at[2] + 40.0);
    for at in up_spots(feet, from) {
        let Ok(spot) = p.world.character_spot(p.player.as_ref()?, at) else { continue };
        if stands_on(p, spot, ridden) {
            continue;
        }
        // Not thrown, so no side is known to be this one: never through a wall.
        if from.is_none() {
            let to = chest(spot) - chest(feet);
            let exclude = ridden.map(fnv_phys::Key::Ref).into_iter().collect();
            let filter = fnv_phys::Filter { no_actors: true, exclude, ..Default::default() };
            if p.world.queries().ray(chest(feet).to_array(), to.to_array(), to.length(), &filter).is_some() {
                continue;
            }
        }
        nvf_play::codemod_p2d::place_dismounted_player(p, player, spot);
        let moved = Vec2::new(spot[0] - feet[0], spot[1] - feet[1]);
        info!("player knockdown: no room where the body lay: up {:.0} units from it", moved.length());
        return Some(moved);
    }
    warn!("player knockdown: no room to get up at or near ({:.0}, {:.0}, {:.0})", feet[0], feet[1], feet[2]);
    None
}

/// Tell the other players' games how this player's body is thrown as it falls, whatever
/// threw it: their copies of it get only its lying from the player's state, and dropped
/// where they stood. Not when what threw it told them already. The body itself stays each
/// game's own.
fn tell_throw(tables: &mut Tables, shove: Option<[f32; 3]>) {
    let told = std::mem::take(&mut tables.own_throw_told);
    let Some(velocity) = shove.filter(|v| !told && Vec3::from(*v).is_finite() && Vec3::from(*v).length() >= 1.0) else { return };
    let to = if tables.host { game::EVERYONE } else { 0 };
    tables.send(to, game::VEHICLE_SEATS, SeatMsg::Shove { actor: FormId::PLAYER_REF.0, velocity }.encode());
}

/// What the player's body plays, what it rides, and what the other players' games are told.
type ShownRiddenTold<'w> = (Option<Res<'w, crate::idles::PlayerIdles>>, Option<ResMut<'w, RideToggle>>, Option<ResMut<'w, Tables>>, Option<Res<'w, nvf_play::codemod_p2d::Phase2dBridge>>);

/// Start, carry on and end the player's knockdown.
#[allow(clippy::too_many_arguments)]
pub(crate) fn watch(
    mut commands: Commands,
    (real, time): (Res<Time<Real>>, Res<Time>),
    mut script: Option<ResMut<ScriptState>>,
    mut control: ResMut<PlayerControl>,
    body: Res<PlayerBody>,
    data: Option<Res<GameData>>,
    mut ragdolls: ResMut<Ragdolls>,
    (mut phys, mut player, death): (Option<ResMut<PhysState>>, ResMut<Player>, Res<crate::death_cam::DeathCam>),
    (globals, cams): (Query<&GlobalTransform>, Query<&Transform, With<PlayerCamera>>),
    mut kd: ResMut<PlayerKnockdown>,
    mut pushes: MessageWriter<nvf_play::combat::ActorPush>,
    actor_world: Option<Res<crate::actors::ActorWorld>>,
    (idles, mut ride, mut tables, mods): ShownRiddenTold<'_>,
) {
    let me = FormId::PLAYER_REF;
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { return };
    let kd = &mut *kd;
    kd.lends_view = rt.game.gaps.knockdown_view;
    if kd.leaving.is_some() && (rt.game.is_dead(me) || death.down() || rt.game.knockout(me).is_some()) {
        kd.leaving = None;
    }
    // Revived in co-op: down again at once, in the pose the body lies in (no shove), to
    // get up from it. Not while still dead or the death camera still has the body. Only
    // `coop.rs` sets `revived`, so single player never comes here [design].
    if kd.revived && !rt.game.is_dead(me) && !death.down() {
        kd.revived = false;
        if kd.down.is_none() && rt.game.knock_down(me, None, [0.0; 3]) {
            kd.reviving = true;
            kd.outside_before = false;
            info!("player knockdown: revived where the body lies: the player gets up from it");
        }
    }
    let knocked = rt.game.knockout(me);
    // The game can replace a rise with a second knockdown, including during hand-over.
    if rt.game.is_dead(me) || death.down() {
        kd.cancel_rise();
    } else if knocked.is_some_and(|k| k.lying())
        && kd.fall_again(phys.as_deref().is_some_and(|p| p.world.careful_falls()))
    {
        rt.game.stop_idle(me);
    }
    // Killed while down, or the knockdown gone (a load, ResurrectActor): let go.
    if kd.down.is_some() && (rt.game.is_dead(me) || death.down() || knocked.is_none()) {
        kd.crash_pose = None;
        if let Some(h) = kd.hold.as_mut() {
            h.release = true;
        }
        let dead = rt.game.is_dead(me);
        let d = kd.down.take().expect("checked");
        control.knockdown_cam = false;
        if !dead {
            d.view_back(&mut control);
            if let Some((root, _)) = d.body.filter(|_| matches!(d.phase, Phase::Lying)) {
                commands.entity(root).remove::<(PlayerRig, Corpse)>();
                if let Some(p) = phys.as_deref_mut() {
                    p.world.remove_ragdoll(me.0);
                }
                ragdolls.rest.remove(&me.0);
            }
        }
        kd.sync_first_rig_log(dead);
        info!("player knockdown: over without getting up ({})", if dead { "the player died" } else { "the knockdown ended" });
        return;
    }
    let Some(k) = knocked else {
        control.knockdown_cam = false;
        kd.sync_first_rig_log(rt.game.is_dead(me));
        // The player's own view, not a dialogue close-up's (`talk_camera`), which reads as
        // first person past its close point: a knockdown there gets up in the view the
        // player chose.
        kd.outside_before = PlayerControl { talk_camera: 0.0, ..*control }.third_person_view();
        return;
    };
    if rt.game.is_dead(me) || death.down() {
        return;
    }
    if kd.down.is_none() {
        if !k.lying() {
            // Up already (a save made while getting up): nothing to show.
            rt.game.finish_getting_up(me);
            return;
        }
        let was_first = !kd.outside_before;
        ragdolls.rest.remove(&me.0);
        let templates = crate::ragdoll::worn_templates(actor_world.as_deref(), body.worn());
        let mut corpse = body.third_rig().and_then(|(root, rig)| Some((root, data.as_deref().and_then(|d| ragdolls.corpse(d, &rig, &templates))?, rig)));
        let crash = ride.as_deref_mut().and_then(RideToggle::take_crash);
        let shove = rt.game.take_shove(me);
        let experimental = phys.as_deref().is_some_and(|p| p.world.limp_feel_of_all().is_some());
        let sharing = phys.as_deref().map_or(mods.is_some(), |p| p.world.careful_falls());
        if let Some(t) = tables.as_deref_mut().filter(|t| t.on && sharing) {
            tell_throw(t, shove);
        }
        if let (Some((_, c, _)), Some(v)) = (corpse.as_mut(), shove) {
            c.velocity = v;
        }
        if let (Some((_, c, _)), Some(cr)) = (corpse.as_mut(), crash) {
            c.rigid = Some((cr.pivot, cr.angvel));
            c.clear_ref = cr.chassis.map(|id| (id, cr.push_dir));
            kd.crash_pose = Some((cr.pose, cr.root));
        }
        let body = corpse.map(|(root, c, rig)| {
            commands.entity(root).insert((PlayerRig(rig.clone()), c));
            (root, rig)
        });
        info!(
            "player knockdown: the player falls ({}, {} person{}){}",
            k.cause.name(),
            if was_first { "first" } else { "third" },
            if was_first && body.is_some() { ", the view leaves first person" } else { "" },
            match (&body, shove) {
                (Some(_), Some(v)) => format!(": ragdoll thrown at ({:.0}, {:.0}, {:.0}) units/s", v[0], v[1], v[2]),
                (Some(_), None) => ": ragdoll".into(),
                (None, _) => ": no ragdoll, the player stays where they are".into(),
            }
        );
        kd.shown += 1;
        // The camera as the player fell (the eye in first person): it stays there.
        // One that ended a get-up goes on from the view of that.
        let seen = kd.fell_from_view.take();
        let held = seen.or_else(|| cams.single().ok().copied());
        // A co-op revive: followed from the side the camera already looks from.
        let reviving = std::mem::take(&mut kd.reviving);
        let from_camera = || {
            let pelvis = body.as_ref().and_then(|(_, rig)| bone_at(rig, &globals, "Bip01 Pelvis"))?;
            let (c, p) = (space::to_game(held?.translation), space::to_game(pelvis));
            Some(Vec2::new(c[0] - p[0], c[1] - p[1]))
        };
        let follow = follow_body(reviving, experimental, crash.is_some());
        let chase = follow.then(from_camera).flatten().or(follow.then_some(Vec2::NEG_Y))
            .filter(|_| body.is_some()).map(|back| (back.try_normalize().unwrap_or(Vec2::NEG_Y), seen));
        if chase.is_some() {
            info!("player knockdown: the camera follows the body");
        }
        let crash_cam = crash.filter(|_| body.is_some()).map(|cr| CrashCamera::new(&cr));
        let modded = phys.as_deref().is_some_and(|p| p.world.careful_falls());
        if !modded && was_first && body.is_some() {
            control.pov = Pov::Third;
        }
        // Without code mods or Experimental ragdolls only a revive is seen from outside.
        let outside_view = chase.is_some() || modded && (body.is_some() || !was_first);
        control.knockdown_cam = modded && outside_view;
        kd.down = Some(Down {
            fell_from_ride: crash.is_some().then_some(player.feet),
            ridden: crash.and_then(|cr| cr.chassis),
            was_first: was_first && body.is_some(),
            outside: !was_first,
            outside_view,
            modded,
            slide_hold: crash.is_some() && body.is_some(),
            slide_time: 0.0,
            body,
            phase: Phase::Lying,
            real: 0.0,
            held,
            view: None,
            chase,
            crash_cam,
            off_car: false,
            own_car: crash.filter(|cr| cr.pose.car).map(|cr| cr.root),
            face_up: None,
            revive: reviving,
            lent: false,
        });
        kd.sync_first_rig_log(false);
        kd.thrown = (None, -TIP_AGAIN);
        return;
    }
    let d = kd.down.as_mut().expect("checked");
    control.knockdown_cam = d.modded && d.outside_view;
    d.real += real.delta_secs();
    match &mut d.phase {
        Phase::Lying if k.lying() => {
            if d.slide_hold {
                d.slide_time += time.delta_secs();
                let stopped = phys.as_deref().is_some_and(|p| {
                    p.world.ragdoll_center_speed(me.0).is_some_and(|v| {
                        (p.world.ragdoll_asleep(me.0) || v <= CRASH_STOP_SPEED)
                            && d.slide_time >= CRASH_MIN_FLIGHT
                    })
                });
                if stopped || d.slide_time >= CRASH_MAX_SLIDE {
                    d.slide_hold = false;
                } else {
                    rt.game.hold_knockdown(me);
                }
            }
            if let Some(dv) = rt.game.take_shove(me) {
                if let Some((pelvis, _)) = d.body.as_ref().and_then(|(_, rig)| pelvis_head(rig, &globals)) {
                    pushes.write(nvf_play::combat::ActorPush { form_id: me.0, point: pelvis, dv });
                }
            }
            if let Some(up) = d.body.as_ref().and_then(|(_, rig)| face_up(rig, &globals)) {
                if d.face_up != Some(up) {
                    d.face_up = Some(up);
                    rt.game.set_knocked_side(me, up);
                }
            }
            let ends = d.fell_from_ride.and(d.body.as_ref()).and_then(|(_, rig)| pelvis_head(rig, &globals));
            if let (Some((pelvis, head)), Some(p)) = (ends, phys.as_deref_mut()) {
                let dt = time.delta_secs();
                let velocity = kd.thrown.0.filter(|_| dt > 0.0).map_or(Vec2::ZERO, |was| {
                    Vec2::new(pelvis[0] - was[0], pelvis[1] - was[1]) / dt
                });
                kd.thrown.0 = Some(pelvis);
                let due = d.real - kd.thrown.1 > TIP_AGAIN;
                if let Some(spin) = tip_over(pelvis, head, velocity).filter(|_| due) {
                    if p.ground_below(head, 5.0, 25.0).is_some() {
                        p.world.set_ragdoll_rigid_velocity(me.0, head, [velocity.x, velocity.y, 0.0], spin);
                        kd.thrown.1 = d.real;
                    }
                }
            }
        }
        Phase::Lying => {
            // Its time is over: the ragdoll goes and the get-up clip plays.
            let mut lay = d
                .body
                .as_ref()
                .and_then(|(_, rig)| pelvis_head(rig, &globals));
            kd.clip = None;
            kd.hold = d.body.as_ref().filter(|_| d.modded).map(|(root, rig)| PoseHold::of(*root, rig, &globals));
            kd.off_wall = d.body.as_ref().zip(kd.hold.as_ref()).and_then(|((root, _), hold)| {
                let (pelvis, head) = hold.ends?;
                Some(OffWall { root: *root, pelvis, head, shift: Vec3::ZERO, given: None })
            });
            if let Some((root, _)) = d.body.as_ref() {
                commands.entity(*root).remove::<(PlayerRig, Corpse)>();
                if let Some(p) = phys.as_deref_mut() {
                    p.world.remove_ragdoll(me.0);
                }
                ragdolls.rest.remove(&me.0);
            }
            let side = usize::from(d.face_up.or(k.facing_up) == Some(false));
            d.face_up = Some(side == 0);
            let idle = d.body.as_ref().and_then(|_| rt.game.data.by_edid(GETUP_IDLES[side]).or_else(|| rt.game.data.by_edid(GETUP_IDLES[1 - side])));
            if let Some((pelvis, head)) = lay {
                // Stand on the ground under the pelvis, facing along the body (the clip's
                // own turn is laid over it once it plays).
                if let Some(p) = phys.as_deref_mut() {
                    // Thrown from a ride and nothing under the body: up where they fell from,
                    // and not laid back over a body in the air.
                    let back = d
                        .fell_from_ride
                        .filter(|_| p.ground_below(pelvis, 60.0, 1000.0).is_none());
                    if let Some(fell) = back {
                        warn!("player knockdown: nothing under the body at ({:.0}, {:.0}, {:.0}): up where the player fell", pelvis[0], pelvis[1], pelvis[2]);
                        lay = None;
                        p.place_player(fell, 60.0, 100_000.0);
                        player.feet = p.player.as_ref().map_or(fell, |c| c.feet);
                    } else {
                        p.place_player(pelvis, 60.0, 1000.0);
                        player.feet = p.player.as_ref().map_or(pelvis, |c| c.feet);
                        // The body is laid over the clear spot, not back into what it lay in.
                        let shift_by = d.modded.then(|| stand_clear(p, &mut player, d.fell_from_ride, d.ridden)).flatten();
                        if let Some(by) = shift_by {
                            let shift = |a: [f32; 3]| [a[0] + by.x, a[1] + by.y, a[2]];
                            lay = lay.map(|(a, b)| (shift(a), shift(b)));
                        }
                    }
                }
                let dir = Vec2::new(head[0] - pelvis[0], head[1] - pelvis[1]);
                if dir.length() > 1.0 {
                    player.heading = dir.x.atan2(dir.y).rem_euclid(std::f32::consts::TAU);
                }
            }
            let asked = idle.is_some_and(|i| rt.game.ask_idle(me, i, IdleSource::Script));
            info!(
                "player knockdown: the player gets up face {} {:.1} s after the fall{}",
                if side == 0 { "up" } else { "down" },
                d.real,
                if asked { format!(" ({})", GETUP_IDLES[side]) } else { ", no get-up clip".into() }
            );
            if !asked {
                kd.hold = None;
                rt.game.finish_getting_up(me);
                control.knockdown_cam = false;
                d.view_back(&mut control);
                kd.down = None;
                kd.sync_first_rig_log(false);
                info!("player knockdown: the player is up (no clip)");
                return;
            }
            kd.clips += 1;
            d.phase = Phase::Rising { idle, lay, aligned: false, frames: 0, since: d.real, seen: false };
        }
        Phase::Rising { idle, lay, aligned, frames, since, seen } => {
            let playing = rt.game.idle_playing(me);
            if playing.is_some() && playing == *idle {
                *seen = true;
            }
            // Frames the clip has shown in full on the third-person body: it fades in over
            // what the body showed before (`IdleKeys::blend_in`, 0.2 s), and until then the
            // bones hold a mix with the standing pose the body was given at the get-up.
            if in_full(idles.as_deref(), *idle) {
                *frames += 1;
            }
            // Two frames after the clip shows in full its pose is on the propagated bones:
            // lay it over where the ragdoll lay.
            if *seen && !*aligned && *frames >= 2 {
                *aligned = true;
                kd.clip = idle.filter(|_| d.modded);
                // Under the hold the bones show the ragdoll's pose: the hold knows the clip's.
                let got = kd.hold.as_ref().and_then(|h| h.got).or_else(|| body.third_rig().and_then(|(_, rig)| pelvis_head(&rig, &globals)));
                if let Some(h) = kd.hold.as_mut() {
                    h.release = true;
                }
                match (got, *lay) {
                    (Some(got), Some(want)) => match lay_over(player.feet, player.heading, got, want) {
                        Some((heading, feet)) => {
                            let turned = (heading - player.heading).to_degrees();
                            let moved = Vec2::new(feet[0] - player.feet[0], feet[1] - player.feet[1]).length();
                            let (low, lay_low) = (got.0[2] - player.feet[2], want.0[2] - player.feet[2]);
                            player.heading = heading;
                            kd.relaid = d.modded;
                            if let Some(p) = phys.as_deref_mut() {
                                if d.modded {
                                    move_on_support(p, &mut player, feet);
                                } else {
                                    p.place_player(feet, 60.0, 1000.0);
                                    player.feet = p.player.as_ref().map_or(feet, |c| c.feet);
                                }
                            }
                            info!("player knockdown: laid over the ragdoll: turned {turned:.0}°, moved {moved:.0} units; pelvis {low:.0} over the feet, the ragdoll's {lay_low:.0}");
                        }
                        None => warn!("player knockdown: not laid over the ragdoll: pelvis to head lies flat over {:.1} units in the clip's pose ({:?} to {:?}) and {:.1} in the ragdoll's ({:?} to {:?}), under 1", Vec2::new(got.1[0] - got.0[0], got.1[1] - got.0[1]).length(), got.0, got.1, Vec2::new(want.1[0] - want.0[0], want.1[1] - want.0[1]).length(), want.0, want.1),
                    },
                    (got, want) => warn!("player knockdown: not laid over the ragdoll: {}{}", if got.is_none() { "no pelvis and head in the clip's pose " } else { "" }, if want.is_none() { "no pelvis and head where the ragdoll lay" } else { "" }),
                }
            }
            // Standing: the rest of the clip is its guard stance, arms up and feet wide, with no weapon out. Stop it
            // there; the body's own stand takes over with a planted foot and a step.
            if kd.clip.is_some() && idles.as_deref().and_then(|i| i.third.playing()).is_some_and(|p| Some(FormId(p.idle)) == *idle && stood(p.play.time(), p.play.keys.length)) {
                rt.game.gaps.idle_stop_pov.push((me, fnv_game::idles::IdlePov::Third));
            }
            // Discount time the body did not play, as in idles::drive and advance_player.
            if d.modded {
                let held = rt.game.menu.is_some() && !rt.game.world_runs_in_menu;
                let under_menu = idles.as_deref().is_some_and(|i| i.under_menu);
                *since += real.delta_secs() - rise_step(time.delta_secs(), held, under_menu);
            }
            let over = (*seen && playing != *idle) || d.real - *since > RISE_MAX;
            if over {
                if let Some(h) = kd.hold.as_mut() {
                    h.release = true;
                }
                rt.game.finish_getting_up(me);
                let was_first = d.was_first;
                info!("player knockdown: the player is up {:.1} s after the fall; the controls{} are theirs again", d.real, if was_first { " and the first-person view" } else { "" });
                control.knockdown_cam = false;
                d.view_back(&mut control);
                // The view goes back from where it is, not at once.
                kd.leaving = (d.modded && d.outside_view).then(|| cams.single().ok().map(|&from| Leave { from, age: 0.0, outside: true, lent: 0.0 })).flatten();
                kd.down = None;
                kd.sync_first_rig_log(false);
            }
        }
    }
}

/// How far behind the revived body and above its middle the camera follows it, game
/// units [design].
pub const CHASE_BACK: f32 = 170.0;
pub const CHASE_UP: f32 = 70.0;
/// How quickly the following camera closes on its place (per second) [design].
const CHASE_RATE: f32 = 5.0;

/// What the bike crash camera stays out of: the cars, and where their meshes are.
type CrashCars<'w, 's> = (
    Option<Res<'w, crate::codemod_vehicles::CodemodVehiclesRenderState>>,
    Query<'w, 's, &'static Children>,
    Query<'w, 's, (&'static GlobalTransform, &'static bevy::camera::primitives::Aabb)>,
);

/// Who has the view: the player, the easing between views, and the code mods' camera layers.
type ViewOwners<'w> =
    (Option<Res<'w, Player>>, Option<ResMut<'w, nvf_play::view_ease::ViewEase>>, Option<Res<'w, nvf_play::codemod_p2b::CameraLayerState>>);

/// While the body lies, hold the camera where it was when the player fell, and while the
/// player gets up leave it to the third-person camera; a co-op revive is followed
/// throughout (see the module notes).
pub(crate) fn follow(real: Res<Time<Real>>, mut kd: ResMut<PlayerKnockdown>, mut phys: ResMut<PhysState>, globals: Query<&GlobalTransform>, mut cams: Query<&mut Transform, With<PlayerCamera>>,
    (cars, children, meshes): CrashCars, (player, mut ease, layers): ViewOwners,
) {
    if kd.lends_view {
        let placed = layers.is_some_and(|l| l.places_camera());
        let eye = player.as_deref().map(|p| space::to_bevy(p.eye()));
        if cams.single().is_ok_and(|t| kd.lend(placed, t, eye, real.delta_secs())) {
            kd.sync_first_rig_log(false);
            return;
        }
    }
    // Up again: `t` is the player's own view this frame, and the camera is on its way to it.
    if kd.down.is_none() {
        let (Some(mut leave), Some(player), Ok(mut t)) = (kd.leaving, player, cams.single_mut()) else { return };
        leave.age += real.delta_secs();
        let share = (leave.age / LEAVE_SECONDS).clamp(0.0, 1.0);
        let eye = space::to_bevy(player.eye());
        *t = leave_view(eye, leave.from, *t, share * share * (3.0 - 2.0 * share));
        leave.outside = t.translation.distance(eye) > LEAVE_NEAR;
        kd.leaving = (share < 1.0).then_some(leave);
        kd.sync_first_rig_log(false);
        return;
    }
    let holding = kd.hold.is_some();
    let Some(d) = kd.down.as_mut() else { return };
    let Ok(mut t) = cams.single_mut() else { return };
    // A co-op revive is followed through the getting up too.
    if let Some((back, last)) = d.chase.as_mut() {
        // Between the pelvis and the head: on the ground while the body lies, the chest
        // once it stands.
        let bones = d.body.as_ref().and_then(|(_, rig)| Some((bone_at(rig, &globals, "Bip01 Pelvis")?, bone_at(rig, &globals, "Bip01 Head")?)));
        let Some((pelvis, head)) = bones else { return };
        let pelvis = (pelvis + head) * 0.5;
        let p = space::to_game(pelvis);
        let at = space::to_bevy([p[0] + back.x * CHASE_BACK, p[1] + back.y * CHASE_BACK, p[2] + CHASE_UP]);
        let at = crate::death_cam::clear(&mut phys, pelvis, at);
        let want = Transform::from_translation(at).looking_at(pelvis, Vec3::Y);
        let k = 1.0 - (-real.delta_secs() * CHASE_RATE).exp();
        let from = last.unwrap_or(*t);
        let out = Transform { translation: from.translation.lerp(want.translation, k), rotation: from.rotation.slerp(want.rotation, k).normalize(), scale: Vec3::ONE };
        if out.translation.is_finite() && out.rotation.is_finite() {
            *last = Some(out);
            *t = out;
        }
        return;
    }
    if !matches!(d.phase, Phase::Lying) && d.crash_cam.is_none() {
        // Getting up: the third-person camera takes over once the lying pose has become the clip's, in one cut.
        // Eased over from the start of that, it swung round the body, which leaned over and left the picture.
        if !d.modded {
            return;
        }
        if let Some(view) = d.rising_view(holding) {
            *t = view;
        } else if let Some(ease) = ease.as_mut() {
            ease.cut();
        }
        return;
    }
    // Bike crash: one camera follows the pelvis from behind and above the throw, through the flight, the slide and
    // the get-up.
    if let Some(crash_cam) = d.crash_cam.as_mut() {
        let pelvis = d
            .body
            .as_ref()
            .and_then(|(_, rig)| bone_at(rig, &globals, "Bip01 Pelvis"))
            .map(space::to_game)
            .or_else(|| phys.world.ragdoll_center(FormId::PLAYER_REF.0));
        if let Some(pelvis) = pelvis {
            // It goes on from the view it had, which the first frame takes from the fall.
            if let Some(from) = d.view.or(d.held) {
                *t = from;
            }
            let mut blocks = cars.as_deref().map_or_else(Vec::new, |c| c.camera_blocks(&children, &meshes, &globals));
            crash_cam.wreck = crate::codemod_vehicles::camera_block(crash_cam.root, &children, &meshes, &globals);
            leave_own_car(&mut blocks, crash_cam.wreck, pelvis, &mut d.off_car);
            crash_cam.update(&mut phys, pelvis, &blocks, real.delta_secs(), &mut t);
            d.view = Some(*t);
        } else if let Some(view) = d.view {
            *t = view;
        }
        return;
    }
    match d.held {
        Some(h) => *t = h,
        None => d.held = Some(*t),
    }
    d.view = Some(*t);
}

/// How far past its own box's corners a car is left behind.
const OFF_CAR: f32 = 90.0;

/// A car someone is thrown out of is round them at first, and beside them for a moment. Held to be in the crash
/// camera's way, it pulled the lens close and over its roof and let it down again within a second: until the body is
/// well `off` it, it is only what a bike's wreck is, gone over where the lens itself comes to it.
fn leave_own_car(blocks: &mut Vec<CameraBlock>, own: Option<CameraBlock>, pelvis: [f32; 3], off: &mut bool) {
    let Some(own) = own.filter(|_| !*off) else { return };
    *off = own.center.distance(Vec3::from(pelvis)) > own.half.length() + OFF_CAR;
    if !*off {
        blocks.retain(|b| b.center != own.center);
    }
}

/// The crash camera leaves the eyes in one cut and eases what follows itself. A mod that asks for an eased view change
/// as the player leaves the seat had that cut drawn out: the lens went out through the car's window beside the
/// tumbling body, a leg across the picture.
fn cut_to_crash_camera(kd: Res<PlayerKnockdown>, ease: Option<ResMut<nvf_play::view_ease::ViewEase>>) {
    if let Some(mut ease) = ease.filter(|e| e.busy() && kd.down.as_ref().is_some_and(|d| d.crash_cam.is_some())) {
        ease.cut();
    }
}

fn report(mut exit: MessageReader<AppExit>, kd: Res<PlayerKnockdown>) {
    if exit.read().last().is_none() || kd.shown == 0 {
        return;
    }
    info!("player knockdown: {} knockdown(s) shown, {} get-up clip(s){}", kd.shown, kd.clips, if kd.active() { ", the player down at exit" } else { "" });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_others_are_told_once_how_the_player_is_thrown() {
        let v = [0.0, 224.0, 155.0];
        let mut t = Tables::default();
        (t.on, t.host) = (true, true);
        tell_throw(&mut t, Some(v));
        assert_eq!(t.actions_out.len(), 1);
        let (to, table, blob) = t.actions_out.remove(0);
        assert_eq!((to, table), (game::EVERYONE, game::VEHICLE_SEATS));
        assert_eq!(SeatMsg::decode(&blob), Some(SeatMsg::Shove { actor: 0x14, velocity: v }));
        // A guest tells the host, who passes it on.
        t.host = false;
        tell_throw(&mut t, Some(v));
        assert_eq!(t.actions_out.remove(0).0, 0);
        // What threw the player told them: not again, and only for this fall.
        t.own_throw_told = true;
        tell_throw(&mut t, Some(v));
        assert!(t.actions_out.is_empty());
        tell_throw(&mut t, Some(v));
        assert_eq!(t.actions_out.len(), 1);
        // Nothing threw them (a revive lays them down as they lie).
        t.actions_out.clear();
        tell_throw(&mut t, Some([0.0; 3]));
        tell_throw(&mut t, None);
        assert!(t.actions_out.is_empty());
    }

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..2).all(|i| (a[i] - b[i]).abs() < 1e-3)
    }

    #[test]
    fn an_experimental_fall_follows_unless_the_crash_or_mod_has_the_view() {
        assert!(!follow_body(false, false, false));
        assert!(follow_body(false, true, false));
        assert!(!follow_body(false, true, true));
        assert!(follow_body(true, false, false));
        let mut kd = down(None, true, Phase::Lying);
        kd.down.as_mut().unwrap().chase = Some((Vec2::X, None));
        kd.lends_view = true;
        let at = Transform::from_xyz(2.0, 3.0, 4.0);
        assert!(kd.lend(true, &at, None, 0.01));
        assert_eq!(kd.down.unwrap().chase.unwrap().1, Some(at));
    }

    #[test]
    fn a_view_already_at_the_eye_is_given_back_without_a_spin() {
        let eye = Vec3::new(10.0, 120.0, -30.0);
        let ahead = |yaw: f32, by: f32| {
            let rotation = Quat::from_rotation_y(yaw);
            Transform { translation: eye + rotation * Vec3::NEG_Z * by, rotation, scale: Vec3::ONE }
        };
        let (from, to) = (ahead(0.2, 6.0), ahead(0.3, 0.0));
        let mut last = from.rotation;
        for i in 1..=20 {
            let now = leave_view(eye, from, to, i as f32 / 20.0);
            assert!(last.angle_between(now.rotation) < 0.02, "step {i}: {}", last.angle_between(now.rotation));
            assert!(now.translation.distance(eye) <= 6.01);
            last = now.rotation;
        }
        assert!(last.angle_between(to.rotation) < 0.001);
    }

    #[test]
    fn the_rise_watchdog_counts_only_time_the_body_can_play() {
        assert_eq!(rise_step(5.0, true, false), 0.0);
        assert_eq!(rise_step(5.0, true, true), 0.1);
        assert_eq!(rise_step(5.0, false, false), 0.1);
        assert_eq!(rise_step(0.025, false, false), 0.025);
    }

    #[test]
    fn a_rising_head_is_moved_off_a_wall() {
        let hips = Vec3::new(0.0, 50.0, 0.0);
        let head = Vec3::new(0.0, 90.0, -30.0);
        // A wall 24 units ahead of the hips: the line stops the margin short of it.
        let stop = -(24.0 - crate::death_cam::WALL_MARGIN);
        let wall = |_: Vec3, to: Vec3| Vec3::new(to.x, to.y, to.z.max(stop));
        let shift = off_wall(hips, head, wall);
        assert_eq!(shift, Vec3::new(0.0, 0.0, stop + 30.0 + HEAD_ROOM));
        // Open ground, and a head over the hips: left alone.
        assert_eq!(off_wall(hips, head, |_, to| to), Vec3::ZERO);
        assert_eq!(off_wall(hips, Vec3::new(2.0, 110.0, 0.0), wall), Vec3::ZERO);
    }

    #[test]
    fn the_way_back_goes_round_the_player_without_a_step() {
        let eye = Vec3::new(10.0, 90.0, -20.0);
        // The player faces -Z; the camera is in front of them, looking back.
        let from = Transform::from_translation(eye + Vec3::new(30.0, 60.0, -280.0)).looking_at(eye, Vec3::Y);
        for to in [Transform::from_translation(eye), Transform::from_translation(eye + Vec3::new(0.0, 20.0, 150.0))] {
            let mut last = leave_view(eye, from, to, 0.0);
            assert!(last.translation.distance(from.translation) < 0.01 && last.rotation.angle_between(from.rotation) < 0.01);
            for i in 1..=100 {
                let now = leave_view(eye, from, to, i as f32 / 100.0);
                assert!(now.translation.distance(last.translation) < 12.0, "{i}: {:?} to {:?}", last.translation, now.translation);
                assert!(now.rotation.angle_between(last.rotation) < 0.05, "{i}: the view steps");
                last = now;
            }
            assert!(last.translation.distance(to.translation) < 0.01 && last.rotation.angle_between(to.rotation) < 0.01);
        }
    }

    #[test]
    fn the_lying_pose_is_held_until_the_clip_is_laid_over() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        world.init_resource::<Time>();
        world.init_resource::<PlayerKnockdown>();
        let root = world.spawn(Transform::from_xyz(100.0, 0.0, 0.0)).id();
        let pelvis = world.spawn((Transform::from_xyz(0.0, 70.0, 0.0), ChildOf(root))).id();
        let head = world.spawn((Transform::from_xyz(0.0, 50.0, 0.0), ChildOf(pelvis))).id();
        // Lying: the pelvis near the ground, the head along it.
        let lay = [(pelvis, GlobalTransform::from_xyz(130.0, 8.0, 0.0)), (head, GlobalTransform::from_xyz(130.0, 8.0, 50.0))];
        world.resource_mut::<PlayerKnockdown>().hold = Some(PoseHold::new(lay.into_iter(), Some((pelvis, head))));
        let drawn = |world: &mut World, e: Entity| {
            world.run_system_once(move |helper: TransformHelper| helper.compute_global_transform(e).unwrap().translation()).unwrap()
        };
        // Two frames of a clip posing only the pelvis. It writes a bone's whole transform, as the animator does.
        for y in [70.0, 60.0] {
            *world.get_mut::<Transform>(pelvis).unwrap() = Transform::from_xyz(0.0, y, 0.0);
            world.run_system_once(hold_pose).unwrap();
            for (bone, was) in lay {
                assert!(drawn(&mut world, bone).distance(was.translation()) < 0.01, "held as it lay");
            }
            let got = world.resource::<PlayerKnockdown>().hold.as_ref().unwrap().got.unwrap();
            let clip = space::to_game(Vec3::new(100.0, y, 0.0));
            assert!(Vec3::from(got.0).distance(Vec3::from(clip)) < 0.01, "the clip's pelvis under the hold: {got:?}");
        }
        world.resource_mut::<PlayerKnockdown>().hold.as_mut().unwrap().release = true;
        world.run_system_once(hold_pose).unwrap();
        // Let go by degrees: still as it lay, then half way, then the clip's.
        world.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(BLEND / 2.0));
        world.run_system_once(hold_pose).unwrap();
        let half = drawn(&mut world, pelvis);
        assert!(half.distance(Vec3::new(115.0, 34.0, 0.0)) < 0.01, "{half:?}");
        world.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(BLEND));
        world.run_system_once(hold_pose).unwrap();
        assert!(world.resource::<PlayerKnockdown>().hold.is_none());
        assert_eq!(world.get::<Transform>(pelvis).unwrap().translation, Vec3::new(0.0, 60.0, 0.0));
        // A bone the clip does not pose has its own transform back.
        assert_eq!(world.get::<Transform>(head).unwrap().translation, Vec3::new(0.0, 50.0, 0.0));
    }

    #[test]
    fn the_front_foot_stays_put_as_the_get_up_hands_over() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        world.init_resource::<Time>();
        world.init_resource::<PlayerKnockdown>();
        world.insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None });
        let root = world.spawn(Transform::IDENTITY).id();
        let pelvis = world.spawn((Transform::from_xyz(0.0, 70.0, 0.0), ChildOf(root))).id();
        // Standing, the feet are by the player; the get-up left one a step ahead.
        let left = world.spawn((Transform::from_xyz(-10.0, -70.0, -5.0), ChildOf(pelvis))).id();
        let right = world.spawn((Transform::from_xyz(10.0, -70.0, 0.0), ChildOf(pelvis))).id();
        let spot = Vec3::new(-10.0, 0.0, -35.0);
        let last = [(pelvis, GlobalTransform::from_xyz(0.0, 60.0, -10.0)), (left, GlobalTransform::from_translation(spot)), (right, GlobalTransform::from_xyz(10.0, 0.0, 5.0))];
        world.resource_mut::<PlayerKnockdown>().hold = Some(PoseHold::new(last.into_iter(), Some((pelvis, right))).hand_over(Some((left, right))));
        for frame in 0..20 {
            let feet = world.resource::<Player>().feet;
            world.get_mut::<Transform>(root).unwrap().translation = Vec3::new(feet[0], feet[2], -feet[1]);
            world.run_system_once(hold_pose).unwrap();
            let at = world.run_system_once(move |helper: TransformHelper| helper.compute_global_transform(left).unwrap().translation()).unwrap();
            assert!(at.distance(spot) < 2.0, "frame {frame}: {at}");
            world.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(1.0 / 60.0));
        }
        assert!(world.resource::<PlayerKnockdown>().hold.is_none());
        let feet = world.resource::<Player>().feet;
        assert!((feet[1] - 30.0).abs() < 0.1 && feet[0].abs() < 0.1, "{feet:?}");
    }

    #[test]
    fn a_foot_with_ground_to_cover_is_lifted_on_the_way() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        world.init_resource::<Time>();
        world.init_resource::<PlayerKnockdown>();
        let root = world.spawn(Transform::IDENTITY).id();
        let pelvis = world.spawn((Transform::from_xyz(0.0, 66.0, 0.0), ChildOf(root))).id();
        let thigh = world.spawn((Transform::IDENTITY, ChildOf(pelvis))).id();
        let calf = world.spawn((Transform::from_xyz(0.0, -33.0, 4.0), ChildOf(thigh))).id();
        let foot = world.spawn((Transform::from_xyz(0.0, -33.0, -4.0), ChildOf(calf))).id();
        // The other foot stays on its spot; this one lies 30 units from where it stands.
        let other = world.spawn((Transform::from_xyz(10.0, -66.0, 0.0), ChildOf(pelvis))).id();
        let last = [
            (pelvis, GlobalTransform::from_xyz(0.0, 66.0, 30.0)),
            (thigh, GlobalTransform::from_xyz(0.0, 66.0, 30.0)),
            (calf, GlobalTransform::from_xyz(0.0, 33.0, 34.0)),
            (foot, GlobalTransform::from_xyz(0.0, 0.0, 30.0)),
            (other, GlobalTransform::from_xyz(10.0, 0.0, 0.0)),
        ];
        world.resource_mut::<PlayerKnockdown>().hold = Some(PoseHold::new(last.into_iter(), None).hand_over(Some((foot, other))));
        let mut highest = 0.0_f32;
        let mut at = Vec3::ZERO;
        for _ in 0..30 {
            world.run_system_once(hold_pose).unwrap();
            at = world.run_system_once(move |helper: TransformHelper| helper.compute_global_transform(foot).unwrap().translation()).unwrap();
            highest = highest.max(at.y);
            world.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(1.0 / 60.0));
        }
        assert!(highest > 5.0, "lifted: {highest}");
        assert!(at.distance(Vec3::ZERO) < 0.5, "down on its spot: {at}");
        assert_eq!(step_lift(STEP_MIN, 0.5), 0.0);
    }

    #[test]
    fn a_leg_does_not_go_through_the_ground_on_the_way() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        world.init_resource::<Time>();
        world.init_resource::<PlayerKnockdown>();
        let root = world.spawn(Transform::IDENTITY).id();
        // Both poses have the leg along the ground; the short turn between them goes 23 units under it.
        let turned = Quat::from_axis_angle(Vec3::new(-1.0, 0.0, -1.0).normalize(), 170_f32.to_radians());
        let thigh = world.spawn((Transform::from_xyz(0.0, 5.0, 0.0).with_rotation(turned), ChildOf(root))).id();
        let calf = world.spawn((Transform::from_xyz(33.0, 0.0, 0.0), ChildOf(thigh))).id();
        let lay = [(thigh, GlobalTransform::from_xyz(0.0, 5.0, 0.0)), (calf, GlobalTransform::from_xyz(33.0, 5.0, 0.0))];
        let mut hold = PoseHold::new(lay.into_iter(), None).hand_over(None);
        hold.legs = vec![(thigh, calf)];
        world.resource_mut::<PlayerKnockdown>().hold = Some(hold);
        let mut at = Vec3::ZERO;
        for frame in 0..30 {
            world.run_system_once(hold_pose).unwrap();
            at = world.run_system_once(move |helper: TransformHelper| helper.compute_global_transform(calf).unwrap().translation()).unwrap();
            assert!(at.y > 0.0, "frame {frame}: {at}");
            world.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(1.0 / 60.0));
        }
        assert!(world.resource::<PlayerKnockdown>().hold.is_none() && at.z > 30.0, "ends as the clip has it: {at}");
    }

    #[test]
    fn a_slow_frame_does_not_take_the_hand_over_at_once() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        world.init_resource::<Time>();
        world.init_resource::<PlayerKnockdown>();
        let root = world.spawn(Transform::IDENTITY).id();
        let pelvis = world.spawn((Transform::from_xyz(0.0, 60.0, 0.0), ChildOf(root))).id();
        let last = [(pelvis, GlobalTransform::from_xyz(30.0, 40.0, 0.0))];
        world.resource_mut::<PlayerKnockdown>().hold = Some(PoseHold::new(last.into_iter(), None).hand_over(None));
        world.run_system_once(hold_pose).unwrap();
        world.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(0.5));
        world.run_system_once(hold_pose).unwrap();
        let at = world.get::<Transform>(pelvis).unwrap().translation;
        assert!(at.distance(Vec3::new(30.0, 40.0, 0.0)) < 5.0, "one step of the way: {at}");
        for _ in 0..9 {
            world.run_system_once(hold_pose).unwrap();
        }
        assert!(world.resource::<PlayerKnockdown>().hold.is_none());
    }

    /// Getting up from how it lay, face up and face down, on level ground and on a slope where its height goes over at
    /// the same time: no joint moves farther from one picture to the next than the clip moves it, but for the easing's
    /// own share, spread over [`BLEND`]. In one picture, a hand went more than 90 units.
    #[test]
    fn no_joint_jumps_as_an_actor_gets_up() {
        use crate::locomotion::Dying;
        use bevy::ecs::system::RunSystemOnce;
        const LENGTH: f32 = 2.0;
        // Each bone's parent and its place there: pelvis, head, thigh, calf, foot, upper arm, hand.
        const BONES: [(Option<usize>, Vec3); 7] = [
            (None, Vec3::ZERO), (Some(0), Vec3::new(0.0, 55.0, 0.0)), (Some(0), Vec3::new(0.0, 0.0, 10.0)), (Some(2), Vec3::new(0.0, -35.0, 0.0)),
            (Some(3), Vec3::new(0.0, -35.0, 0.0)), (Some(0), Vec3::new(0.0, 45.0, -15.0)), (Some(5), Vec3::new(0.0, -50.0, 0.0)),
        ];
        let tip = |deg: f32| Quat::from_rotation_z(deg.to_radians());
        let posed = |height: f32, turns: [Quat; 7]| -> Vec<Transform> {
            (0..7).map(|i| Transform::from_translation(if i == 0 { Vec3::Y * height } else { BONES[i].1 }).with_rotation(turns[i])).collect()
        };
        for (side, lift, slope) in [1.0_f32, -1.0].into_iter().flat_map(|side| [(0.0_f32, 0.0_f32), (20.0, 13.0), (-20.0, -13.0)].map(|(lift, slope)| (side, lift, slope))) {
            let still = Quat::IDENTITY;
            let up = |t: f32| (t / LENGTH).min(1.0).powi(2) * (3.0 - 2.0 * (t / LENGTH).min(1.0));
            let clip = |t: f32| {
                let bend = (std::f32::consts::PI * (t / LENGTH).min(1.0)).sin() * side;
                posed(9.0 + 63.0 * up(t), [tip(-90.0 * side * (1.0 - up(t))), still, tip(60.0 * bend), tip(-80.0 * bend), still, tip(50.0 * bend), still])
            };
            let root_at = |t: f32| Transform::from_xyz(0.0, lift * (1.0 - up(t)), 0.0);
            let spread = Quat::from_rotation_x(25_f32.to_radians());
            let lying = posed(9.0, [tip(-90.0 * side + slope), tip(10.0), spread * tip(-15.0 * side), tip(-30.0 * side), still, tip(150.0), still]);

            for fps in [30.0_f32, 60.0, 144.0] {
                let mut world = World::new();
                world.init_resource::<Time>();
                let root = world.spawn((root_at(0.0), Dying { clip: None, t: 0.0 })).id();
                let mut bones: Vec<Entity> = Vec::new();
                for (i, (parent, _)) in BONES.iter().enumerate() {
                    bones.push(world.spawn((lying[i], ChildOf(parent.map_or(root, |p| bones[p])))).id());
                }
                let places = |world: &mut World| -> Vec<GlobalTransform> {
                    let bones = bones.clone();
                    world.run_system_once(move |helper: TransformHelper| bones.iter().map(|&e| helper.compute_global_transform(e).unwrap()).collect::<Vec<_>>()).unwrap()
                };
                let pose = |world: &mut World, t: f32| {
                    *world.get_mut::<Transform>(root).unwrap() = root_at(t);
                    for (&e, local) in bones.iter().zip(clip(t)) {
                        *world.get_mut::<Transform>(e).unwrap() = local;
                    }
                };
                let lay = places(&mut world);
                let mut hold = PoseHold::new(bones.iter().copied().zip(lay.iter().copied()), Some((bones[0], bones[1])));
                hold.legs = vec![(bones[2], bones[3]), (bones[3], bones[4])];
                world.entity_mut(root).insert(GetUpEase::new(hold, LENGTH));

                let (mut drawn, mut own) = (lay.clone(), None::<Vec<GlobalTransform>>);
                let mut t = 0.0;
                while t < BLEND + 0.1 {
                    pose(&mut world, t);
                    let clips = places(&mut world);
                    world.run_system_once(ease_get_ups).unwrap();
                    let now = places(&mut world);
                    let far = |a: &GlobalTransform, b: &GlobalTransform| a.translation().distance(b.translation());
                    let Some(before) = own.replace(clips.clone()) else {
                        assert!(far(&clips[6], &lay[6]) > 90.0, "the clip alone jumps");
                        for (i, (a, b)) in now.iter().zip(&lay).enumerate() {
                            assert!(far(a, b) < 0.05, "bone {i} is first drawn as it lay: {} units off", far(a, b));
                        }
                        t += 1.0 / fps;
                        world.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(1.0 / fps));
                        continue;
                    };
                    let moves = now.iter().zip(&drawn).zip(clips.iter().zip(&before));
                    for (i, ((to, from), (clip_to, clip_from))) in moves.enumerate() {
                        let extra = (far(to, from) - far(clip_to, clip_from)) * fps;
                        assert!(extra < 650.0, "side {side}, lift {lift}, {fps} fps, {t:.2} s: bone {i} jumps, {extra:.0} units/s over the clip's own");
                    }
                    if t > BLEND + 0.05 {
                        assert!(now.iter().zip(&clips).all(|(a, b)| far(a, b) < 1e-3), "the clip's own from then on");
                    }
                    drawn = now;
                    t += 1.0 / fps;
                    world.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(1.0 / fps));
                }
                assert!(world.get::<GetUpEase>(root).is_none(), "over");
            }
        }
    }

    /// Moved far off as it begins to get up (a script), an actor is drawn there and not flown over; down again, its
    /// ragdoll has the bones as they are drawn.
    #[test]
    fn an_actor_moved_off_or_limp_again_is_not_eased() {
        use crate::locomotion::Dying;
        use bevy::ecs::system::RunSystemOnce;
        for moved in [true, false] {
            let mut world = World::new();
            world.init_resource::<Time>();
            let root = world.spawn((Transform::IDENTITY, Dying { clip: None, t: 0.0 })).id();
            let pelvis = world.spawn((Transform::from_xyz(0.0, 9.0, 0.0), ChildOf(root))).id();
            let head = world.spawn((Transform::from_xyz(0.0, 50.0, 0.0), ChildOf(pelvis))).id();
            let lay = [(pelvis, GlobalTransform::from_xyz(0.0, 9.0, 0.0)), (head, GlobalTransform::from_xyz(50.0, 9.0, 0.0))];
            world.entity_mut(root).insert(GetUpEase::new(PoseHold::new(lay.into_iter(), Some((pelvis, head))), 2.0));
            for _ in 0..LAID_IN {
                world.run_system_once(ease_get_ups).unwrap();
                assert!(world.get::<GetUpEase>(root).is_some());
                let clip = world.get::<GetUpEase>(root).unwrap().clip_ends().unwrap();
                assert!(clip.1.distance(Vec3::new(0.0, 59.0, 0.0)) < 0.01, "where the clip has the head: {clip:?}");
            }
            let shown = *world.get::<Transform>(head).unwrap();
            assert!(shown.translation.distance(Vec3::new(50.0, 0.0, 0.0)) < 0.01, "drawn as it lay: {shown:?}");
            if moved {
                world.get_mut::<Transform>(root).unwrap().translation.x = 500.0;
            } else {
                world.entity_mut(root).insert(crate::codemod_rig::RigDown);
            }
            world.run_system_once(ease_get_ups).unwrap();
            assert!(world.get::<GetUpEase>(root).is_none());
            let left = *world.get::<Transform>(head).unwrap();
            assert_eq!(left, if moved { Transform::from_xyz(0.0, 50.0, 0.0) } else { shown });
        }
    }

    #[test]
    fn a_pose_turns_the_short_way_whatever_bones_hold_the_turn() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        world.init_resource::<Time>();
        world.init_resource::<PlayerKnockdown>();
        let round = |deg: f32| Quat::from_rotation_y(deg.to_radians());
        let tip = |deg: f32| Quat::from_rotation_z(deg.to_radians());
        let root = world.spawn(Transform::IDENTITY).id();
        // The clip sits him up, with a turn held in the root bone and taken back in the hips.
        let base = world.spawn((Transform::from_rotation(round(170.0)), ChildOf(root))).id();
        let hips = Transform::from_xyz(0.0, 14.0, 0.0).with_rotation(round(-170.0) * tip(-30.0));
        let pelvis = world.spawn((hips, ChildOf(base))).id();
        let head = world.spawn((Transform::from_xyz(0.0, 50.0, 0.0), ChildOf(pelvis))).id();
        // Lying flat along x.
        let at = |p: Vec3, r: Quat| GlobalTransform::from(Transform::from_translation(p).with_rotation(r));
        let lay = [(base, at(Vec3::ZERO, Quat::IDENTITY)), (pelvis, at(Vec3::new(0.0, 8.0, 0.0), tip(-90.0))), (head, at(Vec3::new(50.0, 8.0, 0.0), tip(-90.0)))];
        let mut hold = PoseHold::new(lay.into_iter(), Some((pelvis, head)));
        hold.release = true;
        world.resource_mut::<PlayerKnockdown>().hold = Some(hold);
        for _ in 0..9 {
            world.run_system_once(hold_pose).unwrap();
            let drawn = |world: &mut World, e: Entity| {
                world.run_system_once(move |helper: TransformHelper| helper.compute_global_transform(e).unwrap().compute_transform()).unwrap()
            };
            let (hips, skull) = (drawn(&mut world, pelvis), drawn(&mut world, head));
            assert!(hips.translation.y <= 14.0 + 3.5, "{}", hips.translation);
            assert!(skull.translation.y <= 57.4 && skull.translation.z.abs() < 0.1, "{}", skull.translation);
            assert!(hips.rotation.angle_between(tip(-90.0)) <= 60_f32.to_radians() + 1e-3);
            world.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(BLEND / 10.0));
        }
    }

    #[test]
    fn a_pose_is_laid_over_the_ragdoll() {
        // The clip's pelvis 10 north of the feet, head further north; the ragdoll lies
        // with its pelvis at (100, 0) and its head to the east.
        let feet = [0.0, 0.0, 5.0];
        let got = ([0.0, 10.0, 0.0], [0.0, 60.0, 0.0]);
        let want = ([100.0, 0.0, 0.0], [150.0, 0.0, 0.0]);
        let (heading, at) = lay_over(feet, 0.0, got, want).unwrap();
        // North to east: a quarter turn clockwise.
        assert!((heading - std::f32::consts::FRAC_PI_2).abs() < 1e-4, "{heading}");
        // The pelvis, turned with the feet, lands on the ragdoll's: 10 east of the feet.
        assert!(close(at, [90.0, 0.0, 5.0]), "{at:?}");
        assert_eq!(at[2], 5.0);
        // Already lying right: nothing moves.
        let (h, at) = lay_over(feet, 1.0, want, want).unwrap();
        assert!((h - 1.0).abs() < 1e-5 && close(at, feet));
        // A body standing on end gives no line along the ground.
        assert!(lay_over(feet, 0.0, ([0.0; 3], [0.0, 0.0, 50.0]), want).is_none());
    }

    #[test]
    fn the_getup_ends_once_the_body_stands() {
        assert!(!stood(1.6, 2.0));
        assert!(stood(1.66, 2.0));
        assert!(!stood(0.2, 0.3), "a clip shorter than the tail plays out");
    }

    #[test]
    fn the_getup_clip_is_laid_over_only_once_it_shows_in_full() {
        // The get-up idles fade in over 0.2 s: two 60 Hz frames into the clip the body
        // still shows mostly the standing pose it was given at the get-up, whose pelvis
        // and head lie one above the other (0.6 units apart flat in the face-up case that
        // was never laid over [observed: knockdown-player, 2026-11-11]).
        let keys = fnv_actor::idle_play::IdleKeys { length: 2.0, loop_range: None, blend_in: 0.2, blend_out: 0.2 };
        let mut play = fnv_actor::idle_play::IdlePlay::new(keys, Some(1));
        play.advance(2.0 / 60.0);
        assert!(play.weight() < 0.5, "{}", play.weight());
        let idle = Some(FormId(0x3BD9));
        assert!(!shown_in_full(Some((0x3BD9, None, play.weight())), idle));
        play.advance(0.2);
        assert!(shown_in_full(Some((0x3BD9, None, play.weight())), idle));
        // Another idle, a script's group, or nothing playing: not the get-up clip.
        assert!(!shown_in_full(Some((0x3BDA, None, 1.0)), idle));
        assert!(!shown_in_full(Some((0, Some(3), 1.0)), idle));
        assert!(!shown_in_full(None, idle));
        assert!(!shown_in_full(Some((0x3BD9, None, 1.0)), None));
    }

    pub(super) fn down(chase: Option<(Vec2, Option<Transform>)>, outside_view: bool, phase: Phase) -> PlayerKnockdown {
        let revive = chase.is_some();
        PlayerKnockdown {
            down: Some(Down {
                view: None,
                fell_from_ride: None,
                ridden: None,
                was_first: true,
                outside: false,
                outside_view,
                modded: true,
                body: None,
                phase,
                real: 0.0,
                held: None,
                chase,
                crash_cam: None,
                off_car: false,
                own_car: None,
                face_up: None,
                revive,
                slide_hold: false,
                slide_time: 0.0,
                lent: false,
            }),
            ..default()
        }
    }

    fn rising() -> Phase {
        Phase::Rising { idle: None, lay: None, aligned: false, frames: 0, since: 0.0, seen: false }
    }

    /// The others are told the side from when it is seen until the player is up.
    #[test]
    fn the_side_is_told_while_lying_and_getting_up() {
        for phase in [Phase::Lying, rising()] {
            let mut kd = down(None, true, phase);
            assert_eq!(kd.face_up(), None, "not seen yet");
            kd.down.as_mut().unwrap().face_up = Some(false);
            assert_eq!(kd.face_up(), Some(false));
            kd.down = None;
            assert_eq!(kd.face_up(), None, "up");
        }
    }

    #[test]
    fn a_second_fall_takes_the_bones_back_from_the_old_rise() {
        let mut kd = down(None, true, rising());
        kd.clip = Some(FormId(123));
        kd.hold = Some(PoseHold::new(std::iter::empty(), None));
        kd.relaid = true;
        assert!(!kd.fall_again(false));
        assert!(kd.active() && kd.clip.is_some() && kd.hold.is_some() && kd.relaid);
        assert!(kd.fall_again(true));
        assert!(!kd.active() && kd.clip.is_none() && kd.hold.is_none() && !kd.relaid);
        let mut lying = down(None, true, Phase::Lying);
        assert!(!lying.fall_again(true));
        assert!(lying.active());
    }

    /// The camera does not jump at a second fall: it goes on from the view that stayed while the player got up, or that
    /// followed the body. Once the third-person camera has the view again, it goes on from there.
    #[test]
    fn a_second_fall_goes_on_from_the_view_of_the_get_up() {
        let at = Transform::from_xyz(10.0, 20.0, 30.0);
        let mut kd = down(None, true, rising());
        kd.down.as_mut().unwrap().view = Some(at);
        kd.hold = Some(PoseHold::new(std::iter::empty(), None));
        assert!(kd.fall_again(true));
        assert_eq!(kd.fell_from_view, Some(at));
        kd.cancel_rise();
        assert_eq!(kd.fell_from_view, None);

        let mut kd = down(None, true, rising());
        kd.down.as_mut().unwrap().view = Some(at);
        assert!(kd.fall_again(true));
        assert_eq!(kd.fell_from_view, None, "the lying pose is gone: the third-person camera had it");

        let mut kd = down(Some((Vec2::NEG_Y, Some(at))), true, rising());
        assert!(kd.fall_again(true));
        assert_eq!(kd.fell_from_view, Some(at));
    }

    /// A code mod's camera has the view of a fall only when it asked and gives a place; when it lets go, lying, getting
    /// up or on the way back, the view goes on from where it was.
    #[test]
    fn a_mod_that_asks_has_the_view_of_a_fall_and_gives_it_back_without_a_jump() {
        let eye = Vec3::new(0.0, 110.0, 0.0);
        let at = Transform::from_xyz(30.0, 20.0, 5.0).with_rotation(Quat::from_rotation_z(0.3));
        // Not asked for, or no layer with a place: nothing changes.
        for (asked, placed) in [(false, true), (true, false), (false, false)] {
            let mut kd = down(None, true, Phase::Lying);
            kd.lends_view = asked;
            assert!(!kd.lend(placed, &at, Some(eye), 0.016));
            let d = kd.down.as_ref().unwrap();
            assert!(d.held.is_none() && d.view.is_none() && !d.lent);
        }
        // Lying: the view stays where the mod had it.
        let mut kd = down(None, true, Phase::Lying);
        kd.lends_view = true;
        assert!(kd.lend(true, &at, Some(eye), 0.016));
        assert_eq!(kd.down.as_ref().unwrap().held, Some(at));
        // Getting up: no cut to the third-person camera, which has it as before without a mod.
        kd.down.as_mut().unwrap().phase = rising();
        assert_eq!(kd.down.as_ref().unwrap().rising_view(false), Some(at));
        let mut own = down(None, true, rising());
        own.down.as_mut().unwrap().view = Some(at);
        assert_eq!(own.down.as_ref().unwrap().rising_view(true), Some(at));
        assert_eq!(own.down.as_ref().unwrap().rising_view(false), None);
        // Up: the way back begins where the mod lets go, however late.
        let from = Transform::from_xyz(200.0, 150.0, 0.0);
        let mut kd = PlayerKnockdown { leaving: Some(Leave { from, age: 0.5, outside: true, lent: 0.0 }), lends_view: true, ..default() };
        assert!(kd.lend(true, &at, Some(eye), 0.1));
        let leave = kd.leaving.unwrap();
        assert_eq!((leave.from, leave.age), (at, 0.0));
        let first = leave_view(eye, leave.from, Transform::from_translation(eye), 0.0);
        assert!(first.translation.distance(at.translation) < 0.1 && first.rotation.angle_between(at.rotation) < 0.01);
        // A layer that never goes away does not keep it for good.
        for _ in 0..25 {
            kd.lend(true, &at, Some(eye), 0.1);
        }
        assert!(kd.leaving.is_none());
        // A revive's camera follows the body whatever a mod asks.
        let mut kd = down(Some((Vec2::NEG_Y, None)), true, Phase::Lying);
        kd.lends_view = true;
        assert!(!kd.lend(true, &at, Some(eye), 0.016));
    }

    /// Revived from first person: the held controls keep the player's own view in first
    /// person (`ControlLocks::ALL` sets `Pov::First` every frame), yet the camera follows
    /// the body from outside while it lies and gets up, so the body is drawn as from
    /// outside and the first-person arms are not (#7449).
    #[test]
    fn a_revive_is_seen_from_outside_while_the_view_is_held_in_first_person() {
        let held = PlayerControl { pov: Pov::First, ..default() };
        assert!(!held.third_person_view(), "the locks' first person");
        let chase = Some((Vec2::NEG_Y, None));
        let lying = down(chase, true, Phase::Lying);
        assert!(lying.camera_outside() && lying.third_person_view(&held) && lying.hides_first_person());
        let rising = down(chase, true, Phase::Rising { idle: None, lay: None, aligned: false, frames: 0, since: 0.0, seen: false });
        assert!(rising.camera_outside() && rising.third_person_view(&held) && rising.hides_first_person(), "getting up");
        // Not knocked down: the player's own view.
        assert!(!PlayerKnockdown::default().third_person_view(&held));
        assert!(!PlayerKnockdown::default().hides_first_person());
        // Knockdown without a ragdoll/body in first person: stays at the eye, still hides
        // the first-person rig until up.
        let no_body = down(None, false, Phase::Lying);
        assert!(!no_body.camera_outside() && !no_body.third_person_view(&held) && no_body.hides_first_person());
        // Without code mods too: a revive is followed, another fall is left at the eye.
        let plain = |mut kd: PlayerKnockdown| {
            kd.down.as_mut().unwrap().modded = false;
            kd
        };
        let revived = plain(down(chase, true, Phase::Lying));
        assert!(revived.camera_outside() && revived.hides_first_person());
        assert!(!plain(down(None, false, Phase::Lying)).hides_first_person());
        let third = PlayerControl { pov: Pov::Third, ..default() };
        assert!(PlayerKnockdown::default().third_person_view(&third));
    }

    #[test]
    fn a_view_change_asked_for_on_the_way_out_does_not_ease_the_crash_camera() {
        use nvf_play::codemod_ride::RideCrash;
        use nvf_play::view_ease::ViewEase;
        let asked = |kd: PlayerKnockdown| {
            let mut app = App::new();
            let mut ease = ViewEase::default();
            ease.ask(0.7, true);
            app.insert_resource(kd).insert_resource(ease).add_systems(Update, cut_to_crash_camera);
            app.update();
            app.world().resource::<ViewEase>().busy()
        };
        let mut thrown = down(None, true, Phase::Lying);
        thrown.down.as_mut().unwrap().crash_cam = Some(CrashCamera::new(&RideCrash {
            pose: RidePose::default(),
            root: Entity::PLACEHOLDER,
            pivot: [0.0; 3],
            angvel: [0.0; 3],
            chassis: None,
            push_dir: [1.0, 0.0, 0.0],
            throw_dir: [1.0, 0.0],
        }));
        assert!(!asked(thrown));
        assert!(asked(PlayerKnockdown::default()), "on their feet the ask stands");
        assert!(asked(down(None, true, Phase::Lying)), "and in a knockdown without that camera");
    }

    /// The car dived from is no roof to go over (`codemod_vehicles::ragdoll_over_cars`) until the body is away from it.
    #[test]
    fn the_car_a_player_dives_from_is_left_until_they_are_away_from_it() {
        assert_eq!(PlayerKnockdown::default().leaving_car(), None);
        let mut kd = down(None, true, Phase::Lying);
        assert_eq!(kd.leaving_car(), None, "knocked down on foot or off a bike");
        kd.down.as_mut().unwrap().own_car = Some(Entity::PLACEHOLDER);
        assert_eq!(kd.leaving_car(), Some(Entity::PLACEHOLDER));
        kd.down.as_mut().unwrap().off_car = true;
        assert_eq!(kd.leaving_car(), None, "a car like any other again");
    }

    /// A dive out of a car at 28 mph: the lens starts well back and never climbs and sinks again.
    #[test]
    fn the_crash_camera_does_not_climb_over_the_car_the_player_dives_from() {
        use nvf_play::codemod_ride::RideCrash;
        for dt in [0.007_f32, 0.016, 0.033] {
            let mut phys = PhysState::default();
            let mut cam = CrashCamera::new(&RideCrash {
                pose: RidePose::default(),
                root: Entity::PLACEHOLDER,
                pivot: [0.0; 3],
                angvel: [0.0; 3],
                chassis: None,
                push_dir: [1.0, 0.0, 0.0],
                throw_dir: [0.195, -0.981],
            });
            let (mut at, mut fall, mut off) = (Vec3::new(0.0, 0.0, 62.0), 73.0, false);
            let mut car = CameraBlock { center: Vec3::new(-20.0, -10.0, 55.0), rot: Quat::IDENTITY, half: Vec3::new(130.0, 165.0, 52.0) };
            let other = CameraBlock { center: Vec3::new(5000.0, 0.0, 55.0), ..car };
            let mut view = Transform::from_translation(space::to_bevy([0.0, -5.0, 111.0]));
            let (mut last, mut climb) = (None::<f32>, 0.0_f32);
            for step in 0..(2.0 / dt) as usize {
                let mut blocks = vec![car, other];
                cam.wreck = Some(car);
                leave_own_car(&mut blocks, cam.wreck, at.to_array(), &mut off);
                assert_eq!(blocks.len(), if off { 2 } else { 1 }, "another car always counts");
                cam.update(&mut phys, at.to_array(), &blocks, dt, &mut view);
                let eye = Vec3::from(space::to_game(view.translation));
                if step == 0 {
                    assert!(eye.distance(at) > 250.0, "{dt}: starts at {eye:?}");
                }
                climb += last.map_or(0.0, |was| (eye.z - was).max(0.0));
                last = Some(eye.z);
                // Out of the car, down and sliding, the car driving on.
                if step == 1 {
                    at.x += 60.0;
                }
                fall -= 686.0 * dt;
                at.z = (at.z + fall * dt).max(12.0);
                let slide = 1.0 - step as f32 * dt / 2.0;
                at += Vec3::new(168.0, -843.0, 0.0) * slide * dt;
                car.center.y -= 843.0 * dt;
            }
            assert!(off, "{dt}: the car has gone");
            assert!(climb < 12.0, "{dt}: climbed {climb}");
        }
    }

    #[test]
    fn an_unsupported_getup_step_does_not_move_the_player() {
        let mut p = PhysState::default();
        let mut player = Player { feet: [0.0; 3], heading: 0.0, pitch: 0.0, eye_height: 100.0, body_eye: None, body_view: None, placed: None };
        let at = [2.0, 3.0, 50.0];
        player.feet = at;
        p.place_player(at, 1.0, 1.0);
        assert!(!move_on_support(&mut p, &mut player, [9.0, 3.0, 50.0]));
        assert_eq!(player.feet, at);
        assert_eq!(p.player.as_ref().unwrap().feet, at);
    }

    /// With no room under the body, a thrown player looks back the way they came first and
    /// never beyond the body; one not thrown looks all round.
    #[test]
    fn a_thrown_player_looks_for_room_back_the_way_they_came() {
        let feet = [100.0, 200.0, 5.0];
        let spots = up_spots(feet, Some([100.0, -800.0, 5.0]));
        assert!((spots[0][0] - 100.0).abs() < 0.1 && (spots[0][1] - 165.0).abs() < 0.1, "{:?}", spots[0]);
        assert!(spots.iter().all(|s| s[1] < feet[1] && s[2] == feet[2]));
        let all = up_spots(feet, None);
        assert!(all.iter().any(|s| s[1] > feet[1] + 30.0) && all.iter().any(|s| s[1] < feet[1] - 30.0));
    }

    /// A rider whose body came to lie on the fallen bike gets up on the ground beside it.
    #[test]
    fn a_thrown_rider_does_not_get_up_on_the_bike() {
        const BIKE: u32 = 501;
        let mut p = PhysState::default();
        assert!(p.world.add_static_box(500, [0.0, 0.0, -5.0], [500.0, 500.0, 5.0]));
        assert!(p.world.add_static_box(BIKE, [0.0, 0.0, 15.0], [70.0, 25.0, 15.0]));
        p.world.update_queries();
        let mut player = Player { feet: [0.0; 3], heading: 0.0, pitch: 0.0, eye_height: 100.0, body_eye: None, body_view: None, placed: None };
        let mut put = |p: &mut PhysState, at: [f32; 3]| {
            p.place_player(at, 60.0, 1000.0);
            player.feet = p.player.as_ref().unwrap().feet;
            assert!(stands_on(p, player.feet, Some(BIKE)) == (at[1] == 0.0), "{at:?}");
            let moved = stand_clear(p, &mut player, Some([0.0, 0.0, 0.0]), Some(BIKE));
            (player.feet, moved)
        };
        let (feet, moved) = put(&mut p, [10.0, 0.0, 40.0]);
        assert!(moved.is_some() && feet[2] < 10.0 && (feet[0].abs() > 70.0 || feet[1].abs() > 25.0), "{feet:?}");
        let (feet, moved) = put(&mut p, [10.0, 200.0, 40.0]);
        assert!(moved.is_none() && feet[1] == 200.0, "{feet:?}");
    }

    /// General knockdown (solo, co-op duel loser, bike crash): visibility stays outside
    /// with the first-person rig hidden across fall -> lying -> rising -> up, even while
    /// `ControlLocks::ALL` forces `Pov::First` every frame.
    #[test]
    fn visibility_state_across_fall_lying_rising_and_up() {
        use nvf_play::control::ControlLocks;
        use nvf_play::player::MoveIntent;

        let mut kd = PlayerKnockdown::default();
        let mut control = PlayerControl { pov: Pov::First, ..default() };
        let mut intent = MoveIntent::default();

        // Standing in first person before fall.
        assert!(!kd.active() && !kd.camera_outside() && !kd.hides_first_person());
        assert!(!kd.third_person_view(&control) && !kd.first_rig_hidden);

        // Fall: knockdown starts with a body (outside_view = true), locks force Pov::First.
        kd = down(None, true, Phase::Lying);
        control.knockdown_cam = true;
        kd.sync_first_rig_log(false);
        ControlLocks::ALL.apply(&mut intent, &mut control);
        assert_eq!(control.pov, Pov::First);
        assert!(kd.active() && kd.camera_outside() && kd.hides_first_person());
        assert!(control.third_person_view() && kd.third_person_view(&control));
        assert!(kd.first_rig_hidden);

        // Lying: stays outside and hidden under repeated ControlLocks::ALL frames.
        ControlLocks::ALL.apply(&mut intent, &mut control);
        kd.sync_first_rig_log(false);
        assert!(kd.camera_outside() && kd.hides_first_person() && kd.third_person_view(&control));
        assert!(kd.first_rig_hidden);

        // Rising (get-up idle on the third-person body): ragdoll is gone, locks still hold
        // Pov::First, yet view stays outside and first-person rig stays hidden.
        kd.down.as_mut().unwrap().phase = Phase::Rising {
            idle: Some(FormId(0x3BD9)),
            lay: None,
            aligned: false,
            frames: 0,
            since: 1.0,
            seen: true,
        };
        ControlLocks::ALL.apply(&mut intent, &mut control);
        kd.sync_first_rig_log(false);
        assert!(!kd.ragdolled());
        assert!(kd.camera_outside() && kd.hides_first_person());
        assert!(control.third_person_view() && kd.third_person_view(&control));
        assert!(kd.first_rig_hidden);

        // Up: get-up ends, view returns to first person, first-person rig is released.
        let d = kd.down.take().unwrap();
        control.knockdown_cam = false;
        d.view_back(&mut control);
        kd.sync_first_rig_log(false);
        assert!(!kd.active() && !kd.camera_outside() && !kd.hides_first_person());
        assert_eq!(control.pov, Pov::First);
        assert!(!control.third_person_view() && !kd.third_person_view(&control));
        assert!(!kd.first_rig_hidden);

        // Third-person knockdown returns cleanly to Pov::Third after get-up.
        let mut third_ctl = PlayerControl { pov: Pov::Third, ..default() };
        let mut third_kd = down(None, true, Phase::Lying);
        let d = third_kd.down.as_mut().unwrap();
        d.was_first = false;
        d.outside = true;
        third_ctl.knockdown_cam = true;
        ControlLocks::ALL.apply(&mut intent, &mut third_ctl);
        assert_eq!(third_ctl.pov, Pov::First);
        assert!(third_ctl.third_person_view() && third_kd.hides_first_person());
        let d = third_kd.down.take().unwrap();
        third_ctl.knockdown_cam = false;
        d.view_back(&mut third_ctl);
        assert_eq!(third_ctl.pov, Pov::Third);
        assert!(third_ctl.third_person_view() && !third_kd.hides_first_person());
    }

    #[test]
    fn the_getup_idles_are_named_by_side() {
        assert_eq!(GETUP_IDLES, ["GetUpFaceUp", "GetUpFaceDown"]);
        assert!(!PlayerKnockdown::default().active() && !PlayerKnockdown::default().ragdolled());
    }
}

#[cfg(test)]
mod headstand_tests {
    use super::*;

    #[test]
    fn a_rider_on_their_head_is_tipped_on_the_way_they_were_going() {
        let head = [10.0, 20.0, 5.0];
        let up = [12.0, 20.0, 45.0];
        // Going along y: the spin carries what is over the head along y.
        let spin = Vec3::from_array(tip_over(up, head, Vec2::new(0.0, 300.0)).unwrap());
        let carried = spin.cross(Vec3::from_array(up) - Vec3::from_array(head));
        assert!(carried.y > 100.0 && spin.z == 0.0, "{carried:?}");
        // Stopped: on over the way they lean.
        let spin = Vec3::from_array(tip_over(up, head, Vec2::ZERO).unwrap());
        assert!(spin.cross(Vec3::Z).x > 0.0);
        assert!(tip_over([12.0, 20.0, 25.0], head, Vec2::ZERO).is_none(), "lying, not on their head");
    }
}
