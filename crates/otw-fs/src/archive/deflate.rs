//! Deflate: compress data into a raw deflate stream (RFC 1951).
//!
//! LZ77 over a 32 KiB window, with hash chains and lazy matching (the
//! parameters zlib's levels use), then Huffman coding: each block is sent
//! with codes made for it (dynamic), the fixed codes, or stored, whichever
//! is smallest. Data goes in a piece at a time ([`Deflater::write`]) and
//! compressed bytes come out as blocks are finished, so a large file never
//! needs to be in memory at once.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BinaryHeap;

use super::inflate::{reverse, CODE_ORDER, DIST_BASE, DIST_EXTRA, LENGTH_BASE, LENGTH_EXTRA};

const WINDOW: usize = 32 * 1024;
const WMASK: usize = WINDOW - 1;
const HASH_BITS: u32 = 15;
const HASH_SIZE: usize = 1 << HASH_BITS;
const MIN_MATCH: usize = 3;
const MAX_MATCH: usize = 258;
/// Bytes kept ahead of the position LZ77 works at, so a match can be as
/// long as the format allows (unless the data ends).
const LOOKAHEAD: usize = MAX_MATCH + MIN_MATCH + 1;
/// Symbols in a block before it is sent.
const BLOCK_SYMBOLS: usize = 16 * 1024;
/// Bytes in a block at most (long matches cover many with few symbols).
const BLOCK_BYTES: usize = 1024 * 1024;
/// A match of the minimum length this far back costs more than it saves.
const TOO_FAR: usize = 4096;

/// The default level (zlib's): a good balance of time and size.
pub const DEFAULT_LEVEL: u32 = 6;

/// Bits written least significant first.
#[derive(Default)]
pub struct BitWriter {
    out: Vec<u8>,
    buffer: u64,
    count: u32,
}

impl BitWriter {
    /// Write the low `n` bits of `value` (n <= 32).
    pub fn bits(&mut self, value: u32, n: u32) {
        self.buffer |= (value as u64 & ((1u64 << n) - 1)) << self.count;
        self.count += n;
        while self.count >= 8 {
            self.out.push(self.buffer as u8);
            self.buffer >>= 8;
            self.count -= 8;
        }
    }

    /// Whole bytes, at a byte boundary.
    pub fn bytes(&mut self, data: &[u8]) {
        debug_assert_eq!(self.count, 0);
        self.out.extend_from_slice(data);
    }

    /// Pad to a byte boundary with zero bits.
    pub fn align(&mut self) {
        if self.count > 0 {
            self.bits(0, 8 - self.count);
        }
    }

    /// Hand over the whole bytes written so far.
    pub fn drain_into(&mut self, out: &mut Vec<u8>) {
        out.append(&mut self.out);
    }

    /// All bytes, padded.
    pub fn finish(mut self) -> Vec<u8> {
        self.align();
        self.out
    }
}

/// A Huffman code: (code bits reversed for sending, length) by symbol.
type Codes = Vec<(u16, u8)>;

/// Canonical codes for code lengths, reversed for least-significant-first
/// sending.
fn codes_for(lengths: &[u8]) -> Codes {
    let mut counts = [0u16; 16];
    for &length in lengths {
        counts[length as usize] += 1;
    }
    counts[0] = 0;
    let mut next = [0u32; 16];
    let mut code = 0u32;
    for length in 1..16 {
        code = (code + counts[length - 1] as u32) << 1;
        next[length] = code;
    }
    lengths
        .iter()
        .map(|&length| {
            if length == 0 {
                return (0, 0);
            }
            let code = next[length as usize];
            next[length as usize] += 1;
            (reverse(code, length as u32) as u16, length)
        })
        .collect()
}

/// The fixed literal/length and distance codes (reversed for sending).
pub fn fixed_codes() -> (Codes, Codes) {
    let mut lengths = [0u8; 288];
    lengths[..144].fill(8);
    lengths[144..256].fill(9);
    lengths[256..280].fill(7);
    lengths[280..].fill(8);
    (codes_for(&lengths), codes_for(&[5u8; 30]))
}

/// Code lengths for symbol frequencies, none longer than `limit`: a
/// Huffman tree, with the frequencies flattened until it is shallow
/// enough. A lone symbol gets a partner so the code is complete.
pub(super) fn code_lengths(frequencies: &[u32], limit: u8) -> Vec<u8> {
    let mut lengths = vec![0u8; frequencies.len()];
    let used: Vec<usize> = (0..frequencies.len()).filter(|&s| frequencies[s] > 0).collect();
    match used.len() {
        0 => return lengths,
        1 => {
            lengths[used[0]] = 1;
            lengths[if used[0] == 0 { 1 } else { 0 }] = 1;
            return lengths;
        }
        _ => {}
    }
    let mut weights: Vec<u64> = used.iter().map(|&s| frequencies[s] as u64).collect();
    loop {
        // Nodes: the leaves, then the joined ones; parents by index.
        let leaves = weights.len();
        let mut parent = vec![usize::MAX; leaves * 2 - 1];
        let mut heap: BinaryHeap<core::cmp::Reverse<(u64, usize)>> = weights.iter().enumerate().map(|(i, &w)| core::cmp::Reverse((w, i))).collect();
        let mut next = leaves;
        while heap.len() > 1 {
            let core::cmp::Reverse((wa, a)) = heap.pop().expect("two nodes");
            let core::cmp::Reverse((wb, b)) = heap.pop().expect("two nodes");
            parent[a] = next;
            parent[b] = next;
            heap.push(core::cmp::Reverse((wa + wb, next)));
            next += 1;
        }
        // Depths from the root (the last node) down: parents come after
        // their children.
        let mut depth = vec![0u8; next];
        for node in (0..next - 1).rev() {
            depth[node] = depth[parent[node]].saturating_add(1);
        }
        if depth[..leaves].iter().all(|&d| d <= limit) {
            for (i, &symbol) in used.iter().enumerate() {
                lengths[symbol] = depth[i];
            }
            return lengths;
        }
        for weight in &mut weights {
            *weight = (*weight >> 1).max(1);
        }
    }
}

/// The length code (0-28) for a match length.
fn length_code(length: usize) -> usize {
    LENGTH_BASE.partition_point(|&base| base as usize <= length) - 1
}

/// The distance code (0-29) for a distance.
fn distance_code(distance: usize) -> usize {
    DIST_BASE.partition_point(|&base| base as usize <= distance) - 1
}

/// A literal (below 256) or a match: 1 << 31 | length << 16 | distance.
type Symbol = u32;
const MATCH: u32 = 1 << 31;

/// Search effort: (good, lazy, nice, chain) as zlib's levels have them.
fn parameters(level: u32) -> (usize, usize, usize, usize) {
    match level {
        0 => (0, 0, 0, 0),
        1 => (4, 4, 8, 4),
        2 => (4, 5, 16, 8),
        3 => (4, 6, 32, 32),
        4 => (4, 4, 16, 16),
        5 => (8, 16, 32, 32),
        6 => (8, 16, 128, 128),
        7 => (8, 32, 128, 256),
        8 => (32, 128, 258, 1024),
        _ => (32, 258, 258, 4096),
    }
}

/// A deflate compressor.
pub struct Deflater {
    good: usize,
    lazy: usize,
    nice: usize,
    chain: usize,
    /// The window behind and the data not yet compressed.
    buffer: Vec<u8>,
    /// Where LZ77 is in `buffer`.
    at: usize,
    /// Where the block being gathered starts in `buffer` (its bytes, if it
    /// is better stored).
    block_start: usize,
    /// Latest position + 1 of each hash (0: none), in `buffer`.
    head: Vec<u32>,
    /// Earlier position + 1 with the same hash, by position in the window.
    prev: Vec<u32>,
    symbols: Vec<Symbol>,
    /// A match found at the position before `at`, waiting to see whether
    /// one at `at` is longer (lazy matching).
    pending: bool,
    prev_length: usize,
    prev_distance: usize,
    writer: BitWriter,
    finished: bool,
}

impl Deflater {
    pub fn new(level: u32) -> Self {
        let (good, lazy, nice, chain) = parameters(level);
        Self {
            good,
            lazy,
            nice,
            chain,
            buffer: Vec::new(),
            at: 0,
            block_start: 0,
            head: vec![0; HASH_SIZE],
            prev: vec![0; WINDOW],
            symbols: Vec::with_capacity(BLOCK_SYMBOLS + 2),
            pending: false,
            prev_length: 0,
            prev_distance: 0,
            writer: BitWriter::default(),
            finished: false,
        }
    }

    /// Compress `data`; the bytes ready so far are added to `out`.
    pub fn write(&mut self, data: &[u8], out: &mut Vec<u8>) {
        debug_assert!(!self.finished);
        // In pieces, so the buffer stays a few hundred KiB.
        for piece in data.chunks(128 * 1024) {
            self.buffer.extend_from_slice(piece);
            if self.buffer.len() - self.at > LOOKAHEAD {
                self.compress(LOOKAHEAD, out);
            }
        }
    }

    /// Compress what is left and end the stream.
    pub fn finish(&mut self, out: &mut Vec<u8>) {
        if self.finished {
            return;
        }
        self.compress(0, out);
        if self.pending {
            let byte = self.buffer[self.at - 1];
            self.symbols.push(byte as u32);
            self.pending = false;
        }
        self.block(true);
        self.writer.align();
        self.writer.drain_into(out);
        self.finished = true;
    }

    fn hash(&self, at: usize) -> usize {
        let b = &self.buffer[at..at + 3];
        let value = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        (value.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
    }

    fn insert(&mut self, at: usize) {
        if at + MIN_MATCH > self.buffer.len() {
            return;
        }
        let hash = self.hash(at);
        self.prev[at & WMASK] = self.head[hash];
        self.head[hash] = at as u32 + 1;
    }

    /// The longest earlier match for the data at `at` (length, distance),
    /// if longer than `better_than`.
    fn longest(&self, at: usize, better_than: usize) -> (usize, usize) {
        let available = (self.buffer.len() - at).min(MAX_MATCH);
        if available < MIN_MATCH || self.chain == 0 {
            return (0, 0);
        }
        let mut chain = if better_than >= self.good { self.chain / 4 } else { self.chain };
        let (mut best, mut best_distance) = (better_than.max(MIN_MATCH - 1), 0);
        let mut candidate = self.prev[at & WMASK];
        let data = &self.buffer;
        let here = &data[at..at + available];
        while candidate != 0 && chain > 0 {
            let from = candidate as usize - 1;
            let distance = at - from;
            if distance > WINDOW || distance == 0 {
                break;
            }
            if data[from + best.min(available - 1)] == here[best.min(available - 1)] && data[from] == here[0] {
                let length = here.iter().zip(&data[from..]).take_while(|(a, b)| a == b).count();
                if length > best {
                    best = length;
                    best_distance = distance;
                    if length >= self.nice.min(available) {
                        break;
                    }
                }
            }
            let next = self.prev[from & WMASK];
            // The chain only goes back; a newer entry means it wrapped.
            if next as usize >= candidate as usize {
                break;
            }
            candidate = next;
            chain -= 1;
        }
        if best_distance == 0 { (0, 0) } else { (best, best_distance) }
    }

    /// LZ77 up to `keep` bytes before the buffer's end, sending blocks as
    /// they fill (the buffer slides meanwhile).
    fn compress(&mut self, keep: usize, out: &mut Vec<u8>) {
        while self.at + keep < self.buffer.len() {
            let i = self.at;
            self.insert(i);
            let (mut length, mut distance) = if self.chain > 0 && self.prev_length < self.lazy.max(1) {
                self.longest(i, if self.pending { self.prev_length } else { 0 })
            } else {
                (0, 0)
            };
            if length == MIN_MATCH && distance > TOO_FAR {
                length = 0;
                distance = 0;
            }
            if self.pending && self.prev_length >= MIN_MATCH && length <= self.prev_length {
                // The match from the byte before is the better one.
                self.symbols.push(MATCH | (self.prev_length as u32) << 16 | self.prev_distance as u32);
                let after = i - 1 + self.prev_length;
                for j in i + 1..after {
                    self.insert(j);
                }
                self.at = after;
                self.pending = false;
                self.prev_length = 0;
            } else {
                if self.pending {
                    let byte = self.buffer[i - 1];
                    self.symbols.push(byte as u32);
                }
                if self.chain == 0 {
                    // Level 0: everything literal.
                    self.symbols.push(self.buffer[i] as u32);
                    self.pending = false;
                } else {
                    self.pending = true;
                    self.prev_length = length;
                    self.prev_distance = distance;
                }
                self.at = i + 1;
            }
            if self.symbols.len() >= BLOCK_SYMBOLS || self.at - self.block_start >= BLOCK_BYTES {
                self.block(false);
                self.writer.drain_into(out);
                self.slide();
            }
        }
    }

    /// Drop the buffer's bytes no match can reach any more (a multiple of
    /// the window, so each position keeps its slot in `prev`).
    fn slide(&mut self) {
        let keep_from = self.block_start.min(self.at.saturating_sub(WINDOW + 1)) / WINDOW * WINDOW;
        if keep_from < 4 * WINDOW {
            return;
        }
        self.buffer.drain(..keep_from);
        self.at -= keep_from;
        self.block_start -= keep_from;
        let shift = keep_from as u32;
        for entry in self.head.iter_mut().chain(self.prev.iter_mut()) {
            *entry = entry.saturating_sub(shift);
        }
    }

    /// Send the symbols gathered as one block.
    fn block(&mut self, last: bool) {
        // The bytes the block covers: up to the pending literal.
        let raw_end = self.at - usize::from(self.pending);
        let raw = self.block_start..raw_end;
        let symbols = std::mem::take(&mut self.symbols);
        let mut literal_freq = [0u32; 286];
        let mut distance_freq = [0u32; 30];
        for &symbol in &symbols {
            if symbol & MATCH == 0 {
                literal_freq[symbol as usize] += 1;
            } else {
                literal_freq[257 + length_code((symbol >> 16 & 0x1FF) as usize)] += 1;
                distance_freq[distance_code((symbol & 0xFFFF) as usize)] += 1;
            }
        }
        literal_freq[256] = 1;
        let extra_bits: u64 = symbols
            .iter()
            .filter(|&&s| s & MATCH != 0)
            .map(|&s| LENGTH_EXTRA[length_code((s >> 16 & 0x1FF) as usize)] as u64 + DIST_EXTRA[distance_code((s & 0xFFFF) as usize)] as u64)
            .sum();
        let cost = |lengths_lit: &[u8], lengths_dist: &[u8]| -> u64 {
            literal_freq.iter().zip(lengths_lit).map(|(&f, &l)| f as u64 * l as u64).sum::<u64>()
                + distance_freq.iter().zip(lengths_dist).map(|(&f, &l)| f as u64 * l as u64).sum::<u64>()
                + extra_bits
        };
        // Dynamic codes.
        let literal_lengths = code_lengths(&literal_freq, 15);
        let mut distance_lengths = code_lengths(&distance_freq, 15);
        if distance_lengths.iter().all(|&l| l == 0) {
            // At least one distance code (some decoders insist).
            distance_lengths[0] = 1;
            distance_lengths[1] = 1;
        }
        let literal_count = 257 + literal_lengths[257..].iter().rposition(|&l| l != 0).map_or(0, |p| p + 1);
        let distance_count = (distance_lengths.iter().rposition(|&l| l != 0).map_or(0, |p| p + 1)).max(1);
        let mut all = literal_lengths[..literal_count].to_vec();
        all.extend_from_slice(&distance_lengths[..distance_count]);
        let runs = run_lengths(&all);
        let mut code_freq = [0u32; 19];
        for &(symbol, _) in &runs {
            code_freq[symbol as usize] += 1;
        }
        let code_code_lengths = code_lengths(&code_freq, 7);
        let code_count = (4..=19).rev().find(|&n| code_code_lengths[CODE_ORDER[n - 1]] != 0).unwrap_or(4).max(4);
        let header_bits = 5 + 5 + 4 + 3 * code_count as u64
            + runs
                .iter()
                .map(|&(symbol, _)| code_code_lengths[symbol as usize] as u64 + [2, 3, 7].get((symbol as usize).wrapping_sub(16)).copied().unwrap_or(0))
                .sum::<u64>();
        let dynamic = 3 + header_bits + cost(&literal_lengths, &distance_lengths);
        let mut fixed_lit = [8u8; 286];
        fixed_lit[144..256].fill(9);
        fixed_lit[256..280].fill(7);
        let fixed = 3 + cost(&fixed_lit, &[5u8; 30]);
        let raw_len = raw.len() as u64;
        let stored = (raw_len + 5 * raw_len.div_ceil(65535).max(1)) * 8 + 7;
        if stored < dynamic.min(fixed) {
            let data = &self.buffer[raw];
            let mut chunks: Vec<&[u8]> = data.chunks(65535).collect();
            if chunks.is_empty() {
                chunks.push(&[]);
            }
            let count = chunks.len();
            for (index, chunk) in chunks.into_iter().enumerate() {
                self.writer.bits(u32::from(last && index + 1 == count), 1);
                self.writer.bits(0, 2);
                self.writer.align();
                let length = chunk.len() as u32;
                self.writer.bits(length, 16);
                self.writer.bits(!length & 0xFFFF, 16);
                self.writer.bytes(chunk);
            }
        } else if fixed <= dynamic {
            self.writer.bits(u32::from(last), 1);
            self.writer.bits(1, 2);
            let (literal, distance) = fixed_codes();
            self.send(&symbols, &literal, &distance);
        } else {
            self.writer.bits(u32::from(last), 1);
            self.writer.bits(2, 2);
            self.writer.bits((literal_count - 257) as u32, 5);
            self.writer.bits((distance_count - 1) as u32, 5);
            self.writer.bits((code_count - 4) as u32, 4);
            for &index in CODE_ORDER.iter().take(code_count) {
                self.writer.bits(code_code_lengths[index] as u32, 3);
            }
            let code_codes = codes_for(&code_code_lengths);
            for &(symbol, extra) in &runs {
                let (code, length) = code_codes[symbol as usize];
                self.writer.bits(code as u32, length as u32);
                match symbol {
                    16 => self.writer.bits(extra as u32, 2),
                    17 => self.writer.bits(extra as u32, 3),
                    18 => self.writer.bits(extra as u32, 7),
                    _ => {}
                }
            }
            self.send(&symbols, &codes_for(&literal_lengths), &codes_for(&distance_lengths));
        }
        self.block_start = raw_end;
        let mut symbols = symbols;
        symbols.clear();
        self.symbols = symbols;
    }

    fn send(&mut self, symbols: &[Symbol], literal: &Codes, distance: &Codes) {
        for &symbol in symbols {
            if symbol & MATCH == 0 {
                let (code, length) = literal[symbol as usize];
                self.writer.bits(code as u32, length as u32);
                continue;
            }
            let match_length = (symbol >> 16 & 0x1FF) as usize;
            let match_distance = (symbol & 0xFFFF) as usize;
            let lc = length_code(match_length);
            let (code, length) = literal[257 + lc];
            self.writer.bits(code as u32, length as u32);
            self.writer.bits((match_length - LENGTH_BASE[lc] as usize) as u32, LENGTH_EXTRA[lc] as u32);
            let dc = distance_code(match_distance);
            let (code, length) = distance[dc];
            self.writer.bits(code as u32, length as u32);
            self.writer.bits((match_distance - DIST_BASE[dc] as usize) as u32, DIST_EXTRA[dc] as u32);
        }
        let (code, length) = literal[256];
        self.writer.bits(code as u32, length as u32);
    }
}

/// Code lengths as the code-length alphabet sends them: (symbol, extra
/// bits' value), with runs as 16 (repeat the last 3-6 times), 17 (3-10
/// zeros) and 18 (11-138 zeros).
fn run_lengths(lengths: &[u8]) -> Vec<(u8, u8)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lengths.len() {
        let value = lengths[i];
        let mut run = 1;
        while i + run < lengths.len() && lengths[i + run] == value {
            run += 1;
        }
        i += run;
        if value == 0 {
            while run >= 11 {
                let n = run.min(138);
                out.push((18, (n - 11) as u8));
                run -= n;
            }
            if run >= 3 {
                out.push((17, (run - 3) as u8));
                run = 0;
            }
            for _ in 0..run {
                out.push((0, 0));
            }
        } else {
            out.push((value, 0));
            run -= 1;
            while run >= 3 {
                let n = run.min(6);
                out.push((16, (n - 3) as u8));
                run -= n;
            }
            for _ in 0..run {
                out.push((value, 0));
            }
        }
    }
    out
}

/// Compress all of `data` at `level` (0-9).
pub fn deflate(data: &[u8], level: u32) -> Vec<u8> {
    let mut deflater = Deflater::new(level);
    let mut out = Vec::new();
    deflater.write(data, &mut out);
    deflater.finish(&mut out);
    out
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::archive::inflate::inflate;

    /// A small pseudo-random generator (xorshift), for repeatable data.
    fn noise(n: usize, seed: u64) -> Vec<u8> {
        let mut x = seed | 1;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect()
    }

    fn round_trip(data: &[u8], level: u32) -> usize {
        let packed = deflate(data, level);
        assert_eq!(inflate(&packed).unwrap(), data, "level {level}, {} bytes", data.len());
        packed.len()
    }

    #[test]
    fn empty_and_one_byte() {
        for level in [0, 1, 6, 9] {
            assert!(round_trip(b"", level) <= 5);
            round_trip(b"x", level);
            round_trip(b"xy", level);
            round_trip(b"xyz", level);
        }
    }

    #[test]
    fn random_data_is_stored_not_grown_much() {
        let data = noise(200_000, 7);
        let size = round_trip(&data, 6);
        assert!(size <= data.len() + data.len() / 1000 + 64, "{size}");
    }

    #[test]
    fn repetitive_data_shrinks_a_lot() {
        let data: Vec<u8> = b"abcabcabd".iter().cycle().take(300_000).copied().collect();
        let size = round_trip(&data, 6);
        assert!(size < 2_000, "{size}");
        let zeros = vec![0u8; 1_000_000];
        assert!(round_trip(&zeros, 6) < 3_000);
    }

    #[test]
    fn text_compresses_like_zlib_does() {
        // English-like text: words from a small vocabulary.
        let words = ["the", "window", "open", "system", "file", "zip", "folder", "explorer", "compress", "data", "and", "of", "a", "to"];
        let mut text = String::new();
        let mut x = 12345u32;
        while text.len() < 500_000 {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
            text.push_str(words[(x >> 16) as usize % words.len()]);
            text.push(if x % 11 == 0 { '\n' } else { ' ' });
        }
        let level6 = round_trip(text.as_bytes(), 6);
        // Dynamic Huffman codes beat 8 bits a character by far.
        assert!(level6 < text.len() / 3, "{level6} of {}", text.len());
        let level1 = round_trip(text.as_bytes(), 1);
        let level9 = round_trip(text.as_bytes(), 9);
        assert!(level9 <= level6 && level6 <= level1 + level1 / 10, "{level1} {level6} {level9}");
    }

    #[test]
    fn mixed_data_in_uneven_pieces() {
        let mut data = noise(70_000, 3);
        data.extend(b"hello world ".iter().cycle().take(90_000));
        data.extend(noise(40_000, 9));
        data.extend((0..200_000u32).map(|i| (i / 300) as u8));
        let mut deflater = Deflater::new(6);
        let mut packed = Vec::new();
        let mut at = 0;
        let mut step = 1;
        while at < data.len() {
            let end = (at + step).min(data.len());
            deflater.write(&data[at..end], &mut packed);
            at = end;
            step = step * 3 + 1;
        }
        deflater.finish(&mut packed);
        assert_eq!(inflate(&packed).unwrap(), data);
    }

    #[test]
    fn long_inputs_slide_the_window() {
        let mut data = Vec::new();
        for i in 0..40u8 {
            data.extend(noise(20_000, i as u64 + 1));
            data.extend(noise(5_000, 1));
        }
        for level in [1, 6, 9] {
            round_trip(&data, level);
        }
    }

    #[test]
    fn huffman_lengths_respect_the_limit() {
        // Fibonacci frequencies make the deepest trees.
        let mut freq = vec![0u32; 30];
        let (mut a, mut b) = (1u32, 1u32);
        for f in freq.iter_mut() {
            *f = a;
            let c = a.saturating_add(b);
            a = b;
            b = c;
        }
        let lengths = code_lengths(&freq, 7);
        assert!(lengths.iter().all(|&l| (1..=7).contains(&l)));
        // Kraft: a complete or incomplete prefix code.
        let kraft: f64 = lengths.iter().map(|&l| 1.0 / (1u64 << l) as f64).sum();
        assert!(kraft <= 1.0 + 1e-9);
        assert_eq!(code_lengths(&[0, 5, 0], 15), vec![1, 1, 0]);
    }

    #[test]
    fn run_lengths_cover_the_input() {
        let lengths = [0u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, 5, 5, 5, 5, 5, 5, 5, 3, 0, 0, 7];
        let mut back = Vec::new();
        for (symbol, extra) in run_lengths(&lengths) {
            match symbol {
                0..=15 => back.push(symbol),
                16 => {
                    let last = *back.last().unwrap();
                    back.extend(std::iter::repeat_n(last, 3 + extra as usize));
                }
                17 => back.extend(std::iter::repeat_n(0, 3 + extra as usize)),
                _ => back.extend(std::iter::repeat_n(0, 11 + extra as usize)),
            }
        }
        assert_eq!(back, lengths);
    }
}
