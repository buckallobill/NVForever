//! The hands of a driver who is not the local player: another player's body, a companion or
//! an NPC sits by a clip, and holds its vehicle's `grip_l` and `grip_r` nodes with the arms the
//! player's own body has there. A model without them leaves the body to its clip.
//!
//! Another player at a bike's bars is posed whole, as their own game poses them: the clip is a chair's.
use super::*;
use crate::player_body::{ride::{hold_grips, seat_target, sit_at_the_bars}, ClipInfo, PlayerBody};
use crate::ragdoll::Corpse;
use nvf_assets::actor::PreparedSkeleton;
use nvf_assets::anim_blend::Animator;
use nvf_play::codemod_p4a::Phase4aBridge;
use nvf_play::codemod_ride::GripHold;

/// The grips of a vehicle's driver.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SeatGrips {
    vehicle: Entity,
    nodes: [Option<Entity>; 2],
    hands: [GripHold; 2],
    /// The rider's whole pose, for a player who drives a bike.
    pub(super) ride: Option<RidePose>,
}

impl SeatGrips {
    /// `None` for a model with no grips.
    pub(super) fn new(vehicle: Entity, nodes: [Option<Entity>; 2], hands: [GripHold; 2]) -> Option<Self> {
        nodes.iter().any(Option::is_some).then_some(Self { vehicle, nodes, hands, ride: None })
    }
}

/// Seconds the hands take from where the clip has them to the grips, and back.
const REACH: f32 = 0.35;

/// How far a body's hands are on the way to its grips, 0 to 1.
///
/// `was` is the last frame's, `left` the seconds until the body is where it is going while it gets
/// in or out. One simply put on a seat holds the wheel in its first picture, and one simply taken
/// off it lets go at once (`None`); any other reaches out as it sits down and lets go as it gets up.
fn reach(was: Option<f32>, holding: bool, left: Option<f32>, dt: f32) -> Option<f32> {
    let step = dt / REACH;
    match left {
        None if holding => Some(was.map_or(1.0, |w| (w + step).min(1.0))),
        None => None,
        Some(left) => {
            let was = was.unwrap_or(0.0);
            let now = if holding && left <= REACH { was + step } else { was - step }.clamp(0.0, 1.0);
            (holding || now > 0.0).then_some(now)
        }
    }
}

/// One body's hands on its grips.
struct Reaching {
    amount: f32,
    /// How each bone it moves is moved and turned from where the body itself has it.
    moved: Vec<Moved>,
}

/// A bone, how far it is moved and how it is turned; bone 0 is the body's root, moved in its own frame.
type Moved = (usize, Vec3, Quat);

/// A place `share` of the way from `own` to where `moved` puts the bone.
fn part_way(own: Transform, (bone, shift, turn): Moved, share: f32) -> Transform {
    let shift = if bone == 0 { own.rotation * shift } else { shift };
    Transform {
        translation: own.translation + shift * share,
        rotation: (own.rotation * Quat::IDENTITY.slerp(turn, share)).normalize(),
        scale: own.scale,
    }
}

/// What it takes to have the body `own`, which `stands` there, ride as `pose` has it. The hips stay where the body
/// has them: on the seat, or on their way to it. `None` for a body without a person's limbs.
fn ridden(
    skel: &Arc<PreparedSkeleton>, nodes: &[Entity], own: &[Transform], stands: Transform, pose: RidePose, curl: Option<&ClipInfo>,
) -> Option<Vec<Moved>> {
    let mut a = Animator::new(skel.clone(), nodes.to_vec(), None);
    let &pelvis = skel.by_name.get("Bip01 Pelvis")?;
    if a.locals.len() != own.len() {
        return None;
    }
    a.locals.copy_from_slice(own);
    let hips = stands.transform_point(a.model_space(pelvis).translation.into());
    let pose = RidePose { rider: pose.rider + hips - seat_target(pose), ..pose };
    let root = sit_at_the_bars(&mut a, pose, curl, stands.scale.x)?;
    let back = stands.rotation.inverse();
    let mut moved = vec![(0, back * (root.translation - stands.translation), back * root.rotation)];
    // A gun stays in the holster the body has it in, and what is no bone where it is.
    moved.extend(a.locals.iter().zip(own).enumerate().skip(1)
        .filter(|(i, (now, own))| {
            now != own && skel.names.get(*i).and_then(Option::as_deref).is_some_and(|n| n.starts_with("Bip01") && !n.contains("Weapon"))
        })
        .map(|(i, (now, own))| (i, now.translation - own.translation, own.rotation.inverse() * now.rotation)));
    Some(moved)
}

#[derive(Resource, Default)]
pub(crate) struct Hands {
    bodies: HashMap<Entity, Reaching>,
    original: Vec<(Entity, Transform)>,
}

/// What [`hold`] laid on the bones is for the picture only: gone before anything reads them.
pub(crate) fn restore(mut hands: ResMut<Hands>, mut transforms: Query<&mut Transform>) {
    for (entity, was) in hands.original.drain(..) {
        if let Ok(mut t) = transforms.get_mut(entity) {
            *t = was;
        }
    }
}

type Driver = (
    Entity,
    &'static ActorRig,
    Option<&'static VehicleSeatedPose>,
    Has<Corpse>,
    Has<crate::locomotion::Dying>,
);

/// Whose arms are posed by a mod, in this game or in the player's own.
#[derive(SystemParam)]
pub(crate) struct PosedArms<'w> {
    claims: Option<Res<'w, Phase4aBridge>>,
    riders: Option<Res<'w, crate::rider_pose::RiderPuppets>>,
}

#[derive(SystemParam)]
pub(crate) struct GripClip<'w> {
    body: Option<ResMut<'w, PlayerBody>>,
    parts: ResMut<'w, ActorParts>,
    models: ModelCtx<'w>,
}

/// Lay the hands of every seated driver on its grips, once the body is where it is drawn.
pub(crate) fn hold(
    time: Res<Time>,
    mut hands: ResMut<Hands>,
    ways: Option<Res<motion::History>>,
    (posed, mut clip): (PosedArms, GripClip),
    drivers: Query<Driver>,
    parents: Query<&ChildOf>,
    mut transforms: Query<&mut Transform>,
) {
    let grips_of = |seat: Option<&VehicleSeatedPose>| seat.and_then(|s| s.grips);
    if hands.bodies.is_empty() && !drivers.iter().any(|d| grips_of(d.2).is_some()) {
        return;
    }
    let mut claimed = crate::codemod_motion::mod_posed(posed.claims.as_deref(), "Bip01 L UpperArm");
    claimed.extend(crate::codemod_motion::mod_posed(posed.claims.as_deref(), "Bip01 R UpperArm"));
    if let Some(riders) = posed.riders.as_deref() {
        claimed.extend(riders.arms.iter().copied());
    }
    let mut ctx = ActorCtx { cache: &mut clip.parts, models: &mut clip.models };
    let curl = clip.body.as_deref_mut().and_then(|b| b.grip_clip(&mut ctx));
    let mut before = std::mem::take(&mut hands.bodies);
    for (root, rig, seat, corpse, dying) in &drivers {
        let was = before.remove(&root);
        let grips = grips_of(seat);
        if (was.is_none() && grips.is_none()) || corpse || dying || claimed.contains(&rig.reference) {
            continue;
        }
        let left = ways.as_deref().and_then(|w| w.on_its_way(root));
        let Some(amount) = reach(was.as_ref().map(|w| w.amount), grips.is_some(), left, time.delta_secs()) else { continue };
        if amount <= 0.0 {
            hands.bodies.insert(root, Reaching { amount, moved: Vec::new() });
            continue;
        }
        let own: Vec<Transform> = rig.nodes.iter().zip(&rig.skel.locals).enumerate()
            .map(|(i, (&node, &bind))| if i == 0 { bind } else { transforms.get(node).copied().unwrap_or(bind) })
            .collect();
        let Ok(&stands) = transforms.get(root) else { continue };
        let moved = match seat.zip(grips) {
            Some((seat, grips)) => {
                let at = |node: Option<Entity>| {
                    marker_world_bevy(grips.vehicle, node?, &transforms, &parents).map(|p| Vec3::from_array(space::to_game(p)))
                };
                let pose = RidePose {
                    rider: seat.marker,
                    bike_frame: seat.frame,
                    seconds: time.elapsed_secs(),
                    grips: grips.nodes.map(at),
                    hands: grips.hands,
                    ..grips.ride.unwrap_or_default()
                };
                let whole = grips.ride.and_then(|_| ridden(&rig.skel, &rig.nodes, &own, stands, pose, curl.as_deref()));
                if let Some(moved) = whole {
                    lay(&mut hands, &mut transforms, rig, &own, stands, (amount, moved));
                    continue;
                }
                let mut a = Animator::new(rig.skel.clone(), rig.nodes.clone(), None);
                if a.locals.len() != own.len() {
                    continue;
                }
                a.locals.copy_from_slice(&own);
                if !hold_grips(&mut a, stands, pose, curl.as_deref()) {
                    continue;
                }
                a.locals.iter().zip(&own).enumerate()
                    .filter(|(_, (now, own))| now != own)
                    .map(|(i, (now, own))| (i, now.translation - own.translation, own.rotation.inverse() * now.rotation))
                    .collect()
            }
            // Getting up: the hands leave the wheel for wherever the body has them.
            None => was.map(|w| w.moved).unwrap_or_default(),
        };
        lay(&mut hands, &mut transforms, rig, &own, stands, (amount, moved));
    }
}

/// Put `moved` on the body's bones, as far as it has come.
fn lay(hands: &mut Hands, transforms: &mut Query<&mut Transform>, rig: &ActorRig, own: &[Transform], stands: Transform, (amount, moved): (f32, Vec<Moved>)) {
    let share = smoothstep01(amount);
    for &bone in &moved {
        let Some((&node, own)) = rig.nodes.get(bone.0).zip(own.get(bone.0)) else { continue };
        if let Ok(mut t) = transforms.get_mut(node) {
            hands.original.push((node, *t));
            let to = part_way(if bone.0 == 0 { stands } else { *own }, bone, share);
            (t.translation, t.rotation) = (to.translation, to.rotation);
        }
    }
    if let Some(&root) = rig.nodes.first() {
        hands.bodies.insert(root, Reaching { amount, moved });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player_body::ride::rider_test_skeleton;

    /// Where every bone of a body is, game space.
    fn bones(skel: &Arc<PreparedSkeleton>, nodes: &[Entity], locals: &[Transform], root: Transform) -> Vec<Vec3> {
        let mut a = Animator::new(skel.clone(), nodes.to_vec(), None);
        a.locals.copy_from_slice(locals);
        (0..locals.len()).map(|i| root.transform_point(a.model_space(i).translation.into())).collect()
    }

    /// Standing, riding and leaning, a friend's body drawn from a chair's clip is bone for bone where their own game
    /// has it, and a chair's body with its hands on the bars is not.
    #[test]
    fn a_friend_at_the_bars_sits_as_on_their_own_screen() {
        let skel = rider_test_skeleton();
        let nodes = vec![Entity::PLACEHOLDER; skel.locals.len()];
        let bone = |name: &str| skel.by_name[name];
        // On a chair: the thighs out in front, the shins down.
        let mut chair = skel.locals.clone();
        for side in ["L", "R"] {
            chair[bone(&format!("Bip01 {side} Thigh"))].rotation = Quat::from_rotation_x(1.4);
            chair[bone(&format!("Bip01 {side} Calf"))].rotation = Quat::from_rotation_x(-1.4);
        }
        let ground = Vec3::new(80.0, 20.0, 0.0);
        for (what, lean, speed, left_ground) in [
            ("standing", 0.0, 0.0, Some((ground, 1.0))), ("riding", 0.0, 900.0, None), ("leaning", 0.5, 900.0, None),
        ] {
            let frame = Quat::from_rotation_z(0.7) * Quat::from_rotation_y(lean);
            let origin = Vec3::new(100.0, 40.0, 0.0);
            let at = |x: f32, y: f32, z: f32| Some(origin + frame * Vec3::new(x, y, z));
            let rider = origin + frame * Vec3::new(0.0, -10.0, 55.0);
            let pose = RidePose {
                bike_origin: origin, rider, bike_frame: frame, left_ground,
                grips: [at(-24.0, 30.0, 75.0), at(24.0, 30.0, 75.0)],
                pegs: [at(-14.0, -8.0, 22.0), at(14.0, -8.0, 22.0)],
                ..default()
            }.at_the_bars(bike_rotation_from_frame(frame), speed, (0.0, 0.0), 2.0);

            let mut own = Animator::new(skel.clone(), nodes.clone(), None);
            let own_root = sit_at_the_bars(&mut own, pose, None, 1.0).unwrap();
            let theirs = bones(&skel, &nodes, &own.locals, own_root);

            let hip = {
                let mut a = Animator::new(skel.clone(), nodes.clone(), None);
                a.locals.copy_from_slice(&chair);
                a.model_space(bone("Bip01 Pelvis")).translation.into()
            };
            let mut stands = Transform::IDENTITY;
            align_seated_root(&mut stands, hip, rider, frame);
            let knee = bone("Bip01 L Calf");
            let sat = bones(&skel, &nodes, &chair, stands);
            assert!(sat[knee].distance(theirs[knee]) > 5.0, "{what}: a chair's knees are elsewhere");

            let moved = ridden(&skel, &nodes, &chair, stands, pose, None).unwrap();
            let lay = |share: f32| {
                let (mut locals, mut root) = (chair.clone(), stands);
                for &m in &moved {
                    if m.0 == 0 { root = part_way(stands, m, share) } else { locals[m.0] = part_way(chair[m.0], m, share) }
                }
                bones(&skel, &nodes, &locals, root)
            };
            for (i, (drawn, theirs)) in lay(1.0).iter().zip(&theirs).enumerate() {
                assert!(drawn.distance(*theirs) < 0.05, "{what}: {:?} at {drawn}, theirs {theirs}", skel.names[i]);
            }
            // On the way there the hips stay on the seat.
            let pelvis = bone("Bip01 Pelvis");
            assert!(lay(0.5)[pelvis].distance(sat[pelvis]) < 0.5, "{what}: half way");
        }
    }

    #[test]
    fn hands_are_on_the_wheel_at_once_or_reach_for_it_without_a_jump() {
        let dt = 1.0 / 60.0;
        let step = dt / REACH;
        assert_eq!(reach(None, true, None, dt), Some(1.0), "put on the seat");
        assert_eq!(reach(Some(1.0), false, None, dt), None, "taken off it");
        // Getting in over a second: nothing until the seat is near, then all the way.
        let (mut was, mut left) = (None, 1.0_f32);
        let mut shown = vec![0.0];
        for _ in 0..120 {
            was = reach(was, true, (left > 0.0).then_some(left), dt);
            if left > REACH + dt {
                assert_eq!(was, Some(0.0), "{left} s from the seat");
            }
            shown.push(was.unwrap());
            left -= dt;
        }
        assert_eq!(was, Some(1.0));
        // Getting out again: back the same way, and then forgotten.
        let mut left = 1.0_f32;
        while let Some(now) = reach(was, false, Some(left), dt) {
            shown.push(now);
            was = Some(now);
            left -= dt;
        }
        assert!(left > 1.0 - REACH - 3.0 * dt, "{left}");
        assert!(shown.windows(2).all(|w| (w[1] - w[0]).abs() <= step + 1e-5), "{shown:?}");
    }
}
