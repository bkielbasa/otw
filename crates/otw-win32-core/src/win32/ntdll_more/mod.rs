//! NTDLL functions a run of the conformance tests found OTW lacking
//! (#2255): the run-time library's counted strings, integer and GUID
//! text, code page conversions, CRC and random numbers (`strings`), bit
//! maps (`bitmaps`), time fields, the timer resolution and the counters
//! (`timefields`), the native names of what KERNEL32 does and the
//! loader's queries (`native`), environments (`env`) and DOS paths
//! (`path`). A second round, against `ntdll2255.c`: UTF-8, OEM and size
//! conversions (`codepages`), access control lists and tokens (`acls`),
//! the registry (`keys`), times, bits and compression (`numbers`), the
//! loader, jobs, locks and threads (`objects`).
//!
//! What each does is Microsoft's documentation of it and, where that
//! says nothing, what Windows Server 2025 answered the probe
//! `scripts/windows-oracle/conf2255.c` (testdata/conf2255-windows-x64.txt
//! and -x86.txt).
//!
//! They are part of the NT layer (`nt::arg_count`, `nt::call`, through
//! `ntnative`): every argument whole, for 32-bit programs through `x86`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

mod acls;
mod bitmaps;
mod codepages;
mod env;
mod keys;
mod native;
pub use native::forget_module;
mod numbers;
mod objects;
mod path;
mod strings;
mod timefields;

pub(crate) const STATUS_SUCCESS: u32 = 0;
pub(crate) const STATUS_TIMEOUT: u32 = 0x102;
pub(crate) const STATUS_BUFFER_OVERFLOW: u32 = 0x8000_0005;
pub(crate) const STATUS_ACCESS_VIOLATION: u32 = 0xC000_0005;
pub(crate) const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
pub(crate) const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
pub(crate) const STATUS_ACCESS_DENIED: u32 = 0xC000_0022;
pub(crate) const STATUS_BUFFER_TOO_SMALL: u32 = 0xC000_0023;
pub(crate) const STATUS_OBJECT_NAME_INVALID: u32 = 0xC000_0033;
pub(crate) const STATUS_OBJECT_NAME_NOT_FOUND: u32 = 0xC000_0034;
pub(crate) const STATUS_OBJECT_PATH_NOT_FOUND: u32 = 0xC000_003A;
pub(crate) const STATUS_OBJECT_PATH_SYNTAX_BAD: u32 = 0xC000_003B;
pub(crate) const STATUS_RANGE_NOT_LOCKED: u32 = 0xC000_007E;
pub(crate) const STATUS_BAD_DESCRIPTOR_FORMAT: u32 = 0xC000_00E7;
pub(crate) const STATUS_INVALID_PARAMETER_1: u32 = 0xC000_00EF;
pub(crate) const STATUS_VARIABLE_NOT_FOUND: u32 = 0xC000_0100;
pub(crate) const STATUS_NAME_TOO_LONG: u32 = 0xC000_0106;
pub(crate) const STATUS_DLL_NOT_FOUND: u32 = 0xC000_0135;
pub(crate) const STATUS_TIMER_RESOLUTION_NOT_SET: u32 = 0xC000_0245;
pub(crate) const STATUS_NO_MEMORY: u32 = 0xC000_0017;

pub fn arg_count(name: &str) -> Option<usize> {
    strings::arg_count(name)
        .or_else(|| bitmaps::arg_count(name))
        .or_else(|| timefields::arg_count(name))
        .or_else(|| native::arg_count(name))
        .or_else(|| env::arg_count(name))
        .or_else(|| path::arg_count(name))
        .or_else(|| codepages::arg_count(name))
        .or_else(|| acls::arg_count(name))
        .or_else(|| keys::arg_count(name))
        .or_else(|| numbers::arg_count(name))
        .or_else(|| objects::arg_count(name))
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if name == "RtlExitUserProcess" {
        return native::exit_process(ctx, memory, a);
    }
    if name == "RtlExitUserThread" {
        return objects::exit_thread(ctx, memory, a);
    }
    let value = strings::call(ctx, memory, name, a)
        .or_else(|| bitmaps::call(memory, name, a))
        .or_else(|| timefields::call(ctx, memory, name, a))
        .or_else(|| native::call(ctx, memory, name, a))
        .or_else(|| env::call(ctx, memory, name, a))
        .or_else(|| path::call(ctx, memory, name, a))
        .or_else(|| codepages::call(ctx, memory, name, a))
        .or_else(|| acls::call(ctx, memory, name, a))
        .or_else(|| keys::call(ctx, memory, name, a))
        .or_else(|| numbers::call(ctx, memory, name, a))
        .or_else(|| objects::call(ctx, memory, name, a))?;
    Some(ApiOutcome::wide(value, count))
}

/// The 64-bit integers a 32-bit program passes by value: two stack slots
/// each (`x86::joined`).
pub fn joined(name: &str) -> &'static [usize] {
    match name {
        "RtlFindMostSignificantBit" | "RtlFindLeastSignificantBit" | "RtlInt64ToUnicodeString" => &[0],
        "RtlImageNtHeaderEx" => &[2],
        _ => &[],
    }
}

// ── What the groups share ───────────────────────────────────────────────

fn arg(a: &[u64], index: usize) -> u64 {
    a.get(index).copied().unwrap_or(0)
}

fn read_u16(memory: &mut dyn GuestMemory, va: u64) -> u16 {
    memory.read_bytes_at(va, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
}

fn write_u16(memory: &mut dyn GuestMemory, va: u64, value: u16) {
    let _ = memory.write_bytes_at(va, &value.to_le_bytes());
}

/// A STRING or UNICODE_STRING: Length, MaximumLength (bytes), Buffer.
fn counted(memory: &mut dyn GuestMemory, va: u64) -> (u16, u16, u64) {
    let buffer = memory.read_ptr_at(va + u64::from(memory.ptr_size())).unwrap_or(0);
    (read_u16(memory, va), read_u16(memory, va + 2), buffer)
}

fn set_counted(memory: &mut dyn GuestMemory, va: u64, length: u16, maximum: u16, buffer: u64) {
    write_u16(memory, va, length);
    write_u16(memory, va + 2, maximum);
    let _ = memory.write_ptr_at(va + u64::from(memory.ptr_size()), buffer);
}

/// A counted string's bytes.
fn counted_bytes(memory: &mut dyn GuestMemory, va: u64) -> Vec<u8> {
    let (length, _, buffer) = counted(memory, va);
    memory.read_bytes_at(buffer, length as usize).unwrap_or_default()
}

/// A UNICODE_STRING's characters.
fn counted_wide(memory: &mut dyn GuestMemory, va: u64) -> Vec<u16> {
    counted_bytes(memory, va).chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

fn wide_bytes(units: &[u16]) -> Vec<u8> {
    units.iter().flat_map(|u| u.to_le_bytes()).collect()
}

/// A block of the process's heap, as the run-time library's own
/// allocations are (RtlFreeUnicodeString frees them): 0 when there is none.
fn alloc(ctx: &ApiContext, bytes: usize) -> u32 {
    ctx.shared.borrow_mut().heap.alloc(bytes.max(2) as u32).unwrap_or(0)
}

fn free(ctx: &ApiContext, va: u32) {
    if va != 0 {
        ctx.shared.borrow_mut().heap.free(va);
    }
}

/// `text` and its terminator in a heap block.
fn alloc_wide(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &[u16]) -> u32 {
    let va = alloc(ctx, (text.len() + 1) * 2);
    if va != 0 {
        let mut bytes = wide_bytes(text);
        bytes.extend_from_slice(&[0, 0]);
        let _ = memory.write_bytes(va, &bytes);
    }
    va
}

/// A function of KERNEL32's or ADVAPI32's, with whole arguments: the NT
/// layer's own if it has it, else the 32-bit handlers'.
fn win32(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u64]) -> u64 {
    if crate::win32::nt::arg_count(name).is_some() || crate::win32::nt6::arg_count(name).is_some() || crate::win32::ipc::arg_count(name).is_some() {
        let outcome = crate::win32::ipc::call(ctx, memory, name, args)
            .or_else(|| crate::win32::nt::call(ctx, memory, name, args))
            .or_else(|| crate::win32::nt6::call(ctx, memory, name, args));
        if let Some(outcome) = outcome {
            return outcome.wide.unwrap_or(u64::from(outcome.value));
        }
    }
    let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
    crate::win32::x64::with_whole(ctx, args, || {
        crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), &narrow, 0).map_or(0, |o| u64::from(o.value))
    })
}

fn last_error(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().last_error
}

/// The status of a Win32 call that failed with `error`.
fn status_of(error: u32) -> u32 {
    match error {
        0 => STATUS_SUCCESS,
        2 => STATUS_OBJECT_NAME_NOT_FOUND,
        3 => STATUS_OBJECT_PATH_NOT_FOUND,
        5 => STATUS_ACCESS_DENIED,
        6 => STATUS_INVALID_HANDLE,
        8 => STATUS_NO_MEMORY,
        158 => STATUS_RANGE_NOT_LOCKED,
        258 => STATUS_TIMEOUT,
        1309 => 0xC000_005C, // STATUS_NO_IMPERSONATION_TOKEN
        _ => STATUS_INVALID_PARAMETER,
    }
}

#[cfg(test)]
pub mod testing;
