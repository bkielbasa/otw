//! ARM64 (AArch64) CPU setup: EL2-to-EL1 transition, exception vectors
//! (`VBAR_EL1`), FP/SIMD enablement, kernel W^X + PAN protection, cache
//! maintenance, barriers, Generic Timer counter, and PSCI reset.

use alloc::boxed::Box;
use core::arch::asm;
use core::sync::atomic::AtomicU64;

mod switch;
pub mod tables;
pub mod vectors;

#[allow(unused_imports)]
pub use switch::{init_task_stack, otw_switch, otw_task_entry};
#[allow(unused_imports)]
pub use crate::paging::{load_page_attributes, map_device, page_table_root};
#[allow(unused_imports)]
pub use crate::protection::{CALLBACK_RETURN_VECTOR, SYSTEM_CALL_VECTOR};

/// Bytes kept for a program's floating-point and NEON registers (Q0..Q31 =
/// 512 bytes; FPCR/FPSR live separately or at the end when needed).
pub const VECTOR_STATE_SIZE: usize = 512;

/// Timer interrupts so far, on the first CPU.
#[allow(dead_code)]
pub static TICKS: AtomicU64 = AtomicU64::new(0);

/// Drop from EL2 to EL1h if the firmware entered the kernel in EL2, cleaning
/// the kernel image and active stack region to PoC before `eret` so EL1 sees
/// every write made with EL2 caches on while `SCTLR_EL1.C == 0`.
#[inline(never)]
pub fn drop_to_el1(stack_high: u64) {
    let current_el: u64;
    unsafe { asm!("mrs {}, CurrentEL", out(reg) current_el, options(nomem, nostack)) };
    let el = (current_el >> 2) & 3;
    if el == 2 {
        extern "C" {
            static __ImageBase: u8;
        }
        let image_base = core::ptr::addr_of!(__ImageBase) as usize;
        let u32_at = |a: usize| unsafe { core::ptr::read_unaligned(a as *const u32) };
        let pe = image_base + u32_at(image_base + 0x3C) as usize;
        let size = u32_at(pe + 24 + 56) as usize;
        let image_end = image_base + size;

        let ctr: u64;
        unsafe { asm!("mrs {}, ctr_el0", out(reg) ctr, options(nomem, nostack)) };
        let line = 4usize << ((ctr >> 16) & 0xF);
        let mask = !(line - 1);
        let img_start = image_base & mask;

        unsafe {
            let midr: u64;
            let mpidr: u64;
            let mut cnthctl: u64;
            asm!("mrs {}, midr_el1", out(reg) midr, options(nomem, nostack));
            asm!("mrs {}, mpidr_el1", out(reg) mpidr, options(nomem, nostack));
            asm!("msr vpidr_el2, {}", in(reg) midr, options(nomem, nostack));
            asm!("msr vmpidr_el2, {}", in(reg) mpidr, options(nomem, nostack));

            asm!("mrs {}, cnthctl_el2", out(reg) cnthctl, options(nomem, nostack));
            cnthctl |= 0b11;
            asm!("msr cnthctl_el2, {}", in(reg) cnthctl, options(nomem, nostack));
            asm!("msr cntvoff_el2, xzr", options(nomem, nostack));

            // Clear TFP (bit 10) while keeping architectural RES1 bits (E2H=0).
            let cptr: u64 = 0x33FF;
            asm!("msr cptr_el2, {}", in(reg) cptr, options(nomem, nostack));

            // EL1 executes AArch64 (HCR_EL2.RW = 1); do not route EL0/EL1 BRK to EL2.
            let hcr: u64 = 1u64 << 31;
            asm!("msr hcr_el2, {}", in(reg) hcr, options(nomem, nostack));
            asm!("msr mdcr_el2, xzr", options(nomem, nostack));

            // Enable GICv3 system register access at EL1 when present.
            let pfr0: u64;
            asm!("mrs {}, id_aa64pfr0_el1", out(reg) pfr0, options(nomem, nostack));
            if ((pfr0 >> 24) & 0xF) >= 1 {
                let mut sre: u64;
                asm!("mrs {}, s3_4_c12_c9_5", out(reg) sre, options(nomem, nostack));
                sre |= 0x9;
                asm!("msr s3_4_c12_c9_5, {}", "isb", in(reg) sre, options(nomem, nostack));
                asm!("msr s3_4_c12_c11_0, xzr", options(nomem, nostack));
            }

            // Architectural RES1 bits in SCTLR_EL1 with M=0, C=0, I=0 until
            // take_over_arm64 turns on the kernel MMU.
            // Enable EL1/EL0 FP/NEON before eret so +neon Rust code in EL1
            // never traps prior to enable_vector_state.
            let cpacr: u64 = 3 << 20;
            asm!("msr cpacr_el1, {}", in(reg) cpacr, options(nomem, nostack));

            let sctlr: u64 = 0x30D0_0800;
            asm!("msr sctlr_el1, {}", "isb", in(reg) sctlr, options(nomem, nostack));

            asm!(
                "2:",
                "cmp {cur}, {img_end}",
                "b.hs 3f",
                "dc civac, {cur}",
                "add {cur}, {cur}, {line}",
                "b 2b",
                "3:",
                "mov {stk_cur}, sp",
                "and {stk_cur}, {stk_cur}, {mask}",
                "5:",
                "cmp {stk_cur}, {stk_end}",
                "b.hs 6f",
                "dc civac, {stk_cur}",
                "add {stk_cur}, {stk_cur}, {line}",
                "b 5b",
                "6:",
                "dsb sy",
                "mov {tmp}, sp",
                "msr sp_el1, {tmp}",
                "mov {tmp}, #0x3c5",
                "msr spsr_el2, {tmp}",
                "adr {tmp}, 4f",
                "msr elr_el2, {tmp}",
                "isb",
                "eret",
                "4:",
                cur = inout(reg) img_start => _,
                img_end = in(reg) image_end,
                line = in(reg) line,
                mask = in(reg) mask,
                stk_cur = out(reg) _,
                stk_end = in(reg) stack_high as usize,
                tmp = out(reg) _,
                options(nostack),
            );
        }
    }

    enable_vector_state(true);
}

pub fn load_cpu_tables() -> u64 {
    0
}

pub fn register_tss(_slot: u64) {}

pub fn load_idt() {
    vectors::load_vbar();
}

#[allow(dead_code)]
pub fn load_idt_on_this_cpu() {
    vectors::load_vbar();
}

pub fn enable_vector_state(_boot: bool) {
    unsafe {
        let cpacr: u64 = 3u64 << 20;
        asm!("msr cpacr_el1, {}", in(reg) cpacr, options(nomem, nostack));
        // Allow EL0 reads of CNTFRQ_EL0, CNTVCT_EL0, and CNTPCT_EL0 while
        // keeping EL0 timer control registers (EL0VTEN/EL0PTEN) privileged.
        let mut cntkctl: u64;
        asm!("mrs {}, cntkctl_el1", out(reg) cntkctl, options(nomem, nostack));
        cntkctl = (cntkctl | 0b11) & !(0b11 << 8);
        asm!("msr cntkctl_el1, {}", "isb", in(reg) cntkctl, options(nomem, nostack));
    }
}

pub fn protect_kernel(boot: bool) {
    let mmfr1: u64;
    unsafe { asm!("mrs {}, id_aa64mmfr1_el1", out(reg) mmfr1, options(nomem, nostack)) };
    let has_pan = ((mmfr1 >> 20) & 0xF) != 0;

    if boot {
        let (image, size, sections) = kernel_image();
        crate::paging::protect_kernel_memory(image, size, &sections, true);
        let heap = Box::leak(Box::new(0u64)) as *const u64 as u64;
        let code = crate::paging::kernel_access(protect_kernel as *const () as u64);
        let constant = crate::paging::kernel_access(&VECTOR_STATE_SIZE as *const usize as u64);
        let data = crate::paging::kernel_access(heap);
        if code != Some((false, false)) || constant.is_none_or(|(w, _)| w) || data != Some((true, true)) {
            crate::log!("OTW kernel: kernel pages not as meant: code {code:?}, constant {constant:?}, heap {data:?}");
            crate::fatal("kernel memory protection");
        }
    }

    if has_pan {
        unsafe {
            let mut sctlr: u64;
            asm!("mrs {}, sctlr_el1", out(reg) sctlr, options(nomem, nostack));
            sctlr &= !(1u64 << 23);
            asm!("msr sctlr_el1, {}", "isb", in(reg) sctlr, options(nomem, nostack));
            asm!(".inst 0xd500419f", "isb", options(nomem, nostack));
        }
    }

    if boot {
        crate::log!(
            "OTW kernel: W^X (PXN/UXN/RO) on, PAN {}",
            if has_pan { "on" } else { "not available" }
        );
    }
}

fn kernel_image() -> (u64, u64, alloc::vec::Vec<(u64, u64, crate::protection::KernelPage)>) {
    extern "C" {
        static __ImageBase: u8;
    }
    let base = core::ptr::addr_of!(__ImageBase) as u64;
    let u32_at = |a: u64| unsafe { core::ptr::read_unaligned(a as *const u32) };
    let u16_at = |a: u64| unsafe { core::ptr::read_unaligned(a as *const u16) };
    let pe = base + u32_at(base + 0x3C) as u64;
    let count = u16_at(pe + 6) as u64;
    let optional = pe + 24;
    let alignment = u32_at(optional + 32) as u64;
    let size = u32_at(optional + 56) as u64;
    let first = optional + u16_at(pe + 20) as u64;
    let mut sections = alloc::vec::Vec::new();
    for i in 0..count.min(96) {
        let header = first + i * 40;
        let (virtual_size, offset) = (u32_at(header + 8) as u64, u32_at(header + 12) as u64);
        sections.push((
            offset,
            virtual_size.div_ceil(4096) * 4096,
            crate::protection::section_page(u32_at(header + 36)),
        ));
    }
    if alignment % 4096 != 0 {
        crate::log!("OTW kernel: sections aligned to {alignment:#x}; the image stays writable and runnable");
        sections = alloc::vec![(0, size, crate::protection::KernelPage::Mixed)];
    }
    (base, size.div_ceil(4096) * 4096, sections)
}

pub fn flush_icache_all() {
    extern "C" {
        static __ImageBase: u8;
    }
    let base = core::ptr::addr_of!(__ImageBase) as usize;
    let u32_at = |a: usize| unsafe { core::ptr::read_unaligned(a as *const u32) };
    let pe = base + u32_at(base + 0x3C) as usize;
    let size = u32_at(pe + 24 + 56) as usize;
    let ctr: u64;
    unsafe { asm!("mrs {}, ctr_el0", out(reg) ctr, options(nomem, nostack)) };
    let dline = 4usize << ((ctr >> 16) & 0xF);
    let mut addr = base & !(dline - 1);
    let end = base + size;
    while addr < end {
        unsafe { asm!("dc civac, {}", in(reg) addr, options(nostack)) };
        addr += dline;
    }
    unsafe {
        asm!("dsb ish", "ic ialluis", "dsb ish", "isb", options(nostack));
    }
}

pub fn enable_interrupts() {
    unsafe { asm!("msr daifclr, #2", "isb", options(nomem, nostack)) };
}

pub fn disable_interrupts() {
    unsafe { asm!("msr daifset, #2", "isb", options(nomem, nostack)) };
}

/// Whether interrupts (IRQs) are on: DAIF.I clear.
pub fn interrupts_enabled() -> bool {
    let daif: u64;
    unsafe { asm!("mrs {}, daif", out(reg) daif, options(nomem, nostack, preserves_flags)) };
    daif & (1 << 7) == 0
}

pub fn wait_for_interrupt() {
    unsafe { asm!("dsb sy", "wfi", "msr daifclr, #2", "isb", options(nomem, nostack)) };
}

pub fn halt_forever() -> ! {
    disable_interrupts();
    loop {
        unsafe { asm!("dsb sy", "wfi", options(nomem, nostack)) };
    }
}

#[allow(dead_code)]
pub fn dma_wmb() {
    unsafe { asm!("dsb sy", options(nostack)) };
}

#[allow(dead_code)]
pub fn dma_rmb() {
    unsafe { asm!("dmb ishld", options(nostack)) };
}

pub fn rdtsc() -> u64 {
    let v: u64;
    unsafe { asm!("mrs {}, cntvct_el0", out(reg) v, options(nomem, nostack)) };
    v
}

pub fn cpuid(leaf: u32, _subleaf: u32) -> [u32; 4] {
    if leaf == 0x8000_0002 {
        [u32::from_le_bytes(*b"ARM6"), u32::from_le_bytes([b'4', 0, 0, 0]), 0, 0]
    } else {
        [0; 4]
    }
}

pub fn spin_ms(ms: u64) {
    let mut freq: u64;
    unsafe { asm!("mrs {}, cntfrq_el0", out(reg) freq, options(nomem, nostack)) };
    if freq == 0 {
        freq = 1_000_000;
    }
    let ticks = (freq as u128 * ms as u128 / 1000) as u64;
    let start = rdtsc();
    while rdtsc().wrapping_sub(start) < ticks {
        core::hint::spin_loop();
    }
}

pub fn reset() -> ! {
    disable_interrupts();
    crate::smp::psci_system_reset();
    halt_forever()
}
