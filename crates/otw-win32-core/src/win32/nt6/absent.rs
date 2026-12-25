//! Facilities OTW has none of, answered as Windows answers when they are
//! not there (#2152): Direct3D 12, event tracing sessions and logs (ETW,
//! ADVAPI32 and TDH), and process snapshots (KERNEL32's Pss*). VS Code's
//! copilot-runtime addon imports them all; it loads, and finds each
//! missing as it would on a machine without it.
//!
//! What Windows does (`scripts/windows-oracle/fib2152.c`, Server 2025 and
//! 2022, x64 and x86; `testdata/fib2152-windows.txt`):
//!
//! - D3D12CreateDevice: a feature level below 11_0, E_INVALIDARG (the
//!   device out untouched). Without an adapter that has the level,
//!   DXGI_ERROR_UNSUPPORTED: the runners had one, so that answer is the
//!   documented one, not measured;
//! - OpenTraceW: a real-time session's name gives a handle whether the
//!   session is there or not (ProcessTrace then fails with
//!   ERROR_WMI_INSTANCE_NOT_FOUND, CloseTrace closes it once); a log file
//!   that is not there, INVALID_PROCESSTRACE_HANDLE with the error opening
//!   it gave (ERROR_FILE_NOT_FOUND), a file that holds no log
//!   ERROR_FILE_CORRUPT; neither name (or a session's without
//!   PROCESS_TRACE_MODE_REAL_TIME), ERROR_PATH_NOT_FOUND; no structure,
//!   ERROR_INVALID_PARAMETER. OTW reads no logs: every file is one that
//!   holds none;
//! - ProcessTrace: no handles, ERROR_INVALID_PARAMETER; a count of 0,
//!   ERROR_BAD_LENGTH; a handle OpenTrace did not give (of 65 too),
//!   ERROR_INVALID_HANDLE; CloseTrace of one, ERROR_INVALID_HANDLE;
//! - TdhGetEventInformation: no event or size, a context count without
//!   contexts, or no buffer for a size that is not 0:
//!   ERROR_INVALID_PARAMETER; else ERROR_NOT_FOUND (OTW has no provider's
//!   manifest), the size left alone;
//! - PssCaptureSnapshot of PSS_CAPTURE_NONE gives a snapshot (another
//!   process's handle that is no process: ERROR_INVALID_HANDLE),
//!   PssWalkMarkerCreate a marker; PssWalkSnapshot of an information class
//!   past PSS_WALK_THREADS, ERROR_INVALID_PARAMETER; a buffer of a size
//!   other than the entry's, ERROR_BAD_LENGTH; what the snapshot did not
//!   capture, ERROR_NOT_FOUND. Windows captures threads, handles and the
//!   address space too; OTW captures nothing: any capture flag,
//!   ERROR_NOT_SUPPORTED (OTW's own answer). Windows raises
//!   STATUS_INVALID_HANDLE for a snapshot or marker it did not give; OTW
//!   answers ERROR_INVALID_HANDLE.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeSet;

use super::set_error;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_SUCCESS: u64 = 0;
const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_PATH_NOT_FOUND: u32 = 3;
const ERROR_INVALID_HANDLE: u64 = 6;
const ERROR_NOT_ENOUGH_MEMORY: u64 = 8;
const ERROR_BAD_LENGTH: u64 = 24;
const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_INVALID_PARAMETER: u64 = 87;
const ERROR_FILE_CORRUPT: u32 = 1392;
const ERROR_NOT_FOUND: u64 = 1168;
const ERROR_WMI_INSTANCE_NOT_FOUND: u32 = 4201;

const E_INVALIDARG: u64 = 0x8007_0057;
const DXGI_ERROR_UNSUPPORTED: u64 = 0x887A_0004;
const D3D_FEATURE_LEVEL_11_0: u32 = 0xB000;

const INVALID_PROCESSTRACE_HANDLE: u64 = u64::MAX;
const PROCESS_TRACE_MODE_REAL_TIME: u32 = 0x100;

/// PSS_WALK_THREADS, the last information class.
const PSS_WALK_THREADS: u32 = 3;

/// The process's trace handles, snapshots and walk markers.
#[derive(Debug, Default)]
pub struct Handles {
    traces: BTreeSet<u64>,
    next_trace: u64,
    snapshots: BTreeSet<u64>,
    markers: BTreeSet<u64>,
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "OpenTraceW" | "PssWalkMarkerFree" => 1,
        // (CloseTrace: a TRACEHANDLE, two 32-bit slots, #2127.)
        "PssFreeSnapshot" | "PssWalkMarkerCreate" | "CloseTrace" => 2,
        "D3D12CreateDevice" | "ProcessTrace" | "PssCaptureSnapshot" => 4,
        "TdhGetEventInformation" | "PssWalkSnapshot" => 5,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    Some(match name {
        // (adapter, minimum feature level, riid, &device).
        "D3D12CreateDevice" => {
            if (arg(1) as u32) < D3D_FEATURE_LEVEL_11_0 {
                E_INVALIDARG
            } else {
                DXGI_ERROR_UNSUPPORTED
            }
        }
        "OpenTraceW" => open_trace(ctx, memory, arg(0)),
        // (handles, count, start, end).
        "ProcessTrace" => {
            if arg(0) == 0 {
                return Some(ERROR_INVALID_PARAMETER);
            }
            let count = arg(1) as u32;
            if count == 0 {
                return Some(ERROR_BAD_LENGTH);
            }
            let handles: Vec<u64> = (0..u64::from(count.min(64))).map(|i| memory.read_u64_at(arg(0) + 8 * i).unwrap_or(0)).collect();
            if !handles.iter().all(|h| ctx.shared.borrow().nt6.absent.traces.contains(h)) {
                return Some(ERROR_INVALID_HANDLE);
            }
            // Each a real-time session that is not there.
            set_error(ctx, ERROR_WMI_INSTANCE_NOT_FOUND);
            u64::from(ERROR_WMI_INSTANCE_NOT_FOUND)
        }
        "CloseTrace" => {
            if ctx.shared.borrow_mut().nt6.absent.traces.remove(&arg(0)) {
                ERROR_SUCCESS
            } else {
                ERROR_INVALID_HANDLE
            }
        }
        // (event, context count, contexts, buffer, &size).
        "TdhGetEventInformation" => {
            let (event, count, contexts, buffer, size_at) = (arg(0), arg(1) as u32, arg(2), arg(3), arg(4));
            if event == 0 || size_at == 0 || (count != 0 && contexts == 0) {
                return Some(ERROR_INVALID_PARAMETER);
            }
            if buffer == 0 && memory.read_u32_at(size_at).unwrap_or(0) != 0 {
                return Some(ERROR_INVALID_PARAMETER);
            }
            ERROR_NOT_FOUND
        }
        // (process, capture flags, thread context flags, &snapshot).
        "PssCaptureSnapshot" => {
            if arg(3) == 0 {
                return Some(ERROR_INVALID_PARAMETER);
            }
            if super::own_process(ctx, arg(0)).is_none() {
                return Some(ERROR_INVALID_HANDLE);
            }
            if arg(1) as u32 != 0 {
                return Some(u64::from(ERROR_NOT_SUPPORTED));
            }
            let Some(snapshot) = block(ctx) else { return Some(ERROR_NOT_ENOUGH_MEMORY) };
            ctx.shared.borrow_mut().nt6.absent.snapshots.insert(snapshot);
            let _ = memory.write_ptr_at(arg(3), snapshot);
            ERROR_SUCCESS
        }
        // (process, snapshot).
        "PssFreeSnapshot" => {
            if ctx.shared.borrow_mut().nt6.absent.snapshots.remove(&arg(1)) {
                ctx.shared.borrow_mut().heap.free(arg(1) as u32);
                ERROR_SUCCESS
            } else {
                ERROR_INVALID_HANDLE
            }
        }
        // (allocator, &marker).
        "PssWalkMarkerCreate" => {
            if arg(1) == 0 {
                return Some(ERROR_INVALID_PARAMETER);
            }
            let Some(marker) = block(ctx) else { return Some(ERROR_NOT_ENOUGH_MEMORY) };
            ctx.shared.borrow_mut().nt6.absent.markers.insert(marker);
            let _ = memory.write_ptr_at(arg(1), marker);
            ERROR_SUCCESS
        }
        "PssWalkMarkerFree" => {
            if ctx.shared.borrow_mut().nt6.absent.markers.remove(&arg(0)) {
                ctx.shared.borrow_mut().heap.free(arg(0) as u32);
                ERROR_SUCCESS
            } else {
                ERROR_INVALID_HANDLE
            }
        }
        // (snapshot, information class, marker, buffer, its size).
        "PssWalkSnapshot" => {
            let class = arg(1) as u32;
            if class > PSS_WALK_THREADS {
                return Some(ERROR_INVALID_PARAMETER);
            }
            let known = {
                let shared = ctx.shared.borrow();
                shared.nt6.absent.snapshots.contains(&arg(0)) && shared.nt6.absent.markers.contains(&arg(2))
            };
            if !known {
                return Some(ERROR_INVALID_HANDLE);
            }
            if arg(3) == 0 || arg(4) as u32 != entry_size(class, memory.ptr_size() == 8) {
                return Some(ERROR_BAD_LENGTH);
            }
            // What a snapshot did not capture is not found
            // (`walk-threads-none-exact: 1168`); a PSS_CAPTURE_NONE one
            // captured nothing.
            ERROR_NOT_FOUND
        }
        _ => return None,
    })
}

/// A handle's block of the process's heap (a snapshot's, a marker's).
fn block(ctx: &ApiContext) -> Option<u64> {
    ctx.shared.borrow_mut().heap.alloc(16).map(u64::from)
}

/// The size of a walk's entry: PSS_AUXILIARY_PAGE_ENTRY, PSS_VA_SPACE_ENTRY,
/// PSS_HANDLE_ENTRY, PSS_THREAD_ENTRY (`fib2152.c pss sizes`).
pub fn entry_size(class: u32, wide: bool) -> u32 {
    match (class, wide) {
        (0, true) => 0x50,
        (0, false) => 0x30,
        (1, true) => 0x50,
        (1, false) => 0x34,
        (2, true) => 0x88,
        (2, false) => 0x68,
        (_, true) => 0x78,
        (_, false) => 0x5C,
    }
}

/// EVENT_TRACE_LOGFILEW: LogFileName, LoggerName, then (after a
/// LONGLONG and a ULONG) ProcessTraceMode.
fn open_trace(ctx: &ApiContext, memory: &mut dyn GuestMemory, log: u64) -> u64 {
    if log == 0 {
        set_error(ctx, ERROR_INVALID_PARAMETER as u32);
        return INVALID_PROCESSTRACE_HANDLE;
    }
    let ptr = u64::from(memory.ptr_size());
    let file = memory.read_ptr_at(log).unwrap_or(0);
    let logger = memory.read_ptr_at(log + ptr).unwrap_or(0);
    let mode = memory.read_u32_at(log + if ptr == 8 { 0x1C } else { 0x14 }).unwrap_or(0);
    if logger != 0 && mode & PROCESS_TRACE_MODE_REAL_TIME != 0 {
        let mut shared = ctx.shared.borrow_mut();
        let handles = &mut shared.nt6.absent;
        handles.next_trace += 1;
        let handle = 0x100 + handles.next_trace;
        handles.traces.insert(handle);
        drop(shared);
        set_error(ctx, 0);
        return handle;
    }
    if file == 0 {
        set_error(ctx, ERROR_PATH_NOT_FOUND);
        return INVALID_PROCESSTRACE_HANDLE;
    }
    let path = String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, file));
    let there = crate::win32::crt::resolve(ctx, path.as_bytes(), crate::win32::security::FileOp::Read).is_ok_and(|host| host.is_file());
    // OTW reads no logs: each is one no log is in (`open-not-a-log: err
    // 1392`, a file of text).
    set_error(ctx, if there { ERROR_FILE_CORRUPT } else { ERROR_FILE_NOT_FOUND });
    INVALID_PROCESSTRACE_HANDLE
}

#[cfg(test)]
#[path = "absent_tests.rs"]
mod tests;
