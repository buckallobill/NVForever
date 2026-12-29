use crate::{
    ExtendedMaterial, Material, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline,
    MaterialPlugin, MeshPipelineKey, StandardMaterial,
};
use bevy_app::{App, Plugin};
use bevy_asset::{Asset, Assets, Handle};
use bevy_ecs::{
    component::Component, lifecycle::HookContext, resource::Resource, world::DeferredWorld,
};
use bevy_math::{Quat, Vec2, Vec3};
use bevy_mesh::{Mesh, Mesh3d, MeshBuilder, MeshVertexBufferLayoutRef, Meshable};
use bevy_reflect::{Reflect, TypePath};
use bevy_render::{
    render_asset::RenderAssets,
    render_resource::{
        AsBindGroup, AsBindGroupShaderType, CompareFunction, RenderPipelineDescriptor, ShaderType,
        SpecializedMeshPipelineError,
    },
    texture::GpuImage,
    RenderDebugFlags,
};
use bevy_shader::{load_shader_library, ShaderDefVal};
use bevy_shape::Rectangle;

/// Plugin to render [`ForwardDecal`]s.
pub struct ForwardDecalPlugin;

impl Plugin for ForwardDecalPlugin {
    fn build(&self, app: &mut App) {
        load_shader_library!(app, "forward.wesl");

        let mesh = app.world_mut().resource_mut::<Assets<Mesh>>().add(
            Rectangle::from_size(Vec2::ONE)
                .mesh()
                .build()
                .rotated_by(Quat::from_rotation_arc(Vec3::Z, Vec3::Y))
                .with_generated_tangents()
                .unwrap(),
        );

        app.insert_resource(ForwardDecalMesh(mesh));

        app.add_plugins(MaterialPlugin::<ForwardDecalMaterial<StandardMaterial>> {
            debug_flags: RenderDebugFlags::default(),
            ..Default::default()
        });
    }
}

/// A decal that renders via a 1x1 quad mesh, smoothly alpha-blending with the underlying
/// geometry towards the edges.
///
/// Because forward decals are meshes, you can use arbitrary materials to control their appearance.
///
/// # Usage Notes
///
/// * Spawn this component on an entity with a [`crate::MeshMaterial3d`] component holding a [`ForwardDecalMaterial`].
/// * Any camera rendering a forward decal must have the [`bevy_core_pipeline::prepass::DepthPrepass`] component.
/// * Looking at forward decals at a steep angle can cause distortion. This can be mitigated by padding your decal's
///   texture with extra transparent pixels on the edges.
/// * On Wasm, requires using WebGPU and disabling `Msaa` on your camera.
#[derive(Component, Reflect)]
#[require(Mesh3d)]
#[component(on_add=forward_decal_set_mesh)]
pub struct ForwardDecal;

/// Type alias for an extended material with a [`ForwardDecalMaterialExt`] extension.
///
/// Make sure to register the [`MaterialPlugin`] for this material in your app setup.
///
/// [`StandardMaterial`] comes with out of the box support for forward decals.
#[expect(type_alias_bounds, reason = "Type alias generics not yet stable")]
pub type ForwardDecalMaterial<B: Material> = ExtendedMaterial<B, ForwardDecalMaterialExt>;

/// Material extension for a [`ForwardDecal`].
///
/// In addition to wrapping your material type with this extension, your shader must use
/// the `bevy_pbr::decal::forward::get_forward_decal_info` function.
///
/// The `FORWARD_DECAL` shader define will be made available to your shader so that you can gate
/// the forward decal code behind an ifdef.
#[derive(Asset, AsBindGroup, TypePath, Clone, Debug)]
#[uniform(200, ForwardDecalMaterialExtUniform)]
pub struct ForwardDecalMaterialExt {
    /// Controls the distance threshold for decal blending with surfaces.
    ///
    /// This parameter determines how far away a surface can be before the decal no longer blends
    /// with it and instead renders with full opacity.
    ///
    /// Lower values cause the decal to only blend with close surfaces, while higher values allow
    /// blending with more distant surfaces.
    ///
    /// Units are in meters.
    /// This has no effect if alpha mode is `Opaque`.
    pub depth_fade_factor: f32,
    /// NVForever decal front fade: how far in front of the decal's plane (on the side its
    /// normal faces) a surface may stand and still show the decal, which fades out towards
    /// it. `None`: `depth_fade_factor`, as upstream (both sides alike). A body lying over a
    /// ground decal stands in front of its plane, so a small value keeps the decal off it.
    pub front_fade_factor: Option<f32>,
    /// NVForever liquid decal: how deep a liquid lying on the surface may get, in world units.
    /// The surface is then read from the depth prepass, not blended towards the decal's plane:
    /// the liquid fills what lies below one level, darkens with its depth, clings as a thin
    /// film to what stands a little above it and leaves the rest dry. `None`: a plain decal.
    pub liquid_depth: Option<f32>,
    /// Include this decal in the scene color behind refractive surfaces.
    pub before_transmission: bool,
}

#[derive(Clone, Default, ShaderType)]
pub struct ForwardDecalMaterialExtUniform {
    pub inv_depth_fade_factor: f32,
    /// NVForever decal front fade ([`ForwardDecalMaterialExt::front_fade_factor`]).
    pub inv_front_fade_factor: f32,
    /// NVForever liquid decal ([`ForwardDecalMaterialExt::liquid_depth`]), 0 for a plain one.
    pub liquid_depth: f32,
}

impl AsBindGroupShaderType<ForwardDecalMaterialExtUniform> for ForwardDecalMaterialExt {
    fn as_bind_group_shader_type(
        &self,
        _images: &RenderAssets<GpuImage>,
    ) -> ForwardDecalMaterialExtUniform {
        ForwardDecalMaterialExtUniform {
            inv_depth_fade_factor: 1.0 / self.depth_fade_factor.max(0.001),
            inv_front_fade_factor: 1.0
                / self
                    .front_fade_factor
                    .unwrap_or(self.depth_fade_factor)
                    .max(0.001),
            liquid_depth: self.liquid_depth.unwrap_or(0.0).max(0.0),
        }
    }
}

impl MaterialExtension for ForwardDecalMaterialExt {
    fn render_before_transmission(&self) -> bool {
        self.before_transmission
    }

    // Forward decal is incompatible with OIT as it needs to be rendered
    // even it's occluded by opaque objects.
    fn enable_oit() -> bool {
        false
    }

    // Don't write forward decal's own depth if it is opaque.
    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.depth_stencil.as_mut().unwrap().depth_compare = Some(CompareFunction::Always);

        descriptor.vertex.shader_defs.push("FORWARD_DECAL".into());

        if let Some(fragment) = &mut descriptor.fragment {
            fragment.shader_defs.push("FORWARD_DECAL".into());
        }

        // NVForever ambient occlusion: forward decals project onto the prepass depth surface
        // without writing depth, so bevy_pbr's depth-write rule omits NVF_AMBIENT_OCCLUSION;
        // opt them in when the view carries the occlusion bindings.
        if key.mesh_key.contains(MeshPipelineKey::NVF_AMBIENT_OCCLUSION)
            && !descriptor
                .vertex
                .shader_defs
                .contains(&ShaderDefVal::from("PREPASS_PIPELINE"))
        {
            let ao_def = ShaderDefVal::from("NVF_AMBIENT_OCCLUSION");
            if !descriptor.vertex.shader_defs.contains(&ao_def) {
                descriptor.vertex.shader_defs.push(ao_def.clone());
            }
            if let Some(fragment) = &mut descriptor.fragment
                && !fragment.shader_defs.contains(&ao_def)
            {
                fragment.shader_defs.push(ao_def);
            }
        }

        if let Some(label) = &mut descriptor.label {
            *label = format!("forward_decal_{label}").into();
        }

        Ok(())
    }
}

impl Default for ForwardDecalMaterialExt {
    fn default() -> Self {
        Self {
            depth_fade_factor: 8.0,
            front_fade_factor: None,
            liquid_depth: None,
            before_transmission: false,
        }
    }
}

#[derive(Resource)]
struct ForwardDecalMesh(Handle<Mesh>);

// Note: We need to use a hook here instead of required components since we cannot access resources
// with required components, and we can't otherwise get a handle to the asset from a required
// component constructor, since the constructor must be a function pointer, and we intentionally do
// not want to use `uuid_handle!`.
fn forward_decal_set_mesh(mut world: DeferredWorld, HookContext { entity, .. }: HookContext) {
    let decal_mesh = world.resource::<ForwardDecalMesh>().0.clone();
    let mut entity = world.entity_mut(entity);
    let mut entity_mesh = entity.get_mut::<Mesh3d>().unwrap();
    // Only replace the mesh handle if the mesh handle is defaulted.
    if **entity_mesh == Handle::default() {
        entity_mesh.0 = decal_mesh;
    }
}
