//! How busy the machine is: its processors, the time each process spent on
//! them, and its memory. The bare-metal kernel counts these (each timer
//! interrupt charges the CPU's running task, or its idle time, see
//! `System::cpu_times`); with `std` (the Linux test runner) there is no
//! such count, and the callers estimate (`None`).

#[allow(unused_imports)]
use crate as std;
#[allow(unused_imports)]
use crate::prelude::*;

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
    #[cfg(all(feature = "std", target_os = "macos"))]
    {
        // SAFETY: reading integer sysctls into matching stack variables.
        unsafe {
            let mut total: u64 = 0;
            let mut total_len = core::mem::size_of::<u64>();
            if libc::sysctlbyname(
                c"hw.memsize".as_ptr(),
                &mut total as *mut u64 as *mut libc::c_void,
                &mut total_len,
                core::ptr::null_mut(),
                0,
            ) != 0
                || total == 0
            {
                return None;
            }
            let mut free_pages: u32 = 0;
            let mut free_len = core::mem::size_of::<u32>();
            if libc::sysctlbyname(
                c"vm.page_free_count".as_ptr(),
                &mut free_pages as *mut u32 as *mut libc::c_void,
                &mut free_len,
                core::ptr::null_mut(),
                0,
            ) != 0
            {
                return None;
            }
            let page_size = libc::sysconf(libc::_SC_PAGESIZE);
            if page_size <= 0 {
                return None;
            }
            let free = (free_pages as u64).saturating_mul(page_size as u64).min(total);
            Some((total, free))
        }
    }
    #[cfg(all(feature = "std", not(target_os = "macos")))]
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

/// The commit limit, the commit charge of all processes and the part of
/// the charge that has no memory behind it yet (committed and not
/// touched, or discarded), in bytes (#2341): what the bare-metal kernel
/// counts of the memory programs committed. With `std` there is no such
/// count (`None`).
pub fn commit() -> Option<(u64, u64, u64)> {
    #[cfg(not(feature = "std"))]
    return super::bare::system().commit();
    #[cfg(feature = "std")]
    None
}

/// The volume holding `path` (a directory on the system's drive): its
/// free and total bytes, as a program may still write them, and the size
/// of its clusters, the least a file takes (#482: `GetDiskFreeSpaceEx`
/// said 8 GB free of a drive C: of 2 GB, and LibreOffice's installer
/// filled it).
pub fn disk_space(path: &str) -> Option<(u64, u64, u32)> {
    #[cfg(not(feature = "std"))]
    return super::bare::system().disk_space(path);
    #[cfg(all(feature = "std", unix))]
    {
        let path = ::std::ffi::CString::new(path).ok()?;
        // SAFETY: statvfs fills the zeroed structure it is given.
        unsafe {
            let mut stat: libc::statvfs = core::mem::zeroed();
            if libc::statvfs(path.as_ptr(), &mut stat) != 0 {
                return None;
            }
            let unit = stat.f_frsize as u64;
            Some((stat.f_bavail as u64 * unit, stat.f_blocks as u64 * unit, (stat.f_frsize as u32).max(512)))
        }
    }
    #[cfg(all(feature = "std", windows))]
    {
        windows_disk_space(path)
    }
    #[cfg(all(feature = "std", not(unix), not(windows)))]
    {
        let _ = path;
        None
    }
}

/// A Windows host's volume behind `path`: GetDiskFreeSpaceEx for the bytes
/// (what the caller may use, the volume's size), GetDiskFreeSpace on the
/// volume's root for its cluster. None for a folder that is not there.
#[cfg(all(feature = "std", windows))]
fn windows_disk_space(path: &str) -> Option<(u64, u64, u32)> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(dir: *const u16, free_to_caller: *mut u64, total: *mut u64, total_free: *mut u64) -> i32;
        fn GetVolumePathNameW(path: *const u16, root: *mut u16, length: u32) -> i32;
        fn GetDiskFreeSpaceW(root: *const u16, sectors_per_cluster: *mut u32, bytes_per_sector: *mut u32, free_clusters: *mut u32, clusters: *mut u32) -> i32;
    }
    let wide: ::std::vec::Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    let (mut free, mut total, mut total_free) = (0u64, 0u64, 0u64);
    // SAFETY: a NUL-terminated path and three u64s to fill.
    if unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, &mut total, &mut total_free) } == 0 {
        return None;
    }
    let mut root = [0u16; 512];
    let mut cluster = 4096u32;
    // SAFETY: the path as above, a buffer of the length given, four u32s to fill.
    unsafe {
        if GetVolumePathNameW(wide.as_ptr(), root.as_mut_ptr(), root.len() as u32) != 0 {
            let (mut sectors, mut bytes, mut free_clusters, mut clusters) = (0u32, 0u32, 0u32, 0u32);
            if GetDiskFreeSpaceW(root.as_ptr(), &mut sectors, &mut bytes, &mut free_clusters, &mut clusters) != 0 && sectors * bytes != 0 {
                cluster = sectors * bytes;
            }
        }
    }
    Some((free, total, cluster.max(512)))
}

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;

    #[test]
    fn host_memory_reports_nonzero_total_when_available() {
        if let Some((total, free)) = memory() {
            assert!(total > 0);
            assert!(free <= total);
        }
    }

    #[test]
    fn the_host_drive_has_space() {
        let (free, total, cluster) = disk_space(env!("CARGO_MANIFEST_DIR")).unwrap();
        assert!(total > 0 && free <= total, "{free} of {total}");
        assert!(cluster.is_power_of_two() && cluster >= 512, "{cluster}");
        assert!(disk_space("/no/such/folder/here").is_none());
    }
}
