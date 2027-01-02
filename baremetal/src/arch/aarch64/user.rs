//! Running ARM64 program code in `EL0t` user mode, and returning to `EL1h`.
//!
//! `run` enters `EL0t` with a program's GPR, `SP_EL0`, `PC`, `NZCV`, `FPCR`/`FPSR`,
//! and `Q0..Q31` SIMD state, preserving the active thread's 64-bit TEB in `X18`,
//! and returns when `EL0` raises a synchronous exception (`svc`, page/DEP fault,
//! `brk`, illegal instruction) or a preempting timer/wake IRQ. Entries nest on
//! `SP_EL1` via `Task::entry_rsp` with zero per-CPU TSS updates needed.

use core::arch::global_asm;

use crate::arch::vectors::Frame;

#[repr(u64)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UserExit {
    Sync = 1,
    Preempt = 2,
}

#[repr(C, align(64))]
pub struct UserRegs {
    pub x: [u64; 31],
    pub sp: u64,
    pub pc: u64,
    pub pstate: u64,
    pub esr: u64,
    pub far: u64,
    pub exit_kind: u64,
    pub fpcr: u64,
    pub fpsr: u64,
    pub _pad: u64,
    pub q: [[u8; 16]; 32],
    /// A thread of an x86 program (#1323): its CPU, which the x86
    /// interpreter runs in place of `run` (none of the above is used).
    pub x86: Option<alloc::boxed::Box<crate::process::x86::Thread>>,
}

impl UserRegs {
    pub fn new(_x64: bool, pc: u64, sp: u64) -> Self {
        Self {
            x: [0; 31],
            sp,
            pc,
            pstate: 0,
            esr: 0,
            far: 0,
            exit_kind: 0,
            fpcr: 0,
            fpsr: 0,
            _pad: 0,
            q: [[0; 16]; 32],
            x86: None,
        }
    }
}

global_asm!(
    ".text",
    ".balign 16",
    ".global otw_enter_user",
    "otw_enter_user:",
    "mrs x3, daif",
    "msr daifset, #0xf",
    "sub sp, sp, #208",
    "ldr x2, [x1]",
    "stp x0, x2, [sp, #0]",
    "stp x1, x3, [sp, #16]",
    "stp x18, x19, [sp, #32]",
    "stp x20, x21, [sp, #48]",
    "stp x22, x23, [sp, #64]",
    "stp x24, x25, [sp, #80]",
    "stp x26, x27, [sp, #96]",
    "stp x28, x29, [sp, #112]",
    "stp x30, xzr, [sp, #128]",
    "stp d8, d9, [sp, #144]",
    "stp d10, d11, [sp, #160]",
    "stp d12, d13, [sp, #176]",
    "stp d14, d15, [sp, #192]",
    "mov x2, sp",
    "str x2, [x1]",
    "ldp x2, x3, [x0, #296]",
    "msr fpcr, x2",
    "msr fpsr, x3",
    "ldp q0, q1, [x0, #320]",
    "ldp q2, q3, [x0, #352]",
    "ldp q4, q5, [x0, #384]",
    "ldp q6, q7, [x0, #416]",
    "ldp q8, q9, [x0, #448]",
    "ldp q10, q11, [x0, #480]",
    "ldp q12, q13, [x0, #512]",
    "ldp q14, q15, [x0, #544]",
    "ldp q16, q17, [x0, #576]",
    "ldp q18, q19, [x0, #608]",
    "ldp q20, q21, [x0, #640]",
    "ldp q22, q23, [x0, #672]",
    "ldp q24, q25, [x0, #704]",
    "ldp q26, q27, [x0, #736]",
    "ldp q28, q29, [x0, #768]",
    "ldp q30, q31, [x0, #800]",
    "ldr x2, [x0, #248]",
    "msr sp_el0, x2",
    "ldp x2, x3, [x0, #256]",
    "msr elr_el1, x2",
    "and x3, x3, #0xf0000000",
    "msr spsr_el1, x3",
    "ldp x2, x3, [x0, #16]",
    "ldp x4, x5, [x0, #32]",
    "ldp x6, x7, [x0, #48]",
    "ldp x8, x9, [x0, #64]",
    "ldp x10, x11, [x0, #80]",
    "ldp x12, x13, [x0, #96]",
    "ldp x14, x15, [x0, #112]",
    "ldp x16, x17, [x0, #128]",
    "ldp x18, x19, [x0, #144]",
    "ldp x20, x21, [x0, #160]",
    "ldp x22, x23, [x0, #176]",
    "ldp x24, x25, [x0, #192]",
    "ldp x26, x27, [x0, #208]",
    "ldp x28, x29, [x0, #224]",
    "ldr x30, [x0, #240]",
    "ldr x1, [x0, #8]",
    "ldr x0, [x0, #0]",
    "eret",
    "",
    ".balign 16",
    ".global otw_leave_user",
    "otw_leave_user:",
    "msr daifset, #0xf",
    "mov sp, x0",
    "ldr x2, [sp, #8]",
    "ldp x1, x3, [sp, #16]",
    "str x2, [x1]",
    "msr fpcr, xzr",
    "ldp d8, d9, [sp, #144]",
    "ldp d10, d11, [sp, #160]",
    "ldp d12, d13, [sp, #176]",
    "ldp d14, d15, [sp, #192]",
    "ldp x18, x19, [sp, #32]",
    "ldp x20, x21, [sp, #48]",
    "ldp x22, x23, [sp, #64]",
    "ldp x24, x25, [sp, #80]",
    "ldp x26, x27, [sp, #96]",
    "ldp x28, x29, [sp, #112]",
    "ldr x30, [sp, #128]",
    "add sp, sp, #208",
    "msr daif, x3",
    "isb",
    "ret",
);

extern "C" {
    // (`regs`: a `UserRegs`, whose registers the assembly reads and writes.)
    fn otw_enter_user(regs: *mut u8, slot: *mut u64);
    fn otw_leave_user(saved_sp: u64) -> !;
}

pub fn run(regs: &mut UserRegs) {
    crate::sched::refresh_shared_clock();
    let task = crate::sched::current();
    if task.cr3 != 0 {
        crate::paging::activate_root(task.cr3);
    }
    if regs.x[18] == 0 && task.teb != 0 {
        regs.x[18] = task.teb;
    }
    unsafe { otw_enter_user(regs as *mut UserRegs as *mut u8, &mut task.entry_rsp) };
}

pub fn leave(frame: &Frame, simd: *const u8, kind: UserExit) -> ! {
    let saved_sp = crate::sched::current().entry_rsp;
    assert!(saved_sp != 0, "user::leave without active user frame");
    let regs = unsafe { &mut **(saved_sp as *const *mut UserRegs) };
    regs.x = frame.x;
    regs.sp = frame.sp_el0;
    regs.pc = frame.elr;
    regs.pstate = frame.spsr;
    regs.esr = frame.esr;
    regs.far = frame.far;
    regs.exit_kind = kind as u64;
    regs.fpcr = frame.fpcr;
    regs.fpsr = frame.fpsr;
    unsafe { core::ptr::copy_nonoverlapping(simd, regs.q.as_mut_ptr() as *mut u8, 512) };
    unsafe { otw_leave_user(saved_sp) }
}

const _: () = {
    assert!(core::mem::offset_of!(UserRegs, x) == 0);
    assert!(core::mem::offset_of!(UserRegs, sp) == 248);
    assert!(core::mem::offset_of!(UserRegs, pc) == 256);
    assert!(core::mem::offset_of!(UserRegs, pstate) == 264);
    assert!(core::mem::offset_of!(UserRegs, esr) == 272);
    assert!(core::mem::offset_of!(UserRegs, far) == 280);
    assert!(core::mem::offset_of!(UserRegs, exit_kind) == 288);
    assert!(core::mem::offset_of!(UserRegs, fpcr) == 296);
    assert!(core::mem::offset_of!(UserRegs, fpsr) == 304);
    assert!(core::mem::offset_of!(UserRegs, q) == 320);
    // (`x86` after the registers the assembly loads and saves.)
    assert!(core::mem::offset_of!(UserRegs, x86) == 832);
};
