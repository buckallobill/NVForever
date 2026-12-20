//! Qualcomm's two-pass temporal upscaler. The WGSL and its pinned GLSL references
//! are in engine/vendor/sgsr2. View sizing and depth handling are shared with FSR and DLSS.

use std::sync::{atomic::Ordering, Mutex};

use bevy::camera::Hdr;
use bevy::core_pipeline::{
    prepass::{DepthPrepass, MotionVectorPrepass, ViewPrepassTextures},
    Core3d, Core3dSystems,
};
use bevy::math::DMat4;
use bevy::prelude::*;
use bevy::render::{
    camera::{MipBias, TemporalJitter},
    diagnostic::RecordDiagnostics,
    renderer::{RenderAdapter, RenderContext, RenderDevice, RenderQueue, ViewQuery},
    view::{ExtractedView, ViewTarget},
    Render, RenderApp, RenderSystems,
};

use super::{
    prep::{self, Allocation, Policy, PreparedUpscale, UpscaleRenderer, UpscaleSettings},
    UpscaleQuality,
};

const WORKGROUP: u32 = 8;
const PARAM_BYTES: u64 = 96;
const HDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const PACKED: wgpu::TextureFormat = wgpu::TextureFormat::R32Uint;
const WORK_TEXTURE: wgpu::TextureUsages =
    wgpu::TextureUsages::STORAGE_BINDING.union(wgpu::TextureUsages::TEXTURE_BINDING);

#[derive(Component)]
#[require(Hdr, DepthPrepass, MotionVectorPrepass, TemporalJitter, MipBias)]
pub(crate) struct Sgsr2Upscaling(pub(crate) UpscaleQuality);

#[derive(Resource)]
pub(crate) struct Support(pub(crate) bool);

pub(crate) struct Sgsr2Plugin;

impl Plugin for Sgsr2Plugin {
    fn build(&self, app: &mut App) {
        let Some(render) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render
            .init_resource::<Sgsr2Pipelines>()
            .add_systems(
                Render,
                prepare
                    .in_set(RenderSystems::PrepareViews)
                    .after(prep::prepare),
            )
            .add_systems(
                Core3d,
                sgsr2_pass
                    .in_set(Core3dSystems::EarlyPostProcess)
                    .before(crate::fsr::fsr_pass)
                    .before(bevy::post_process::bloom::bloom)
                    .before(crate::post::bright_pass_hdr),
            );
    }

    fn finish(&self, app: &mut App) {
        let supported = app.get_sub_app(RenderApp).is_some_and(|render| {
            let world = render.world();
            let (Some(adapter), Some(device)) = (
                world.get_resource::<RenderAdapter>(),
                world.get_resource::<RenderDevice>(),
            ) else {
                return false;
            };
            adapter
                .get_downlevel_capabilities()
                .flags
                .contains(wgpu::DownlevelFlags::COMPUTE_SHADERS)
                && supports_limits(&device.limits())
                && [HDR, PACKED].into_iter().all(|format| {
                    let expected = if format == HDR {
                        WORK_TEXTURE | wgpu::TextureUsages::RENDER_ATTACHMENT
                    } else {
                        WORK_TEXTURE
                    };
                    adapter
                        .get_texture_format_features(format)
                        .allowed_usages
                        .contains(expected)
                })
        });
        app.insert_resource(Support(supported));
    }
}

fn supports_limits(limits: &wgpu::Limits) -> bool {
    limits.max_compute_workgroup_size_x >= WORKGROUP
        && limits.max_compute_workgroup_size_y >= WORKGROUP
        && limits.max_compute_invocations_per_workgroup >= WORKGROUP * WORKGROUP
        && limits.max_storage_textures_per_shader_stage >= 2
        && limits.max_sampled_textures_per_shader_stage >= 3
        && limits.max_samplers_per_shader_stage >= 1
        && limits.max_uniform_buffers_per_shader_stage >= 1
        && limits.max_uniform_buffer_binding_size >= PARAM_BYTES
        && limits.max_bind_groups >= 1
        && limits.max_bindings_per_bind_group >= 7
}

pub(crate) fn policy(
    quality: UpscaleQuality,
    output: UVec2,
    limits: &wgpu::Limits,
) -> Option<Policy> {
    if output.min_element() == 0
        || output.max_element() > limits.max_texture_dimension_2d
        || output.max_element().div_ceil(WORKGROUP) > limits.max_compute_workgroups_per_dimension
    {
        return None;
    }
    let render_size = quality.render_size(output);
    Some(Policy {
        render_size,
        jitter_phases: wgpu_ffx::get_jitter_phase_count(render_size.x as i32, output.x as i32),
        mip_bias: (render_size.x as f32 / output.x as f32).log2() - 1.0,
    })
}

struct ComputePass {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

impl ComputePass {
    fn new(device: &wgpu::Device, name: &str, entry: &str, source: &'static str) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(name),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(name),
            layout: None,
            module: &module,
            entry_point: Some(entry),
            compilation_options: default(),
            cache: None,
        });
        let layout = pipeline.get_bind_group_layout(0);
        Self { pipeline, layout }
    }

    fn dispatch(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        size: UVec2,
        label: &str,
        bindings: [wgpu::BindingResource<'_>; 7],
    ) {
        let mut entries = bindings.map(|resource| wgpu::BindGroupEntry {
            binding: 0,
            resource,
        });
        for (binding, entry) in entries.iter_mut().enumerate() {
            entry.binding = binding as u32;
        }
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout: &self.layout,
            entries: &entries,
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some(label),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(size.x.div_ceil(WORKGROUP), size.y.div_ceil(WORKGROUP), 1);
    }
}

#[derive(Resource, Default)]
pub(crate) struct Sgsr2Pipelines(Option<(ComputePass, ComputePass)>);

#[derive(Default)]
struct History {
    index: usize,
    clip_from_world: Option<DMat4>,
}

#[derive(Component)]
pub(crate) struct PreparedSgsr2 {
    render_size: UVec2,
    output_size: UVec2,
    params: wgpu::Buffer,
    guides: wgpu::TextureView,
    packed_color: wgpu::TextureView,
    history: [wgpu::TextureView; 2],
    state: Mutex<History>,
}

impl PreparedSgsr2 {
    fn new(device: &wgpu::Device, render_size: UVec2, output_size: UVec2) -> Self {
        let texture = |label, size, format| {
            Allocation {
                label,
                size,
                format,
                usage: WORK_TEXTURE,
            }
            .create(device)
            .create_view(&default())
        };
        Self {
            render_size,
            output_size,
            params: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("sgsr2_params"),
                size: PARAM_BYTES,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            guides: texture("sgsr2_motion_depth_scale", render_size, HDR),
            packed_color: texture("sgsr2_ycocg", render_size, PACKED),
            history: ["sgsr2_history_a", "sgsr2_history_b"]
                .map(|label| texture(label, output_size, HDR)),
            state: Mutex::default(),
        }
    }
}

#[allow(clippy::type_complexity)]
fn prepare(
    mut commands: Commands,
    device: Res<RenderDevice>,
    mut pipelines: ResMut<Sgsr2Pipelines>,
    views: Query<
        (Entity, Option<&PreparedUpscale>, Option<&PreparedSgsr2>),
        Or<(With<PreparedUpscale>, With<PreparedSgsr2>)>,
    >,
) {
    for (entity, view, old) in &views {
        let Some(view) = view.filter(|v| matches!(v.camera.settings, UpscaleSettings::Sgsr2(_)))
        else {
            if old.is_some() {
                commands.entity(entity).remove::<PreparedSgsr2>();
            }
            continue;
        };
        let device = device.wgpu_device();
        pipelines.0.get_or_insert_with(|| {
            (
                ComputePass::new(
                    device,
                    "sgsr2_convert",
                    "convert",
                    include_str!("../../../vendor/sgsr2/convert.wgsl"),
                ),
                ComputePass::new(
                    device,
                    "sgsr2_upscale",
                    "upscale",
                    include_str!("../../../vendor/sgsr2/upscale.wgsl"),
                ),
            )
        });
        if old.is_none_or(|old| {
            old.render_size != view.render_size || old.output_size != view.output_size
        }) {
            commands.entity(entity).insert(PreparedSgsr2::new(
                device,
                view.render_size,
                view.output_size,
            ));
        }
    }
}

#[allow(clippy::type_complexity)]
pub(crate) fn sgsr2_pass(
    view: ViewQuery<(
        &ViewTarget,
        &ExtractedView,
        &PreparedUpscale,
        &PreparedSgsr2,
        Option<&ViewPrepassTextures>,
        &TemporalJitter,
    )>,
    pipelines: Res<Sgsr2Pipelines>,
    shared: Res<UpscaleRenderer>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut ctx: RenderContext,
) {
    let (target, view, prepared, sgsr, prepass, jitter) = view.into_inner();
    let UpscaleSettings::Sgsr2(quality) = prepared.camera.settings else {
        return;
    };
    let (Some((convert, upscale)), Some(common)) = (&pipelines.0, &shared.0) else {
        return;
    };
    let device = device.wgpu_device();
    let inputs =
        prepass.and_then(|prepass| prepass.depth.as_ref().zip(prepass.motion_vectors.as_ref()));
    let Some((depth, motion)) = inputs else {
        prepared.history_valid.store(false, Ordering::Relaxed);
        common.fallback(device, ctx.command_encoder(), prepared, target);
        if let Some(depth) = prepass.and_then(|prepass| prepass.depth.as_ref()) {
            common.expand_depth(
                device,
                ctx.command_encoder(),
                prepared,
                &depth.texture.texture,
            );
        }
        return;
    };

    let mut history = sgsr.state.lock().unwrap();
    let now =
        view.clip_from_view.as_dmat4() * view.world_from_view.to_matrix().as_dmat4().inverse();
    let reset = prepared.reset
        || history.clip_from_world.is_none()
        || !prepared.history_valid.load(Ordering::Relaxed);
    let previous = history.clip_from_world.filter(|_| !reset).unwrap_or(now);
    let same_camera = now == previous;
    let reproject = if same_camera {
        Mat4::IDENTITY
    } else {
        (previous * now.inverse()).as_mat4()
    };
    let (render_size, output_size) = (prepared.render_size, prepared.output_size);
    let horizontal_fov = 2.0 * (1.0 / view.clip_from_view.x_axis.x).atan();
    let displacement = -jitter.offset;
    let flags = u32::from(reset) | (u32::from(same_camera) << 1);
    let params: Vec<u8> = [
        render_size.x,
        render_size.y,
        output_size.x,
        output_size.y,
        displacement.x.to_bits(),
        displacement.y.to_bits(),
        horizontal_fov.to_bits(),
        flags,
    ]
    .into_iter()
    .chain(reproject.to_cols_array().map(f32::to_bits))
    .flat_map(u32::to_le_bytes)
    .collect();
    queue.write_buffer(&sgsr.params, 0, &params);

    let diagnostics = ctx.diagnostic_recorder();
    let encoder = ctx.command_encoder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(encoder, "nvf_sgsr_2");
    common.corrected_depth(device, encoder, prepared, &depth.texture.texture);
    let depth_view = prepared.depth.create_view(&default());
    use wgpu::BindingResource::{Sampler, TextureView};
    convert.dispatch(
        device,
        encoder,
        render_size,
        "sgsr2_convert",
        [
            sgsr.params.as_entire_binding(),
            TextureView(target.main_texture_view()),
            TextureView(&depth_view),
            TextureView(&motion.texture.default_view),
            Sampler(&common.sampler),
            TextureView(&sgsr.guides),
            TextureView(&sgsr.packed_color),
        ],
    );
    let next = 1 - history.index;
    upscale.dispatch(
        device,
        encoder,
        output_size,
        "sgsr2_upscale",
        [
            sgsr.params.as_entire_binding(),
            TextureView(&sgsr.history[history.index]),
            TextureView(&sgsr.guides),
            TextureView(&sgsr.packed_color),
            Sampler(&common.sampler),
            TextureView(target.main_texture_other_view()),
            TextureView(&sgsr.history[next]),
        ],
    );
    if prepared.camera.screen_mark {
        common.restore_alpha(device, encoder, prepared, target);
    }
    target.post_process_write();
    common.expand_depth(device, encoder, prepared, &depth.texture.texture);
    span.end(encoder);
    if history.clip_from_world.is_none() {
        info!(
            "SGSR 2 dispatch active: {}, {}x{} -> {}x{}",
            quality.name(),
            render_size.x,
            render_size.y,
            output_size.x,
            output_size.y
        );
    }
    history.clip_from_world = Some(now);
    history.index = next;
    prepared.history_valid.store(true, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_resolution_and_all_modes_fit_the_compute_grid() {
        let output = UVec2::new(1281, 721);
        let limits = wgpu::Limits::downlevel_defaults();
        assert!(supports_limits(&limits));
        for (quality, width) in UpscaleQuality::ALL
            .into_iter()
            .zip([1281, 854, 753, 640, 427])
        {
            let policy = policy(quality, output, &limits).unwrap();
            assert_eq!(policy.render_size.x, width);
            assert!(policy.jitter_phases >= 8);
            assert!(policy.mip_bias <= -1.0);
        }
        assert!(policy(UpscaleQuality::NativeAa, UVec2::ZERO, &limits).is_none());
    }
}
