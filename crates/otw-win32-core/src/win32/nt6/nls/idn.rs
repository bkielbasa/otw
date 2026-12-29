//! IdnToAscii, IdnToUnicode and IdnToNameprepUnicode (KERNEL32's and
//! normaliz.dll's) and NTDLL's RtlIdnTo* (#2622), as Windows answered
//! `idn2622.c`: their arguments, errors and room. The names' work is
//! `unicode::idna`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::unicode::{idn_convert, IdnOperation, IdnRefused};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_INVALID_NAME: u32 = 123;
const ERROR_INVALID_FLAGS: u32 = 1004;

pub(super) const STATUS_SUCCESS: u32 = 0;
pub(super) const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
pub(super) const STATUS_BUFFER_TOO_SMALL: u32 = 0xC000_0023;
const STATUS_INVALID_IDN_NORMALIZATION: u32 = 0xC000_0716;

fn operation(name: &str) -> IdnOperation {
    match name {
        "IdnToAscii" | "RtlIdnToAscii" => IdnOperation::Ascii,
        "IdnToUnicode" | "RtlIdnToUnicode" => IdnOperation::Unicode,
        _ => IdnOperation::Nameprep,
    }
}

/// The text converted: `length` units, -1 for all up to a NUL, one NUL at
/// the end kept.
fn converted(memory: &mut dyn GuestMemory, operation: IdnOperation, flags: u32, source: u64, length: i32) -> Result<Vec<u16>, IdnRefused> {
    let mut text = super::units(memory, source, length);
    if length < 0 {
        text.push(0);
    }
    let terminated = text.last() == Some(&0);
    text.truncate(text.len() - usize::from(terminated));
    if text.is_empty() || text.contains(&0) {
        return Err(IdnRefused::Name);
    }
    let mut out = idn_convert(operation, flags, &text)?;
    if terminated {
        out.push(0);
    }
    Ok(out)
}

/// (flags, source, length, destination, room): the units written, or with
/// no room those needed; 0 with the last error when it fails.
pub(super) fn win32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> u64 {
    let operation = operation(name);
    let (flags, source, length) = (a[0] as u32, a[1], a[2] as i32);
    let (destination, room) = (a[3], a[4] as i32);
    let fail = |code| {
        ctx.shared.borrow_mut().last_error = code;
        0
    };
    if flags & !operation.flags() != 0 {
        return fail(ERROR_INVALID_FLAGS);
    }
    if source == 0 || length < -1 || room < 0 || (destination == 0 && room > 0) {
        return fail(ERROR_INVALID_PARAMETER);
    }
    match converted(memory, operation, flags, source, length) {
        Err(IdnRefused::Name) => fail(ERROR_INVALID_NAME),
        Err(IdnRefused::Long) => fail(ERROR_INSUFFICIENT_BUFFER),
        Ok(out) if room == 0 => out.len() as u64,
        Ok(out) if out.len() > room as usize => fail(ERROR_INSUFFICIENT_BUFFER),
        Ok(out) => {
            crate::win32::unicode::write_wide_at(memory, destination, &out, false);
            out.len() as u64
        }
    }
}

/// (flags, source, length, destination, LONG *room): an NTSTATUS, the room
/// becoming the length. The last error stays.
pub(super) fn native(memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> u64 {
    let operation = operation(name);
    let (flags, source, length) = (a[0] as u32, a[1], a[2] as i32);
    let (destination, size) = (a[3], a[4]);
    let room = if size == 0 { -1 } else { memory.read_u32_at(size).map_or(-1, |room| room as i32) };
    if flags & !operation.flags() != 0 || source == 0 || length < -1 || room < 0 || (destination == 0 && room > 0) {
        return u64::from(STATUS_INVALID_PARAMETER);
    }
    // RtlIdnToUnicode leaves the room as it was when it fails; the others
    // clear it.
    let failed = |memory: &mut dyn GuestMemory, status: u32| {
        if operation != IdnOperation::Unicode {
            let _ = memory.write_u32_at(size, 0);
        }
        u64::from(status)
    };
    match converted(memory, operation, flags, source, length) {
        Err(IdnRefused::Name) => failed(memory, STATUS_INVALID_IDN_NORMALIZATION),
        Err(IdnRefused::Long) => failed(memory, STATUS_BUFFER_TOO_SMALL),
        Ok(out) if room > 0 && out.len() > room as usize => failed(memory, STATUS_BUFFER_TOO_SMALL),
        Ok(out) => {
            if room > 0 {
                crate::win32::unicode::write_wide_at(memory, destination, &out, false);
            }
            let _ = memory.write_u32_at(size, out.len() as u32);
            u64::from(STATUS_SUCCESS)
        }
    }
}

#[cfg(test)]
#[path = "idn_tests.rs"]
mod tests;
