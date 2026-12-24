//! Secondary rotations in a translating, world-aligned frame (metres).
use super::{strength_gain, wind, Bone, ClothSettings, Env, Link, LinkKind, Profiles, Rig, State, MAX_RIGS};
use crate::codemod_anim_ik::AnimIkRuntime;
use nvf_play::codemod_p3e::fnv_codemod::{modifiers::OwnerScope, owned_handles::HandleToken};
use bevy::{math::Affine3A, prelude::*};
use nvf_play::codemod_p3e::fnv_codemod::phase3e::{ChainChange, ChainDrive, ChainSpec};
use std::collections::BTreeMap;

const UNITS: f32 = 70.;
const CONE: f32 = 0.30;

pub(crate) fn resolve(
    bones: &[String],
    names: &BTreeMap<String, usize>,
    parents: &BTreeMap<usize, Option<usize>>,
) -> Result<Vec<usize>, String> {
    if !(2..=8).contains(&bones.len()) {
        return Err("expected 2..8 chain nodes".into());
    }
    let mut indices = Vec::new();
    for name in bones {
        let &i = names
            .get(name)
            .ok_or_else(|| format!("unknown rig node {name:?}"))?;
        if let Some(&prev) = indices.last() {
            if parents.get(&i) != Some(&Some(prev)) {
                return Err(format!(
                    "{name:?} is not a direct child of the previous node"
                ));
            }
        }
        indices.push(i);
    }
    Ok(indices)
}

pub(crate) struct Chain {
    nodes: Option<Vec<usize>>,
    spec: ChainSpec,
    drive: ChainDrive,
    motion: Motion,
    offsets: Vec<Quat>,
}

pub(crate) fn change(runtime: &mut AnimIkRuntime, key: (OwnerScope, HandleToken), id: String, change: ChainChange) {
    match change {
        ChainChange::Set(spec) => {
            runtime.chains.entry(key).or_default().insert(
                id,
                Chain {
                    nodes: None,
                    spec,
                    drive: Default::default(),
                    motion: Default::default(),
                    offsets: Vec::new(),
                },
            );
        }
        ChainChange::Clear => {
            if let Some(chains) = runtime.chains.get_mut(&key) {
                chains.remove(&id);
                if chains.is_empty() {
                    runtime.chains.remove(&key);
                }
            }
        }
        ChainChange::Drive(drive) => {
            if let Some(chain) = runtime.chains.get_mut(&key).and_then(|chains| chains.get_mut(&id)) {
                chain.drive = drive;
            }
        }
    }
}

#[derive(Default)]
struct Motion {
    state: State,
    previous: Option<(Vec3, Vec3)>,
}

struct Frame {
    dt: f32,
    air: Vec3,
    gain: f32,
    time: f32,
}

impl Motion {
    fn step(
        &mut self,
        spec: &ChainSpec,
        drive: ChainDrive,
        pose: &[Transform],
        frame: &Frame,
    ) -> Vec<Quat> {
        let dt = frame.dt.clamp(1. / 240., 1. / 20.);
        let anchor = pose[0].translation / UNITS;
        let starting = !self.state.live;
        let (last, speed) = self.previous.unwrap_or((anchor, Vec3::ZERO));
        let mut velocity = (anchor - last) / dt;
        let mut acceleration = (velocity - speed) / dt;
        if velocity.length() > 40. {
            self.state.live = false;
            velocity = Vec3::ZERO;
            acceleration = Vec3::ZERO;
        }
        self.previous = Some((anchor, velocity));

        // The anchor carries the first pivot. Each moving point is the end
        // of one bone, including a virtual end for the terminal rotation.
        let mut parent = pose[0];
        parent.translation = Vec3::ZERO;
        let pivot = parent * pose[1];
        let pin = Affine3A::from_rotation_translation(pivot.rotation, pivot.translation / UNITS);
        let mut rest = vec![pin];
        let mut bones = vec![Bone::driven()];
        let mut links = Vec::new();
        let mut scale = parent.scale;
        let n = pose.len() - 1;
        for i in 1..=n {
            let incoming = scale * pose[i].translation / UNITS;
            scale *= pose[i].scale;
            let (off, rotation) = if i < n {
                (
                    scale * pose[i + 1].translation / UNITS,
                    pose[i + 1].rotation,
                )
            } else {
                (pose[i].rotation.inverse() * incoming, Quat::IDENTITY)
            };
            let off = if off.length_squared() < 1e-10 {
                Vec3::Y * 0.15
            } else {
                off
            };
            let local = Affine3A::from_rotation_translation(rotation, off);
            rest.push(rest[i - 1] * local);
            bones.push(Bone {
                parent: Some(i - 1),
                driven: false,
                dynamic: true,
                rest_local: local,
                damping: 1. - (-spec.damping).exp(),
                inv_mass: 1.,
                wind: 1.,
                ..Bone::driven()
            });
            let taper = 1. - 0.65 * (i - 1) as f32 / (n - 1).max(1) as f32;
            links.push(Link {
                a: i,
                b: i - 1,
                kind: LinkKind::Joint {
                    off,
                    swing: CONE,
                    k: 100. * spec.stiffness * taper,
                },
            });
        }
        let rig = Rig::new(bones, links, &rest);
        let air = frame.air * drive.wind_scale.unwrap_or(spec.wind_scale);
        let flutter = Vec3::X * (frame.time * 11.).sin() * drive.agitation * 3.;
        let env = Env {
            gravity: Vec3::NEG_Y * 9.81 * spec.gravity - acceleration.clamp_length_max(50.)
                + nvf_play::space::to_bevy(drive.accel)
                + flutter,
            wind: (air - velocity) * spec.drag,
            capsules: &[],
            bone_r: &[],
            ground: None,
            scale: 1.,
            iterations: 5,
            min_fps: 120.,
            max_substeps: 6,
        };
        if starting {
            self.state.reset(&rig, &[pin]);
        }
        if self.state.step(&rig, &[pin], &env, dt) {
            warn!("cloth: code-mod chain blew up, reset to the driven pose");
        }

        let mut world = parent.rotation;
        let mut offsets = Vec::with_capacity(n);
        for i in 1..=n {
            world *= pose[i].rotation;
            let rest_dir = Vec3::from(rig.bones[i].rest_local.translation).normalize_or_zero();
            let dir =
                world.inverse() * (self.state.pos[i] - self.state.pos[i - 1]).normalize_or_zero();
            let turn = if dir == Vec3::ZERO || rest_dir == Vec3::ZERO {
                Quat::IDENTITY
            } else {
                Quat::from_rotation_arc(rest_dir, dir.normalize())
            };
            let limited = Quat::from_scaled_axis(turn.to_scaled_axis().clamp_length_max(CONE));
            world *= limited;
            offsets.push(Quat::IDENTITY.slerp(limited, frame.gain));
        }
        offsets
    }
}

pub(crate) fn reset(world: &mut World) {
    if let Some(mut runtime) = world.get_resource_mut::<AnimIkRuntime>() {
        for chain in runtime.chains.values_mut().flat_map(|chains| chains.values_mut()) {
            chain.nodes = None;
            chain.motion = Motion::default();
            chain.drive = ChainDrive::default();
            chain.offsets = Vec::new();
        }
    }
}

pub(crate) fn simulate(
    settings: Option<Res<ClothSettings>>,
    profiles: Option<Res<Profiles>>,
    sky: Option<Res<crate::sky::SkyState>>,
    time: Res<Time>,
    (photo, paused, play): super::HoldState<'_>,
    mut runtime: ResMut<AnimIkRuntime>,
    mut transforms: Query<&mut Transform>,
) {
    let Some(settings) = settings.filter(|settings| settings.enabled) else { return };
    let runtime = &mut *runtime;
    let held = super::cloth_held(
        photo.is_some_and(|p| p.on),
        paused.is_some_and(|p| p.0),
        play.map(|s| *s.get()),
    ) || time.delta_secs() <= 0.;
    let field = profiles.and_then(|p| p.wind);
    let frame = Frame {
        dt: time.delta_secs(),
        time: time.elapsed_secs(),
        air: wind(sky.as_deref(), time.elapsed_secs(), field) / UNITS,
        gain: strength_gain(field, settings.strength),
    };
    for (rank, (key, chains)) in runtime.chains.iter_mut().enumerate() {
        let Some(rig) = runtime.rigs.get(key) else { continue };
        for (id, chain) in chains {
            if rank >= MAX_RIGS {
                chain.motion = Motion::default();
                chain.drive = ChainDrive::default();
                chain.offsets.clear();
                continue;
            }

            let nodes = chain.nodes.get_or_insert_with(|| {
                match resolve(&chain.spec.bones, &rig.named_nodes, &rig.node_parents) {
                    Ok(nodes) => {
                        info!("cloth: code-mod chain {id} on rig {:?}: {} simulated bones", rig.root, nodes.len() - 1);
                        nodes
                    }
                    Err(reason) => {
                        warn!("cloth: cannot bind chain {id}: {reason}");
                        Vec::new()
                    }
                }
            });
            let Some(&first) = nodes.first() else { continue };

            // GlobalTransform is still last frame's here. Compose the current locals.
            let local = |i: usize| transforms.get(*rig.node_entities.get(&i)?).ok().copied();
            let mut anchor = first;
            let Some(mut world) = local(anchor) else {
                continue;
            };
            while let Some(&Some(p)) = rig.node_parents.get(&anchor) {
                let Some(tf) = local(p) else { break };
                world = tf * world;
                anchor = p;
            }
            let Ok(root) = transforms.get(rig.root) else {
                continue;
            };
            let mut pose = vec![*root * world];
            pose.extend(nodes[1..].iter().filter_map(|&i| local(i)));
            if pose.len() != nodes.len()
                || pose.iter().any(|p| {
                    !p.translation.is_finite()
                        || !p.rotation.is_finite()
                        || !p.scale.is_finite()
                        || p.scale.abs().min_element() == 0.
                })
            {
                chain.motion = Motion::default();
                continue;
            }
            if held {
                chain.motion.previous = Some((pose[0].translation / UNITS, Vec3::ZERO));
            } else {
                chain.offsets =
                    chain
                        .motion
                        .step(&chain.spec, std::mem::take(&mut chain.drive), &pose, &frame);
            }
            for (&i, &offset) in nodes[1..].iter().zip(&chain.offsets) {
                if let Ok(mut tf) = transforms.get_mut(rig.node_entities[&i]) {
                    tf.rotation = (tf.rotation * offset).normalize();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_play::codemod_p3e::fnv_codemod::{
        modifiers::{InstanceGeneration, SessionEpoch, TierKind}, phase3e::ChainRegistry,
    };

    fn spec() -> ChainSpec {
        ChainSpec {
            bones: vec!["Pin".into(), "Tip".into()],
            stiffness: 0.6,
            damping: 9.,
            drag: 3.,
            gravity: 0.5,
            wind_scale: 1.,
        }
    }

    fn frame() -> Frame {
        Frame {
            dt: 1. / 60.,
            air: Vec3::ZERO,
            gain: 1.,
            time: 0.,
        }
    }

    fn pose() -> [Transform; 5] {
        let mut p = [Transform::from_xyz(0., -14., 0.); 5];
        p[0] = Transform::IDENTITY;
        p
    }

    #[test]
    fn hangs_and_settles_after_running() {
        let mut m = Motion::default();
        let mut p = pose();
        let f = frame();
        let s = spec();
        for _ in 0..120 {
            p[0].translation.x += 4. * UNITS * f.dt;
            m.step(&s, Default::default(), &p, &f);
        }
        assert!(m.state.pos[4].x < -0.02);
        for _ in 0..360 {
            m.step(&s, Default::default(), &p, &f);
        }
        assert!(m.state.pos[4].distance(Vec3::NEG_Y) < 0.01);
    }

    #[test]
    fn gravity_bends_a_level_chain_down() {
        let mut p = pose();
        p[0].rotation = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let mut m = Motion::default();
        for _ in 0..240 {
            m.step(&spec(), Default::default(), &p, &frame());
        }
        let tip = m.state.pos[4];
        assert!(tip.y < -0.01);
        m.step(&spec(), Default::default(), &p, &frame());
        assert!(tip.distance(m.state.pos[4]) < 0.002);
    }

    #[test]
    fn wind_moves_tip_and_teleport_resets() {
        let mut p = pose();
        let mut m = Motion::default();
        let f = Frame {
            air: Vec3::X,
            ..frame()
        };
        for _ in 0..120 {
            m.step(&spec(), Default::default(), &p, &f);
        }
        assert!(m.state.pos[4].x > 0.01);
        assert_eq!(m.state.pos[0], Vec3::NEG_Y * 0.2);
        p[0].translation.x = 1e6;
        let turns = m.step(&spec(), Default::default(), &p, &f);
        assert!(turns
            .iter()
            .all(|q| q.is_finite() && q.to_scaled_axis().length() < 0.001));
        assert_eq!(m.previous.unwrap().1, Vec3::ZERO);
    }

    #[test]
    fn rejects_bad_paths_numbers_and_quota() {
        let names = BTreeMap::from([("Pin".into(), 0), ("Tip".into(), 1)]);
        let parents = BTreeMap::from([(0, None), (1, Some(0))]);
        let mut s = spec();
        assert!(resolve(&s.bones, &names, &parents).is_ok());
        s.bones.reverse();
        assert!(resolve(&s.bones, &names, &parents).is_err());
        s.bones = vec!["Pin".into(), "tip".into()];
        assert!(resolve(&s.bones, &names, &parents).is_err());
        let mut r = ChainRegistry::default();
        for len in [1, 9] {
            s.bones = vec!["Pin".into(); len];
            assert!(r.validate("a", &ChainChange::Set(s.clone())).is_err());
        }
        s = spec();
        s.drag = f32::NAN;
        assert!(r.validate("a", &ChainChange::Set(s)).is_err());
        for i in 0..8 {
            r.apply(&i.to_string(), &ChainChange::Set(spec()));
        }
        assert!(r.validate("a", &ChainChange::Set(spec())).is_err());
        assert!(r.validate("0", &ChainChange::Set(spec())).is_ok());
        assert!(r
            .validate(
                "0",
                &ChainChange::Drive(ChainDrive {
                    agitation: 1.1,
                    ..Default::default()
                })
            )
            .is_err());
    }

    #[test]
    fn ecs_composes_on_the_current_local_and_consumes_drive() {
        use bevy::ecs::system::RunSystemOnce;
        let mut w = World::new();
        let mut time = Time::<()>::default();
        time.advance_by(std::time::Duration::from_secs_f32(frame().dt));
        w.insert_resource(time);
        w.insert_resource(ClothSettings {
            enabled: true,
            strength: 2,
        });
        let root = w.spawn(Transform::IDENTITY).id();
        let pin = w.spawn(Transform::IDENTITY).id();
        let base = Transform::from_xyz(0., -14., 0.).with_rotation(Quat::from_rotation_y(0.7));
        let tip = w.spawn(base).id();
        let owner = OwnerScope::new(
            SessionEpoch(1),
            "test",
            InstanceGeneration(1),
            TierKind::Gameplay,
        );
        let rig = crate::codemod_anim_ik::LiveSkinnedRig {
            owner: owner.clone(),
            root,
            root_transform: Transform::IDENTITY,
            node_entities: BTreeMap::from([(0, pin), (1, tip)]),
            node_base_transforms: Default::default(),
            node_parents: BTreeMap::from([(0, None), (1, Some(0))]),
            named_nodes: BTreeMap::from([("Pin".into(), 0), ("Tip".into(), 1)]),
            animations: vec![],
            active_clips: vec![],
            joint_overrides: Default::default(),
            morphs: vec![],
            tracks: Default::default(),
            vats_ref_id: None,
            bounds: None,
            hit_material: None,
        };
        let mut rt = AnimIkRuntime::default();
        let key = (owner, HandleToken::new(1).unwrap());
        rt.rigs.insert(key.clone(), rig);
        change(&mut rt, key.clone(), "a".into(), ChainChange::Set(spec()));
        w.insert_resource(rt);
        w.run_system_once(simulate).unwrap();
        w.resource_mut::<AnimIkRuntime>()
            .chains
            .get_mut(&key)
            .unwrap()
            .get_mut("a")
            .unwrap()
            .drive
            .accel = [40., 0., 0.];
        w.run_system_once(simulate).unwrap();
        let tf = w.get::<Transform>(tip).unwrap();
        assert_eq!(tf.translation, base.translation);
        let angle = tf.rotation.angle_between(base.rotation);
        assert!(angle > 0.001 && angle <= CONE);
        assert_eq!(*w.get::<Transform>(pin).unwrap(), Transform::IDENTITY);
        assert_eq!(
            w.resource::<AnimIkRuntime>().chains[&key]["a"].drive,
            ChainDrive::default()
        );
    }
}
