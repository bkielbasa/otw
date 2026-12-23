//! DBGHELP's symbol handler and stack walk, and KERNEL32's debugging
//! API as far as OTW's processes have it: what crash reporters and
//! loggers call (Firefox's, Chromium's crashpad, the .NET runtime's, game
//! engines'): SymInitialize and the module list (`sym`), symbols from
//! the modules' export tables (OTW's images have no PDB: as Windows
//! answers without one), StackWalk64 and RtlCaptureStackBackTrace
//! (`walk`), UnDecorateSymbolName (`undname`), and the calls a debugger
//! and its debuggee make (`debug`). Each is as measured on Windows
//! (`scripts/windows-oracle/dbg1613.c`, #1613).
//!
//! Arguments arrive in full width (`nt6`'s way); a 32-bit caller's
//! DWORD64 arguments are joined from their two slots (`joined`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory};

pub mod debug;
mod sym;
pub mod undname;
pub mod walk;

pub use sym::State;

/// The arguments of each function (one per argument, whatever its width).
pub fn arg_count(name: &str) -> Option<usize> {
    sym::arg_count(name).or_else(|| walk::arg_count(name)).or_else(|| debug::arg_count(name))
}

/// The arguments that are 64-bit integers passed by value (two stack
/// slots each for a 32-bit caller).
pub fn joined(name: &str) -> &'static [usize] {
    match name {
        "SymGetModuleBase64" | "SymFunctionTableAccess64" | "SymFromAddr" | "SymFromAddrW" | "SymGetSymFromAddr64"
        | "SymGetModuleInfo64" | "SymGetModuleInfoW64" | "SymGetLineFromAddr64" | "SymGetLineFromAddrW64"
        | "SymUnloadModule64" => &[1],
        "SymLoadModuleEx" | "SymLoadModuleExW" | "SymLoadModule64" => &[4],
        _ => &[],
    }
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    sym::call(ctx, memory, name, a).or_else(|| walk::call(ctx, memory, name, a)).or_else(|| debug::call(ctx, memory, name, a))
}

// ── Guest memory at whole addresses ─────────────────────────────────────

fn read(memory: &mut dyn GuestMemory, va: u64, len: usize) -> Option<Vec<u8>> {
    if va == 0 {
        return None;
    }
    if va <= u64::from(u32::MAX) {
        return memory.read_bytes(va as u32, len);
    }
    memory.read_bytes_at(va, len)
}

fn write(memory: &mut dyn GuestMemory, va: u64, bytes: &[u8]) -> bool {
    if va == 0 {
        return false;
    }
    if va <= u64::from(u32::MAX) {
        return memory.write_bytes(va as u32, bytes).is_some();
    }
    memory.write_bytes_at(va, bytes).is_some()
}

fn rd32(memory: &mut dyn GuestMemory, va: u64) -> Option<u32> {
    read(memory, va, 4).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes)
}

fn rd64(memory: &mut dyn GuestMemory, va: u64) -> Option<u64> {
    read(memory, va, 8).and_then(|b| b.try_into().ok()).map(u64::from_le_bytes)
}

fn wr32(memory: &mut dyn GuestMemory, va: u64, value: u32) -> bool {
    write(memory, va, &value.to_le_bytes())
}

fn wr64(memory: &mut dyn GuestMemory, va: u64, value: u64) -> bool {
    write(memory, va, &value.to_le_bytes())
}

/// A terminated string at `va`, ANSI or UTF-16.
fn read_string(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Option<String> {
    if va == 0 {
        return None;
    }
    let mut units = Vec::new();
    for i in 0..4096u64 {
        let unit = if wide {
            read(memory, va + i * 2, 2).map(|b| u16::from_le_bytes([b[0], b[1]]))?
        } else {
            u16::from(read(memory, va + i, 1)?[0])
        };
        if unit == 0 {
            break;
        }
        units.push(unit);
    }
    Some(if wide {
        String::from_utf16_lossy(&units)
    } else {
        let bytes: Vec<u8> = units.iter().map(|&u| u as u8).collect();
        crate::win32::unicode::ansi_to_string(&bytes)
    })
}

/// `text` terminated, ANSI or UTF-16, as guest bytes.
fn string_bytes(text: &str, wide: bool) -> Vec<u8> {
    if wide {
        text.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect()
    } else {
        let mut bytes = crate::win32::unicode::string_to_cp(text);
        bytes.push(0);
        bytes
    }
}

fn set_error(ctx: &ApiContext, code: u32) {
    ctx.shared.borrow_mut().last_error = code;
}

fn last_error(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().last_error
}

/// Whether `handle` is this process (its pseudo handle or a handle to it).
fn own_process(ctx: &ApiContext, handle: u64) -> bool {
    handle as u32 == u32::MAX || crate::win32::sync::process_id(ctx, handle as u32) == Some(ctx.shared.borrow().pid)
}

/// Whether the process is a 64-bit one (x64 or ARM64).
fn wide_process(memory: &dyn GuestMemory) -> bool {
    memory.ptr_size() == 8
}

#[cfg(test)]
#[path = "test_support.rs"]
mod test_support;
