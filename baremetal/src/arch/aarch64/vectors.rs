//! AArch64 EL1 exception vector table (`VBAR_EL1`, 2 KiB-aligned, 16 x 128-byte
//! entries), full GPR + `SP_EL0`/syndrome + `FPCR`/`FPSR` + `Q0..Q31` SIMD
//! save/restore, `EL0` exit/preemption routing, IRQ dispatch, and fatal
//! synchronous/FIQ/SError diagnostics.

use core::arch::{asm, global_asm};

/// Saved general-purpose, exception, and FP control/status registers at the
/// base of the 816-byte exception frame (`[sp, #0..#304]`, followed by `q0..q31`
/// at `[sp, #304..#816]`).
#[repr(C)]
pub struct Frame {
    pub x: [u64; 31],
    pub sp_el0: u64,
    pub elr: u64,
    pub spsr: u64,
    pub esr: u64,
    pub far: u64,
    pub fpcr: u64,
    pub fpsr: u64,
}

const _: () = assert!(core::mem::size_of::<Frame>() == 304);

global_asm!(
    ".balign 2048",
    ".global otw_aarch64_vectors",
    "otw_aarch64_vectors:",
    // Slot 0: el1t_sync
    ".balign 128",
    "sub sp, sp, #816",
    "stp x0, x1, [sp, #0]",
    "mov x1, #0",
    "b otw_vector_common",
    // Slot 1: el1t_irq
    ".balign 128",
    "sub sp, sp, #816",
    "stp x0, x1, [sp, #0]",
    "mov x1, #1",
    "b otw_vector_common",
    // Slot 2: el1t_fiq
    ".balign 128",
    "sub sp, sp, #816",
    "stp x0, x1, [sp, #0]",
    "mov x1, #2",
    "b otw_vector_common",
    // Slot 3: el1t_serror
    ".balign 128",
    "sub sp, sp, #816",
    "stp x0, x1, [sp, #0]",
    "mov x1, #3",
    "b otw_vector_common",
    // Slot 4: el1h_sync
    ".balign 128",
    "sub sp, sp, #816",
    "stp x0, x1, [sp, #0]",
    "mov x1, #4",
    "b otw_vector_common",
    // Slot 5: el1h_irq
    ".balign 128",
    "sub sp, sp, #816",
    "stp x0, x1, [sp, #0]",
    "mov x1, #5",
    "b otw_vector_common",
    // Slot 6: el1h_fiq
    ".balign 128",
    "sub sp, sp, #816",
    "stp x0, x1, [sp, #0]",
    "mov x1, #6",
    "b otw_vector_common",
    // Slot 7: el1h_serror
    ".balign 128",
    "sub sp, sp, #816",
    "stp x0, x1, [sp, #0]",
    "mov x1, #7",
    "b otw_vector_common",
    // Slot 8: el0_64_sync
    ".balign 128",
    "sub sp, sp, #816",
    "stp x0, x1, [sp, #0]",
    "mov x1, #8",
    "b otw_vector_common",
    // Slot 9: el0_64_irq
    ".balign 128",
    "sub sp, sp, #816",
    "stp x0, x1, [sp, #0]",
    "mov x1, #9",
    "b otw_vector_common",
    // Slot 10: el0_64_fiq
    ".balign 128",
    "sub sp, sp, #816",
    "stp x0, x1, [sp, #0]",
    "mov x1, #10",
    "b otw_vector_common",
    // Slot 11: el0_64_serror
    ".balign 128",
    "sub sp, sp, #816",
    "stp x0, x1, [sp, #0]",
    "mov x1, #11",
    "b otw_vector_common",
    // Slot 12: el0_32_sync
    ".balign 128",
    "sub sp, sp, #816",
    "stp x0, x1, [sp, #0]",
    "mov x1, #12",
    "b otw_vector_common",
    // Slot 13: el0_32_irq
    ".balign 128",
    "sub sp, sp, #816",
    "stp x0, x1, [sp, #0]",
    "mov x1, #13",
    "b otw_vector_common",
    // Slot 14: el0_32_fiq
    ".balign 128",
    "sub sp, sp, #816",
    "stp x0, x1, [sp, #0]",
    "mov x1, #14",
    "b otw_vector_common",
    // Slot 15: el0_32_serror
    ".balign 128",
    "sub sp, sp, #816",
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
    "mrs x2, fpcr",
    "mrs x3, fpsr",
    "stp x2, x3, [sp, #288]",
    "msr fpcr, xzr",
    "stp q0, q1, [sp, #304]",
    "stp q2, q3, [sp, #336]",
    "stp q4, q5, [sp, #368]",
    "stp q6, q7, [sp, #400]",
    "stp q8, q9, [sp, #432]",
    "stp q10, q11, [sp, #464]",
    "stp q12, q13, [sp, #496]",
    "stp q14, q15, [sp, #528]",
    "stp q16, q17, [sp, #560]",
    "stp q18, q19, [sp, #592]",
    "stp q20, q21, [sp, #624]",
    "stp q22, q23, [sp, #656]",
    "stp q24, q25, [sp, #688]",
    "stp q26, q27, [sp, #720]",
    "stp q28, q29, [sp, #752]",
    "stp q30, q31, [sp, #784]",
    "mov x0, sp",
    "bl {handler}",
    "ldp q0, q1, [sp, #304]",
    "ldp q2, q3, [sp, #336]",
    "ldp q4, q5, [sp, #368]",
    "ldp q6, q7, [sp, #400]",
    "ldp q8, q9, [sp, #432]",
    "ldp q10, q11, [sp, #464]",
    "ldp q12, q13, [sp, #496]",
    "ldp q14, q15, [sp, #528]",
    "ldp q16, q17, [sp, #560]",
    "ldp q18, q19, [sp, #592]",
    "ldp q20, q21, [sp, #624]",
    "ldp q22, q23, [sp, #656]",
    "ldp q24, q25, [sp, #688]",
    "ldp q26, q27, [sp, #720]",
    "ldp q28, q29, [sp, #752]",
    "ldp q30, q31, [sp, #784]",
    "ldp x2, x3, [sp, #288]",
    "msr fpcr, x2",
    "msr fpsr, x3",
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
    "add sp, sp, #816",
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

/// An interrupt in kernel code: if the running task is a thread of a
/// process given up that may stop where it stands
/// (`runner::stops_where_interrupted`), the exception returns into
/// `runner::stop_interrupted` instead, with the stack pointer the code
/// interrupted had (16-byte aligned: the frame below it is no longer
/// needed once restored) and interrupts on as they were.
fn stop_if_given_up(frame: &mut Frame) {
    const IRQ_MASKED: u64 = 1 << 7;
    let sp = frame as *const Frame as u64 + 816;
    if !crate::runner::stops_where_interrupted(sp, frame.spsr & IRQ_MASKED == 0) {
        return;
    }
    frame.elr = crate::runner::stop_interrupted as *const () as u64;
    // No caller to go back to.
    frame.x[29] = 0;
    frame.x[30] = 0;
}

extern "C" fn handle_vector(frame: &mut Frame, slot: u64) {
    // The kernel is stopping on another CPU (#28): this one halts.
    if crate::crash::STOPPED.load(core::sync::atomic::Ordering::Relaxed) && matches!(slot, 1 | 5 | 9 | 13) {
        crate::arch::halt_forever();
    }
    let simd = unsafe { (frame as *const Frame as *const u8).add(core::mem::size_of::<Frame>()) };
    match slot {
        1 | 5 => {
            crate::apic::handle_irq(false, frame.elr);
            // In OTW's code (a program's call): a thread of a process
            // given up stops here rather than go on (#572). (The kernel
            // runs on SP_EL1: slot 5.)
            if slot == 5 {
                stop_if_given_up(frame);
            }
        }
        8 | 12 | 14 | 15 => crate::user::leave(frame, simd, crate::user::UserExit::Sync),
        9 | 13 => {
            if crate::apic::handle_irq(true, frame.elr) {
                crate::user::leave(frame, simd, crate::user::UserExit::Preempt);
            }
        }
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
            // The stack as it was: above the frame the vector saved
            // (816 bytes with the SIMD registers).
            let sp = frame as *const Frame as u64 + 816;
            crate::fatal_at(
                &alloc::format!("{slot_name} ({ec_name}, EC={ec:#04x}, ISS={iss:#x}) at {:#x}, FAR={:#x}", frame.elr, frame.far),
                crate::crash::Where::Arm64 { x: frame.x, sp, elr: frame.elr, esr: frame.esr, far: frame.far },
            );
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
