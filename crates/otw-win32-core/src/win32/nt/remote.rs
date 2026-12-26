//! Another process's memory: read, written and queried by asking that process.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Another process `handle` names (not the caller).
pub(super) fn other_process(ctx: &ApiContext, handle: u32) -> Option<u32> {
    let me = ctx.shared.borrow().pid;
    if handle == u32::MAX {
        return None;
    }
    crate::win32::sync::process_id(ctx, handle).filter(|&pid| pid != me)
}

/// WriteProcessMemory of no bytes in this process where no byte could
/// be written (`xview::takes_no_bytes`, #2406).
pub(super) fn writes_nowhere(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> bool {
    name == "WriteProcessMemory" && a.get(3) == Some(&0) && !crate::win32::xview::takes_no_bytes(ctx, memory, a.get(1).copied().unwrap_or(0))
}

/// [`remote_memory`] of the process `a[0]` names, or this process's
/// [`writes_nowhere`]: ERROR_NOACCESS, the count left as it was.
pub(super) fn memory_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    match other_process(ctx, a.first().copied().unwrap_or(0) as u32) {
        Some(target) => remote_memory(ctx, memory, name, target, a),
        None => {
            set_error(ctx, 998);
            Some(ApiOutcome::wide(0, arg_count(name)?))
        }
    }
}

/// ReadProcessMemory and its kin on another process: asked of it
/// (`remote`). `a` are the call's arguments, the process first.
pub(super) fn remote_memory(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, target: u32, a: &[u64]) -> Option<ApiOutcome> {
    use crate::win32::remote::{ask, Reply, Request};
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let native = name.starts_with("Nt");
    let failure = |ctx: &ApiContext, code: u32| {
        set_error(ctx, code);
        Some(ApiOutcome::wide(if native { 0xC000_0005 } else { 0 }, count))
    };
    let copies = matches!(name, "ReadProcessMemory" | "NtReadVirtualMemory" | "WriteProcessMemory" | "NtWriteVirtualMemory");
    // No bytes: done, whatever the addresses (`xmap2349.c`, #2349), but
    // for WriteProcessMemory where no byte could be written:
    // ERROR_NOACCESS, the count left as it was (`xmap2406.c`, #2406).
    if copies && arg(3) == 0 {
        let nowhere = Request::Write { address: arg(1), bytes: Vec::new() };
        if name == "WriteProcessMemory" && matches!(ask(ctx, memory, target, nowhere), Some(Reply::Failed(_))) {
            return failure(ctx, 998);
        }
        if arg(4) != 0 {
            let _ = memory.write_ptr_at(arg(4), 0);
        }
        return Some(ApiOutcome::wide(if native { STATUS_SUCCESS } else { 1 }, count));
    }
    // A copy that did not all get there: ERROR_PARTIAL_COPY or
    // STATUS_PARTIAL_COPY with the count of what did (a read is all or
    // nothing: 0), as measured on Windows (`xmap2349.c`).
    let partial = |ctx: &ApiContext, memory: &mut dyn GuestMemory, copied: u64| {
        if arg(4) != 0 {
            let _ = memory.write_ptr_at(arg(4), copied);
        }
        set_error(ctx, 299);
        Some(ApiOutcome::wide(if native { 0x8000_000D } else { 0 }, count))
    };
    let request = match name {
        "ReadProcessMemory" | "NtReadVirtualMemory" => Request::Read { address: arg(1), size: arg(3).min(64 << 20) as u32 },
        "WriteProcessMemory" | "NtWriteVirtualMemory" => {
            // (This process's buffers and outs whole: a 64-bit program's
            // may be above 4 GiB, #2007.)
            let Some(bytes) = memory.read_bytes_at(arg(2), arg(3).min(64 << 20) as usize) else {
                return partial(ctx, memory, 0);
            };
            Request::Write { address: arg(1), bytes }
        }
        "VirtualAllocEx" => Request::Alloc { address: arg(1), size: arg(2), kind: arg(3) as u32, protect: arg(4) as u32 },
        "VirtualFreeEx" => Request::Free { address: arg(1), size: arg(2), kind: arg(3) as u32 },
        "VirtualProtectEx" => Request::Protect { address: arg(1), size: arg(2), protect: arg(3) as u32 },
        "VirtualQueryEx" => Request::Query { address: arg(1) },
        // MemoryBasicInformation only, as here (#247: Firefox's launcher
        // walks its suspended child's address space with it, for a free
        // region near a module).
        // MemoryMappedFilenameInformation: the name it says (#1410).
        "NtQueryVirtualMemory" if arg(2) == 2 => {
            use crate::win32::vmem::mapped_name;
            let name = mapped_name::of_process(ctx, memory, arg(0), arg(1));
            return Some(ApiOutcome::wide(u64::from(mapped_name::information(memory, name, arg(3), arg(4) as u32, arg(5))), count));
        }
        "NtQueryVirtualMemory" if arg(2) != 0 => return Some(ApiOutcome::wide(STATUS_INVALID_INFO_CLASS, count)),
        "NtQueryVirtualMemory" => Request::Query { address: arg(1) },
        _ => return None,
    };
    let reply = ask(ctx, memory, target, request);
    if std::env::var_os("OTW_TRACE_REMOTE").is_some() {
        eprintln!("[remote] {name} in {target:#x} at {:#x}: {reply:x?}", arg(1));
    }
    let reply = match reply {
        Some(reply) => reply,
        None => return failure(ctx, 299), // ERROR_PARTIAL_COPY
    };
    match (name, reply) {
        // An address past the process's space, as here.
        ("NtQueryVirtualMemory", Reply::Failed(_)) => Some(ApiOutcome::wide(0xC000_000D, count)),
        ("ReadProcessMemory" | "NtReadVirtualMemory" | "NtWriteVirtualMemory", Reply::Failed(299)) => partial(ctx, memory, 0),
        // (Nothing of it can be written there: ERROR_NOACCESS, the count
        // left as it was.)
        ("WriteProcessMemory", Reply::Failed(299)) => failure(ctx, 998),
        (_, Reply::Failed(code)) => failure(ctx, code),
        ("ReadProcessMemory" | "NtReadVirtualMemory", Reply::Bytes(bytes)) => {
            if memory.write_bytes_at(arg(2), &bytes).is_none() {
                return partial(ctx, memory, 0);
            }
            if arg(4) != 0 {
                let _ = memory.write_ptr_at(arg(4), bytes.len() as u64);
            }
            Some(ApiOutcome::wide(if native { STATUS_SUCCESS } else { 1 }, count))
        }
        ("WriteProcessMemory" | "NtWriteVirtualMemory", Reply::Value(written)) if written < arg(3).min(64 << 20) => partial(ctx, memory, written),
        ("WriteProcessMemory" | "NtWriteVirtualMemory", Reply::Value(written)) => {
            if arg(4) != 0 {
                let _ = memory.write_ptr_at(arg(4), written);
            }
            Some(ApiOutcome::wide(if native { STATUS_SUCCESS } else { 1 }, count))
        }
        ("VirtualAllocEx", Reply::Value(at)) => Some(ApiOutcome::wide(at, count)),
        ("VirtualFreeEx", Reply::Value(_)) => Some(ApiOutcome::wide(1, count)),
        ("VirtualProtectEx", Reply::Value(old)) => {
            if arg(4) != 0 {
                let _ = memory.write_u32_at(arg(4), old as u32);
            }
            Some(ApiOutcome::wide(1, count))
        }
        ("VirtualQueryEx", Reply::Bytes(bytes)) => {
            let n = bytes.len().min(arg(3) as usize);
            let _ = memory.write_bytes_at(arg(2), &bytes[..n]);
            Some(ApiOutcome::wide(n as u64, count))
        }
        // (process, address, class, buffer, length, &returned)
        ("NtQueryVirtualMemory", Reply::Bytes(bytes)) => {
            if arg(4) < bytes.len() as u64 {
                return Some(ApiOutcome::wide(STATUS_INFO_LENGTH_MISMATCH, count));
            }
            if memory.write_bytes_at(arg(3), &bytes).is_none() {
                return Some(ApiOutcome::wide(0xC000_0005, count));
            }
            if arg(5) != 0 {
                let _ = memory.write_ptr_at(arg(5), bytes.len() as u64);
            }
            Some(ApiOutcome::wide(STATUS_SUCCESS, count))
        }
        _ => failure(ctx, 87),
    }
}
