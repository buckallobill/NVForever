//! Asks for the pipelines of a code-mod model when it gets its materials, not when it is first
//! looked at.
//!
//! Bevy asks for a mesh's pipelines only once a view sees it, and skips each pass whose pipeline
//! is not ready [documented: bevy_pbr 0.20.1 `material.rs` `specialize_material_meshes`,
//! bevy_render `SetItemPipeline`]. A loading screen warms what is there while it is up
//! (`pipeline_prewarm.rs`), but mods place their models after it. Such a model, first looked at
//! seconds later, had its depth drawn at once (that pipeline is shared with others) and nothing
//! over it until its own was compiled: a flat shape in the clear colour for up to a second
//! [observed 2026-12-24, a car and a bike on a first run with an empty pipeline cache].
//!
//! So each part that gets a material, or a look that needs another shader, is drawn unculled for
//! [`FRAMES`] frames. The compiling itself is done in the background as always; nothing waits for
//! it. Cache admission can ask even earlier (`pipeline_prewarm/model.rs`). For a skin that
//! appears in view while colour is still compiling, bevy_pbr also holds its depth prepass.

use bevy::camera::visibility::{NoFrustumCulling, VisibilitySystems};
use bevy::prelude::*;

use super::material::SurfaceMaterial;
use super::rest::RestFromMesh;
use crate::codemod_gltf_pbr::CodemodPbrMaterial;
use crate::pipeline_gate::PipelineGate;
use crate::pipeline_prewarm::Prewarmed;

/// Frames a part is drawn unculled: its material reaches the render world a frame or two late, and
/// so does what the gate says of uploads [design].
pub(super) const FRAMES: u32 = 8;
/// The most, when pictures keep being uploaded.
const FRAMES_AT_MOST: u32 = 600;

/// A part whose pipelines are to be asked for, and how many frames it has been drawn for that.
/// One that is hidden waits until it is shown.
#[derive(Component, Default)]
pub(super) struct AskEarly(u32);

/// `NoFrustumCulling` is on this part for [`AskEarly`] alone.
#[derive(Component)]
struct Unculled;

type NewMaterial = (
    With<RestFromMesh>,
    Or<(Changed<MeshMaterial3d<StandardMaterial>>, Changed<MeshMaterial3d<CodemodPbrMaterial>>, Changed<MeshMaterial3d<SurfaceMaterial>>)>,
);

type Asked = (Entity, &'static mut AskEarly, &'static InheritedVisibility, Has<NoFrustumCulling>, Has<Unculled>, Has<Prewarmed>);

pub(super) fn plugin(app: &mut App) {
    if std::env::var("NVF_PIPELINE_PREWARM").is_ok_and(|v| v == "0") {
        return;
    }
    app.add_systems(PostUpdate, (mark, ask).chain().after(VisibilitySystems::VisibilityPropagate).before(VisibilitySystems::CheckVisibility));
}

fn mark(mut commands: Commands, parts: Query<Entity, NewMaterial>) {
    for part in &parts {
        commands.entity(part).try_insert(AskEarly::default());
    }
}

fn ask(
    mut commands: Commands,
    gate: Option<Res<PipelineGate>>,
    mut parts: Query<Asked>,
) {
    let uploading = gate.is_some_and(|g| g.pending_uploads() > 0);
    for (part, mut asked, shown, unculled, ours, prewarmed) in &mut parts {
        if !unculled {
            commands.entity(part).try_insert((NoFrustumCulling, Unculled));
            continue;
        }
        if !shown.get() {
            continue;
        }
        asked.0 += 1;
        if asked.0 < FRAMES || (uploading && asked.0 < FRAMES_AT_MOST) {
            continue;
        }
        commands.entity(part).try_remove::<(AskEarly, Unculled)>();
        // A loading screen's own mark comes off with the screen.
        if ours && !prewarmed {
            commands.entity(part).try_remove::<NoFrustumCulling>();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let mut app = App::new();
        app.add_systems(Update, (mark, ask).chain());
        app
    }

    fn part(shown: InheritedVisibility) -> impl Bundle {
        (RestFromMesh(Mat4::IDENTITY), MeshMaterial3d::<CodemodPbrMaterial>::default(), shown)
    }

    fn unculled(app: &App, part: Entity) -> bool {
        app.world().entity(part).contains::<NoFrustumCulling>()
    }

    #[test]
    fn a_new_part_is_drawn_unculled_for_a_moment_and_then_culled_again() {
        let mut app = app();
        let new = app.world_mut().spawn(part(InheritedVisibility::VISIBLE)).id();
        let own = app.world_mut().spawn((part(InheritedVisibility::VISIBLE), NoFrustumCulling)).id();
        let other = app.world_mut().spawn((MeshMaterial3d::<CodemodPbrMaterial>::default(), InheritedVisibility::VISIBLE)).id();
        app.update();
        assert!(unculled(&app, new));
        assert!(!unculled(&app, other), "not a code-mod model's part");
        for _ in 0..FRAMES + 2 {
            app.update();
        }
        assert!(!unculled(&app, new));
        assert!(!app.world().entity(new).contains::<AskEarly>());
        assert!(unculled(&app, own), "another's NoFrustumCulling stays");
    }

    #[test]
    fn a_hidden_part_waits_until_it_is_shown() {
        let mut app = app();
        let new = app.world_mut().spawn(part(InheritedVisibility::HIDDEN)).id();
        for _ in 0..FRAMES * 3 {
            app.update();
        }
        assert!(unculled(&app, new));
        app.world_mut().entity_mut(new).insert(InheritedVisibility::VISIBLE);
        for _ in 0..FRAMES + 1 {
            app.update();
        }
        assert!(!unculled(&app, new));
    }

    #[test]
    fn a_look_put_on_meanwhile_starts_it_anew_and_still_comes_off() {
        let mut app = app();
        let new = app.world_mut().spawn(part(InheritedVisibility::VISIBLE)).id();
        for _ in 0..FRAMES - 1 {
            app.update();
        }
        app.world_mut().entity_mut(new).insert(MeshMaterial3d::<SurfaceMaterial>::default());
        for _ in 0..FRAMES - 1 {
            app.update();
        }
        assert!(unculled(&app, new));
        for _ in 0..3 {
            app.update();
        }
        assert!(!unculled(&app, new));
    }

    #[test]
    fn pictures_on_their_way_are_waited_for_and_a_screens_mark_is_left() {
        let mut app = app();
        let gate = PipelineGate::default();
        gate.set_upload_state_for_test(1, 3);
        app.insert_resource(gate.clone());
        let new = app.world_mut().spawn(part(InheritedVisibility::VISIBLE)).id();
        for _ in 0..FRAMES * 3 {
            app.update();
        }
        assert!(unculled(&app, new));
        app.world_mut().entity_mut(new).insert(Prewarmed);
        gate.set_upload_state_for_test(2, 0);
        app.update();
        app.update();
        assert!(!app.world().entity(new).contains::<AskEarly>());
        assert!(unculled(&app, new), "the loading screen takes its own off");
    }
}
