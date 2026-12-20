// SPDX-License-Identifier: MIT OR Apache-2.0

use glam::{Quat, Vec3};
use std::cell::RefCell;

wit_bindgen::generate!({
    path: "../../../schemas/codemod/wit",
    world: "code-mod-visual",
});

use nvforever::api::{
    nif_data, types,
    visual_bones::{self, Skeleton},
    world_query,
};

// Player reference from the code-mod refs.player contract (§8.4).
const PLAYER: u32 = 0x14;

// [design] Example workload and solver limits, in model units and seconds.
const MAX_BONES: usize = 32;
const MAX_DISTANCE: f32 = 700.0;
const MIN_LINK: f32 = 0.01;
const SOLVER_PASSES: usize = 5;

thread_local! {
    static SIMULATION: RefCell<Option<Chain>> = const { RefCell::new(None) };
}

struct Cape;

impl Guest for Cape {
    fn init() -> Result<(), String> {
        SIMULATION.set(None);
        Ok(())
    }

    fn on_visual_tick(dt: f32) {
        SIMULATION.with_borrow_mut(|simulation| tick(simulation, dt));
    }

    fn on_config_changed(_: String) {}
    fn on_shutdown() {
        SIMULATION.set(None);
    }
}

export!(Cape);

#[derive(Clone, Copy, PartialEq)]
struct Settings {
    stiffness: f32,
    damping: f32,
    gravity: f32,
}

impl Settings {
    fn read() -> Self {
        let extra = |name, fallback, min, max| {
            nif_data::float_data(PLAYER, None, name)
                .filter(|value| value.is_finite())
                .unwrap_or(fallback)
                .clamp(min, max)
        };
        Self {
            stiffness: extra("stiffness", 0.9, 0.05, 1.0),
            damping: extra("damping", 0.08, 0.0, 1.0),
            gravity: extra("gravity", 220.0, 0.0, 1200.0),
        }
    }
}

#[derive(Clone, Copy)]
struct Pose {
    position: Vec3,
    rotation: Quat,
    scale: f32,
}

impl Pose {
    fn read(t: types::Transform) -> Option<Self> {
        let position = vec(t.translation);
        let q = Quat::from_xyzw(t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w);
        let length = q.length();
        (position.is_finite()
            && length.is_finite()
            && length > f32::EPSILON
            && t.scale.is_finite()
            && t.scale.abs() > f32::EPSILON)
            .then(|| Self {
                position,
                rotation: q / length,
                scale: t.scale,
            })
    }
}

struct Link {
    bone: u32,
    base: Pose,
    local: types::Transform,
}

struct Particle {
    position: Vec3,
    previous: Vec3,
}

struct Chain {
    bones: Vec<u32>,
    settings: Settings,
    particles: Vec<Particle>,
    anchor: Vec3,
    dt: f32,
}

fn tick(simulation: &mut Option<Chain>, dt: f32) {
    let Ok(skeleton) = visual_bones::skeleton_of(PLAYER) else {
        *simulation = None;
        return;
    };
    let bones: Vec<_> = (1..=MAX_BONES)
        .map_while(|link| skeleton.bone(&format!("Cape{link}")))
        .collect();
    if bones.is_empty() {
        discard_chain(simulation, &skeleton, &[]);
        return;
    }
    let distance = visual_bones::camera_distance(PLAYER);
    if visual_bones::is_first_person(PLAYER)
        || !distance.is_finite()
        || distance > MAX_DISTANCE
        || visual_bones::is_ragdolled(PLAYER)
        || !dt.is_finite()
        || dt <= 0.0
    {
        discard_chain(simulation, &skeleton, &[]);
        return;
    }

    let Some((anchor, links)) = base_chain(&skeleton, &bones) else {
        discard_chain(simulation, &skeleton, &[]);
        return;
    };
    // The visual instance observes equipment and 3D changes through the render
    // adapter. It does not keep a skeleton handle or share gameplay event state.
    let settings = Settings::read();
    let dt = dt.clamp(1.0 / 240.0, 1.0 / 30.0);
    let rest_length: f32 = link_vectors(anchor.position, &links)
        .map(|v| v.length())
        .sum();
    if simulation.as_ref().is_none_or(|chain| {
        chain.bones != bones
            || chain.settings != settings
            || chain.anchor.distance(anchor.position) > rest_length
    }) {
        discard_chain(simulation, &skeleton, &bones);
        *simulation = Some(Chain {
            bones,
            settings,
            particles: links
                .iter()
                .map(|link| Particle {
                    position: link.base.position,
                    previous: link.base.position,
                })
                .collect(),
            anchor: anchor.position,
            dt,
        });
    }
    let chain = simulation.as_mut().expect("initialized chain");
    let acceleration = Vec3::NEG_Z * settings.gravity + bounded(vec(world_query::wind()), 800.0)
        - bounded(vec(visual_bones::velocity(PLAYER)), 400.0) * 0.6;
    let capsules = body_capsules(&skeleton);
    chain.step(anchor.position, &links, &capsules, acceleration, dt);
    write_overrides(&skeleton, anchor, &links, &chain.particles);
}

fn discard_chain(simulation: &mut Option<Chain>, skeleton: &Skeleton, keep: &[u32]) {
    if let Some(chain) = simulation.take() {
        for bone in chain.bones {
            if !keep.contains(&bone) {
                skeleton.clear_override(bone);
            }
        }
    }
}

fn base_chain(skeleton: &Skeleton, bones: &[u32]) -> Option<(Pose, Vec<Link>)> {
    let mut parent = skeleton.parent(bones[0])?;
    let anchor = Pose::read(skeleton.world_transform(parent))?;
    let mut previous = anchor.position;
    let mut links = Vec::with_capacity(bones.len());
    for &bone in bones {
        if skeleton.parent(bone) != Some(parent) {
            return None;
        }
        let base = Pose::read(skeleton.world_transform(bone))?;
        let length = base.position.distance(previous);
        if !length.is_finite() || length < MIN_LINK {
            return None;
        }
        let local = skeleton.local_transform(bone);
        Pose::read(local)?;
        links.push(Link { bone, base, local });
        previous = base.position;
        parent = bone;
    }
    Some((anchor, links))
}

fn link_vectors(anchor: Vec3, links: &[Link]) -> impl Iterator<Item = Vec3> + '_ {
    links.iter().scan(anchor, |parent, link| {
        let delta = link.base.position - *parent;
        *parent = link.base.position;
        Some(delta)
    })
}

struct Capsule {
    a: Vec3,
    b: Vec3,
    radius: f32,
}

impl Capsule {
    fn project(&self, point: Vec3) -> Vec3 {
        let axis = self.b - self.a;
        let alpha = ((point - self.a).dot(axis) / axis.length_squared()).clamp(0.0, 1.0);
        let closest = self.a + axis * alpha;
        let offset = point - closest;
        if offset.length_squared() < self.radius * self.radius {
            closest + offset.try_normalize().unwrap_or(Vec3::NEG_Y) * self.radius
        } else {
            point
        }
    }
}

fn body_capsules(skeleton: &Skeleton) -> Vec<Capsule> {
    // [design] Optional anchors and radii for the example rig.
    [
        ("Bip01 Pelvis", "Bip01 Spine2", 11.0),
        ("Bip01 L Thigh", "Bip01 L Calf", 6.0),
        ("Bip01 R Thigh", "Bip01 R Calf", 6.0),
    ]
    .into_iter()
    .filter_map(|(a, b, radius)| {
        let a = Pose::read(skeleton.world_transform(skeleton.bone(a)?))?.position;
        let b = Pose::read(skeleton.world_transform(skeleton.bone(b)?))?.position;
        (a.distance_squared(b) > f32::EPSILON).then_some(Capsule { a, b, radius })
    })
    .collect()
}

impl Chain {
    fn step(
        &mut self,
        anchor: Vec3,
        links: &[Link],
        capsules: &[Capsule],
        acceleration: Vec3,
        dt: f32,
    ) {
        let retention = (1.0 - self.settings.damping).powf(dt * 60.0) * dt / self.dt;
        for particle in &mut self.particles {
            let position = particle.position;
            particle.position +=
                (position - particle.previous) * retention + acceleration * dt * dt;
            particle.previous = position;
        }
        let rest: Vec<_> = link_vectors(anchor, links).collect();
        for _ in 0..SOLVER_PASSES {
            let mut parent = anchor;
            for (particle, base) in self.particles.iter_mut().zip(&rest) {
                let length = base.length();
                let offset = particle.position - parent;
                let target = parent + offset.try_normalize().unwrap_or(*base / length) * length;
                particle.position = particle.position.lerp(target, self.settings.stiffness);
                for capsule in capsules {
                    particle.position = capsule.project(particle.position);
                }
                parent = particle.position;
            }
        }

        for (particle, link) in self.particles.iter_mut().zip(links) {
            if !particle.position.is_finite() {
                particle.position = link.base.position;
                particle.previous = link.base.position;
            }
            if particle.position.distance_squared(particle.previous) > f32::EPSILON {
                if let Some(hit) =
                    world_query::raycast(wit_vec(particle.previous), wit_vec(particle.position))
                {
                    let point = vec(hit.point);
                    if let Some(normal) = vec(hit.normal)
                        .try_normalize()
                        .filter(|_| point.is_finite())
                    {
                        particle.position = point + normal * 0.05;
                        particle.previous = particle.position;
                    }
                }
            }
        }
        self.anchor = anchor;
        self.dt = dt;
    }
}

fn write_overrides(skeleton: &Skeleton, mut parent: Pose, links: &[Link], particles: &[Particle]) {
    for (i, (link, particle)) in links.iter().zip(particles).enumerate() {
        let position = particle.position;
        let base_rotation = link.base.rotation;
        let rotation = links
            .get(i + 1)
            .and_then(|next| {
                let base = (next.base.position - link.base.position).try_normalize()?;
                let simulated = (particles[i + 1].position - position).try_normalize()?;
                Some(Quat::from_rotation_arc(base, simulated) * base_rotation)
            })
            .unwrap_or(base_rotation);
        let inverse = parent.rotation.conjugate();
        let local_position = inverse * (position - parent.position) / parent.scale;
        let local_rotation = (inverse * rotation).normalize();
        skeleton.set_local_override(
            link.bone,
            types::Transform {
                translation: wit_vec(local_position),
                rotation: types::Quat {
                    x: local_rotation.x,
                    y: local_rotation.y,
                    z: local_rotation.z,
                    w: local_rotation.w,
                },
                scale: link.local.scale,
            },
        );
        parent = Pose {
            position,
            rotation,
            scale: link.base.scale,
        };
    }
}

fn vec(v: types::Vec3) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

fn wit_vec(v: Vec3) -> types::Vec3 {
    types::Vec3 {
        x: v.x,
        y: v.y,
        z: v.z,
    }
}

fn bounded(v: Vec3, max: f32) -> Vec3 {
    if v.is_finite() {
        v.clamp_length_max(max)
    } else {
        Vec3::ZERO
    }
}
