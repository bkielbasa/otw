//! SHLWAPI's StrFormatByteSizeEx (#2911): a size as text, its digits
//! rounded or cut off. Notepad3 writes its file's size with it as it starts.
//!
//! As Windows answered `start2911.c` (testdata/start2911-size-windows.txt):
//! up to 1023 is "N bytes"; larger ones are in the unit that keeps the
//! whole part below 1000, after rounding (1023488 is "0.98 MB" rounded,
//! "999 KB" cut off), in three digits. The flags are 1 (round) or 2 (cut
//! off) and nothing else. Text that does not fit is
//! ERROR_INSUFFICIENT_BUFFER and leaves an empty string; the last error is
//! never set.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory};

use super::{whole, write_text_at};

const E_INVALIDARG: u32 = 0x8007_0057;
const INSUFFICIENT_BUFFER: u32 = 0x8007_007A;
const ROUND: u32 = 1;
const TRUNCATE: u32 = 2;
const LOCALE_SDECIMAL: u32 = 0x0E;
const UNITS: [&str; 6] = ["KB", "MB", "GB", "TB", "PB", "EB"];

/// (the size, a ULONGLONG of two slots, the flags, the buffer, its
/// characters)
pub fn arg_count(name: &str) -> Option<usize> {
    (name == "StrFormatByteSizeEx").then_some(5)
}

fn size_text(size: u64, round: bool, decimal: &str) -> String {
    if size < 1024 {
        return format!("{size} bytes");
    }
    // `size` in units of 2^shift, times `scale`.
    let scaled = |shift: u32, scale: u128| (u128::from(size) * scale + if round { 1 << (shift - 1) } else { 0 }) >> shift;
    let unit = (0..UNITS.len()).find(|&unit| scaled(10 * (unit as u32 + 1), 1) < 1000).unwrap_or(UNITS.len() - 1);
    let shift = 10 * (unit as u32 + 1);
    let (hundredths, tenths) = (scaled(shift, 100), scaled(shift, 10));
    let number = if hundredths < 1000 {
        format!("{}{decimal}{:02}", hundredths / 100, hundredths % 100)
    } else if tenths < 1000 {
        format!("{}{decimal}{}", tenths / 10, tenths % 10)
    } else {
        scaled(shift, 1).to_string()
    };
    format!("{number} {}", UNITS[unit])
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    let size = u64::from(args[0]) | u64::from(args[1]) << 32;
    let (flags, buffer, room) = (args[2], whole(ctx, args, 3), args[4] as usize);
    if buffer == 0 || room == 0 {
        return Some(E_INVALIDARG);
    }
    let decimal = crate::win32::modern::locale_value(LOCALE_SDECIMAL).unwrap_or_else(|| ".".into());
    let (text, answer) = match flags {
        ROUND | TRUNCATE => (size_text(size, flags == ROUND, &decimal), 0),
        _ => (String::new(), E_INVALIDARG),
    };
    let units: Vec<u16> = text.encode_utf16().collect();
    let fits = units.len() < room;
    write_text_at(memory, buffer, if fits { &units } else { &[] }, true, true);
    Some(if fits { answer } else { INSUFFICIENT_BUFFER })
}

#[cfg(test)]
#[path = "shlwapi_size_ex_tests.rs"]
mod tests;
