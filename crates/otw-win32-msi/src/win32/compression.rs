//! CABINET.DLL's compression functions (compressapi.h, #2588):
//! CreateCompressor, Compress, CreateDecompressor, Decompress and the
//! rest, with MSZIP, XPRESS and XPRESS with Huffman codes.
//!
//! LZMS, whose format Microsoft does not describe, is refused as Windows
//! refuses an algorithm it has not (ERROR_INVALID_PARAMETER), and so is
//! COMPRESS_ALGORITHM_NULL, which Windows takes.
//!
//! What Compress writes, as measured (nana2588.cpp `compress1`,
//! `headers`, `compress2` and `levels`, Server 2025 and 2022, x64 and
//! x86; `packed`, run 52420323314: Windows unpacks what OTW packs): with
//! COMPRESS_RAW the algorithm's data alone; otherwise 24 bytes, {
//! 0xC0E5510A, their number (16 bits), a check byte, the algorithm, the
//! unpacked size (64 bits), a block's unpacked size (64) }, then each
//! block after its packed size (32 bits). The check byte is the low one of the header's CRC-32,
//! begun at 0 and not turned over, with 0 in its own place. An MSZIP block
//! is 32 KiB, "CK" and a deflate stream whose matches may reach into the
//! block before; an XPRESS one that would not get smaller is there as it
//! was, which its size tells.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::archive::{deflate::deflate, inflate::Inflater, xpress};
use crate::kernel::pe::ImportName;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};
use std::collections::HashMap;

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_DATA: u32 = 13;
const ERROR_BAD_LENGTH: u32 = 24;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_BUFFER_OVERFLOW: u32 = 111;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_BAD_COMPRESSION_BUFFER: u32 = 605;
const ERROR_UNSUPPORTED_TYPE: u32 = 1630;

const RAW: u32 = 0x2000_0000;
const MAGIC: u32 = 0xC0E5_510A;
const HEADER: usize = 24;
const MSZIP_BLOCK: usize = 0x8000;
/// (Windows makes one XPRESS block of at least 512 KiB; it takes any.)
const XPRESS_BLOCK: usize = 0x1_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Algorithm {
    Mszip = 2,
    Xpress = 3,
    Huffman = 4,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Codec {
    algorithm: Algorithm,
    raw: bool,
    level: u32,
}

/// The process's compressors (true) and decompressors, by handle.
#[derive(Debug, Default)]
pub struct Codecs(HashMap<u32, (bool, Codec)>);

impl Codec {
    fn new(value: u32) -> Option<Self> {
        let algorithm = match value & !RAW {
            2 => Algorithm::Mszip,
            3 => Algorithm::Xpress,
            4 => Algorithm::Huffman,
            _ => return None,
        };
        Some(Codec { algorithm, raw: value & RAW != 0, level: 0 })
    }

    /// Whether a compressor has information `class`: the level (2).
    fn has_level(&self, class: u64) -> bool {
        class as u32 == 2 && self.algorithm != Algorithm::Mszip
    }

    fn block(&self) -> usize {
        if self.algorithm == Algorithm::Mszip { MSZIP_BLOCK } else { XPRESS_BLOCK }
    }

    /// The most `size` bytes pack to.
    fn most(&self, size: usize) -> usize {
        let each = if self.algorithm == Algorithm::Mszip { 28 } else { 16 };
        size + size.div_ceil(self.block()) * each + if self.raw { 0 } else { HEADER }
    }

    fn pack_block(&self, data: &[u8]) -> Vec<u8> {
        let packed = match self.algorithm {
            Algorithm::Mszip => return [b"CK".to_vec(), deflate(data, 6)].concat(),
            Algorithm::Xpress => xpress::pack(data),
            Algorithm::Huffman => xpress::pack_huffman(data),
        };
        if packed.len() < data.len() { packed } else { data.to_vec() }
    }

    /// `data` packed (some of it: not none).
    fn pack(&self, data: &[u8]) -> Vec<u8> {
        if self.raw {
            return self.pack_block(data);
        }
        let mut out = header(self.algorithm, data.len() as u64, self.block().min(data.len()) as u64);
        for block in data.chunks(self.block()) {
            let packed = self.pack_block(block);
            out.extend((packed.len() as u32).to_le_bytes());
            out.extend(packed);
        }
        out
    }

    /// The `size` bytes of an XPRESS block.
    fn unpack_block(&self, packed: &[u8], size: usize) -> Option<Vec<u8>> {
        if packed.len() == size {
            return Some(packed.to_vec());
        }
        if self.algorithm == Algorithm::Xpress { xpress::unpack(packed, size) } else { xpress::unpack_huffman(packed, size) }.ok()
    }

    /// Raw data of `size` bytes unpacked.
    fn unpack_raw(&self, packed: &[u8], size: usize) -> Option<Vec<u8>> {
        if self.algorithm != Algorithm::Mszip {
            return self.unpack_block(packed, size);
        }
        // (What there is room for: the rest is let go.)
        let mut out = Vec::new();
        inflate(&mut Inflater::new(), packed, &mut out, size);
        out.truncate(size);
        (out.len() == size).then_some(out)
    }

    /// The blocks after a header that says `size` bytes, `block` in each.
    fn unpack(&self, mut packed: &[u8], size: usize, block: usize) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        let mut inflater = Inflater::new();
        while out.len() < size {
            let (length, rest) = packed.split_first_chunk::<4>()?;
            let (data, rest) = rest.split_at_checked(u32::from_le_bytes(*length) as usize)?;
            packed = rest;
            let whole = block.min(size - out.len());
            if self.algorithm == Algorithm::Mszip {
                let before = out.len();
                if !inflate(&mut inflater, data, &mut out, whole) || out.len() != before + whole {
                    return None;
                }
            } else {
                out.extend(self.unpack_block(data, whole)?);
            }
        }
        Some(out)
    }
}

/// An MSZIP block of at most `most` bytes, to the end of `out`: whether it
/// was one.
fn inflate(inflater: &mut Inflater, block: &[u8], out: &mut Vec<u8>, most: usize) -> bool {
    let Some(mut source) = block.strip_prefix(b"CK") else { return false };
    let start = out.len();
    inflater.next_stream();
    while out.len() - start <= most {
        match inflater.inflate(&mut source, out, most + 1 - (out.len() - start)) {
            Ok(true) => return true,
            Ok(false) => {}
            Err(_) => return false,
        }
    }
    false
}

/// The header's check byte (its own place counted as 0).
fn check(header: &[u8]) -> u8 {
    let mut crc = 0u32;
    for (i, &byte) in header.iter().enumerate() {
        crc ^= if i == 6 { 0 } else { u32::from(byte) };
        for _ in 0..8 {
            crc = crc >> 1 ^ if crc & 1 != 0 { 0xEDB8_8320 } else { 0 };
        }
    }
    crc as u8
}

fn header(algorithm: Algorithm, size: u64, block: u64) -> Vec<u8> {
    let mut out = MAGIC.to_le_bytes().to_vec();
    out.extend([HEADER as u8, 0, 0, algorithm as u8]);
    out.extend(size.to_le_bytes());
    out.extend(block.to_le_bytes());
    out[6] = check(&out);
    out
}

/// The unpacked size and the block's a header of `algorithm` says.
fn sizes(algorithm: Algorithm, packed: &[u8]) -> Option<(usize, usize)> {
    let given = packed.get(..HEADER)?;
    let number = |at: usize| u64::from_le_bytes(given[at..at + 8].try_into().expect("eight bytes"));
    let (size, block) = (number(8), number(16));
    if block == 0 || given != header(algorithm, size, block) {
        return None;
    }
    Some((usize::try_from(size).ok()?, usize::try_from(block).unwrap_or(usize::MAX)))
}

/// The functions by their ordinals, which is how the Windows SDK's
/// cabinet.lib binds a program to them (nana2588.cpp's own imports; its
/// calls answer as on Windows by these).
pub fn ordinal_name(dll: &str, ordinal: u16) -> Option<&'static str> {
    if !dll.eq_ignore_ascii_case("cabinet.dll") {
        return None;
    }
    Some(match ordinal {
        30 => "CreateCompressor",
        31 => "SetCompressorInformation",
        32 => "QueryCompressorInformation",
        33 => "Compress",
        34 => "ResetCompressor",
        35 => "CloseCompressor",
        40 => "CreateDecompressor",
        41 => "SetDecompressorInformation",
        42 => "QueryDecompressorInformation",
        43 => "Decompress",
        44 => "ResetDecompressor",
        45 => "CloseDecompressor",
        _ => return None,
    })
}

/// `name`, or the function an ordinal of CABINET's names, if it is here.
pub fn named<'a>(dll: &str, name: &'a ImportName) -> Option<&'a str> {
    match name {
        ImportName::Ordinal(ordinal) => ordinal_name(dll, *ordinal),
        ImportName::ByName(name) => dll.eq_ignore_ascii_case("cabinet.dll").then_some(name.as_str()).filter(|name| arg_count(name).is_some()),
    }
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CloseCompressor" | "CloseDecompressor" | "ResetCompressor" | "ResetDecompressor" => 1,
        "CreateCompressor" | "CreateDecompressor" => 3,
        "SetCompressorInformation" | "QueryCompressorInformation" | "SetDecompressorInformation" | "QueryDecompressorInformation" => 4,
        "Compress" | "Decompress" => 6,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let done = run(ctx, memory, name, a);
    if let Err(error) = done {
        ctx.shared.borrow_mut().last_error = error;
    }
    Some(ApiOutcome::wide(u64::from(done.is_ok()), count))
}

fn run(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Result<(), u32> {
    let compressor = !name.contains("ecompress");
    if name.starts_with("Create") {
        // (algorithm, the caller's allocator, &handle)
        let codec = Codec::new(a[0] as u32).filter(|_| a[2] != 0).ok_or(ERROR_INVALID_PARAMETER)?;
        let mut shared = ctx.shared.borrow_mut();
        let handle = shared.heap.alloc(8).ok_or(8u32)?;
        shared.ext.get_mut::<Codecs>().0.insert(handle, (compressor, codec));
        drop(shared);
        let _ = memory.write_ptr_at(a[2], handle.into());
        return Ok(());
    }
    let handle = u32::try_from(a[0]).unwrap_or(0);
    let known = ctx.shared.borrow().ext.get::<Codecs>().0.get(&handle).copied();
    let codec = known.filter(|known| known.0 == compressor).ok_or(ERROR_INVALID_HANDLE)?.1;
    match name {
        "CloseCompressor" | "CloseDecompressor" => {
            let mut shared = ctx.shared.borrow_mut();
            shared.ext.get_mut::<Codecs>().0.remove(&handle);
            shared.heap.free(handle);
            Ok(())
        }
        // (Nothing is kept from one buffer to the next.)
        "ResetCompressor" | "ResetDecompressor" => Ok(()),
        "Compress" => compress(memory, codec, a),
        "Decompress" => decompress(memory, codec, a),
        // (handle, class, value, its size): only an XPRESS compressor's
        // level, 0 or 1. (OTW packs alike at both.)
        "QueryCompressorInformation" | "SetCompressorInformation" if codec.has_level(a[1]) && a[3] != 4 => {
            Err(if a[3] == 0 { ERROR_INVALID_PARAMETER } else { ERROR_BAD_LENGTH })
        }
        "QueryCompressorInformation" if codec.has_level(a[1]) => {
            let _ = memory.write_u32_at(a[2], codec.level);
            Ok(())
        }
        "SetCompressorInformation" if codec.has_level(a[1]) => {
            let level = memory.read_u32_at(a[2]).filter(|&level| level <= 1).ok_or(ERROR_INVALID_DATA)?;
            ctx.shared.borrow_mut().ext.get_mut::<Codecs>().0.insert(handle, (compressor, Codec { level, ..codec }));
            Ok(())
        }
        // (The rest is LZMS's.)
        _ => Err(ERROR_UNSUPPORTED_TYPE),
    }
}

/// (handle, data, its size, buffer, its size, &size)
fn compress(memory: &mut dyn GuestMemory, codec: Codec, a: &[u64]) -> Result<(), u32> {
    let (size, room) = (a[2] as usize, a[4] as usize);
    if size == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    if codec.raw && codec.algorithm == Algorithm::Mszip && size > MSZIP_BLOCK {
        let _ = memory.write_ptr_at(a[5], MSZIP_BLOCK as u64);
        return Err(ERROR_BUFFER_OVERFLOW);
    }
    if room > 0 && a[3] != 0 {
        let data = memory.read_bytes_at(a[1], size).ok_or(ERROR_INVALID_PARAMETER)?;
        let packed = codec.pack(&data);
        if packed.len() <= room {
            let _ = memory.write_bytes_at(a[3], &packed);
            let _ = memory.write_ptr_at(a[5], packed.len() as u64);
            return Ok(());
        }
    }
    let _ = memory.write_ptr_at(a[5], codec.most(size) as u64);
    Err(ERROR_INSUFFICIENT_BUFFER)
}

/// (handle, packed data, its size, buffer, its size, &size)
fn decompress(memory: &mut dyn GuestMemory, codec: Codec, a: &[u64]) -> Result<(), u32> {
    let (length, room) = (a[2] as usize, a[4] as usize);
    let bad = ERROR_BAD_COMPRESSION_BUFFER;
    let out = if codec.raw {
        if a[3] == 0 || room == 0 {
            return Err(ERROR_INVALID_PARAMETER);
        }
        let packed = memory.read_bytes_at(a[1], length).ok_or(bad)?;
        codec.unpack_raw(&packed, room).ok_or(bad)?
    } else {
        if length == 0 {
            return Err(ERROR_INSUFFICIENT_BUFFER);
        }
        // (The header first: how much room it takes may be all that is
        // asked, over and over.)
        let head = memory.read_bytes_at(a[1], length.min(HEADER)).ok_or(bad)?;
        let (size, block) = sizes(codec.algorithm, &head).ok_or(bad)?;
        if room < size || a[3] == 0 {
            let _ = memory.write_ptr_at(a[5], size as u64);
            return Err(ERROR_INSUFFICIENT_BUFFER);
        }
        let packed = memory.read_bytes_at(a[1] + HEADER as u64, length - HEADER).ok_or(bad)?;
        codec.unpack(&packed, size, block).ok_or(bad)?
    };
    let _ = memory.write_bytes_at(a[3], &out);
    let _ = memory.write_ptr_at(a[5], out.len() as u64);
    Ok(())
}

#[cfg(test)]
#[path = "compression_tests.rs"]
mod tests;
