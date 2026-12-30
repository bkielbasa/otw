//! RPCRT4's small UUID functions (#2927): `UuidIsNil` (OpenMPT asks it at
//! its start), `UuidEqual`, `UuidCompare`, `UuidCreateNil` and
//! `UuidFromStringA`/`W`.
//!
//! As measured on Windows (`scripts/windows-oracle/uuid2927.c`, Server 2025
//! and 2022, x64 and x86 alike): a NULL UUID is the nil one, the status is
//! always RPC_S_OK, `UuidCompare` answers -1, 0 or 1 and compares the first
//! three fields as numbers, the last eight bytes in their order. A string is
//! exactly 36 characters, without braces or blanks; any other is
//! RPC_S_INVALID_STRING_UUID and writes nothing, and NULL is the nil UUID.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const RPC_S_OK: u32 = 0;
const RPC_S_INVALID_STRING_UUID: u32 = 1705;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "UuidCreateNil" => 1,
        "UuidIsNil" | "UuidFromStringA" | "UuidFromStringW" => 2,
        "UuidEqual" | "UuidCompare" => 3,
        _ => return None,
    })
}

/// The UUID at `at`; the nil one for NULL.
fn uuid_at(memory: &mut dyn GuestMemory, at: u64) -> [u8; 16] {
    if at == 0 {
        return [0; 16];
    }
    memory.read_bytes_at(at, 16).and_then(|bytes| bytes.try_into().ok()).unwrap_or_default()
}

/// A UUID's bytes in the order they count in a comparison, the most
/// significant one first.
fn ordered(uuid: &[u8; 16]) -> [u8; 16] {
    let mut bytes = *uuid;
    bytes[..4].reverse();
    bytes[4..6].reverse();
    bytes[6..8].reverse();
    bytes
}

/// `12345678-9abc-def0-1234-56789abcdef0` as a UUID in memory.
fn parse(text: &[u8]) -> Option<[u8; 16]> {
    if text.len() != 36 {
        return None;
    }
    let mut digits = Vec::with_capacity(32);
    for (i, &c) in text.iter().enumerate() {
        match (matches!(i, 8 | 13 | 18 | 23), c) {
            (true, b'-') => {}
            (true, _) => return None,
            (false, c) => digits.push((c as char).to_digit(16)? as u8),
        }
    }
    let mut bytes = [0u8; 16];
    for (byte, pair) in bytes.iter_mut().zip(digits.chunks(2)) {
        *byte = pair[0] << 4 | pair[1];
    }
    // The text has the first three fields as numbers.
    Some(ordered(&bytes))
}

/// The string at `at`, no more than 37 characters of it; a character that
/// is not ASCII is one no UUID has.
fn text_at(memory: &mut dyn GuestMemory, at: u64, wide: bool) -> Vec<u8> {
    let size = if wide { 2 } else { 1 };
    let mut text = Vec::new();
    while text.len() < 37 {
        let Some(unit) = memory.read_bytes_at(at + text.len() as u64 * size, size as usize) else { break };
        match unit[..] {
            [0] | [0, 0] => break,
            [c] | [c, 0] => text.push(c),
            _ => text.push(b'?'),
        }
    }
    text
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let value = match name {
        "UuidCreateNil" => {
            let _ = memory.write_bytes_at(arg(0), &[0; 16]);
            RPC_S_OK
        }
        "UuidIsNil" => {
            let nil = uuid_at(memory, arg(0)) == [0; 16];
            let _ = memory.write_u32_at(arg(1), RPC_S_OK);
            u32::from(nil)
        }
        "UuidEqual" | "UuidCompare" => {
            let (a, b) = (uuid_at(memory, arg(0)), uuid_at(memory, arg(1)));
            let _ = memory.write_u32_at(arg(2), RPC_S_OK);
            if name == "UuidEqual" {
                u32::from(a == b)
            } else {
                ordered(&a).cmp(&ordered(&b)) as i32 as u32
            }
        }
        // UuidFromStringA, UuidFromStringW: (string, &uuid).
        _ => {
            let uuid = match arg(0) {
                0 => Some([0; 16]),
                at => parse(&text_at(memory, at, name.ends_with('W'))),
            };
            match uuid {
                Some(uuid) => {
                    let _ = memory.write_bytes_at(arg(1), &uuid);
                    RPC_S_OK
                }
                None => RPC_S_INVALID_STRING_UUID,
            }
        }
    };
    Some(ApiOutcome::new(value, count))
}

#[cfg(test)]
#[path = "rpcrt4_uuid_tests.rs"]
mod tests;
