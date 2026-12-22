//! Other players stepping on and off a ride whose mod asked for it (`set-ride-swing`).
use super::*;
use crate::player_body::ride::swing::{between, Drawn};
use nvf_assets::anim_blend::Animator;

/// One player's body, as last drawn on foot and in the saddle.
struct Seen {
    seated: bool,
    /// The clips' pose under what was last written over it.
    base: Vec<Transform>,
    wrote: Vec<Transform>,
    ground: Option<Drawn>,
    seat: Option<Drawn>,
    seconds: f32,
    /// Seconds into the step under way.
    t: Option<f32>,
}

/// [design] Farther than this from the saddle, they did not step on or off it.
const NEAR: f32 = 160.0;

/// Runs once the seated bodies are locked to their seats.
pub fn swing_riders(
    time: Res<Time>,
    state: Res<VehiclePassengersState>,
    ride: Option<Res<nvf_play::codemod_ride::RideToggle>>,
    rigs: Query<(Entity, &ActorRig, Option<&VehicleSeatedPose>)>,
    mut transforms: Query<&mut Transform>,
    mut seen: Local<HashMap<Entity, Seen>>,
) {
    if !ride.is_some_and(|r| r.any_steps()) {
        seen.clear();
        return;
    }
    let players: BTreeSet<u32> = state.peer_refs.iter()
        .filter(|(peer, _)| **peer != state.local_peer_id).map(|(_, &actor)| actor).collect();
    seen.retain(|e, _| rigs.contains(*e));
    for (entity, rig, pose) in rigs.iter().filter(|(_, rig, _)| players.contains(&rig.reference)) {
        let Ok(&root) = transforms.get(entity) else { continue };
        let live: Vec<Transform> = rig.nodes.iter().enumerate()
            .map(|(i, &n)| if i == 0 { Transform::IDENTITY } else { transforms.get(n).copied().unwrap_or_default() })
            .collect();
        let seated = pose.is_some();
        let body = seen.entry(entity).or_insert_with(|| Seen {
            seated, base: live.clone(), wrote: Vec::new(), ground: None, seat: None, seconds: 0.0, t: None,
        });
        if body.base.len() != live.len() {
            body.base.clone_from(&live);
        }
        // A joint no clip moved still holds what the last step wrote.
        for (i, &now) in live.iter().enumerate() {
            if body.wrote.get(i) != Some(&now) {
                body.base[i] = now;
            }
        }
        body.wrote.clear();
        let now = Drawn { root, locals: body.base.clone() };
        if let Some(pose) = pose {
            body.seconds = pose.swing;
        }
        let (here, there) = if seated { (&mut body.seat, &body.ground) } else { (&mut body.ground, &body.seat) };
        if seated != body.seated {
            let near = there.as_ref().is_some_and(|d| d.root.translation.distance(root.translation) < NEAR);
            body.t = (near && body.seconds > 0.0).then_some(0.0);
            body.seated = seated;
        }
        *here = Some(now);
        let Some(t) = body.t.as_mut() else { continue };
        *t += time.delta_secs().min(0.05);
        let done = *t / body.seconds.max(0.01);
        if done >= 1.0 {
            body.t = None;
            // Whatever no clip moves goes back to its own place.
            write(&mut transforms, rig, &body.base);
            continue;
        }
        let (Some(ground), Some(seat)) = (&body.ground, &body.seat) else { continue };
        let mut a = Animator::new(rig.skel.clone(), rig.nodes.clone(), None);
        let on = if seated { done } else { 1.0 - done };
        let Some(swung) = between(&mut a, ground, seat, on) else { continue };
        if let Ok(mut root) = transforms.get_mut(entity) {
            *root = swung;
        }
        write(&mut transforms, rig, &a.locals);
        body.wrote.clone_from(&a.locals);
    }
}

fn write(transforms: &mut Query<&mut Transform>, rig: &ActorRig, locals: &[Transform]) {
    for (&node, &local) in rig.nodes.iter().zip(locals).skip(1) {
        if let Ok(mut t) = transforms.get_mut(node) {
            t.set_if_neq(local);
        }
    }
}
