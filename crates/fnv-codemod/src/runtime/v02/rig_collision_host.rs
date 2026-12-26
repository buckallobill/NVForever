use super::*;
use crate::phase2d::{
    validate_quat, Phase2dCommand, RigColliders, RigGeometry, RigShape, MAX_RIG_SHAPES,
};
use crate::runtime::v04::local_rig_colliders;
use rig_collision as api;

fn length(v: f32) -> Result<f32, types::Error> {
    if (0.01..=4096.).contains(&v) {
        Ok(v)
    } else {
        Err(invalid_arg("shape length outside 0.01..4096".into()))
    }
}

fn shape(s: api::Shape) -> Result<RigShape, types::Error> {
    let offset = from_wit_vec3(s.local_offset);
    if offset.iter().any(|v| !v.is_finite() || v.abs() > 100_000.)
        || s.bone
            .as_ref()
            .is_some_and(|s| s.is_empty() || s.len() > 128)
    {
        return Err(invalid_arg("invalid rig offset or joint name".into()));
    }
    let rot = validate_quat(
        s.local_rot
            .map(|q| [q.x, q.y, q.z, q.w])
            .unwrap_or([0., 0., 0., 1.]),
        "local_rot",
    )
    .map_err(invalid_arg)?;
    let geometry = match s.geometry {
        api::Primitive::Sphere(r) => RigGeometry::Sphere(length(r)?),
        api::Primitive::Capsule(c) => {
            RigGeometry::Capsule(length(c.radius)?, length(c.half_height)?)
        }
        api::Primitive::Box(v) => RigGeometry::Box([length(v.x)?, length(v.y)?, length(v.z)?]),
    };
    Ok(RigShape {
        bone: s.bone,
        offset,
        rot,
        geometry,
    })
}

impl Data {
    fn edit_rig_collision(
        &mut self,
        raw: u64,
        request: Option<api::Spec>,
        local: bool,
    ) -> Result<(), types::Error> {
        if local && self.api < crate::ApiVersion::V04 {
            return Err(gameplay::error(
                ErrorCode::Denied,
                "local-rig-colliders requires api = \"0.4\"",
            ));
        }
        self.v02_stage("rig-collision", "world.collide", request.is_some())?;
        let owner = &self.scope.owner;
        let mut state = self.scope.state();
        if !state.phase2d().is_some_and(|h| local || h.attachment_authority()) {
            return Err(gameplay::error(
                ErrorCode::Denied,
                "rig collision requires the world host",
            ));
        }
        let missing = || gameplay::error(ErrorCode::NotFound, "unknown skinned rig");
        let token = HandleToken::new(raw).ok_or_else(missing)?;
        state
            .handles()
            .get(owner, token, owned_handles::HandleKind::SkinnedRig)
            .map_err(|_| missing())?;
        let spec = if let Some(r) = request {
            if !(1..=MAX_RIG_SHAPES).contains(&r.shapes.len())
                || r.ignore.len() > 32
                || r.ignore.contains(&0)
            {
                return Err(invalid_arg(
                    "expected 1..16 shapes and at most 32 nonzero actor IDs".into(),
                ));
            }
            if !state.check_rig_budget(owner, token, local) {
                return Err(invalid_arg("solid rig limit reached".into()));
            }
            Some(RigColliders {
                shapes: r.shapes.into_iter().map(shape).collect::<Result<_, _>>()?,
                ignore: r.ignore,
                actors: !matches!(r.collides_with, api::Mask::WorldOnly),
                world: !matches!(r.collides_with, api::Mask::Actors),
            })
        } else {
            None
        };
        state.record_phase2d_command(owner, Phase2dCommand::RigColliders { token, spec, local });
        Ok(())
    }
}

impl api::Host for Data {
    fn set_rig_colliders(&mut self, rig: u64, request: api::Spec) -> Result<(), types::Error> {
        self.edit_rig_collision(rig, Some(request), false)
    }
    fn clear_rig_colliders(&mut self, rig: u64) -> Result<(), types::Error> {
        self.edit_rig_collision(rig, None, false)
    }
}

impl local_rig_colliders::Host for Data {
    fn set_local_rig_colliders(&mut self, rig: u64, shapes: Vec<api::Shape>) -> Result<(), types::Error> {
        let request = api::Spec { shapes, ignore: Vec::new(), collides_with: api::Mask::Actors };
        self.edit_rig_collision(rig, Some(request), true)
    }
    fn clear_local_rig_colliders(&mut self, rig: u64) -> Result<(), types::Error> {
        self.edit_rig_collision(rig, None, true)
    }
}
