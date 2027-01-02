//! AArch64 interrupt controller (GICv3 & GICv2) and Generic Virtual Timer.

use core::arch::asm;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use crate::sync::SpinLock;

pub const MAX_CPUS: usize = 256;

const AFFINITY_MASK: u64 = 0xFF_00FF_FFFF;
const FALLBACK_CNT_FREQ: u64 = 62_500_000;
const MAX_GICR_RANGES: usize = MAX_CPUS + 16;

static CNT_FREQ: AtomicU64 = AtomicU64::new(FALLBACK_CNT_FREQ);
static BOOT_CNT: AtomicU64 = AtomicU64::new(0);
static TIMER_GSIV: AtomicU32 = AtomicU32::new(27);
static TIMER_TICKS_PER_IRQ: AtomicU64 = AtomicU64::new(FALLBACK_CNT_FREQ / 1000);

static CPUS: AtomicUsize = AtomicUsize::new(1);
static CPU_MPIDRS: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(u64::MAX) }; MAX_CPUS];

static USE_GICV3: AtomicBool = AtomicBool::new(false);
/// SGIs can name CPUs whose `Aff0` is 16 or more (`RSS`).
static RANGE_SELECTOR: AtomicBool = AtomicBool::new(false);
static GICD_BASE: AtomicU64 = AtomicU64::new(0);
static GICC_BASE: AtomicU64 = AtomicU64::new(0);
static GICV2_TARGETS: [AtomicU8; MAX_CPUS] = [const { AtomicU8::new(0) }; MAX_CPUS];

struct GicrRanges {
    entries: [(u64, u64, u64); MAX_GICR_RANGES], // (phys_base, virt_base, len)
    count: usize,
}

static GICR_RANGES: SpinLock<GicrRanges> = SpinLock::new(GicrRanges {
    entries: [(0, 0, 0); MAX_GICR_RANGES],
    count: 0,
});

#[inline]
unsafe fn read_u32(addr: u64) -> u32 {
    core::ptr::read_volatile(addr as *const u32)
}

#[inline]
unsafe fn write_u32(addr: u64, val: u32) {
    core::ptr::write_volatile(addr as *mut u32, val);
}

#[inline]
unsafe fn read_u64(addr: u64) -> u64 {
    core::ptr::read_volatile(addr as *const u64)
}

unsafe fn set_priority_32(ipriority_base: u64, intid: u32, prio: u8) {
    let reg = ipriority_base + (intid & !3) as u64;
    let shift = (intid & 3) * 8;
    let cur = read_u32(reg);
    write_u32(reg, (cur & !(0xFF << shift)) | ((prio as u32) << shift));
}

pub fn read_mpidr_affinity() -> u64 {
    let mpidr: u64;
    unsafe { asm!("mrs {}, mpidr_el1", out(reg) mpidr, options(nomem, nostack, preserves_flags)) };
    mpidr & AFFINITY_MASK
}

fn add_gicr_range(phys_base: u64, len: u64) {
    if phys_base == 0 || len == 0 {
        return;
    }
    let end = phys_base.saturating_add(len);
    {
        let ranges = GICR_RANGES.lock();
        for i in 0..ranges.count {
            let (p, _, l) = ranges.entries[i];
            if phys_base >= p && end <= p.saturating_add(l) {
                return;
            }
        }
    }
    let virt_base = crate::paging::map_device(phys_base, len);
    let mut ranges = GICR_RANGES.lock();
    for i in 0..ranges.count {
        let (p, v, l) = ranges.entries[i];
        if (phys_base >= p && end <= p.saturating_add(l)) || (v == virt_base && l == len) {
            return;
        }
    }
    if ranges.count < MAX_GICR_RANGES {
        let idx = ranges.count;
        ranges.entries[idx] = (phys_base, virt_base, len);
        ranges.count += 1;
    }
}

pub fn init_boot_cpu(machine: &crate::acpi::Machine) {
    unsafe { asm!("msr tpidr_el1, xzr", options(nomem, nostack)) };
    let boot_mpidr = read_mpidr_affinity();
    CPU_MPIDRS[0].store(boot_mpidr, Ordering::SeqCst);
    CPUS.store(1, Ordering::SeqCst);

    let mut freq: u64;
    unsafe { asm!("mrs {}, cntfrq_el0", out(reg) freq, options(nomem, nostack)) };
    if freq == 0 {
        freq = FALLBACK_CNT_FREQ;
    }
    CNT_FREQ.store(freq, Ordering::SeqCst);
    BOOT_CNT.store(crate::arch::rdtsc(), Ordering::SeqCst);
    let timer_gsiv = machine.gtdt.map_or(27, |t| t.virtual_gsiv);
    TIMER_GSIV.store(timer_gsiv, Ordering::SeqCst);

    let Some(gicd) = machine.gicd.filter(|d| d.base != 0) else {
        crate::log!("OTW kernel: MADT has no GICD; interrupts unavailable");
        return;
    };

    // Trust ACPI MADT for GICv3 vs GICv2: under Apple Silicon HVF (-cpu host),
    // hardware ID_AA64PFR0_EL1.GIC is 0 (Apple AIC) even though QEMU's virt
    // machine provides a GICv3 redistributor and trap-emulates ICC_*_EL1.
    let use_gicv3 = gicd.version >= 3
        || !machine.gicr.is_empty()
        || machine.gicc.iter().any(|c| c.gicr_base != 0);
    USE_GICV3.store(use_gicv3, Ordering::SeqCst);

    let gicd_va = crate::paging::map_device(gicd.base, 0x1_0000);
    GICD_BASE.store(gicd_va, Ordering::SeqCst);

    if use_gicv3 {
        for r in &machine.gicr {
            add_gicr_range(r.base, r.length as u64);
        }
        for c in &machine.gicc {
            if c.gicr_base != 0 {
                add_gicr_range(c.gicr_base, 0x2_0000);
            }
        }
        unsafe {
            let ctlr = read_u32(gicd_va);
            write_u32(gicd_va, ctlr | (1 << 4) | (1 << 1));
            while (read_u32(gicd_va) & (1 << 31)) != 0 {
                core::hint::spin_loop();
            }
            gicv3_init_cpu(boot_mpidr);
        }
    } else {
        let gicc_phys = machine
            .gicc
            .iter()
            .find_map(|c| (c.gicc_base != 0).then_some(c.gicc_base))
            .unwrap_or(gicd.base + 0x1_0000);
        let gicc_va = crate::paging::map_device(gicc_phys, 0x2000);
        GICC_BASE.store(gicc_va, Ordering::SeqCst);
        unsafe {
            write_u32(gicd_va, 0);
            gicv2_init_cpu(0);
            write_u32(gicd_va, 3);
        }
    }
}

fn find_gicr_frame(mpidr: u64) -> Option<u64> {
    let want = ((((mpidr >> 32) & 0xFF) << 24) | (mpidr & 0xFF_FFFF)) as u32;
    let ranges = GICR_RANGES.lock();
    for i in 0..ranges.count {
        let (_, virt_base, len) = ranges.entries[i];
        let mut off = 0u64;
        while off + 0x2_0000 <= len {
            let rd = virt_base + off;
            let typer = unsafe { read_u64(rd + 0x0008) };
            if (typer >> 32) as u32 == want {
                return Some(rd);
            }
            if (typer & (1 << 4)) != 0 {
                break;
            }
            let stride = if (typer & (1 << 1)) != 0 { 0x4_0000 } else { 0x2_0000 };
            off += stride;
        }
    }
    None
}

unsafe fn gicv3_init_cpu(mpidr: u64) {
    let Some(rd) = find_gicr_frame(mpidr) else {
        crate::log!("OTW kernel: no GICv3 redistributor for MPIDR {mpidr:#x}");
        return;
    };
    let waker = read_u32(rd + 0x0014);
    write_u32(rd + 0x0014, waker & !(1 << 1));
    while (read_u32(rd + 0x0014) & (1 << 2)) != 0 {
        core::hint::spin_loop();
    }

    let sgi_base = rd + 0x1_0000;
    let timer_gsiv = TIMER_GSIV.load(Ordering::Relaxed);
    write_u32(sgi_base + 0x0080, 0xFFFF_FFFF);
    write_u32(sgi_base + 0x0D00, 0);
    set_priority_32(sgi_base + 0x0400, 0, 0x80);
    set_priority_32(sgi_base + 0x0400, 1, 0x80);
    if timer_gsiv < 32 {
        set_priority_32(sgi_base + 0x0400, timer_gsiv, 0x80);
    }
    let enable = (1u32 << 0) | (1u32 << 1) | if timer_gsiv < 32 { 1u32 << timer_gsiv } else { 0 };
    write_u32(sgi_base + 0x0100, enable);
    while (read_u32(rd) & (1 << 3)) != 0 {
        core::hint::spin_loop();
    }

    let mut sre: u64;
    asm!("mrs {}, s3_0_c12_c12_5", out(reg) sre, options(nomem, nostack));
    sre |= 1;
    asm!("msr s3_0_c12_c12_5, {}", "isb", in(reg) sre, options(nomem, nostack));
    asm!("msr s3_0_c4_c6_0, {}", in(reg) 0xFFu64, options(nomem, nostack));
    asm!("msr s3_0_c12_c12_3, xzr", options(nomem, nostack));
    asm!("msr s3_0_c12_c12_7, {}", "isb", in(reg) 1u64, options(nomem, nostack));
    // GICD_TYPER.RSS and ICC_CTLR_EL1.RSS: the distributor and the CPU (all
    // alike) each say so.
    let icc_ctlr: u64;
    asm!("mrs {}, s3_0_c12_c12_4", out(reg) icc_ctlr, options(nomem, nostack));
    let both = read_u32(GICD_BASE.load(Ordering::Relaxed) + 0x0004) & (1 << 26) != 0 && icc_ctlr & (1 << 18) != 0;
    RANGE_SELECTOR.store(both, Ordering::Relaxed);
}

unsafe fn gicv2_init_cpu(cpu_idx: usize) {
    let gicd = GICD_BASE.load(Ordering::Relaxed);
    let gicc = GICC_BASE.load(Ordering::Relaxed);
    if gicd == 0 || gicc == 0 {
        return;
    }
    let mut mask = read_u32(gicd + 0x0800) as u8;
    if mask == 0 {
        mask = 1u8 << (cpu_idx & 7);
    }
    if cpu_idx < MAX_CPUS {
        GICV2_TARGETS[cpu_idx].store(mask, Ordering::Release);
    }
    let timer_gsiv = TIMER_GSIV.load(Ordering::Relaxed);
    set_priority_32(gicd + 0x0400, 0, 0x80);
    set_priority_32(gicd + 0x0400, 1, 0x80);
    if timer_gsiv < 32 {
        set_priority_32(gicd + 0x0400, timer_gsiv, 0x80);
    }
    let enable = (1u32 << 0) | (1u32 << 1) | if timer_gsiv < 32 { 1u32 << timer_gsiv } else { 0 };
    write_u32(gicd + 0x0100, enable);
    write_u32(gicc + 0x0004, 0xFF);
    write_u32(gicc + 0x0008, 0);
    write_u32(gicc + 0x0000, 3);
}

pub fn register_secondary_cpu(cpu_idx: usize, mpidr: u64) {
    if cpu_idx < MAX_CPUS {
        CPU_MPIDRS[cpu_idx].store(mpidr & AFFINITY_MASK, Ordering::Release);
        let mut cur = CPUS.load(Ordering::Relaxed);
        while cpu_idx + 1 > cur {
            match CPUS.compare_exchange_weak(cur, cpu_idx + 1, Ordering::AcqRel, Ordering::Relaxed) {
                Ok(_) => break,
                Err(actual) => cur = actual,
            }
        }
    }
}

pub fn init_secondary_cpu(cpu_idx: usize, mpidr: u64) {
    unsafe { asm!("msr tpidr_el1, {}", in(reg) cpu_idx as u64, options(nomem, nostack)) };
    let aff = mpidr & AFFINITY_MASK;
    register_secondary_cpu(cpu_idx, aff);
    if USE_GICV3.load(Ordering::Acquire) {
        unsafe { gicv3_init_cpu(aff) };
    } else if GICD_BASE.load(Ordering::Acquire) != 0 {
        unsafe { gicv2_init_cpu(cpu_idx) };
    }
}

pub fn cpu_index() -> usize {
    let idx: u64;
    unsafe { asm!("mrs {}, tpidr_el1", out(reg) idx, options(nomem, nostack, preserves_flags)) };
    idx as usize
}

pub fn cpu_count() -> usize {
    CPUS.load(Ordering::Acquire)
}

fn rearm_timer() {
    let ticks = TIMER_TICKS_PER_IRQ.load(Ordering::Relaxed).max(1);
    unsafe {
        asm!(
            "msr cntv_tval_el0, {ticks}",
            "mov {ctl}, #1",
            "msr cntv_ctl_el0, {ctl}",
            "isb",
            ticks = in(reg) ticks,
            ctl = out(reg) _,
            options(nomem, nostack),
        );
    }
}

pub fn start_timer(hz: u32) {
    let ticks = (CNT_FREQ.load(Ordering::Relaxed).max(1000) / (hz.max(1) as u64)).max(1);
    TIMER_TICKS_PER_IRQ.store(ticks, Ordering::Relaxed);
    rearm_timer();
}

pub fn tsc_mhz() -> u64 {
    (CNT_FREQ.load(Ordering::Relaxed) / 1_000_000).max(1)
}

pub fn now_us() -> u64 {
    let delta = crate::arch::rdtsc().wrapping_sub(BOOT_CNT.load(Ordering::Relaxed));
    let freq = CNT_FREQ.load(Ordering::Relaxed).max(1) as u128;
    ((delta as u128 * 1_000_000) / freq) as u64
}

pub fn delay_us(us: u64) {
    let freq = CNT_FREQ.load(Ordering::Relaxed) as u128;
    let ticks = ((freq * us as u128) / 1_000_000) as u64;
    let start = crate::arch::rdtsc();
    while crate::arch::rdtsc().wrapping_sub(start) < ticks {
        core::hint::spin_loop();
    }
}

pub fn wake_cpu(index: usize) {
    send_sgi(index, 0);
}

pub fn send_sgi(index: usize, intid: u8) {
    if index >= MAX_CPUS {
        return;
    }
    if USE_GICV3.load(Ordering::Relaxed) {
        let mpidr = CPU_MPIDRS[index].load(Ordering::Acquire);
        if mpidr == u64::MAX || !crate::arch::tables::sgi1r_reaches(mpidr, RANGE_SELECTOR.load(Ordering::Relaxed)) {
            return;
        }
        let val = crate::arch::tables::sgi1r_for_mpidr(mpidr, intid);
        unsafe {
            asm!(
                "dsb ishst",
                "msr s3_0_c12_c11_5, {val}",
                "isb",
                val = in(reg) val,
                options(nostack),
            );
        }
    } else {
        let gicd = GICD_BASE.load(Ordering::Relaxed);
        let mask = GICV2_TARGETS[index].load(Ordering::Acquire);
        if gicd == 0 || mask == 0 {
            return;
        }
        unsafe {
            asm!("dsb ishst", options(nostack));
            write_u32(gicd + 0x0F00, ((mask as u32) << 16) | ((intid as u32) & 0xF));
        }
    }
}

fn dispatch_intid(intid: u32, from_el0: bool, pc: u64) {
    if intid == TIMER_GSIV.load(Ordering::Relaxed) {
        rearm_timer();
        crate::sched::tick_shared_clock();
        let cpu = cpu_index();
        if cpu == 0 {
            crate::arch::TICKS.fetch_add(1, Ordering::Relaxed);
        }
        crate::profile::sample(from_el0, pc);
        let (idle, pid) = crate::sched::charged();
        crate::load::tick(cpu, idle, from_el0, pid);
    } else if intid == 1 {
        unsafe { asm!("dsb ish", "tlbi vmalle1is", "dsb ish", "isb", options(nostack)) };
        crate::paging::flush_done();
    }
}

const WAKE_SGI: u32 = 0;
static SEEN_TERMINATIONS: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];

fn should_preempt_el0(intid: u32) -> bool {
    let timer_gsiv = TIMER_GSIV.load(Ordering::Relaxed);
    let ended = intid == timer_gsiv && {
        let now = otw_vm::win32::kobj::TERMINATIONS.load(Ordering::Relaxed);
        let seen = &SEEN_TERMINATIONS[cpu_index().min(MAX_CPUS - 1)];
        seen.swap(now, Ordering::Relaxed) != now
    };
    intid == WAKE_SGI || ended || (intid == timer_gsiv && crate::sched::tick_gives_way())
}

pub fn handle_irq(from_el0: bool, pc: u64) -> bool {
    let intid = if USE_GICV3.load(Ordering::Relaxed) {
        let iar: u64;
        unsafe { asm!("mrs {}, s3_0_c12_c12_0", out(reg) iar, options(nostack)) };
        let intid = (iar & 0xFF_FFFF) as u32;
        if intid >= 1020 {
            return false;
        }
        dispatch_intid(intid, from_el0, pc);
        unsafe { asm!("msr s3_0_c12_c12_1, {}", "isb", in(reg) iar, options(nostack)) };
        intid
    } else {
        let gicc = GICC_BASE.load(Ordering::Relaxed);
        if gicc == 0 {
            return false;
        }
        let iar = unsafe { read_u32(gicc + 0x000C) };
        let intid = iar & 0x3FF;
        if intid >= 1020 {
            return false;
        }
        dispatch_intid(intid, from_el0, pc);
        unsafe { write_u32(gicc + 0x0010, iar) };
        intid
    };
    from_el0 && should_preempt_el0(intid)
}
