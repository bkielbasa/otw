//! `PSPropertyKeyFromString` and `PSStringFromPropertyKey` (#2885): a
//! property key as text, `{GUID} pid`. SWT makes the two keys of its
//! taskbar's jump list with the first, so DBeaver asks as its main window
//! opens.
//!
//! As measured (`scripts/windows-oracle/xmlkey2901.cpp`, Server 2025 and
//! 2022, x64 and x86; `testdata/propkey2885-windows.txt`):
//!
//! - reading: the key is zeroed, then the GUID is stored part by part as it
//!   is read, so a mistake leaves what was before it. After the `}`: spaces,
//!   one comma or `-`, spaces again, then digits (no `+`, no `0x`, a UINT32
//!   that wraps). Anything else is 0 and no error; nothing at all is
//!   E_INVALIDARG. A `-` of the number itself negates it;
//! - writing: under 41 units of room nothing is written. When the number
//!   does not fit, the string's first unit is a NUL and the digits are left
//!   last first.

use super::*;

const E_POINTER: u32 = 0x8000_4003;

/// The least room a key is ever written to: the GUID's 38 units, a space, a
/// digit and the NUL.
const LEAST: u32 = 41;

/// The GUID in braces `text` starts with, stored in `guid` as far as it is
/// right; `false` at a mistake.
fn read_guid(text: &[u16], guid: &mut [u8; 16]) -> bool {
    let at = |i: usize| text.get(i).and_then(|&unit| char::from_u32(unit.into())).unwrap_or('\0');
    let hex = |from: usize, count: usize| (from..from + count).try_fold(0u32, |all, i| Some(all << 4 | at(i).to_digit(16)?));
    if at(0) != '{' {
        return false;
    }
    // Data1, Data2 and Data3, each with the `-` after it looked at once it
    // is stored.
    for (from, digits, to) in [(1, 8, 0), (10, 4, 4), (15, 4, 6)] {
        let Some(value) = hex(from, digits) else { return false };
        guid[to..to + digits / 2].copy_from_slice(&value.to_le_bytes()[..digits / 2]);
        if at(from + digits) != '-' {
            return false;
        }
    }
    let mut from = 20;
    for i in 8..16 {
        if i == 10 {
            if at(from) != '-' {
                return false;
            }
            from += 1;
        }
        let Some(value) = hex(from, 2) else { return false };
        from += 2;
        // (The last byte waits for the closing brace.)
        if i == 15 && at(from) != '}' {
            return false;
        }
        guid[i] = value as u8;
    }
    true
}

/// The number after a key's GUID; `None` when there is nothing.
fn read_pid(rest: &[u16]) -> Option<u32> {
    let mut rest = rest.iter().copied().peekable();
    let space = u16::from(b' ');
    let minus = u16::from(b'-');
    while rest.next_if_eq(&space).is_some() {}
    let comma = rest.next_if_eq(&u16::from(b',')).is_some();
    if !comma {
        rest.next_if_eq(&minus);
    }
    while rest.next_if_eq(&space).is_some() {}
    rest.peek()?;
    let negative = rest.next_if_eq(&minus).is_some();
    let mut pid = 0u32;
    while let Some(digit) = rest.next().and_then(|unit| char::from_u32(unit.into())?.to_digit(10)) {
        pid = pid.wrapping_mul(10).wrapping_add(digit);
    }
    Some(if negative { pid.wrapping_neg() } else { pid })
}

/// `PSPropertyKeyFromString(text, &key)`.
pub(super) fn from_string(mem: &mut Mem, text: u64, out: u64) -> u32 {
    if text == 0 || out == 0 {
        return E_POINTER;
    }
    mem.write(out, &[0; 20]);
    let text = mem.wide(text).unwrap_or_default();
    let mut guid = [0; 16];
    let whole = read_guid(&text, &mut guid);
    mem.write(out, &guid);
    if !whole {
        return E_INVALIDARG;
    }
    match read_pid(text.get(38..).unwrap_or_default()) {
        Some(pid) => {
            mem.put_u32(out + 16, pid);
            S_OK
        }
        None => E_INVALIDARG,
    }
}

/// `PSStringFromPropertyKey(&key, buffer, count)`.
pub(super) fn to_string(mem: &mut Mem, key: u64, buffer: u64, count: u32) -> u32 {
    if buffer == 0 {
        return E_POINTER;
    }
    // (A key of NULL is answered as no room, as Windows does.)
    if key == 0 || count < LEAST {
        return INSUFFICIENT_BUFFER;
    }
    let mut text = units(&crate::win32::shell::guid_text(&guid_at(mem, key)));
    text.push(u16::from(b' '));
    let pid = mem.u32(key + 16);
    let digits = units(&pid.to_string());
    let room = count as usize;
    if text.len() + digits.len() < room {
        text.extend(digits);
        put_text(mem, buffer, &text);
        return S_OK;
    }
    text.extend(digits.iter().rev().take(room - text.len()));
    // The NULs: at the start, and where the last digit would be.
    text[0] = 0;
    text[39] = 0;
    let bytes: Vec<u8> = text.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    mem.write(buffer, &bytes);
    INSUFFICIENT_BUFFER
}

#[cfg(test)]
mod tests;
