//! The hands of a driver who is not the local player: another player's body, a companion or
//! an NPC sits by a clip, and holds its vehicle's `grip_l` and `grip_r` nodes with the arms the
//! player's own body has there. A model without them leaves the body to its clip.
use super::*;
use crate::player_body::{ride::hold_grips, PlayerBody};
use crate::ragdoll::Corpse;
use nvf_assets::anim_blend::Animator;
use nvf_play::codemod_p4a::Phase4aBridge;
use nvf_play::codemod_ride::GripHold;

/// The grips of a vehicle's driver.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SeatGrips {
    vehicle: Entity,
    nodes: [Option<Entity>; 2],
    hands: [GripHold; 2],
}

impl SeatGrips {
    /// `None` for a model with no grips.
    pub(super) fn new(vehicle: Entity, nodes: [Option<Entity>; 2], hands: [GripHold; 2]) -> Option<Self> {
        nodes.iter().any(Option::is_some).then_some(Self { vehicle, nodes, hands })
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
    moved: Vec<(usize, Vec3, Quat)>,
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
        let moved = match seat.zip(grips) {
            Some((seat, grips)) => {
                let Ok(&stands) = transforms.get(root) else { continue };
                let at = |node: Option<Entity>| {
                    marker_world_bevy(grips.vehicle, node?, &transforms, &parents).map(|p| Vec3::from_array(space::to_game(p)))
                };
                let pose = RidePose {
                    rider: seat.marker,
                    bike_frame: seat.frame,
                    seconds: time.elapsed_secs(),
                    grips: grips.nodes.map(at),
                    hands: grips.hands,
                    ..default()
                };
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
        let share = smoothstep01(amount);
        for &(i, shift, turn) in &moved {
            let Some((&node, own)) = rig.nodes.get(i).zip(own.get(i)) else { continue };
            if let Ok(mut t) = transforms.get_mut(node) {
                hands.original.push((node, *t));
                t.translation = own.translation + shift * share;
                t.rotation = (own.rotation * Quat::IDENTITY.slerp(turn, share)).normalize();
            }
        }
        hands.bodies.insert(root, Reaching { amount, moved });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
