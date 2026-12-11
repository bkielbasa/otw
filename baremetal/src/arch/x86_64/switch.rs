//! Kernel task context switching on x86_64.

use core::arch::global_asm;

// otw_switch(save: *mut u64 /* rdi */, load: u64 /* rsi */): save the
// callee-saved registers and the stack pointer, continue on the other
// stack.
global_asm!(
    ".global otw_switch",
    "otw_switch:",
    "push rbx", "push rbp", "push r12", "push r13", "push r14", "push r15",
    "mov [rdi], rsp",
    "mov rsp, rsi",
    "pop r15", "pop r14", "pop r13", "pop r12", "pop rbp", "pop rbx",
    "ret",
    "",
    // A new task starts here, its Task in r12.
    ".global otw_task_entry",
    "otw_task_entry:",
    "mov rdi, r12",
    "call {main}",
    "ud2",
    main = sym task_entry,
);

extern "sysv64" fn task_entry(task: *mut crate::sched::Task) -> ! {
    crate::sched::task_main(task)
}

extern "sysv64" {
    pub fn otw_switch(save: *mut u64, load: u64);
    pub fn otw_task_entry();
}

/// Prepare a fresh kernel stack (whose 16-byte-aligned top is `top`) so that
/// the first `otw_switch` into it starts `otw_task_entry` with `task`.
/// Returns the initial stack pointer to store in the task.
pub unsafe fn init_task_stack(top: u64, task: u64) -> u64 {
    // What otw_switch pops: r15, r14, r13, r12 (the task), rbp, rbx,
    // then returns to the entry, whose `call` must find RSP 16-byte
    // aligned so that the callee starts at 8 past a multiple of 16, as
    // the ABI wants (#289: SSE code, built for the kernel's own target,
    // keeps 16-byte values on the stack with movaps). Nine slots, the
    // last one padding: after the six pops and the `ret`, RSP is
    // `top - 16`.
    let frame = task_frame(top) as *mut u64;
    let values = [0, 0, 0, task, 0, 0, otw_task_entry as *const () as u64, 0];
    for (i, value) in values.iter().enumerate() {
        *frame.add(i) = *value;
    }
    frame as u64
}

/// Where a fresh task's first frame goes, under the 16-byte-aligned `top`
/// (see `init_task_stack`).
const fn task_frame(top: u64) -> u64 {
    top - 9 * 8
}
