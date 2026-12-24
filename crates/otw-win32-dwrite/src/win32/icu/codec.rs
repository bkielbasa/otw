//! One character at a time between a converter's bytes and Unicode: what
//! the start of some bytes is (a character, the start of one, or bytes
//! that are none), and the bytes of a code point.
//!
//! UTF-8 takes a byte sequence that is no character in its longest
//! well-formed beginning, as Windows' ICU does ("T utf8 bad": C3 'b' is
//! C3 alone, E4 B8 'd' is E4 B8, C0 80 and ED A0 80 are a byte each).
//! The code pages are Windows' own (`unicode::cp_unit`, `unicode::dbcs`),
//! less the bytes ICU's converter has no character for (`unassigned`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::names::{Encoding, Kind};
use crate::win32::unicode;

/// UConverterCallbackReason.
pub const UNASSIGNED: u32 = 0;
pub const ILLEGAL: u32 = 1;

/// What the start of some bytes is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decoded {
    /// A character of `len` bytes.
    Char { len: usize, cp: u32 },
    /// All of them begin a character that needs more.
    Incomplete,
    /// `len` bytes that are no character, for the reason given.
    Bad { len: usize, reason: u32 },
}

fn bad(len: usize) -> Decoded {
    Decoded::Bad { len, reason: ILLEGAL }
}

/// The start of `bytes` (not empty); `big`: a UTF-16 or UTF-32
/// converter's byte order.
pub fn decode(encoding: &Encoding, big: bool, bytes: &[u8]) -> Decoded {
    let first = bytes[0];
    match encoding.kind {
        Kind::Utf8 => utf8(bytes),
        Kind::Utf16 { .. } => {
            let unit = |at: usize| {
                let pair = [bytes[at], bytes[at + 1]];
                if big { u16::from_be_bytes(pair) } else { u16::from_le_bytes(pair) }
            };
            if bytes.len() < 2 {
                return Decoded::Incomplete;
            }
            match unit(0) {
                high @ 0xD800..=0xDBFF => {
                    if bytes.len() < 4 {
                        return Decoded::Incomplete;
                    }
                    match unit(2) {
                        low @ 0xDC00..=0xDFFF => Decoded::Char { len: 4, cp: 0x10000 + ((u32::from(high) - 0xD800) << 10) + (u32::from(low) - 0xDC00) },
                        _ => bad(2),
                    }
                }
                0xDC00..=0xDFFF => bad(2),
                unit => Decoded::Char { len: 2, cp: u32::from(unit) },
            }
        }
        Kind::Utf32 { .. } => {
            if bytes.len() < 4 {
                return Decoded::Incomplete;
            }
            let four = [bytes[0], bytes[1], bytes[2], bytes[3]];
            let cp = if big { u32::from_be_bytes(four) } else { u32::from_le_bytes(four) };
            if cp > 0x10FFFF || (0xD800..=0xDFFF).contains(&cp) {
                bad(4)
            } else {
                Decoded::Char { len: 4, cp }
            }
        }
        Kind::Latin1 => Decoded::Char { len: 1, cp: u32::from(first) },
        Kind::Ascii if first < 0x80 => Decoded::Char { len: 1, cp: u32::from(first) },
        Kind::Ascii => bad(1),
        Kind::Sbcs(_) if encoding.unassigned.contains(&first) => Decoded::Bad { len: 1, reason: UNASSIGNED },
        Kind::Sbcs(code_page) => {
            let unit = encoding.other.iter().find(|&&(byte, _)| byte == first).map_or_else(|| unicode::cp_unit(code_page, first), |&(_, unit)| unit);
            Decoded::Char { len: 1, cp: u32::from(unit) }
        }
        Kind::Dbcs(code_page) => {
            let Some(table) = unicode::dbcs(code_page) else {
                return bad(1);
            };
            if !table.is_lead(first) {
                if encoding.unassigned.contains(&first) {
                    return Decoded::Bad { len: 1, reason: UNASSIGNED };
                }
                return Decoded::Char { len: 1, cp: u32::from(table.single[usize::from(first)]) };
            }
            let Some(&trail) = bytes.get(1) else {
                return Decoded::Incomplete;
            };
            match table.pair(first, trail) {
                Some(unit) => Decoded::Char { len: 2, cp: u32::from(unit) },
                // A second byte that may follow a lead byte: the pair is
                // a character the code page has not (Shift_JIS's EA EB,
                // Big5's 81 82: one U+FFFD each); any other: the lead
                // byte alone is none (Shift_JIS's FC FD, GBK's D2 FF).
                None if (table.trail_first..=table.trail_last).contains(&trail) => Decoded::Bad { len: 2, reason: UNASSIGNED },
                None => bad(1),
            }
        }
    }
}

fn utf8(bytes: &[u8]) -> Decoded {
    let first = bytes[0];
    let (len, low, high) = match first {
        0x00..=0x7F => return Decoded::Char { len: 1, cp: u32::from(first) },
        0xC2..=0xDF => (2, 0x80, 0xBF),
        0xE0 => (3, 0xA0, 0xBF),
        0xED => (3, 0x80, 0x9F),
        0xE1..=0xEF => (3, 0x80, 0xBF),
        0xF0 => (4, 0x90, 0xBF),
        0xF4 => (4, 0x80, 0x8F),
        0xF1..=0xF3 => (4, 0x80, 0xBF),
        _ => return bad(1),
    };
    let mut cp = u32::from(first) & (0x7F >> len);
    for at in 1..len {
        let Some(&byte) = bytes.get(at) else {
            return Decoded::Incomplete;
        };
        let (from, to) = if at == 1 { (low, high) } else { (0x80, 0xBF) };
        if !(from..=to).contains(&byte) {
            return bad(at);
        }
        cp = cp << 6 | u32::from(byte & 0x3F);
    }
    Decoded::Char { len, cp }
}

/// The bytes of `cp` (not a surrogate), if the converter has it; a
/// UTF-16 or UTF-32 converter writes in the order `big`.
pub fn encode(encoding: &Encoding, big: bool, cp: u32) -> Option<Vec<u8>> {
    let units = |cp: u32| -> Vec<u16> {
        if cp >= 0x10000 {
            vec![(0xD800 + ((cp - 0x10000) >> 10)) as u16, (0xDC00 + ((cp - 0x10000) & 0x3FF)) as u16]
        } else {
            vec![cp as u16]
        }
    };
    match encoding.kind {
        Kind::Utf8 => {
            let c = char::from_u32(cp)?;
            let mut buffer = [0; 4];
            Some(c.encode_utf8(&mut buffer).as_bytes().to_vec())
        }
        Kind::Utf16 { .. } => Some(units(cp).into_iter().flat_map(|u| if big { u.to_be_bytes() } else { u.to_le_bytes() }).collect()),
        Kind::Utf32 { .. } => Some(if big { cp.to_be_bytes() } else { cp.to_le_bytes() }.to_vec()),
        Kind::Latin1 => (cp <= 0xFF).then(|| vec![cp as u8]),
        Kind::Ascii => (cp < 0x80).then(|| vec![cp as u8]),
        Kind::Sbcs(code_page) => {
            let unit = u16::try_from(cp).ok()?;
            if let Some(&(byte, _)) = encoding.other.iter().find(|&&(_, other)| other == unit) {
                return Some(vec![byte]);
            }
            unicode::cp_byte(code_page, unit)
                .filter(|byte| !encoding.unassigned.contains(byte) && !encoding.other.iter().any(|&(other, _)| other == *byte))
                .map(|byte| vec![byte])
        }
        Kind::Dbcs(code_page) => {
            let unit = u16::try_from(cp).ok()?;
            let table = unicode::dbcs(code_page)?;
            let bytes = table.bytes_of(unit, true)?;
            if bytes <= 0xFF && encoding.unassigned.contains(&(bytes as u8)) {
                return None;
            }
            Some(if bytes > 0xFF { vec![(bytes >> 8) as u8, bytes as u8] } else { vec![bytes as u8] })
        }
    }
}
