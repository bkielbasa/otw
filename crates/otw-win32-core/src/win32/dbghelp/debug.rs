//! KERNEL32's debugging API as far as OTW's processes have it: no process
//! of OTW's is ever debugged, so a debuggee's questions are answered as
//! Windows answers them in a process no debugger is attached to
//! (CheckRemoteDebuggerPresent, NtQueryInformationProcess's
//! ProcessDebugPort, ProcessDebugObjectHandle and ProcessDebugFlags), and
//! a debugger's calls as Windows answers a process that debugs nothing
//! (WaitForDebugEvent, ContinueDebugEvent, DebugSetProcessKillOnExit:
//! ERROR_INVALID_HANDLE, no debug object). Attaching to another process
//! is refused as Windows refuses a process it may not debug
//! (ERROR_ACCESS_DENIED): OTW has no debug events to give (#1613's
//! follow-up). Measured with `dbg1613.c` (the `dbg` part).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{own_process, set_error, wide_process, wr32, wr64};
use crate::win32::{ApiContext, GuestMemory};

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;
const E_NOINTERFACE: u32 = 0x8000_4002;

const STATUS_SUCCESS: u32 = 0;
const STATUS_INFO_LENGTH_MISMATCH: u32 = 0xC000_0004;
const STATUS_PORT_NOT_SET: u32 = 0xC000_0353;

/// PROCESSINFOCLASS: ProcessDebugPort, ProcessDebugObjectHandle,
/// ProcessDebugFlags.
pub const PROCESS_DEBUG_PORT: u32 = 7;
pub const PROCESS_DEBUG_OBJECT_HANDLE: u32 = 30;
pub const PROCESS_DEBUG_FLAGS: u32 = 31;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "DebugActiveProcess" | "DebugActiveProcessStop" | "DebugSetProcessKillOnExit" | "DebugBreakProcess" => 1,
        "CheckRemoteDebuggerPresent" | "WaitForDebugEvent" | "WaitForDebugEventEx" | "DebugCreate" => 2,
        "ContinueDebugEvent" => 3,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let fail = |code: u32| {
        set_error(ctx, code);
        0
    };
    Some(match name {
        // DBGENG's DebugCreate(riid, &object): OTW has no debugger
        // engine, so no interface: E_NOINTERFACE, the object NULL, what
        // Windows answers for an interface it has not ("DebugCreate(bogus)
        // -> 80004002", icu1875.c). A program asks for one to print a
        // stack (qBittorrent's Boost.Stacktrace on a crash) and prints
        // none when it gets none (#1875).
        "DebugCreate" => {
            if arg(1) != 0 {
                if wide_process(memory) {
                    wr64(memory, arg(1), 0);
                } else {
                    wr32(memory, arg(1), 0);
                }
            }
            u64::from(E_NOINTERFACE)
        }
        "CheckRemoteDebuggerPresent" => {
            if arg(0) == 0 || arg(1) == 0 {
                fail(ERROR_INVALID_PARAMETER)
            } else if !is_process(ctx, arg(0)) {
                fail(ERROR_INVALID_HANDLE)
            } else {
                wr32(memory, arg(1), 0);
                1
            }
        }
        // No debug object: the caller debugs nothing.
        "WaitForDebugEvent" | "WaitForDebugEventEx" | "ContinueDebugEvent" | "DebugSetProcessKillOnExit" => fail(ERROR_INVALID_HANDLE),
        "DebugActiveProcess" => {
            let pid = arg(0) as u32;
            if pid == 0 || (pid != ctx.shared.borrow().pid && !exists(pid)) {
                fail(ERROR_INVALID_PARAMETER)
            } else {
                // Itself, as Windows refuses it; another, as one it may
                // not debug.
                fail(ERROR_ACCESS_DENIED)
            }
        }
        "DebugActiveProcessStop" => {
            let pid = arg(0) as u32;
            if pid == ctx.shared.borrow().pid {
                fail(ERROR_ACCESS_DENIED)
            } else if pid == 0 || !exists(pid) {
                fail(ERROR_INVALID_PARAMETER)
            } else {
                fail(ERROR_INVALID_HANDLE)
            }
        }
        // Its break-in thread breaks only into a process being debugged.
        "DebugBreakProcess" => {
            if is_process(ctx, arg(0)) {
                1
            } else {
                fail(ERROR_INVALID_HANDLE)
            }
        }
        _ => return None,
    })
}

/// Whether `handle` is a process: this one's pseudo handle, or a handle
/// to a process.
fn is_process(ctx: &ApiContext, handle: u64) -> bool {
    own_process(ctx, handle) || crate::win32::sync::process_id(ctx, handle as u32).is_some()
}

fn exists(pid: u32) -> bool {
    crate::win32::kobj::with(|k| k.running(pid))
}

/// NtQueryInformationProcess's debug classes of a process (none is ever
/// debugged): ProcessDebugPort 0, ProcessDebugObjectHandle
/// STATUS_PORT_NOT_SET (a 64-bit process's handle written 0, a 32-bit
/// one's left), ProcessDebugFlags 1 (PROCESS_NO_DEBUG_INHERIT); a buffer
/// of another size STATUS_INFO_LENGTH_MISMATCH, its length not written.
/// None for other classes, or a handle that is no process.
pub fn query_process(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u64, class: u32, buffer: u64, length: u32, returned: u64) -> Option<u32> {
    if !matches!(class, PROCESS_DEBUG_PORT | PROCESS_DEBUG_OBJECT_HANDLE | PROCESS_DEBUG_FLAGS) || !is_process(ctx, handle) {
        return None;
    }
    let pointer = if wide_process(memory) { 8 } else { 4 };
    let size = if class == PROCESS_DEBUG_FLAGS { 4 } else { pointer };
    if length != size {
        return Some(STATUS_INFO_LENGTH_MISMATCH);
    }
    let put = |memory: &mut dyn GuestMemory, value: u64| {
        if size == 8 {
            wr64(memory, buffer, value);
        } else {
            wr32(memory, buffer, value as u32);
        }
    };
    let status = match class {
        PROCESS_DEBUG_PORT => {
            put(memory, 0);
            STATUS_SUCCESS
        }
        PROCESS_DEBUG_OBJECT_HANDLE => {
            if pointer == 8 {
                put(memory, 0);
            }
            STATUS_PORT_NOT_SET
        }
        _ => {
            put(memory, 1);
            STATUS_SUCCESS
        }
    };
    if returned != 0 {
        wr32(memory, returned, size);
    }
    Some(status)
}

#[cfg(test)]
#[path = "debug_tests.rs"]
mod tests;
