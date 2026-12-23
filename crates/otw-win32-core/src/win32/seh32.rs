//! NTDLL's exception calls in a 32-bit process (#1445): RtlRaiseException,
//! NtRaiseException, NtContinue, RtlCaptureContext and RtlUnwind, as
//! measured on Windows (`scripts/windows-oracle/rtl1445.c`; a 32-bit
//! process there runs under WOW64). The dispatch itself is the kernel's
//! (`otw-kernel` `eh.rs`); the 64-bit calls are `seh64`'s.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::eh::{self, rd, wr, RaisedAt, CONTEXT_SIZE, RECORD_SIZE},
    win32::{ApiContext, ApiOutcome, GuestMemory},
};

const STATUS_ACCESS_VIOLATION: u32 = eh::STATUS_ACCESS_VIOLATION;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "RtlRaiseException" | "RtlCaptureContext" => 1,
        "NtContinue" | "ZwContinue" => 2,
        "NtRaiseException" | "ZwRaiseException" => 3,
        "RtlUnwind" => 4,
        _ => return None,
    })
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    // (A 64-bit process's are `seh64`'s.)
    if memory.ptr_size() != 4 || memory.is_arm64() {
        return None;
    }
    let count = arg_count(name)?;
    let arg = |index: usize| args.get(index).copied().unwrap_or(0);
    Some(match name {
        "RtlRaiseException" => raise_exception(memory, arg(0)),
        "NtRaiseException" | "ZwRaiseException" => nt_raise_exception(memory, arg(0), arg(1), arg(2) & 0xFF != 0),
        "NtContinue" | "ZwContinue" => eh::continue_at(memory, arg(0)),
        "RtlCaptureContext" => capture_context(memory, arg(0)),
        "RtlUnwind" => unwind(ctx, memory, arg(0), arg(2), arg(3)),
        _ => ApiOutcome::new(0, count),
    })
}

/// RtlRaiseException(record): the record's ExceptionAddress becomes the
/// call's return address (in the caller's record too), every record of
/// its chain must be readable (else the call returns
/// STATUS_ACCESS_VIOLATION at once, no handler called: the "returned at
/// once" of `wait1382.c` round 3 was its ExceptionRecord 0x9ABC), and the
/// handlers get a copy of it (flags, chain and parameters as given: no
/// EXCEPTION_SOFTWARE_ORIGINATE in a 32-bit process) with a context that
/// goes on after the call.
fn raise_exception(memory: &mut dyn GuestMemory, record: u32) -> ApiOutcome {
    let registers = memory.registers().unwrap_or_default();
    let back = rd(memory, registers.esp);
    if memory.write_u32(record.wrapping_add(12), back).is_none() {
        return eh::raise(memory, STATUS_ACCESS_VIOLATION, 0, &[1, record.wrapping_add(12)], 1);
    }
    if !eh::chain_readable(memory, record) {
        return ApiOutcome::new(STATUS_ACCESS_VIOLATION, 1);
    }
    let Some(bytes) = memory.read_bytes(record, RECORD_SIZE as usize) else {
        return eh::raise(memory, STATUS_ACCESS_VIOLATION, 0, &[0, record], 1);
    };
    let at = RaisedAt { eip: back, esp: registers.esp + 8, eax: registers.eax };
    let context = eh::context_at(&registers, at, eh::thread_eflags(memory));
    eh::deliver(memory, &bytes, &context, registers.esp, 1)
}

/// NtRaiseException(record, context, first chance): with FirstChance
/// the handlers get copies of the record (its address kept) and of the
/// context, put under the context's stack pointer as Windows' kernel
/// does, and a handler that continues goes on at the context; without,
/// no handler is called and the process ends with the record's code.
fn nt_raise_exception(memory: &mut dyn GuestMemory, record: u32, context: u32, first: bool) -> ApiOutcome {
    if !eh::chain_readable(memory, record) {
        return ApiOutcome::new(STATUS_ACCESS_VIOLATION, 3);
    }
    let (Some(bytes), Some(registers)) = (
        memory.read_bytes(record, RECORD_SIZE as usize),
        memory.read_bytes(context, CONTEXT_SIZE as usize),
    ) else {
        return ApiOutcome::new(STATUS_ACCESS_VIOLATION, 3);
    };
    let code = rd(memory, record);
    if !first {
        eprintln!("[eh] NtRaiseException({code:#010x}) as a second chance: the process ends");
        return ApiOutcome { wide: None, value: 0, arg_count: 3, exit_code: Some(code) };
    }
    let below = rd(memory, context + eh::CTX_ESP);
    eh::deliver(memory, &bytes, &registers, below, 3)
}

/// RtlCaptureContext(context) in a 32-bit process describes its caller's
/// frame as it is once the caller returns, through EBP: Eip [EBP+4], Ebp
/// [EBP], Esp EBP+8; EAX to EDI as at the call, EFlags, the segment
/// registers as words (the rest of each dword left), ContextFlags
/// CONTEXT_FULL; nothing else written (`rtl1445.c` capture). An EBP that
/// cannot be read is an access violation reading [EBP+4].
fn capture_context(memory: &mut dyn GuestMemory, context: u32) -> ApiOutcome {
    let Some(registers) = memory.registers() else {
        return ApiOutcome::new(0, 1);
    };
    let frame = registers.ebp;
    let (Some(back), Some(saved)) = (memory.read_u32(frame.wrapping_add(4)), memory.read_u32(frame)) else {
        return eh::raise(memory, STATUS_ACCESS_VIOLATION, 0, &[0, frame.wrapping_add(4)], 1);
    };
    let eflags = memory.full_registers().map_or(0x202, |full| full.eflags as u32);
    wr(memory, context, 0x0001_0007);
    for (offset, value) in [
        (eh::CTX_EDI, registers.edi),
        (eh::CTX_ESI, registers.esi),
        (eh::CTX_EBX, registers.ebx),
        (eh::CTX_EDX, registers.edx),
        (eh::CTX_ECX, registers.ecx),
        (eh::CTX_EAX, registers.eax),
        (eh::CTX_EBP, saved),
        (eh::CTX_EIP, back),
        (eh::CTX_EFLAGS, eflags),
        (eh::CTX_ESP, frame.wrapping_add(8)),
    ] {
        wr(memory, context + offset, value);
    }
    // SegGs, SegFs, SegEs, SegDs, SegCs, SegSs: WOW64's selectors.
    for (offset, selector) in [(0x8Cu32, 0x2Bu16), (0x90, 0x53), (0x94, 0x2B), (0x98, 0x2B), (0xBC, 0x23), (0xC8, 0x2B)] {
        let _ = memory.write_bytes(context + offset, &selector.to_le_bytes());
    }
    ApiOutcome::new(context, 1)
}

/// RtlUnwind(target frame, target IP, record, return value) in a 32-bit
/// process (`rtl1445.c` unwind_*): the handlers above `target` are called
/// with the record given, or one of its own (STATUS_UNWIND, no
/// parameters, its address the call's return address), and a context of
/// the call's return; then the call returns the value (the target IP is
/// not used). An exit unwind (target 0), or a target not on the chain,
/// runs to the chain's end and the process ends with the record's code
/// (Windows raises it again as a second chance). A target below the head
/// or a handler's wrong answer raises STATUS_INVALID_UNWIND_TARGET or
/// STATUS_INVALID_DISPOSITION, chaining the record.
fn unwind(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u32, given: u32, value: u32) -> ApiOutcome {
    let registers = memory.registers().unwrap_or_default();
    let back = rd(memory, registers.esp);
    let at = RaisedAt { eip: back, esp: registers.esp + 4 + 16, eax: value };
    let (own, context) = {
        let shared = ctx.shared.borrow_mut();
        let own = if given == 0 { shared.heap.alloc(RECORD_SIZE).unwrap_or(0) } else { 0 };
        (own, shared.heap.alloc(CONTEXT_SIZE).unwrap_or(0))
    };
    let record = if given != 0 { given } else { own };
    if own != 0 {
        let mut bytes = vec![0u8; RECORD_SIZE as usize];
        bytes[..4].copy_from_slice(&eh::STATUS_UNWIND.to_le_bytes());
        bytes[12..16].copy_from_slice(&back.to_le_bytes());
        let _ = memory.write_bytes(own, &bytes);
    }
    let eflags = eh::thread_eflags(memory);
    let _ = memory.write_bytes(context, &eh::context_at(&registers, at, eflags));
    let outcome = match eh::unwind(memory, target, record, context) {
        eh::Unwound::Reached => {
            let shared = ctx.shared.borrow_mut();
            shared.heap.free(context);
            if own != 0 {
                shared.heap.free(own);
            }
            return ApiOutcome::new(value, 4);
        }
        eh::Unwound::End => {
            let code = rd(memory, record);
            eprintln!("[eh] RtlUnwind({target:#010x}) ran to the end of the chain: {code:#010x} raised as a second chance, the process ends");
            ApiOutcome { wide: None, value: 0, arg_count: 4, exit_code: Some(code) }
        }
        // (The record and the context stay: the exception raised chains
        // the one and copies the other.)
        eh::Unwound::Raise(code) => eh::raise_status(memory, code, record, context),
        eh::Unwound::Stopped => ApiOutcome::new(0, 4),
    };
    ApiOutcome { arg_count: 4, ..outcome }
}

#[cfg(test)]
#[path = "seh32_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "seh32_step_tests.rs"]
mod step_tests;
