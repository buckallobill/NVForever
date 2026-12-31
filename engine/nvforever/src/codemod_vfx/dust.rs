//! Wind-driven billboard particles. Only the existing VFX driver advances them.
use super::*;
use fnv_codemod::phase2a::PuffMotion;

// [design] Limit overdraw and share the overall particle budget.
const CAP: usize = 384;
pub(super) const SLICES: usize = 3;
const RANGE: f32 = 5600.0;

pub(super) fn nearby(pos: Vec3, camera: Vec3) -> bool {
    pos.distance_squared(camera) <= RANGE * RANGE
}

/// How long an asked-for puff takes to show, seconds [design].
const SHOW: f32 = 0.12;
/// How fast its parts circle, radians a second [design].
const TURN: f32 = 1.1;

/// A slice that moves as a mod asked, all of it exact over a frame, so that the frame rate does
/// not change it.
struct Flow {
    motion: PuffMotion,
    /// Where the slice sits in the puff, at its first size.
    offset: Vec3,
    /// The middle of the puff.
    middle: Vec3,
    phase: f32,
}

// Integral of velocity relaxing to a constant target. exp_m1 keeps small
// positive drag effective even on short frames.
fn advect(pos: &mut Vec3, vel: &mut Vec3, target: Vec3, drag: f32, dt: f32) {
    if drag == 0.0 {
        *pos += *vel * dt;
        return;
    }
    let lost = -(-drag * dt).exp_m1();
    *pos += target * dt + (*vel - target) * (lost / drag);
    *vel += (target - *vel) * lost;
}

impl Flow {
    /// The puff's middle after `dt` more seconds: its speed gives way to the wind and the rise.
    fn drift(&mut self, vel: &mut Vec3, wind: Vec2, dt: f32) {
        let m = &self.motion;
        let to = Vec3::new(wind.x * m.wind, m.rise, wind.y * m.wind);
        advect(&mut self.middle, vel, to, m.drag, dt);
    }

    /// Its size over the first one, `t` of its life gone: quick at first, then slower.
    fn scale(&self, t: f32) -> f32 {
        1.0 + (self.motion.growth - 1.0) * t.powf(0.6)
    }

    fn place(&self, size: f32, age: f32, t: f32) -> Vec3 {
        let scale = self.scale(t);
        let turn = |a: f32| (a + TURN * age).sin() - a.sin();
        let swirl = Vec3::new(
            turn(self.phase),
            0.4 * turn(self.phase * 1.7),
            turn(self.phase + 1.9),
        );
        // A grown puff stands on the ground rather than half in it.
        self.middle
            + self.offset * scale
            + swirl * (self.motion.swirl / TURN)
            + Vec3::Y * size * (scale - 1.0) * 0.25
    }

    fn fade(&self, age: f32, t: f32, distance: f32) -> f32 {
        let near = if self.motion.camera_fade > 0.0 {
            let n = (distance / self.motion.camera_fade).clamp(0.0, 1.0);
            n * n * (3.0 - 2.0 * n)
        } else {
            1.0
        };
        (age / SHOW).min(1.0) * (1.0 - t).max(0.0).powf(1.5) * near
    }
}

struct Slice {
    owner: OwnerScope,
    entity: Entity,
    material: Handle<StandardMaterial>,
    pos: Vec3,
    vel: Vec3,
    age: f32,
    lifetime: f32,
    size: f32,
    opacity: f32,
    flow: Option<Flow>,
}

#[derive(Default)]
pub(super) struct Pool {
    active: Vec<Slice>,
    spare: Vec<Handle<StandardMaterial>>,
    ground: Option<(Handle<Mesh>, Vec3)>,
}

impl Pool {
    pub(super) fn len(&self) -> usize {
        self.active.len()
    }

    pub(super) fn running(&self) -> bool {
        !self.active.is_empty()
    }

    pub(super) fn room(&self, count: usize) -> bool {
        count <= CAP.saturating_sub(self.active.len())
    }

    pub(super) fn retire(&mut self, commands: &mut Commands, owner: Option<&OwnerScope>) {
        self.active.retain(|s| {
            if owner.is_some_and(|o| o != &s.owner) {
                return true;
            }
            commands.entity(s.entity).try_despawn();
            self.spare.push(s.material.clone());
            false
        });
    }

    // Keep the default cards lit like ground as the camera turns. Every card
    // shares one quad, so only four normals need updating per camera rotation.
    pub(super) fn ground_mesh(
        &mut self,
        meshes: &mut Assets<Mesh>,
        rotation: Quat,
    ) -> Handle<Mesh> {
        let (handle, _) = self
            .ground
            .get_or_insert_with(|| (meshes.add(Rectangle::new(1.0, 1.0)), Vec3::ZERO));
        let mesh = handle.clone();
        self.align_ground(meshes, rotation);
        mesh
    }

    pub(super) fn align_ground(&mut self, meshes: &mut Assets<Mesh>, rotation: Quat) {
        let Some((handle, last)) = &mut self.ground else {
            return;
        };
        let normal = rotation.inverse() * Vec3::Y;
        if *last != normal {
            if let Some(mut mesh) = meshes.get_mut(&*handle) {
                mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![normal.to_array(); 4]);
                *last = normal;
            }
        }
    }

    pub(super) fn emit(
        &mut self,
        commands: &mut Commands,
        materials: &mut Assets<StandardMaterial>,
        assets: (Handle<Mesh>, Handle<Image>),
        (owner, spec, motion): (&OwnerScope, &ParticleEmitterSpec, Option<PuffMotion>),
        origin: Vec3,
        rng: &mut u64,
    ) {
        let (mesh, texture) = assets;
        let rgb = spec.color_start;
        for i in 0..SLICES {
            let size = spec.size_start * (0.8 + next_lcg(rng) * 0.4);
            let offset = if i == 0 {
                Vec3::ZERO
            } else {
                sample_sphere_offset(size * 0.28, rng)
            };
            let pos = origin + offset + Vec3::Y * size * 0.18;
            let material = self.spare.pop().unwrap_or_else(|| {
                materials.add(StandardMaterial {
                    base_color_texture: Some(texture.clone()),
                    alpha_mode: AlphaMode::Blend,
                    perceptual_roughness: 1.0,
                    reflectance: 0.0,
                    cull_mode: None,
                    ..default()
                })
            });
            let mut mat = materials
                .get_mut(&material)
                .expect("pool holds a strong material handle");
            mat.base_color = Color::linear_rgba(rgb.r, rgb.g, rgb.b, 0.0);
            let own = nvf_play::space::to_bevy(spec.velocity);
            let (vel, flow) = match motion {
                None => (own + offset * 0.8, None),
                Some(motion) => {
                    let phase = next_lcg(rng) * std::f32::consts::TAU;
                    (
                        own,
                        Some(Flow {
                            motion,
                            offset,
                            middle: pos - offset,
                            phase,
                        }),
                    )
                }
            };
            let entity = commands
                .spawn((
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(material.clone()),
                    Transform::from_translation(pos),
                    NotShadowCaster,
                    crate::place_layers::InCurrentPlace,
                ))
                .id();
            self.active.push(Slice {
                owner: owner.clone(),
                entity,
                material,
                pos,
                vel,
                age: 0.0,
                lifetime: spec.lifetime,
                size,
                opacity: spec.alpha * 0.46,
                flow,
            });
        }
    }

    pub(super) fn advance(
        &mut self,
        commands: &mut Commands,
        materials: &mut Assets<StandardMaterial>,
        transforms: &mut Query<(&mut Transform, &mut Visibility)>,
        camera: (Vec3, Quat),
        wind: Vec2,
        dt: f32,
    ) {
        let (eye, rotation) = camera;
        let drift = Vec3::new(wind.x, 0.0, wind.y) * 0.24;
        self.active.retain_mut(|s| {
            s.age += dt;
            let t = s.age / s.lifetime;
            if let Some(flow) = &mut s.flow {
                flow.drift(&mut s.vel, wind, dt);
                s.pos = flow.place(s.size, s.age, t.min(1.0));
            } else {
                advect(&mut s.pos, &mut s.vel, drift, 2.3, dt);
            }
            if s.age >= s.lifetime || !nearby(s.pos, eye) {
                commands.entity(s.entity).try_despawn();
                self.spare.push(s.material.clone());
                return false;
            }
            let scale = s.flow.as_ref().map_or(1.0 + 1.2 * t, |f| f.scale(t));
            if let Ok((mut tf, _)) = transforms.get_mut(s.entity) {
                tf.translation = s.pos;
                tf.rotation = rotation;
                tf.scale = Vec3::splat(s.size * scale);
            }
            if let Some(mut mat) = materials.get_mut(&s.material) {
                let fade = if let Some(flow) = &s.flow {
                    flow.fade(s.age, t, s.pos.distance(eye))
                } else {
                    (t * 8.0).min(1.0) * (1.0 - t).powi(2)
                };
                mat.base_color.set_alpha(s.opacity * fade);
            }
            true
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unused_dust_has_no_active_work_or_storage() {
        let state = CodemodVfxState::default();
        assert!(!state.dust.running());
        assert_eq!(
            state.dust.active.capacity() + state.dust.spare.capacity(),
            0
        );
    }

    fn flow(drag: f32) -> Flow {
        let motion = PuffMotion {
            growth: 6.0,
            wind: 0.5,
            rise: 20.0,
            drag,
            swirl: 15.0,
            camera_fade: 300.0,
        };
        Flow {
            motion,
            offset: Vec3::X * 5.0,
            middle: Vec3::ZERO,
            phase: 1.0,
        }
    }

    #[test]
    fn an_asked_puff_goes_with_the_wind_at_any_frame_rate() {
        let wind = Vec2::new(120.0, -40.0);
        let run = |dt: f32| {
            let (mut f, mut vel, steps) = (
                flow(2.0),
                Vec3::new(-300.0, 0.0, 0.0),
                (4.0 / dt).round() as u32,
            );
            for _ in 0..steps {
                f.drift(&mut vel, wind, dt);
            }
            (f.middle, vel)
        };
        let (at, vel) = run(1.0 / 64.0);
        assert!(vel.distance(Vec3::new(60.0, 20.0, -20.0)) < 0.5, "{vel}");
        for dt in [1.0 / 128.0, 1.0 / 32.0, 0.25] {
            assert!(run(dt).0.distance(at) < 0.2, "{dt}: {} {at}", run(dt).0);
        }
        // No wind: it only rises and stops where its own speed carried it.
        let (mut f, mut vel) = (flow(2.0), Vec3::new(-300.0, 0.0, 0.0));
        f.drift(&mut vel, Vec2::ZERO, 60.0);
        assert!(
            (f.middle.x + 150.0).abs() < 0.1 && f.middle.z == 0.0 && f.middle.y > 1000.0,
            "{}",
            f.middle
        );
    }

    #[test]
    fn small_drag_still_rises_and_default_drift_is_frame_independent() {
        let mut f = flow(0.001);
        let mut vel = Vec3::ZERO;
        f.drift(&mut vel, Vec2::ZERO, 10.0);
        assert!((f.middle.y - 1.0).abs() < 0.01);
        let run = |steps: u32, drag| {
            let (mut pos, mut vel) = (Vec3::ZERO, Vec3::X * 100.0);
            for _ in 0..steps {
                advect(&mut pos, &mut vel, Vec3::Z * 20.0, drag, 1.0 / steps as f32);
            }
            pos
        };
        assert_eq!(run(1, 0.0), Vec3::X * 100.0);
        assert!(run(1, 2.3).distance(run(64, 2.3)) < 0.001);
    }

    #[test]
    fn an_asked_puff_grows_thins_and_clears_the_camera() {
        let f = flow(2.0);
        assert_eq!((f.scale(0.0), f.scale(1.0)), (1.0, 6.0));
        assert!(f.scale(0.2) > 2.5, "most of the growth comes early");
        assert_eq!((f.fade(0.0, 0.0, 1e4), f.fade(5.0, 1.0, 1e4)), (0.0, 0.0));
        assert!(f.fade(1.0, 0.2, 1e4) > f.fade(2.0, 0.4, 1e4));
        assert!(f.fade(1.0, 0.2, 30.0) < 0.05 && f.fade(1.0, 0.2, 300.0) == f.fade(1.0, 0.2, 1e4));
    }
    #[test]
    fn dust_caps_and_culls() {
        let pool = Pool::default();
        assert!(pool.room(CAP));
        assert!(!pool.room(CAP + 1));
        assert!(nearby(Vec3::X * RANGE, Vec3::ZERO));
        assert!(!nearby(Vec3::X * (RANGE + 1.0), Vec3::ZERO));
        assert!(!nearby(Vec3::NAN, Vec3::ZERO));
    }
}
