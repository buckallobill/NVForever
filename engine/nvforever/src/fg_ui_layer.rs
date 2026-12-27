//! The UI as a layer of its own for frame generation (FSR 3.1's, `crate::frame_gen`, and DLSS's,
//! `crate::dlss::frame_gen`): the camera's UI phase drawn a second time, alone, into a texture
//! cleared to transparent black, so a generated frame gets the real frame's HUD exactly instead
//! of guessing where it is.
//!
//! **Why.** Both frame generations used to find the HUD by comparing the frame with the UI and
//! the copy taken just before it. FSR's passes (`computeInpainting`) put the frame-with-HUD's
//! pixel over the generated one in proportion to how much the two differ, saturating at about
//! 10% [documented: `ffx_frameinterpolation_common.h` `CalculateStaticContentFactor`]; the HUD's
//! faint parts (glow, soft edges, see-through fills) differ by less, so they were mixed with the
//! interpolated scene behind them and smeared or doubled in motion. DLSS's UI alpha marked every
//! differing pixel as opaque UI, freezing the scene behind see-through HUD parts.
//!
//! **What the layer is.** Every Bevy UI pipeline blends with `BlendState::ALPHA_BLENDING`
//! (colour `src.rgb * src.a + dst.rgb * (1 - src.a)`, alpha `src.a + dst.a * (1 - src.a)`)
//! [documented: bevy_ui_render 0.20.1 `pipeline.rs`, `box_shadow.rs`, `gradient.rs`,
//! `ui_material_pipeline.rs`, `ui_texture_slice_pipeline.rs`; NVForever's two `UiMaterial`s keep
//! the default]. Drawn over transparent black, that leaves the UI premultiplied by its
//! coverage: `frame = layer.rgb + (1 - layer.a) * frame_without_ui`, the same frame `ui_pass`
//! draws (up to rounding), which is DLSS-G's UI colour-and-alpha contract [documented:
//! `ProgrammingGuideDLSS_G.md` §5.1, "UI Alpha OR UI Color and Alpha"] and what [`Composite`]
//! draws over a generated frame for FSR's.
//!
//! **A tool's panel** (#8789). The live tools (the visual preset editor, the Code Mod DevTools:
//! `crate::tool_panel`) are drawn by egui in a pass of its own after `ui_pass`, not in Bevy's UI
//! phase [documented: bevy_egui 0.43.1 `src/lib.rs`, `src/render/render_pass.rs`]. A layer of
//! the UI phase alone therefore had no panel, and nor had the generated frame: it showed on
//! every real frame only, and flashed. [`draw_tools`] draws egui's pass a second time, alone,
//! and [`draw`] puts that over the layer. egui's pass draws only into the camera's main texture,
//! so the camera's second main texture (the post passes' scratch, free once they are done) stands
//! in for it, cleared first. egui blends with `PREMULTIPLIED_ALPHA_BLENDING` [documented: the
//! same crate, `src/render/mod.rs`], which over transparent black leaves its colour premultiplied
//! too. It runs only on a frame that may get a generated one, with a panel open.
//!
//! **Switch.** `NVF_FG_UI_LAYER=0` keeps the comparison of the two frames (as before), for
//! side-by-side checks.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex,
};

use bevy::core_pipeline::upscaling::upscaling;
use bevy::ecs::schedule::ScheduleConfigs;
use bevy::ecs::system::ScheduleSystem;
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::render_phase::ViewSortedRenderPhases;
use bevy::render::renderer::{RenderContext, ViewQuery};
use bevy::render::view::{ExtractedView, ViewTarget};
use bevy::ui_render::{ui_pass, TransparentUi, UiCameraView};
use bevy_egui::render::{egui_pass, EguiCameraView, EguiViewTarget};

/// `NVF_FG_UI_LAYER=0`: no UI layer; the HUD is found by comparing the frame with its HUD-less
/// copy, as before.
pub(crate) static ENABLED: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| !std::env::var("NVF_FG_UI_LAYER").is_ok_and(|v| v.trim() == "0"));

/// The usages a UI layer texture needs: drawn into, then read (by [`Composite`] or DLSS-G).
pub(crate) const USAGES: wgpu::TextureUsages = wgpu::TextureUsages::RENDER_ATTACHMENT.union(wgpu::TextureUsages::TEXTURE_BINDING);

/// A display-sized UI layer texture in `format` (the main texture's: the UI pipelines are
/// specialised for it).
pub(crate) fn layer_texture(device: &wgpu::Device, size: wgpu::Extent3d, format: wgpu::TextureFormat, label: &str) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { depth_or_array_layers: 1, ..size },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: USAGES,
        view_formats: &[],
    })
}

/// An open tool's panel, drawn alone ([`draw_tools`]) for this frame's layer.
#[derive(Resource, Default)]
pub(crate) struct ToolLayer {
    /// The texture it is in: the camera's second main texture, until this frame's [`draw`].
    drawn: Mutex<Option<wgpu::TextureView>>,
    /// The pass that puts it over the UI layer, and the format it was made for.
    composite: Mutex<Option<(wgpu::TextureFormat, Composite)>>,
    said: AtomicBool,
}

/// The systems that draw an open tool's panel alone, after the panel is on the real frame.
/// Whatever reads the layer or compares the real frame with its HUD-less copy runs after
/// [`draw_tools`].
pub(crate) fn tool_systems() -> ScheduleConfigs<ScheduleSystem> {
    (forget_tools, draw_tools).chain().after(ui_pass).after(egui_pass).before(upscaling)
}

/// A panel drawn for a frame that then had no layer is not this frame's.
fn forget_tools(tools: Res<ToolLayer>) {
    *tools.drawn.lock().unwrap() = None;
}

/// The camera's egui pass a second time, alone, into its second main texture (module notes).
pub(crate) fn draw_tools(
    world: &World,
    view: ViewQuery<(&EguiCameraView, Option<&crate::frame_gen::PreparedFrameGen>)>,
    camera: ViewQuery<&EguiCameraView>,
    ui_views: Query<(&ExtractedView, &EguiViewTarget)>,
    targets: Query<(&ViewTarget, &ExtractedCamera)>,
    tools: Res<ToolLayer>,
    mut ctx: RenderContext,
) {
    let entity = view.entity();
    let (_, prepared) = view.into_inner();
    let wanted = *ENABLED && (prepared.is_some_and(|p| p.wants_ui_layer()) || crate::dlss::frame_generation_wants_ui());
    let Some(target) = world.get::<ViewTarget>(entity).filter(|_| wanted) else { return };
    // The second main texture stands in for the first while egui's pass is recorded.
    let scratch = target.post_process_write().destination;
    drop(ctx.begin_tracked_render_pass(wgpu::RenderPassDescriptor {
        label: Some("fg_tool_layer_clear"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: scratch,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    }));
    egui_pass(world, camera, ui_views, targets, ctx);
    // Back to the real frame, which nothing has drawn over.
    target.post_process_write();
    *tools.drawn.lock().unwrap() = Some((**scratch).clone());
}

/// Puts the panel [`draw_tools`] drew this frame, if any, over the UI layer `layer`.
fn compose_tools(world: &World, of: &ViewTarget, ctx: &mut RenderContext, layer: &wgpu::TextureView) {
    let Some(tools) = world.get_resource::<ToolLayer>() else { return };
    let other: &wgpu::TextureView = of.main_texture_other_view();
    let Some(panel) = tools.drawn.lock().unwrap().take().filter(|panel| panel == other) else { return };
    let device = ctx.render_device().wgpu_device().clone();
    let format = of.main_texture().format();
    let mut composite = tools.composite.lock().unwrap();
    if composite.as_ref().is_none_or(|(made_for, _)| *made_for != format) {
        *composite = Some((format, Composite::new(&device, format)));
    }
    let Some((_, composite)) = composite.as_mut() else { return };
    composite.draw(&device, ctx.command_encoder(), &panel, layer);
    // Holds no main texture past the frame (they go with a resize or the closed panel's camera).
    composite.groups.clear();
    if !tools.said.swap(true, Ordering::Relaxed) {
        info!("frame generation: an open tool's panel goes over the generated frames with the UI");
    }
}

/// Draws the camera's UI into `target` (cleared to transparent black first; a camera with no
/// UI, or no UI this frame, leaves it transparent): its UI phase, then an open tool's panel
/// ([`draw_tools`]). `ui` is the camera's [`UiCameraView`], `of` its main textures, whose format
/// `target` has. An error names what failed; the layer is then not to be used this frame.
pub(crate) fn draw(world: &World, ui: Option<&UiCameraView>, camera: &ExtractedCamera, of: &ViewTarget, ctx: &mut RenderContext, target: &wgpu::TextureView) -> Result<(), String> {
    draw_ui_phase(world, ui, camera, ctx, target)?;
    compose_tools(world, of, ctx, target);
    Ok(())
}

/// The camera's UI phase alone.
fn draw_ui_phase(world: &World, ui: Option<&UiCameraView>, camera: &ExtractedCamera, ctx: &mut RenderContext, target: &wgpu::TextureView) -> Result<(), String> {
    let phase = ui.and_then(|ui| {
        let view = world.get::<ExtractedView>(ui.0)?;
        let phase = world.get_resource::<ViewSortedRenderPhases<TransparentUi>>()?.get(&view.retained_view_entity)?;
        Some((ui.0, phase))
    });
    let mut pass = ctx.begin_tracked_render_pass(wgpu::RenderPassDescriptor {
        label: Some("fg_ui_layer"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    let Some((ui_view, phase)) = phase.filter(|(_, phase)| !phase.items.is_empty()) else { return Ok(()) };
    // As `ui_pass` draws it.
    if let Some(viewport) = camera.viewport.as_ref() {
        pass.set_camera_viewport(viewport);
    }
    phase.render(&mut pass, world, ui_view).map_err(|e| format!("the UI phase did not draw: {e:?}"))
}

const COMPOSITE_WGSL: &str = "
@group(0) @binding(0) var layer: texture_2d<f32>;

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fragment(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(layer, vec2<i32>(position.xy), 0);
}
";

/// Draws a UI layer over a frame: `frame = layer.rgb + (1 - layer.a) * frame` (premultiplied
/// "over"), one full-screen triangle blended into the frame.
pub(crate) struct Composite {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    /// Bind groups by layer view, made once each (the layers are few and long-lived).
    groups: Vec<(wgpu::TextureView, wgpu::BindGroup)>,
}

impl Composite {
    /// The pass for frames in `format`.
    pub(crate) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("fg_ui_composite"), source: wgpu::ShaderSource::Wgsl(COMPOSITE_WGSL.into()) });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fg_ui_composite"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("fg_ui_composite"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("fg_ui_composite"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vertex"), compilation_options: default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fragment"),
                compilation_options: default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })],
            }),
            primitive: default(),
            depth_stencil: None,
            multisample: default(),
            multiview_mask: None,
            cache: None,
        });
        Self { pipeline, layout, groups: Vec::new() }
    }

    /// `layer` over `frame` (a render attachment in the format it was made for, the layer's size).
    pub(crate) fn draw(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, layer: &wgpu::TextureView, frame: &wgpu::TextureView) {
        let group = match self.groups.iter().find(|(view, _)| view == layer) {
            Some((_, group)) => group.clone(),
            None => {
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("fg_ui_composite"),
                    layout: &self.layout,
                    entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(layer) }],
                });
                if self.groups.len() >= 4 {
                    self.groups.remove(0);
                }
                self.groups.push((layer.clone(), group.clone()));
                group
            }
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("fg_ui_composite"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: frame,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_composite_shader_is_valid_wgsl() {
        use wgpu::naga;
        let module = naga::front::wgsl::parse_str(COMPOSITE_WGSL).unwrap_or_else(|e| panic!("{}", e.emit_to_string(COMPOSITE_WGSL)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&module).unwrap_or_else(|e| panic!("{e:?}"));
    }

    /// The panel is on the real frame, then drawn alone, before either frame generation reads
    /// the layer or the frame, whatever order the systems are added in (#8789).
    #[test]
    fn a_tools_panel_is_drawn_before_a_generated_frame_is_made() {
        fn reads_the_layer() {}
        let mut world = World::new();
        let mut schedule = Schedule::default();
        schedule.add_systems(reads_the_layer.after(draw_tools).before(upscaling));
        schedule.add_systems(tool_systems());
        schedule.add_systems((upscaling, egui_pass.after(ui_pass).before(upscaling), ui_pass));
        schedule.initialize(&mut world).unwrap();
        let order: Vec<String> = schedule.systems().unwrap().map(|(_, s)| s.name().to_string()).collect();
        let at = |name: &str| order.iter().position(|s| s.ends_with(name)).unwrap_or_else(|| panic!("{name} not in {order:?}"));
        let wanted = ["::ui_pass", "::egui_pass", "::forget_tools", "::draw_tools", "::reads_the_layer", "::upscaling"].map(at);
        assert!(wanted.is_sorted(), "{order:?}");
    }

    /// The UI phase's layer with egui's drawn alone put over it is both drawn onto the frame:
    /// see-through panels over see-through HUD parts, on made-up colours.
    #[test]
    fn a_tools_panel_over_the_ui_layer_is_the_panel_drawn_onto_the_frame() {
        let (ui, over) = (wgpu::BlendState::ALPHA_BLENDING, wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        let hud: [[f32; 4]; 2] = [[0.9, 0.8, 0.3, 0.05], [0.2, 0.9, 0.4, 0.5]];
        // egui's colours are premultiplied: a see-through window, a faint edge, solid text.
        let panel: [[f32; 4]; 3] = [[0.04, 0.05, 0.06, 0.8], [0.03, 0.03, 0.02, 0.04], [0.9, 0.7, 0.2, 1.0]];
        for scene in [[0.0, 0.0, 0.0, 1.0], [0.35, 0.3, 0.2, 1.0], [1.0, 0.9, 0.8, 1.0]] {
            for count in 0..=panel.len() {
                let onto = |state, draws: &[[f32; 4]], dst| draws.iter().fold(dst, |dst, &src| draw(state, src, dst));
                let direct = onto(over, &panel[..count], onto(ui, &hud, scene));
                let tools = onto(over, &panel[..count], [0.0; 4]);
                let layer = draw(over, tools, onto(ui, &hud, [0.0; 4]));
                let generated = draw(over, layer, scene);
                for c in 0..3 {
                    assert!((direct[c] - generated[c]).abs() < 1e-5, "scene {scene:?}, {count} draws, channel {c}: {direct:?} vs {generated:?}");
                }
            }
        }
    }

    /// One channel of a blend, `src * src_factor (op) dst * dst_factor`, for the factors the two
    /// blend states use.
    fn blend(component: wgpu::BlendComponent, src: f32, dst: f32, src_alpha: f32) -> f32 {
        let factor = |f: wgpu::BlendFactor| match f {
            wgpu::BlendFactor::One => 1.0,
            wgpu::BlendFactor::Zero => 0.0,
            wgpu::BlendFactor::SrcAlpha => src_alpha,
            wgpu::BlendFactor::OneMinusSrcAlpha => 1.0 - src_alpha,
            other => panic!("factor {other:?} not modelled"),
        };
        assert_eq!(component.operation, wgpu::BlendOperation::Add);
        src * factor(component.src_factor) + dst * factor(component.dst_factor)
    }

    /// `src` drawn over `dst` with `state` (straight colour in `src` for the UI's state).
    fn draw(state: wgpu::BlendState, src: [f32; 4], dst: [f32; 4]) -> [f32; 4] {
        let a = src[3];
        [blend(state.color, src[0], dst[0], a), blend(state.color, src[1], dst[1], a), blend(state.color, src[2], dst[2], a), blend(state.alpha, src[3], dst[3], a)]
    }

    /// The module's claim: the UI's draws (Bevy's `ALPHA_BLENDING`) over transparent black,
    /// then that layer over the frame without the UI (premultiplied "over"), give the colour the
    /// same draws give straight onto the frame, see-through and faint draws included.
    #[test]
    fn the_layer_over_the_scene_is_the_ui_drawn_onto_it() {
        let ui = wgpu::BlendState::ALPHA_BLENDING;
        let draws: [[f32; 4]; 5] = [[0.9, 0.8, 0.3, 0.05], [0.2, 0.9, 0.4, 0.5], [1.0, 1.0, 1.0, 0.0], [0.1, 0.1, 0.1, 1.0], [0.7, 0.75, 0.2, 0.3]];
        for scene in [[0.0, 0.0, 0.0, 1.0], [0.35, 0.3, 0.2, 1.0], [1.0, 0.9, 0.8, 1.0]] {
            for count in 0..=draws.len() {
                let direct = draws[..count].iter().fold(scene, |dst, &src| draw(ui, src, dst));
                let layer = draws[..count].iter().fold([0.0; 4], |dst, &src| draw(ui, src, dst));
                // The composite's fragment returns the layer's texel as the source.
                let composited = draw(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING, layer, scene);
                for c in 0..3 {
                    assert!((direct[c] - composited[c]).abs() < 1e-5, "scene {scene:?}, {count} draws, channel {c}: {direct:?} vs {composited:?}");
                }
                // DLSS-G's rule for the UI colour and alpha (premultiplied):
                // Final = UI.RGB + (1 - UI.A) * Hudless.
                for c in 0..3 {
                    assert!((direct[c] - (layer[c] + (1.0 - layer[3]) * scene[c])).abs() < 1e-5);
                }
                // No UI: a transparent layer, which changes nothing.
                if count == 0 {
                    assert_eq!(layer, [0.0; 4]);
                }
            }
        }
    }
}
