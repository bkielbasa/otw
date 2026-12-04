//! AArch64 PSCI 0.2+ SMP secondary CPU bring-up and system power control.

use alloc::boxed::Box;
use core::arch::{asm, global_asm};
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use crate::arch::tables::{PSCI_CPU_ON_64, PSCI_SYSTEM_OFF, PSCI_SYSTEM_RESET};

const SECONDARY_STACK_SIZE: usize = 512 * 1024;

static PSCI_COMPLIANT: AtomicBool = AtomicBool::new(false);
static PSCI_USE_HVC: AtomicBool = AtomicBool::new(false);
static NEXT_CPU_IDX: AtomicUsize = AtomicUsize::new(1);

pub fn init_psci(arm_boot: crate::acpi_tables::ArmBootArch) {
    PSCI_COMPLIANT.store(arm_boot.psci_compliant, Ordering::SeqCst);
    PSCI_USE_HVC.store(arm_boot.psci_use_hvc, Ordering::SeqCst);
}

fn psci_call(func: u64, arg0: u64, arg1: u64, arg2: u64) -> i64 {
    let ret: i64;
    unsafe {
        if PSCI_USE_HVC.load(Ordering::Relaxed) {
            asm!(
                "hvc #0",
                inout("x0") func => ret,
                inout("x1") arg0 => _,
                inout("x2") arg1 => _,
                inout("x3") arg2 => _,
                clobber_abi("C"),
                options(nostack),
            );
        } else {
            asm!(
                "smc #0",
                inout("x0") func => ret,
                inout("x1") arg0 => _,
                inout("x2") arg1 => _,
                inout("x3") arg2 => _,
                clobber_abi("C"),
                options(nostack),
            );
        }
    }
    ret
}

pub fn psci_system_off() {
    if PSCI_COMPLIANT.load(Ordering::Relaxed) {
        let _ = psci_call(PSCI_SYSTEM_OFF, 0, 0, 0);
    }
}

pub fn psci_system_reset() {
    if PSCI_COMPLIANT.load(Ordering::Relaxed) {
        let _ = psci_call(PSCI_SYSTEM_RESET, 0, 0, 0);
    }
}

#[repr(C, align(64))]
struct SecondaryBoot {
    boot_ttbr0: u64,
    ttbr1: u64,
    mair: u64,
    tcr: u64,
    sctlr: u64,
    stack_top: u64,
    rust_entry: u64,
    direct_base: u64,
    cpu_index: u64,
    mpidr: u64,
    started: AtomicU64,
}

const _: () = {
    assert!(core::mem::offset_of!(SecondaryBoot, boot_ttbr0) == 0);
    assert!(core::mem::offset_of!(SecondaryBoot, ttbr1) == 8);
    assert!(core::mem::offset_of!(SecondaryBoot, mair) == 16);
    assert!(core::mem::offset_of!(SecondaryBoot, tcr) == 24);
    assert!(core::mem::offset_of!(SecondaryBoot, sctlr) == 32);
    assert!(core::mem::offset_of!(SecondaryBoot, stack_top) == 40);
    assert!(core::mem::offset_of!(SecondaryBoot, rust_entry) == 48);
    assert!(core::mem::offset_of!(SecondaryBoot, direct_base) == 56);
    assert!(core::mem::offset_of!(SecondaryBoot, cpu_index) == 64);
    assert!(core::mem::offset_of!(SecondaryBoot, mpidr) == 72);
    assert!(core::mem::offset_of!(SecondaryBoot, started) == 80);
};

extern "C" {
    fn aarch64_secondary_entry();
}

global_asm!(
    ".text",
    ".balign 16",
    ".global aarch64_secondary_entry",
    "aarch64_secondary_entry:",
    "msr daifset, #0xf",
    "mov x19, x0",
    "mrs x1, CurrentEL",
    "lsr x1, x1, #2",
    "cmp x1, #2",
    "b.ne 2f",
    "mrs x1, midr_el1",
    "msr vpidr_el2, x1",
    "mrs x1, mpidr_el1",
    "msr vmpidr_el2, x1",
    "mrs x1, cnthctl_el2",
    "orr x1, x1, #3",
    "msr cnthctl_el2, x1",
    "msr cntvoff_el2, xzr",
    "mov x1, #0x33ff",
    "msr cptr_el2, x1",
    "mov x1, #(1 << 31)",
    "msr hcr_el2, x1",
    "msr mdcr_el2, xzr",
    "mrs x1, id_aa64pfr0_el1",
    "ubfx x1, x1, #24, #4",
    "cmp x1, #1",
    "b.lo 1f",
    "mrs x1, s3_4_c12_c9_5",
    "mov x2, #9",
    "orr x1, x1, x2",
    "msr s3_4_c12_c9_5, x1",
    "isb",
    "msr s3_4_c12_c11_0, xzr",
    "1:",
    "movz x1, #0x0800",
    "movk x1, #0x30d0, lsl #16",
    "msr sctlr_el1, x1",
    "mov x1, #0x3c5",
    "msr spsr_el2, x1",
    "adr x1, 2f",
    "msr elr_el2, x1",
    "isb",
    "eret",
    "2:",
    "mov x1, #(3 << 20)",
    "msr cpacr_el1, x1",
    "isb",
    "ldr x1, [x19, #16]",
    "msr mair_el1, x1",
    "ldr x1, [x19, #24]",
    "msr tcr_el1, x1",
    "ldr x1, [x19, #0]",
    "msr ttbr0_el1, x1",
    "ldr x1, [x19, #8]",
    "msr ttbr1_el1, x1",
    "isb",
    "tlbi vmalle1",
    "dsb ish",
    "isb",
    "ldr x1, [x19, #32]",
    "msr sctlr_el1, x1",
    "isb",
    "ldr x2, [x19, #40]",
    "mov sp, x2",
    "ldr x3, [x19, #56]",
    "add x0, x19, x3",
    "ldr x4, [x19, #48]",
    "br x4",
);

extern "C" fn secondary_rust_entry(boot: &SecondaryBoot) -> ! {
    crate::arch::load_idt_on_this_cpu();
    crate::arch::enable_vector_state(false);
    crate::paging::activate_root(crate::paging::page_table_root());
    let idx = boot.cpu_index as usize;
    crate::apic::init_secondary_cpu(idx, boot.mpidr);
    crate::arch::protect_kernel(false);
    crate::sched::init_this_cpu(true);
    crate::apic::start_timer(1000);
    boot.started.store(1, Ordering::Release);
    crate::arch::enable_interrupts();
    crate::sched::idle_loop()
}

fn clean_to_poc(va: usize, len: usize) {
    let ctr: u64;
    unsafe { asm!("mrs {}, ctr_el0", out(reg) ctr, options(nomem, nostack, preserves_flags)) };
    let line = 4usize << ((ctr >> 16) & 0xF);
    let mut cur = va & !(line - 1);
    let end = va + len;
    while cur < end {
        unsafe { asm!("dc civac, {}", in(reg) cur, options(nostack, preserves_flags)) };
        cur += line;
    }
    unsafe { asm!("dsb sy", options(nostack, preserves_flags)) };
}

pub fn start_others(machine: &crate::acpi::Machine) {
    init_psci(machine.arm_boot);
    if !machine.arm_boot.psci_compliant {
        crate::log!("OTW kernel: FADT reports no PSCI; staying on 1 CPU");
        return;
    }
    let boot_mpidr = crate::apic::read_mpidr_affinity();
    let entry_phys = crate::paging::to_physical(aarch64_secondary_entry as *const () as usize as u64);

    for gicc in &machine.gicc {
        let target_mpidr = gicc.mpidr & 0xFF_00FF_FFFF;
        if !gicc.enabled || target_mpidr == boot_mpidr {
            continue;
        }
        let idx = NEXT_CPU_IDX.load(Ordering::Relaxed);
        if idx >= crate::apic::MAX_CPUS {
            break;
        }
        let stack = Box::leak(alloc::vec![0u8; SECONDARY_STACK_SIZE].into_boxed_slice());
        let stack_top = ((stack.as_ptr() as usize + stack.len()) & !15) as u64;
        let boot = Box::leak(Box::new(SecondaryBoot {
            boot_ttbr0: crate::paging::boot_ttbr0(),
            ttbr1: crate::paging::kernel_ttbr1(),
            mair: crate::paging::mair_value(),
            tcr: crate::paging::tcr_value(),
            sctlr: crate::paging::sctlr_value(),
            stack_top,
            rust_entry: secondary_rust_entry as *const () as usize as u64,
            direct_base: crate::paging::DIRECT_BASE,
            cpu_index: idx as u64,
            mpidr: target_mpidr,
            started: AtomicU64::new(0),
        }));
        let boot_va = boot as *const SecondaryBoot as usize;
        let boot_phys = crate::paging::to_physical(boot_va as u64);
        clean_to_poc(boot_va, core::mem::size_of::<SecondaryBoot>());

        let rc = psci_call(PSCI_CPU_ON_64, target_mpidr, entry_phys, boot_phys);
        if rc != 0 && rc != -4 {
            crate::log!("OTW kernel: PSCI CPU_ON failed for MPIDR {target_mpidr:#x}: {rc}");
            continue;
        }
        NEXT_CPU_IDX.store(idx + 1, Ordering::Relaxed);

        let start = crate::apic::now_us();
        while boot.started.load(Ordering::Acquire) == 0 {
            if crate::apic::now_us().wrapping_sub(start) >= 200_000 {
                break;
            }
            core::hint::spin_loop();
        }
        if boot.started.load(Ordering::Acquire) == 0 {
            crate::log!("OTW kernel: secondary CPU {idx} (MPIDR {target_mpidr:#x}) timed out");
        }
    }
}
