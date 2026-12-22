//! Per-instance cloth registrations. Dropping the gameplay store retires its layer.
use super::{invalid_arg, types, wrong_stage, Data};
use std::{collections::BTreeMap, sync::Arc};

wasmtime::component::bindgen!({
    path: "../../schemas/codemod/wit-v04",
    world: "cloth-bindings",
    with: {
        "nvforever:api/types@0.1.0": crate::runtime::nvforever::api::types,
    },
});
use api::{Drape, Region, Sheet, Support};
pub use nvforever::api0_4_0::cloth as api;

#[derive(Clone)]
pub enum Registration {
    Outfit {
        base_only: bool,
        rules: Region,
        links: Drape,
    },
    Placed {
        base_only: bool,
        kind: Support,
        panel: Sheet,
    },
    Disabled,
}

#[derive(Clone, Default)]
pub struct Registrations {
    pub paths: BTreeMap<String, Registration>,
    pub wind: Option<api::WindField>,
}

impl Data {
    fn cloth_init(&self) -> Result<(), types::Error> {
        self.v04_claim_stage("cloth", "anim.rig")?;
        if !self.init {
            return Err(wrong_stage("register cloth during gameplay init"));
        }
        Ok(())
    }

    fn register_cloth(&mut self, path: String, value: Registration) -> Result<(), types::Error> {
        self.cloth_init()?;
        let path = path.replace('/', "\\").to_ascii_lowercase();
        if path.len() > 512
            || !path.starts_with("meshes\\")
            || !path.ends_with(".nif")
            || path.split('\\').any(|part| matches!(part, "" | "." | ".."))
            || path.chars().any(|c| c.is_control() || c == ':')
        {
            return Err(invalid_arg(
                "expected a relative meshes path ending in .nif",
            ));
        }
        let layer = self.cloth.get_or_insert_with(Arc::default);
        if layer.paths.len() >= 1024 && !layer.paths.contains_key(&path) {
            return Err(invalid_arg("cloth path limit exceeded"));
        }
        Arc::make_mut(layer).paths.insert(path, value);
        Ok(())
    }
}

fn valid(values: &[f32]) -> bool {
    values.iter().all(|x| (0.0..=1_000_000.0).contains(x))
}

fn valid_hem_lift(lift: f32) -> bool {
    (0.0..=1.0).contains(&lift)
}

#[cfg(test)]
mod tests {
    use super::valid_hem_lift;

    #[test]
    fn hem_lift_requires_a_finite_fraction() {
        for lift in [0.0, 0.5, 1.0] {
            assert!(valid_hem_lift(lift));
        }
        for lift in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.01, 1.01] {
            assert!(!valid_hem_lift(lift));
        }
    }
}

impl api::Host for Data {
    fn set_wind(&mut self, field: api::WindField) -> Result<(), types::Error> {
        self.cloth_init()?;
        if !valid(&[
            field.acceleration,
            field.gust_base,
            field.gust_amplitude,
            field.gust_frequency,
            field.mod_frequency,
        ]) || !field.mod_phase.is_finite()
            || [field.min_breeze, field.subtle, field.medium, field.high]
                .iter()
                .any(|x| !(0.0..=1.0).contains(x))
        {
            return Err(invalid_arg("invalid cloth wind field"));
        }
        Arc::make_mut(self.cloth.get_or_insert_with(Arc::default)).wind = Some(field);
        Ok(())
    }

    fn register_outfit(
        &mut self,
        path: String,
        base_only: bool,
        r: Region,
        p: Drape,
    ) -> Result<(), types::Error> {
        if !valid(&[
            r.leg_margin,
            r.near_leg_looseness,
            r.hip_margin,
            r.strip_width,
            r.strip_thickness,
            r.strip_below,
            r.strip_above,
            r.strip_weight,
            r.seam_margin,
            r.sample_weight,
            r.sample_quantile,
            r.min_radius,
            r.lower_weight,
            r.hem_fraction,
            r.hem_band,
            p.seg,
            p.blend,
            p.waist_pin,
            p.hem_pin,
            p.min_len,
            p.sample_span,
            p.mass,
            p.damping,
            p.wind,
            p.radius,
            p.swing,
            p.stiffness,
            p.tie_slack,
            p.tie_stiffness,
        ]) || [
            r.near_leg_looseness,
            r.strip_weight,
            r.sample_weight,
            r.sample_quantile,
            p.waist_pin,
            p.hem_pin,
            r.lower_weight,
            r.hem_fraction,
            p.damping,
        ]
        .iter()
        .any(|&x| x > 1.0)
            || !valid_hem_lift(p.hem_lift)
            || r.min_panel == 0
            || r.min_samples == 0
            || p.min_members == 0
            || !(3..=128).contains(&p.sectors)
            || !(2..=31).contains(&p.max_links)
            || [p.seg, p.blend, p.min_len, p.mass]
                .iter()
                .any(|x| !x.is_normal())
        {
            return Err(invalid_arg("invalid cloth region or drape"));
        }
        self.register_cloth(
            path,
            Registration::Outfit {
                base_only,
                rules: r,
                links: p,
            },
        )
    }

    fn register_placed(
        &mut self,
        path: String,
        base_only: bool,
        kind: Support,
        p: Sheet,
    ) -> Result<(), types::Error> {
        if !valid(&[
            p.min_span,
            p.edge_fraction,
            p.pole_height,
            p.pole_inset,
            p.pole_width,
            p.pole_gap,
            p.rod_margin,
            p.rod_min,
            p.rod_max,
            p.rod_height,
            p.rod_overlap,
            p.frame_margin,
            p.frame_min,
            p.frame_max,
            p.hull_depth,
            p.fade,
            p.min_free,
            p.cap_fraction,
            p.cap_limit,
            p.normal_weight,
            p.damping,
            p.wind,
            p.swing,
            p.stiffness,
            p.tie_slack,
            p.tie_stiffness,
        ]) || !(2..=32).contains(&p.strips)
            || !(2..=32).contains(&p.knots)
            || p.strips * p.knots > 255
            || p.min_members == 0
            || p.frame_min > p.frame_max
            || p.rod_min > p.rod_max
            || !p.fade.is_normal()
            || !p.min_span.is_normal()
            || !p.cap_limit.is_normal()
            || p.normal_weight > 1.0
            || p.damping > 1.0
            || p.min_free > 1.0
        {
            return Err(invalid_arg("invalid cloth sheet"));
        }
        self.register_cloth(
            path,
            Registration::Placed {
                base_only,
                kind,
                panel: p,
            },
        )
    }

    fn disable(&mut self, path: String) -> Result<(), types::Error> {
        self.register_cloth(path, Registration::Disabled)
    }
}
