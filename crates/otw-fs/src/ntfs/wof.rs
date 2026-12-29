//! Files compressed by Windows' overlay filter (WOF: "compact /exe",
//! CompactOS): the file is a reparse point (IO_REPARSE_TAG_WOF) whose
//! unnamed data stream is sparse and empty; what it holds is in the
//! `WofCompressedData` stream, cut into chunks (4, 8 or 16 KiB for
//! XPRESS, 32 KiB for LZX) compressed one by one, after a table of where
//! each chunk but the first starts. A chunk that would not get smaller is
//! stored as it is.
//!
//! XPRESS here is "LZ77+Huffman" ([MS-XCA] 2.1/2.2); LZX is not read
//! (an error says so: never zeros in place of the data).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::{format, vec, vec::Vec};

use super::NtfsError;

pub const IO_REPARSE_TAG_WOF: u32 = 0x8000_0017;
/// The stream holding a WOF file's compressed chunks.
pub const STREAM: &str = "WofCompressedData";

/// How a WOF file is compressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Algorithm {
    Xpress(usize),
    Lzx,
}

impl Algorithm {
    pub fn chunk_size(self) -> usize {
        match self {
            Self::Xpress(size) => size,
            Self::Lzx => 32 * 1024,
        }
    }
}

fn corrupt(what: &str) -> NtfsError {
    NtfsError::Corrupt(format!("WOF compressed file: {what}"))
}

/// The algorithm a WOF reparse point names (its data: WOF_EXTERNAL_INFO
/// {version 1, provider 2 = file}, FILE_PROVIDER_EXTERNAL_INFO_V1
/// {version 1, algorithm}), after the 8-byte reparse header. None when it
/// is not a per-file WOF point (WIM-backed ones keep data in a WIM).
pub fn algorithm(reparse: &[u8]) -> Result<Algorithm, NtfsError> {
    let word = |at: usize| reparse.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if word(0) != Some(IO_REPARSE_TAG_WOF) {
        return Err(corrupt("not a WOF reparse point"));
    }
    let (version, provider, file_version, algorithm) = (word(8), word(12), word(16), word(20));
    if version != Some(1) || file_version != Some(1) {
        return Err(corrupt("an unknown WOF version"));
    }
    if provider != Some(2) {
        return Err(NtfsError::Unsupported("a file whose data is in a WIM image (WIMBoot)".into()));
    }
    match algorithm {
        Some(0) => Ok(Algorithm::Xpress(4096)),
        Some(1) => Ok(Algorithm::Lzx),
        Some(2) => Ok(Algorithm::Xpress(8192)),
        Some(3) => Ok(Algorithm::Xpress(16384)),
        _ => Err(corrupt("an unknown compression algorithm")),
    }
}

/// `len` bytes from `offset` of a file of `size` bytes from its
/// `WofCompressedData` stream.
pub fn read(stream: &[u8], size: u64, algorithm: Algorithm, offset: u64, len: usize) -> Result<Vec<u8>, NtfsError> {
    let chunk = algorithm.chunk_size() as u64;
    let chunks = size.div_ceil(chunk);
    let entry = if size > u32::MAX as u64 { 8 } else { 4 };
    let table = chunks.saturating_sub(1).checked_mul(entry).filter(|&t| t <= stream.len() as u64).ok_or_else(|| corrupt("the chunk table is cut short"))? as usize;
    // Where chunk `i` starts in the stream (the first right after the table).
    // (Past the end of what u64 holds, on a damaged disk: beyond the
    // stream, which the caller turns down.)
    let start = |i: u64| -> u64 {
        if i == 0 {
            return table as u64;
        }
        let at = ((i - 1) * entry) as usize;
        let bytes = &stream[at..at + entry as usize];
        let offset = if entry == 8 { u64::from_le_bytes(bytes.try_into().expect("8 bytes")) } else { u64::from(u32::from_le_bytes(bytes.try_into().expect("4 bytes"))) };
        (table as u64).saturating_add(offset)
    };
    let end = offset.checked_add(len as u64).filter(|&e| e <= size).ok_or_else(|| corrupt("a read beyond the file"))?;
    // (As long as the file's part asked for: it may not fit, #2853.)
    let mut out = crate::platform::sized::whole_file(len).ok_or(NtfsError::Volume(crate::fat32::NO_MEMORY))?;
    out.clear();
    let mut index = offset / chunk;
    while index * chunk < end {
        let plain = (size - index * chunk).min(chunk) as usize;
        let (from, to) = (start(index), if index + 1 < chunks { start(index + 1) } else { stream.len() as u64 });
        if from > to || to > stream.len() as u64 {
            return Err(corrupt("a chunk outside the stream"));
        }
        let data = &stream[from as usize..to as usize];
        let decoded = if data.len() == plain {
            data.to_vec()
        } else {
            match algorithm {
                Algorithm::Xpress(_) => xpress_huffman(data, plain)?,
                Algorithm::Lzx => return Err(NtfsError::Unsupported("a file compressed with LZX (compact /exe:lzx)".into())),
            }
        };
        let chunk_start = index * chunk;
        let take_from = offset.saturating_sub(chunk_start) as usize;
        let take_to = ((end - chunk_start) as usize).min(plain);
        out.extend_from_slice(&decoded[take_from..take_to]);
        index += 1;
    }
    Ok(out)
}

/// Decompress LZ77+Huffman ([MS-XCA] 2.2.4) into exactly `size` bytes.
pub fn xpress_huffman(input: &[u8], size: usize) -> Result<Vec<u8>, NtfsError> {
    let bad = || corrupt("bad XPRESS Huffman data");
    let mut out: Vec<u8> = Vec::with_capacity(size);
    let mut pos = 0usize;
    let word = |at: usize| -> u32 { input.get(at..at + 2).map_or(0, |b| u32::from(u16::from_le_bytes([b[0], b[1]]))) };
    while out.len() < size {
        // A block: the code lengths of its 512 symbols, then up to 64 KiB.
        let table = input.get(pos..pos + 256).ok_or_else(bad)?;
        let mut lengths = [0u8; 512];
        for (i, byte) in table.iter().enumerate() {
            lengths[2 * i] = byte & 0x0F;
            lengths[2 * i + 1] = byte >> 4;
        }
        let decode = decoding_table(&lengths).ok_or_else(bad)?;
        pos += 256;
        let mut bits: u32 = (word(pos) << 16) | word(pos + 2);
        pos += 4;
        let mut extra: i32 = 16;
        let block_end = (out.len() + 65536).min(size);
        // Take `count` bits (at most 16), reading the next word when needed.
        let take = |bits: &mut u32, extra: &mut i32, pos: &mut usize, count: u32| -> u32 {
            if count == 0 {
                return 0;
            }
            let value = *bits >> (32 - count);
            *bits <<= count;
            *extra -= count as i32;
            if *extra < 0 {
                *bits |= word(*pos) << (-*extra) as u32;
                *pos += 2;
                *extra += 16;
            }
            value
        };
        while out.len() < block_end {
            let symbol = decode[(bits >> 17) as usize] as usize;
            let length = u32::from(lengths[symbol]);
            take(&mut bits, &mut extra, &mut pos, length);
            if symbol < 256 {
                out.push(symbol as u8);
                continue;
            }
            let symbol = symbol - 256;
            let mut match_length = symbol & 15;
            let offset_bits = (symbol >> 4) as u32;
            if match_length == 15 {
                match_length = usize::from(*input.get(pos).ok_or_else(bad)?);
                pos += 1;
                if match_length == 255 {
                    match_length = word(pos) as usize;
                    if pos + 2 > input.len() || match_length < 15 {
                        return Err(bad());
                    }
                    pos += 2;
                    match_length -= 15;
                }
                match_length += 15;
            }
            match_length += 3;
            let offset = (take(&mut bits, &mut extra, &mut pos, offset_bits) as usize) + (1 << offset_bits);
            if offset > out.len() {
                return Err(bad());
            }
            for _ in 0..match_length.min(size - out.len()) {
                out.push(out[out.len() - offset]);
            }
        }
    }
    Ok(out)
}

/// The symbol for each 15-bit prefix of the canonical Huffman code with
/// these lengths; None when they cannot make one.
fn decoding_table(lengths: &[u8; 512]) -> Option<Vec<u16>> {
    let mut table = vec![0u16; 1 << 15];
    let mut code = 0usize;
    for length in 1..=15u32 {
        for (symbol, _) in lengths.iter().enumerate().filter(|(_, &l)| u32::from(l) == length) {
            let span = 1usize << (15 - length);
            let at = code.checked_mul(span)?;
            table.get_mut(at..at + span)?.fill(symbol as u16);
            code += 1;
        }
        code <<= 1;
    }
    // More codes than there is room for: corrupt. (Fewer is allowed: a
    // prefix no code has is never in good data.)
    (code <= 1 << 16).then_some(table)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// What the encoder below writes: literals and (length, offset) matches.
    enum Token {
        Literal(u8),
        Match(usize, usize),
    }

    /// A minimal LZ77+Huffman encoder for the tests: every symbol has a
    /// 9-bit code (a complete code: symbol s is code s), words and the
    /// extra length bytes placed in the order the decoder reads them.
    fn encode(tokens: &[Token]) -> Vec<u8> {
        enum Item {
            Word(usize),
            Byte(u8),
        }
        let mut bits: Vec<bool> = Vec::new();
        let mut items = vec![Item::Word(0), Item::Word(1)];
        let mut fetched = 0usize;
        let mut put = |bits: &mut Vec<bool>, items: &mut Vec<Item>, value: usize, count: usize| {
            for i in (0..count).rev() {
                bits.push(value >> i & 1 != 0);
            }
            if count > 0 && bits.len() > 16 * (fetched + 1) {
                items.push(Item::Word(2 + fetched));
                fetched += 1;
            }
        };
        for token in tokens {
            match *token {
                Token::Literal(byte) => put(&mut bits, &mut items, byte as usize, 9),
                Token::Match(length, offset) => {
                    let offset_bits = usize::BITS as usize - 1 - offset.leading_zeros() as usize;
                    let l = length - 3;
                    put(&mut bits, &mut items, 256 + (offset_bits << 4) + l.min(15), 9);
                    if l >= 15 {
                        if l - 15 < 255 {
                            items.push(Item::Byte((l - 15) as u8));
                        } else {
                            items.push(Item::Byte(255));
                            items.push(Item::Byte(l as u8));
                            items.push(Item::Byte((l >> 8) as u8));
                        }
                    }
                    put(&mut bits, &mut items, offset - (1 << offset_bits), offset_bits);
                }
            }
        }
        let mut out = vec![0x99u8; 256];
        for item in items {
            match item {
                Item::Byte(b) => out.push(b),
                Item::Word(k) => {
                    let mut w = 0u16;
                    for i in 0..16 {
                        if bits.get(16 * k + i).copied().unwrap_or(false) {
                            w |= 0x8000 >> i;
                        }
                    }
                    out.extend(w.to_le_bytes());
                }
            }
        }
        out.extend([0, 0, 0, 0]);
        out
    }

    fn expand(tokens: &[Token]) -> Vec<u8> {
        let mut out: Vec<u8> = Vec::new();
        for token in tokens {
            match *token {
                Token::Literal(b) => out.push(b),
                Token::Match(length, offset) => {
                    for _ in 0..length {
                        out.push(out[out.len() - offset]);
                    }
                }
            }
        }
        out
    }

    #[test]
    fn xpress_huffman_literals_and_matches() {
        let mut tokens: Vec<Token> = b"OTW reads Windows' compressed files. ".iter().map(|&b| Token::Literal(b)).collect();
        // Short, long (an extra byte), very long (255 and a word) matches,
        // offsets from 1 (a run) to far back.
        tokens.push(Token::Match(10, 37));
        tokens.push(Token::Literal(b'x'));
        tokens.push(Token::Match(40, 1));
        tokens.push(Token::Match(3, 20));
        tokens.push(Token::Match(600, 47));
        tokens.push(Token::Match(18, 690));
        for b in 0..=255u8 {
            tokens.push(Token::Literal(b));
        }
        let plain = expand(&tokens);
        let packed = encode(&tokens);
        assert_eq!(xpress_huffman(&packed, plain.len()).unwrap(), plain);
        // Asked for less, it stops there.
        assert_eq!(xpress_huffman(&packed, 20).unwrap(), plain[..20]);
    }

    #[test]
    fn xpress_huffman_rejects_bad_data() {
        let tokens = [Token::Literal(b'a'), Token::Match(5, 2)];
        assert!(xpress_huffman(&encode(&tokens), 6).is_err(), "a match before the start");
        let mut lengths = encode(&[Token::Literal(b'a')]);
        lengths[0] = 0x11;
        assert!(xpress_huffman(&lengths, 1).is_err(), "more codes than room");
        assert!(xpress_huffman(&[0x99; 100], 1).is_err(), "cut short");
    }

    /// A WofCompressedData stream for `plain` in chunks of `chunk`: those
    /// that do not shrink stored as they are.
    fn stream(plain: &[u8], chunk: usize) -> Vec<u8> {
        let mut chunks: Vec<Vec<u8>> = Vec::new();
        for part in plain.chunks(chunk) {
            let tokens: Vec<Token> = if part.iter().all(|&b| b == part[0]) && part.len() > 4 {
                vec![Token::Literal(part[0]), Token::Match(part.len() - 1, 1)]
            } else {
                part.iter().map(|&b| Token::Literal(b)).collect()
            };
            let packed = encode(&tokens);
            chunks.push(if packed.len() < part.len() { packed } else { part.to_vec() });
        }
        let mut table = Vec::new();
        let mut at = 0u32;
        for c in &chunks[..chunks.len() - 1] {
            at += c.len() as u32;
            table.extend(at.to_le_bytes());
        }
        table.extend(chunks.concat());
        table
    }

    #[test]
    fn chunks_are_found_through_the_table_and_read_in_part() {
        // Two compressible chunks around one stored as it is, and a short
        // last one.
        let mut plain = vec![7u8; 4096];
        plain.extend((0..4096).map(|i| (i * 31 % 251) as u8));
        plain.extend(vec![0u8; 4096]);
        plain.extend(b"end of the file");
        let data = stream(&plain, 4096);
        assert!(data.len() < plain.len());
        let size = plain.len() as u64;
        let xpress = Algorithm::Xpress(4096);
        assert_eq!(read(&data, size, xpress, 0, plain.len()).unwrap(), plain);
        assert_eq!(read(&data, size, xpress, 4000, 5000).unwrap(), plain[4000..9000]);
        assert_eq!(read(&data, size, xpress, size - 3, 3).unwrap(), b"ile");
        assert!(read(&data, size, xpress, size - 3, 4).is_err());
        assert!(read(&data[..10], size, xpress, 0, 10).is_err(), "the chunks are missing");
        assert!(matches!(read(&data, size, Algorithm::Lzx, 0, 10), Err(NtfsError::Unsupported(_))));
    }

    #[test]
    fn a_damaged_chunk_table_is_an_error_not_an_overflow() {
        // A file over 4 GiB has 8-byte entries; one at u64::MAX points
        // past anything the stream could hold.
        let size = 0x1_0000_1000u64;
        let chunks = size.div_ceil(4096);
        let mut data = vec![0u8; ((chunks - 1) * 8) as usize + 16];
        data[..8].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(read(&data, size, Algorithm::Xpress(4096), 4096, 10).is_err());
    }

    #[test]
    fn reparse_points_name_the_algorithm() {
        let point = |provider: u32, algorithm: u32| {
            let mut data = Vec::new();
            for w in [IO_REPARSE_TAG_WOF, 16, 1, provider, 1, algorithm] {
                data.extend(w.to_le_bytes());
            }
            data
        };
        // As Windows 11 writes them (notepad.exe: XPRESS 8K).
        assert_eq!(algorithm(&point(2, 2)).unwrap(), Algorithm::Xpress(8192));
        assert_eq!(algorithm(&point(2, 0)).unwrap().chunk_size(), 4096);
        assert_eq!(algorithm(&point(2, 3)).unwrap().chunk_size(), 16384);
        assert_eq!(algorithm(&point(2, 1)).unwrap(), Algorithm::Lzx);
        assert!(matches!(algorithm(&point(1, 0)), Err(NtfsError::Unsupported(_))), "WIMBoot");
        assert!(algorithm(&point(2, 9)).is_err());
        assert!(algorithm(&point(2, 0)[..12]).is_err());
    }
}
