//! The restartable conversions (#2146): `mbrtowc`, `mbrlen`, `wcrtomb`
//! and `mbsinit`, which GIMP 3 calls (OTW had none). As measured on
//! Windows (`crt2146.c`, `testdata/crt2146-windows.txt`):
//!
//! - "C": every byte is the character of its value, one byte long;
//!   `wcrtomb` of one past U+00FF fails (-1, EILSEQ) and writes nothing.
//! - a code page (".1252"): its characters; `wcrtomb` gives a character
//!   without a byte its best fit (U+0100 is "A"), and one with neither
//!   fails, a '?' written.
//! - ".UTF-8": a sequence cut short is (size_t)-2, its bytes kept in the
//!   `mbstate_t` for the next call (whose answer counts only the bytes it
//!   was given), `*pwc` set to 0; a bad byte -1 and EILSEQ, `*pwc` 0, the
//!   state reset; a character past U+FFFF is U+FFFD, all four bytes
//!   counted. `wcrtomb` of a lone surrogate fails, nothing written.
//! - the terminator 0; no bytes to look at (n = 0) 0 with `*pwc` 0; a
//!   NULL string 0, the state reset; `wcrtomb` with no buffer 1.
//!
//! A state is the UCRT's `mbstate_t` (8 bytes): OTW keeps the bytes of a
//! character not yet whole in its first 4 (so `_Wchar`, which `mbsinit`
//! looks at, is not 0 while one is pending) and their count in the 5th.
//! A NULL state is the function's own (a block of the process's).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// `(size_t)-2`: the bytes so far are the start of a character.
const INCOMPLETE: u64 = u64::MAX - 1;
const FAILED: u64 = u64::MAX;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "mbsinit" => 1,
        "wcrtomb" | "mbrlen" => 3,
        "mbrtowc" => 4,
        "wcrtomb_s" => 5,
        _ => return None,
    })
}

/// `wcrtomb_s(&count, s, size, wc, state)` (#2162: GIMP 3 imports it), as
/// measured on Windows (`reg2162.c` `wcrtomb_s-*`, "C" and ".UTF-8"): the
/// character's bytes, as many of them as `size` has room for written
/// (".UTF-8" with room for 1 writes the first of three and answers 0),
/// their count given whole; with no buffer only the count. A character
/// the locale has no bytes for: count -1, nothing written, errno EILSEQ,
/// and the answer EILSEQ in "C" (and a code page's, not measured) but 0
/// in ".UTF-8" (a lone surrogate). No count pointer is no matter.
fn wcrtomb_s(ctx: &ApiContext, memory: &mut dyn GuestMemory, count: u64, out: u64, size: u64, unit: u16) -> u64 {
    let ctype = crt_ctype(ctx, memory);
    let (given, status) = match bytes_of(&ctype, unit) {
        Ok(bytes) => {
            if out != 0 {
                // (A size of 0 is not looked at: "wcrtomb_s(zp, buf,
                // Z(0), 65, NULL) => ret=0 buf=41 zp=1", crt2480.)
                let room = if size == 0 { bytes.len() } else { (size as usize).min(bytes.len()) };
                let _ = memory.write_bytes_at(out, &bytes[..room]);
            }
            (bytes.len() as u64, 0)
        }
        Err(_) => {
            set_errno(ctx, memory, EILSEQ);
            (FAILED, if matches!(ctype, locale::Ctype::Utf8) { 0 } else { u64::from(EILSEQ) })
        }
    };
    if count != 0 {
        let _ = memory.write_ptr_at(count, given);
    }
    status
}

/// The bytes of `unit` in the locale, or what a code page writes for one
/// it has not (the error).
fn bytes_of(ctype: &locale::Ctype, unit: u16) -> Result<Vec<u8>, Vec<u8>> {
    match ctype {
        locale::Ctype::C => u8::try_from(unit).map(|b| vec![b]).map_err(|_| Vec::new()),
        _ => ctype.one(unit),
    }
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let value = match name {
        "mbsinit" => u64::from(arg(0) == 0 || memory.read_u32_at(arg(0)).unwrap_or(0) == 0),
        "mbrtowc" => {
            let state = state_of(ctx, memory, arg(3), "mbrtowc");
            mbrtowc(ctx, memory, arg(0), arg(1), arg(2), state)
        }
        "mbrlen" => {
            let state = state_of(ctx, memory, arg(2), "mbrlen");
            mbrtowc(ctx, memory, 0, arg(0), arg(1), state)
        }
        "wcrtomb" => wcrtomb(ctx, memory, arg(0), arg(1) as u16),
        "wcrtomb_s" => wcrtomb_s(ctx, memory, arg(0), arg(1), arg(2), arg(3) as u16),
        _ => return None,
    };
    Some(ApiOutcome::wide(value, count))
}

/// The state a call uses: the caller's, or the function's own.
fn state_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, given: u64, function: &str) -> u64 {
    if given != 0 {
        return given;
    }
    u64::from(static_block(ctx, memory, &format!("{function} state"), 8))
}

/// The bytes a state holds of a character not yet whole. (MSVCRT's state
/// is an `int`, the lead byte alone: nothing is to be read or written past
/// it, #2489.)
fn pending(ctx: &ApiContext, memory: &mut dyn GuestMemory, state: u64) -> Vec<u8> {
    if invalid::is_msvcrt(ctx, memory) {
        let lead = memory.read_u32_at(state).unwrap_or(0) as u8;
        return if lead == 0 { Vec::new() } else { vec![lead] };
    }
    let bytes = memory.read_bytes_at(state, 5).unwrap_or_else(|| vec![0; 5]);
    let held = usize::from(bytes[4]).min(3);
    if bytes[0] == 0 {
        return Vec::new();
    }
    bytes[..held].to_vec()
}

fn keep(ctx: &ApiContext, memory: &mut dyn GuestMemory, state: u64, bytes: &[u8]) {
    if invalid::is_msvcrt(ctx, memory) {
        let _ = memory.write_u32_at(state, bytes.first().copied().unwrap_or(0).into());
        return;
    }
    let mut block = [0u8; 8];
    block[..bytes.len().min(3)].copy_from_slice(&bytes[..bytes.len().min(3)]);
    block[4] = bytes.len().min(3) as u8;
    let _ = memory.write_bytes_at(state, &block);
}

fn put_unit(memory: &mut dyn GuestMemory, at: u64, unit: u16) {
    if at != 0 {
        let _ = memory.write_bytes_at(at, &unit.to_le_bytes());
    }
}

/// `mbrtowc(pwc, s, n, state)`: how many of the `n` bytes at `s` finish
/// the character (0 for the terminator), or INCOMPLETE or FAILED.
fn mbrtowc(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, source: u64, most: u64, state: u64) -> u64 {
    if source == 0 {
        keep(ctx, memory, state, &[]);
        return 0;
    }
    if most == 0 {
        put_unit(memory, out, 0);
        return 0;
    }
    let ctype = crt_ctype(ctx, memory);
    let held = pending(ctx, memory, state);
    let wanted = (ctype.max_bytes() as usize).saturating_sub(held.len()).max(1).min(most.min(4) as usize);
    // (A buffer may end before `n` says: the bytes that can be read.)
    let fresh = (1..=wanted).rev().find_map(|n| memory.read_bytes_at(source, n)).unwrap_or_default();
    let mut bytes = held.clone();
    bytes.extend_from_slice(&fresh);
    if bytes.first() == Some(&0) {
        put_unit(memory, out, 0);
        keep(ctx, memory, state, &[]);
        return 0;
    }
    let lead_alone = match ctype {
        locale::Ctype::CodePage(cp) => unicode::dbcs(cp).is_some_and(|table| bytes.len() < 2 && table.is_lead(bytes[0])),
        _ => false,
    };
    let first = if lead_alone { locale::First::Incomplete } else { ctype.first(&bytes) };
    match first {
        locale::First::Character(c, length) => {
            // (One past U+FFFF does not fit: U+FFFD.)
            put_unit(memory, out, u16::try_from(u32::from(c)).unwrap_or(0xFFFD));
            keep(ctx, memory, state, &[]);
            (length - held.len()) as u64
        }
        locale::First::Incomplete => {
            put_unit(memory, out, 0);
            keep(ctx, memory, state, &bytes);
            INCOMPLETE
        }
        locale::First::Invalid => {
            put_unit(memory, out, ctype.refused_unit(&bytes).unwrap_or(0));
            keep(ctx, memory, state, &[]);
            set_errno(ctx, memory, EILSEQ);
            FAILED
        }
    }
}

/// `wcrtomb(s, wc, state)`: the bytes of `unit` written at `out`, how
/// many, or FAILED (EILSEQ).
fn wcrtomb(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, unit: u16) -> u64 {
    if out == 0 {
        return 1;
    }
    match bytes_of(&crt_ctype(ctx, memory), unit) {
        Ok(bytes) => {
            let _ = memory.write_bytes_at(out, &bytes);
            bytes.len() as u64
        }
        Err(left) => {
            let _ = memory.write_bytes_at(out, &left);
            set_errno(ctx, memory, EILSEQ);
            FAILED
        }
    }
}
