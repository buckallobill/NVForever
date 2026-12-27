//! `NVF_HEAP_WATCH=<seconds>`: that long after the start, begin to follow what the engine
//! allocates, and every five minutes log what is still held and where it was made, so one long
//! run names what grows. Off unless asked for; Windows only.
//!
//! The allocator (crash.rs) tells of every allocation. All of them are counted; the places are
//! kept for one in [`SAMPLE`], picked by address so that a free needs no search for the others,
//! and for every one of [`BIG`] bytes or more. A place is written as its return addresses inside
//! the exe; `tools/heap_watch.py` turns them into names with the build's PDB. What the drivers,
//! Windows and the mods' own wasm memory hold is not here: it is the private memory's growth
//! that the heap's does not explain.

use std::alloc::Layout;
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use bevy::prelude::*;

/// One allocation in this many has its place kept.
const SAMPLE: usize = 16;
/// Allocations of at least this many bytes all have their place kept.
const BIG: usize = 64 * 1024;
/// Return addresses kept of a place.
const FRAMES: usize = 28;
/// How often what is held is logged.
const EVERY: Duration = Duration::from_secs(5 * 60);
/// Places named in one report.
const PLACES: usize = 25;
/// Stands for return addresses outside the exe (a mod's compiled code, a system library).
const OUTSIDE: u32 = u32::MAX;

/// A place's return addresses as offsets into the exe, innermost first; 0 past the last.
type Place = [u32; FRAMES];

static ON: AtomicBool = AtomicBool::new(false);
static HELD_BYTES: AtomicI64 = AtomicI64::new(0);
static HELD_COUNT: AtomicI64 = AtomicI64::new(0);
static WATCH: Mutex<Option<Watch>> = Mutex::new(None);

thread_local! {
    /// This thread is inside the watch: its own allocations are not followed.
    static INSIDE: Cell<bool> = const { Cell::new(false) };
}

/// A sampled allocation still held.
struct Block {
    place: usize,
    size: usize,
    /// The report it was made after.
    round: u32,
}

#[derive(Default)]
struct Totals {
    /// Held at the last report.
    before: usize,
}

#[derive(Default)]
struct Watch {
    blocks: HashMap<usize, Block>,
    places: HashMap<Place, usize>,
    totals: Vec<Totals>,
    round: u32,
}

/// What a report says of one place. Bytes and counts are scaled up from the sample.
#[derive(Debug, PartialEq)]
struct Line {
    /// Held now and already held at the last report.
    old_bytes: usize,
    old_count: usize,
    /// Everything held now, against the last report.
    grown: i64,
    place: Place,
}

/// How many allocations one with this address and size stands for; `None`: not kept.
fn stands_for(at: usize, size: usize) -> Option<usize> {
    if size >= BIG {
        return Some(1);
    }
    // Fibonacci hashing: the low bits of an address are its alignment.
    let mixed = ((at as u64) >> 4).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    ((mixed >> 32) as usize).is_multiple_of(SAMPLE).then_some(SAMPLE)
}

impl Watch {
    fn made(&mut self, at: usize, size: usize, place: Place) {
        let next = self.places.len();
        let place = *self.places.entry(place).or_insert(next);
        if place == next {
            self.totals.push(Totals::default());
        }
        self.blocks.insert(at, Block { place, size, round: self.round });
    }

    fn freed(&mut self, at: usize) {
        self.blocks.remove(&at);
    }

    /// The places holding the most from before the last report, the most first, and close the
    /// round.
    fn report(&mut self) -> Vec<Line> {
        let mut now = vec![(0usize, 0usize, 0usize); self.totals.len()];
        for block in self.blocks.values() {
            let weight = if block.size >= BIG { 1 } else { SAMPLE };
            let sum = &mut now[block.place];
            sum.0 += block.size * weight;
            if block.round < self.round {
                sum.1 += block.size * weight;
                sum.2 += weight;
            }
        }
        let mut lines: Vec<Line> = self
            .places
            .iter()
            .filter(|(_, i)| now[**i].1 > 0)
            .map(|(place, i)| Line {
                old_bytes: now[*i].1,
                old_count: now[*i].2,
                grown: now[*i].0 as i64 - self.totals[*i].before as i64,
                place: *place,
            })
            .collect();
        lines.sort_by(|a, b| b.old_bytes.cmp(&a.old_bytes).then(a.place.cmp(&b.place)));
        lines.truncate(PLACES);
        for (total, sum) in self.totals.iter_mut().zip(now) {
            total.before = sum.0;
        }
        self.round += 1;
        lines
    }
}

/// Run `f` on the watch, unless this thread is in it already.
fn with_watch<R>(f: impl FnOnce(&mut Watch) -> R) -> Option<R> {
    INSIDE
        .try_with(|inside| {
            if inside.replace(true) {
                return None;
            }
            let done = WATCH.lock().unwrap_or_else(|e| e.into_inner()).as_mut().map(f);
            inside.set(false);
            done
        })
        .ok()
        .flatten()
}

/// The allocator made a block. Costs one load while the watch is off.
#[inline]
pub(crate) fn made(at: *mut u8, size: usize) {
    if ON.load(Ordering::Relaxed) && !at.is_null() {
        note_made(at as usize, size);
    }
}

/// The allocator is about to free a block (before it does, so that no other thread can have
/// been given the address meanwhile).
#[inline]
pub(crate) fn freed(at: *mut u8, layout: Layout) {
    if ON.load(Ordering::Relaxed) {
        note_freed(at as usize, layout.size());
    }
}

#[cold]
fn note_made(at: usize, size: usize) {
    HELD_BYTES.fetch_add(size as i64, Ordering::Relaxed);
    HELD_COUNT.fetch_add(1, Ordering::Relaxed);
    if stands_for(at, size).is_some() {
        let place = place_now();
        with_watch(|w| w.made(at, size, place));
    }
}

#[cold]
fn note_freed(at: usize, size: usize) {
    HELD_BYTES.fetch_sub(size as i64, Ordering::Relaxed);
    HELD_COUNT.fetch_sub(1, Ordering::Relaxed);
    if stands_for(at, size).is_some() {
        with_watch(|w| w.freed(at));
    }
}

/// Where the exe lies in memory: start and size.
#[cfg(windows)]
fn exe_range() -> (usize, usize) {
    use std::sync::atomic::AtomicUsize;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::ProcessStatus::{GetModuleInformation, MODULEINFO};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    static START: AtomicUsize = AtomicUsize::new(0);
    static SIZE: AtomicUsize = AtomicUsize::new(0);
    let known = (START.load(Ordering::Relaxed), SIZE.load(Ordering::Relaxed));
    if known.0 != 0 && known.1 != 0 {
        return known;
    }
    // SAFETY: the exe's own module handle, and a MODULEINFO of the size given for the call to
    // fill.
    let (start, size) = unsafe {
        let exe = GetModuleHandleW(std::ptr::null());
        let mut info: MODULEINFO = std::mem::zeroed();
        GetModuleInformation(GetCurrentProcess(), exe, &mut info, std::mem::size_of::<MODULEINFO>() as u32);
        (exe as usize, info.SizeOfImage as usize)
    };
    SIZE.store(size, Ordering::Relaxed);
    START.store(start, Ordering::Relaxed);
    (start, size)
}

/// The return addresses above this call. Allocates nothing.
#[cfg(windows)]
fn place_now() -> Place {
    use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;
    let mut at = [std::ptr::null_mut(); FRAMES];
    // SAFETY: `at` has room for the frames asked for; no hash is wanted.
    let n = unsafe { RtlCaptureStackBackTrace(1, FRAMES as u32, at.as_mut_ptr(), std::ptr::null_mut()) };
    let (start, size) = exe_range();
    let mut place = [0; FRAMES];
    for (to, from) in place.iter_mut().zip(at).take(n as usize) {
        let offset = (from as usize).wrapping_sub(start);
        *to = if offset < size { offset as u32 } else { OUTSIDE };
    }
    place
}

#[cfg(not(windows))]
fn place_now() -> Place {
    [0; FRAMES]
}

/// A place as the log has it: offsets in hex, `-` for a run of addresses outside the exe.
fn written(place: &Place) -> String {
    let mut out = String::new();
    let mut last = 0;
    for &at in place.iter().take_while(|at| **at != 0) {
        if at == OUTSIDE && last == OUTSIDE {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        if at == OUTSIDE {
            out.push('-');
        } else {
            out.push_str(&format!("{at:x}"));
        }
        last = at;
    }
    out
}

/// The seconds `NVF_HEAP_WATCH` asks to wait; `None`: no watch.
fn wait_asked(value: Option<&str>) -> Option<Duration> {
    value?.trim().parse().ok().map(Duration::from_secs)
}

/// `NVF_HEAP_WATCH` as set.
fn asked() -> Option<Duration> {
    wait_asked(std::env::var("NVF_HEAP_WATCH").ok().as_deref())
}

/// While a watch is asked for: every five minutes, how many entities and assets there are.
pub(crate) fn add_counts(app: &mut App) {
    if asked().is_some() {
        app.add_systems(Last, log_counts.run_if(bevy::time::common_conditions::on_real_timer(EVERY)));
    }
}

fn log_counts(
    entities: &bevy::ecs::entity::Entities,
    meshes: Option<Res<Assets<Mesh>>>,
    images: Option<Res<Assets<Image>>>,
    materials: Option<Res<Assets<StandardMaterial>>>,
) {
    info!(
        "heap watch: {} entities, {} meshes, {} images, {} standard materials",
        entities.count_spawned(),
        meshes.map_or(0, |a| a.len()),
        images.map_or(0, |a| a.len()),
        materials.map_or(0, |a| a.len()),
    );
}

/// Start the watch if `NVF_HEAP_WATCH` asks for it.
pub(crate) fn start_if_asked() {
    let Some(wait) = asked() else { return };
    if !cfg!(windows) {
        warn!("heap watch: only on Windows");
        return;
    }
    let started = std::thread::Builder::new().name("heap-watch".into()).spawn(move || {
        std::thread::sleep(wait);
        *WATCH.lock().unwrap_or_else(|e| e.into_inner()) = Some(Watch::default());
        ON.store(true, Ordering::Relaxed);
        info!("heap watch: started; {}", nvf_play::mem_status::MemNow::read());
        loop {
            std::thread::sleep(EVERY);
            let lines = with_watch(Watch::report).unwrap_or_default();
            info!(
                "heap watch: {}; the engine's heap since the start of the watch: {:+} KB in {:+} blocks",
                nvf_play::mem_status::MemNow::read(),
                HELD_BYTES.load(Ordering::Relaxed) / 1024,
                HELD_COUNT.load(Ordering::Relaxed),
            );
            for line in lines {
                info!(
                    "heap watch: {} KB in {} blocks held since before the last report, {:+} KB in all since then, made at {}",
                    line.old_bytes / 1024,
                    line.old_count,
                    line.grown / 1024,
                    written(&line.place)
                );
            }
        }
    });
    if let Err(e) = started {
        warn!("heap watch: no thread: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(first: u32) -> Place {
        let mut p = [0; FRAMES];
        p[0] = first;
        p
    }

    /// What comes and goes is left out; what stays is named with its growth, the most first.
    #[test]
    fn a_report_names_what_outlived_the_last_one() {
        let mut w = Watch::default();
        w.made(0x10, 100, place(1));
        w.made(0x20, 300, place(2));
        w.made(0x30, 50, place(3));
        assert_eq!(w.report(), vec![], "nothing is older than the first report");
        w.freed(0x30);
        w.made(0x40, 100, place(1));
        w.made(0x50, 700, place(4));
        let old = |old_bytes, grown, at| Line { old_bytes, old_count: SAMPLE, grown, place: place(at) };
        assert_eq!(w.report(), vec![old(300 * SAMPLE, 0, 2), old(100 * SAMPLE, 100 * SAMPLE as i64, 1)]);
        w.freed(0x50);
        w.freed(0x20);
        assert_eq!(
            w.report(),
            vec![Line { old_bytes: 200 * SAMPLE, old_count: 2 * SAMPLE, grown: 0, place: place(1) }]
        );
    }

    /// Named by the first long run: every frame's pass name was forgotten with its guard.
    #[test]
    fn a_pass_span_frees_its_name() {
        let source = include_str!("../../vendor/bevy_render/src/diagnostic/mod.rs").replace("\r\n", "\n");
        let end = source.split("PassSpanGuard<'_, R, P> {").nth(1).and_then(|s| s.split("core::mem::forget(self)").next());
        assert!(end.is_some_and(|s| s.contains("drop(core::mem::take(&mut self.name));")));
    }

    /// A big block stands for itself, and an address given again counts once.
    #[test]
    fn big_blocks_count_once_and_an_address_is_one_block() {
        let mut w = Watch::default();
        w.made(0x10, BIG, place(1));
        w.made(0x10, BIG, place(2));
        w.report();
        assert_eq!(w.report(), vec![Line { old_bytes: BIG, old_count: 1, grown: 0, place: place(2) }]);
    }

    /// The sample is by address and size alone, so a free finds what was kept; about one in
    /// [`SAMPLE`] is, at any alignment.
    #[test]
    fn about_one_in_sixteen_is_kept_and_every_big_one() {
        for step in [16, 32, 48, 64, 4096] {
            let kept = (0..16_000usize).filter(|i| stands_for(0x2_0000_0000 + i * step, 64).is_some()).count();
            assert!((800..1200).contains(&kept), "step {step}: {kept}");
        }
        assert!((0..1000usize).all(|i| stands_for(i * 16, BIG) == Some(1)));
    }

    #[test]
    fn a_place_is_written_as_offsets_with_one_dash_for_a_mods_code() {
        let mut p = [0; FRAMES];
        p[..5].copy_from_slice(&[0x1a, OUTSIDE, OUTSIDE, 0xff00, OUTSIDE]);
        assert_eq!(written(&p), "1a - ff00 -");
    }

    #[test]
    fn the_watch_starts_only_when_asked_for_in_seconds() {
        assert_eq!(wait_asked(None), None);
        assert_eq!(wait_asked(Some("yes")), None);
        assert_eq!(wait_asked(Some("300")), Some(Duration::from_secs(300)));
    }
}
