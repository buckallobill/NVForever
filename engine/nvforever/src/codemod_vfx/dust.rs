//! High quality uses three overlapping, independently drifting soft slices.
//! No plugin, pass, or scheduled system. Only drive_vfx can activate the pool.
use super::*;
use crate::codemod_gltf_pbr::CodemodPbrMaterial;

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

struct Slice {
    entity: Entity,
    material: Handle<CodemodPbrMaterial>,
    pos: Vec3,
    vel: Vec3,
    age: f32,
    lifetime: f32,
    size: f32,
    opacity: f32,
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
        spec: &ParticleEmitterSpec,
        origin: Vec3,
        rng: &mut u64,
    ) {
        let (mesh, texture) = assets;
        let rgb = spec.color_start;
        for i in 0..SLICES {
            let size = spec.size_start * (0.8 + next_lcg(rng) * 0.4);
            let offset = if i == 0 { Vec3::ZERO } else { sample_sphere_offset(size * 0.28, rng) };
            let pos = origin + offset + Vec3::Y * size * 0.18;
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
            let entity = commands.spawn((
                Mesh3d(mesh.clone()), MeshMaterial3d(material.clone()),
                Transform::from_translation(pos), NotShadowCaster,
            )).id();
            self.active.push(Slice {
                entity, material, pos,
                vel: nvf_play::space::to_bevy(spec.velocity) + offset * 0.8,
                age: 0.0, lifetime: spec.lifetime, size, opacity: spec.alpha * 0.46,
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
            s.vel = s.vel.lerp(drift, drag);
            s.pos += s.vel * dt;
            if s.age >= s.lifetime || !nearby(s.pos, eye) {
                commands.entity(s.entity).try_despawn();
                self.spare.push(s.material.clone());
                return false;
            }
            let t = s.age / s.lifetime;
            if let Ok((mut tf, _)) = transforms.get_mut(s.entity) {
                tf.translation = s.pos;
                tf.rotation = rotation;
                tf.scale = Vec3::splat(s.size * (1.0 + 1.2 * t));
            }
            if let Some(mut mat) = materials.get_mut(&s.material) {
                let fade = (t * 8.0).min(1.0) * (1.0 - t).powi(2);
                mat.base.base_color.set_alpha(s.opacity * fade);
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
