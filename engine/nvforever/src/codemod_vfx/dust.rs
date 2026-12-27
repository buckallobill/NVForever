//! High quality uses three overlapping, independently drifting soft slices.
//! No plugin, pass, or scheduled system. Only drive_vfx can activate the pool.
use super::*;
use crate::codemod_gltf_pbr::CodemodPbrMaterial;
use fnv_codemod::phase2a::PuffMotion;

const CAP: usize = 384;
const SLICES: usize = 3;
const RANGE: f32 = 5600.0;

#[derive(Resource, Default, Clone, Copy, PartialEq, Eq)]
pub enum DustQuality {
    Off,
    Low,
    #[default]
    High,
}

impl DustQuality {
    pub const CHOICES: [Self; 3] = [Self::Off, Self::Low, Self::High];

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Low => "Low",
            Self::High => "High",
        }
    }

    pub(super) fn slices(self, has_pbr: bool) -> usize {
        if self == Self::High && has_pbr { SLICES } else { 1 }
    }
}

pub(super) fn nearby(pos: Vec3, camera: Vec3) -> bool {
    pos.distance_squared(camera) <= RANGE * RANGE
}

/// How long an asked-for puff takes to show, seconds [design].
const SHOW: f32 = 0.12;
/// How far over its place a puff starts, of its size [design].
const LIFT: f32 = 0.18;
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
    /// The puff's first size as asked, the same for all its slices.
    asked: f32,
    phase: f32,
}

impl Flow {
    /// The puff's middle after `dt` more seconds: its speed gives way to the wind and the rise.
    fn drift(&mut self, vel: &mut Vec3, wind: Vec2, dt: f32) {
        let m = &self.motion;
        if m.drag <= 1e-3 {
            self.middle += *vel * dt;
            return;
        }
        let to = Vec3::new(wind.x * m.wind, m.rise, wind.y * m.wind);
        let kept = (-m.drag * dt).exp();
        self.middle += to * dt + (*vel - to) * ((1.0 - kept) / m.drag);
        *vel = to + (*vel - to) * kept;
    }

    /// Its size over the first one, `t` of its life gone: quick at first, then slower.
    fn scale(&self, t: f32) -> f32 {
        1.0 + (self.motion.growth - 1.0) * t.powf(0.6)
    }

    fn place(&self, size: f32, age: f32, t: f32) -> Vec3 {
        let scale = self.scale(t);
        let turn = |a: f32| (a + TURN * age).sin() - a.sin();
        let swirl = Vec3::new(turn(self.phase), 0.4 * turn(self.phase * 1.7), turn(self.phase + 1.9));
        // A grown puff stands on the ground rather than half in it.
        self.middle + self.offset * scale + swirl * (self.motion.swirl / TURN) + Vec3::Y * size * (scale - 1.0) * 0.25
    }

    /// The middle of the whole puff, the same for all its slices: as [`Self::place`], without what
    /// each has of its own.
    fn heart(&self, size: f32, t: f32) -> Vec3 {
        self.middle + Vec3::Y * ((self.asked - size) * LIFT + self.asked * (self.scale(t) - 1.0) * 0.25)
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

/// The nearest a simple particle (no drag, no wind of its own) comes to a puff that moves as
/// asked: the same way covered over its life.
pub(super) fn simple(spec: &ParticleEmitterSpec, motion: &PuffMotion, wind: Vec2) -> ParticleEmitterSpec {
    let mut spec = spec.clone();
    let own = if motion.drag <= 1e-3 {
        1.0
    } else {
        let x = motion.drag * spec.lifetime.max(1e-3);
        (1.0 - (-x).exp()) / x
    };
    let to = if motion.drag <= 1e-3 {
        [0.0; 3]
    } else {
        // Bevy's z is the game's south.
        [wind.x * motion.wind, -wind.y * motion.wind, motion.rise]
    };
    for (v, to) in spec.velocity.iter_mut().zip(to) {
        *v = to + (*v - to) * own;
    }
    spec.size_end = spec.size_start * motion.growth;
    spec
}

struct Slice {
    entity: Entity,
    material: Handle<CodemodPbrMaterial>,
    pos: Vec3,
    vel: Vec3,
    /// The middle of the whole puff, where its shade is looked up, and without a [`Flow`] its speed.
    heart: Vec3,
    heart_vel: Vec3,
    age: f32,
    lifetime: f32,
    size: f32,
    opacity: f32,
    flow: Option<Flow>,
}

#[derive(Default)]
pub(super) struct Pool {
    active: Vec<Slice>,
    spare: Vec<Handle<CodemodPbrMaterial>>,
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

    pub(super) fn emit(
        &mut self,
        commands: &mut Commands,
        materials: &mut Assets<CodemodPbrMaterial>,
        assets: (Handle<Mesh>, Handle<Image>),
        (spec, motion, facing_light): (&ParticleEmitterSpec, Option<PuffMotion>, bool),
        origin: Vec3,
        rng: &mut u64,
    ) {
        let (mesh, texture) = assets;
        let rgb = spec.color_start;
        for i in 0..SLICES {
            let size = spec.size_start * (0.8 + next_lcg(rng) * 0.4);
            let offset = if i == 0 { Vec3::ZERO } else { sample_sphere_offset(size * 0.28, rng) };
            let pos = origin + offset + Vec3::Y * size * LIFT;
            let heart = origin + Vec3::Y * spec.size_start * LIFT;
            let material = self.spare.pop().unwrap_or_else(|| materials.add(CodemodPbrMaterial {
                base: StandardMaterial {
                    base_color_texture: Some(texture.clone()),
                    alpha_mode: AlphaMode::Blend,
                    perceptual_roughness: 1.0,
                    reflectance: 0.0,
                    cull_mode: None,
                    ..default()
                },
                extension: default(),
            }));
            let mut mat = materials.get_mut(&material).expect("pool holds a strong material handle");
            mat.base.base_color = Color::linear_rgba(rgb.r, rgb.g, rgb.b, 0.0);
            mat.extension.params.scalars.w = (size * 0.32).max(0.1);
            mat.extension.params.dust_middle = heart.extend(0.0);
            mat.extension.facing_light = facing_light;
            let own = nvf_play::space::to_bevy(spec.velocity);
            let (vel, flow) = match motion {
                None => (own + offset * 0.8, None),
                Some(motion) => {
                    let phase = next_lcg(rng) * std::f32::consts::TAU;
                    (own, Some(Flow { motion, offset, middle: pos - offset, asked: spec.size_start, phase }))
                }
            };
            let entity = commands.spawn((
                Mesh3d(mesh.clone()), MeshMaterial3d(material.clone()),
                Transform::from_translation(pos), NotShadowCaster,
            )).id();
            self.active.push(Slice {
                entity, material, pos,
                vel, heart, heart_vel: own, age: 0.0, lifetime: spec.lifetime, size, opacity: spec.alpha * 0.46, flow,
            });
        }
    }

    pub(super) fn advance(
        &mut self,
        commands: &mut Commands,
        materials: &mut Assets<CodemodPbrMaterial>,
        transforms: &mut Query<(&mut Transform, &mut Visibility)>,
        camera: (Vec3, Quat),
        wind: Vec2,
        dt: f32,
    ) {
        let (eye, rotation) = camera;
        let drift = Vec3::new(wind.x, 0.0, wind.y) * 0.24;
        let drag = 1.0 - (-2.3 * dt).exp();
        self.active.retain_mut(|s| {
            s.age += dt;
            let t = s.age / s.lifetime;
            if let Some(flow) = &mut s.flow {
                flow.drift(&mut s.vel, wind, dt);
                s.pos = flow.place(s.size, s.age, t.min(1.0));
                s.heart = flow.heart(s.size, t.min(1.0));
            } else {
                s.vel = s.vel.lerp(drift, drag);
                s.pos += s.vel * dt;
                s.heart_vel = s.heart_vel.lerp(drift, drag);
                s.heart += s.heart_vel * dt;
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
                    mat.extension.params.scalars.w = (s.size * scale * 0.32).max(0.1);
                    flow.fade(s.age, t, s.pos.distance(eye))
                } else {
                    (t * 8.0).min(1.0) * (1.0 - t).powi(2)
                };
                mat.base.base_color.set_alpha(s.opacity * fade);
                mat.extension.params.dust_middle = s.heart.extend(0.0);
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
        assert_eq!(state.dust.active.capacity() + state.dust.spare.capacity(), 0);
    }

    fn flow(drag: f32) -> Flow {
        let motion = PuffMotion { growth: 6.0, wind: 0.5, rise: 20.0, drag, swirl: 15.0, camera_fade: 300.0 };
        Flow { motion, offset: Vec3::X * 5.0, middle: Vec3::ZERO, asked: 60.0, phase: 1.0 }
    }

    #[test]
    fn an_asked_puff_goes_with_the_wind_at_any_frame_rate() {
        let wind = Vec2::new(120.0, -40.0);
        let run = |dt: f32| {
            let (mut f, mut vel, steps) = (flow(2.0), Vec3::new(-300.0, 0.0, 0.0), (4.0 / dt).round() as u32);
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
        assert!((f.middle.x + 150.0).abs() < 0.1 && f.middle.z == 0.0 && f.middle.y > 1000.0, "{}", f.middle);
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

    /// Hoof and wheel dust asks for no motion: place, size, softness, opacity and life have to stay
    /// what they were before puffs could be asked to move.
    #[test]
    fn a_puff_asked_for_nothing_is_the_plain_one() {
        use bevy::ecs::system::SystemState;
        type Params<'w, 's> = (
            Commands<'w, 's>,
            ResMut<'w, Assets<CodemodPbrMaterial>>,
            Query<'w, 's, (&'static mut Transform, &'static mut Visibility)>,
        );
        let mut world = World::new();
        world.init_resource::<Assets<CodemodPbrMaterial>>();
        // The renderer's plugins do this in the game.
        world.register_required_components::<Mesh3d, Visibility>();
        let spec = ParticleEmitterSpec {
            anchor: VfxAnchor::World([0.0; 3]),
            velocity: [30.0, -12.0, 40.0],
            spread_angle: 0.15,
            rate: 0.0,
            lifetime: 1.0,
            size_start: 50.0,
            size_end: 110.0,
            color_start: Rgb::new(0.6, 0.5, 0.4),
            color_end: Rgb::new(0.6, 0.5, 0.4),
            alpha: 0.8,
            gravity: 0.0,
            texture: None,
            burst_count: 1,
            additive: false,
            emit_radius: 0.0,
        };
        let (origin, wind) = (Vec3::new(100.0, 20.0, -300.0), Vec2::new(90.0, -40.0));
        let mut pool = Pool::default();
        let mut params = SystemState::<Params>::new(&mut world);

        let mut rng = 77;
        {
            let (mut commands, mut materials, _) = params.get_mut(&mut world).unwrap();
            pool.emit(&mut commands, &mut materials, (Handle::default(), Handle::default()), (&spec, None, false), origin, &mut rng);
        }
        params.apply(&mut world);

        // The plain puff, written out once more.
        let mut like = 77;
        let mut expected: Vec<(Vec3, Vec3, f32)> = (0..SLICES).map(|i| {
            let size = 50.0 * (0.8 + next_lcg(&mut like) * 0.4);
            let offset = if i == 0 { Vec3::ZERO } else { sample_sphere_offset(size * 0.28, &mut like) };
            (origin + offset + Vec3::Y * size * 0.18, Vec3::new(30.0, 40.0, 12.0) + offset * 0.8, size)
        }).collect();
        assert_eq!(rng, like, "it draws the same random numbers");

        let mut age = 0.0;
        for dt in [0.016, 0.033, 0.007, 0.1, 0.25, 0.4] {
            {
                let (mut commands, mut materials, mut transforms) = params.get_mut(&mut world).unwrap();
                pool.advance(&mut commands, &mut materials, &mut transforms, (origin, Quat::IDENTITY), wind, dt);
            }
            params.apply(&mut world);
            age += dt;
            assert_eq!(pool.len(), SLICES);
            for (slice, (pos, vel, size)) in pool.active.iter().zip(&mut expected) {
                *vel = vel.lerp(Vec3::new(wind.x, 0.0, wind.y) * 0.24, 1.0 - (-2.3 * dt).exp());
                *pos += *vel * dt;
                let tf = world.get::<Transform>(slice.entity).unwrap();
                assert_eq!((tf.translation, tf.scale), (*pos, Vec3::splat(*size * (1.0 + 1.2 * age))));
                let mat = world.resource::<Assets<CodemodPbrMaterial>>().get(&slice.material).unwrap();
                let fade = (age * 8.0).min(1.0) * (1.0 - age).powi(2);
                assert_eq!(mat.base.base_color.alpha(), 0.8 * 0.46 * fade);
                assert_eq!(mat.extension.params.scalars.w, (*size * 0.32).max(0.1));
            }
        }
        {
            let (mut commands, mut materials, mut transforms) = params.get_mut(&mut world).unwrap();
            pool.advance(&mut commands, &mut materials, &mut transforms, (origin, Quat::IDENTITY), wind, 0.25);
        }
        assert!(!pool.running(), "its life is over after a second");
    }

    #[test]
    fn all_slices_of_a_puff_take_their_shade_from_its_middle() {
        use bevy::ecs::system::SystemState;
        type Params<'w, 's> = (
            Commands<'w, 's>,
            ResMut<'w, Assets<CodemodPbrMaterial>>,
            Query<'w, 's, (&'static mut Transform, &'static mut Visibility)>,
        );
        let motion = PuffMotion { growth: 2.8, wind: 0.5, rise: 14.0, drag: 2.0, swirl: 10.0, camera_fade: 250.0 };
        let spec = ParticleEmitterSpec {
            anchor: VfxAnchor::World([0.0; 3]),
            velocity: [30.0, -12.0, 40.0],
            spread_angle: 0.0,
            rate: 0.0,
            lifetime: 1.0,
            size_start: 72.0,
            size_end: 72.0,
            color_start: Rgb::new(0.3, 0.2, 0.1),
            color_end: Rgb::new(0.3, 0.2, 0.1),
            alpha: 0.8,
            gravity: 0.0,
            texture: None,
            burst_count: 1,
            additive: false,
            emit_radius: 0.0,
        };
        let origin = Vec3::new(100.0, 20.0, -300.0);
        for motion in [None, Some(motion)] {
            let mut world = World::new();
            world.init_resource::<Assets<CodemodPbrMaterial>>();
            world.register_required_components::<Mesh3d, Visibility>();
            let mut pool = Pool::default();
            let mut params = SystemState::<Params>::new(&mut world);
            let mut rng = 77;
            {
                let (mut commands, mut materials, _) = params.get_mut(&mut world).unwrap();
                pool.emit(&mut commands, &mut materials, (Handle::default(), Handle::default()), (&spec, motion, false), origin, &mut rng);
            }
            params.apply(&mut world);
            for step in 0..6 {
                if step > 0 {
                    let (mut commands, mut materials, mut transforms) = params.get_mut(&mut world).unwrap();
                    pool.advance(&mut commands, &mut materials, &mut transforms, (origin, Quat::IDENTITY), Vec2::new(90.0, -40.0), 0.1);
                }
                params.apply(&mut world);
                let materials = world.resource::<Assets<CodemodPbrMaterial>>();
                let middles: Vec<Vec3> = pool.active.iter()
                    .map(|s| materials.get(&s.material).unwrap().extension.params.dust_middle.truncate()).collect();
                assert_eq!(middles.len(), SLICES);
                for (slice, middle) in pool.active.iter().zip(&middles) {
                    assert!(middle.distance(middles[0]) < 0.01, "step {step}: {middles:?}");
                    assert!(middle.distance(slice.pos) < 72.0, "step {step}: {middle} {}", slice.pos);
                }
                if step == 0 {
                    assert_eq!(middles[0], origin + Vec3::Y * 72.0 * LIFT);
                } else {
                    assert!(middles[0].y > origin.y + 72.0 * LIFT, "it goes with the puff: {}", middles[0]);
                }
            }
        }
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

    #[test]
    fn dust_falls_back_to_one_simple_puff() {
        assert_eq!(DustQuality::Off.slices(true), 1);
        assert_eq!(DustQuality::Low.slices(true), 1);
        assert_eq!(DustQuality::High.slices(false), 1);
        assert_eq!(DustQuality::High.slices(true), 3);
    }
}
