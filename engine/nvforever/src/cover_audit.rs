//! The black that covers the world from New Game until the opening hides it, as the render
//! world sees it (issue #8457; the rules are in `nvf_play::intro`'s module notes).
//!
//! **Why the render world.** A cover is an interface node, and whether it is on the screen
//! is decided here, pass by pass: Bevy draws a view's interface with a pipeline of that
//! view's own format [documented: bevy_ui_render 0.20.1 `pipeline.rs`,
//! `UiPipelineKey::target_format`; `lib.rs` `queue_uinodes`] and skips a draw whose pipeline
//! is not compiled yet (`pipeline_gate.rs`). The main menu's interface is drawn by the menu's
//! 2D camera (`menu_view.rs`, the window's format); the world's camera is HDR (`Rgba16Float`),
//! so the first interface node drawn through it asked for another pipeline, behind the
//! hundred the room asked for in the same frame. Until that one was compiled the world's
//! view went to the window with no interface over it: the intro film's black root was in
//! the tree and not on the screen [observed 2026-12-19 on main e50da1877d, RTX 4070,
//! `NVF_PLAY_TEST_PIPELINE_LOG=1`: `pipeline 131 asked: ui_pipeline` 86 ms after `main menu:
//! 3D view on again`, `ready after 6307 ms` and `5024 ms` with a cold driver cache
//! (`NVF_PIPELINE_CACHE=0 NVF_PLAY_TEST_SPIRV_SALT=run`), `843 ms` with the driver's cache
//! warm; the window's screenshot 0.25 s and 3 s into the film was the view's flat clear
//! colour, not black and not the film].
//!
//! **Under an upscaler or HDR output the interface covers the view as in the plain path**
//! [documented: this crate's own schedule]: DLSS, FSR and SGSR 2 write the view's picture in
//! `Core3dSystems::EarlyPostProcess` (`dlss/mod.rs`, `fsr.rs`, `upscaler/sgsr2.rs`), HDR's
//! expansion runs after `PostProcess` and before `ui_pass` (`hdr.rs`), frame generation takes
//! the frame after `ui_pass` (`frame_gen.rs`), and the blit to the window comes last. So in
//! each of them an opaque full-window node drawn by `ui_pass` replaces every pixel of the
//! view, and the one thing that can keep it off is its pipeline.
//!
//! **What this does.**
//!
//! - [`warm`]: the interface pipeline of every format a view of the game can have
//!   ([`FORMATS`]) is asked for at start-up, as the blit's are (`blit_warm.rs`), so they
//!   compile under the start's loading screen and the main menu. Once all are compiled (or
//!   have failed for good, logged by the pipeline gate), [`CoverWatch::interface_ready`]
//!   says so, and only then does the main menu hand the interface from its own camera to
//!   the world's (`menu_view.rs`).
//! - [`audit`]: each render frame in which a cover is wanted (`nvf_play::intro::CoverWanted`,
//!   extracted, so the node is the one of the frame drawn) and a 3D camera draws to the
//!   window, the frame counts as *covered* when the cover's node is among the interface
//!   items of that camera (or of a full-window camera drawn after it) and that item's
//!   pipeline is compiled; otherwise as *uncovered*, with a warning that says which of the
//!   two failed. `nvf_play::intro` logs the two counts at each step of the opening. Run
//!   after the frame is drawn (`RenderSystems::Cleanup`), so the pipeline's state is the one
//!   the draw found.
//!
//! Test aid `NVF_PLAY_TEST_COVER_NO_WARM=1`: the pipelines are not asked for at start-up and
//! the menu does not wait for them, as before #8457, so the count can be seen to find the
//! uncovered frames it is there for (smoke `new-game-cover-audit-control`).
//!
//! Log: `cover audit: <n> interface pipelines queued for compiling at start-up`, `cover
//! audit: the interface pipelines are ready (<s> s after they were asked for)`, and the
//! warning `cover audit: the world's view was drawn without its cover: <why>` once each
//! time that begins.

use bevy::camera::NormalizedRenderTarget;
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::extract_resource::ExtractResourcePlugin;
use bevy::render::render_phase::ViewSortedRenderPhases;
use bevy::render::render_resource::{CachedPipelineState, CachedRenderPipelineId, PipelineCache, SpecializedRenderPipelines, TextureFormat};
use bevy::render::view::ExtractedView;
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy::ui_render::{TransparentUi, UiCameraView, UiPipeline, UiPipelineKey};
use nvf_play::intro::{CoverWanted, CoverWatch};
use std::time::Instant;

/// The formats a view's main pass can have [documented: vendored bevy_render `camera.rs`
/// `extract_cameras`]: the window's (Bevy names a window's Bgra8UnormSrgb Rgba8UnormSrgb),
/// `Rgba8Unorm` for a view composited in sRGB, and `Rgba16Float` for an HDR view (the
/// world's camera, and every view under HDR output).
pub const FORMATS: [TextureFormat; 3] = [TextureFormat::Rgba8UnormSrgb, TextureFormat::Rgba8Unorm, TextureFormat::Rgba16Float];

/// The interface pipelines asked for at start-up.
#[derive(Resource, Default)]
struct Warmed {
    ids: Vec<CachedRenderPipelineId>,
    asked: Option<Instant>,
    ready: bool,
}

/// A pipeline nothing waits for any more: compiled, or failed with an error Bevy does not
/// retry (the pipeline gate logs that one).
fn settled(state: &CachedPipelineState) -> bool {
    match state {
        CachedPipelineState::Ok(_) => true,
        CachedPipelineState::Err(e) => !crate::pipeline_gate::retried(e),
        CachedPipelineState::Queued | CachedPipelineState::Creating(_) => false,
    }
}

/// Asks for every interface pipeline once, as soon as the interface's pipeline exists, then
/// says when all are compiled.
fn warm(mut warmed: ResMut<Warmed>, cache: Res<PipelineCache>, ui: Option<Res<UiPipeline>>, pipelines: Option<ResMut<SpecializedRenderPipelines<UiPipeline>>>, watch: Res<CoverWatch>) {
    if warmed.ready {
        return;
    }
    if warmed.ids.is_empty() {
        let (Some(ui), Some(mut pipelines)) = (ui, pipelines) else { return };
        // Anti-aliased, as the interface of a camera without `UiAntiAlias` is drawn: none
        // of the game's cameras has one.
        warmed.ids = FORMATS.iter().map(|&target_format| pipelines.specialize(&cache, &ui, UiPipelineKey { target_format, anti_alias: true })).collect();
        warmed.asked = Some(Instant::now());
        info!("cover audit: {} interface pipelines queued for compiling at start-up", warmed.ids.len());
        return;
    }
    if warmed.ids.iter().all(|&id| settled(cache.get_render_pipeline_state(id))) {
        warmed.ready = true;
        watch.set_interface_ready(true);
        info!("cover audit: the interface pipelines are ready ({:.2} s after they were asked for)", warmed.asked.map_or(0.0, |t| t.elapsed().as_secs_f64()));
    }
}

/// How one world view stands this frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Seen {
    Covered,
    /// The cover's node is among a camera's interface items, its pipeline not compiled.
    NoPipeline,
    /// The cover's node is among no camera's interface items over this view.
    NoNode,
}

impl Seen {
    /// The worse, the higher: a frame is judged by its worst view.
    fn rank(self) -> u8 {
        match self {
            Seen::Covered => 0,
            Seen::NoPipeline => 1,
            Seen::NoNode => 2,
        }
    }

    fn why(self) -> &'static str {
        match self {
            Seen::Covered => "covered",
            Seen::NoPipeline => "the cover is among the view's interface nodes, but their pipeline is not compiled yet",
            Seen::NoNode => "the cover is not among the interface nodes of a camera drawn over the view",
        }
    }
}

/// One camera of the window this frame, for [`judge`].
#[derive(Clone, Copy, Debug)]
struct WindowCamera {
    order: isize,
    world: bool,
    /// It draws to the whole window (no viewport of its own).
    full: bool,
    /// The cover among its interface items: `Some(compiled)`.
    cover: Option<bool>,
}

/// Whether every world view of the window is covered: each needs the cover drawable on
/// itself, or on a full-window camera drawn after it. `None` with no world view drawn.
fn judge(cameras: &[WindowCamera]) -> Option<Seen> {
    let mut worst = None;
    for (i, w) in cameras.iter().enumerate().filter(|(_, c)| c.world) {
        let over = cameras.iter().enumerate().filter(|(j, c)| *j == i || (c.full && c.order > w.order));
        let mut seen = Seen::NoNode;
        for (_, c) in over {
            match c.cover {
                Some(true) => {
                    seen = Seen::Covered;
                    break;
                }
                Some(false) => seen = Seen::NoPipeline,
                None => {}
            }
        }
        if worst.is_none_or(|w: Seen| seen.rank() > w.rank()) {
            worst = Some(seen);
        }
    }
    worst
}

/// Counts this frame for the cover (module notes).
fn audit(
    wanted: Option<Res<CoverWanted>>,
    watch: Res<CoverWatch>,
    cameras: Query<(&ExtractedCamera, Option<&UiCameraView>, Has<Camera3d>)>,
    views: Query<&ExtractedView>,
    phases: Res<ViewSortedRenderPhases<TransparentUi>>,
    cache: Res<PipelineCache>,
    mut said: Local<Option<Seen>>,
) {
    let Some(cover) = wanted.and_then(|w| w.0) else {
        *said = None;
        return;
    };
    let window: Vec<WindowCamera> = cameras
        .iter()
        .filter(|(c, ..)| matches!(c.target, Some(NormalizedRenderTarget::Window(_))))
        .map(|(c, ui, world)| {
            let phase = ui.and_then(|ui| views.get(ui.0).ok()).and_then(|v| phases.get(&v.retained_view_entity));
            let cover = phase.and_then(|p| p.items.values().find(|i| i.entity.1.id() == cover)).map(|i| cache.get_render_pipeline(i.pipeline).is_some());
            WindowCamera { order: c.order, world, full: c.viewport.is_none(), cover }
        })
        .collect();
    let Some(seen) = judge(&window) else { return };
    watch.note_frame(seen == Seen::Covered);
    if seen != Seen::Covered && *said != Some(seen) {
        warn!("cover audit: the world's view was drawn without its cover: {}", seen.why());
    }
    *said = Some(seen);
}

pub struct CoverAuditPlugin;

impl Plugin for CoverAuditPlugin {
    fn build(&self, app: &mut App) {
        let watch = CoverWatch::default();
        app.insert_resource(watch.clone()).init_resource::<CoverWanted>().add_plugins(ExtractResourcePlugin::<CoverWanted>::default());
        let no_warm = std::env::var("NVF_PLAY_TEST_COVER_NO_WARM").is_ok_and(|v| v.trim() == "1");
        if no_warm {
            info!("test aid NVF_PLAY_TEST_COVER_NO_WARM: the interface pipelines are not asked for at start-up and the main menu does not wait for them");
            watch.set_interface_ready(true);
        }
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.insert_resource(watch).init_resource::<Warmed>().add_systems(Render, audit.in_set(RenderSystems::Cleanup));
            if !no_warm {
                render.add_systems(Render, warm.in_set(RenderSystems::Prepare));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cam(order: isize, world: bool, full: bool, cover: Option<bool>) -> WindowCamera {
        WindowCamera { order, world, full, cover }
    }

    #[test]
    fn a_frame_is_covered_only_when_the_cover_is_drawable_over_every_world_view() {
        assert_eq!(judge(&[]), None, "nothing drawn");
        assert_eq!(judge(&[cam(1000, false, true, Some(true))]), None, "the menu's camera alone: no world view to cover");
        assert_eq!(judge(&[cam(0, true, true, Some(true))]), Some(Seen::Covered));
        assert_eq!(judge(&[cam(0, true, true, Some(false))]), Some(Seen::NoPipeline), "what #8457 was: the node there, its pipeline still compiling");
        assert_eq!(judge(&[cam(0, true, true, None)]), Some(Seen::NoNode));
        // A full-window camera drawn after the view covers it; one drawn before does not,
        // and neither does one with a viewport of its own.
        assert_eq!(judge(&[cam(0, true, true, None), cam(1000, false, true, Some(true))]), Some(Seen::Covered));
        assert_eq!(judge(&[cam(0, true, true, None), cam(-1, false, true, Some(true))]), Some(Seen::NoNode));
        assert_eq!(judge(&[cam(0, true, true, None), cam(5, false, false, Some(true))]), Some(Seen::NoNode));
        // Two world views (a split screen): both must be covered.
        assert_eq!(judge(&[cam(0, true, false, Some(true)), cam(1, true, false, None)]), Some(Seen::NoNode));
        assert_eq!(judge(&[cam(0, true, false, Some(true)), cam(1, true, false, Some(false))]), Some(Seen::NoPipeline));
        assert_eq!(judge(&[cam(0, true, false, Some(true)), cam(1, true, false, Some(true))]), Some(Seen::Covered));
        assert_eq!(judge(&[cam(0, true, false, None), cam(1, true, false, Some(true)), cam(9, false, true, Some(true))]), Some(Seen::Covered));
    }

    #[test]
    fn the_warmed_formats_are_those_a_view_can_have() {
        assert!(FORMATS.contains(&TextureFormat::Rgba16Float), "the world's camera, HDR");
        assert!(FORMATS.contains(&TextureFormat::Rgba8UnormSrgb), "the window's, as Bevy names it");
        assert!(FORMATS.contains(&TextureFormat::Rgba8Unorm), "a view composited in sRGB");
    }
}
