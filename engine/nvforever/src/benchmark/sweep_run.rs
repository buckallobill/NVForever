//! The settings sweep's measuring, in its engine process (#5229; docs/design/benchmark-mode.md,
//! "Settings sweep"). Once warm-up is over (runtime.rs [`Phase::Sweep`]) the camera stands at
//! the scene's first key and [`drive`] walks the plan's steps (sweep.rs `Plan::steps`): for
//! each, the variant's rows set through the settings registry as a change on the page would
//! set them, a wait until the pipeline gate reports nothing pending and streaming has settled,
//! a window of [`WINDOW`] whose frames and GPU samples runtime.rs keeps as it keeps a scene's,
//! and the rows put back. A window in which a pipeline was still compiling is measured again
//! (sweep_report.rs `measure_again`). The results go to the job's report file, which the driver
//! turns into `sweep.json` and `sweep.md`.
//!
//! Nothing here writes the player's INI: the rows were registered with no file to write
//! (settings.rs `register_for_benchmark`, `setup_rows_only` lets go of it after reading).
//!
//! [`Phase::Sweep`]: super::runtime

use super::sweep::{self, Plan, Request, Row, Value, BASELINE_EVERY};
use super::sweep_report::{self, Machine, Measurement, NotMeasured, Raw, Step};
use super::Runtime;
use bevy::prelude::*;
use nvf_play::settings::Settings;
use std::time::{Duration, Instant};

/// How long each measurement's window is [design, #5229].
pub(crate) const WINDOW: Duration = Duration::from_secs(3);
/// The least time from a change to its window, whatever the gate says [design: the issue's
/// note that `--graphics-cycle` skipped only half a second and read high after a switch].
const SETTLE_MIN: Duration = Duration::from_secs(1);
/// Render frames the gate must report after the world came to rest before its count is
/// trusted (the main world's reading may be a frame or two old: pipeline_gate.rs).
const SETTLE_FRAMES: u32 = 2;
/// How long the world must have stayed at rest ([`still_busy`] saying nothing) before a
/// window opens, so the pipelines and uploads of what loaded last are asked for first.
const REST_HOLD: Duration = Duration::from_millis(500);
/// A change that has not settled by then is not measured.
const SETTLE_TIMEOUT: Duration = Duration::from_secs(60);
/// While a settle waits on the world, what it waits on is logged this often.
const SETTLE_NOTE: Duration = Duration::from_secs(10);
/// GPU timestamps arrive a few frames late (runtime.rs's drain).
const GPU_DRAIN: Duration = Duration::from_millis(500);
/// The short run's stated ceiling, from the engine process's launch [design, #5229].
pub(crate) const CEILING: Duration = Duration::from_secs(600);
/// The last baseline's settle limit once the deadline has passed.
const LATE_SETTLE_TIMEOUT: Duration = Duration::from_secs(10);
/// The longest the process runs after [`DEADLINE`]: a window under way with its drain, then
/// the last baseline's settle at the late limit, its window and drain (nothing is measured
/// again and no variant begins after the deadline).
pub(crate) const AFTER_DEADLINE: Duration = WINDOW.saturating_add(GPU_DRAIN).saturating_add(LATE_SETTLE_TIMEOUT).saturating_add(WINDOW).saturating_add(GPU_DRAIN);
/// From the process's launch (its loading and warm-up included): no variant begins or settles,
/// and no window is measured again, after this; the variants left are listed as not measured
/// and the last baseline is measured, so the run ends within [`CEILING`] with time to spare
/// for writing the results ([`WRITE_MARGIN`]): 9 min 30 s.
pub(crate) const DEADLINE: Duration = CEILING.saturating_sub(AFTER_DEADLINE).saturating_sub(WRITE_MARGIN);
/// Time kept after the last window for writing the results and ending the process.
const WRITE_MARGIN: Duration = Duration::from_secs(13);

/// Why variants are left when the deadline is reached.
const CEILING_REASON: &str = "the short run's ten-minute ceiling was reached first";

#[derive(Clone, Copy, Debug)]
enum Stage {
    /// Set the step's rows (nothing for a baseline).
    Apply,
    /// Wait for the world to come to rest and the gate: since the change, and since when
    /// the world has been at rest with the gate's render frames then (`None`: still busy).
    Settle { since: Instant, rest: Option<(Instant, u32)> },
    /// The window is open: when it began, the pipelines asked for then, whether any was busy,
    /// whether the world loaded, faded or unloaded anything ([`still_busy`]) during it.
    Measure { start: Instant, asked: u32, busy: bool, loading: bool },
    /// The window is shut; GPU samples still come in (and the gate's late readings).
    Drain { end: Instant, asked: u32, compiled: bool, loading: bool },
}

#[derive(Resource)]
struct SweepRun {
    plan: Plan,
    rows: Vec<Row>,
    steps: Vec<Option<usize>>,
    at: usize,
    stage: Stage,
    remeasured: u32,
    results: Vec<Step>,
    not_measured: Vec<NotMeasured>,
    began: Instant,
    /// The process's launch plus [`DEADLINE`].
    deadline: Instant,
    /// When a long settle last said what it waits on ([`SETTLE_NOTE`]).
    settle_note: Option<Instant>,
    /// The steps of the run's main pass; those after them measure variants again to confirm
    /// them ([`SweepRun::plan_confirmation`]).
    main_steps: usize,
    /// The confirmation's steps are planned (once, at the end of the main pass).
    confirm_planned: bool,
    /// The variants sent to be measured again.
    confirming: Vec<usize>,
    baseline_rows: std::collections::BTreeMap<String, String>,
    /// What the upscaler did not draw of the request at the baseline, if anything, as
    /// `UpscalerStatus::describe` says it ([`upscaler_drawn`]).
    upscaler_at_baseline: Option<String>,
}

pub(super) fn install(app: &mut App) {
    app.add_systems(Update, drive.after(super::runtime::tick));
}

/// One step of the sweep a frame, once warm-up is over.
fn drive(world: &mut World) {
    if !world.get_resource::<Runtime>().is_some_and(Runtime::sweeping) {
        return;
    }
    let Some(mut run) = world.remove_resource::<SweepRun>() else {
        start(world);
        return;
    };
    let now = Instant::now();
    let gate = world.resource::<crate::pipeline_gate::PipelineGate>().clone();
    match run.stage {
        Stage::Apply => apply(world, &mut run, now),
        Stage::Settle { since, rest } => {
            let late = now >= run.deadline;
            let busy_with = still_busy(world);
            // At rest since the first frame nothing loaded, faded or unloaded; any work resets it.
            let rest = match (&busy_with, rest) {
                (Some(_), _) => None,
                (None, Some(r)) => Some(r),
                (None, None) => Some((now, gate.frames())),
            };
            run.stage = Stage::Settle { since, rest };
            if let Some(why) = &busy_with {
                let last = run.settle_note.filter(|t| *t >= since).unwrap_or(since);
                if now - last >= SETTLE_NOTE {
                    info!("benchmark sweep: {} still settling after {:.0} s: {why}", run.step_name(), (now - since).as_secs_f64());
                    run.settle_note = Some(now);
                }
            }
            let held = rest.map(|(t, frames)| (now - t, gate.frames().saturating_sub(frames)));
            if late && !run.at_last() {
                // Past the deadline only the last baseline is measured.
                run.stop_at_deadline(world, now);
            } else if settled_for_window(now - since, held, gate.busy()) {
                let skip = run.step_variant().and_then(|_| upscaler_skip(upscaler_drawn(world), run.upscaler_at_baseline.as_deref()));
                if let Some(why) = skip {
                    run.skip_step(world, why);
                } else {
                    world.resource_mut::<Runtime>().begin_window(now);
                    run.stage = Stage::Measure { start: now, asked: gate.asked(), busy: false, loading: false };
                }
            } else if settle_timed_out(now - since, late.then(|| now - since.max(run.deadline))) {
                let limit = if late { LATE_SETTLE_TIMEOUT } else { SETTLE_TIMEOUT };
                let why = format!("did not settle within {} s ({}; {} pipelines still compiling)", limit.as_secs(), busy_with.as_deref().unwrap_or("the world at rest"), gate.busy());
                if run.step_variant().is_some() {
                    run.skip_step(world, why);
                } else if late {
                    // The last baseline past the deadline: the report goes without it.
                    info!("benchmark sweep: the last baseline {why}; the results go without it");
                    run.at = run.steps.len();
                } else {
                    error!("benchmark sweep: a baseline {why}");
                    world.write_message(AppExit::error());
                    return;
                }
            }
        }
        Stage::Measure { start, asked, busy, loading } => {
            let busy = busy || gate.busy() > 0;
            let loading = loading || still_busy(world).is_some();
            if now - start >= WINDOW {
                world.resource_mut::<Runtime>().end_window(now);
                run.stage = Stage::Drain { end: now, asked, compiled: busy || gate.asked() != asked, loading };
            } else {
                run.stage = Stage::Measure { start, asked, busy, loading };
            }
        }
        Stage::Drain { end, asked, compiled, loading } => {
            // The main world's reading may be a frame or two old (pipeline_gate.rs): a compile
            // that began at the window's end shows only now.
            let compiled = compiled || gate.asked() != asked || gate.busy() > 0;
            if now - end < GPU_DRAIN {
                run.stage = Stage::Drain { end, asked, compiled, loading };
            } else {
                let (frames, gpu) = world.resource_mut::<Runtime>().take_window();
                let measurement = Measurement::from_window(&frames, &gpu);
                // Past the deadline nothing is measured again: the window is kept, marked.
                if sweep_report::measure_again(compiled || loading, run.remeasured) && now < run.deadline {
                    run.remeasured += 1;
                    let what = if compiled { "a pipeline compiled" } else { "the world loaded, faded or unloaded something" };
                    info!("benchmark sweep: {what} during the window of {}; measured again", run.step_name());
                    run.stage = Stage::settle(now);
                } else {
                    info!("benchmark sweep: {}: {}", run.step_name(), line(&measurement, compiled, loading));
                    run.results.push(Step { variant: run.step_variant(), measurement, remeasured: run.remeasured, compiled, loading });
                    run.next_step(world);
                }
            }
        }
    }
    if run.at >= run.steps.len() && !run.confirm_planned {
        run.plan_confirmation(now);
    }
    if run.at >= run.steps.len() {
        finish(world, run);
    } else {
        world.insert_resource(run);
    }
}

impl Stage {
    /// Settling, from `now`, the world's rest not yet seen.
    fn settle(now: Instant) -> Stage {
        Stage::Settle { since: now, rest: None }
    }
}

/// Whether a change has settled enough for its window: [`SETTLE_MIN`] since the change, the
/// world at rest ([`still_busy`]) for [`REST_HOLD`] with two render frames reported since it
/// came to rest (`held`: how long and how many; `None`: still busy), and no pipeline pending.
pub(crate) fn settled_for_window(since: Duration, held: Option<(Duration, u32)>, busy: u32) -> bool {
    since >= SETTLE_MIN && held.is_some_and(|(time, frames)| time >= REST_HOLD && frames >= SETTLE_FRAMES) && busy == 0
}

/// What in the world is still loading, fading or unloading, if anything; `None`: at rest.
/// The pipeline gate is read beside it. Each part is the module's own word for having
/// nothing under way:
/// - the loaded cells: the start's cells in (`Streamer::settled`, set once), no cell being
///   spawned, none fading (`Streamer::fades`: a cell drops its fade once fully drawn);
/// - the full-detail ring (`FullDetailRing::at_rest`): every ring cell drawn and staying,
///   none being read, spawned or despawned (a row put back to Off fades its cells out first);
/// - the distant LOD's generated chunks (`LodState::gen_pending`);
/// - the distant objects (`DistantState::at_rest`): every wanted cell drawn at rest, or,
///   off, every cell faded out and despawned. Their spawning (models prepared on the
///   workers, a millisecond a frame), fades and despawning in slices run for seconds after
///   the row changes, which `Streamer::settled` never covered [observed: 2026-12-04, the
///   12-cell variant and the grass variant after it on a cold disk].
fn still_busy(world: &World) -> Option<String> {
    let streamer = world.get_resource::<crate::world::Streamer>()?;
    if !streamer.settled || !streamer.spawning.is_empty() {
        return Some("loaded cells loading".into());
    }
    if !streamer.fades.is_empty() {
        return Some("loaded cells fading".into());
    }
    let centre = streamer.centre.filter(|_| streamer.interior.is_none());
    if world.get_resource::<crate::full_detail::FullDetailRing>().is_some_and(|ring| !ring.at_rest(centre, streamer.radius)) {
        return Some("the full-detail ring loading, fading or unloading".into());
    }
    if world.get_resource::<crate::lod::LodState>().is_some_and(|lod| lod.gen_pending() > 0) {
        return Some("the distant LOD generating".into());
    }
    // Their own word for what is under way, so a settle that times out says which part.
    if let Some(why) = world.get_resource::<crate::distant_objects::DistantState>().and_then(|d| d.busy_reason()) {
        return Some(format!("distant objects: {why}"));
    }
    None
}

/// Whether a settle has waited too long: [`SETTLE_TIMEOUT`] since the change, or once past
/// the deadline (`since_deadline`: the wait counted from the later of the change and the
/// deadline) [`LATE_SETTLE_TIMEOUT`].
pub(crate) fn settle_timed_out(since: Duration, since_deadline: Option<Duration>) -> bool {
    match since_deadline {
        Some(late) => late >= LATE_SETTLE_TIMEOUT,
        None => since >= SETTLE_TIMEOUT,
    }
}

/// The plan, from the rows as they stand after warm-up (the upscaler's status exists by then),
/// and the steps; the plan's left-out rows are the report's first not-measured entries.
fn start(world: &mut World) {
    let request = world.resource::<Request>().clone();
    let rows = sweep::describe(world);
    let plan = sweep::plan_rows(nvf_play::settings_layout::SECTIONS, &rows, request.mode, &request.rows);
    let steps = plan.steps();
    let not_measured = plan.skipped.iter().map(|s| NotMeasured { key: s.key.to_owned(), choice: s.choice.clone(), reason: s.reason.clone() }).collect();
    info!(
        "benchmark sweep: {} variants, {} baselines, {} rows or choices left out; each window {} s",
        plan.variants.len(),
        steps.iter().filter(|s| s.is_none()).count(),
        plan.skipped.len(),
        WINDOW.as_secs()
    );
    let deadline = world.resource::<Runtime>().launched() + DEADLINE;
    let run = SweepRun {
        upscaler_at_baseline: upscaler_drawn(world),
        deadline,
        settle_note: None,
        baseline_rows: crate::settings::benchmark_texts(world),
        main_steps: steps.len(),
        confirm_planned: false,
        confirming: Vec::new(),
        plan,
        rows,
        steps,
        at: 0,
        stage: Stage::Apply,
        remeasured: 0,
        results: Vec::new(),
        not_measured,
        began: Instant::now(),
    };
    world.insert_resource(run);
}

/// Set the step's rows, in order (the rows it needs first). A row that cannot be set, or a
/// row still greyed once the rows it needs are set, leaves the variant not measured.
fn apply(world: &mut World, run: &mut SweepRun, now: Instant) {
    let Some(v) = run.step_variant() else {
        run.stage = Stage::settle(now);
        return;
    };
    if now >= run.deadline {
        // Nothing of it is set yet; the variants left are listed, the last baseline measured.
        run.stop_at_deadline(world, now);
        return;
    }
    let changes = run.plan.variants[v].changes.clone();
    let checks_greyed = run.plan.variants[v].greyed_now.is_some();
    for (n, change) in changes.iter().enumerate() {
        let measured_row = n + 1 == changes.len();
        let result = if measured_row && checks_greyed {
            // Greyed at the baseline while a row it needs was not set: the game's answer now.
            greyed(world, change.key).map_or(Ok(()), |status| Err(format!("still greyed once the rows it needs are set: {status}")))
        } else {
            Ok(())
        }
        .and_then(|()| set_value(world, change.key, &change.value));
        if let Err(why) = result {
            restore(world, &run.rows, &changes[..n]);
            if !run.confirming_now() {
                run.not_measured.push(NotMeasured { key: run.plan.variants[v].row().key.to_owned(), choice: Some(run.plan.variants[v].row().text.clone()), reason: why.clone() });
            }
            info!("benchmark sweep: {} not measured: {why}", run.step_name());
            run.at += 1;
            return;
        }
    }
    run.stage = Stage::settle(now);
}

impl SweepRun {
    fn step_variant(&self) -> Option<usize> {
        self.steps.get(self.at).copied().flatten()
    }

    /// The step is the last baseline.
    fn at_last(&self) -> bool {
        self.at + 1 >= self.steps.len()
    }

    /// The deadline has passed: the step's rows go back (a variant still settling), this and
    /// every variant left are listed as not measured, and the last baseline follows.
    fn stop_at_deadline(&mut self, world: &mut World, now: Instant) {
        if let (Some(v), Stage::Settle { .. }) = (self.step_variant(), self.stage) {
            let changes = self.plan.variants[v].changes.clone();
            restore(world, &self.rows, &changes);
        }
        let last = self.steps.len() - 1;
        let left: Vec<usize> = self.steps[self.at..last].iter().flatten().copied().collect();
        // Variants of the main pass are not measured; a confirmation left keeps its first
        // window, and its row says it is not confirmed (sweep_report.rs).
        let main_left: Vec<usize> = self.steps[self.at.min(self.main_steps)..last.min(self.main_steps)].iter().flatten().copied().collect();
        for v in &main_left {
            let row = self.plan.variants[*v].row();
            self.not_measured.push(NotMeasured { key: row.key.to_owned(), choice: Some(row.text.clone()), reason: CEILING_REASON.into() });
        }
        info!("benchmark sweep: {CEILING_REASON}; {} variants left", left.len());
        self.remeasured = 0;
        self.at = last;
        self.stage = Stage::settle(now);
    }

    /// The step measures a variant again, to confirm it.
    fn confirming_now(&self) -> bool {
        self.at >= self.main_steps
    }

    /// At the end of the main pass, before the deadline: each variant whose one window reads
    /// real in some time is measured once more (sweep_report.rs `to_confirm`), four at a
    /// time with a baseline after each four, as the main pass goes [design, #5229: a single
    /// window of CPU-bound frames read real in one run and not the next].
    fn plan_confirmation(&mut self, now: Instant) {
        self.confirm_planned = true;
        if now >= self.deadline {
            return;
        }
        let again = sweep_report::to_confirm(&self.plan.variant_infos(), &self.results);
        if again.is_empty() {
            info!("benchmark sweep: no variant read real; nothing to confirm");
            return;
        }
        let names: Vec<String> = again.iter().map(|v| format!("{} = {}", self.plan.variants[*v].row().key, self.plan.variants[*v].row().text)).collect();
        info!("benchmark sweep: measuring {} variants again to confirm them: {}", again.len(), names.join(", "));
        self.main_steps = self.steps.len();
        for group in again.chunks(BASELINE_EVERY) {
            self.steps.extend(group.iter().map(|&v| Some(v)));
            self.steps.push(None);
        }
        self.confirming = again;
        self.stage = Stage::Apply;
    }

    /// The step as the log names it.
    fn step_name(&self) -> String {
        match self.step_variant() {
            None => format!("baseline {}", self.steps[..=self.at.min(self.steps.len() - 1)].iter().filter(|s| s.is_none()).count()),
            Some(v) => {
                let variant = &self.plan.variants[v];
                let row = variant.row();
                let mut name = format!("variant {} ({} = {}", v + 1, row.key, row.text);
                for c in &variant.changes[..variant.changes.len() - 1] {
                    name.push_str(&format!(", with {} = {}", c.key, c.text));
                }
                name.push(')');
                if self.confirming_now() {
                    name.push_str(" again");
                }
                name
            }
        }
    }

    /// The step's variant is not measured, for `why`: its rows go back and the next step
    /// follows.
    fn skip_step(&mut self, world: &mut World, why: String) {
        info!("benchmark sweep: {} not measured: {why}", self.step_name());
        if let (Some(v), false) = (self.step_variant(), self.confirming_now()) {
            let row = self.plan.variants[v].row();
            self.not_measured.push(NotMeasured { key: row.key.to_owned(), choice: Some(row.text.clone()), reason: why });
        }
        self.next_step(world);
    }

    /// Put the step's rows back and go on.
    fn next_step(&mut self, world: &mut World) {
        if let Some(v) = self.step_variant() {
            let changes = self.plan.variants[v].changes.clone();
            restore(world, &self.rows, &changes);
        }
        self.remeasured = 0;
        self.at += 1;
        self.stage = Stage::Apply;
    }
}

/// Put `changes`' rows back to their baseline values, the last set first (a row before the
/// rows it needs, while they still hold).
fn restore(world: &mut World, rows: &[Row], changes: &[sweep::Change]) {
    for change in changes.iter().rev() {
        let Some(row) = rows.iter().find(|r| r.key == change.key) else { continue };
        if let Err(why) = set_value(world, row.key, &row.baseline) {
            warn!("benchmark sweep: {} could not be put back to {}: {why}", row.key, change.baseline);
        }
    }
}

/// Why row `key` is greyed now (`Settings::disabled_status`), if it is.
fn greyed(world: &World, key: &str) -> Option<&'static str> {
    let settings = world.resource::<Settings>();
    settings.disabled_status(world, settings.index(key)?)
}

/// Set row `key` to `value` as a change on the page would (`nvf_play::settings`'s `flip`,
/// `pick`, `set_slider`: logged `settings: <key> <value>`; the INI is not written, for the
/// run has none). Nothing is done when it already holds the value.
fn set_value(world: &mut World, key: &str, value: &Value) -> Result<(), String> {
    let settings = world.resource::<Settings>();
    let i = settings.index(key).ok_or_else(|| sweep::NOT_REGISTERED.to_owned())?;
    if let Some(status) = settings.disabled_status(world, i) {
        return Err(format!("greyed: {status}"));
    }
    let setting = settings.list()[i];
    let list = settings.choices(i);
    match value {
        Value::Switch(on) => {
            if (setting.get)(world) != *on {
                nvf_play::settings::flip(world, i).ok_or("not taken")?;
            }
        }
        Value::Choice(name) => {
            let list = list.ok_or("not a list")?;
            if (list.chosen)(world) != *name && !nvf_play::settings::pick(world, i, name) {
                let why = world.resource::<Settings>().choice_unavailable(world, i, name);
                return Err(why.unwrap_or_else(|| "not taken".into()));
            }
        }
        Value::Part(v) => {
            nvf_play::settings::set_slider(world, i, *v).ok_or("not taken")?;
        }
    }
    Ok(())
}

/// What the upscaler does not draw of the request now, as `UpscalerStatus::describe` says it;
/// `None` while the request draws: a choice that cannot draw here (FSR without its support,
/// review point 3) or DLSS until a restart (review point 4).
fn upscaler_drawn(world: &World) -> Option<String> {
    let requested = world.get_resource::<crate::graphics::Graphics>()?.upscaler;
    let status = world.get_resource::<crate::upscaler::UpscalerStatus>()?;
    (status.effective() != requested || status.restart_pending()).then(|| status.describe(requested))
}

/// Why a variant is not measured for its upscaler: what it does not draw (`now`, from
/// [`upscaler_drawn`]) differs from the baseline's. A request the baseline could not draw
/// either, unchanged, is no reason (a stored DLSS on a card without it): the variant measures
/// the row it changes. The plan leaves such choices out already (sweep.rs `upscaler_reach`);
/// this catches what the plan could not see.
pub(crate) fn upscaler_skip(now: Option<String>, at_baseline: Option<&str>) -> Option<String> {
    match (now, at_baseline) {
        (Some(now), Some(before)) if now == before => None,
        (Some(now), _) => Some(format!("the upscaler asked for does not draw: {now}")),
        (None, _) => None,
    }
}

/// A measurement's log line.
fn line(m: &Measurement, compiled: bool, loading: bool) -> String {
    let opt = |v: Option<f64>| v.map_or_else(|| "-".to_owned(), |v| format!("{v:.2}"));
    format!(
        "frame {:.2} ms, GPU {} ms, main thread {} ms, render thread {} ms over {} frames{}",
        m.frame_ms,
        opt(m.gpu_ms),
        opt(m.main_thread_ms),
        opt(m.render_thread_ms),
        m.frames,
        match (compiled, loading) {
            (true, _) => " (a pipeline still compiled)",
            (false, true) => " (the world still loaded something)",
            _ => "",
        }
    )
}

/// The sweep is over: its results to the job's report file, then the process ends.
fn finish(world: &mut World, run: SweepRun) {
    let request = world.resource::<Request>().clone();
    let runtime = world.resource::<Runtime>();
    let (scene, preset, path) = runtime.sweep_target();
    let machine = runtime.conditions().map_or_else(Machine::default, |c| Machine {
        cpu: c.cpu.clone(),
        adapter: c.adapter.clone(),
        backend: c.backend.clone(),
        driver: c.driver.clone(),
        width_px: c.width_px,
        height_px: c.height_px,
    });
    // The performance overlay as `--benchmark-overlay` set it, drawn in every window.
    let overlay = runtime.conditions().is_some_and(|c| c.overlay);
    let measured = run.results.iter().filter_map(|s| s.variant).collect::<std::collections::BTreeSet<_>>().len();
    let again = run.confirming.len();
    let elapsed = run.began.elapsed();
    let raw = Raw {
        mode: request.mode.name().to_owned(),
        baseline_source: request.baseline.id().to_owned(),
        scene: scene.to_owned(),
        preset: preset.to_owned(),
        machine,
        baseline_rows: run.baseline_rows,
        variants: run.plan.variant_infos(),
        steps: run.results,
        not_measured: run.not_measured,
        headings: run.plan.headings.iter().map(|(h, why)| ((*h).to_owned(), why.clone())).collect(),
        window_s: WINDOW.as_secs_f64(),
        elapsed_s: elapsed.as_secs_f64(),
        overlay,
        confirming: run.confirming,
    };
    let path = path.to_owned();
    info!(
        "benchmark sweep: done: {measured} of {} variants measured in {:.0} s, {again} sent to be confirmed",
        run.plan.variants.len(),
        elapsed.as_secs_f64()
    );
    let result = super::report::write_json(&path, &Some(raw));
    world.resource_mut::<Runtime>().finish();
    world.write_message(super::exit_status(result));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_measured_once_the_gate_and_the_clock_agree() {
        let s = Duration::from_millis;
        assert!(!settled_for_window(s(500), Some((s(500), 10)), 0), "too soon after the change");
        assert!(!settled_for_window(s(5000), None, 0), "the world still loading (distant objects spawning, a ring cell fading)");
        assert!(!settled_for_window(s(5000), Some((s(200), 10)), 0), "at rest too briefly: what loaded last may still ask for pipelines");
        assert!(!settled_for_window(s(1500), Some((s(600), 1)), 0), "the gate has not reported twice since the rest began");
        assert!(!settled_for_window(s(1500), Some((s(600), 5)), 3), "pipelines still compiling");
        assert!(settled_for_window(s(1000), Some((s(500), 2)), 0));
    }

    #[test]
    fn the_run_ends_within_its_ceiling_and_before_the_driver_gives_up() {
        // After the deadline: at most a window under way, then the last baseline at the late
        // settle limit; then the results are written.
        assert_eq!(AFTER_DEADLINE, Duration::from_secs(17));
        assert_eq!(DEADLINE, Duration::from_secs(570), "9 min 30 s, as the docs say");
        assert!(DEADLINE + AFTER_DEADLINE + Duration::from_secs(10) <= CEILING, "time left to write the results");
        // The driver kills the process at its scene deadline, losing the results.
        assert!(CEILING < super::super::deadline(1));
        // Settles: the usual limit before the deadline, the short one counted from it after.
        let s = Duration::from_secs;
        assert!(!settle_timed_out(s(59), None) && settle_timed_out(s(60), None));
        assert!(!settle_timed_out(s(59), Some(s(9))), "a late settle that began before the deadline waits from the deadline");
        assert!(settle_timed_out(s(12), Some(s(10))));
    }

    #[test]
    fn an_unchanged_upscaler_that_does_not_draw_skips_nothing() {
        let stored = "DLSS Quality asked for, Off draws (dlss-unsupported)";
        // A stored request this card cannot draw: every variant that leaves it measures.
        assert_eq!(upscaler_skip(Some(stored.to_owned()), Some(stored)), None);
        // A variant that asks for another it cannot draw: not measured, said why.
        let other = "FSR 3.1 Quality asked for, Off draws (fsr-unsupported)";
        assert_eq!(upscaler_skip(Some(other.to_owned()), Some(stored)).as_deref(), Some(format!("the upscaler asked for does not draw: {other}").as_str()));
        assert_eq!(upscaler_skip(Some(other.to_owned()), None).as_deref(), Some(format!("the upscaler asked for does not draw: {other}").as_str()));
        // One that draws (the upscaler off, say): measured.
        assert_eq!(upscaler_skip(None, Some(stored)), None);
        assert_eq!(upscaler_skip(None, None), None);
    }
}
