//! SetThreadContext of the calling thread, and the ContextFlags
//! GetThreadContext and SetThreadContext take and give back (#1105).
//!
//! Windows (scripts/windows-oracle/ctx1108.c round 1105, x64 and x86,
//! Server 2025 and 2022, notes/ctx1108.md):
//!
//! - SetThreadContext of the calling thread with CONTEXT_CONTROL does not
//!   return: the thread goes on at the PC and stack pointer set, as from
//!   NtContinue, with Rax 0 (the call's status), Rcx the new PC, Rdx 0, R8
//!   the new stack pointer, R9 and R10 0, R11 the EFlags set, the other
//!   registers as they were or, with CONTEXT_INTEGER, as set (Rax, Rcx,
//!   Rdx and R8 not). An x86 thread: Eax 0, with CONTEXT_INTEGER Ecx and
//!   Edx as set (else 0), Ebp (a CONTROL register there) as set;
//! - without CONTEXT_CONTROL the call returns TRUE where it was made, with
//!   the registers a function keeps (x64: Rbx, Rbp, Rsi, Rdi, R12-R15) as
//!   CONTEXT_INTEGER set them (x86: Ebx, Ecx, Edx, Esi, Edi);
//! - the context the thread's own GetThreadContext gave back set again
//!   returns TRUE and goes on (its PC is in NTDLL's NtGetContextThread);
//! - ContextFlags without the processor's bit are taken (it is added);
//!   CONTEXT_XSTATE in a CONTEXT with no CONTEXT_EX after it fails with
//!   ERROR_INVALID_PARAMETER, x64's 0x80 (CONTEXT_KERNEL_CET) with
//!   ERROR_NOT_SUPPORTED for GetThreadContext; other unknown bits are
//!   dropped from the ContextFlags written back; CONTEXT_EXCEPTION_REQUEST
//!   is answered with CONTEXT_EXCEPTION_REPORTING, and
//!   CONTEXT_SERVICE_ACTIVE for a thread in a system call (the caller
//!   itself, a waiting thread; not one suspended in its own code);
//! - EFlags set are kept as CF, PF, AF, ZF, SF, TF, IF, DF, OF, RF and ID
//!   (0xFFFFFFFF reads back 0x210FD5), the segment selectors not at all;
//! - InitializeContext lays a CONTEXT_EX after the CONTEXT: All and Legacy
//!   from the CONTEXT, and with CONTEXT_XSTATE the XSAVE area of the
//!   legacy state alone (64 bytes, aligned to 64; InitializeContext2 of
//!   the legacy features' mask).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::memory::FullRegisters;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

pub const CONTEXT_CONTROL: u32 = 0x1;
pub const CONTEXT_INTEGER: u32 = 0x2;
pub const CONTEXT_FLOATING_POINT_X64: u32 = 0x8;
/// x86's CONTEXT_FLOATING_POINT and CONTEXT_EXTENDED_REGISTERS (their
/// bits, without the processor's).
const CONTEXT_FLOATING_POINT_X86: u32 = 0x8;
const CONTEXT_EXTENDED_REGISTERS_X86: u32 = 0x20;
pub const CONTEXT_XSTATE: u32 = 0x40;
const CONTEXT_KERNEL_CET: u32 = 0x80;
const CONTEXT_SERVICE_ACTIVE: u32 = 0x1000_0000;
const CONTEXT_EXCEPTION_REQUEST: u32 = 0x4000_0000;
const CONTEXT_EXCEPTION_REPORTING: u32 = 0x8000_0000;

const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_NOACCESS: u32 = 998;

/// The EFlags a context's set keeps (CF, PF, AF, ZF, SF, TF, DF, OF, RF,
/// ID; IF is always on): "segments set ... eflags 0x210fd5".
const KEPT_EFLAGS: u64 = 0x0021_0DD5;
const EFLAGS_IF: u64 = 0x200;

/// `eflags` as SetThreadContext keeps them.
pub fn kept_eflags(eflags: u64) -> u64 {
    (eflags & KEPT_EFLAGS) | EFLAGS_IF
}

/// The size of the CONTEXT ContextFlags are part of, and where they are.
fn layout(x64: bool, arm64: bool) -> (u32, u32) {
    if arm64 {
        (0x390, 0)
    } else if x64 {
        (0x4D0, 0x30)
    } else {
        (0x2CC, 0)
    }
}

/// CONTEXT_EX, after the CONTEXT: (All, Legacy, XState), each an offset
/// from it and a length.
fn context_ex(memory: &mut dyn GuestMemory, at: u64, x64: bool, arm64: bool) -> Option<[(i32, u32); 3]> {
    let ex = at.checked_add(u64::from(layout(x64, arm64).0))?;
    let bytes = memory.read_bytes_at(ex, 24)?;
    let word = |i: usize| u32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap_or([0; 4]));
    Some([(word(0) as i32, word(1)), (word(2) as i32, word(3)), (word(4) as i32, word(5))])
}

/// Whether GetThreadContext (`get`) or SetThreadContext may be given the
/// CONTEXT at `at` with ContextFlags `flags`: CONTEXT_XSTATE needs a
/// CONTEXT_EX after it naming the CONTEXT and an XSAVE area (else
/// ERROR_INVALID_PARAMETER); x64's CONTEXT_KERNEL_CET is not given
/// (ERROR_NOT_SUPPORTED). (ARM64's flags are taken as they come.)
pub fn check_flags(memory: &mut dyn GuestMemory, at: u64, flags: u32, x64: bool, arm64: bool, get: bool) -> Result<(), u32> {
    if arm64 {
        return Ok(());
    }
    if get && x64 && flags & CONTEXT_KERNEL_CET != 0 {
        return Err(ERROR_NOT_SUPPORTED);
    }
    if flags & CONTEXT_XSTATE != 0 {
        let size = layout(x64, arm64).0 as i32;
        let Some([all, legacy, xstate]) = context_ex(memory, at, x64, arm64) else { return Err(ERROR_NOACCESS) };
        if all.0 != -size || legacy.0 != -size || xstate.1 < 0x40 {
            return Err(ERROR_INVALID_PARAMETER);
        }
    }
    Ok(())
}

/// The XSAVE area's header GetThreadContext writes for CONTEXT_XSTATE: no
/// feature saved beyond the legacy state the CONTEXT holds (Mask 0), the
/// compacted form of the legacy features (Server 2025's
/// 0x8000000000000003).
pub fn write_xstate(memory: &mut dyn GuestMemory, at: u64, x64: bool, arm64: bool) {
    let Some([_, _, xstate]) = context_ex(memory, at, x64, arm64) else { return };
    let ex = at + u64::from(layout(x64, arm64).0);
    let header = ex.wrapping_add_signed(i64::from(xstate.0));
    let mut bytes = vec![0u8; 64];
    bytes[8..16].copy_from_slice(&0x8000_0000_0000_0003u64.to_le_bytes());
    let _ = memory.write_bytes_at(header, &bytes);
}

/// The ContextFlags GetThreadContext writes back for `flags`: the parts it
/// knows and the processor's bit (`kind`), the unknown bits dropped;
/// asked CONTEXT_EXCEPTION_REQUEST, it says it reports
/// (CONTEXT_EXCEPTION_REPORTING), and CONTEXT_SERVICE_ACTIVE when the
/// thread is in a system call (`in_call`).
pub fn answered_flags(flags: u32, kind: u32, x64: bool, arm64: bool, in_call: bool) -> u32 {
    if arm64 {
        return flags | kind;
    }
    let known = if x64 { 0x1F | CONTEXT_XSTATE } else { 0x3F | CONTEXT_XSTATE };
    let mut answer = (flags & known) | kind;
    if flags & CONTEXT_EXCEPTION_REQUEST != 0 {
        answer |= CONTEXT_EXCEPTION_REQUEST | CONTEXT_EXCEPTION_REPORTING;
        if in_call {
            answer |= CONTEXT_SERVICE_ACTIVE;
        }
    }
    answer
}

/// InitializeContext's room and layout for ContextFlags `flags` (#1105):
/// the length the buffer needs, and the CONTEXT_EX for a CONTEXT at
/// `context` (as InitializeContext2 lays it for the legacy features, the
/// only ones OTW enables).
pub fn init_length(flags: u32, x64: bool) -> u32 {
    match (x64, flags & CONTEXT_XSTATE != 0) {
        (true, true) => 0x56F,
        (true, false) => 0x4FF,
        (false, true) => 0x36B,
        (false, false) => 0x2EF,
    }
}

/// The CONTEXT_EX after a CONTEXT at `context`: All, Legacy and XState as
/// offsets from it and lengths (an x86 CONTEXT without
/// CONTEXT_EXTENDED_REGISTERS has a legacy part of 0xCC bytes).
pub fn init_context_ex(context: u32, flags: u32, x64: bool) -> [u8; 24] {
    let size = layout(x64, false).0;
    let legacy = if !x64 && flags & 0x20 == 0 { 0xCC } else { size };
    let (xstate, xstate_length, all) = if flags & CONTEXT_XSTATE != 0 {
        let ex = context + size;
        let offset = ((ex + 0x18 + 63) & !63) - ex;
        (offset as i32, 0x40, size + offset + 0x40)
    } else {
        (33, 0, size + 0x20)
    };
    let mut bytes = [0u8; 24];
    for (i, word) in [-(size as i32) as u32, all, -(size as i32) as u32, legacy, xstate as u32, xstate_length].into_iter().enumerate() {
        bytes[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
    }
    bytes
}

/// Where NTDLL's NtGetContextThread stub has its `ret`, past its system
/// call: the PC of the calling thread's own GetThreadContext (None in an
/// ARM64 process, whose stubs jump to the thunk).
fn own_get_pc(ctx: &ApiContext) -> Option<u64> {
    crate::win32::nt::service_stub_return(ctx, "NtGetContextThread").map(|(pc, _)| u64::from(pc))
}

/// `full`, the calling thread's registers where its GetThreadContext
/// returns, as Windows gives them to it (#1722): the PC past the system
/// call of NTDLL's NtGetContextThread ("self again control: ... pc ntdll
/// NtGetContextThread+0x14", x86 +0xC), the stack pointer at the return
/// address, x64's Rax the service number and x86's Eax 0.
pub fn shape_own(ctx: &ApiContext, full: &mut FullRegisters, x64: bool) {
    let Some((pc, service)) = crate::win32::nt::service_stub_return(ctx, "NtGetContextThread") else { return };
    full.rip = u64::from(pc);
    full.gpr[4] = full.gpr[4].wrapping_sub(if x64 { 8 } else { 4 });
    full.gpr[0] = if x64 { u64::from(service) } else { 0 };
}

/// The registers the calling thread goes on from after SetThreadContext
/// of the context its own GetThreadContext gave (CONTROL or FULL, `set`
/// the merged registers; `here` where the call returns): the stub's `ret`
/// returns to the address at the stack pointer set, past the two
/// arguments of a 32-bit stdcall, with TRUE (the call made from where
/// GetThreadContext was: SetThreadContext returns TRUE once, "self again
/// control: passes 1 ... set 101"); the x87 and SSE state as set, the
/// other registers as at the call. None: the call returns TRUE where it
/// was made, nothing else changed.
pub fn own_get_landing(here: &FullRegisters, set: &FullRegisters, flags: u32, x64: bool, read: &mut dyn FnMut(u64) -> Option<u64>) -> Option<FullRegisters> {
    let rip = read(set.gpr[4])?;
    let sp = set.gpr[4] + if x64 { 8 } else { 4 + 8 };
    let floating = flags & if x64 { CONTEXT_FLOATING_POINT_X64 } else { CONTEXT_FLOATING_POINT_X86 | CONTEXT_EXTENDED_REGISTERS_X86 } != 0;
    if !floating && rip == here.rip && sp == here.gpr[4] {
        return None;
    }
    let mut back = here.clone();
    if floating {
        back.mxcsr = set.mxcsr;
        back.xmm = set.xmm;
        back.x87 = set.x87;
    }
    back.rip = rip;
    back.gpr[4] = sp;
    back.gpr[0] = 1;
    Some(back)
}

/// SetThreadContext of the calling thread with the CONTEXT at `at`: the
/// thread goes on from it as Windows has it (above). Err: the Win32
/// error.
pub fn set_own(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64) -> Result<(), u32> {
    let (x64, arm64) = (memory.ptr_size() == 8, memory.is_arm64());
    let (given, parts) = super::given_context(memory, at, x64, arm64).ok_or(ERROR_NOACCESS)?;
    let flags = u32::from_le_bytes(given[layout(x64, arm64).1 as usize..][..4].try_into().unwrap_or([0; 4]));
    check_flags(memory, at, flags, x64, arm64, false)?;
    let Some(mut here) = super::current_registers(memory, x64, arm64) else { return Err(ERROR_NOT_SUPPORTED) };
    // (The return address whole: a 64-bit thread's stack may be above
    // 4 GiB, #2007.)
    crate::kernel::memory::at_call_return(&mut here, x64 || arm64, arm64, &mut |va| memory.read_ptr_at(va));
    if !x64 && !arm64 {
        // (stdcall: the call's two arguments go too.)
        here.gpr[4] += 8;
    }
    let set = super::merged_context(&here, &given, &parts, x64, arm64);
    // (Its debug registers, loaded as it goes on, #1106.)
    if !arm64 && flags & super::ctx_state::CONTEXT_DEBUG_REGISTERS != 0 {
        super::ctx_state::store_debug(memory.current_thread(), &given, x64, true);
    }
    let own_get = own_get_pc(ctx).filter(|_| flags & CONTEXT_CONTROL != 0).is_some_and(|pc| set.rip == pc);
    let full = if own_get {
        // The context its own GetThreadContext gave (#1722): the stub's
        // `ret` past NtGetContextThread's system call runs with the status
        // 0, and returns through the SetThreadContext call whose return
        // address is there now, TRUE.
        let mut read = |va: u64| memory.read_ptr_at(va);
        own_get_landing(&here, &set, flags, x64, &mut read)
    } else {
        own_landing(&here, &set, flags, x64, arm64)
    };
    let Some(full) = full else { return Ok(()) };
    let floating = !x64 && !arm64 && flags & (CONTEXT_FLOATING_POINT_X86 | CONTEXT_EXTENDED_REGISTERS_X86) != 0;
    if x64 || arm64 || floating {
        // (A 32-bit thread's x87 and SSE state too, #1722.)
        memory.request_resume_full(full);
    } else {
        let r = |slot: usize| full.gpr[slot] as u32;
        memory.request_resume(crate::kernel::memory::Resume {
            eip: full.rip as u32,
            esp: r(4),
            ebp: r(5),
            regs: Some([r(0), r(3), r(1), r(2), r(6), r(7)]),
            eflags: Some(full.eflags as u32),
        });
    }
    Ok(())
}

/// The registers the calling thread goes on from after SetThreadContext
/// of itself: `here` its registers where the call returns, `set` those
/// with the context's parts in. None: nothing changes, the call returns
/// TRUE as any call does.
pub fn own_landing(here: &FullRegisters, set: &FullRegisters, flags: u32, x64: bool, arm64: bool) -> Option<FullRegisters> {
    let control = flags & CONTEXT_CONTROL != 0;
    let integer = flags & CONTEXT_INTEGER != 0;
    if arm64 {
        let mut full = if control || integer { set.clone() } else { return None };
        if control {
            full.arm64_x[0] = 0;
        } else {
            // (Returning: X0 TRUE, the registers a function keeps as set.)
            let mut back = here.clone();
            back.arm64_x[19..29].copy_from_slice(&set.arm64_x[19..29]);
            back.arm64_x[0] = 1;
            full = back;
        }
        return Some(full);
    }
    if x64 {
        if control {
            let mut full = set.clone();
            // Rax the status; Rcx, Rdx, R8-R11 as the system call's return
            // leaves them ("self control regs: rax 0 rcx pc rdx 0 r8 sp
            // r9 0 r10 0 r11 ...").
            full.gpr[0] = 0;
            full.gpr[1] = set.rip;
            full.gpr[2] = 0;
            full.gpr[8] = set.gpr[4];
            full.gpr[9] = 0;
            full.gpr[10] = 0;
            full.gpr[11] = set.eflags;
            return Some(full);
        }
        let floating = flags & CONTEXT_FLOATING_POINT_X64 != 0;
        if !integer && !floating {
            return None;
        }
        // Returning TRUE, the registers a function keeps as set ("self
        // integer: rax 0x1 ... rbx 0x3333 rbp 0x5555 ... r12 0xcccc").
        let mut back = here.clone();
        for slot in [3, 5, 6, 7, 12, 13, 14, 15] {
            back.gpr[slot] = set.gpr[slot];
        }
        back.mxcsr = set.mxcsr;
        back.xmm = set.xmm;
        back.x87 = set.x87;
        back.gpr[0] = 1;
        return Some(back);
    }
    // (The x87 and SSE state too, as x64's, #1722: `set` has them merged.)
    let floating = flags & (CONTEXT_FLOATING_POINT_X86 | CONTEXT_EXTENDED_REGISTERS_X86) != 0;
    if !control && !integer && !floating {
        return None;
    }
    let mut full = set.clone();
    if control {
        // Eax the status; Ecx and Edx 0 unless set ("self control: eax 0
        // ecx 0 edx 0"; "self control+integer: eax 0 ecx 0x1111 edx
        // 0x4444").
        full.gpr[0] = 0;
        if !integer {
            full.gpr[1] = 0;
            full.gpr[2] = 0;
        }
    } else {
        // Returning TRUE with every integer register but Eax as set.
        full.gpr[0] = 1;
    }
    Some(full)
}

#[cfg(test)]
#[path = "thread_ctx_tests.rs"]
mod tests;
