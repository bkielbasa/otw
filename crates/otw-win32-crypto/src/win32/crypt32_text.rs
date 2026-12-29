//! CRYPT32's CryptBinaryToStringA and W: bytes as a text of a format, the
//! way back being `crypt32_string` (#2841). Godot turns the system's root
//! certificates into PEM so as it starts, and tries a refused one for
//! good.
//!
//! As Windows does it (`scripts/windows-oracle/b2s2841.c`, kept in
//! `testdata/b2s2841-windows.txt`):
//!
//! - The Base64 formats have lines of 64 characters; the header formats
//!   put them between `-----BEGIN ...-----` and `-----END ...-----` lines;
//!   the ANY formats give plain Base64, BASE64URI its URL alphabet without
//!   padding.
//! - HEX has 16 bytes to a line, a second space after the eighth; ADDR
//!   puts the line's offset and a tab before them, ASCII the characters
//!   after, from column 51 on.
//! - Each line ends in CR LF, with NOCR in LF, with NOCRLF in nothing
//!   (NOCR or not): the lines run together, but plain HEX's, whose bytes
//!   are then all a single space apart.
//! - The size asked for counts the terminator. BINARY has none: it is the
//!   bytes.
//! - A buffer with room for the text but not its terminator gets the text,
//!   and the size it needed; a smaller one nothing, its size left as it
//!   was: ERROR_MORE_DATA.
//! - No bytes, no size to write and any other format or flag:
//!   ERROR_INVALID_PARAMETER.
//!
//! Not served: PERCENTESCAPE and HASHDATA (ERROR_INVALID_PARAMETER).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{hash::base64, ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_MORE_DATA: u32 = 234;

const BASE64HEADER: u32 = 0;
const BASE64: u32 = 1;
const BINARY: u32 = 2;
const BASE64REQUESTHEADER: u32 = 3;
const HEX: u32 = 4;
const HEXASCII: u32 = 5;
const BASE64_ANY: u32 = 6;
const ANY: u32 = 7;
const HEX_ANY: u32 = 8;
const BASE64X509CRLHEADER: u32 = 9;
const HEXADDR: u32 = 0xA;
const HEXASCIIADDR: u32 = 0xB;
const HEXRAW: u32 = 0xC;
const BASE64URI: u32 = 0xD;
const NOCRLF: u32 = 0x4000_0000;
const NOCR: u32 = 0x8000_0000;

/// Where HEXASCII's characters start after the line's 16 bytes.
const ASCII_COLUMN: usize = 51;

/// `text` in lines of 64 characters, each ended by `eol`.
fn lines(text: &str, eol: &str) -> String {
    text.as_bytes().chunks(64).map(|line| format!("{}{eol}", core::str::from_utf8(line).unwrap_or_default())).collect()
}

/// A line of HEX's bytes, with the second space after the eighth.
fn hex_line(bytes: &[u8]) -> String {
    let part = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ");
    match bytes.split_at_checked(8) {
        Some((first, rest)) if !rest.is_empty() => format!("{}  {}", part(first), part(rest)),
        _ => part(bytes),
    }
}

/// What CryptBinaryToString makes of `bytes` with `flags` (its characters
/// are a byte each), or None for what it refuses.
pub fn binary_to_string(bytes: &[u8], flags: u32) -> Option<Vec<u8>> {
    let eol = match flags & (NOCR | NOCRLF) {
        0 => "\r\n",
        NOCR => "\n",
        _ => "",
    };
    let format = flags & !(NOCR | NOCRLF);
    let headed = |name: &str| format!("-----BEGIN {name}-----{eol}{}-----END {name}-----{eol}", lines(&base64(bytes), eol));
    let text = match format {
        BASE64HEADER => headed("CERTIFICATE"),
        BASE64REQUESTHEADER => headed("NEW CERTIFICATE REQUEST"),
        BASE64X509CRLHEADER => headed("X509 CRL"),
        BASE64 | BASE64_ANY | ANY => lines(&base64(bytes), eol),
        BASE64URI => lines(&base64(bytes).trim_end_matches('=').replace('+', "-").replace('/', "_"), eol),
        BINARY => return Some(bytes.to_vec()),
        HEXRAW => bytes.iter().map(|b| format!("{b:02x}")).chain([eol.to_string()]).collect(),
        HEX | HEX_ANY if eol.is_empty() => bytes.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" "),
        HEX | HEX_ANY | HEXADDR | HEXASCII | HEXASCIIADDR => {
            let addresses = matches!(format, HEXADDR | HEXASCIIADDR);
            let characters = matches!(format, HEXASCII | HEXASCIIADDR);
            let line = |(at, bytes): (usize, &[u8])| {
                let mut line = if addresses { format!("{:04x}\t", at * 16) } else { String::new() };
                let hex = hex_line(bytes);
                if characters {
                    line.push_str(&format!("{hex:ASCII_COLUMN$}"));
                    line.extend(bytes.iter().map(|&b| if (0x20..0x7F).contains(&b) { char::from(b) } else { '.' }));
                } else {
                    line.push_str(&hex);
                }
                line + eol
            };
            bytes.chunks(16).enumerate().map(line).collect()
        }
        _ => return None,
    };
    Some(text.into_bytes())
}

/// CryptBinaryToString(bytes, size, flags, out, &length): without `out`,
/// the length needed with the terminator; with it, the length written
/// without.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, args: &[u32]) -> u32 {
    let fail = |code: u32| {
        ctx.shared.borrow_mut().last_error = code;
        0
    };
    // A 64-bit program's buffers whole (#2065).
    let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let (data, size, flags, out, length) = (arg(0), args[1], args[2], arg(3), arg(4));
    if data == 0 || size == 0 || length == 0 {
        return fail(ERROR_INVALID_PARAMETER);
    }
    let bytes = memory.read_bytes_at(data, size as usize).unwrap_or_default();
    let Some(text) = binary_to_string(&bytes, flags) else {
        // (Asked for the size, it says 0.)
        if out == 0 {
            let _ = memory.write_u32_at(length, 0);
        }
        return fail(ERROR_INVALID_PARAMETER);
    };
    let terminator = usize::from(flags & !(NOCR | NOCRLF) != BINARY);
    let needed = (text.len() + terminator) as u32;
    if out == 0 {
        let _ = memory.write_u32_at(length, needed);
        return 1;
    }
    let room = memory.read_u32_at(length).unwrap_or(0) as usize;
    let mut put = |text: &[u8]| {
        if wide {
            let _ = memory.write_bytes_at(out, &text.iter().flat_map(|&b| [b, 0]).collect::<Vec<u8>>());
        } else {
            let _ = memory.write_bytes_at(out, text);
        }
    };
    if room < needed as usize {
        if room == text.len() {
            put(&text);
            let _ = memory.write_u32_at(length, needed);
        }
        return fail(ERROR_MORE_DATA);
    }
    put(&[&text[..], &vec![0; terminator]].concat());
    let _ = memory.write_u32_at(length, text.len() as u32);
    1
}

#[cfg(test)]
#[path = "crypt32_text_tests.rs"]
mod tests;
