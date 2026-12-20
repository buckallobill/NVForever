//! Quest Pilot frame controls. The game schedule stays intact even when drawing less often.

use bevy::app::Main;
use bevy::ecs::message::MessageUpdateSystems;
use bevy::ecs::schedule::ScheduleLabel;
use bevy::pbr::FirstRenderSubstep;
use bevy::prelude::*;
use bevy::render::renderer::{RenderGraph, RenderGraphSystems};
use bevy::render::{Extract, ExtractSchedule, RenderApp};
use bevy::time::{TimeReceiver, TimeUpdateStrategy};
use nvf_play::loading::Loading;
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_nanos(16_666_667);
const DRAW_INTERVAL: Duration = Duration::from_nanos(66_666_667);
pub const FRAME_CAP: u32 = 60;
const MAX_SPEED: u32 = 12;

pub fn parse_speed(text: &str) -> Result<f64, String> {
    text.parse::<f64>()
        .ok()
        .filter(|speed| (1.0..=f64::from(MAX_SPEED)).contains(speed))
        .ok_or_else(|| format!("pilot speed must be a number from 1 to {MAX_SPEED}"))
}

#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct PilotFrame;

pub fn first_substep(world: &World) -> bool {
    world
        .get_resource::<FirstRenderSubstep>()
        .is_none_or(|step| step.0)
}

#[derive(Default)]
struct TickBudget(f64);

impl TickBudget {
    fn take(&mut self, speed: f64) -> u32 {
        self.0 += speed;
        let ticks = self.0 as u32;
        self.0 -= f64::from(ticks);
        ticks
    }
}

pub fn install_speed(app: &mut App, speed: f64) {
    // The renderer publishes one timestamp per outer frame. Fixed pilot ticks own
    // the clock, so disconnect that channel instead of polling it each substep.
    app.world_mut().remove_resource::<TimeReceiver>();
    app.insert_resource(TimeUpdateStrategy::ManualDuration(TICK))
        .insert_resource(FirstRenderSubstep(true))
        // Asset events and other messages extracted once per outer frame must survive
        // all its substeps. Each reader still consumes each message only once.
        .configure_sets(
            First,
            MessageUpdateSystems.run_if(|step: Res<FirstRenderSubstep>| step.0),
        )
        .add_systems(
            PilotFrame,
            move |world: &mut World, mut budget: Local<TickBudget>| {
                for tick in 0..budget.take(speed) {
                    world.resource_mut::<FirstRenderSubstep>().0 = tick == 0;
                    world.run_schedule(Main);
                    // Loading needs real opportunities to stream, compile and present. Let
                    // those frames run at 1x, and let Winit see an exit before another tick.
                    if world.get_resource::<Loading>().is_some_and(Loading::active)
                        || !world.resource::<Messages<AppExit>>().is_empty()
                    {
                        break;
                    }
                }
            },
        );
    app.sub_apps_mut().main.update_schedule = Some(PilotFrame.intern());
}

#[derive(Resource, Default)]
struct RenderCadence {
    draw: bool,
    next: Option<Instant>,
}

impl RenderCadence {
    fn select(&mut self, now: Instant, loading: bool) {
        self.draw = loading || self.next.is_none_or(|next| now >= next);
        if self.draw {
            self.next = Some(now + DRAW_INTERVAL);
        }
    }
}

pub fn install_low_render(app: &mut App) {
    let Some(renderer) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    renderer
        .init_resource::<RenderCadence>()
        .add_systems(ExtractSchedule, select_render_frame)
        // Keep extraction, pipeline compilation, uploads and cleanup running. Skip
        // only the draw passes, with full cadence while any loading cover is up.
        .configure_sets(
            RenderGraph,
            RenderGraphSystems::Render.run_if(|cadence: Res<RenderCadence>| cadence.draw),
        );
}

fn select_render_frame(loading: Extract<Option<Res<Loading>>>, mut cadence: ResMut<RenderCadence>) {
    cadence.select(
        Instant::now(),
        loading.as_ref().is_some_and(|loading| loading.active()),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::app::{AppLabel, SubApp};
    use bevy::time::{Real, TimePlugin};
    use clap::Parser;

    #[test]
    fn speed_accepts_only_the_bounded_finite_range() {
        for value in ["1", "2.5", "4.0", "6", "8", "12"] {
            assert!(parse_speed(value).is_ok());
        }
        for value in ["0", "12.01", "NaN", "inf", "garbage"] {
            assert!(parse_speed(value).is_err());
        }
    }

    #[test]
    fn flags_require_the_pilot_and_fast_voice_requires_silence() {
        for flag in [
            "--pilot-fast-voice",
            "--pilot-low-render",
            "--pilot-speed=2",
        ] {
            assert!(crate::Args::try_parse_from(["nvforever", "--play", flag]).is_err());
        }
        let mut args = vec![
            "nvforever",
            "--play",
            "--pilot",
            "chain.json",
            "--pilot-fast-voice",
        ];
        assert!(crate::Args::try_parse_from(args.iter().copied()).is_err());
        args.extend(["--no-voice", "--pilot-low-render", "--pilot-speed=2.5"]);
        let args = crate::Args::try_parse_from(args).unwrap();
        assert!(args.pilot_fast_voice && args.pilot_low_render);
        assert_eq!(args.pilot_speed, Some(2.5));
    }

    #[test]
    fn co_op_follower_accepts_the_pilot_launchers_speed_aids() {
        let args = crate::Args::try_parse_from([
            "nvforever", "--play", "--join", "127.0.0.1:47990", "--pilot-follow",
            "--pilot-out", "guest.json", "--pilot-minutes", "22", "--no-voice",
            "--pilot-fast-voice", "--pilot-low-render", "--pilot-speed", "2.5",
        ]).unwrap();
        assert!(args.pilot_follow && args.pilot_fast_voice && args.pilot_low_render);
        assert_eq!(args.pilot_speed, Some(2.5));
        assert_eq!(args.pilot_minutes, Some(22.0));
    }

    #[derive(Message)]
    struct Extracted;

    #[derive(AppLabel, Clone, Debug, Eq, Hash, PartialEq)]
    struct Extractor;

    #[derive(Resource, Default)]
    struct Ticks(Vec<Duration>);

    #[test]
    fn fixed_main_substeps_share_one_extraction_and_keep_messages() {
        check_substeps(2.5, [2, 3]);
        check_substeps(f64::from(MAX_SPEED), [12, 12]);
    }

    fn check_substeps(speed: f64, steps: [usize; 2]) {
        let mut app = App::new();
        app.add_plugins(TimePlugin)
            .add_message::<Extracted>()
            .init_resource::<Ticks>()
            .add_systems(
                Update,
                |time: Res<Time<Real>>,
                 mut ticks: ResMut<Ticks>,
                 mut event: MessageWriter<Extracted>| {
                    ticks.0.push(time.delta());
                    event.write(Extracted);
                },
            );
        let mut extract = SubApp::new();
        let mut reader = bevy::ecs::message::MessageCursor::<Extracted>::default();
        let mut expected = steps.into_iter();
        extract.set_extract(move |main, _| {
            let count = reader.read(main.resource::<Messages<Extracted>>()).count();
            assert_eq!(Some(count), expected.next());
        });
        app.insert_sub_app(Extractor, extract);
        install_speed(&mut app, speed);
        app.update();
        app.update();
        let ticks = &app.world().resource::<Ticks>().0;
        assert_eq!(ticks.len(), steps.iter().sum::<usize>());
        assert_eq!(ticks[0], Duration::ZERO);
        assert!(ticks[1..].iter().all(|&dt| dt == TICK));
    }

    #[test]
    fn mesh_specialization_survives_early_substep_changes_and_removals() {
        for steps in [1, 4] {
            check_specialization_at_extraction(steps);
        }
    }

    fn check_specialization_at_extraction(steps: usize) {
        use bevy::asset::AssetEventSystems;
        use bevy::pbr::{
            check_entities_needing_specialization,
            wireframe::{
                check_wireframe_entities_needing_specialization, Mesh3dWireframe, WireframeConfig,
                WireframeEntitiesNeedingSpecialization, WireframeMaterial,
            },
            EntitiesNeedingSpecialization,
        };

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_asset::<WireframeMaterial>()
            .init_resource::<EntitiesNeedingSpecialization<StandardMaterial>>()
            .init_resource::<WireframeConfig>()
            .init_resource::<WireframeEntitiesNeedingSpecialization>()
            .add_systems(
                PostUpdate,
                (
                    check_entities_needing_specialization::<StandardMaterial>,
                    check_wireframe_entities_needing_specialization,
                )
                    .after(AssetEventSystems),
            );

        let (indexed, non_indexed) = {
            let mut meshes = app.world_mut().resource_mut::<Assets<Mesh>>();
            let mut mesh = Mesh::from(Cuboid::default());
            assert!(mesh.indices().is_some());
            let indexed = meshes.add(mesh.clone());
            mesh.duplicate_vertices();
            assert!(mesh.indices().is_none());
            (indexed, meshes.add(mesh))
        };
        let mut spawn = || {
            app.world_mut()
                .spawn((
                    Mesh3d(indexed.clone()),
                    MeshMaterial3d::<StandardMaterial>(Handle::default()),
                    Mesh3dWireframe(Handle::default()),
                ))
                .id()
        };
        let changed = spawn();
        let removed = spawn();
        app.add_systems(Update, move |world: &mut World, mut tick: Local<usize>| {
            if *tick == steps {
                world
                    .entity_mut(changed)
                    .insert(Mesh3d(non_indexed.clone()));
                world.entity_mut(removed).remove::<Mesh3d>();
            }
            *tick += 1;
        });

        let mut extract = SubApp::new();
        let mut frame = 0;
        extract.set_extract(move |main, _| {
            let materials = main.resource::<EntitiesNeedingSpecialization<StandardMaterial>>();
            let wireframes = main.resource::<WireframeEntitiesNeedingSpecialization>();
            if frame == 1 {
                assert!(materials.changed.contains(&changed));
                assert!(wireframes.changed.contains(&changed));
                assert!(materials.removed.contains(&removed));
                assert!(wireframes.removed.contains(&removed));
            }
            if frame == 2 {
                assert!(materials.changed.is_empty() && materials.removed.is_empty());
                assert!(wireframes.changed.is_empty() && wireframes.removed.is_empty());
            }
            frame += 1;
        });
        app.insert_sub_app(Extractor, extract);
        if steps > 1 {
            install_speed(&mut app, steps as f64);
        }
        app.update();
        app.update();
        app.update();
    }

    #[test]
    fn drawing_resumes_immediately_under_a_loading_cover() {
        let mut cadence = RenderCadence::default();
        let now = Instant::now();
        cadence.select(now, false);
        assert!(cadence.draw);
        cadence.select(now + TICK, false);
        assert!(!cadence.draw);
        cadence.select(now + TICK, true);
        assert!(cadence.draw);
        cadence.select(now + TICK + DRAW_INTERVAL, false);
        assert!(cadence.draw);
    }
}
