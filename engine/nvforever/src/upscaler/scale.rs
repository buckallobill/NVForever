//! A plain render scale: the 3D scene drawn at a lower resolution and stretched to the
//! window with a bilinear filter, with no jitter, motion vectors or history (#2414's shape).
//! The HUD and menus stay at the window's size.
//!
//! **Prototype, macOS only for now** (`window_mode.rs`): on macOS a full-screen resolution
//! below the display's own used to switch the display's video mode (exclusive full screen),
//! which drops the whole desktop to that mode and, when the mode's aspect is not the
//! display's (1920x1080 on a 3440x1440 ultrawide), shows the game as a box in the middle.
//! There, the window stays borderless at the display's size and the chosen resolution
//! becomes this render scale instead ([`RenderScaleWanted`]).
//!
//! It runs on the temporal upscalers' common preparation (`prep.rs`: the render-size
//! override, the resolution uniform, the expanded depth) as [`UpscaleSettings::Scale`], and
//! its pass is the common spatial fallback (`prep::Pipelines::fallback`). A temporal
//! upscaler, when one is on, wins: it already draws below the window's size.

use bevy::camera::Hdr;
use bevy::core_pipeline::{prepass::ViewPrepassTextures, Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::{
    renderer::{RenderContext, RenderDevice, ViewQuery},
    view::ViewTarget,
    RenderApp,
};

use super::prep::{Policy, PreparedUpscale, UpscaleRenderer, UpscaleSettings};

/// The resolution the 3D scene is asked to cost, as a size: the scene is drawn with the same
/// number of pixels at the window's aspect ([`render_size`]). `None`: drawn at the window's
/// size. Written by `window_mode::apply_display` (macOS), read by `graphics::apply`.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenderScaleWanted(pub Option<UVec2>);

/// On the main camera while the scene is drawn at a render scale: the size it is asked to
/// cost ([`RenderScaleWanted`]). The common preparation needs a single-sampled HDR view, so
/// `graphics::apply` turns multisampling off with it.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
#[require(Hdr)]
pub(crate) struct RenderScale(pub(crate) UVec2);

pub(crate) struct ScalePlugin;

impl Plugin for ScalePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RenderScaleWanted>();
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render.add_systems(
            Core3d,
            scale_pass
                .in_set(Core3dSystems::EarlyPostProcess)
                .before(crate::fsr::fsr_pass)
                .before(bevy::post_process::bloom::bloom)
                .before(crate::post::bright_pass_hdr),
        );
    }
}

/// The size the scene is drawn at for a window of `output` asked to cost `asked`: the same
/// pixel count as `asked` at the window's own aspect, so pixels stay square (1920x1080 on a
/// 3440x1440 display draws 2226x932, not a squashed 1920x1080). Never above `output`, never
/// below 64 on a side; `None` when it would be the window's size anyway.
pub(crate) fn render_size(asked: UVec2, output: UVec2) -> Option<UVec2> {
    if output.min_element() == 0 || asked.min_element() == 0 {
        return None;
    }
    let ratio = ((asked.x as f64 * asked.y as f64) / (output.x as f64 * output.y as f64)).sqrt().min(1.0);
    let size = UVec2::new(
        ((output.x as f64 * ratio).round() as u32).clamp(64.min(output.x), output.x),
        ((output.y as f64 * ratio).round() as u32).clamp(64.min(output.y), output.y),
    );
    (size != output).then_some(size)
}

/// The common preparation's policy: the render size, no jitter (no phases: `prep::camera_jitter`) and
/// no mip bias (without a history to resolve them, sharper mips only shimmer).
pub(crate) fn policy(asked: UVec2, output: UVec2, limits: &wgpu::Limits) -> Option<Policy> {
    if output.max_element() > limits.max_texture_dimension_2d {
        return None;
    }
    render_size(asked, output).map(|render_size| Policy { render_size, jitter_phases: 0, mip_bias: 0.0 })
}

/// The render rectangle stretched over the view (the common spatial fallback, which keeps the
/// scene's alpha, so the Pip-Boy screen's mark still reaches the post passes), then the depth
/// expanded for the screen-space effects after it.
pub(crate) fn scale_pass(
    view: ViewQuery<(&ViewTarget, &PreparedUpscale, Option<&ViewPrepassTextures>)>,
    shared: Res<UpscaleRenderer>,
    device: Res<RenderDevice>,
    mut ctx: RenderContext,
) {
    let (target, prepared, prepass) = view.into_inner();
    if !matches!(prepared.camera.settings, UpscaleSettings::Scale(_)) {
        return;
    }
    let Some(common) = &shared.0 else { return };
    let device = device.wgpu_device();
    let encoder = ctx.command_encoder();
    common.fallback(device, encoder, prepared, target);
    if let Some(depth) = prepass.and_then(|prepass| prepass.depth.as_ref()) {
        common.expand_depth(device, encoder, prepared, &depth.texture.texture);
    }
    // Said once per size, as SGSR 2 says its first dispatch.
    static SAID: std::sync::Mutex<Option<(UVec2, UVec2)>> = std::sync::Mutex::new(None);
    let sizes = (prepared.render_size, prepared.output_size);
    if let Ok(mut said) = SAID.lock() {
        if *said != Some(sizes) {
            info!("render scale active: {}x{} -> {}x{}", sizes.0.x, sizes.0.y, sizes.1.x, sizes.1.y);
            *said = Some(sizes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_render_size_keeps_the_asked_pixel_count_at_the_window_aspect() {
        let ultrawide = UVec2::new(3440, 1440);
        let size = render_size(UVec2::new(1920, 1080), ultrawide).unwrap();
        assert_eq!(size, UVec2::new(2226, 932));
        let (asked, drawn) = (1920.0 * 1080.0, f64::from(size.x) * f64::from(size.y));
        assert!((drawn / asked - 1.0).abs() < 0.01, "about the asked pixel count");
        // Same aspect: exactly the asked size.
        assert_eq!(render_size(UVec2::new(1280, 720), UVec2::new(2560, 1440)), Some(UVec2::new(1280, 720)));
    }

    #[test]
    fn the_window_size_or_larger_is_no_scale() {
        let output = UVec2::new(3440, 1440);
        assert_eq!(render_size(output, output), None);
        assert_eq!(render_size(UVec2::new(5120, 2160), output), None);
        assert_eq!(render_size(UVec2::ZERO, output), None);
        assert_eq!(render_size(UVec2::new(1920, 1080), UVec2::ZERO), None);
    }

    /// Every pass that draws into the render-size picture before an upscaler (ordered
    /// `.before(sgsr2_pass)`: the occlusion, the caustics) is ordered before this pass too;
    /// otherwise Bevy may run it after the stretch, onto the stretched picture (#5424 review).
    #[test]
    fn the_passes_before_the_upscalers_run_before_the_scale_too() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut stack = vec![src];
        let mut checked = 0;
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if path.extension().is_none_or(|e| e != "rs") || path.ends_with("upscaler/sgsr2.rs") || path.ends_with("upscaler/scale.rs") {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                let before_sgsr2 = text.matches(".before(crate::upscaler::sgsr2::sgsr2_pass)").count();
                let before_scale = text.matches(".before(crate::upscaler::scale::scale_pass)").count();
                assert_eq!(before_scale, before_sgsr2, "{}: a pass before SGSR 2 is not ordered before the render scale", path.display());
                checked += before_sgsr2;
            }
        }
        assert!(checked >= 2, "the occlusion and the caustics are found");
    }

    #[test]
    fn the_policy_has_no_jitter_or_mip_bias() {
        let limits = wgpu::Limits::default();
        let p = policy(UVec2::new(1920, 1080), UVec2::new(3440, 1440), &limits).unwrap();
        assert_eq!((p.jitter_phases, p.mip_bias), (0, 0.0));
        for frame in [0, 1, 7, 1000] {
            assert_eq!(crate::upscaler::prep::camera_jitter(frame, p.jitter_phases), Vec2::ZERO, "frame {frame}");
        }
        // The temporal upscalers' phases still jitter.
        assert_ne!(crate::upscaler::prep::camera_jitter(1, 8), Vec2::ZERO);
    }
}
