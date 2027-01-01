//! Engine-independent adapter for the visual component interfaces.

use super::{
    gameplay::{error, trap},
    nvforever::api::{
        nif_data,
        visual_bones::{self, Skeleton},
        world_query,
    },
    types, Data, ErrorCode, GuestError,
};
use std::{collections::BTreeMap, sync::Arc};
use wasmtime::{component::Resource, Result};

pub use super::nvforever::api::types::{
    Quat as BoneRotation, Transform as BoneTransform, Vec3 as VisualVec3,
};
pub use super::nvforever::api::world_query::Hit as RaycastHit;

/// Animated base pose for one actor's loaded 3D. A view lives for one guest
/// call. Reads use the base pose even after an override is written.
pub trait VisualSkeletonView: Send {
    fn bone(&self, name: &str) -> Option<u32>;
    fn bone_names(&self) -> Vec<String>;
    fn world_transform(&self, bone: u32) -> Option<BoneTransform>;
    fn local_transform(&self, bone: u32) -> Option<BoneTransform>;
    fn parent(&self, bone: u32) -> Option<u32>;
}

/// The adapter applies overrides before skinning and owns conflict resolution
/// (later mod load order wins) and actor unload cleanup.
pub trait VisualBonesHost: Send + Sync {
    fn skeleton_of(
        &self,
        actor: u32,
    ) -> std::result::Result<Box<dyn VisualSkeletonView>, GuestError>;
    fn velocity(&self, actor: u32) -> VisualVec3;
    fn is_first_person(&self, actor: u32) -> bool;
    fn camera_distance(&self, actor: u32) -> f32;
    fn is_ragdolled(&self, actor: u32) -> bool;
    fn set_local_override(&self, mod_id: &str, actor: u32, bone: u32, transform: BoneTransform);
    /// Remove the mod-owned override by index, including bones removed from the rig.
    fn clear_override(&self, mod_id: &str, actor: u32, bone: u32);

    /// Remove every override owned by this mod, including after reclaim or
    /// shutdown outside the render stage. Adapters may queue the removal.
    fn clear_mod_overrides(&self, mod_id: &str);
}

pub trait NifDataHost: Send + Sync {
    fn string_data(&self, model_of: u32, node: Option<&str>, name: &str) -> Option<String>;
    fn float_data(&self, model_of: u32, node: Option<&str>, name: &str) -> Option<f32>;
    fn int_data(&self, model_of: u32, node: Option<&str>, name: &str) -> Option<i32>;
}

pub trait WorldQueryHost: Send + Sync {
    /// Intersect a segment with the static world.
    fn raycast(&self, from: VisualVec3, to: VisualVec3) -> Option<RaycastHit>;
    fn wind(&self) -> VisualVec3;
    fn water_height_at(&self, point: VisualVec3) -> Option<f32>;
}

/// Callbacks run synchronously. Keep them bounded to preserve the epoch budget.
pub trait VisualHost: VisualBonesHost + NifDataHost + WorldQueryHost {}
impl<T: VisualBonesHost + NifDataHost + WorldQueryHost> VisualHost for T {}

struct View {
    actor: u32,
    skeleton: Box<dyn VisualSkeletonView>,
}

const MAX_SKELETON_HANDLES: usize = 1024;

pub(super) struct State {
    host: Option<Arc<dyn VisualHost>>,
    id: String,
    views: BTreeMap<u32, View>,
    next: u32,
    outstanding: usize,
    pub(super) in_tick: bool,
    pub(super) epoch_grace: Option<u64>,
    wrote_override: bool,
}

fn wrong_stage() -> types::Error {
    error(
        ErrorCode::WrongStage,
        "visual API requires the visual instance",
    )
}

impl State {
    pub(super) fn new(host: Option<Arc<dyn VisualHost>>, id: String) -> Self {
        Self {
            host,
            id,
            views: BTreeMap::new(),
            next: 0,
            outstanding: 0,
            in_tick: false,
            epoch_grace: None,
            wrote_override: false,
        }
    }

    pub(super) fn end_call(&mut self) {
        self.in_tick = false;
        self.epoch_grace = None;
        // A retained canonical handle may still be dropped by the guest.
        // Its rep must never alias a new view. Tokens remain bounded.
        self.views.clear();
    }

    fn host(&self) -> std::result::Result<&dyn VisualHost, types::Error> {
        self.host
            .as_deref()
            .ok_or_else(|| error(ErrorCode::NotLoaded, "no visual host is attached"))
    }

    fn view(&self, handle: Resource<Skeleton>) -> Result<&View> {
        self.views
            .get(&handle.rep())
            .ok_or_else(|| trap(error(ErrorCode::WrongStage, "skeleton handle expired")))
    }

    fn override_view(&self, handle: Resource<Skeleton>) -> Result<&View> {
        if !self.in_tick {
            return Err(trap(error(
                ErrorCode::WrongStage,
                "bone overrides require a visual tick",
            )));
        }
        self.view(handle)
    }
}

impl Drop for State {
    fn drop(&mut self) {
        if let Some(host) = self.host.as_ref().filter(|_| self.wrote_override) {
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                host.clear_mod_overrides(&self.id);
            }))
            .is_err()
            {
                tracing::error!("codemod[{}]: visual override cleanup panicked", self.id);
            }
        }
    }
}

impl Data {
    fn visual_state(&self) -> Result<&State> {
        self.visual_state
            .as_ref()
            .ok_or_else(|| trap(wrong_stage()))
    }

    fn visual_host(&self) -> Result<&dyn VisualHost> {
        self.visual_state()?.host().map_err(trap)
    }

    fn visual_state_mut(&mut self) -> Result<&mut State> {
        self.visual_state
            .as_mut()
            .ok_or_else(|| trap(wrong_stage()))
    }

    fn skeleton_view(&self, handle: Resource<Skeleton>) -> Result<&dyn VisualSkeletonView> {
        Ok(&*self
            .visual_state
            .as_ref()
            .ok_or_else(|| trap(wrong_stage()))?
            .view(handle)?
            .skeleton)
    }
}

impl visual_bones::Host for Data {
    fn skeleton_of(
        &mut self,
        actor: u32,
    ) -> Result<std::result::Result<Resource<Skeleton>, types::Error>> {
        let Some(state) = self.visual_state.as_mut() else {
            return Ok(Err(wrong_stage()));
        };
        if state.outstanding == MAX_SKELETON_HANDLES {
            return Err(trap(error(
                ErrorCode::Failed,
                "visual skeleton handle limit exceeded",
            )));
        }
        let skeleton = match state
            .host()
            .and_then(|host| host.skeleton_of(actor).map_err(Into::into))
        {
            Ok(skeleton) => skeleton,
            Err(err) => return Ok(Err(err)),
        };
        let rep = state.next;
        state.next = rep
            .checked_add(1)
            .ok_or_else(|| wasmtime::Error::msg("visual skeleton IDs exhausted"))?;
        state.views.insert(rep, View { actor, skeleton });
        state.outstanding += 1;
        Ok(Ok(Resource::new_own(rep)))
    }

    fn velocity(&mut self, actor: u32) -> Result<VisualVec3> {
        Ok(self.visual_host()?.velocity(actor))
    }

    fn is_first_person(&mut self, actor: u32) -> Result<bool> {
        Ok(self.visual_host()?.is_first_person(actor))
    }

    fn camera_distance(&mut self, actor: u32) -> Result<f32> {
        Ok(self.visual_host()?.camera_distance(actor))
    }

    fn is_ragdolled(&mut self, actor: u32) -> Result<bool> {
        Ok(self.visual_host()?.is_ragdolled(actor))
    }
}

fn valid_bone(transform: Option<BoneTransform>) -> Result<BoneTransform> {
    transform.ok_or_else(|| trap(error(ErrorCode::InvalidArg, "invalid skeleton bone index")))
}

impl visual_bones::HostSkeleton for Data {
    fn bone(&mut self, handle: Resource<Skeleton>, name: String) -> Result<Option<u32>> {
        Ok(self.skeleton_view(handle)?.bone(&name))
    }

    fn bone_names(&mut self, handle: Resource<Skeleton>) -> Result<Vec<String>> {
        Ok(self.skeleton_view(handle)?.bone_names())
    }

    fn world_transform(&mut self, handle: Resource<Skeleton>, bone: u32) -> Result<BoneTransform> {
        valid_bone(self.skeleton_view(handle)?.world_transform(bone))
    }

    fn local_transform(&mut self, handle: Resource<Skeleton>, bone: u32) -> Result<BoneTransform> {
        valid_bone(self.skeleton_view(handle)?.local_transform(bone))
    }

    fn parent(&mut self, handle: Resource<Skeleton>, bone: u32) -> Result<Option<u32>> {
        Ok(self.skeleton_view(handle)?.parent(bone))
    }

    fn set_local_override(
        &mut self,
        handle: Resource<Skeleton>,
        bone: u32,
        mut t: BoneTransform,
    ) -> Result<()> {
        let state = self.visual_state_mut()?;
        let view = state.override_view(handle)?;
        valid_bone(view.skeleton.local_transform(bone))?;
        let actor = view.actor;
        if !finite_point(t.translation) || !t.scale.is_finite() {
            return Err(trap(error(
                ErrorCode::InvalidArg,
                "non-finite bone override",
            )));
        }
        let BoneRotation { x, y, z, w } = t.rotation;
        let len_sq = x * x + y * y + z * z + w * w;
        if !len_sq.is_finite() || len_sq <= 1e-12 {
            return Err(trap(error(ErrorCode::InvalidArg, "invalid bone rotation")));
        }
        let length = len_sq.sqrt();
        t.rotation = BoneRotation {
            x: x / length,
            y: y / length,
            z: z / length,
            w: w / length,
        };
        state.wrote_override = true;
        state
            .host()
            .map_err(trap)?
            .set_local_override(&state.id, actor, bone, t);
        Ok(())
    }

    fn clear_override(&mut self, handle: Resource<Skeleton>, bone: u32) -> Result<()> {
        let state = self.visual_state_mut()?;
        let actor = state.override_view(handle)?.actor;
        state
            .host()
            .map_err(trap)?
            .clear_override(&state.id, actor, bone);
        Ok(())
    }

    fn drop(&mut self, handle: Resource<Skeleton>) -> Result<()> {
        let state = self.visual_state_mut()?;
        state.views.remove(&handle.rep());
        state.outstanding -= 1;
        Ok(())
    }
}

impl nif_data::Host for Data {
    fn string_data(
        &mut self,
        model_of: u32,
        node: Option<String>,
        name: String,
    ) -> Result<Option<String>> {
        Ok(self
            .visual_host()?
            .string_data(model_of, node.as_deref(), &name))
    }

    fn float_data(
        &mut self,
        model_of: u32,
        node: Option<String>,
        name: String,
    ) -> Result<Option<f32>> {
        Ok(self
            .visual_host()?
            .float_data(model_of, node.as_deref(), &name))
    }

    fn int_data(
        &mut self,
        model_of: u32,
        node: Option<String>,
        name: String,
    ) -> Result<Option<i32>> {
        Ok(self
            .visual_host()?
            .int_data(model_of, node.as_deref(), &name))
    }
}

fn finite_point(point: VisualVec3) -> bool {
    point.x.is_finite() && point.y.is_finite() && point.z.is_finite()
}

impl world_query::Host for Data {
    fn raycast(&mut self, from: VisualVec3, to: VisualVec3) -> Result<Option<RaycastHit>> {
        let state = self.visual_state()?;
        if !finite_point(from) || !finite_point(to) {
            return Ok(None);
        }
        Ok(state.host().map_err(trap)?.raycast(from, to))
    }

    fn wind(&mut self) -> Result<VisualVec3> {
        Ok(self.visual_host()?.wind())
    }

    fn water_height_at(&mut self, point: VisualVec3) -> Result<Option<f32>> {
        let state = self.visual_state()?;
        if !finite_point(point) {
            return Ok(None);
        }
        Ok(state.host().map_err(trap)?.water_height_at(point))
    }
}
