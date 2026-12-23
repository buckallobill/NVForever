//! One log line for a frame of [`SLOW_MS`] or more outside a loading screen, saying where its
//! time went: frames of 125-177 ms in open play had no log line that told what they waited for
//! [observed 2026-12-23].
//!
//! `slow frame: <ms> ms; main: between frames <ms> (the render thread and the window's events),
//! first..preupdate <ms>, update <ms>, postupdate <ms>, last <ms>; render thread: assets <ms>,
//! views and window <ms>, queue <ms>, prepare <ms>, submit and present <ms>, cleanup <ms>;
//! swapchain: took <ms>, presented <ms>; pipelines <n> (+<new>), <w> waiting`
//!
//! The render thread's parts are those of its slowest frame since the main loop's frame
//! before: with pipelined rendering it ends while the main loop waits between frames.
//! The cost is a dozen clock reads a frame [design].

use bevy::app::MainScheduleOrder;
use bevy::ecs::schedule::ScheduleLabel;
use bevy::prelude::*;
use bevy::render::render_resource::PipelineCache;
use bevy::render::view::SWAPCHAIN_WAITS;
use bevy::render::{Render, RenderApp, RenderSystems};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// A frame this long is logged [our choice: what a player sees as a hiccup].
const SLOW_MS: f64 = 100.0;

/// The boundaries between the main schedules, in their order.
#[derive(ScheduleLabel, Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Boundary {
    Begin,
    BeforeUpdate,
    AfterUpdate,
    AfterPostUpdate,
    End,
}

/// The render thread's parts, each ending at a mark.
const RENDER_PARTS: [&str; 6] = ["assets", "views and window", "queue", "prepare", "submit and present", "cleanup"];

/// The render thread's slowest frame since the main loop last took it.
#[derive(Clone, Copy, Debug, Default)]
struct RenderFrame {
    parts: [f64; RENDER_PARTS.len()],
    pipelines: usize,
    waiting: usize,
}

impl RenderFrame {
    fn total(&self) -> f64 {
        self.parts.iter().sum()
    }
}

/// A clone lives in each world.
#[derive(Resource, Clone, Default)]
struct Slowest(Arc<Mutex<RenderFrame>>);

impl Slowest {
    fn offer(&self, frame: RenderFrame) {
        let mut slowest = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let worse = frame.total() >= slowest.total();
        let (pipelines, waiting) = (frame.pipelines, frame.waiting);
        if worse {
            *slowest = frame;
        }
        // The counts are the newest frame's.
        slowest.pipelines = pipelines;
        slowest.waiting = waiting;
    }

    fn take(&self) -> RenderFrame {
        let mut slowest = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let frame = *slowest;
        slowest.parts = Default::default();
        frame
    }
}

/// The main loop's marks of this frame.
#[derive(Resource, Default)]
struct Marks {
    /// The end of the frame before.
    end: Option<Instant>,
    begin: Option<Instant>,
    before_update: Option<Instant>,
    after_update: Option<Instant>,
    after_post_update: Option<Instant>,
    swapchain: (u64, u64),
    pipelines: usize,
    loading: bool,
}

/// The render world's marks of the frame being drawn.
#[derive(Resource, Default)]
struct RenderMarks {
    at: Option<Instant>,
    frame: RenderFrame,
}

impl RenderMarks {
    /// The time since the mark before, as part `part`.
    fn part(&mut self, part: usize) {
        let now = Instant::now();
        if let Some(at) = self.at.replace(now) {
            self.frame.parts[part] = now.duration_since(at).as_secs_f64() * 1000.0;
        }
    }
}

fn ms(from: Option<Instant>, to: Option<Instant>) -> f64 {
    match (from, to) {
        (Some(from), Some(to)) => to.saturating_duration_since(from).as_secs_f64() * 1000.0,
        _ => 0.0,
    }
}

/// The line for a frame of `total` ms, or none: a quick frame, or one of a loading screen.
fn line(total: f64, loading: bool, main: [f64; 5], render: RenderFrame, swapchain: (f64, f64), new: usize) -> Option<String> {
    if loading || total < SLOW_MS {
        return None;
    }
    let parts: Vec<String> = RENDER_PARTS.iter().zip(render.parts).map(|(name, ms)| format!("{name} {ms:.0}")).collect();
    let [between, first, update, post, last] = main;
    Some(format!(
        "slow frame: {total:.0} ms; main: between frames {between:.0} (the render thread and the window's events), first..preupdate {first:.0}, update {update:.0}, postupdate {post:.0}, last {last:.0}; render thread: {}; swapchain: took {:.0}, presented {:.0}; pipelines {} (+{new}), {} waiting",
        parts.join(", "),
        swapchain.0,
        swapchain.1,
        render.pipelines,
        render.waiting,
    ))
}

fn end(loading: Option<Res<nvf_play::loading::Loading>>, slowest: Res<Slowest>, mut marks: ResMut<Marks>) {
    let now = Some(Instant::now());
    let up = loading.is_some_and(|l| l.starting() || l.travelling());
    // The frame a screen comes down on is still the screen's.
    let was_up = std::mem::replace(&mut marks.loading, up);
    let render = slowest.take();
    let (presented, _, took, _) = SWAPCHAIN_WAITS.totals();
    let swapchain = (took.saturating_sub(marks.swapchain.0) as f64 / 1e6, presented.saturating_sub(marks.swapchain.1) as f64 / 1e6);
    let new = render.pipelines.saturating_sub(marks.pipelines);
    marks.swapchain = (took, presented);
    marks.pipelines = render.pipelines;
    let main = [
        ms(marks.end, marks.begin),
        ms(marks.begin, marks.before_update),
        ms(marks.before_update, marks.after_update),
        ms(marks.after_update, marks.after_post_update),
        ms(marks.after_post_update, now),
    ];
    if let Some(line) = line(ms(marks.end, now), up || was_up, main, render, swapchain, new) {
        info!("{line}");
    }
    marks.end = now;
}

pub struct SlowFramePlugin;

impl Plugin for SlowFramePlugin {
    fn build(&self, app: &mut App) {
        let slowest = Slowest::default();
        app.insert_resource(slowest.clone())
            .init_resource::<Marks>()
            .add_systems(Boundary::Begin, |mut m: ResMut<Marks>| m.begin = Some(Instant::now()))
            .add_systems(Boundary::BeforeUpdate, |mut m: ResMut<Marks>| m.before_update = Some(Instant::now()))
            .add_systems(Boundary::AfterUpdate, |mut m: ResMut<Marks>| m.after_update = Some(Instant::now()))
            .add_systems(Boundary::AfterPostUpdate, |mut m: ResMut<Marks>| m.after_post_update = Some(Instant::now()))
            .add_systems(Boundary::End, end);
        let mut order = app.world_mut().resource_mut::<MainScheduleOrder>();
        order.insert_before(First, Boundary::Begin);
        order.insert_before(Update, Boundary::BeforeUpdate);
        order.insert_after(Update, Boundary::AfterUpdate);
        order.insert_after(PostUpdate, Boundary::AfterPostUpdate);
        order.insert_after(Last, Boundary::End);
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render.insert_resource(slowest).init_resource::<RenderMarks>().add_systems(
            Render,
            (
                (|mut m: ResMut<RenderMarks>| m.at = Some(Instant::now())).before(RenderSystems::ExtractCommands),
                (|mut m: ResMut<RenderMarks>| m.part(0)).after(RenderSystems::PrepareMeshes).before(RenderSystems::CreateViews),
                (|mut m: ResMut<RenderMarks>| m.part(1)).after(RenderSystems::PrepareViews).before(RenderSystems::Queue),
                (|mut m: ResMut<RenderMarks>| m.part(2)).after(RenderSystems::PhaseSort).before(RenderSystems::Prepare),
                (|mut m: ResMut<RenderMarks>| m.part(3)).after(RenderSystems::Prepare).before(RenderSystems::Render),
                (|mut m: ResMut<RenderMarks>| m.part(4)).after(RenderSystems::Render).before(RenderSystems::Cleanup),
                (|mut m: ResMut<RenderMarks>, cache: Res<PipelineCache>, slowest: Res<Slowest>| {
                    m.part(5);
                    m.frame.pipelines = cache.pipelines().count();
                    m.frame.waiting = cache.waiting_pipelines().count();
                    slowest.offer(m.frame);
                })
                .after(RenderSystems::Cleanup)
                .before(RenderSystems::PostCleanup),
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slow_frame_in_play_says_where_its_time_went() {
        let render = RenderFrame { parts: [1.0, 2.0, 3.0, 4.0, 150.0, 1.0], pipelines: 285, waiting: 0 };
        let main = [160.0, 2.0, 5.0, 3.0, 1.0];
        assert_eq!(line(99.0, false, main, render, (0.0, 0.0), 0), None, "quick enough");
        assert_eq!(line(177.0, true, main, render, (0.0, 0.0), 0), None, "a loading screen's");
        let line = line(177.0, false, main, render, (4.0, 140.0), 2).unwrap();
        for part in ["slow frame: 177 ms", "between frames 160", "update 5,", "submit and present 150", "presented 140", "pipelines 285 (+2)"] {
            assert!(line.contains(part), "{part} in {line}");
        }
    }

    #[test]
    fn the_render_threads_slowest_frame_is_kept_until_taken() {
        let slowest = Slowest::default();
        slowest.offer(RenderFrame { parts: [9.0; 6], pipelines: 1, waiting: 1 });
        slowest.offer(RenderFrame { parts: [1.0; 6], pipelines: 2, waiting: 0 });
        let taken = slowest.take();
        assert_eq!((taken.total(), taken.pipelines, taken.waiting), (54.0, 2, 0));
        assert_eq!(slowest.take().total(), 0.0);
    }

    #[test]
    fn the_main_marks_run_in_their_order() {
        let mut app = App::new();
        app.add_plugins(SlowFramePlugin);
        app.update();
        app.update();
        let marks = app.world().resource::<Marks>();
        assert!(marks.begin <= marks.before_update && marks.before_update <= marks.after_update);
        assert!(marks.after_update <= marks.after_post_update && marks.after_post_update <= marks.end);
        assert!(marks.begin.is_some() && marks.end.is_some());
    }
}
