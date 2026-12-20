//! Where the fixed step's rapier work runs (#2082): which kind of core each step starts
//! on, whether the thread moved to another processor during it, and the processor cycles
//! the thread was given against the step's wall time. Measured only with the
//! `solver-timers` feature on Windows (the engine's profile build); elsewhere every count
//! stays 0. Only the clocks are read: the step's results are unchanged.

/// The counts summed over every step so far ([`crate::world::Stats::step_cores`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StepCores {
    /// Steps started on a processor of the machine's highest efficiency class (the
    /// performance cores on a hybrid CPU, every core on another).
    pub on_performance: u64,
    /// Steps started on a processor of a lower class (efficiency cores).
    pub on_efficiency: u64,
    /// Steps that ended on another processor than they started on.
    pub migrated: u64,
    /// The steps' wall time, nanoseconds.
    pub wall_ns: u64,
    /// The cycles the stepping thread ran during them: over `wall_ns`, the clock the step
    /// had (lower than the core's when the thread was preempted or the core slower).
    pub cycles: u64,
}

impl StepCores {
    /// The cycles a nanosecond of step, the GHz the step ran at; 0 before any step.
    pub fn ghz(&self) -> f64 {
        if self.wall_ns == 0 { 0.0 } else { self.cycles as f64 / self.wall_ns as f64 }
    }
}

/// A step's start, taken by [`begin`].
pub(crate) struct Began {
    #[cfg(all(windows, feature = "solver-timers"))]
    at: (std::time::Instant, u64, (u16, u8)),
}

#[cfg(all(windows, feature = "solver-timers"))]
mod imp {
    use std::sync::OnceLock;
    use windows_sys::Win32::System::Kernel::PROCESSOR_NUMBER;
    use windows_sys::Win32::System::SystemInformation::{GetSystemCpuSetInformation, SYSTEM_CPU_SET_INFORMATION};
    use windows_sys::Win32::System::Threading::{GetCurrentProcessorNumberEx, GetCurrentThread};
    use windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime;

    /// (group, logical processor) of every processor of a lower efficiency class than the
    /// machine's highest.
    fn slower() -> &'static Vec<(u16, u8)> {
        static SLOWER: OnceLock<Vec<(u16, u8)>> = OnceLock::new();
        SLOWER.get_or_init(|| {
            let mut len = 0u32;
            // SAFETY: a size query with no buffer, then a buffer of the size returned.
            unsafe { GetSystemCpuSetInformation(std::ptr::null_mut(), 0, &mut len, std::ptr::null_mut(), 0) };
            if len == 0 {
                return Vec::new();
            }
            let mut buf = vec![0u8; len as usize];
            // SAFETY: the buffer is `len` bytes, as the call asked for.
            let ok = unsafe { GetSystemCpuSetInformation(buf.as_mut_ptr().cast(), len, &mut len, std::ptr::null_mut(), 0) };
            if ok == 0 {
                return Vec::new();
            }
            let mut sets = Vec::new();
            let mut off = 0usize;
            while off + std::mem::size_of::<SYSTEM_CPU_SET_INFORMATION>() <= len as usize {
                // SAFETY: an entry the call wrote at `off`; read unaligned from the byte buffer.
                let e: SYSTEM_CPU_SET_INFORMATION = unsafe { std::ptr::read_unaligned(buf.as_ptr().add(off).cast()) };
                if e.Size == 0 {
                    break;
                }
                // SAFETY: CpuSet is the union's only member.
                let c = unsafe { e.Anonymous.CpuSet };
                sets.push(((c.Group, c.LogicalProcessorIndex), c.EfficiencyClass));
                off += e.Size as usize;
            }
            let top = sets.iter().map(|s| s.1).max().unwrap_or(0);
            sets.into_iter().filter(|s| s.1 < top).map(|s| s.0).collect()
        })
    }

    pub(super) fn processor() -> (u16, u8) {
        let mut p = PROCESSOR_NUMBER::default();
        // SAFETY: writes the caller's processor into `p`.
        unsafe { GetCurrentProcessorNumberEx(&mut p) };
        (p.Group, p.Number)
    }

    pub(super) fn cycles() -> u64 {
        let mut c = 0u64;
        // SAFETY: the pseudo-handle of this thread; writes its cycle count into `c`.
        unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut c) };
        c
    }

    pub(super) fn is_slower(p: (u16, u8)) -> bool {
        slower().contains(&p)
    }
}

/// Note a step's start.
pub(crate) fn begin() -> Began {
    #[cfg(all(windows, feature = "solver-timers"))]
    {
        Began { at: (std::time::Instant::now(), imp::cycles(), imp::processor()) }
    }
    #[cfg(not(all(windows, feature = "solver-timers")))]
    {
        Began {}
    }
}

/// Count the step that began at `b`.
#[allow(unused_variables)]
pub(crate) fn end(b: Began, into: &mut StepCores) {
    #[cfg(all(windows, feature = "solver-timers"))]
    {
        let (at, cycles, from) = b.at;
        let wall = at.elapsed().as_nanos() as u64;
        let ran = imp::cycles().saturating_sub(cycles);
        if imp::is_slower(from) {
            into.on_efficiency += 1;
        } else {
            into.on_performance += 1;
        }
        if imp::processor() != from {
            into.migrated += 1;
        }
        into.wall_ns += wall;
        into.cycles += ran;
    }
}

#[cfg(all(test, windows, feature = "solver-timers"))]
mod tests {
    use super::*;

    #[test]
    fn every_step_is_counted_on_one_kind_of_core() {
        let mut c = StepCores::default();
        for _ in 0..20 {
            let b = begin();
            std::hint::black_box((0..10_000u64).sum::<u64>());
            end(b, &mut c);
        }
        assert_eq!(c.on_performance + c.on_efficiency, 20);
        assert!(c.migrated <= 20);
        assert!(c.wall_ns > 0 && c.cycles > 0, "{c:?}");
    }
}
