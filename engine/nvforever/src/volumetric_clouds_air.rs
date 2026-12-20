//! Camera-to-cloud air colour sampled from the weather's diffuse dome.
//!
//! The haze distant clouds fade toward (`air_low` at the horizon, `air_high` at 20 degrees,
//! volumetric_clouds_march.wesl `vc_air_colour`) is the sky drawn behind them, in the units of the
//! clouds' own colour: under display lighting the dome mesh's vertex colours (the weather's linear
//! colours) times the sky level, as sky.wesl scales the dome; under Physical lighting the same
//! ring colours blended toward the physical sky as sky.wesl draws the dome then
//! (sky.rs `SkyState::physical_dome`), times the sky level, in linear light like the clouds lit by
//! `SkyState::physical_cloud_light` (composed without the tonemapper's inverse,
//! volumetric_clouds.rs `compose_uniform`). Both held to 0..=[`MAX_LIGHT`] per channel [design].
use super::{CloudVolumeUniform, VolumeInputs, MAX_LIGHT};
use crate::sky::SkyState;
use bevy::mesh::VertexAttributeValues;
use bevy::prelude::*;

// The two dome rings bracketing a given elevation, and their interpolation weight.
#[derive(Clone, Copy)]
struct RingSample {
    below: usize,
    above: usize,
    weight: f32,
}

impl RingSample {
    fn at(positions: &[[f32; 3]], elevation: f32) -> Option<Self> {
        let mut below = None;
        let mut above = None;
        for (index, &p) in positions.iter().enumerate() {
            // Dome vertices use game coordinates, with Z up.
            let Some(dir) = Vec3::from_array(p).try_normalize() else { continue };
            if dir.z <= elevation && below.is_none_or(|(z, _)| dir.z > z) {
                below = Some((dir.z, index));
            }
            if dir.z >= elevation && above.is_none_or(|(z, _)| dir.z < z) {
                above = Some((dir.z, index));
            }
        }
        let (lo, i) = below.or(above)?;
        let (hi, j) = above.or(below)?;
        let weight = if hi > lo { (elevation - lo) / (hi - lo) } else { 0.0 };
        Some(Self { below: i, above: j, weight })
    }

    /// The mesh's colour at the sampled elevation: the bracketing rings' vertex colours, linear
    /// between them.
    fn ring(self, colors: &[[f32; 4]]) -> Option<Vec3> {
        let a = Vec4::from_array(*colors.get(self.below)?).truncate();
        let b = Vec4::from_array(*colors.get(self.above)?).truncate();
        Some(a.lerp(b, self.weight))
    }

    #[cfg(test)]
    fn colour(self, colors: &[[f32; 4]], scale: f32) -> Option<Vec3> {
        bounded(self.ring(colors)? * scale)
    }
}

/// A haze colour held to 0..=[`MAX_LIGHT`] per channel; none when not finite.
fn bounded(c: Vec3) -> Option<Vec3> {
    c.is_finite().then(|| c.clamp(Vec3::ZERO, Vec3::splat(MAX_LIGHT)))
}

/// The sines of the sampled elevations: the horizon and 20 degrees.
fn ring_sines() -> [f32; 2] {
    [0.0, 20.0_f32.to_radians().sin()]
}

/// Sample the actual diffuse vertex colours at the horizon and 20 degrees. The positions
/// are inspected once per dome. Its coloured vertices already track the hour and weather.
pub(super) struct Dome([RingSample; 2]);

impl Dome {
    pub(super) fn new(mesh: &Mesh) -> Option<Self> {
        let VertexAttributeValues::Float32x3(pos) = mesh.attribute(Mesh::ATTRIBUTE_POSITION)? else { return None };
        let [low, high] = ring_sines();
        Some(Self([RingSample::at(pos, low)?, RingSample::at(pos, high)?]))
    }

    /// The haze colours into the uniform (the module doc): `physical` the sky under Physical
    /// lighting, `None` under display lighting, which reads the mesh's colours alone.
    pub(super) fn write(&self, mesh: &Mesh, i: &VolumeInputs, u: &mut CloudVolumeUniform, strength: f32, physical: Option<&SkyState>) {
        let Some(VertexAttributeValues::Float32x4(colors)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR) else { return };
        let sines = ring_sines();
        let haze = |k: usize| {
            let ring = self.0[k].ring(colors)?;
            let sky = match physical {
                Some(sky) => Vec3::from_array(sky.physical_dome_at(ring.to_array(), sines[k])),
                None => ring,
            };
            bounded(sky * i.sky_scale)
        };
        let (Some(low), Some(high)) = (haze(0), haze(1)) else { return };
        u.air_low = low.extend(strength);
        u.air_high = high.extend(i.plane_height - i.above_ground);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dome_sample_uses_live_linear_colours_between_the_bracketing_rings() {
        let pos = [[1.0, 0.0, 0.0], [3.0, 0.0, 4.0]];
        let s = RingSample::at(&pos, 0.4).unwrap();
        let colors = [[0.1, 0.2, 0.3, 1.0], [0.3, 0.4, 0.5, 1.0]];
        assert!(s.colour(&colors, 2.0).unwrap().abs_diff_eq(Vec3::new(0.4, 0.6, 0.8), 1e-6));
        assert!(s.colour(&[], 1.0).is_none());
        assert!(RingSample::at(&[[0.0; 3]], 0.0).is_none());
    }

    /// A dome of four rings (game axes, z up: the horizon, 10, 30 and 90 degrees), each its own colour.
    fn dome_mesh() -> Mesh {
        use bevy::asset::RenderAssetUsages;
        use bevy::mesh::PrimitiveTopology;
        let ring = |deg: f32| {
            let (s, c) = deg.to_radians().sin_cos();
            [700.0 * c, 0.0, 700.0 * s]
        };
        let pos = vec![ring(0.0), ring(10.0), ring(30.0), ring(90.0)];
        let colors = vec![[0.30, 0.28, 0.25, 1.0], [0.22, 0.25, 0.40, 1.0], [0.10, 0.15, 0.60, 1.0], [0.02, 0.05, 0.90, 1.0]];
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
            .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
    }

    /// A clear sky at `hour` whose dome the physical sky mostly takes.
    fn clear_sky(hour: f32) -> SkyState {
        use fnv_world::sky::{ColorType, Weather};
        let mut s = crate::sky::authored_session_sky();
        s.climate.sunrise = (5.0, 7.0);
        s.climate.sunset = (18.0, 20.0);
        s.hour = hour;
        let mut cols = vec![vec![[0u8; 3]; 4]; 10];
        cols[ColorType::SkyUpper as usize] = vec![[40, 46, 255]; 4];
        cols[ColorType::Horizon as usize] = vec![[200, 180, 160]; 4];
        cols[ColorType::Sunlight as usize] = vec![[255, 240, 220]; 4];
        s.weather = Weather { classification: 1, fog: [5_000.0, 120_000.0, 0.0, 0.0, 1.0, 1.0], colors: cols, ..Default::default() };
        s
    }

    /// The haze written for the mesh under `physical` (or display lighting) at `scale`.
    fn written(mesh: &Mesh, scale: f32, physical: Option<&SkyState>) -> CloudVolumeUniform {
        let dome = Dome::new(mesh).expect("rings");
        let i = VolumeInputs { sky_scale: scale, plane_height: 24_000.0, above_ground: 20_000.0, ..Default::default() };
        let mut u = CloudVolumeUniform::default();
        dome.write(mesh, &i, &mut u, 0.82, physical);
        u
    }

    /// Display lighting reads the mesh's colours alone, as before #5080: the bracketing rings' colours,
    /// linear between them, times the sky level, held to MAX_LIGHT; the strength and the ground
    /// reference in w.
    #[test]
    fn display_lighting_hazes_toward_the_mesh_colours() {
        let mesh = dome_mesh();
        let ten = 10.0_f32.to_radians().sin();
        let w = (20.0_f32.to_radians().sin() - ten) / (30.0_f32.to_radians().sin() - ten);
        for scale in [1.0, 1.55] {
            let u = written(&mesh, scale, None);
            assert!(u.air_low.truncate().abs_diff_eq(Vec3::new(0.30, 0.28, 0.25) * scale, 1e-6), "{scale}: {}", u.air_low);
            let high = Vec3::new(0.22, 0.25, 0.40).lerp(Vec3::new(0.10, 0.15, 0.60), w) * scale;
            assert!(u.air_high.truncate().abs_diff_eq(high, 1e-5), "{scale}: {} against {high}", u.air_high);
            assert_eq!((u.air_low.w, u.air_high.w), (0.82, 4_000.0));
        }
        let huge = written(&mesh, 1e9, None);
        assert_eq!(huge.air_low.truncate(), Vec3::splat(MAX_LIGHT), "held to MAX_LIGHT");
        assert_eq!(written(&mesh, f32::NAN, None), CloudVolumeUniform::default(), "nothing written for a broken level");
    }

    /// Physical lighting hazes toward the dome as sky.wesl draws it then: the same ring colours blended
    /// toward the physical sky (sky.rs `physical_dome_at`), at the horizon and 20 degrees, times the
    /// sky level, held to MAX_LIGHT; on a clear day that is the physical sky, not the weather's colours.
    #[test]
    fn physical_lighting_hazes_toward_the_physical_dome() {
        let mesh = dome_mesh();
        let dome = Dome::new(&mesh).expect("rings");
        let Some(VertexAttributeValues::Float32x4(colors)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR) else { panic!("colours") };
        let sines = ring_sines();
        for hour in [13.0, 17.5, 23.0] {
            let sky = clear_sky(hour);
            let scale = sky.sky_scale();
            let u = written(&mesh, scale, Some(&sky));
            for (k, got) in [u.air_low, u.air_high].into_iter().enumerate() {
                let ring = dome.0[k].ring(colors).expect("ring");
                let want = (Vec3::from_array(sky.physical_dome_at(ring.to_array(), sines[k])) * scale).clamp(Vec3::ZERO, Vec3::splat(MAX_LIGHT));
                assert_eq!(got.truncate(), want, "{hour}: ring {k}");
                let display = (ring * scale).clamp(Vec3::ZERO, Vec3::splat(MAX_LIGHT));
                if hour == 13.0 {
                    assert!((got.truncate() - display).abs().max_element() > 1e-3, "{hour}: ring {k} is the physical sky's, {got} against {display}");
                }
            }
            assert_eq!((u.air_low.w, u.air_high.w), (0.82, 4_000.0));
        }
    }
}
