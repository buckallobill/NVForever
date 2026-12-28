//! Car collision stays in the original solver. Only its role changes.
//! The directory belongs to the main state. While a door previews a retained
//! solver the box lives in StagedPhys instead, never in both places.
use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

/// Five remote players and one handoff. Reserve the last slot for departure.
pub(crate) const MAX_AWAY_WORLDS: usize = 6;
const IDLE_SECONDS: f64 = 3.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) struct Instance(u64);

impl Instance {
    pub(super) fn fresh() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// Mod shapes whose owners write to the player's world: props a mod built and the target
/// boxes of cars and rigs, then what the world builder made and the ridden bikes.
const MOD_SHAPES: [std::ops::Range<u32>; 2] = [0x7E80_0000..0x7EB0_0000, 0xFE7F_E000..0xFE7F_FC00];
/// The hit shapes on a rig's joints, made again every frame.
const RIG_PROXIES: std::ops::Range<u32> = 0xFE7F_FC00..0xFE80_0000;

/// Cancel a solver's requests and free it on a thread of its own, never on a frame.
/// Without a thread it is freed here.
pub(super) fn free(mut p: Box<PhysState>) {
    p.loader.clear();
    let _ = std::thread::Builder::new().name("nvf-phys-release".into()).spawn(move || drop(p));
}

pub(super) struct Lease {
    pub(super) anchors: Vec<[f32; 3]>,
    last: [f32; 3],
    idle: f64,
    since: Instant,
    steps: u64,
    seconds: f64,
}

impl Lease {
    fn new(at: [f32; 3]) -> Self {
        Self { anchors: Vec::new(), last: at, idle: 0., since: Instant::now(), steps: 0, seconds: 0. }
    }

    fn expired(&mut self, elapsed: f64) -> bool {
        if self.anchors.is_empty() { self.idle += elapsed; } else { self.idle = 0.; }
        self.idle >= IDLE_SECONDS
    }
}

impl PhysState {
    /// `left` is the place the player just left. Its rig shapes come back with the next frame.
    pub(super) fn take_over_mod_shapes(&mut self, left: &mut PhysState) {
        self.world.take_over_gravity(&left.world);
        for p in [&mut *self, &mut *left] {
            p.world.sync_rig_colliders([]);
            p.world.sync_local_rig_colliders([]);
        }
        for ids in MOD_SHAPES {
            self.world.take_over_refs(&mut left.world, ids, true);
        }
        self.world.take_over_refs(&mut left.world, RIG_PROXIES, false);
    }

    pub(super) fn take_exterior(&mut self, to: Location) -> Option<Box<Self>> {
        if to.interior.is_some() { return None; }
        self.away.remove(&to.world)
    }

    /// A generation belongs to the solver, irrespective of promotion or staging.
    pub(crate) fn owner_mut<'a>(&'a mut self, staged: Option<&'a mut StagedPhys>, id: Instance) -> Option<&'a mut Self> {
        if self.instance == id { return Some(self); }
        self.away.values_mut().map(Box::as_mut)
            .chain(staged.and_then(|s| s.0.as_deref_mut()))
            .find(|p| p.instance == id)
    }

    pub(crate) fn other_worlds<'a>(&'a mut self, staged: Option<&'a mut StagedPhys>) -> impl Iterator<Item = &'a mut Self> {
        self.away.values_mut().map(Box::as_mut)
            .chain(staged.and_then(|s| s.0.as_deref_mut()).filter(|p| p.cars.is_some()))
    }

    pub(crate) fn cars_active(&self) -> bool {
        self.cars.as_ref().is_some_and(|c| !c.anchors.is_empty())
    }

    /// A restored game cannot inherit pending cell deliveries or dynamic clutter.
    pub(crate) fn discard_cars(&mut self, staged: Option<&mut StagedPhys>) {
        self.car_pin = false;
        self.away_tick = None;
        self.car_arrivals.clear();
        for (_, mut p) in std::mem::take(&mut self.away) {
            p.finish_lease("restore");
            free(p);
        }
        if let Some(stage) = staged {
            if stage.0.as_ref().is_some_and(|s| s.cars.is_some()) {
                if let Some(mut p) = stage.0.take() {
                    p.finish_lease("restore");
                    free(p);
                }
            }
        }
    }

    /// Clear last frame's requests before the bridge renews the occupied places.
    pub(crate) fn begin_cars(&mut self, staged: Option<&mut StagedPhys>) {
        self.car_arrivals.clear();
        self.car_pin = false;
        for p in self.other_worlds(staged) {
            if let Some(c) = &mut p.cars { c.anchors.clear(); }
        }
    }

    /// Request collision at an authoritative pose, including before a body exists.
    /// A failed reservation never steals an occupied place.
    pub(crate) fn pin_car(&mut self, staged: Option<&mut StagedPhys>, d: &PlayData, world: u32, at: [f32; 3]) -> Option<Instance> {
        let to = Location { world, interior: None };
        if same_place(self.location(), to) {
            // A quick sequence of arrivals can leave every spare slot cooling.
            // Only shed a place which already finished its last occupied tick.
            if self.away.len() + usize::from(staged.as_ref().is_some_and(|s|
                s.0.as_ref().is_some_and(|p| p.cars.is_some()))) >= MAX_AWAY_WORLDS {
                let idle = self.away.iter().find_map(|(&w, p)|
                    p.cars.as_ref().is_some_and(|c| c.idle > 0. && c.anchors.is_empty()).then_some(w))?;
                let mut p = self.away.remove(&idle)?;
                p.finish_lease("capacity");
                free(p);
            }
            self.car_pin = true;
            return Some(self.instance);
        }
        let preview = staged.and_then(|s| s.0.as_deref_mut());
        let used = self.away.len() + usize::from(preview.as_ref().is_some_and(|p| p.cars.is_some()));
        let p = if let Some(p) = preview.filter(|p| same_place(p.location(), to)) {
            if p.cars.is_none() && used >= MAX_AWAY_WORLDS - 1 { return None; }
            p
        } else {
            if !self.away.contains_key(&world) {
                if used >= MAX_AWAY_WORLDS - 1 { return None; }
                let new = self.staged_like(d, to);
                self.away.insert(world, Box::new(new));
            }
            self.away.get_mut(&world)?.as_mut()
        };
        let c = p.cars.get_or_insert_with(|| Box::new(Lease::new(at)));
        c.last = at;
        c.anchors.push(at);
        Some(p.instance)
    }

    pub(super) fn start_lease(&mut self) {
        if std::mem::take(&mut self.car_pin) && self.space == Space::Exterior {
            let anchors = self.world.driven_vehicle_anchors();
            let mut c = Lease::new(anchors.first().copied().unwrap_or_default());
            c.anchors = anchors;
            self.cars = Some(Box::new(c));
        }
    }

    fn log_car_cost(&self, reason: &str) {
        let Some(c) = self.cars.as_ref() else { return };
        let (bodies, payload) = self.world.collision_payload();
        let bytes = payload + std::mem::size_of_val(self) + std::mem::size_of::<Lease>()
            + c.anchors.capacity() * std::mem::size_of::<[f32; 3]>()
            + self.cells.values().map(|v| std::mem::size_of::<LoadedCell>() + v.refs.capacity() * 4).sum::<usize>();
        info!("physics: away {:08X} {:?} {reason} cells={} bodies={bodies} pending={} payload_lower_bound_bytes={bytes} steps={} step_total_ms={:.3} mean_us={:.1}",
            self.worldspace, self.instance, self.cells.len(), self.loader.pending().count(), c.steps,
            c.seconds * 1000., c.seconds * 1e6 / c.steps.max(1) as f64);
    }

    pub(super) fn finish_lease(&mut self, reason: &str) {
        if self.cars.is_some() {
            self.log_car_cost(reason);
            self.world.fence_vehicle_stream(|_, _| true);
            self.cars = None;
        }
    }

    pub(crate) fn travel_cars(&mut self, d: &PlayData, to: Location, feet: [f32; 3]) -> bool {
        if same_place(self.location(), to) { return false; }
        let next = self.take_exterior(to);
        if next.is_none() && !self.car_pin { return false; }
        let mut next = next.unwrap_or_else(|| Box::new(self.staged_like(d, to)));
        let serial = self.travel_serial;
        self.exchange(&mut next, feet);
        self.travel_serial = serial;
        if next.cars.is_some() {
            self.away.insert(next.worldspace, next);
        } else {
            free(next);
        }
        true
    }

    pub(super) fn stream_cars(&mut self, staged: &mut StagedPhys, preview: Option<[f32; 3]>, ctx: &LoadCtx) {
        self.away_tick = Some(self.world.steps());
        let count = self.away.len() + usize::from(staged.0.as_ref().is_some_and(|p| p.cars.is_some()));
        let turn = self.away_turn % count;
        self.away_turn = self.away_turn.wrapping_add(1);
        let stage_id = staged.0.as_ref().map(|p| p.instance);
        for (i, p) in self.other_worlds(Some(staged)).enumerate() {
            let Some(c) = &p.cars else { continue };
            let arrival = preview.filter(|_| Some(p.instance) == stage_id);
            let at = arrival.unwrap_or(c.last);
            p.staged_at = arrival;
            p.stream_cells(ctx, at, if i == turn { CELLS_PER_FRAME } else { 0 }, false);
            p.world.update_queries();
        }
    }

    /// Measured around the real player step, including its early returns and
    /// deferred join. No independent accumulator and no elapsed-time catch-up.
    pub(super) fn finish_car_steps(&mut self, staged: Option<&mut StagedPhys>, d: &PlayData, sim: &mut SimState) {
        let Some(before) = self.away_tick.take() else { return };
        let n = self.world.steps().saturating_sub(before);
        let params = self.world.params;
        let clock = self.stepper;
        for p in self.other_worlds(staged) {
            if p.world.params.dt != params.dt { p.world.set_step(params.dt); }
            p.world.params.max_substeps = params.max_substeps;
            p.stepper = clock;
            if p.cars.is_none() { continue; }
            if n != 0 {
                let start = Instant::now();
                for _ in 0..n {
                    let cells = &p.cells;
                    p.world.fence_vehicle_stream(|at, margin| {
                        if !margin.is_finite() || margin > CELL_SIZE { return false; }
                        let (x0, y0) = cell_of(at[0] - margin, at[1] - margin);
                        let (x1, y1) = cell_of(at[0] + margin, at[1] + margin);
                        (x0..=x1).all(|x| (y0..=y1).all(|y| cells.contains_key(&PhysCell::Exterior(x, y))))
                    });
                    if !p.npcs.is_empty() { move_staged_characters(p); }
                    p.world.step();
                }
                let Some(c) = &mut p.cars else { continue };
                c.seconds += start.elapsed().as_secs_f64();
                c.steps += n;
                // People and clutter seen through an open door keep moving, as in `step_staged`.
                if !p.npcs.is_empty() { p.update_drawn_sinks(); }
                p.moved_now = if p.placed_dynamic.is_empty() { Vec::new() } else { p.settle_placed(&mut sim.world) };
                if p.staged_at.is_some() { p.update_between(); }
                if !p.created.is_empty() { p.settle_created(d.index, p.worldspace, &mut sim.world); }
            }
            let Some(c) = &mut p.cars else { continue };
            if c.expired(n as f64 * f64::from(params.dt)) {
                p.finish_lease("release");
            } else {
                p.report_minute();
            }
        }
        let done: Vec<u32> = self.away.iter().filter(|(_, p)| p.cars.is_none()).map(|(&w, _)| w).collect();
        for w in done {
            if let Some(p) = self.away.remove(&w) { free(p); }
        }
    }

    fn report_minute(&mut self) {
        if self.cars.as_ref().is_some_and(|c| c.since.elapsed().as_secs() >= 60) {
            self.log_car_cost("minute");
            if let Some(c) = &mut self.cars {
                c.since = Instant::now();
                c.steps = 0;
                c.seconds = 0.;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn away_cost_counts_live_payload_and_rolls_the_window_once() {
        let mut p = PhysState::default();
        let mut c = Lease::new([0.; 3]);
        c.since = Instant::now() - std::time::Duration::from_secs(61);
        c.steps = 17;
        p.cars = Some(Box::new(c));
        let (n, bytes) = p.world.collision_payload();
        assert!(p.world.add_static_box(42, [0.; 3], [10.; 3]));
        let (more, total) = p.world.collision_payload();
        assert!(more > n && total > bytes);
        p.report_minute();
        let c = p.cars.as_mut().unwrap();
        assert_eq!(c.steps, 0);
        c.steps = 1;
        p.report_minute();
        assert_eq!(p.cars.as_ref().unwrap().steps, 1);
        p.finish_lease("release");
        assert!(p.cars.is_none());
    }

    #[test]
    fn away_no_mod_shape_stays_behind_and_a_scripts_gravity_goes_along() {
        let (mut here, mut there) = (PhysState::default(), PhysState::default());
        let bike = 0xFE7F_F003;
        let tri = ([[0., 0., 0.], [50., 0., 0.], [0., 50., 0.]], [[0, 1, 2]]);
        for p in [&mut here, &mut there] {
            assert!(p.world.add_static_box(0x0010_0000, [0.; 3], [10.; 3]));
        }
        assert!(here.world.add_kinematic_box(bike, [0.; 3], [10.; 3]));
        assert!(here.world.add_query_trimesh(0x7E90_0004, &tri.0, &tri.1));
        assert!(here.world.add_static_trimesh(0xFE7F_FC02, &tri.0, &tri.1));
        assert!(here.world.set_rig_box(0x7EA0_0001, [90.; 3], 0., [0.; 3], [10.; 3]));
        here.world.set_script_gravity([0., 0., -50.]);
        let first = here.instance;
        // Out and back again.
        for _ in 0..2 {
            here.exchange(&mut there, [0.; 3]);
            assert_eq!(there.world.ref_ids().collect::<Vec<_>>(), [0x0010_0000]);
            assert_eq!(here.world.ref_ids().count(), 5);
            assert!(here.world.ref_object_keyframed(bike, 0));
            assert!((here.world.script_gravity()[2] + 50.).abs() < 0.01);
        }
        assert_eq!(here.instance, first);
    }
}
