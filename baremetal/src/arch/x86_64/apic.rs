//! Each CPU's local APIC: its timer, the end of interrupts, and the
//! interrupts CPUs send each other (to start the others, and later to wake
//! them). x2APIC (registers as MSRs) where the CPU has it, the older
//! memory-mapped xAPIC otherwise. Also the clock: the time-stamp counter,
//! measured against the PC's interval timer (PIT) at boot.

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use crate::arch::{self, read_msr, write_msr};
use crate::index_source::Source;
use crate::io::{inb, outb};

static X2APIC: AtomicBool = AtomicBool::new(false);
static XAPIC_BASE: AtomicU64 = AtomicU64::new(0xFEE0_0000);
/// Time-stamp counter ticks per microsecond.
static TSC_PER_US: AtomicU64 = AtomicU64::new(1000);
/// APIC timer ticks per millisecond (divide by 16).
static TIMER_PER_MS: AtomicU32 = AtomicU32::new(0);
static BOOT_TSC: AtomicU64 = AtomicU64::new(0);

pub const MAX_CPUS: usize = 256;
/// APIC ids of the CPUs, by index (0: the one that booted); `CPUS` of them
/// are running.
static CPU_IDS: [AtomicU32; MAX_CPUS] = [const { AtomicU32::new(u32::MAX) }; MAX_CPUS];
static CPUS: AtomicU32 = AtomicU32::new(0);

const ID: u32 = 0x20;
const EOI: u32 = 0xB0;
const SPURIOUS: u32 = 0xF0;
const ICR_LOW: u32 = 0x300;
const ICR_HIGH: u32 = 0x310;
const LVT_TIMER: u32 = 0x320;
const TIMER_INITIAL: u32 = 0x380;
const TIMER_CURRENT: u32 = 0x390;
const TIMER_DIVIDE: u32 = 0x3E0;

fn read(register: u32) -> u32 {
    if X2APIC.load(Ordering::Relaxed) {
        read_msr(0x800 + (register >> 4)) as u32
    } else {
        unsafe { core::ptr::read_volatile((XAPIC_BASE.load(Ordering::Relaxed) + register as u64) as *const u32) }
    }
}

fn write(register: u32, value: u32) {
    if X2APIC.load(Ordering::Relaxed) {
        write_msr(0x800 + (register >> 4), value as u64);
    } else {
        unsafe { core::ptr::write_volatile((XAPIC_BASE.load(Ordering::Relaxed) + register as u64) as *mut u32, value) }
    }
}

/// Turn on this CPU's APIC (in x2APIC mode where the boot CPU chose it).
pub fn enable_on_this_cpu() {
    let mut base = read_msr(0x1B);
    base |= 1 << 11;
    if X2APIC.load(Ordering::Relaxed) {
        base |= 1 << 10;
    }
    write_msr(0x1B, base);
    write(SPURIOUS, 0x100 | arch::SPURIOUS_VECTOR as u32);
}

pub fn init_boot_cpu(_machine: &crate::acpi::Machine) {
    let x2 = arch::cpuid(1, 0)[2] & (1 << 21) != 0;
    X2APIC.store(x2, Ordering::Relaxed);
    let base = read_msr(0x1B) & 0x000F_FFFF_FFFF_F000;
    if !x2 {
        XAPIC_BASE.store(arch::map_device(base, 4096), Ordering::Relaxed);
    }
    // The old interrupt controllers (8259): all masked.
    unsafe {
        outb(0x21, 0xFF);
        outb(0xA1, 0xFF);
    }
    enable_on_this_cpu();
    register_this_cpu();
    calibrate();
    BOOT_TSC.store(arch::rdtsc(), Ordering::Relaxed);
}

pub fn x2apic() -> bool {
    X2APIC.load(Ordering::Relaxed)
}

pub fn apic_id() -> u32 {
    if X2APIC.load(Ordering::Relaxed) {
        read(ID)
    } else {
        read(ID) >> 24
    }
}

/// Count this CPU in; returns its index.
pub fn register_this_cpu() -> usize {
    let index = CPUS.fetch_add(1, Ordering::SeqCst) as usize;
    if index < MAX_CPUS {
        CPU_IDS[index].store(apic_id(), Ordering::SeqCst);
        let max_leaf = arch::cpuid(0, 0)[0];
        let leaf7_ecx = if max_leaf >= 7 { arch::cpuid(7, 0)[2] } else { 0 };
        let max_extended = arch::cpuid(0x8000_0000, 0)[0];
        let extended_edx = if max_extended >= 0x8000_0001 { arch::cpuid(0x8000_0001, 0)[3] } else { 0 };
        let source = crate::index_source::source(max_leaf, leaf7_ecx, max_extended, extended_edx);
        if source != Source::ApicId {
            write_msr(TSC_AUX, index as u64 + 1);
            RDTSCP.store(true, Ordering::Relaxed);
            RDPID.store(source == Source::Rdpid, Ordering::Relaxed);
        }
    }
    index
}

/// The APIC id of CPU `index`.
pub fn apic_id_of(index: usize) -> Option<u32> {
    (index < cpu_count().min(MAX_CPUS)).then(|| CPU_IDS[index].load(Ordering::Relaxed))
}

pub fn cpu_count() -> usize {
    CPUS.load(Ordering::SeqCst) as usize
}

/// IA32_TSC_AUX: what `rdtscp` returns in ECX. Each CPU keeps its index
/// there (plus one: 0 is "not yet"), as Windows keeps the processor number.
const TSC_AUX: u32 = 0xC000_0103;
/// Whether the CPUs have `rdtscp` (and so their index in TSC_AUX).
static RDTSCP: AtomicBool = AtomicBool::new(false);
/// Whether they have `rdpid` too, which reads TSC_AUX alone: ~1.6 cycles
/// against ~51 for `rdtscp` under KVM on a Zen 3 (#367).
static RDPID: AtomicBool = AtomicBool::new(false);

/// This CPU's index (0 for the one that booted).
///
/// From TSC_AUX by `rdpid` or `rdtscp` (`index_source`), which run without
/// leaving a virtual machine:
/// the APIC id (an MSR or a memory-mapped register) is read through the
/// hypervisor, ~1-2 us under KVM, and the scheduler, the process lock and
/// each system call ask for this CPU's index many times (#102).
pub fn cpu_index() -> usize {
    if RDTSCP.load(Ordering::Relaxed) {
        let aux: u32;
        if RDPID.load(Ordering::Relaxed) {
            let value: u64;
            unsafe { core::arch::asm!("rdpid {}", out(reg) value, options(nomem, nostack, preserves_flags)) };
            aux = value as u32;
        } else {
            unsafe { core::arch::asm!("rdtscp", out("eax") _, out("edx") _, out("ecx") aux, options(nomem, nostack)) };
        }
        if let Some(index) = (aux as usize).checked_sub(1).filter(|&i| i < cpu_count()) {
            return index;
        }
    }
    let id = apic_id();
    let count = cpu_count().min(MAX_CPUS);
    (0..count).find(|&i| CPU_IDS[i].load(Ordering::Relaxed) == id).unwrap_or(usize::MAX)
}

pub fn end_of_interrupt() {
    write(EOI, 0);
}

/// Measure the time-stamp counter and the APIC timer over 10 ms of the PIT
/// (channel 2, which needs no interrupt).
fn calibrate() {
    write(TIMER_DIVIDE, 0x3); // divide by 16
    unsafe {
        // Channel 2 gate on, speaker off.
        outb(0x61, (inb(0x61) & !0x02) | 0x01);
        outb(0x43, 0xB0); // channel 2, lobyte/hibyte, mode 0
        let count: u16 = 11932; // 10 ms at 1.193182 MHz
        outb(0x42, count as u8);
        outb(0x42, (count >> 8) as u8);
        // Restart the count.
        let gate = inb(0x61) & !0x01;
        outb(0x61, gate);
        outb(0x61, gate | 0x01);
    }
    write(TIMER_INITIAL, u32::MAX);
    let tsc_start = arch::rdtsc();
    let mut spins = 0u64;
    while unsafe { inb(0x61) } & 0x20 == 0 {
        spins += 1;
        if spins > 100_000_000 {
            break; // no PIT: keep the guesses
        }
    }
    let elapsed = u32::MAX - read(TIMER_CURRENT);
    let tsc = arch::rdtsc() - tsc_start;
    write(TIMER_INITIAL, 0);
    if spins <= 100_000_000 {
        TSC_PER_US.store((tsc / 10_000).max(1), Ordering::Relaxed);
        TIMER_PER_MS.store((elapsed / 10).max(1), Ordering::Relaxed);
    } else {
        TIMER_PER_MS.store(100_000, Ordering::Relaxed);
    }
}

/// Start this CPU's periodic timer, `hz` times a second.
pub fn start_timer(hz: u32) {
    write(TIMER_DIVIDE, 0x3);
    write(LVT_TIMER, arch::TIMER_VECTOR as u32 | 1 << 17); // periodic
    write(TIMER_INITIAL, TIMER_PER_MS.load(Ordering::Relaxed) * 1000 / hz);
}

/// The time-stamp counter when the clock started (`now_us` 0).
pub fn boot_tsc() -> u64 {
    BOOT_TSC.load(Ordering::Relaxed)
}

pub fn tsc_mhz() -> u64 {
    TSC_PER_US.load(Ordering::Relaxed)
}

/// Microseconds since the kernel started.
pub fn now_us() -> u64 {
    (arch::rdtsc() - BOOT_TSC.load(Ordering::Relaxed)) / TSC_PER_US.load(Ordering::Relaxed)
}

pub fn delay_us(us: u64) {
    let end = arch::rdtsc() + us * TSC_PER_US.load(Ordering::Relaxed);
    while arch::rdtsc() < end {
        core::hint::spin_loop();
    }
}

/// Send an interrupt command to the CPU with APIC id `target`.
pub fn send_ipi(target: u32, command: u32) {
    if X2APIC.load(Ordering::Relaxed) {
        write_msr(0x830, (target as u64) << 32 | command as u64);
    } else {
        write(ICR_HIGH, target << 24);
        write(ICR_LOW, command);
        while read(ICR_LOW) & (1 << 12) != 0 {
            core::hint::spin_loop();
        }
    }
}

pub fn wake_cpu(index: usize) {
    // An x2APIC register is written without waiting for the stores before
    // it: what this CPU is woken to find must be out first. (aarch64's
    // `send_sgi` has its `dsb` for the same.)
    core::sync::atomic::fence(Ordering::SeqCst);
    if let Some(id) = apic_id_of(index) {
        send_ipi(id, crate::arch::WAKE_VECTOR as u32);
    }
}
