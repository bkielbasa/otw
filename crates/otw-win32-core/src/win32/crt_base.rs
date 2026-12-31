//! C runtime helpers shared with the Win32 core (#2821): narrow and wide
//! string reading, unit case folding, command-line splitting, ARM64
//! `longjmp` register restoration, and line-buffered guest stderr output.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::io::Write;

use crate::kernel::memory::FullRegisters;
use crate::win32::{GuestMemory, GuestMemoryAt};

/// Set in `ApiContext::builtin` when the program's import table names one
/// of the MSVCRT data blocks filled in at the first runtime call (#2328).
pub const IMPORTED_BLOCKS: &str = "__msvcrt_blocks";

/// Whether `dll` is MSVCRT.DLL.
pub fn is_msvcrt(dll: &str) -> bool {
    dll.eq_ignore_ascii_case("msvcrt.dll") || dll.eq_ignore_ascii_case("msvcrt")
}

/// Split a command line as the C library does
/// ([`c_arguments`](crate::kernel::image::c_arguments)).
pub fn split_command_line(units: &[u16]) -> Vec<Vec<u16>> {
    crate::kernel::image::c_arguments(units)
}

/// A NUL-terminated string of `unit`-byte characters at a 64-bit address,
/// read a page at a time so that neither its length nor the end of its
/// mapping cuts it short.
pub fn units_until_nul(memory: &mut dyn GuestMemory, va: u64, unit: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    if va == 0 {
        return bytes;
    }
    let mut at = va;
    while bytes.len() < 1 << 26 {
        let length = (0x1000 - (at & 0xFFF)) as usize;
        let length = if length < unit { unit } else { length - length % unit };
        // A mapping smaller than a page: fall back to short reads.
        let Some(chunk) = [length, 64.min(length), unit].into_iter().find_map(|n| memory.read_bytes_at(at, n)) else {
            break;
        };
        let length = chunk.len();
        if let Some(end) = chunk.chunks_exact(unit).position(|c| c.iter().all(|&b| b == 0)) {
            bytes.extend_from_slice(&chunk[..end * unit]);
            return bytes;
        }
        bytes.extend_from_slice(&chunk);
        at += length as u64;
    }
    bytes
}

/// Read a NUL-terminated narrow string at a 64-bit guest address.
pub fn cstr(memory: &mut dyn GuestMemory, va: u64) -> Vec<u8> {
    units_until_nul(memory, va, 1)
}

/// Read a NUL-terminated UTF-16 string at a 64-bit guest address.
pub fn wstr(memory: &mut dyn GuestMemory, va: u64) -> Vec<u16> {
    units_until_nul(memory, va, 2).chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

/// Lowercase one UTF-16 code unit when it maps to a single BMP code unit.
pub fn lower_unit(unit: u16) -> u16 {
    char::from_u32(unit as u32)
        .map(|c| {
            let mut l = c.to_lowercase();
            if l.len() == 1 { l.next().unwrap_or(c) as u32 as u16 } else { unit }
        })
        .unwrap_or(unit)
}

/// Uppercase one UTF-16 code unit when it maps to a single BMP code unit.
pub fn upper_unit(unit: u16) -> u16 {
    char::from_u32(unit as u32)
        .map(|c| {
            let mut u = c.to_uppercase();
            if u.len() == 1 { u.next().unwrap_or(c) as u32 as u16 } else { unit }
        })
        .unwrap_or(unit)
}

/// Restore an ARM64 `_JUMP_BUFFER` (`setjmp` / `longjmp`, #2733) into
/// `registers`.
pub fn restore_arm64_jump(memory: &mut dyn GuestMemory, buffer: u64, registers: &mut FullRegisters) {
    const X19: u64 = 0x10;
    const LR: u64 = 0x68;
    const SP: u64 = 0x70;
    const FPCR: u64 = 0x78;
    const FPSR: u64 = 0x7C;
    const D8: u64 = 0x80;

    let word = |memory: &mut dyn GuestMemory, offset: u64| memory.read_u64_at(buffer + offset).unwrap_or(0);
    for index in 0..11 {
        registers.arm64_x[19 + index] = word(memory, X19 + 8 * index as u64);
    }
    registers.arm64_x[30] = word(memory, LR);
    registers.arm64_pc = registers.arm64_x[30];
    registers.arm64_sp = word(memory, SP);
    registers.fpcr = memory.read_u32_at(buffer + FPCR).unwrap_or(0);
    registers.fpsr = memory.read_u32_at(buffer + FPSR).unwrap_or(0);
    for index in 0..8 {
        registers.v[8 + index] = u128::from(word(memory, D8 + 8 * index as u64)).to_le_bytes();
    }
}

/// A program's stderr with no console, gathered into whole lines before
/// it reaches the runner's own stderr (`lockless`'s `fputc` too, #366).
pub struct StderrLines(std::sync::Mutex<crate::platform::lines::Lines>);

impl StderrLines {
    pub const fn new() -> Self {
        Self(std::sync::Mutex::new(crate::platform::lines::Lines::new()))
    }

    /// Take `bytes`; `out` gets the lines they complete, each with its
    /// line break, all in one write (outside this gatherer's lock).
    pub fn write(&self, bytes: &[u8], out: impl FnOnce(&[u8]) -> Option<()>) -> Option<()> {
        let mut whole = Vec::new();
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).write(bytes, &mut |line| {
            whole.extend_from_slice(line);
            whole.push(b'\n');
        });
        if whole.is_empty() {
            return Some(());
        }
        out(&whole)
    }

    /// Hand out a line not ended yet (the program ends).
    pub fn flush(&self, out: impl FnOnce(&[u8]) -> Option<()>) -> Option<()> {
        let mut rest = Vec::new();
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).flush(&mut |line| rest.extend_from_slice(line));
        if rest.is_empty() {
            return Some(());
        }
        rest.push(b'\n');
        out(&rest)
    }
}

impl Default for StderrLines {
    fn default() -> Self {
        Self::new()
    }
}

static STDERR_LINES: StderrLines = StderrLines::new();

/// Write `bytes` of a program's stderr (no console) to the runner's
/// stderr, a whole line at a time ([`StderrLines`]).
pub fn to_stderr(bytes: &[u8]) -> Option<()> {
    STDERR_LINES.write(bytes, |lines| std::io::stderr().write_all(lines).ok())
}

/// A program ends: what it wrote to stderr after its last line break.
pub fn flush_stderr() {
    let _ = STDERR_LINES.flush(|rest| std::io::stderr().write_all(rest).ok());
}
