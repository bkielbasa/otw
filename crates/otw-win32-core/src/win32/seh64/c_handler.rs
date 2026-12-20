//! __C_specific_handler: a frame's scope table, its filters and its finally blocks; and the types a C++ throw names.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The C compiler's language handler (`__try`/`__except`/`__finally`), as
/// MSVCRT and NTDLL export it for code whose unwind information names it:
/// the function's scope table (the handler data) lists the guarded ranges,
/// each with its filter or termination handler and the `__except` block
/// to go on at. Returns an `EXCEPTION_DISPOSITION`.
pub(super) fn c_specific_handler(ctx: &ApiContext, memory: &mut dyn GuestMemory, record: u32, frame: u64, context: u32, dc: u32) -> u64 {
    const CONTINUE_EXECUTION: u64 = 0;
    const CONTINUE_SEARCH: u64 = 1;
    let base = rd64(memory, dc as u64 + 8);
    let control_pc = rd64(memory, dc as u64);
    let target_ip = rd64(memory, dc as u64 + 0x20);
    let table = rd64(memory, dc as u64 + 0x38);
    let first = rd32(memory, dc as u64 + 0x48);
    let flags = rd32(memory, record as u64 + 4);
    let funclet_frame = if memory.is_arm64() {
        let nonvol = rd64(memory, dc as u64 + 0x50);
        if nonvol != 0 {
            rd64(memory, nonvol + 10 * 8)
        } else {
            frame
        }
    } else {
        frame
    };
    let scopes = c_scopes(memory, table);
    let pc = control_pc.wrapping_sub(base);
    if flags & (EH_UNWINDING | EH_EXIT_UNWIND) != 0 {
        // Unwinding: run the termination handlers of the ranges left.
        for (index, scope) in scopes.iter().enumerate().skip(first as usize) {
            if !scope.covers(pc) {
                continue;
            }
            let target = target_ip.wrapping_sub(base);
            if flags & EH_TARGET_UNWIND != 0 && scope.covers(target) {
                break;
            }
            if scope.jump != 0 {
                continue; // an __except block
            }
            let _ = memory.write_u32(dc + 0x48, index as u32 + 1);
            memory.call_guest_at(base + scope.handler as u64, &[1, funclet_frame]);
            // An exception it raised was taken further out (a collided
            // unwind): this unwind is over.
            if memory.resume_pending() || memory.stopping() {
                break;
            }
        }
        return CONTINUE_SEARCH;
    }
    for scope in scopes.iter().skip(first as usize) {
        if !scope.covers(pc) || scope.jump == 0 {
            continue;
        }
        if scope.handler != 1 {
            // EXCEPTION_EXECUTE_HANDLER (1) without a filter; else ask it,
            // given { record, context }.
            let pointers = alloc(ctx, 16);
            let _ = memory.write_u64(pointers, record as u64);
            let _ = memory.write_u64(pointers + 8, context as u64);
            let verdict = memory.call_guest_at(base + scope.handler as u64, &[pointers as u64, funclet_frame]).unwrap_or(0) as i32;
            release(ctx, pointers);
            match verdict {
                -1 => return CONTINUE_EXECUTION,
                0 => continue,
                _ => {}
            }
        }
        if trace() {
            eprintln!("[eh64] __C_specific_handler: __except at {:#x}", base + scope.jump as u64);
        }
        let code = rd32(memory, record as u64);
        unwind(ctx, memory, frame, base + scope.jump as u64, record, code as u64);
        return CONTINUE_SEARCH;
    }
    CONTINUE_SEARCH
}

/// One entry of a C scope table: RVAs of the guarded range, its filter (or
/// termination handler, or 1) and its `__except` block (0 for `__finally`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CScope {
    pub(super) begin: u32,
    pub(super) end: u32,
    pub(super) handler: u32,
    pub(super) jump: u32,
}

impl CScope {
    fn covers(&self, rva: u64) -> bool {
        (self.begin as u64..self.end as u64).contains(&rva)
    }
}

fn c_scopes(memory: &mut dyn GuestMemory, table: u64) -> Vec<CScope> {
    if table == 0 {
        return Vec::new();
    }
    let count = rd32(memory, table).min(1024);
    (0..count as u64)
        .map(|i| {
            let at = table + 4 + i * 16;
            CScope { begin: rd32(memory, at), end: rd32(memory, at + 4), handler: rd32(memory, at + 8), jump: rd32(memory, at + 12) }
        })
        .collect()
}

/// The type names a C++ exception may be caught as (its ThrowInfo's
/// catchable types, x64: RVAs from the throwing module's `base`), for
/// OTW_TRACE_EH: ".?AVbad_alloc@std@@" and its bases.
pub(super) fn thrown_types(memory: &mut dyn GuestMemory, throw_info: u64, base: u64) -> Vec<String> {
    let at = |rva: u32| (base + rva as u64) as u32;
    let Some(array) = memory.read_u32(throw_info as u32 + 12).filter(|&rva| rva != 0) else {
        return vec!["?".into()];
    };
    let count = memory.read_u32(at(array)).unwrap_or(0).min(16);
    (0..count)
        .filter_map(|i| {
            let catchable = memory.read_u32(at(array) + 4 + i * 4)?;
            let descriptor = memory.read_u32(at(catchable) + 4)?;
            let name = crate::kernel::memory::read_cstr(memory, at(descriptor) + 16);
            Some(String::from_utf8_lossy(&name).into_owned())
        })
        .collect()
}
