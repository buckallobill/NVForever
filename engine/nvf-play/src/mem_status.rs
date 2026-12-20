//! The process's and the system's memory now, for the run log (#5687): a player's game
//! ended out of memory (an allocation of 128 MB failed) a second after a travel into
//! WastelandNV on a 31 GB machine, and the log could not tell whether the process had
//! grown very large or the system's commit limit was reached.
//!
//! - **Process private bytes**: what this process has committed for itself
//!   (`GetProcessMemoryInfo`, `PrivateUsage`) [documented: Microsoft,
//!   PROCESS_MEMORY_COUNTERS_EX].
//! - **System commit**: the commit charge of every process against the commit limit (RAM
//!   plus page files; `GlobalMemoryStatusEx`, `ullTotalPageFile` and `ullAvailPageFile`)
//!   [documented: Microsoft, MEMORYSTATUSEX]. An allocation fails when the charge reaches
//!   the limit, whatever RAM is free.
//! - **RAM free**: `ullAvailPhys` of `ullTotalPhys`.
//!
//! Read and written without allocating ([`MemNow::read`], its `Display`), so the
//! out-of-memory hook (nvforever `crash.rs`) can write it too. Elsewhere than Windows: none.

use std::fmt;

/// Memory figures now, MB.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemNow {
    pub private_mb: Option<u64>,
    /// (charge, limit).
    pub commit_mb: Option<(u64, u64)>,
    /// (free, total).
    pub ram_mb: Option<(u64, u64)>,
}

#[cfg(windows)]
const MB: u64 = 1024 * 1024;

impl MemNow {
    #[cfg(windows)]
    pub fn read() -> MemNow {
        use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        // SAFETY: a zeroed counters struct of the size given, filled by the call for this
        // process's own pseudo handle.
        let mut c: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
        c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut c).cast::<PROCESS_MEMORY_COUNTERS>(), c.cb) };
        let private_mb = (ok != 0).then_some(c.PrivateUsage as u64 / MB);
        // SAFETY: a MEMORYSTATUSEX with its length set, as the call asks.
        let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..unsafe { std::mem::zeroed() } };
        let ok = unsafe { GlobalMemoryStatusEx(&mut m) } != 0;
        MemNow {
            private_mb,
            commit_mb: ok.then(|| ((m.ullTotalPageFile.saturating_sub(m.ullAvailPageFile)) / MB, m.ullTotalPageFile / MB)),
            ram_mb: ok.then_some((m.ullAvailPhys / MB, m.ullTotalPhys / MB)),
        }
    }

    #[cfg(not(windows))]
    pub fn read() -> MemNow {
        MemNow::default()
    }
}

impl fmt::Display for MemNow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.private_mb {
            Some(p) => write!(f, "process private {p} MB")?,
            None => f.write_str("process private unknown")?,
        }
        match self.commit_mb {
            Some((c, l)) => write!(f, ", system commit {c} of {l} MB")?,
            None => f.write_str(", system commit unknown")?,
        }
        match self.ram_mb {
            Some((free, total)) => write!(f, ", RAM {free} of {total} MB free"),
            None => f.write_str(", RAM unknown"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_names_each_figure_or_says_it_is_unknown() {
        let m = MemNow { private_mb: Some(9_210), commit_mb: Some((30_100, 31_900)), ram_mb: Some((1_200, 31_900)) };
        assert_eq!(m.to_string(), "process private 9210 MB, system commit 30100 of 31900 MB, RAM 1200 of 31900 MB free");
        assert_eq!(MemNow::default().to_string(), "process private unknown, system commit unknown, RAM unknown");
    }

    #[cfg(windows)]
    #[test]
    fn this_process_and_the_system_are_read() {
        let m = MemNow::read();
        assert!(m.private_mb.is_some_and(|p| p > 0), "{m}");
        let (c, l) = m.commit_mb.unwrap();
        assert!(c > 0 && c <= l, "{m}");
    }
}
