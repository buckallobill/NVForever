//! A pose a mod holds on a player, as the other players' copies of it draw it.
//!
//! Any code mod that claims the local player's pose (a rider on a mount, a driver, a
//! passenger) writes bone rotations on the player's body for the local game only. This
//! module takes the final bones of that claim ([`OutgoingRiderPose`], filled by
//! `codemod_motion`), the co-op state sends them ([`nvf_coop::net::RiderPose`]), and the
//! receiving side lays them on the stand-in of that player ([`apply_rider_poses`]) through
//! the same bone-override path a mod's pose uses, with the stand-in's own walking legs, foot
//! placement and head turning set aside while it rides ([`RiderPuppets`]). Nothing here knows
//! what a mount is: a car or a bike claim goes the same way.
//!
//! A player who falls from such a pose stops sending it as it falls. Their copy keeps the pose
//! drawn last until its ragdoll has the bones ([`Kept`]), as this game's own bodies do
//! (`codemod_motion::hold_fallen`): else it stood up for a frame and fell from there.

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use nvf_assets::actor::LiveSkeleton;
use nvf_assets::bone_overrides::{BoneOverrideSystems, BoneOverrides};
use nvf_coop::net::{pose_bone_id, pose_bone_name, RiderPose, MAX_POSE_BONES};

/// The bone whose translation carries the root offset.
const ROOT_BONE: &str = "Bip01 Pelvis";
/// The bone above both the pelvis and the spine. A pose that moves the whole body moves
/// this one, and then the pose's root offset is its offset.
const CARRIER_BONE: &str = "Bip01 NonAccum";
/// The skeleton's base, above the carrier. A body's own animation holds it where it is; a mod
/// may write it at its bind place (raised and turned), and hang the carrier from there.
const BASE_BONE: &str = "Bip01";
/// Game units a bone has to be from its rest place to count as moved.
const MOVED: f32 = 0.05;
/// The override key the stand-ins' poses are written under.
const KEY: &str = "coop-rider-pose";

/// The local player's claimed pose this frame, for the co-op state to send. `None` while no
/// mod claims the player's pose.
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub(crate) struct OutgoingRiderPose(pub Option<RiderPose>);

/// The references of the stand-ins that ride (their state says so and a pose is being laid on
/// them): the engine's own foot placement and head turning leave them alone.
#[derive(Resource, Default, Debug, Clone, PartialEq, Eq)]
pub(crate) struct RiderPuppets {
    pub legs: HashSet<u32>,
    pub heads: HashSet<u32>,
    pub arms: HashSet<u32>,
    active: bool,
}

/// The pose drawn last on a copy, for the fall that may come next.
pub(crate) struct Kept {
    root: Entity,
    pose: RiderPose,
    laid: Vec<(u32, Transform)>,
    /// Seconds since it was drawn, while the copy has not fallen.
    idle: f32,
    /// Frames of game time it has been drawn on the fallen copy.
    frames: u32,
}

/// Seconds after the last pose in which a fall still starts from it: the end of the pose and
/// the fall can come in two states [design].
const FALL_COMES_WITHIN: f32 = 0.1;

/// What becomes of a [`Kept`] pose its player no longer sends.
#[derive(Debug, PartialEq, Eq)]
enum After {
    /// The copy fell and its ragdoll has not started: drawn on.
    Draw,
    /// Not fallen (yet).
    Wait,
    Drop,
}

impl Kept {
    /// `body`: the copy's corpse, `(live, laid_out)`, when it has one.
    fn after(&mut self, fell: bool, body: Option<(bool, bool)>, dt: f32) -> After {
        if !fell {
            self.idle += dt;
            return if self.frames == 0 && self.idle <= FALL_COMES_WITHIN { After::Wait } else { After::Drop };
        }
        if !crate::codemod_motion::keeps_fallen_pose(body, self.frames) {
            return After::Drop;
        }
        // No game time passes in a menu: no ragdoll starts meanwhile either.
        self.frames += u32::from(dt > 0.0);
        After::Draw
    }
}

/// One bone of a body: its index, name and rest transform.
pub(crate) type BodyBone<'a> = (u32, &'a str, Transform);

/// The carrier as it sits under the base's bind place: what the mod's pose, hung from
/// whatever base it wrote (`base`), looks like on a body whose base is at bind (`bind`).
fn under_bind_base(bind: Transform, base: Transform, carrier: Transform) -> Transform {
    let back = bind.rotation.inverse();
    Transform {
        translation: back * (base.translation + base.rotation * carrier.translation - bind.translation),
        rotation: (back * base.rotation * carrier.rotation).normalize(),
        scale: carrier.scale,
    }
}

/// The pose to send from the bones a mod wrote this frame: `(bone name, local transform)`.
/// The root offset is one bone's translation against its rest place (`rest_of` gives a
/// bone's rest transform by name), so the other side lays the same place whatever its
/// animation is: the carrier's when the pose is carried there (the pose then lists the
/// carrier), the pelvis's otherwise (the carrier is then left out). Bones the wire has no id
/// for are left out (the rest of the body keeps the engine's own animation on the other
/// side). `None` when nothing is left.
///
/// The base itself is never sent. A carried pose is sent against the base's bind place, and
/// the other side puts its copy's base there ([`locals_to_lay`]).
pub(crate) fn pose_to_send<'a>(writes: impl IntoIterator<Item = (&'a str, Transform)>, rest_of: impl Fn(&str) -> Option<Transform>) -> Option<RiderPose> {
    let mut bones: Vec<(u8, [f32; 4])> = Vec::new();
    let (mut pelvis, mut carrier, mut carrier_local, mut base) = (None, None, None, None);
    for (name, local) in writes {
        if name == BASE_BONE {
            base = Some(local);
        }
        let Some(id) = pose_bone_id(name) else { continue };
        if name == ROOT_BONE {
            pelvis = rest_of(name).map(|rest| local.translation - rest.translation);
        } else if name == CARRIER_BONE {
            carrier = rest_of(name).map(|rest| local.translation - rest.translation);
            carrier_local = Some(local);
        }
        bones.push((id, local.rotation.to_array()));
    }
    let moved = |offset: Option<Vec3>| offset.is_some_and(|o| !o.is_finite() || o.length() > MOVED);
    let root = if carrier.is_some() && (moved(carrier) || !moved(pelvis)) {
        let under = carrier_local.map(|local| {
            under_bind_base(rest_of(BASE_BONE).unwrap_or(Transform::IDENTITY), base.unwrap_or(Transform::IDENTITY), local)
        });
        if let (Some(under), Some(id)) = (under, pose_bone_id(CARRIER_BONE)) {
            if let Some(bone) = bones.iter_mut().find(|(b, _)| *b == id) {
                bone.1 = under.rotation.to_array();
            }
        }
        under.and_then(|u| rest_of(CARRIER_BONE).map(|rest| u.translation - rest.translation))
    } else {
        let id = pose_bone_id(CARRIER_BONE);
        bones.retain(|(b, _)| Some(*b) != id);
        pelvis
    };
    bones.sort_by_key(|(id, _)| *id);
    // Never the base: the other body's animation already has its turn, on the carrier.
    if let Some(id) = pose_bone_id(BASE_BONE) {
        bones.retain(|(b, _)| *b != id);
    }
    bones.truncate(MAX_POSE_BONES);
    RiderPose::new(root.unwrap_or(Vec3::ZERO).to_array(), 0.0, &bones)
}

/// The local transforms to lay on a body for `pose`: for each carried bone the body has, the
/// pose's rotation on the transform the body has now (`current`), the root bone's place
/// moved by the pose's root offset from its rest place.
pub(crate) fn locals_to_lay<'a>(pose: &RiderPose, body: impl IntoIterator<Item = BodyBone<'a>>, current: impl Fn(u32) -> Option<Transform>) -> Vec<(u32, Transform)> {
    let body: Vec<BodyBone> = body.into_iter().collect();
    let offset = Vec3::from_array(pose.root_offset());
    let carried = pose.bones().iter().any(|b| pose_bone_name(b.bone) == Some(CARRIER_BONE));
    let root_bone = if carried { CARRIER_BONE } else { ROOT_BONE };
    // A carried pose is relative to the base at bind, which the body's animation does not
    // hold it at.
    let base = body.iter().find(|(_, n, _)| carried && *n == BASE_BONE).map(|&(index, _, rest)| (index, rest));
    let mut laid: Vec<(u32, Transform)> = pose.bones()
        .iter()
        .filter_map(|pb| {
            let name = pose_bone_name(pb.bone)?;
            let &(index, _, rest) = body.iter().find(|(_, n, _)| *n == name)?;
            let mut local = current(index).unwrap_or(rest);
            let rotation = Quat::from_array(pb.rotation());
            local.rotation = if rotation.is_finite() { rotation.normalize() } else { return None };
            if name == root_bone {
                local.translation = rest.translation + offset;
            } else if name == ROOT_BONE {
                // The carrier holds the move: the pelvis sits where the body has it at rest.
                local.translation = rest.translation;
            }
            Some((index, local))
        })
        .collect();
    if let Some((base_index, bind)) = base {
        laid.retain(|(index, _)| *index != base_index);
        laid.push((base_index, bind));
    }
    laid
}

/// The bones [`trace_line`] writes out: enough to see how evenly a laid pose moves.
const TRACED: [&str; 4] = ["Bip01 Spine", "Bip01 Head", "Bip01 R UpperArm", "Bip01 R Thigh"];

/// One riding stand-in's pose as it is laid this frame (`NVF_INTERP_TRACE=1`): the frame,
/// its time, the player, the root offset and the rotations of the [`TRACED`] bones.
fn trace_line(frame: u32, at: f32, peer: impl std::fmt::Display, pose: &RiderPose) -> String {
    let [x, y, z] = pose.root_offset();
    let mut line = format!("rider-pose-trace frame={frame} at={at:.5} peer={peer} root={x:.3},{y:.3},{z:.3}");
    for bone in pose.bones() {
        let Some(name) = pose_bone_name(bone.bone).filter(|n| TRACED.contains(n)) else { continue };
        let [a, b, c, d] = bone.rotation();
        line.push_str(&format!(" {}={a:.5},{b:.5},{c:.5},{d:.5}", name.replace(' ', "_")));
    }
    line
}

/// Draw `laid` on the body `root` of `actor`, whose own legs, head and arms leave the bones
/// `pose` holds alone.
fn lay(overrides: &mut BoneOverrides, riding: &mut RiderPuppets, actor: u32, root: Entity, pose: &RiderPose, laid: &[(u32, Transform)]) {
    for &(bone, local) in laid {
        overrides.set_local_override(KEY, 0, root, bone, local);
    }
    riding.active = true;
    if pose.controls_legs() { riding.legs.insert(actor); }
    if pose.bones().iter().any(|b| pose_bone_name(b.bone) == Some("Bip01 Head")) {
        riding.heads.insert(actor);
    }
    if pose.bones().iter().any(|b| matches!(pose_bone_name(b.bone), Some("Bip01 L UpperArm" | "Bip01 R UpperArm"))) {
        riding.arms.insert(actor);
    }
}

/// Lay each riding stand-in's pose on its body, after the engine's own animation and before
/// the overrides are applied, through the bone-override path a mod's pose uses.
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_rider_poses(
    time: Res<Time>,
    coop: Option<Res<crate::coop::Coop>>,
    script: Option<Res<nvf_play::script::ScriptState>>,
    (skeletons, corpses): (Query<&LiveSkeleton>, Query<&crate::ragdoll::Corpse>),
    overrides: Option<ResMut<BoneOverrides>>,
    mut riders: ResMut<RiderPuppets>,
    frame: Option<Res<bevy::diagnostic::FrameCount>>,
    mut tracing: Local<Option<bool>>,
    mut kept: Local<HashMap<u32, Kept>>,
) {
    let Some(mut overrides) = overrides else { return };
    if !riders.active && !coop.as_deref().is_some_and(crate::coop::Coop::pose_linked) { return; }
    overrides.clear_mod(KEY);
    let mut riding = RiderPuppets::default();
    if let Some(coop) = coop.filter(|c| c.pose_linked()) {
        let now = time.elapsed_secs();
        let mut now_laid = HashSet::new();
        for (&id, root, pose) in coop.riding_poses(now) {
            let Ok(skeleton) = skeletons.get(root) else { continue };
            // Fallen already: its ragdoll has the bones.
            if corpses.get(root).is_ok_and(|c| c.live) { continue; }
            let body = skeleton.bones().filter_map(|(i, b)| Some((i, b.name.as_deref()?, b.bind)));
            overrides.track_actor(root);
            if *tracing.get_or_insert_with(|| std::env::var_os("NVF_INTERP_TRACE").is_some_and(|v| v == "1")) {
                info!("{}", trace_line(frame.as_deref().map_or(0, |f| f.0), now, id, &pose));
            }
            let laid = locals_to_lay(&pose, body, |i| overrides.local_transform(root, i));
            let actor = coop.puppet_reference(id);
            lay(&mut overrides, &mut riding, actor, root, &pose, &laid);
            now_laid.insert(actor);
            kept.insert(actor, Kept { root, pose, laid, idle: 0.0, frames: 0 });
        }
        let rt = script.as_deref().and_then(|s| s.rt.as_ref());
        let dt = time.delta_secs();
        kept.retain(|&actor, k| {
            if now_laid.contains(&actor) { return true; }
            let r = fnv_sim::FormId(actor);
            let fell = rt.is_some_and(|rt| rt.game.is_dead(r) || rt.game.knockout(r).is_some_and(|k| k.lying()));
            let body = corpses.get(k.root).ok().map(|c| (c.live, c.laid_out));
            if !skeletons.contains(k.root) { return false; }
            let first = k.frames == 0;
            match k.after(fell, body, dt) {
                After::Draw => {
                    if first {
                        info!("co-op: {actor:08X} falls from the pose drawn last ({} bones)", k.laid.len());
                    }
                    overrides.track_actor(k.root);
                    lay(&mut overrides, &mut riding, actor, k.root, &k.pose, &k.laid);
                    true
                }
                After::Wait => {
                    riding.active = true;
                    true
                }
                After::Drop => false,
            }
        });
    } else {
        kept.clear();
    }
    if *riders != riding {
        *riders = riding;
    }
}

pub(crate) struct RiderPosePlugin;

impl Plugin for RiderPosePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<OutgoingRiderPose>()
            .init_resource::<RiderPuppets>()
            .add_systems(PostUpdate, apply_rider_poses.in_set(BoneOverrideSystems::Visual));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rest() -> Vec<(String, Transform)> {
        ["Bip01 Pelvis", "Bip01 Spine1", "Bip01 Head", "Bip01 L Thigh", "Bip01 Weapon", "Bip01 R Hand"]
            .iter()
            .enumerate()
            .map(|(i, n)| (n.to_string(), Transform::from_translation(Vec3::new(0.0, i as f32, 3.0 + i as f32))))
            .collect()
    }

    #[test]
    fn a_copy_that_falls_keeps_the_pose_drawn_last_until_its_ragdoll_starts() {
        let kept = || Kept {
            root: Entity::PLACEHOLDER,
            pose: RiderPose::new([0.0; 3], 0.0, &[(pose_bone_id("Bip01 Head").unwrap(), [0.0, 0.0, 0.0, 1.0])]).unwrap(),
            laid: Vec::new(),
            idle: 0.0,
            frames: 0,
        };
        let dt = 1.0 / 60.0;
        let mut k = kept();
        assert_eq!(k.after(true, None, dt), After::Draw, "its body comes the frame after");
        assert_eq!(k.after(true, Some((false, false)), dt), After::Draw);
        assert_eq!(k.after(true, Some((true, false)), dt), After::Drop, "the ragdoll has the bones");
        // The pose ends a state before the fall.
        let mut k = kept();
        assert_eq!(k.after(false, None, dt), After::Wait);
        assert_eq!(k.after(true, Some((false, false)), dt), After::Draw);
        // Got off and on their own feet: a later fall is from there.
        let mut k = kept();
        assert_eq!(k.after(false, None, 0.2), After::Drop);
        // Shown lying without a ragdoll, or one that never starts.
        assert_eq!(kept().after(true, Some((false, true)), dt), After::Drop);
        let mut k = kept();
        assert!((0..60).any(|_| k.after(true, Some((false, false)), dt) == After::Drop));
    }

    fn body(rest: &[(String, Transform)]) -> Vec<BodyBone<'_>> {
        rest.iter().enumerate().map(|(i, (n, t))| (i as u32, n.as_str(), *t)).collect()
    }

    #[test]
    fn a_claimed_pose_goes_across_and_lays_the_same_bones() {
        let rest = rest();
        let rest_of = |n: &str| rest.iter().find(|(m, _)| m == n).map(|(_, t)| *t);
        let written = [
            ("Bip01 Spine1", Transform::from_rotation(Quat::from_rotation_x(0.4))),
            ("Bip01 Head", Transform::from_rotation(Quat::from_euler(EulerRot::XYZ, 0.2, -0.3, 0.9))),
            ("Bip01 Pelvis", Transform { translation: Vec3::new(2.0, 0.0 + 0.5, 3.0 - 6.25), rotation: Quat::from_rotation_z(-1.2), scale: Vec3::ONE }),
            ("Bip01 Weapon", Transform::from_rotation(Quat::from_rotation_y(1.0))),
        ];
        let pose = pose_to_send(written.iter().copied(), rest_of).unwrap();
        assert_eq!(pose.bones().len(), 3, "a bone the wire has no id for is left out");
        let ids: Vec<u8> = pose.bones().iter().map(|b| b.bone).collect();
        assert!(ids.windows(2).all(|w| w[0] < w[1]), "in the table's order");
        // Lay it on a body whose animation has moved the bones elsewhere.
        let moved = |i: u32| Some(Transform::from_translation(Vec3::splat(9.0 + i as f32)).with_scale(Vec3::splat(1.1)));
        let laid = locals_to_lay(&pose, body(&rest), moved);
        assert_eq!(laid.len(), 3);
        for (index, local) in laid {
            let name = &rest[index as usize].0;
            let want = written.iter().find(|(n, _)| n == name).unwrap().1;
            assert!(want.rotation.dot(local.rotation).abs() > 0.99999, "{name}: rotation");
            assert_eq!(local.scale, Vec3::splat(1.1), "{name}: scale as the body has it");
            if name == ROOT_BONE {
                assert!(local.translation.distance(want.translation) < 0.1, "root place: {:?} vs {:?}", local.translation, want.translation);
            } else {
                assert_eq!(local.translation, Vec3::splat(9.0 + index as f32), "{name}: its own place");
            }
        }
    }

    #[test]
    fn nothing_to_send_when_no_wire_bone_was_written_or_the_pose_is_not_finite() {
        let rest = rest();
        let rest_of = |n: &str| rest.iter().find(|(m, _)| m == n).map(|(_, t)| *t);
        assert!(pose_to_send([("Bip01 Weapon", Transform::IDENTITY)], rest_of).is_none());
        assert!(pose_to_send([], rest_of).is_none());
        let nan = Transform { translation: Vec3::NAN, ..Transform::IDENTITY };
        assert!(pose_to_send([("Bip01 Pelvis", nan)], rest_of).is_none(), "a root that is not finite is no pose");
    }

    #[test]
    fn a_body_missing_a_bone_skips_it() {
        let rest = rest();
        let pose = RiderPose::new([0.0; 3], 0.0, &[(pose_bone_id("Bip01 L Calf").unwrap(), [0.0, 0.0, 0.0, 1.0]), (pose_bone_id("Bip01 Head").unwrap(), [0.0, 0.0, 0.0, 1.0])]).unwrap();
        let laid = locals_to_lay(&pose, body(&rest), |_| None);
        assert_eq!(laid.len(), 1);
        assert_eq!(laid[0].0, 2);
    }

    #[test]
    fn a_pose_carried_above_the_pelvis_takes_the_spine_with_it() {
        let rest: Vec<(String, Transform)> = ["Bip01 NonAccum", "Bip01 Pelvis", "Bip01 Spine"]
            .iter()
            .enumerate()
            .map(|(i, n)| (n.to_string(), Transform::from_translation(Vec3::new(0.0, 0.0, 60.0 - 20.0 * i as f32))))
            .collect();
        let rest_of = |n: &str| rest.iter().find(|(m, _)| m == n).map(|(_, t)| *t);
        let drop = Vec3::new(3.0, -2.0, -48.0);
        let carried = Transform { translation: rest[0].1.translation + drop, ..Transform::IDENTITY };
        let written = [("Bip01 NonAccum", carried), ("Bip01 Pelvis", rest[1].1), ("Bip01 Spine", rest[2].1)];
        let pose = pose_to_send(written.iter().copied(), rest_of).unwrap();
        let bob = |i: u32| Some(Transform::from_translation(rest[i as usize].1.translation + Vec3::Z * 5.0));
        let laid = locals_to_lay(&pose, body(&rest), bob);
        let at = |i: u32| laid.iter().find(|(b, _)| *b == i).unwrap().1.translation;
        assert!(at(0).distance(carried.translation) < 0.1, "carrier: {:?}", at(0));
        assert_eq!(at(1), rest[1].1.translation, "the pelvis does not take the body's own bob");
        assert_eq!(at(2), rest[2].1.translation + Vec3::Z * 5.0, "the spine keeps its place on the carrier");
    }

    #[test]
    fn a_seated_player_is_drawn_at_the_seat_on_another_players_copy() {
        // The human skeleton: the base raised and turned a quarter at bind, the carrier and
        // the pelvis at its origin; the game's own animation holds the base at identity.
        // The same two functions serve a host seen by a guest and a guest seen by the host.
        let bind = Transform { translation: Vec3::new(0.0, 0.66, 67.77), rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), scale: Vec3::ONE };
        let rest = [("Bip01", bind), ("Bip01 NonAccum", Transform::IDENTITY), ("Bip01 Pelvis", Transform::IDENTITY)];
        let rest_of = |n: &str| rest.iter().find(|(m, _)| *m == n).map(|(_, t)| *t);
        let turn = |x: f32, z: f32| Quat::from_rotation_z(z) * Quat::from_rotation_x(x);
        let at = |x: f32, y: f32, z: f32, rotation: Quat| Transform { translation: Vec3::new(x, y, z), rotation, scale: Vec3::ONE };
        // (seat, the base the mod writes, its carrier, its pelvis)
        let seats: [(&str, Option<Transform>, Option<Transform>, Transform); 5] = [
            ("horse", Some(bind), Some(at(3.0, -2.0, -60.0, turn(0.4, 0.0))), Transform::IDENTITY),
            ("bike", Some(bind), Some(at(-8.0, 1.0, -92.0, turn(0.7, -1.5))), at(0.0, 0.0, 0.0, turn(0.2, 0.0))),
            ("car", Some(bind), Some(at(18.0, -24.0, -100.0, turn(-0.1, -1.6))), Transform::IDENTITY),
            ("tank", None, Some(at(0.0, 12.0, 96.0, turn(0.0, 2.0))), Transform::IDENTITY),
            ("pelvis only", None, None, at(2.0, 1.0, -30.0, turn(0.3, 0.5))),
        ];
        for (seat, base, carrier, pelvis) in seats {
            let mut writes = vec![("Bip01 Pelvis", pelvis)];
            writes.extend(carrier.map(|t| ("Bip01 NonAccum", t)));
            writes.extend(base.map(|t| ("Bip01", t)));
            let want = base.unwrap_or(Transform::IDENTITY) * carrier.unwrap_or(Transform::IDENTITY) * pelvis;
            let pose = pose_to_send(writes, rest_of).unwrap();
            assert!(pose.bones().iter().all(|b| pose_bone_name(b.bone) != Some("Bip01")), "{seat}: the base is not sent");
            let body = rest.iter().enumerate().map(|(i, (n, t))| (i as u32, *n, *t));
            let laid = locals_to_lay(&pose, body, |_| Some(Transform::IDENTITY));
            let drawn = |i: u32| laid.iter().find(|(b, _)| *b == i).map_or(Transform::IDENTITY, |(_, t)| *t);
            let got = drawn(0) * drawn(1) * drawn(2);
            assert!(got.translation.distance(want.translation) < 0.5, "{seat}: drawn {:?}, seat {:?}", got.translation, want.translation);
            assert!(got.rotation.dot(want.rotation).abs() > 0.999, "{seat}: turned {:?}, seat {:?}", got.rotation, want.rotation);
        }
        // Nor with the pelvis alone, over a base the mod wrote.
        let pose = pose_to_send([("Bip01", bind), ("Bip01 Pelvis", at(2.0, 1.0, -30.0, turn(0.3, 0.5)))], rest_of).unwrap();
        assert!(pose.bones().iter().all(|b| pose_bone_name(b.bone) != Some("Bip01")), "the base is not sent");
    }

    #[test]
    fn a_traced_pose_names_its_frame_player_and_head() {
        let head = pose_bone_id("Bip01 Head").expect("the head crosses the wire");
        let pose = RiderPose::new([0.0, 0.0, 0.0], 0.0, &[(head, [0.0, 0.0, 0.0, 1.0])]).expect("a pose");
        let line = trace_line(12, 3.5, 1, &pose);
        assert!(line.starts_with("rider-pose-trace frame=12 at=3.50000 peer=1 root="), "{line}");
        assert!(line.ends_with(" Bip01_Head=0.00000,0.00000,0.00000,1.00000"), "{line}");
    }
}
