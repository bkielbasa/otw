//! Model-specific registers read and written where the CPU may refuse
//! (#2271): `rdmsr` or `wrmsr` of a register the CPU does not have, or of
//! a value it does not take, is a general protection fault, which in
//! kernel code is the kernel's end. These two functions come back from it
//! instead and say so.
//!
//! How: each has exactly one instruction that may fault, at a label
//! (`otw_msr_read_at`, `otw_msr_write_at`), and a second way out
//! (`otw_msr_read_fault`, `otw_msr_write_fault`) that answers 0. The
//! interrupt handler, for vector 13 from kernel code at one of the two
//! labels (`recover`, asked before the kernel gives up), sets the saved
//! instruction pointer to that way out and returns: the stub restores
//! every register as it was at the fault and `iretq` goes on there, on
//! the same stack (the fault's frame holds the stack pointer of before,
//! and vector 13 has no stack of its own). The fault left nothing else
//! behind: the instruction did not run. `rdmsr` and `wrmsr` read only
//! ECX, EAX and EDX, all set just before, and the ways out use only RAX,
//! which the caller expects changed. Which fault is recovered is decided
//! by `otw_vm::kernel::cpu_speed::fault_resume`, tested on the host.

use core::arch::global_asm;
use core::sync::atomic::{AtomicU64, Ordering};

global_asm!(
    // (edi: the register, rsi: where its value goes) -> eax: 1 read, 0
    // faulted (nothing stored).
    ".global otw_msr_read",
    ".global otw_msr_read_at",
    ".global otw_msr_read_fault",
    "otw_msr_read:",
    "mov ecx, edi",
    "otw_msr_read_at:",
    "rdmsr",
    "shl rdx, 32",
    "or rax, rdx",
    "mov [rsi], rax",
    "mov eax, 1",
    "ret",
    "otw_msr_read_fault:",
    "xor eax, eax",
    "ret",
    // (edi: the register, rsi: the value) -> eax: 1 written, 0 faulted.
    ".global otw_msr_write",
    ".global otw_msr_write_at",
    ".global otw_msr_write_fault",
    "otw_msr_write:",
    "mov ecx, edi",
    "mov eax, esi",
    "mov rdx, rsi",
    "shr rdx, 32",
    "otw_msr_write_at:",
    "wrmsr",
    "mov eax, 1",
    "ret",
    "otw_msr_write_fault:",
    "xor eax, eax",
    "ret",
);

extern "sysv64" {
    fn otw_msr_read(register: u32, value: *mut u64) -> u32;
    fn otw_msr_write(register: u32, value: u64) -> u32;
    fn otw_msr_read_at();
    fn otw_msr_read_fault();
    fn otw_msr_write_at();
    fn otw_msr_write_fault();
}

/// Faults recovered so far (for the log).
pub static FAULTS: AtomicU64 = AtomicU64::new(0);

/// The register's value, or `None` if reading it faulted.
pub fn read(register: u32) -> Option<u64> {
    let mut value = 0u64;
    // SAFETY: the function reads one register into `value`; a fault is
    // recovered (`recover`).
    (unsafe { otw_msr_read(register, &mut value) } != 0).then_some(value)
}

/// Write the register: false if that faulted (nothing was written).
pub fn write(register: u32, value: u64) -> bool {
    // SAFETY: as `read`; what a register does is the caller's to know.
    unsafe { otw_msr_write(register, value) != 0 }
}

/// From the interrupt handler, for an exception: whether it was one of
/// the two guarded instructions faulting, which then goes on at its
/// function's "faulted" way out when the handler returns.
pub fn recover(frame: &mut super::Frame) -> bool {
    let guards = [
        (otw_msr_read_at as *const () as u64, otw_msr_read_fault as *const () as u64),
        (otw_msr_write_at as *const () as u64, otw_msr_write_fault as *const () as u64),
    ];
    match otw_vm::kernel::cpu_speed::fault_resume(frame.vector, frame.cs & 3 != 0, frame.rip, &guards) {
        Some(resume) => {
            frame.rip = resume;
            FAULTS.fetch_add(1, Ordering::Relaxed);
            true
        }
        None => false,
    }
}
