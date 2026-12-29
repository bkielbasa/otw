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
    let context = eh::exception_context(memory, &registers, at);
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
    let registers = memory.read_bytes(context, CONTEXT_SIZE as usize).or_else(|| {
        let mut short = memory.read_bytes(context, 0xCC)?;
        if u32::from_le_bytes(short[..4].try_into().ok()?) & 0x20 != 0 {
            return None;
        }
        short.resize(CONTEXT_SIZE as usize, 0);
        Some(short)
    });
    let (Some(bytes), Some(registers)) = (memory.read_bytes(record, RECORD_SIZE as usize), registers) else {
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
/// not used), or, a handler having changed that context, the caller goes
/// on from it (`cont2348.c`, section `unwind`, #2348: every register, the
/// program counter and the flags). Windows' caller has Ebx, Ecx, Edx, Esi
/// and Edi 0 either way; with the context unchanged OTW leaves them as
/// they were. An exit unwind (target 0), or a target not on the chain,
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
    // (Its other integer registers are 0, not the caller's.)
    let zeroed = crate::kernel::memory::Registers { esp: registers.esp, ebp: registers.ebp, ..Default::default() };
    let given_context = eh::context_at(&zeroed, at, eflags);
    let _ = memory.write_bytes(context, &given_context);
    let outcome = match eh::unwind(memory, target, record, context, &handler_check(ctx)) {
        eh::Unwound::Reached => {
            // A handler changed the context: the caller goes on from it.
            let changed = memory.read_bytes(context, CONTEXT_SIZE as usize).is_some_and(|now| now != given_context);
            let resume = changed.then(|| eh::resume_from_context(memory, context));
            let shared = ctx.shared.borrow_mut();
            shared.heap.free(context);
            if own != 0 {
                shared.heap.free(own);
            }
            drop(shared);
            if let Some(resume) = resume {
                memory.request_resume(resume);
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

/// The unwind `longjmp` makes on its way to a `_setjmp3` buffer (#2165):
/// RtlUnwind(target) of the frames registered after `target`, a
/// STATUS_UNWIND record of its own, called from the `longjmp` the
/// thread is in. Done when the thread is to go on (an unwind that ended
/// in an exception leaves its resume pending).
pub fn unwind_for_jump(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u32) {
    let registers = memory.registers().unwrap_or_default();
    let back = rd(memory, registers.esp);
    let at = RaisedAt { eip: back, esp: registers.esp + 4 + 8, eax: 0 };
    let (record, context) = {
        let shared = ctx.shared.borrow_mut();
        (shared.heap.alloc(RECORD_SIZE).unwrap_or(0), shared.heap.alloc(CONTEXT_SIZE).unwrap_or(0))
    };
    if record == 0 || context == 0 {
        return;
    }
    let mut bytes = vec![0u8; RECORD_SIZE as usize];
    bytes[..4].copy_from_slice(&eh::STATUS_UNWIND.to_le_bytes());
    bytes[12..16].copy_from_slice(&back.to_le_bytes());
    let _ = memory.write_bytes(record, &bytes);
    let eflags = eh::thread_eflags(memory);
    let _ = memory.write_bytes(context, &eh::context_at(&registers, at, eflags));
    match eh::unwind(memory, target, record, context, &handler_check(ctx)) {
        eh::Unwound::Raise(code) => {
            let _ = eh::raise_status(memory, code, record, context);
        }
        _ => {
            let shared = ctx.shared.borrow_mut();
            shared.heap.free(context);
            shared.heap.free(record);
        }
    }
}

/// The frame handlers a 32-bit process's dispatch and RtlUnwind take
/// ([`takes_handler`]).
pub fn handler_check(ctx: &ApiContext) -> eh::Handlers {
    eh::Handlers(Some(std::rc::Rc::new(Check(ctx.clone()))))
}

struct Check(ApiContext);

impl eh::HandlerCheck for Check {
    fn takes(&self, memory: &mut dyn GuestMemory, handler: u32) -> bool {
        takes_handler(&self.0, memory, handler)
    }
}

/// IMAGE_DLLCHARACTERISTICS_NO_SEH: the image has no handlers.
const NO_SEH: u16 = 0x0400;

/// Whether a 32-bit process's dispatch calls (and RtlUnwind takes) the
/// frame handler at `handler`, as Windows' NTDLL does (`rtl1445.c` round
/// 6, Server 2025 and Windows 11, #1593). A handler in an image: not when
/// the image is marked IMAGE_DLLCHARACTERISTICS_NO_SEH, nor when its load
/// configuration has a SafeSEH table that does not list it. One outside
/// every image, in memory of the program's (VirtualAlloc'd, a mapped
/// view, the heap; executable or not): only with DEP off (an image not
/// NX_COMPAT under OptIn, or after SetProcessDEPPolicy(0): Windows'
/// ExecuteDispatchEnable and ImageDispatchEnable). OTW's own code (its
/// thunks: msvcrt's `_except_handler3` and the like) is taken as an
/// image's.
pub fn takes_handler(ctx: &ApiContext, memory: &mut dyn GuestMemory, handler: u32) -> bool {
    let image = ctx.modules.try_borrow().ok().and_then(|modules| {
        modules.iter().find(|m| handler >= m.image_base && handler - m.image_base < m.size).map(|m| m.image_base)
    });
    if let Some(base) = image {
        return image_takes(memory, base, handler - base);
    }
    if !crate::win32::vmem::program_data(ctx, memory, handler) {
        return true;
    }
    !crate::win32::nt6::win10::dep_of(ctx, memory).enabled
}

/// Whether the image at `base` takes a handler at `rva`: not with
/// IMAGE_DLLCHARACTERISTICS_NO_SEH; with a SafeSEH table (its load
/// configuration's SEHandlerTable and SEHandlerCount, at 0x40 and 0x44
/// when its Size reaches them), only one it lists.
fn image_takes(memory: &mut dyn GuestMemory, base: u32, rva: u32) -> bool {
    let optional = base.wrapping_add(rd(memory, base + 0x3C)).wrapping_add(24);
    let word = |memory: &mut dyn GuestMemory, at: u32| memory.read_bytes(at, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
    if word(memory, optional) != 0x10B {
        return true;
    }
    if word(memory, optional + 70) & NO_SEH != 0 {
        return false;
    }
    // IMAGE_DIRECTORY_ENTRY_LOAD_CONFIG, the 11th of the data directories.
    if rd(memory, optional + 92) <= 10 {
        return true;
    }
    let config = rd(memory, optional + 96 + 10 * 8);
    if config == 0 || rd(memory, base.wrapping_add(config)) < 0x48 {
        return true;
    }
    let (table, count) = (rd(memory, base.wrapping_add(config + 0x40)), rd(memory, base.wrapping_add(config + 0x44)));
    if table == 0 {
        return true;
    }
    let Some(bytes) = memory.read_bytes(table, count.min(0x10_0000) as usize * 4) else { return false };
    bytes.chunks_exact(4).any(|entry| u32::from_le_bytes([entry[0], entry[1], entry[2], entry[3]]) == rva)
}

#[cfg(test)]
#[path = "seh32_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "seh32_step_tests.rs"]
mod step_tests;
