//! `ucnv_toUnicode` and `ucnv_fromUnicode`, the callbacks and what a
//! callback writes with, as ICU documents them and Windows' icuuc.dll
//! answers (testdata/icu1875-windows.txt):
//!
//! - a call converts what it can: a target that is full while input is
//!   left ends it with U_BUFFER_OVERFLOW_ERROR, the source pointer past
//!   what was taken ("T utf8 AeB room2": A and é written, B not read);
//!   the units of a character that did not all fit are kept and written
//!   first by the next call, their offsets -1 ("T utf8 smile next");
//! - a character begun at the end of a call without flush is kept and
//!   counted pending (`ucnv_toUCountPending` 1 for UTF-8's C3); with
//!   flush it is U_TRUNCATED_CHAR_FOUND, reason UCNV_ILLEGAL;
//! - bytes that are no character go to the converter's callback with
//!   U_ILLEGAL_CHAR_FOUND (UCNV_ILLEGAL) or U_INVALID_CHAR_FOUND
//!   (UCNV_UNASSIGNED), and so do characters the target has not; the
//!   callback gets a UConverterToUnicodeArgs (or FromUnicode) whose
//!   source is past those bytes, and what it writes through
//!   `ucnv_cbToUWriteUChars` with offset 0 gets the bytes' offset ("T cb
//!   bad": "<>!" at 5 5 5);
//! - ucnv_reset and ucnv_close call a program's callbacks with UCNV_RESET
//!   and UCNV_CLOSE, the toU one first, with the arguments' size and the
//!   converter and nothing else.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::codec::{self, Decoded, ILLEGAL, UNASSIGNED};
use super::names::{Encoding, Kind};
use super::{block, read, read_err, read_ptr, read_u32, set_err, write, write_ptr, Callback, Conv};
use super::{U_BUFFER_OVERFLOW_ERROR, U_ILLEGAL_ARGUMENT_ERROR, U_ILLEGAL_CHAR_FOUND, U_INVALID_CHAR_FOUND, U_TRUNCATED_CHAR_FOUND};
use crate::win32::GuestMemory;

pub const RESET: u32 = 3;
pub const CLOSE: u32 = 4;

/// The functions that need only memory, and so may be called from a
/// program's callback.
pub fn call(memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<u64> {
    let mut a = args.to_vec();
    a.resize(8, 0);
    let reason = |v: u64| v as u32;
    match name {
        "ucnv_toUnicode" => to_unicode(memory, a[0], a[1], a[2], a[3], a[4], a[5], a[6] as u8 != 0, a[7]),
        "ucnv_fromUnicode" => from_unicode(memory, a[0], a[1], a[2], a[3], a[4], a[5], a[6] as u8 != 0, a[7]),
        "ucnv_cbToUWriteUChars" => {
            let units = read(memory, a[1], (a[2] as u32 as i32).max(0) as usize * 2);
            write_out(memory, a[0], &units, a[3] as u32 as i32, a[4], true);
        }
        "ucnv_cbFromUWriteBytes" => {
            let bytes = read(memory, a[1], (a[2] as u32 as i32).max(0) as usize);
            write_out(memory, a[0], &bytes, a[3] as u32 as i32, a[4], false);
        }
        "ucnv_cbFromUWriteUChars" => write_uchars(memory, a[0], a[1], a[2], a[3] as u32 as i32, a[4]),
        "UCNV_TO_U_CALLBACK_SUBSTITUTE" | "UCNV_TO_U_CALLBACK_SKIP" | "UCNV_TO_U_CALLBACK_STOP" => {
            builtin(memory, name, a[0], a[1], a[3] as u32 as i32, reason(a[4]), a[5], true)
        }
        "UCNV_FROM_U_CALLBACK_SUBSTITUTE" | "UCNV_FROM_U_CALLBACK_SKIP" | "UCNV_FROM_U_CALLBACK_STOP" => {
            builtin(memory, name, a[0], a[1], a[3] as u32 as i32, reason(a[5]), a[6], false)
        }
        _ => return None,
    }
    Some(0)
}

// ── Where the output goes ────────────────────────────────────────────────

/// The target and its offsets, written in one go before a program's
/// callback runs and at the end.
struct Sink {
    target: u64,
    limit: u64,
    offsets: u64,
    unit: usize,
    out: Vec<u8>,
    offs: Vec<i32>,
}

impl Sink {
    fn new(target: u64, limit: u64, offsets: u64, unit: usize) -> Self {
        Self { target, limit, offsets, unit, out: Vec::new(), offs: Vec::new() }
    }

    /// Units left in the target.
    fn room(&self) -> usize {
        (self.limit.saturating_sub(self.target) as usize / self.unit).saturating_sub(self.out.len() / self.unit)
    }

    /// Write `data` (whole units), each unit's offset `offset`: what does
    /// not fit is given back.
    fn push(&mut self, data: &[u8], offset: i32) -> Vec<u8> {
        let fit = (self.room() * self.unit).min(data.len());
        self.out.extend_from_slice(&data[..fit]);
        self.offs.extend(core::iter::repeat_n(offset, fit / self.unit));
        data[fit..].to_vec()
    }

    fn flush(&mut self, memory: &mut dyn GuestMemory) {
        write(memory, self.target, &self.out);
        self.target += self.out.len() as u64;
        if self.offsets != 0 {
            let bytes: Vec<u8> = self.offs.iter().flat_map(|o| o.to_le_bytes()).collect();
            write(memory, self.offsets, &bytes);
            self.offsets += bytes.len() as u64;
        }
        self.out.clear();
        self.offs.clear();
    }
}

/// Add `rest` to what the converter keeps for the next call.
fn keep_over(memory: &mut dyn GuestMemory, conv: Conv, to_unicode: bool, rest: &[u8]) {
    let (len_offset, offset, unit) = if to_unicode { (block::TO_OVER_LEN, block::TO_OVER, 2) } else { (block::FROM_OVER_LEN, block::FROM_OVER, 1) };
    let mut kept = conv.kept(memory, len_offset, offset, unit);
    kept.extend_from_slice(rest);
    conv.keep(memory, len_offset, offset, unit, &kept);
}

fn utf16(cp: u32) -> Vec<u8> {
    let units: Vec<u16> = if cp >= 0x10000 {
        vec![(0xD800 + ((cp - 0x10000) >> 10)) as u16, (0xDC00 + ((cp - 0x10000) & 0x3FF)) as u16]
    } else {
        vec![cp as u16]
    };
    units.into_iter().flat_map(u16::to_le_bytes).collect()
}

fn marked(encoding: &Encoding) -> Option<usize> {
    match encoding.kind {
        Kind::Utf16 { bom: true, .. } => Some(2),
        Kind::Utf32 { bom: true, .. } => Some(4),
        _ => None,
    }
}

fn default_big(encoding: &Encoding) -> bool {
    match encoding.kind {
        Kind::Utf16 { big, .. } | Kind::Utf32 { big, .. } => big,
        _ => false,
    }
}

// ── Callbacks ────────────────────────────────────────────────────────────

/// A callback's arguments: the field `index` of a
/// UConverterToUnicodeArgs (UConverterFromUnicodeArgs), each a pointer
/// after the size and flush (56 bytes in a 64-bit process, 28 in a
/// 32-bit one, as Windows' `args->size` says).
fn arg_ptr(memory: &mut dyn GuestMemory, args: u64, index: u64) -> u64 {
    let at = args + index * u64::from(memory.ptr_size());
    read_ptr(memory, at)
}

fn set_arg_ptr(memory: &mut dyn GuestMemory, args: u64, index: u64, value: u64) {
    let at = args + index * u64::from(memory.ptr_size());
    write_ptr(memory, at, value);
}

const CONVERTER: u64 = 1;
const SOURCE: u64 = 2;
const TARGET: u64 = 4;
const TARGET_LIMIT: u64 = 5;
const OFFSETS: u64 = 6;

/// Make the callback arguments in the converter's block.
fn make_args(memory: &mut dyn GuestMemory, conv: Conv, flush: bool, pointers: [u64; 5]) -> u64 {
    let args = conv.0 + block::ARGS;
    let size = 7 * memory.ptr_size() as u16;
    write(memory, args, &[0; 64]);
    write(memory, args, &size.to_le_bytes());
    write(memory, args + 2, &[u8::from(flush)]);
    set_arg_ptr(memory, args, CONVERTER, conv.0);
    for (index, value) in pointers.into_iter().enumerate() {
        set_arg_ptr(memory, args, SOURCE + index as u64, value);
    }
    args
}

/// Whether a built-in callback's context is UCNV_SKIP_STOP_ON_ILLEGAL
/// ("i"): it then leaves illegal bytes an error and stops.
fn stops_on_illegal(memory: &mut dyn GuestMemory, context: u64) -> bool {
    context != 0 && read(memory, context, 2) == b"i\0"
}

/// The built-in callbacks as a program calls them (Qt's own callbacks
/// call UCNV_TO_U_CALLBACK_SUBSTITUTE with their arguments).
#[allow(clippy::too_many_arguments)]
fn builtin(memory: &mut dyn GuestMemory, name: &str, context: u64, args: u64, length: i32, reason: u32, err_at: u64, to_unicode: bool) {
    if reason > 2 || read_err(memory, err_at).is_none() || name.ends_with("STOP") {
        return;
    }
    if reason != UNASSIGNED && stops_on_illegal(memory, context) {
        return;
    }
    set_err(memory, err_at, 0);
    if name.ends_with("SKIP") {
        return;
    }
    let converter = arg_ptr(memory, args, CONVERTER);
    let Some(conv) = Conv::at(memory, converter) else {
        return;
    };
    let bytes = if to_unicode { substitute_unit(memory, conv, length) } else { conv.subst(memory) };
    write_out(memory, args, &bytes, 0, err_at, to_unicode);
}

/// What the substitute callback writes for `length` bytes that are no
/// character: U+FFFD, or U+001A for one byte of a converter that has a
/// one-byte substitute (Shift_JIS, "T Shift_JIS:upper").
fn substitute_unit(memory: &mut dyn GuestMemory, conv: Conv, length: i32) -> Vec<u8> {
    let unit: u16 = if conv.encoding(memory).sub1 && length == 1 { 0x1A } else { 0xFFFD };
    unit.to_le_bytes().to_vec()
}

/// `ucnv_cbToUWriteUChars` (`to_unicode`) and `ucnv_cbFromUWriteBytes`:
/// write at the arguments' target, each unit's offset `offset`; what does
/// not fit is kept for the next call, U_BUFFER_OVERFLOW_ERROR.
fn write_out(memory: &mut dyn GuestMemory, args: u64, data: &[u8], offset: i32, err_at: u64, to_unicode: bool) {
    if read_err(memory, err_at).is_none_or(|err| err > 0) {
        return;
    }
    let converter = arg_ptr(memory, args, CONVERTER);
    let Some(conv) = Conv::at(memory, converter) else {
        set_err(memory, err_at, U_ILLEGAL_ARGUMENT_ERROR);
        return;
    };
    let target = arg_ptr(memory, args, TARGET);
    let limit = arg_ptr(memory, args, TARGET_LIMIT);
    let offsets = arg_ptr(memory, args, OFFSETS);
    let mut sink = Sink::new(target, limit.max(target), offsets, if to_unicode { 2 } else { 1 });
    let rest = sink.push(data, offset);
    sink.flush(memory);
    set_arg_ptr(memory, args, TARGET, sink.target);
    if offsets != 0 {
        set_arg_ptr(memory, args, OFFSETS, sink.offsets);
    }
    if !rest.is_empty() {
        keep_over(memory, conv, to_unicode, &rest);
        set_err(memory, err_at, U_BUFFER_OVERFLOW_ERROR);
    }
}

/// `ucnv_cbFromUWriteUChars`: the units from `*source` to `limit` in the
/// converter's bytes (one it has not: its substitution bytes), written
/// as `ucnv_cbFromUWriteBytes` does; `*source` ends at `limit`.
fn write_uchars(memory: &mut dyn GuestMemory, args: u64, source_at: u64, limit: u64, offset: i32, err_at: u64) {
    if read_err(memory, err_at).is_none_or(|err| err > 0) || source_at == 0 {
        return;
    }
    let converter = arg_ptr(memory, args, CONVERTER);
    let Some(conv) = Conv::at(memory, converter) else {
        set_err(memory, err_at, U_ILLEGAL_ARGUMENT_ERROR);
        return;
    };
    let source = read_ptr(memory, source_at);
    let raw = read(memory, source, limit.saturating_sub(source) as usize / 2 * 2);
    let units: Vec<u16> = raw.chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]])).collect();
    let encoding = conv.encoding(memory);
    let big = marked(encoding).is_none() && default_big(encoding);
    let subst = conv.subst(memory);
    let mut bytes = Vec::new();
    for c in char::decode_utf16(units.iter().copied()) {
        match c.ok().and_then(|c| codec::encode(encoding, big, u32::from(c))) {
            Some(encoded) => bytes.extend(encoded),
            None => bytes.extend_from_slice(&subst),
        }
    }
    write_ptr(memory, source_at, source + raw.len() as u64);
    write_out(memory, args, &bytes, offset, err_at, false);
}

/// A program's callbacks told of a reset or the close (`reason`).
pub fn notify(memory: &mut dyn GuestMemory, conv: Conv, reason: u32, to: bool, from: bool) {
    for (side, offset) in [(to, block::TO_CALLBACK), (from, block::FROM_CALLBACK)] {
        let (Callback::Program(function), context) = conv.callback(memory, offset) else {
            continue;
        };
        if !side {
            continue;
        }
        let args = make_args(memory, conv, true, [0; 5]);
        let err = conv.0 + block::ERR;
        set_err(memory, err, 0);
        let arguments: Vec<u64> = if offset == block::TO_CALLBACK {
            vec![context, args, 0, 0, u64::from(reason), err]
        } else {
            vec![context, args, 0, 0, 0, u64::from(reason), err]
        };
        memory.call_guest_at(function, &arguments);
    }
}

/// What a callback was given and where the conversion stands.
struct Fault<'a> {
    units: &'a [u8],
    /// The units' count (bytes, or UTF-16 units from Unicode).
    length: usize,
    code_point: u32,
    reason: u32,
    error: i32,
    /// The offset of the bytes (-1: they began in the last call).
    start: i32,
}

/// Call the converter's callback for `fault`: 0 to go on, else the error
/// the call ends with. A program's callback may move the source (`pos`,
/// in `unit`s from `source`) and the target.
#[allow(clippy::too_many_arguments)]
fn callback(
    memory: &mut dyn GuestMemory,
    conv: Conv,
    to_unicode: bool,
    sink: &mut Sink,
    fault: Fault,
    flush: bool,
    (source, source_limit, pos, unit): (u64, u64, &mut usize, usize),
) -> i32 {
    let (callback, context) = conv.callback(memory, if to_unicode { block::TO_CALLBACK } else { block::FROM_CALLBACK });
    let stops = fault.reason != UNASSIGNED && stops_on_illegal(memory, context);
    match callback {
        Callback::Stop => fault.error,
        Callback::Skip | Callback::Substitute if stops => fault.error,
        Callback::Skip => 0,
        Callback::Substitute => {
            let bytes = if to_unicode { substitute_unit(memory, conv, fault.length as i32) } else { conv.subst(memory) };
            let rest = sink.push(&bytes, fault.start);
            if rest.is_empty() {
                0
            } else {
                keep_over(memory, conv, to_unicode, &rest);
                U_BUFFER_OVERFLOW_ERROR
            }
        }
        Callback::Program(function) => {
            sink.flush(memory);
            let here = source + (*pos * unit) as u64;
            let args = make_args(memory, conv, flush, [here, source_limit, sink.target, sink.limit, sink.offsets]);
            let (units, err) = (conv.0 + block::UNITS, conv.0 + block::ERR);
            write(memory, units, &fault.units[..fault.units.len().min(16)]);
            set_err(memory, err, fault.error);
            let (length, reason) = (fault.length as u64, u64::from(fault.reason));
            let arguments: Vec<u64> = if to_unicode {
                vec![context, args, units, length, reason, err]
            } else {
                vec![context, args, units, length, u64::from(fault.code_point), reason, err]
            };
            memory.call_guest_at(function, &arguments);
            let error = read_u32(memory, err) as i32;
            let moved = arg_ptr(memory, args, SOURCE).clamp(here, source_limit);
            *pos = ((moved - source) as usize).div_ceil(unit);
            let target = arg_ptr(memory, args, TARGET).clamp(sink.target, sink.limit);
            if sink.offsets != 0 {
                // What the callback wrote at offset 0 is at the fault's.
                let written = arg_ptr(memory, args, OFFSETS);
                let count = written.saturating_sub(sink.offsets) as usize / 4;
                let fixed: Vec<u8> = read(memory, sink.offsets, count * 4)
                    .chunks_exact(4)
                    .flat_map(|o| {
                        let value = i32::from_le_bytes([o[0], o[1], o[2], o[3]]);
                        (if fault.start < 0 { -1 } else { value + fault.start }).to_le_bytes()
                    })
                    .collect();
                write(memory, sink.offsets, &fixed);
                sink.offsets += (count * 4) as u64;
            }
            sink.target = target;
            error.max(0)
        }
    }
}

// ── The conversions ──────────────────────────────────────────────────────

/// Read the call's pointers: None (and the error set) when they are not
/// a conversion's.
fn begin(memory: &mut dyn GuestMemory, cnv: u64, target_at: u64, target_limit: u64, source_at: u64, source_limit: u64, err_at: u64) -> Option<(Conv, u64, u64)> {
    if read_err(memory, err_at).is_none_or(|err| err > 0) {
        return None;
    }
    let conv = Conv::at(memory, cnv);
    if conv.is_none() || target_at == 0 || source_at == 0 {
        set_err(memory, err_at, U_ILLEGAL_ARGUMENT_ERROR);
        return None;
    }
    let (target, source) = (read_ptr(memory, target_at), read_ptr(memory, source_at));
    if target > target_limit || source > source_limit {
        set_err(memory, err_at, U_ILLEGAL_ARGUMENT_ERROR);
        return None;
    }
    Some((conv?, target, source))
}

/// `ucnv_toUnicode(cnv, &target, targetLimit, &source, sourceLimit,
/// offsets, flush, &err)`.
#[allow(clippy::too_many_arguments)]
pub fn to_unicode(memory: &mut dyn GuestMemory, cnv: u64, target_at: u64, target_limit: u64, source_at: u64, source_limit: u64, offsets: u64, flush: bool, err_at: u64) {
    let Some((conv, target, source)) = begin(memory, cnv, target_at, target_limit, source_at, source_limit, err_at) else {
        return;
    };
    let encoding = conv.encoding(memory);
    let mut sink = Sink::new(target, target_limit, offsets, 2);
    let mut code = 0;
    let over = conv.kept(memory, block::TO_OVER_LEN, block::TO_OVER, 2);
    if !over.is_empty() {
        let rest = sink.push(&over, -1);
        conv.keep(memory, block::TO_OVER_LEN, block::TO_OVER, 2, &rest);
        if !rest.is_empty() {
            code = U_BUFFER_OVERFLOW_ERROR;
        }
    }
    let bytes = if code == 0 { read(memory, source, (source_limit - source) as usize) } else { Vec::new() };
    let mut pending = conv.kept(memory, block::TO_PENDING_LEN, block::TO_PENDING, 1);
    let (kept, utf8) = (pending.len(), encoding.kind == Kind::Utf8);
    let mut pos = 0usize;
    // Take `len` bytes of the window: the pending ones first.
    let take = |len: usize, pending: &mut Vec<u8>, pos: &mut usize| {
        if len >= pending.len() {
            *pos += len - pending.len();
            pending.clear();
        } else {
            pending.drain(..len);
        }
    };
    while code == 0 {
        let window: Vec<u8> = pending.iter().chain(bytes[pos..].iter().take(8)).copied().collect();
        if window.is_empty() {
            break;
        }
        let mut order = conv.u8_at(memory, block::TO_ORDER);
        if order == 0 {
            order = if default_big(encoding) { 2 } else { 1 };
            if let Some(width) = marked(encoding) {
                if window.len() < width && !flush {
                    pending = window;
                    pos = bytes.len();
                    break;
                }
                let (le, be): (&[u8], &[u8]) = if width == 2 { (&[0xFF, 0xFE], &[0xFE, 0xFF]) } else { (&[0xFF, 0xFE, 0, 0], &[0, 0, 0xFE, 0xFF]) };
                let mark = if window.starts_with(le) { Some(1) } else if window.starts_with(be) { Some(2) } else { None };
                order = mark.unwrap_or(order);
                conv.set_u8(memory, block::TO_ORDER, order);
                if mark.is_some() {
                    take(width, &mut pending, &mut pos);
                    continue;
                }
            }
        }
        let decoded = codec::decode(encoding, order == 2, &window);
        if decoded == Decoded::Incomplete && !flush {
            pending = window;
            pos = bytes.len();
            break;
        }
        if sink.room() == 0 {
            code = U_BUFFER_OVERFLOW_ERROR;
            break;
        }
        // A character begun in the last call: -1; but UTF-8 counts the
        // bytes kept from it as the first of this call's ("T utf8
        // trail+B": é at 0, B at 2; "T sjis trail+b": あ at -1, b at 1).
        let start = match (pending.is_empty(), utf8) {
            (true, false) => pos as i32,
            (true, true) => (pos + kept) as i32,
            (false, false) => -1,
            (false, true) => (kept - pending.len()) as i32,
        };
        let (len, reason, error) = match decoded {
            Decoded::Char { len, cp } => {
                take(len, &mut pending, &mut pos);
                let rest = sink.push(&utf16(cp), start);
                if !rest.is_empty() {
                    keep_over(memory, conv, true, &rest);
                    code = U_BUFFER_OVERFLOW_ERROR;
                }
                continue;
            }
            Decoded::Incomplete => (window.len(), ILLEGAL, U_TRUNCATED_CHAR_FOUND),
            Decoded::Bad { len, reason } => (len, reason, if reason == UNASSIGNED { U_INVALID_CHAR_FOUND } else { U_ILLEGAL_CHAR_FOUND }),
        };
        let units = window[..len].to_vec();
        take(len, &mut pending, &mut pos);
        let fault = Fault { units: &units, length: len, code_point: 0, reason, error, start };
        code = callback(memory, conv, true, &mut sink, fault, flush, (source, source_limit, &mut pos, 1));
    }
    sink.flush(memory);
    conv.keep(memory, block::TO_PENDING_LEN, block::TO_PENDING, 1, &pending);
    if flush && code == 0 && pending.is_empty() {
        // The end of a conversion: the next reads a byte order mark again.
        conv.set_u8(memory, block::TO_ORDER, 0);
    }
    write_ptr(memory, target_at, sink.target);
    write_ptr(memory, source_at, source + pos as u64);
    if code != 0 {
        set_err(memory, err_at, code);
    }
}

/// The next character of UTF-16, as `from_unicode` takes it.
enum Next {
    /// A code point of `units`, `taken` of them from this call's source.
    Char { cp: u32, units: Vec<u16>, taken: usize },
    /// A surrogate that is not half of a pair (`taken`: 0 when it is the
    /// last call's), and the error: U_TRUNCATED_CHAR_FOUND at the end.
    Lone { unit: u16, taken: usize, error: i32 },
}

/// `ucnv_fromUnicode(cnv, &target, targetLimit, &source, sourceLimit,
/// offsets, flush, &err)`.
#[allow(clippy::too_many_arguments)]
pub fn from_unicode(memory: &mut dyn GuestMemory, cnv: u64, target_at: u64, target_limit: u64, source_at: u64, source_limit: u64, offsets: u64, flush: bool, err_at: u64) {
    let Some((conv, target, source)) = begin(memory, cnv, target_at, target_limit, source_at, source_limit, err_at) else {
        return;
    };
    let encoding = conv.encoding(memory);
    let big = marked(encoding).is_none() && default_big(encoding);
    let mut sink = Sink::new(target, target_limit, offsets, 1);
    let mut code = 0;
    let over = conv.kept(memory, block::FROM_OVER_LEN, block::FROM_OVER, 1);
    if !over.is_empty() {
        let rest = sink.push(&over, -1);
        conv.keep(memory, block::FROM_OVER_LEN, block::FROM_OVER, 1, &rest);
        if !rest.is_empty() {
            code = U_BUFFER_OVERFLOW_ERROR;
        }
    }
    let raw = if code == 0 { read(memory, source, (source_limit - source) as usize / 2 * 2) } else { Vec::new() };
    let units: Vec<u16> = raw.chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]])).collect();
    let mut lead = conv.from_lead(memory);
    let mut pos = 0usize;
    // A UTF-16 or UTF-32 converter with a byte order mark writes one,
    // little endian, before its first character ("F UTF-16:text").
    if code == 0 && (lead != 0 || !units.is_empty()) && conv.u8_at(memory, block::FROM_MARKED) == 0 {
        if let Some(width) = marked(encoding) {
            let mark: &[u8] = if width == 2 { &[0xFF, 0xFE] } else { &[0xFF, 0xFE, 0, 0] };
            let rest = sink.push(mark, -1);
            if !rest.is_empty() {
                keep_over(memory, conv, false, &rest);
                code = U_BUFFER_OVERFLOW_ERROR;
            }
            conv.set_u8(memory, block::FROM_MARKED, 1);
        }
    }
    let high = |u: u16| (0xD800..=0xDBFF).contains(&u);
    let low = |u: u16| (0xDC00..=0xDFFF).contains(&u);
    let pair = |h: u16, l: u16| 0x10000 + ((u32::from(h) - 0xD800) << 10) + (u32::from(l) - 0xDC00);
    while code == 0 {
        let next = if lead != 0 {
            match units.get(pos) {
                None if !flush => break,
                None => Next::Lone { unit: lead, taken: 0, error: U_TRUNCATED_CHAR_FOUND },
                Some(&u) if low(u) => Next::Char { cp: pair(lead, u), units: vec![lead, u], taken: 1 },
                Some(_) => Next::Lone { unit: lead, taken: 0, error: U_ILLEGAL_CHAR_FOUND },
            }
        } else {
            let Some(&u) = units.get(pos) else {
                break;
            };
            match units.get(pos + 1) {
                _ if low(u) => Next::Lone { unit: u, taken: 1, error: U_ILLEGAL_CHAR_FOUND },
                Some(&l) if high(u) && low(l) => Next::Char { cp: pair(u, l), units: vec![u, l], taken: 2 },
                Some(_) if high(u) => Next::Lone { unit: u, taken: 1, error: U_ILLEGAL_CHAR_FOUND },
                None if high(u) && !flush => {
                    lead = u;
                    pos += 1;
                    break;
                }
                None if high(u) => Next::Lone { unit: u, taken: 1, error: U_TRUNCATED_CHAR_FOUND },
                _ => Next::Char { cp: u32::from(u), units: vec![u], taken: 1 },
            }
        };
        if sink.room() == 0 {
            code = U_BUFFER_OVERFLOW_ERROR;
            break;
        }
        let start = if lead != 0 { -1 } else { pos as i32 };
        lead = 0;
        let (fault_units, cp, reason, error) = match next {
            Next::Char { cp, units: char_units, taken } => {
                pos += taken;
                match codec::encode(encoding, big, cp) {
                    Some(bytes) => {
                        let rest = sink.push(&bytes, start);
                        if !rest.is_empty() {
                            keep_over(memory, conv, false, &rest);
                            code = U_BUFFER_OVERFLOW_ERROR;
                        }
                        continue;
                    }
                    None => (char_units, cp, UNASSIGNED, U_INVALID_CHAR_FOUND),
                }
            }
            Next::Lone { unit, taken, error } => {
                pos += taken;
                (vec![unit], u32::from(unit), ILLEGAL, error)
            }
        };
        let bytes: Vec<u8> = fault_units.iter().flat_map(|u| u.to_le_bytes()).collect();
        let fault = Fault { units: &bytes, length: fault_units.len(), code_point: cp, reason, error, start };
        code = callback(memory, conv, false, &mut sink, fault, flush, (source, source_limit, &mut pos, 2));
    }
    sink.flush(memory);
    conv.set_from_lead(memory, lead);
    if flush && code == 0 && lead == 0 {
        conv.set_u8(memory, block::FROM_MARKED, 0);
    }
    write_ptr(memory, target_at, sink.target);
    write_ptr(memory, source_at, source + (pos * 2) as u64);
    if code != 0 {
        set_err(memory, err_at, code);
    }
}

#[cfg(test)]
#[path = "convert_tests.rs"]
mod tests;
