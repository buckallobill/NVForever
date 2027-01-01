//! The pose a placed corpse was left in by its designer (docs/spec-notes/dead-on-spawn.md
//! §5): a placed actor reference may carry `XRGD` "Ragdoll Bones" [documented: xEdit
//! wbRagdoll; schema `common.json`], one entry per ragdoll body of its skeleton, each a
//! position and three angles. What the entries mean [observed on FalloutNV.esm's 278
//! human corpses with `XRGD`, each with 18 entries for the 18 bodies of
//! `characters\_male\skeleton.nif`; hypothesis where noted]:
//!
//! - Entry k belongs to the skeleton's k-th body in file order (the order
//!   `fnv_collide::ragdoll` reads them in). The byte the schema calls the bone id does not
//!   name it [observed: the ids run 2, 8, 9, 10, 14, 15, 16, 2, 3, 4, 0, 1, 5, 6, 7, 11, 12,
//!   13 on all 278, the first entry 2 again].
//! - Entries 1… are their bone's transform under its parent node in the skeleton: their
//!   positions match the bind pose's local translations (thigh to calf 31.94 against 31.97,
//!   spine to spine1 7.48 against 7.48, neck to neck1 0.63 against 0.65). The angles are
//!   in the convention of a reference's rotation (`fnv_world::transform::ref_rotation`):
//!   with it the calves turn about their hinge axis alone (0.5° off it, median), the
//!   bodies lie flat (bone heights spread 24 units, median; the other orders and signs
//!   give 39 to 47), and the bones turn least from the bind pose.
//! - Entry 0 is the root body (the pelvis, `Bip01 NonAccum`): its position is about 0,
//!   and its rotation is relative to the reference's: so read, the heads of 185 of the 278
//!   lie behind where the reference faces (bodies fallen backwards); read as a world
//!   rotation, they point every way [hypothesis: the reading].
//! - `XRGB` "Ragdoll Biped Rotation" is always (0, 0, −π/2): the bind rotation of `Bip01`
//!   in the same convention. Not used.
//!
//! Nodes between bodies (pelvis, neck, clavicles) keep their bind pose. The result is the
//! bodies' poses in game space, which `ragdoll.rs` puts the ragdoll in, at rest.

use bevy::math::{Mat3, Vec3};
use fnv_collide::ragdoll::Ragdoll;
use fnv_collide::Iso;
use fnv_phys::ragdoll::widest_joint_gap;
use nvf_assets::actor::PreparedSkeleton;

pub use fnv_world::xrgd::{parse, Bone};

/// The root body of the skeleton the reading above was checked on (the human one). A
/// stored pose on a skeleton with another root body is used as the corpse's starting pose
/// only: it settles from there (`deaths.rs`, #3408). The Capital Wasteland's dead brahmin
/// at Arefu (TTW, `DeadBrahmin` 0x0001D3CD on `creatures\brahmin`, root body `Bip01
/// Spine0`) read so hung in the air upside down, and the Mojave's lay 51 units under the
/// ground [observed 2026-11-25]: the thighs' and the tail's entries do not match their
/// bind translations under their parent node (the thighs' turned 90° about x), as the
/// human entries all do, so the reading does not hold for that skeleton [observed].
pub const CHECKED_ROOT: &str = "Bip01 NonAccum";

/// Whether a corpse's stored pose is held as it is, at rest: on a skeleton whose root body is
/// [`CHECKED_ROOT`], a placed NPC (`ACHR`), the human skeleton the reading was checked on,
/// or a creature whose pose `fits` its skeleton's joints ([`fits_joints`], asked for a
/// creature only). Any other starts awake in it and settles (`deaths.rs`). The root body's
/// name alone is not enough: Quarry Junction's dead deathclaws (`QJDeathclawDead` 0x000E744A
/// and 0x000E744C, `Bip01 NonAccum`) read so were held with their trunk 77 units over their
/// lowest bone, floating [observed 2026-12-04, #5765]; their joints do not meet. Nor is the
/// fit: most brahmin's joints meet, on another root body, and they hung upside down (above).
pub fn held_as_stored(placed_sig: &[u8; 4], root_body: Option<&str>, fits: impl FnOnce() -> bool) -> bool {
    root_body == Some(CHECKED_ROOT) && (placed_sig == b"ACHR" || fits())
}

/// How far apart a joint's two pivots may lie in a stored pose that fits, game units at scale
/// 1, and how far past its limits it may be turned, radians [design, dead-on-spawn.md §5:
/// between the failed FEV subjects and the deathclaws of `fnvtool world posed-corpses`].
const FIT_GAP: f32 = 2.0;
const FIT_TURN: f32 = 0.3;

/// Whether the bodies of `data`, put in the world poses `pose` ([`pose`]'s, by bone), meet at
/// every joint and turn within every joint's limits: then the reading holds for this pose.
pub fn fits_joints(data: &Ragdoll, pose: &[Option<Iso>], scale: f32) -> bool {
    let body = |i: usize| Some(pose.get(i).copied().flatten()?.compose(&data.bodies.get(i)?.object.body_transform));
    !data.joints.is_empty()
        && pose.iter().all(Option::is_some)
        && widest_joint_gap(data, scale, &[], pose).is_some_and(|(_, gap)| gap <= FIT_GAP * scale)
        && data.joints.iter().all(|j| matches!((body(j.a), body(j.b)), (Some(a), Some(b)) if j.within(&j.angles(&a, &b), FIT_TURN)))
}

/// A reference-style rotation as a matrix (`v' = M v`).
pub fn rotation(angles: [f32; 3]) -> Mat3 {
    Mat3::from_cols_array(&fnv_world::transform::ref_rotation(angles)).transpose()
}

fn iso(t: Vec3, r: Mat3) -> Iso {
    let m = r.transpose().to_cols_array();
    Iso { translation: t.to_array(), rotation: m }
}

/// The world poses (game space) of the bones of a ragdoll's bodies (`body_nodes`: each
/// body's bone, in the ragdoll's order) for a reference at `at` turned by `angles` and
/// scaled by `scale`, from its `XRGD` entries (module notes). `None` for a body whose bone
/// is not under the root body.
pub fn pose(body_nodes: &[Option<&str>], skel: &PreparedSkeleton, bones: &[Bone], at: [f32; 3], angles: [f32; 3], scale: f32) -> Result<Vec<Option<Iso>>, String> {
    if bones.len() != body_nodes.len() || bones.is_empty() {
        return Err(format!("{} entries for {} bodies", bones.len(), body_nodes.len()));
    }
    let n = skel.parents.len();
    let mut body_of = vec![None; n];
    let mut nodes = Vec::with_capacity(body_nodes.len());
    for (k, name) in body_nodes.iter().enumerate() {
        let name = name.ok_or("a body without a node")?;
        let &i = skel.by_name.get(name).ok_or_else(|| format!("no bone {name}"))?;
        body_of[i] = Some(k);
        nodes.push(i);
    }
    let reference = rotation(angles);
    let mut world: Vec<Option<(Vec3, Mat3)>> = vec![None; n];
    let root = nodes[0];
    let b0 = &bones[0];
    world[root] = Some((Vec3::from(at) + reference * (Vec3::from(b0.position) * scale), reference * rotation(b0.angles)));
    for i in 0..n {
        if world[i].is_some() {
            continue;
        }
        let Some((pt, pr)) = skel.parents[i].and_then(|p| world.get(p).copied().flatten()) else { continue };
        let (t, r) = match body_of[i] {
            Some(k) => (Vec3::from(bones[k].position), rotation(bones[k].angles)),
            None => {
                let l = &skel.locals[i];
                (l.translation, Mat3::from_quat(l.rotation))
            }
        };
        world[i] = Some((pt + pr * (t * scale), pr * r));
    }
    Ok(nodes.iter().map(|&i| world[i].map(|(t, r)| iso(t, r))).collect())
}

/// Quaternion of an [`Iso`] rotation (tests).
#[cfg(test)]
fn quat(i: &Iso) -> bevy::math::Quat {
    bevy::math::Quat::from_mat3(&Mat3::from_cols_array(&i.rotation).transpose())
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::math::Quat;
    use bevy::prelude::Transform;
    use std::collections::HashMap;

    /// A placed NPC on the checked root body is held in its stored pose, and a creature on
    /// it whose pose fits its joints (#9511). A creature whose pose does not fit settles
    /// even when its skeleton's root body has that name (#5765), and so does anyone on
    /// another skeleton, fitting or not (#3408).
    #[test]
    fn a_stored_pose_is_held_on_the_human_root_and_for_a_creature_only_when_it_fits() {
        let no = || panic!("not asked");
        assert!(held_as_stored(b"ACHR", Some(CHECKED_ROOT), no));
        assert!(held_as_stored(b"ACRE", Some(CHECKED_ROOT), || true));
        assert!(!held_as_stored(b"ACRE", Some(CHECKED_ROOT), || false));
        for sig in [b"ACHR", b"ACRE"] {
            assert!(!held_as_stored(sig, Some("Bip01 Spine0"), || true));
            assert!(!held_as_stored(sig, None, || true));
        }
    }

    /// Two bodies and a hinge about z, 0 to 1 radian, 10 units from each.
    fn hinged() -> Ragdoll {
        use fnv_collide::ragdoll::{JointKind, RagdollBody, RagdollJoint};
        use fnv_collide::{CollisionObject, Motion, Shape};
        let body = || RagdollBody {
            object: CollisionObject {
                node: None,
                node_block: 0,
                node_transform: Iso::IDENTITY,
                body_transform: Iso::IDENTITY,
                motion: Motion::Dynamic,
                layer: fnv_phys::layers::BIPED,
                mass: 1.0,
                friction: 0.3,
                restitution: 0.0,
                shape: Shape::Sphere { radius: 4.0 }.into(),
                shell: 0.0,
                material: None,
                wind: false,
            },
            linear_damping: 0.1,
            angular_damping: 0.05,
            stored: Iso::IDENTITY,
            unit: 7.0,
            inertia: None,
        };
        let (z, x) = ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let kind = JointKind::Hinge { axis_a: z, perp_a: x, axis_b: z, perp_b: x, limits: Some([0.0, 1.0]) };
        let joint = RagdollJoint { block: 0, a: 1, b: 0, pivot_a: [0.0, 0.0, -10.0], pivot_b: [0.0, 0.0, 10.0], kind, max_friction: 0.0, strength: None };
        Ragdoll { bodies: vec![body(), body()], joints: vec![joint], problems: vec![] }
    }

    /// #9511: a stored pose fits when its bodies meet at the joints, at the actor's scale,
    /// and turn within their limits.
    #[test]
    fn a_pose_fits_when_its_joints_meet_within_their_limits() {
        let rag = hinged();
        let at = |z: f32, turn: f32| Some(iso(Vec3::Z * z, Mat3::from_rotation_z(turn)));
        let fits = |second: Option<Iso>, scale: f32| fits_joints(&rag, &[at(0.0, 0.0), second], scale);
        assert!(fits(at(20.0, 0.5), 1.0));
        assert!(fits(at(21.5, 1.2), 1.0), "a little apart and a little past the limit");
        assert!(!fits(at(24.0, 0.5), 1.0), "parted");
        assert!(!fits(at(20.0, 2.0), 1.0), "turned past its limit");
        assert!(fits(at(40.0, 0.5), 2.0) && !fits(at(20.0, 0.5), 2.0), "at twice the size");
        assert!(!fits(None, 1.0), "a body with no pose");
        assert!(!fits_joints(&Ragdoll::default(), &[], 1.0), "nothing to judge by");
    }

    /// Root -> pelvis (body 0) -> hip (no body) -> thigh (body 1).
    fn skeleton() -> PreparedSkeleton {
        let names = ["Root", "Pelvis", "Hip", "Thigh"].map(|s| Some(s.to_string())).to_vec();
        let locals = vec![
            Transform::from_xyz(0.0, 0.0, 60.0),
            Transform::IDENTITY,
            Transform::from_xyz(0.0, 0.0, 7.0).with_rotation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2)),
            Transform::from_xyz(30.0, 0.0, 0.0),
        ];
        let by_name: HashMap<String, usize> = names.iter().enumerate().map(|(i, n)| (n.clone().unwrap(), i)).collect();
        PreparedSkeleton { names, parents: vec![None, Some(0), Some(1), Some(2)], locals, bind_world: vec![Default::default(); 4], by_name, ..Default::default() }
    }

    const RAG: [Option<&str>; 2] = [Some("Pelvis"), Some("Thigh")];

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-3
    }

    #[test]
    fn entries_are_read_in_28_byte_steps() {
        let mut d = vec![2u8, 4, 29, 2];
        for v in [1.0f32, 2.0, 3.0, 0.1, 0.2, 0.3] {
            d.extend(v.to_le_bytes());
        }
        let b = parse(&[d.clone(), d].concat());
        assert_eq!(b.len(), 2);
        assert_eq!(b[1], Bone { position: [1.0, 2.0, 3.0], angles: [0.1, 0.2, 0.3] });
    }

    #[test]
    fn the_root_follows_the_reference_and_the_others_their_parents() {
        let skel = skeleton();
        let rag = RAG;
        // Pelvis turned 90° about z relative to the reference (clockwise angles), thigh 31
        // units out along the hip's x, unturned.
        let bones = [Bone { position: [0.0; 3], angles: [0.0, 0.0, -std::f32::consts::FRAC_PI_2] }, Bone { position: [31.0, 0.0, 0.0], angles: [0.0; 3] }];
        let at = [1000.0, 2000.0, 50.0];
        let p = pose(&rag, &skel, &bones, at, [0.0; 3], 1.0).unwrap();
        let (pelvis, thigh) = (p[0].unwrap(), p[1].unwrap());
        assert!(close(Vec3::from(pelvis.translation), Vec3::from(at)));
        // The pelvis's x now points along world y.
        assert!(close(quat(&pelvis) * Vec3::X, Vec3::Y), "{:?}", quat(&pelvis) * Vec3::X);
        // Hip: 7 up the pelvis's z (world z), turned another 90°: its x along world −x.
        let hip_at = Vec3::from(at) + Vec3::Z * 7.0;
        assert!(close(Vec3::from(thigh.translation), hip_at - Vec3::X * 31.0), "{:?}", thigh.translation);
        // Scaled 2: offsets double.
        let p2 = pose(&rag, &skel, &bones, at, [0.0; 3], 2.0).unwrap();
        assert!(close(Vec3::from(p2[1].unwrap().translation), Vec3::from(at) + Vec3::Z * 14.0 - Vec3::X * 62.0));
        // The reference turned 90° (clockwise angle, as references store it) turns it all.
        let p3 = pose(&rag, &skel, &bones, at, [0.0, 0.0, -std::f32::consts::FRAC_PI_2], 1.0).unwrap();
        assert!(close(quat(&p3[0].unwrap()) * Vec3::X, -Vec3::X));
        assert!(pose(&rag, &skel, &bones[..1], at, [0.0; 3], 1.0).is_err(), "one entry per body");
    }
}
