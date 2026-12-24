//! NVForever (#9254): where the main and the render thread are, and which of the calls that
//! can hold a frame up are under way, for the stall watch (nvforever `stall_watch.rs`), which
//! reads them from a thread of its own when no frame has been drawn for a while. Tested there:
//! this crate's own tests are not run.
//!
//! A [`Stage`] is one store, a set of [`Sets`] two atomic ors, a [`Spot`] two atomic additions; nothing is read, timed or
//! kept while frames come. The names are fixed texts, so nothing of the player's is in them.

use alloc::{vec, vec::Vec};
use core::sync::atomic::{AtomicU16, AtomicU32, AtomicU8, Ordering::Relaxed};

/// A call that can take long, and how many threads are in it now.
pub struct Spot {
    name: &'static str,
    inside: AtomicU32,
}

impl Spot {
    pub const fn new(name: &'static str) -> Self {
        Self { name, inside: AtomicU32::new(0) }
    }

    /// In it until the guard is dropped, by a panic too.
    #[must_use]
    pub fn enter(&'static self) -> Inside {
        self.inside.fetch_add(1, Relaxed);
        Inside(self)
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    pub fn inside(&self) -> u32 {
        self.inside.load(Relaxed)
    }
}

/// See [`Spot::enter`].
pub struct Inside(&'static Spot);

impl Drop for Inside {
    fn drop(&mut self) {
        self.0.inside.fetch_sub(1, Relaxed);
    }
}

/// The part of its frame a thread entered last, one of `names`.
pub struct Stage {
    names: &'static [&'static str],
    at: AtomicU8,
}

impl Stage {
    pub const fn new(names: &'static [&'static str]) -> Self {
        Self { names, at: AtomicU8::new(0) }
    }

    pub fn set(&self, at: u8) {
        self.at.store(at, Relaxed);
    }

    pub fn names(&self) -> &'static [&'static str] {
        self.names
    }

    pub fn name(&self) -> &'static str {
        self.names.get(usize::from(self.at.load(Relaxed))).copied().unwrap_or("?")
    }
}

/// The main thread's stages, in a frame's order ([`MAIN`]).
pub mod main_stage {
    pub const START: u8 = 0;
    pub const FIRST: u8 = 1;
    pub const PRE_UPDATE: u8 = 2;
    pub const FIXED: u8 = 3;
    pub const UPDATE: u8 = 4;
    pub const SPAWN_SCENE: u8 = 5;
    pub const POST_UPDATE: u8 = 6;
    pub const LAST: u8 = 7;
    pub const RENDER_WAIT: u8 = 8;
    pub const EXTRACT: u8 = 9;
    pub const EVENTS: u8 = 10;
}

/// Which sets of the render thread's schedule are open: begun, and not seen to end. The sets
/// are ordered only where two systems touch the same data (`chain_weak`), so several are open
/// at once, and which of them holds the frame up is not known from this: a system of a later
/// set can run while an earlier set waits for it (an exclusive system waits for every running
/// one). An end is seen by a system after the set, which nothing waits for and which can come
/// late for the same reason.
pub struct Sets {
    names: &'static [&'static str],
    begun: AtomicU16,
    ended: AtomicU16,
}

/// The bit of `ended` that says no frame is being rendered.
const IDLE: u16 = 1 << 15;

impl Sets {
    /// At most 15 names, in the schedule's order.
    pub const fn new(names: &'static [&'static str]) -> Self {
        Self { names, begun: AtomicU16::new(0), ended: AtomicU16::new(IDLE) }
    }

    pub fn begin_frame(&self) {
        self.begun.store(0, Relaxed);
        self.ended.store(0, Relaxed);
    }

    pub fn end_frame(&self) {
        self.ended.store(IDLE, Relaxed);
    }

    pub fn begin(&self, set: u8) {
        self.begun.fetch_or(1 << set, Relaxed);
    }

    pub fn end(&self, set: u8) {
        self.ended.fetch_or(1 << set, Relaxed);
    }

    pub fn names(&self) -> &'static [&'static str] {
        self.names
    }

    /// The sets open now, or why there is none.
    pub fn open(&self) -> Vec<&'static str> {
        let (begun, ended) = (self.begun.load(Relaxed), self.ended.load(Relaxed));
        if ended & IDLE != 0 {
            return vec!["none, waiting for the main thread"];
        }
        let open: Vec<_> = self.names.iter().enumerate().filter(|(i, _)| begun & !ended & (1 << i) != 0).map(|(_, name)| *name).collect();
        if open.is_empty() { vec!["none"] } else { open }
    }
}

pub static MAIN: Stage = Stage::new(&[
    "the start",
    "First",
    "PreUpdate",
    "the fixed steps",
    "Update",
    "SpawnScene",
    "PostUpdate",
    "Last",
    "waiting for the render thread",
    "extract",
    "the window's events",
]);

/// The sets of `RenderSystems` that are marked, in order (nvforever `stall_watch.rs` adds the
/// marks): the names say what they do.
pub static RENDER: Sets = Sets::new(&["ExtractCommands", "PrepareAssets", "CreateViews", "Specialize", "PrepareViews", "Queue", "PhaseSort", "Prepare", "Render", "Cleanup"]);

/// The render graph recorded and submitted (`render_system`, which runs alone).
pub static DRAWING: Spot = Spot::new("recording the frame");
/// The render thread waits for a pipeline (`PipelineCache::block_on_render_pipeline`).
pub static PIPELINE_WAIT: Spot = Spot::new("a frame held for a pipeline");
/// Pipelines asked for and not ready, those being compiled among them.
pub static PIPELINES_ASKED: Spot = Spot::new("pipelines not ready");
pub static PIPELINES_COMPILING: Spot = Spot::new("pipelines compiling");
pub static ACQUIRE: Spot = Spot::new("taking the window's next image");
pub static PRESENT: Spot = Spot::new("presenting");
pub static SUBMIT: Spot = Spot::new("submitting to the GPU");
/// A screenshot's pixels on their way back from the GPU.
pub static SCREENSHOT: Spot = Spot::new("screenshot readback");

/// The spots of this crate.
pub static SPOTS: [&Spot; 8] = [&DRAWING, &PIPELINE_WAIT, &PIPELINES_ASKED, &PIPELINES_COMPILING, &ACQUIRE, &PRESENT, &SUBMIT, &SCREENSHOT];
