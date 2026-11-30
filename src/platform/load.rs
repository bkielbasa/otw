//! How busy the machine is: its processors, the time each process spent on
//! them, and its memory. The bare-metal kernel counts these (each timer
//! interrupt charges the CPU's running task, or its idle time, see
//! `System::cpu_times`); with `std` (the Linux test runner) there is no
//! such count, and the callers estimate (`None`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// Microseconds the processors spent, all of them together since start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CpuTimes {
    /// Halted, with nothing to run.
    pub idle: u64,
    /// In the kernel (OTW's subsystem, drivers), not counting idle time.
    pub kernel: u64,
    /// In programs' own code.
    pub user: u64,
}

impl CpuTimes {
    pub fn busy(&self) -> u64 {
        self.kernel + self.user
    }

    pub fn total(&self) -> u64 {
        self.idle + self.kernel + self.user
    }
}

/// The number of processors in use.
pub fn cpu_count() -> usize {
    #[cfg(not(feature = "std"))]
    return super::bare::system().cpu_count().max(1);
    #[cfg(feature = "std")]
    ::std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1)
}

/// The processors' time since start, all of them, then each.
pub fn cpu_times() -> Option<(CpuTimes, Vec<CpuTimes>)> {
    #[cfg(not(feature = "std"))]
    return super::bare::system().cpu_times();
    #[cfg(feature = "std")]
    None
}

/// The time process `pid`'s threads spent on processors: user mode, then
/// kernel mode (microseconds).
pub fn process_times(pid: u32) -> Option<(u64, u64)> {
    #[cfg(not(feature = "std"))]
    return super::bare::system().process_times(pid);
    #[cfg(feature = "std")]
    {
        let _ = pid;
        None
    }
}

/// Microseconds since the machine started (with `std`: since the library
/// was first asked), a clock that only goes forward.
pub fn uptime_us() -> u64 {
    #[cfg(not(feature = "std"))]
    return super::bare::system().now_us();
    #[cfg(feature = "std")]
    {
        static START: ::std::sync::OnceLock<::std::time::Instant> = ::std::sync::OnceLock::new();
        START.get_or_init(::std::time::Instant::now).elapsed().as_micros() as u64
    }
}

/// The machine's memory: total and free bytes.
pub fn memory() -> Option<(u64, u64)> {
    #[cfg(not(feature = "std"))]
    return super::bare::system().memory();
    #[cfg(feature = "std")]
    {
        // /proc/meminfo: MemTotal and MemAvailable, in kB.
        let text = ::std::fs::read_to_string("/proc/meminfo").ok()?;
        let field = |name: &str| {
            text.lines()
                .find(|l| l.starts_with(name))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse::<u64>().ok())
                .map(|kb| kb * 1024)
        };
        Some((field("MemTotal:")?, field("MemAvailable:")?))
    }
}
