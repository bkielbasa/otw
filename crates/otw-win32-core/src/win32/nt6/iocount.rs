//! KERNEL32's GetProcessIoCounters (#2197: VS Code's Code.exe imports it;
//! Chromium's process metrics read a process's I/O with it).
//!
//! As measured on Windows (`scripts/windows-oracle/vsc2197.c`, section
//! `ioc`, Server 2025 and 2022, x86 and x64 alike):
//!
//! - the process's own counters, an IO_COUNTERS of six 64-bit counts (48
//!   bytes): read, write and other operations, then the bytes each moved.
//!   Writing 4096 and 100 bytes to a file and reading it back (4196
//!   bytes, then 0 at its end) added 2 reads of 4196 bytes and the writes
//!   (the probe's own lines among them); opening it and asking its size
//!   added other operations. Two calls in a row: the same counts.
//! - NULL, or a handle that is no process (an event):
//!   ERROR_INVALID_HANDLE; a handle opened with
//!   PROCESS_QUERY_LIMITED_INFORMATION answers.
//!
//! OTW counts what a 64-bit program's ReadFile, WriteFile, NtReadFile and
//! NtWriteFile that succeeded moved, and as other operations its opens
//! (CreateFile, NtCreateFile, NtOpenFile) and device controls
//! (DeviceIoControl, NtDeviceIoControlFile, NtFsControlFile, their input
//! and output sizes as their bytes). Windows counts in its I/O manager,
//! whoever asks; another process's counters are that process's to tell
//! (ERROR_ACCESS_DENIED here).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{fail, own_process};
use crate::kernel::pe::ImportName;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_NOACCESS: u32 = 998;

/// A process's I/O counts: operations and bytes, read, write and other
/// (IO_COUNTERS' order).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Tally {
    pub reads: u64,
    pub writes: u64,
    pub others: u64,
    pub read_bytes: u64,
    pub write_bytes: u64,
    pub other_bytes: u64,
}

impl Tally {
    /// IO_COUNTERS' 48 bytes.
    pub fn bytes(&self) -> [u8; 48] {
        let mut out = [0u8; 48];
        for (i, v) in [self.reads, self.writes, self.others, self.read_bytes, self.write_bytes, self.other_bytes].iter().enumerate() {
            out[i * 8..i * 8 + 8].copy_from_slice(&v.to_le_bytes());
        }
        out
    }
}

pub fn arg_count(name: &str) -> Option<usize> {
    (name == "GetProcessIoCounters").then_some(2)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let process = a.first().copied().unwrap_or(0);
    match own_process(ctx, process) {
        Some(true) if process != 0 => {}
        Some(false) => return Some(fail(ctx, ERROR_ACCESS_DENIED)),
        _ => return Some(fail(ctx, ERROR_INVALID_HANDLE)),
    }
    let tally = *ctx.shared.borrow().ext.get::<Tally>();
    match memory.write_bytes_at(a.get(1).copied().unwrap_or(0), &tally.bytes()) {
        Some(()) => Some(1),
        None => Some(fail(ctx, ERROR_NOACCESS)),
    }
}

/// What a 64-bit call `name` (its whole arguments `a`) that answered
/// `outcome` adds to the process's counts.
pub fn note(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &ImportName, a: &[u64], outcome: &ApiOutcome) {
    let Some(text) = name.as_str() else { return };
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let value = outcome.wide.unwrap_or(u64::from(outcome.value));
    let added = match text {
        // (file, buffer, size, &done, overlapped): TRUE.
        "ReadFile" | "WriteFile" if value as u32 != 0 => {
            let done = if arg(3) != 0 { memory.read_u32_at(arg(3)).map_or(arg(2), u64::from) } else { arg(2) & u64::from(u32::MAX) };
            Some((text == "ReadFile", true, done))
        }
        // (file, event, apc, context, &iosb, buffer, size, ...):
        // STATUS_SUCCESS, the bytes in the status block's Information.
        "NtReadFile" | "ZwReadFile" | "NtWriteFile" | "ZwWriteFile" if value as u32 == 0 => {
            let wide = memory.ptr_size() == 8;
            let done = memory.read_ptr_at(arg(4) + if wide { 8 } else { 4 }).unwrap_or(0);
            Some((text.ends_with("ReadFile"), true, done))
        }
        "CreateFileW" | "CreateFileA" | "CreateFile2" if value as u32 != u32::MAX && value != 0 => Some((false, false, 0)),
        "NtCreateFile" | "ZwCreateFile" | "NtOpenFile" | "ZwOpenFile" if value as u32 == 0 => Some((false, false, 0)),
        // (device, code, in, in size, out, out size, &returned, ...).
        "DeviceIoControl" if value as u32 != 0 => Some((false, false, (arg(3) & 0xFFFF_FFFF) + (arg(5) & 0xFFFF_FFFF))),
        // (file, event, apc, context, &iosb, code, in, in size, out, out size).
        "NtDeviceIoControlFile" | "ZwDeviceIoControlFile" | "NtFsControlFile" | "ZwFsControlFile" if value as u32 == 0 => {
            Some((false, false, (arg(7) & 0xFFFF_FFFF) + (arg(9) & 0xFFFF_FFFF)))
        }
        _ => None,
    };
    let Some((read, transfer, bytes)) = added else { return };
    let mut shared = ctx.shared.borrow_mut();
    let tally = shared.ext.get_mut::<Tally>();
    match (transfer, read) {
        (true, true) => {
            tally.reads += 1;
            tally.read_bytes += bytes;
        }
        (true, false) => {
            tally.writes += 1;
            tally.write_bytes += bytes;
        }
        _ => {
            tally.others += 1;
            tally.other_bytes += bytes;
        }
    }
}

#[cfg(test)]
#[path = "iocount_tests.rs"]
mod tests;
