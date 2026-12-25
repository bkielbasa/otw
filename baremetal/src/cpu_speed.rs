//! Each CPU asked for its highest speed as it starts, and the clock it
//! runs at (#2271). The firmware hands a CPU over at some ratio and only
//! the operating system raises it; before this the kernel asked nothing,
//! so a laptop ran at its base clock at best. What is asked, of which
//! registers and when not (a hypervisor, an unknown CPU, a register that
//! faults) is `otw_vm::kernel::cpu_speed`, tested on the host; here are
//! the CPU's real registers (`arch::msr`, which comes back from a fault),
//! the once-a-second look at IA32_APERF and IA32_MPERF from each CPU's
//! timer interrupt, and the lines for the log and Settings' About page.
//!
//! Nothing of the CPU's protection is touched: its thermal control
//! (PROCHOT, the thermal monitor) is the hardware's and stays as the
//! firmware set it, turbo the firmware turned off stays off, and no
//! interrupt of HWP's is asked for. The aarch64 kernel asks nothing: its
//! CPUs' clocks are the firmware's (SCMI or ACPI CPPC would be the way).

use alloc::string::{String, ToString};

/// The processor's name and how many there are, for the About page.
pub fn processor() -> String {
    let mut brand = alloc::vec::Vec::new();
    for leaf in 0x8000_0002u32..=0x8000_0004 {
        for word in crate::arch::cpuid(leaf, 0) {
            brand.extend_from_slice(&word.to_le_bytes());
        }
    }
    let brand = String::from_utf8_lossy(&brand).trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string();
    let cpus = crate::apic::cpu_count();
    if brand.is_empty() {
        alloc::format!("{cpus} processors")
    } else {
        alloc::format!("{brand} ({cpus} processors)")
    }
}

#[cfg(target_arch = "aarch64")]
pub fn about() -> Option<(String, String)> {
    None
}

#[cfg(target_arch = "x86_64")]
pub use x86::{about, log_all, start_this_cpu, tick};

#[cfg(target_arch = "x86_64")]
mod x86 {
    use alloc::boxed::Box;
    use alloc::string::String;
    use alloc::vec::Vec;
    use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, Ordering};

    use otw_vm::kernel::cpu_speed::{self, msr, Applied, Features, Msrs};

    use crate::apic::MAX_CPUS;
    use crate::log;

    /// What was found and asked on each CPU (null: it has not started).
    /// Written once by its CPU, never freed.
    static APPLIED: [AtomicPtr<Applied>; MAX_CPUS] = [const { AtomicPtr::new(core::ptr::null_mut()) }; MAX_CPUS];
    /// Each CPU's timer interrupts, its counters at its last look, the
    /// clock it ran at between the last two looks and the fastest seen.
    static TICKS: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];
    static APERF: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];
    static MPERF: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];
    static NOW: [AtomicU32; MAX_CPUS] = [const { AtomicU32::new(0) }; MAX_CPUS];
    static FASTEST: [AtomicU32; MAX_CPUS] = [const { AtomicU32::new(0) }; MAX_CPUS];
    /// Each CPU's counters can be read (CPUID says so, no hypervisor, and
    /// they did not fault).
    static COUNTED: [AtomicBool; MAX_CPUS] = [const { AtomicBool::new(false) }; MAX_CPUS];

    /// This CPU's registers.
    struct Real;

    impl Msrs for Real {
        fn read(&mut self, register: u32) -> Option<u64> {
            crate::arch::msr::read(register)
        }

        fn write(&mut self, register: u32, value: u64) -> bool {
            crate::arch::msr::write(register, value)
        }
    }

    fn counters() -> Option<(u64, u64)> {
        Some((crate::arch::msr::read(msr::APERF)?, crate::arch::msr::read(msr::MPERF)?))
    }

    /// On the CPU that calls (the first at boot, each other as it
    /// starts; its interrupt table loaded and its index known): measure
    /// the clock the firmware left it at, over 2 ms, and ask for the
    /// highest.
    pub fn start_this_cpu() {
        let cpu = crate::apic::cpu_index();
        if cpu >= MAX_CPUS || !APPLIED[cpu].load(Ordering::SeqCst).is_null() {
            return;
        }
        let features = Features::from_cpuid(crate::arch::cpuid);
        let tsc_mhz = crate::apic::tsc_mhz().min(u64::from(u32::MAX)) as u32;
        let mut start_mhz = 0;
        let mut counted = false;
        // (CPUID promises the two counters; never under a hypervisor.)
        if features.feedback && !features.hypervisor {
            if let Some(before) = counters() {
                crate::arch::spin_ms(2);
                if let Some(after) = counters() {
                    start_mhz = cpu_speed::running_mhz(tsc_mhz, (before.0, after.0), (before.1, after.1)).unwrap_or(0);
                    APERF[cpu].store(after.0, Ordering::Relaxed);
                    MPERF[cpu].store(after.1, Ordering::Relaxed);
                    counted = true;
                }
            }
        }
        let mut applied = cpu_speed::apply(&features, tsc_mhz, &mut Real);
        applied.start_mhz = start_mhz;
        APPLIED[cpu].store(Box::leak(Box::new(applied)), Ordering::SeqCst);
        COUNTED[cpu].store(counted, Ordering::SeqCst);
    }

    fn applied(cpu: usize) -> Option<Applied> {
        let found = APPLIED[cpu].load(Ordering::SeqCst);
        // SAFETY: set once from a leaked box, never changed or freed.
        (!found.is_null()).then(|| unsafe { *found })
    }

    /// From CPU `cpu`'s timer interrupt (1000 a second): once a second,
    /// the clock it ran at since the last look.
    pub fn tick(cpu: usize) {
        if cpu >= MAX_CPUS || !COUNTED[cpu].load(Ordering::Relaxed) {
            return;
        }
        if !cpu_speed::sample_due(TICKS[cpu].fetch_add(1, Ordering::Relaxed) + 1) {
            return;
        }
        let (Some((aperf, mperf)), Some(applied)) = (counters(), applied(cpu)) else {
            COUNTED[cpu].store(false, Ordering::Relaxed);
            return;
        };
        let before = (APERF[cpu].swap(aperf, Ordering::Relaxed), MPERF[cpu].swap(mperf, Ordering::Relaxed));
        let mhz = cpu_speed::running_mhz(applied.base_mhz, (before.0, aperf), (before.1, mperf)).unwrap_or(0);
        NOW[cpu].store(mhz, Ordering::Relaxed);
        FASTEST[cpu].fetch_max(mhz, Ordering::Relaxed);
    }

    /// A line in the log for each CPU started (from the first CPU, once
    /// the others run).
    pub fn log_all() {
        for cpu in 0..crate::apic::cpu_count().min(MAX_CPUS) {
            match applied(cpu) {
                Some(applied) => log!("OTW kernel: {}", applied.log_line(cpu)),
                None => log!("OTW kernel: CPU {cpu} speed: not looked at"),
            }
        }
        let faults = crate::arch::msr::FAULTS.load(Ordering::Relaxed);
        if faults != 0 {
            log!("OTW kernel: {faults} register access(es) the CPU refused, recovered");
        }
    }

    /// Settings' About page's "Processor speed" row.
    pub fn about() -> Option<(String, String)> {
        let cpus = crate::apic::cpu_count().min(MAX_CPUS);
        let found: Vec<Option<Applied>> = (0..cpus).map(applied).collect();
        let now: Vec<u32> = (0..cpus).map(|cpu| NOW[cpu].load(Ordering::Relaxed)).collect();
        let fastest: Vec<u32> = (0..cpus).map(|cpu| FASTEST[cpu].load(Ordering::Relaxed)).collect();
        Some((String::from("Processor speed"), cpu_speed::about(&found, &now, &fastest)))
    }
}
