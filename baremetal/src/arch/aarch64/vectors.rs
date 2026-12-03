//! AArch64 EL1 exception vector table (`VBAR_EL1`, 2 KiB-aligned, 16 x 128-byte
//! entries), full GPR + `SP_EL0`/syndrome + `Q0..Q31` SIMD save/restore, IRQ
//! dispatch, and fatal synchronous/FIQ/SError diagnostics.

use core::arch::{asm, global_asm};


/// Saved general-purpose and exception registers at the base of the 800-byte
/// exception frame (`[sp, #0..#288]`, followed by `q0..q31` at `[sp, #288..#800]`).
#[repr(C)]
pub struct Frame {
    pub x: [u64; 31],
    pub sp_el0: u64,
    pub elr: u64,
    pub spsr: u64,
    pub esr: u64,
    pub far: u64,
}

const _: () = assert!(core::mem::size_of::<Frame>() == 288);

global_asm!(
    ".balign 2048",
    ".global otw_aarch64_vectors",
    "otw_aarch64_vectors:",
    // Slot 0: el1t_sync
    ".balign 128",
    "sub sp, sp, #800",
    "stp x0, x1, [sp, #0]",
    "mov x1, #0",
    "b otw_vector_common",
    // Slot 1: el1t_irq
    ".balign 128",
    "sub sp, sp, #800",
    "stp x0, x1, [sp, #0]",
    "mov x1, #1",
    "b otw_vector_common",
    // Slot 2: el1t_fiq
    ".balign 128",
    "sub sp, sp, #800",
    "stp x0, x1, [sp, #0]",
    "mov x1, #2",
    "b otw_vector_common",
    // Slot 3: el1t_serror
    ".balign 128",
    "sub sp, sp, #800",
    "stp x0, x1, [sp, #0]",
    "mov x1, #3",
    "b otw_vector_common",
    // Slot 4: el1h_sync
    ".balign 128",
    "sub sp, sp, #800",
    "stp x0, x1, [sp, #0]",
    "mov x1, #4",
    "b otw_vector_common",
    // Slot 5: el1h_irq
    ".balign 128",
    "sub sp, sp, #800",
    "stp x0, x1, [sp, #0]",
    "mov x1, #5",
    "b otw_vector_common",
    // Slot 6: el1h_fiq
    ".balign 128",
    "sub sp, sp, #800",
    "stp x0, x1, [sp, #0]",
    "mov x1, #6",
    "b otw_vector_common",
    // Slot 7: el1h_serror
    ".balign 128",
    "sub sp, sp, #800",
    "stp x0, x1, [sp, #0]",
    "mov x1, #7",
    "b otw_vector_common",
    // Slot 8: el0_64_sync
    ".balign 128",
    "sub sp, sp, #800",
    "stp x0, x1, [sp, #0]",
    "mov x1, #8",
    "b otw_vector_common",
    // Slot 9: el0_64_irq
    ".balign 128",
    "sub sp, sp, #800",
    "stp x0, x1, [sp, #0]",
    "mov x1, #9",
    "b otw_vector_common",
    // Slot 10: el0_64_fiq
    ".balign 128",
    "sub sp, sp, #800",
    "stp x0, x1, [sp, #0]",
    "mov x1, #10",
    "b otw_vector_common",
    // Slot 11: el0_64_serror
    ".balign 128",
    "sub sp, sp, #800",
    "stp x0, x1, [sp, #0]",
    "mov x1, #11",
    "b otw_vector_common",
    // Slot 12: el0_32_sync
    ".balign 128",
    "sub sp, sp, #800",
    "stp x0, x1, [sp, #0]",
    "mov x1, #12",
    "b otw_vector_common",
    // Slot 13: el0_32_irq
    ".balign 128",
    "sub sp, sp, #800",
    "stp x0, x1, [sp, #0]",
    "mov x1, #13",
    "b otw_vector_common",
    // Slot 14: el0_32_fiq
    ".balign 128",
    "sub sp, sp, #800",
    "stp x0, x1, [sp, #0]",
    "mov x1, #14",
    "b otw_vector_common",
    // Slot 15: el0_32_serror
    ".balign 128",
    "sub sp, sp, #800",
    "stp x0, x1, [sp, #0]",
    "mov x1, #15",
    "b otw_vector_common",
    "",
    "otw_vector_common:",
    "stp x2, x3, [sp, #16]",
    "stp x4, x5, [sp, #32]",
    "stp x6, x7, [sp, #48]",
    "stp x8, x9, [sp, #64]",
    "stp x10, x11, [sp, #80]",
    "stp x12, x13, [sp, #96]",
    "stp x14, x15, [sp, #112]",
    "stp x16, x17, [sp, #128]",
    "stp x18, x19, [sp, #144]",
    "stp x20, x21, [sp, #160]",
    "stp x22, x23, [sp, #176]",
    "stp x24, x25, [sp, #192]",
    "stp x26, x27, [sp, #208]",
    "stp x28, x29, [sp, #224]",
    "mrs x0, sp_el0",
    "stp x30, x0, [sp, #240]",
    "mrs x2, elr_el1",
    "mrs x3, spsr_el1",
    "stp x2, x3, [sp, #256]",
    "mrs x2, esr_el1",
    "mrs x3, far_el1",
    "stp x2, x3, [sp, #272]",
    "stp q0, q1, [sp, #288]",
    "stp q2, q3, [sp, #320]",
    "stp q4, q5, [sp, #352]",
    "stp q6, q7, [sp, #384]",
    "stp q8, q9, [sp, #416]",
    "stp q10, q11, [sp, #448]",
    "stp q12, q13, [sp, #480]",
    "stp q14, q15, [sp, #512]",
    "stp q16, q17, [sp, #544]",
    "stp q18, q19, [sp, #576]",
    "stp q20, q21, [sp, #608]",
    "stp q22, q23, [sp, #640]",
    "stp q24, q25, [sp, #672]",
    "stp q26, q27, [sp, #704]",
    "stp q28, q29, [sp, #736]",
    "stp q30, q31, [sp, #768]",
    "mov x0, sp",
    "bl {handler}",
    "ldp q0, q1, [sp, #288]",
    "ldp q2, q3, [sp, #320]",
    "ldp q4, q5, [sp, #352]",
    "ldp q6, q7, [sp, #384]",
    "ldp q8, q9, [sp, #416]",
    "ldp q10, q11, [sp, #448]",
    "ldp q12, q13, [sp, #480]",
    "ldp q14, q15, [sp, #512]",
    "ldp q16, q17, [sp, #544]",
    "ldp q18, q19, [sp, #576]",
    "ldp q20, q21, [sp, #608]",
    "ldp q22, q23, [sp, #640]",
    "ldp q24, q25, [sp, #672]",
    "ldp q26, q27, [sp, #704]",
    "ldp q28, q29, [sp, #736]",
    "ldp q30, q31, [sp, #768]",
    "ldp x2, x3, [sp, #256]",
    "msr elr_el1, x2",
    "msr spsr_el1, x3",
    "ldp x30, x0, [sp, #240]",
    "msr sp_el0, x0",
    "ldp x28, x29, [sp, #224]",
    "ldp x26, x27, [sp, #208]",
    "ldp x24, x25, [sp, #192]",
    "ldp x22, x23, [sp, #176]",
    "ldp x20, x21, [sp, #160]",
    "ldp x18, x19, [sp, #144]",
    "ldp x16, x17, [sp, #128]",
    "ldp x14, x15, [sp, #112]",
    "ldp x12, x13, [sp, #96]",
    "ldp x10, x11, [sp, #80]",
    "ldp x8, x9, [sp, #64]",
    "ldp x6, x7, [sp, #48]",
    "ldp x4, x5, [sp, #32]",
    "ldp x2, x3, [sp, #16]",
    "ldp x0, x1, [sp, #0]",
    "add sp, sp, #800",
    "eret",
    handler = sym handle_vector,
);

extern "C" {
    fn otw_aarch64_vectors();
}

const SLOT_NAMES: [&str; 16] = [
    "el1t_sync",
    "el1t_irq",
    "el1t_fiq",
    "el1t_serror",
    "el1h_sync",
    "el1h_irq",
    "el1h_fiq",
    "el1h_serror",
    "el0_64_sync",
    "el0_64_irq",
    "el0_64_fiq",
    "el0_64_serror",
    "el0_32_sync",
    "el0_32_irq",
    "el0_32_fiq",
    "el0_32_serror",
];

extern "C" fn handle_vector(frame: &mut Frame, slot: u64) {
    match slot {
        1 | 5 => crate::apic::handle_irq(false, frame.elr),
        9 | 13 => crate::apic::handle_irq(true, frame.elr),
        _ => {
            let cpu = crate::apic::cpu_index();
            let slot_name = SLOT_NAMES.get(slot as usize).copied().unwrap_or("unknown");
            let (ec_name, ec, iss) = super::tables::esr_summary(frame.esr);
            crate::log!(
                "OTW kernel: AArch64 exception on CPU {cpu}: slot {slot} ({slot_name}), EC={ec:#04x} ({ec_name}), ISS={iss:#09x}"
            );
            crate::log!(
                "  ELR={:#018x} FAR={:#018x} SPSR={:#018x} SP_EL0={:#018x}",
                frame.elr,
                frame.far,
                frame.spsr,
                frame.sp_el0
            );
            for chunk in (0..30).step_by(3) {
                crate::log!(
                    "  x{:02}={:#018x} x{:02}={:#018x} x{:02}={:#018x}",
                    chunk,
                    frame.x[chunk],
                    chunk + 1,
                    frame.x[chunk + 1],
                    chunk + 2,
                    frame.x[chunk + 2]
                );
            }
            crate::log!("  x30={:#018x}", frame.x[30]);
            crate::fatal(&alloc::format!(
                "{slot_name} ({ec_name}, EC={ec:#04x}, ISS={iss:#x}) at {:#x}, FAR={:#x}",
                frame.elr,
                frame.far
            ));
        }
    }
}

/// Base virtual address of the 2 KiB-aligned EL1 vector table.
pub fn vbar_address() -> u64 {
    otw_aarch64_vectors as *const () as u64
}

/// Install `otw_aarch64_vectors` in `VBAR_EL1` on the calling CPU.
pub fn load_vbar() {
    let vbar = vbar_address();
    unsafe {
        asm!(
            "msr vbar_el1, {vbar}",
            "isb",
            vbar = in(reg) vbar,
            options(nostack, preserves_flags),
        );
    }
}
