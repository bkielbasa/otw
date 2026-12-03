//! Kernel task context switching on AArch64 (AAPCS64).

use core::arch::global_asm;

// otw_switch(save: *mut u64 /* x0 */, load: u64 /* x1 */):
// Save callee-saved GPRs x19..x30 (96 bytes) and lower 64 bits of SIMD
// registers d8..d15 (64 bytes) on a 160-byte (16-byte-aligned) stack frame,
// record the outgoing stack pointer at *save, switch to `load`, restore the
// incoming task's registers, and return via x30.
global_asm!(
    ".global otw_switch",
    "otw_switch:",
    "sub sp, sp, #160",
    "stp x19, x20, [sp, #0]",
    "stp x21, x22, [sp, #16]",
    "stp x23, x24, [sp, #32]",
    "stp x25, x26, [sp, #48]",
    "stp x27, x28, [sp, #64]",
    "stp x29, x30, [sp, #80]",
    "stp d8, d9, [sp, #96]",
    "stp d10, d11, [sp, #112]",
    "stp d12, d13, [sp, #128]",
    "stp d14, d15, [sp, #144]",
    "mov x2, sp",
    "str x2, [x0]",
    "mov sp, x1",
    "ldp d8, d9, [sp, #96]",
    "ldp d10, d11, [sp, #112]",
    "ldp d12, d13, [sp, #128]",
    "ldp d14, d15, [sp, #144]",
    "ldp x19, x20, [sp, #0]",
    "ldp x21, x22, [sp, #16]",
    "ldp x23, x24, [sp, #32]",
    "ldp x25, x26, [sp, #48]",
    "ldp x27, x28, [sp, #64]",
    "ldp x29, x30, [sp, #80]",
    "add sp, sp, #160",
    "ret",
    "",
    // A fresh task begins here with its `*mut Task` in x19 and a 16-byte-aligned SP.
    ".global otw_task_entry",
    "otw_task_entry:",
    "mov x0, x19",
    "bl {main}",
    "brk #1",
    main = sym task_entry,
);

extern "C" fn task_entry(task: *mut crate::sched::Task) -> ! {
    crate::sched::task_main(task)
}

extern "C" {
    pub fn otw_switch(save: *mut u64, load: u64);
    pub fn otw_task_entry();
}

/// Prepare a fresh kernel stack (whose top is rounded down to 16 bytes) so
/// that the first `otw_switch` into it branches via `x30` to `otw_task_entry`
/// with `task` in `x19`. Returns the initial stack pointer to store in the task.
pub unsafe fn init_task_stack(top: u64, task: u64) -> u64 {
    let top = top & !15;
    let frame = (top - 160) as *mut u64;
    for i in 0..20 {
        *frame.add(i) = 0;
    }
    *frame.add(0) = task;
    *frame.add(11) = otw_task_entry as *const () as u64;
    frame as u64
}
