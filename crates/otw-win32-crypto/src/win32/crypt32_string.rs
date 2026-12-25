//! CRYPT32's CryptStringToBinaryW and A (#1850): a text of a format back
//! to its bytes. Inno Setup 6's setup looks the W one up at start and
//! stops when it is not there.
//!
//! As Windows 10.0.26100 does it (`scripts/windows-oracle/str1850.c`, kept in
//! `testdata/str1850-windows.txt`):
//!
//! - Base64 (CRYPT_STRING_BASE64) skips spaces, tabs, CRs and LFs, takes
//!   a group's last one or two characters short, and stops at its padding
//!   (`=` in a group's third or fourth place; earlier, the text is
//!   invalid). STRICT refuses anything but padding and white space after
//!   it. One character left over makes one byte (its six bits, then 01).
//! - The header formats (BASE64HEADER, BASE64REQUESTHEADER,
//!   BASE64X509CRLHEADER) each take any `-----BEGIN ...-----` and the
//!   Base64 up to `-----END `, and report their own format.
//! - HEX and HEXRAW take pairs of hex digits, white space between pairs.
//! - BINARY copies the text's bytes, as many as fit; with no length, the
//!   bytes up to the first zero byte (of a wide text: one).
//! - BASE64_ANY tries a header, then Base64; ANY then BINARY, which a wide
//!   text of no length cannot be (ERROR_INVALID_USER_BUFFER). A try that
//!   fails leaves its error behind when a later one works.
//! - Invalid text: ERROR_INVALID_DATA; a buffer too small:
//!   ERROR_MORE_DATA (ERROR_INVALID_DATA for padded Base64 outside the
//!   header formats and STRICT), nothing written, but HEX's bytes that fit
//!   are. A failure sets the size to 0 only when there was no buffer, and
//!   the skipped count and the format to 0.
//! - An empty wide text of no length, and a NULL text or size:
//!   ERROR_INVALID_PARAMETER, nothing written. A flag other than STRICT:
//!   ERROR_INVALID_DATA.
//!
//! The HEXASCII, HEXADDR, HEXASCIIADDR, HEX_ANY and BASE64URI formats are
//! not served: ERROR_INVALID_DATA.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const ERROR_INVALID_DATA: u32 = 13;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_MORE_DATA: u32 = 234;
const ERROR_INVALID_USER_BUFFER: u32 = 1784;

const BASE64HEADER: u32 = 0;
const BASE64: u32 = 1;
const BINARY: u32 = 2;
const BASE64REQUESTHEADER: u32 = 3;
const HEX: u32 = 4;
const BASE64_ANY: u32 = 6;
const ANY: u32 = 7;
const BASE64X509CRLHEADER: u32 = 9;
const HEXRAW: u32 = 0xC;
const STRICT: u32 = 0x2000_0000;

/// The longest text read.
const MOST: usize = 0x10_0000;

/// The functions served here, with their argument counts.
pub fn arg_count(name: &str) -> Option<usize> {
    match name {
        "CryptStringToBinaryW" | "CryptStringToBinaryA" => Some(7),
        _ => None,
    }
}

/// The text a call names: its characters, and its bytes as they are in
/// memory (for BINARY).
pub struct Text {
    pub wide: bool,
    pub units: Vec<u16>,
    pub bytes: Vec<u8>,
    /// The length the call gave (0: none).
    pub length: u32,
}

/// What a call gives back.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Answer {
    pub ok: bool,
    pub error: Option<u32>,
    /// The new size, skipped count and format, where they are written.
    pub size: Option<u32>,
    pub skip: Option<u32>,
    pub format: Option<u32>,
    /// The bytes written to the buffer.
    pub written: Vec<u8>,
}

/// A try's failure: invalid text, or of another kind.
struct Fail(u32);

fn white(c: u16) -> bool {
    matches!(c, 0x20 | 0x09 | 0x0D | 0x0A)
}

fn base64_value(c: u16) -> Option<u32> {
    Some(match c {
        0x41..=0x5A => c - 0x41,
        0x61..=0x7A => c - 0x61 + 26,
        0x30..=0x39 => c - 0x30 + 52,
        0x2B => 62,
        0x2F => 63,
        _ => return None,
    } as u32)
}

/// Base64's bytes, and whether it was padded.
fn base64(text: &[u16], strict: bool) -> Result<(Vec<u8>, bool), Fail> {
    let mut group = Vec::with_capacity(4);
    let mut out = Vec::new();
    let mut padded = false;
    let mut at = 0;
    while at < text.len() {
        let c = text[at];
        at += 1;
        if white(c) {
            continue;
        }
        if c == u16::from(b'=') {
            if group.len() < 2 {
                return Err(Fail(ERROR_INVALID_DATA));
            }
            padded = true;
            break;
        }
        group.push(base64_value(c).ok_or(Fail(ERROR_INVALID_DATA))?);
        if group.len() == 4 {
            let n = (group[0] << 18) | (group[1] << 12) | (group[2] << 6) | group[3];
            out.extend_from_slice(&[(n >> 16) as u8, (n >> 8) as u8, n as u8]);
            group.clear();
        }
    }
    if strict && padded && text[at..].iter().any(|&c| c != u16::from(b'=') && !white(c)) {
        return Err(Fail(ERROR_INVALID_DATA));
    }
    match group[..] {
        [a] => out.push(((a << 2) | 4) as u8),
        [a, b] => out.push(((a << 2) | (b >> 4)) as u8),
        [a, b, c] => {
            let n = (a << 12) | (b << 6) | c;
            out.extend_from_slice(&[(n >> 10) as u8, (n >> 2) as u8]);
        }
        _ => {}
    }
    Ok((out, padded))
}

fn find(text: &[u16], what: &str, from: usize) -> Option<usize> {
    let what: Vec<u16> = what.encode_utf16().collect();
    (from..text.len().saturating_sub(what.len() - 1)).find(|&at| text[at..].starts_with(&what))
}

/// The Base64 between a `-----BEGIN ...-----` line and `-----END `.
fn header(text: &[u16], strict: bool) -> Result<(Vec<u8>, bool), Fail> {
    let begin: Vec<u16> = "-----BEGIN ".encode_utf16().collect();
    if !text.starts_with(&begin) {
        return Err(Fail(ERROR_INVALID_DATA));
    }
    let body = find(text, "-----", begin.len()).ok_or(Fail(ERROR_INVALID_DATA))? + 5;
    let end = find(text, "-----END ", body).ok_or(Fail(ERROR_INVALID_DATA))?;
    base64(&text[body..end], strict)
}

fn hex(text: &[u16]) -> Result<Vec<u8>, Fail> {
    let mut out = Vec::new();
    let mut high: Option<u8> = None;
    for &c in text {
        if white(c) {
            if high.is_some() {
                return Err(Fail(ERROR_INVALID_DATA));
            }
            continue;
        }
        let digit = char::from_u32(u32::from(c)).and_then(|c| c.to_digit(16)).ok_or(Fail(ERROR_INVALID_DATA))? as u8;
        match high.take() {
            Some(h) => out.push((h << 4) | digit),
            None => high = Some(digit),
        }
    }
    if high.is_some() {
        return Err(Fail(ERROR_INVALID_DATA));
    }
    Ok(out)
}

/// One format's bytes: (bytes, padded Base64, written in part when the
/// buffer is too small).
fn decode(format: u32, text: &Text, strict: bool, any: bool) -> Result<(Vec<u8>, bool, bool), Fail> {
    match format {
        BINARY => {
            if text.wide && any && text.length == 0 {
                return Err(Fail(ERROR_INVALID_USER_BUFFER));
            }
            let n = if text.length != 0 {
                (text.length as usize).min(text.bytes.len())
            } else {
                text.bytes.iter().position(|&b| b == 0).unwrap_or(text.bytes.len())
            };
            Ok((text.bytes[..n].to_vec(), false, true))
        }
        BASE64HEADER | BASE64REQUESTHEADER | BASE64X509CRLHEADER => header(&text.units, strict).map(|(d, p)| (d, p, false)),
        BASE64 => base64(&text.units, strict).map(|(d, p)| (d, p, false)),
        HEX | HEXRAW => hex(&text.units).map(|d| (d, false, true)),
        _ => Err(Fail(ERROR_INVALID_DATA)),
    }
}

/// CryptStringToBinary of `text` with `flags`, into a buffer of `buffer`
/// bytes (None: no buffer, the size asked).
pub fn string_to_binary(text: &Text, flags: u32, buffer: Option<u32>) -> Answer {
    let mut answer = Answer::default();
    if flags & !(STRICT | 0xFFFF) != 0 {
        answer.error = Some(ERROR_INVALID_DATA);
        answer.skip = Some(0);
        answer.format = Some(0);
        return answer;
    }
    let strict = flags & STRICT != 0;
    let format = flags & 0xFFFF;
    if text.wide && format != BINARY && text.length == 0 && text.units.is_empty() {
        answer.error = Some(ERROR_INVALID_PARAMETER);
        return answer;
    }
    let tries: &[u32] = match format {
        BASE64_ANY => &[BASE64HEADER, BASE64],
        ANY => &[BASE64HEADER, BASE64, BINARY],
        BASE64HEADER | BASE64 | BINARY | BASE64REQUESTHEADER | HEX | BASE64X509CRLHEADER | HEXRAW => &[format],
        _ => &[],
    };
    let mut last = ERROR_INVALID_DATA;
    for &each in tries {
        let (mut data, padded, partial) = match decode(each, text, strict, format == ANY) {
            Ok(decoded) => decoded,
            Err(Fail(code)) => {
                answer.error = Some(code);
                last = code;
                continue;
            }
        };
        if let Some(room) = buffer.filter(|&room| (room as usize) < data.len()) {
            if each == BINARY {
                data.truncate(room as usize);
            } else {
                let code = if padded && each == BASE64 && (!strict || format == BASE64_ANY) { ERROR_INVALID_DATA } else { ERROR_MORE_DATA };
                answer.error = Some(code);
                if partial {
                    answer.written = data[..room as usize].to_vec();
                }
                last = code;
                if format == BASE64_ANY || format == ANY {
                    continue;
                }
                break;
            }
        }
        if buffer.is_some() {
            answer.written = data.clone();
        }
        answer.ok = true;
        answer.size = Some(data.len() as u32);
        answer.skip = Some(0);
        answer.format = Some(match format {
            BASE64_ANY | ANY if each == BASE64HEADER => BASE64HEADER,
            BASE64HEADER | BASE64REQUESTHEADER | BASE64X509CRLHEADER => format,
            _ => each,
        });
        return answer;
    }
    answer.error = Some(last);
    if buffer.is_none() {
        answer.size = Some(0);
    }
    answer.skip = Some(0);
    answer.format = Some(0);
    answer
}

/// The text at `at`: `length` characters, or up to its terminator.
fn read_text(memory: &mut dyn GuestMemory, at: u64, length: u32, wide: bool) -> Text {
    let unit = if wide { 2 } else { 1 };
    let bytes = if length != 0 {
        memory.read_bytes_at(at, (length as usize * unit).min(MOST)).unwrap_or_default()
    } else {
        let mut bytes = Vec::new();
        while bytes.len() < MOST {
            match memory.read_bytes_at(at + bytes.len() as u64, unit) {
                Some(c) if c.iter().any(|&b| b != 0) => bytes.extend_from_slice(&c),
                _ => break,
            }
        }
        bytes
    };
    let units = if wide { bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect() } else { bytes.iter().map(|&b| u16::from(b)).collect() };
    Text { wide, units, bytes, length }
}

/// CryptStringToBinaryW/A(text, length, flags, buffer, &size, &skip,
/// &format): the text, buffer and outs a 64-bit program's whole (#2157).
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let wide = name.ends_with('W');
    let w = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let (text_at, length, flags, buffer, size_at, skip_at, format_at) = (w(0), args[1], args[2], w(3), w(4), w(5), w(6));
    let done = |value: u32| Some(ApiOutcome::new(value, count));
    if text_at == 0 || size_at == 0 {
        ctx.shared.borrow_mut().last_error = ERROR_INVALID_PARAMETER;
        return done(0);
    }
    let text = read_text(memory, text_at, length, wide);
    let room = (buffer != 0).then(|| memory.read_u32_at(size_at).unwrap_or(0));
    let answer = string_to_binary(&text, flags, room);
    if buffer != 0 && !answer.written.is_empty() {
        let _ = memory.write_bytes_at(buffer, &answer.written);
    }
    for (at, value) in [(size_at, answer.size), (skip_at, answer.skip), (format_at, answer.format)] {
        if let (true, Some(value)) = (at != 0, value) {
            let _ = memory.write_u32_at(at, value);
        }
    }
    if let Some(code) = answer.error {
        ctx.shared.borrow_mut().last_error = code;
    }
    done(u32::from(answer.ok))
}

#[cfg(test)]
#[path = "crypt32_string_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "crypt32_string_high_tests.rs"]
mod high_tests;
