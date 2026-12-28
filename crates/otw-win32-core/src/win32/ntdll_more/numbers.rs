//! The run-time library's seconds since 1970 and 1980, CRC-32C, single
//! bits and runs of a bit map, product type and LZNT1 compression, as
//! Windows answered `ntdll2255 num` where the documentation leaves
//! something open:
//!
//! - RtlTimeToSecondsSince1970/1980 leave the number alone for a time
//!   32 bits of seconds do not hold.
//! - RtlCrc32 is the Castagnoli polynomial's (RtlComputeCrc32 the usual).
//! - RtlFindSetBits of no bits gives the hint rounded down to a byte.
//! - RtlCompressBuffer keeps a chunk compressed even where that is longer
//!   than the data, writes two zero bytes after the last if they fit and
//!   does not count them, and says STATUS_BUFFER_ALL_ZEROS of no data.
//! - RtlDecompressBuffer gives as many chunks as it finds; a chunk that
//!   has no room is STATUS_BAD_COMPRESSION_BUFFER as a wrong one is, the
//!   size then that of the chunks before it.
//!
//! LZNT1 is the only format OTW has: another Windows knows (Xpress) is
//! STATUS_UNSUPPORTED_COMPRESSION.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use otw_fs::ntfs::lznt1;

const STATUS_BUFFER_ALL_ZEROS: u32 = 0x117;
const STATUS_NOT_SUPPORTED: u32 = 0xC000_00BB;
const STATUS_BAD_COMPRESSION_BUFFER: u32 = 0xC000_0242;
const STATUS_UNSUPPORTED_COMPRESSION: u32 = 0xC000_025F;

/// Seconds from 1601 to 1970 and to 1980.
const TO_1970: u64 = 11_644_473_600;
const TO_1980: u64 = 11_960_006_400;
const SECOND: u64 = 10_000_000;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "RtlRandomEx" | "RtlNumberOfSetBitsUlongPtr" | "RtlGetNtProductType" => 1,
        "RtlTimeToSecondsSince1970" | "RtlTimeToSecondsSince1980" | "RtlSecondsSince1970ToTime" | "RtlSecondsSince1980ToTime"
        | "RtlLocalTimeToSystemTime" | "RtlSetBit" | "RtlClearBit" | "RtlTestBit" => 2,
        "RtlCrc32" | "RtlFindSetBits" | "RtlFindLastBackwardRunClear" | "RtlGetCompressionWorkSpaceSize" => 3,
        "RtlGetProductInfo" => 5,
        "RtlDecompressBuffer" => 6,
        "RtlCompressBuffer" | "RtlDecompressFragment" => 8,
        _ => return None,
    })
}

/// CRC-32C of `bytes`, continued from `initial`.
pub fn crc32c(initial: u32, bytes: &[u8]) -> u32 {
    let step = |crc: u32, _| if crc & 1 != 0 { (crc >> 1) ^ 0x82F6_3B78 } else { crc >> 1 };
    !bytes.iter().fold(!initial, |crc, &byte| (0..8).fold(crc ^ u32::from(byte), step))
}

/// The run of clear bits that ends at `from` or before it: its start and
/// length.
pub fn run_before(bits: &[bool], from: usize) -> Option<(usize, usize)> {
    let end = bits.get(..=from.min(bits.len().checked_sub(1)?))?.iter().rposition(|&set| !set)?;
    let start = bits[..end].iter().rposition(|&set| set).map_or(0, |at| at + 1);
    Some((start, end + 1 - start))
}

/// Whether OTW has the compression format (its low byte) with its engine
/// (the high one).
fn format_status(format: u16) -> u32 {
    match (format & 0xFF, format >> 8) {
        (0 | 1, _) => STATUS_INVALID_PARAMETER,
        (2, 0 | 1) => STATUS_SUCCESS,
        (2, _) => STATUS_NOT_SUPPORTED,
        _ => STATUS_UNSUPPORTED_COMPRESSION,
    }
}

/// What `input` holds, at most `room` bytes of whole chunks, and whether
/// all of it was right.
pub fn expand(input: &[u8], room: usize) -> (Vec<u8>, bool) {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(head) = input.get(at..at + 2) {
        let header = u16::from_le_bytes([head[0], head[1]]);
        if header == 0 {
            break;
        }
        let end = at + 2 + usize::from(header & 0xFFF) + 1;
        let Some(data) = input.get(at + 2..end) else { return (out, false) };
        // (A chunk before this one that was short is 4 KiB all the same.)
        let start = out.len().next_multiple_of(lznt1::CHUNK);
        let mut chunk = Vec::new();
        if header & 0x8000 == 0 {
            chunk.extend_from_slice(data);
        } else if lznt1::decompress_chunk(data, &mut chunk, 0).is_err() {
            return (out, false);
        }
        if start + chunk.len() > room {
            return (out, false);
        }
        out.resize(start, 0);
        out.append(&mut chunk);
        at = end;
    }
    (out, at > 0)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let arg = |i: usize| super::arg(a, i);
    let p = |i: usize| super::arg(a, i) as u32;
    let status = |s: u32| Some(u64::from(s));
    match name {
        "RtlTimeToSecondsSince1970" | "RtlTimeToSecondsSince1980" => {
            let base = if name.ends_with("1970") { TO_1970 } else { TO_1980 };
            let time = memory.read_u64_at(arg(0)).unwrap_or(0);
            let Some(seconds) = (time / SECOND).checked_sub(base).and_then(|seconds| u32::try_from(seconds).ok()) else { return Some(0) };
            let _ = memory.write_u32_at(arg(1), seconds);
            Some(1)
        }
        "RtlSecondsSince1970ToTime" | "RtlSecondsSince1980ToTime" => {
            let base = if name.contains("1970") { TO_1970 } else { TO_1980 };
            let _ = memory.write_u64_at(arg(1), (base + u64::from(p(0))) * SECOND);
            Some(0)
        }
        "RtlLocalTimeToSystemTime" => {
            let ok = win32(ctx, memory, "KERNEL32.dll", "LocalFileTimeToFileTime", a) as u32 != 0;
            status(if ok { STATUS_SUCCESS } else { status_of(last_error(ctx)) })
        }
        "RtlRandomEx" => super::strings::call(ctx, memory, "RtlRandom", a),
        "RtlCrc32" => {
            let bytes = memory.read_bytes_at(arg(0), arg(1) as usize).unwrap_or_default();
            Some(u64::from(crc32c(p(2), &bytes)))
        }
        "RtlNumberOfSetBitsUlongPtr" => Some(u64::from(arg(0).count_ones())),
        "RtlSetBit" | "RtlClearBit" | "RtlTestBit" => {
            let buffer = memory.read_ptr_at(arg(0) + u64::from(memory.ptr_size())).unwrap_or(0);
            let (at, bit) = (buffer + u64::from(p(1) / 8), 1u8 << (p(1) % 8));
            let byte = memory.read_bytes_at(at, 1).map_or(0, |b| b[0]);
            if name != "RtlTestBit" {
                let _ = memory.write_bytes_at(at, &[if name == "RtlSetBit" { byte | bit } else { byte & !bit }]);
            }
            Some(u64::from(byte & bit != 0))
        }
        // (map, how many, hint)
        "RtlFindSetBits" => {
            if p(1) == 0 {
                return Some(u64::from(p(2) & !7));
            }
            let (bits, _) = super::bitmaps::read(memory, arg(0));
            Some(super::bitmaps::find_set(&bits, p(1) as usize, p(2) as usize).map_or(u64::from(u32::MAX), |at| at as u64))
        }
        // (map, from, &start)
        "RtlFindLastBackwardRunClear" => {
            let (bits, _) = super::bitmaps::read(memory, arg(0));
            let (start, length) = run_before(&bits, p(1) as usize).unwrap_or((p(1) as usize, 0));
            let _ = memory.write_u32_at(arg(2), start as u32);
            Some(length as u64)
        }
        "RtlGetProductInfo" => Some(u64::from(win32(ctx, memory, "KERNEL32.dll", "GetProductInfo", a) as u32 != 0)),
        // NtProductWinNt: a workstation.
        "RtlGetNtProductType" => {
            let _ = memory.write_u32_at(arg(0), 1);
            Some(1)
        }
        // (format and engine, &for a buffer, &for a fragment)
        "RtlGetCompressionWorkSpaceSize" => {
            let known = format_status(p(0) as u16);
            for at in [arg(1), arg(2)] {
                // (OTW's own need none; Windows' for a fragment is this.)
                let _ = memory.write_u32_at(at, if known == STATUS_SUCCESS { 0x1000 } else { 0 });
            }
            status(known)
        }
        // (format and engine, data, its bytes, buffer, its bytes, chunk
        // size, &written, work space)
        "RtlCompressBuffer" => {
            let known = format_status(p(0) as u16);
            if known != STATUS_SUCCESS {
                return status(known);
            }
            let data = memory.read_bytes_at(arg(1), p(2) as usize).unwrap_or_default();
            let mut packed = lznt1::compress(&data);
            let written = packed.len();
            let room = p(4) as usize;
            if written > room {
                return status(STATUS_BUFFER_TOO_SMALL);
            }
            packed.extend_from_slice(&[0, 0]);
            packed.truncate(if written + 2 <= room { written + 2 } else { written });
            let _ = memory.write_bytes_at(arg(3), &packed);
            let _ = memory.write_u32_at(arg(6), written as u32);
            status(if data.iter().all(|&byte| byte == 0) { STATUS_BUFFER_ALL_ZEROS } else { STATUS_SUCCESS })
        }
        // (format, buffer, its bytes, compressed, its bytes, &written) and
        // (format, buffer, its bytes, compressed, its bytes, from, &written,
        // work space)
        "RtlDecompressBuffer" | "RtlDecompressFragment" => {
            let known = format_status(p(0) as u16 & 0xFF);
            if known != STATUS_SUCCESS {
                return status(known);
            }
            let input = memory.read_bytes_at(arg(3), p(4) as usize).unwrap_or_default();
            let room = p(2) as usize;
            let (out, good, written_at) = if name == "RtlDecompressBuffer" {
                let (out, good) = expand(&input, room);
                (out, good, arg(5))
            } else {
                let (all, good) = expand(&input, usize::MAX);
                (all.into_iter().skip(p(5) as usize).take(room).collect(), good, arg(6))
            };
            let _ = memory.write_bytes_at(arg(1), &out);
            let _ = memory.write_u32_at(written_at, out.len() as u32);
            status(if good { STATUS_SUCCESS } else { STATUS_BAD_COMPRESSION_BUFFER })
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "numbers_tests.rs"]
mod tests;
