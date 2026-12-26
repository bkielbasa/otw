//! NTDLL's NtQueryDirectoryObject (#2210): what an object directory
//! holds. The MSYS2 runtime lists its processes by it (the `cygpid.N`
//! sections in its directory): `ps` showed none, and a terminal's Ctrl+C,
//! sent to each process of the foreground group, reached none.
//!
//! What Windows answers is `scripts/windows-oracle/ntdir2210.c`
//! (`testdata/ntdir2210-windows.txt` x64, `testdata/ntdir2210-x86-
//! windows.txt` a 32-bit program; Server 2025 and 2022 alike): an
//! OBJECT_DIRECTORY_INFORMATION (name, type name) for each object and one
//! of zeros after the last, then the strings, each with its NUL; the
//! context counts the entries given. The two widths differ where nothing
//! is given: a 64-bit program gets the entry of zeros and its size at the
//! end and STATUS_MORE_ENTRIES when nothing fits and one entry was not
//! asked for; a 32-bit one gets nothing written, a returned length of 0
//! with every failure but a buffer too small, and its context moves on
//! only when it asked for the returned length.
//!
//! Also the heap list's debug buffer the runtime asks for when a program
//! reads `/proc/self/maps` (grep's libsigsegv does as it starts):
//! RtlCreateQueryDebugBuffer has none to give, NULL as when memory is
//! short, which leaves the heaps out of the list.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const STATUS_SUCCESS: u32 = 0;
const STATUS_MORE_ENTRIES: u32 = 0x0000_0105;
const STATUS_NO_MORE_ENTRIES: u32 = 0x8000_001A;
const STATUS_ACCESS_VIOLATION: u32 = 0xC000_0005;
const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
const STATUS_BUFFER_TOO_SMALL: u32 = 0xC000_0023;
const STATUS_OBJECT_TYPE_MISMATCH: u32 = 0xC000_0024;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "NtQueryDirectoryObject" => 7,
        "RtlCreateQueryDebugBuffer" => 2,
        "RtlDestroyQueryDebugBuffer" => 1,
        "RtlQueryProcessDebugInformation" => 3,
        _ => return None,
    })
}

/// What one call gives.
#[derive(Debug, PartialEq)]
struct Answer {
    status: u32,
    /// The entries given, of those from the start asked for.
    given: usize,
    /// Whether an entry of zeros is written though none is given.
    zeros: bool,
    /// The returned length.
    length: u32,
}

/// The bytes an entry's strings take, with their NULs.
fn strings(entry: &(String, &'static str)) -> u32 {
    (entry.0.encode_utf16().count() as u32 + 1 + entry.1.len() as u32 + 1) * 2
}

/// The answer for the entries `left` in a buffer of `room` bytes.
fn answer(left: &[(String, &'static str)], room: u32, single: bool, x64: bool) -> Answer {
    let entry = if x64 { 32 } else { 16 };
    if left.is_empty() {
        let length = if x64 { entry } else { 0 };
        return Answer { status: STATUS_NO_MORE_ENTRIES, given: 0, zeros: x64, length };
    }
    let wanted = if single { 1 } else { left.len() };
    let mut used = entry;
    let mut given = 0;
    for object in &left[..wanted] {
        let size = entry + strings(object);
        if used + size > room {
            break;
        }
        used += size;
        given += 1;
    }
    if given == wanted {
        return Answer { status: STATUS_SUCCESS, given, zeros: false, length: used };
    }
    if given > 0 || (x64 && !single) {
        return Answer { status: STATUS_MORE_ENTRIES, given, zeros: given == 0, length: used };
    }
    Answer { status: STATUS_BUFFER_TOO_SMALL, given: 0, zeros: x64, length: used + entry + strings(&left[0]) }
}

/// The buffer at `at` for `entries`: the array, its entry of zeros, the
/// strings.
fn layout(entries: &[(String, &'static str)], at: u64, x64: bool) -> Vec<u8> {
    let (entry, ptr) = if x64 { (32, 8) } else { (16, 4) };
    let mut array = Vec::new();
    let mut text = Vec::new();
    let first = at + (entries.len() as u64 + 1) * entry;
    for (name, kind) in entries {
        for string in [name.as_str(), *kind] {
            let units: Vec<u8> = string.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            let size = units.len() as u16;
            let start = array.len();
            array.extend_from_slice(&(size - 2).to_le_bytes());
            array.extend_from_slice(&size.to_le_bytes());
            array.resize(start + ptr, 0);
            array.extend_from_slice(&(first + text.len() as u64).to_le_bytes()[..ptr]);
            text.extend_from_slice(&units);
        }
    }
    array.resize(array.len() + entry as usize, 0);
    array.extend_from_slice(&text);
    array
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let done = |status: u32| Some(ApiOutcome::wide(u64::from(status), count));
    match name {
        "RtlCreateQueryDebugBuffer" => return Some(ApiOutcome::wide(0, count)),
        // (No buffer was given out: none is anyone's.)
        "RtlDestroyQueryDebugBuffer" | "RtlQueryProcessDebugInformation" => return done(STATUS_INVALID_PARAMETER),
        _ => {}
    }
    // (directory, buffer, length, one entry, from the start, &context,
    // &returned length)
    let x64 = memory.ptr_size() == 8;
    let (buffer, room, single, restart) = (arg(1), p(2), p(3) & 0xFF != 0, p(4) & 0xFF != 0);
    let (context, returned) = (arg(5), arg(6));
    let Some(path) = ctx.shared.borrow().nt.directories.get(&p(0)).cloned() else {
        if !x64 && returned != 0 {
            let _ = memory.write_u32_at(returned, 0);
        }
        return done(if crate::win32::no_handle::is_no_handle(ctx, p(0)) { STATUS_INVALID_HANDLE } else { STATUS_OBJECT_TYPE_MISMATCH });
    };
    let links = crate::win32::ntnames::links();
    let mut all = crate::win32::kobj::with(|k| k.directory(&path, &links));
    // (A directory with nothing in it is in the listing too, #2334.)
    crate::win32::ntnames::list_directories(&path, &mut all);
    let start = if restart {
        0
    } else {
        match memory.read_u32_at(context) {
            Some(start) => start as usize,
            None => return done(STATUS_ACCESS_VIOLATION),
        }
    };
    let left = &all[start.min(all.len())..];
    let answer = answer(left, room, single, x64);
    let entry = if x64 { 32 } else { 16 };
    let bytes = if answer.given > 0 {
        layout(&left[..answer.given], buffer, x64)
    } else if answer.zeros && room >= entry {
        vec![0; entry as usize]
    } else {
        Vec::new()
    };
    if !bytes.is_empty() && memory.write_bytes_at(buffer, &bytes).is_none() {
        return done(STATUS_ACCESS_VIOLATION);
    }
    if returned != 0 {
        let _ = memory.write_u32_at(returned, answer.length);
    }
    if answer.given > 0 && (x64 || returned != 0) {
        let _ = memory.write_u32_at(context, (start + answer.given) as u32);
    }
    done(answer.status)
}

#[cfg(all(test, feature = "std"))]
#[path = "ntdirectory_tests.rs"]
mod tests;
