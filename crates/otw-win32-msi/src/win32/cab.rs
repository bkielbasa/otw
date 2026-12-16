//! Microsoft cabinet files: reading the folders and files of a cabinet set
//! and decompressing them (stored, MSZIP, Quantum and LZX). Installers extract their
//! payload through ADVPACK's `ExtractFiles` and SETUPAPI.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::archive::inflate::Inflater;

#[derive(Debug)]
pub struct CabError(pub String);

impl std::fmt::Display for CabError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn error<T>(message: impl Into<String>) -> Result<T, CabError> {
    Err(CabError(message.into()))
}

fn u16_at(data: &[u8], at: usize) -> Result<u16, CabError> {
    data.get(at..at + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .ok_or_else(|| CabError("truncated cabinet".into()))
}

fn u32_at(data: &[u8], at: usize) -> Result<u32, CabError> {
    data.get(at..at + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| CabError("truncated cabinet".into()))
}

fn cstr_at(data: &[u8], at: usize) -> Result<(String, usize), CabError> {
    let end = data[at.min(data.len())..]
        .iter()
        .position(|&b| b == 0)
        .ok_or_else(|| CabError("unterminated name".into()))?;
    Ok((data[at..at + end].iter().map(|&b| b as char).collect(), at + end + 1))
}

/// A file in a cabinet set.
#[derive(Clone, Debug)]
pub struct CabFile {
    pub name: String,
    pub size: u32,
    /// Offset in its folder's uncompressed data.
    pub offset: u32,
    /// Index into the set's folders.
    pub folder: usize,
    pub date: u16,
    pub time: u16,
    pub attributes: u16,
}

/// A data block's compressed bytes: a range of its cabinet's data, which
/// the blocks share (#482: LibreOffice's 370 MB cabinet was copied block
/// by block, then again into one stream for LZX).
#[derive(Clone)]
pub(crate) struct Bytes {
    data: Arc<Vec<u8>>,
    start: usize,
    end: usize,
}

impl Bytes {
    fn owned(data: Vec<u8>) -> Self {
        let end = data.len();
        Bytes { data: Arc::new(data), start: 0, end }
    }
}

impl core::ops::Deref for Bytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.data[self.start..self.end]
    }
}

impl AsRef<[u8]> for Bytes {
    fn as_ref(&self) -> &[u8] {
        self
    }
}

impl PartialEq<Vec<u8>> for Bytes {
    fn eq(&self, other: &Vec<u8>) -> bool {
        **self == **other
    }
}

impl std::fmt::Debug for Bytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", &**self)
    }
}

/// A folder: a compressed stream holding files back to back.
#[derive(Clone, Debug, Default)]
struct Folder {
    compression: u16,
    /// Compressed data blocks with their uncompressed sizes.
    blocks: Vec<(Bytes, u16)>,
}

/// One cabinet file, parsed.
struct Cabinet {
    folders: Vec<Folder>,
    /// (file, folder index within this cabinet or a continuation marker).
    files: Vec<(CabFile, u16)>,
    next: Option<String>,
}

fn parse(shared: &Arc<Vec<u8>>) -> Result<Cabinet, CabError> {
    let data: &[u8] = shared;
    if data.get(0..4) != Some(b"MSCF") {
        return error("not a cabinet");
    }
    let files_offset = u32_at(data, 16)? as usize;
    let folder_count = u16_at(data, 26)? as usize;
    let file_count = u16_at(data, 28)? as usize;
    let flags = u16_at(data, 30)?;
    let mut at = 36;
    let (mut folder_reserve, mut data_reserve) = (0usize, 0usize);
    if flags & 4 != 0 {
        let header_reserve = u16_at(data, at)? as usize;
        folder_reserve = data[at + 2] as usize;
        data_reserve = data[at + 3] as usize;
        at += 4 + header_reserve;
    }
    if flags & 1 != 0 {
        at = cstr_at(data, at)?.1;
        at = cstr_at(data, at)?.1;
    }
    let mut next = None;
    if flags & 2 != 0 {
        let (name, after) = cstr_at(data, at)?;
        next = Some(name);
        at = cstr_at(data, after)?.1;
    }
    let mut folders = Vec::with_capacity(folder_count);
    // The data blocks copied, in all: no more than the cabinet holds, so
    // folders that name the same blocks again and again (a corrupt or
    // hostile header) are refused, not copied gigabytes' worth (#348).
    let mut copied = 0usize;
    for _ in 0..folder_count {
        let start = u32_at(data, at)? as usize;
        let block_count = u16_at(data, at + 4)? as usize;
        let compression = u16_at(data, at + 6)?;
        at += 8 + folder_reserve;
        let mut blocks = Vec::with_capacity(block_count);
        let mut block = start;
        for _ in 0..block_count {
            let compressed = u16_at(data, block + 4)? as usize;
            let uncompressed = u16_at(data, block + 6)?;
            // CB_MAX_CHUNK: a block uncompresses to 32 KiB at most, as
            // FDI requires (FDIERROR_CORRUPT_CABINET past it).
            if uncompressed > 0x8000 {
                return Err(CabError("a data block larger than 32 KiB".into()));
            }
            copied += compressed + 8;
            if copied > data.len() {
                return Err(CabError("folders overlap".into()));
            }
            let body = block + 8 + data_reserve;
            if data.get(body..body + compressed).is_none() {
                return Err(CabError("truncated data block".into()));
            }
            blocks.push((Bytes { data: shared.clone(), start: body, end: body + compressed }, uncompressed));
            block = body + compressed;
        }
        folders.push(Folder { compression, blocks });
    }
    let mut files = Vec::with_capacity(file_count);
    let mut at = files_offset;
    for _ in 0..file_count {
        let size = u32_at(data, at)?;
        let offset = u32_at(data, at + 4)?;
        let folder = u16_at(data, at + 8)?;
        let date = u16_at(data, at + 10)?;
        let time = u16_at(data, at + 12)?;
        let attributes = u16_at(data, at + 14)?;
        let (name, after) = cstr_at(data, at + 16)?;
        at = after;
        files.push((
            CabFile { name, size, offset, folder: 0, date, time, attributes },
            folder,
        ));
    }
    Ok(Cabinet { folders, files, next })
}

/// The name of the cabinet a cabinet continues into, if it does.
pub fn next_volume(data: &[u8]) -> Option<String> {
    parse(&Arc::new(data.to_vec())).ok()?.next
}

/// A cabinet and the ones it continues into, as one set of folders and
/// files.
#[derive(Debug)]
pub struct CabSet {
    folders: Vec<Folder>,
    pub files: Vec<CabFile>,
}

/// Find a file in `dir` by name, ignoring case.
fn find_in(dir: &Path, name: &str) -> Option<PathBuf> {
    let direct = dir.join(name);
    if direct.is_file() {
        return Some(direct);
    }
    std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|path| {
        path.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name))
    })
}

impl CabSet {
    /// Open a cabinet and follow its continuations in the same directory.
    pub fn open(path: &Path) -> Result<Self, CabError> {
        let data = std::fs::read(path).map_err(|e| CabError(e.to_string()))?;
        let dir = path.parent().unwrap_or(Path::new("."));
        Self::read(&data, |next| {
            let next_path = find_in(dir, next).ok_or_else(|| CabError(format!("missing volume {next}")))?;
            std::fs::read(&next_path).map_err(|e| CabError(e.to_string()))
        })
    }

    /// A cabinet in memory, with the continuations `volume` gives by name.
    pub fn read(data: &[u8], volume: impl FnMut(&str) -> Result<Vec<u8>, CabError>) -> Result<Self, CabError> {
        Self::read_owned(data.to_vec(), volume)
    }

    /// A cabinet's data, kept (its blocks are ranges of it, not copies),
    /// with the continuations `volume` gives by name.
    pub fn read_owned(data: Vec<u8>, mut volume: impl FnMut(&str) -> Result<Vec<u8>, CabError>) -> Result<Self, CabError> {
        let mut set = CabSet { folders: Vec::new(), files: Vec::new() };
        let mut cabinet = parse(&Arc::new(data))?;
        let mut volumes = 0;
        // The files already listed (a file split across cabinets is named
        // in both), by name and folder: 6000 of LibreOffice's were each
        // compared with all before them.
        let mut listed = std::collections::HashSet::new();
        // Whether the previous cabinet's last folder goes on in this one.
        let mut continued = false;
        loop {
            let base = set.folders.len();
            let merged = continued && base > 0 && !cabinet.folders.is_empty();
            // Global index of each local folder.
            let global = |local: usize| if merged { base - 1 + local } else { base + local };
            let mut folders = cabinet.folders.into_iter();
            if merged {
                let first = folders.next().expect("checked");
                let last = set.folders.last_mut().expect("a previous folder");
                let mut blocks = first.blocks.into_iter();
                // A block split across cabinets has no uncompressed size in
                // its first part.
                if matches!(last.blocks.last(), Some((_, 0))) {
                    if let Some((head, size)) = blocks.next() {
                        let (tail, _) = last.blocks.pop().expect("checked");
                        last.blocks.push((Bytes::owned([&*tail, &*head].concat()), size));
                    }
                }
                last.blocks.extend(blocks);
            }
            set.folders.extend(folders);
            let last_folder = set.folders.len().saturating_sub(1);
            continued = false;
            for (mut file, folder) in cabinet.files {
                file.folder = match folder {
                    0xFFFD => global(0),
                    0xFFFE => {
                        continued = true;
                        last_folder
                    }
                    0xFFFF => {
                        continued = true;
                        global(0)
                    }
                    index => global(index as usize),
                };
                if listed.insert((file.name.clone(), file.folder)) {
                    set.files.push(file);
                }
            }
            let Some(next) = cabinet.next else { break };
            volumes += 1;
            if volumes > 64 {
                return error("too many volumes");
            }
            cabinet = parse(&Arc::new(volume(&next)?))?;
        }
        Ok(set)
    }

    /// The uncompressed contents of a folder.
    pub fn folder_data(&self, index: usize) -> Result<Vec<u8>, CabError> {
        let mut out = Vec::new();
        self.stream_folder(index, &mut |chunk| {
            out.extend_from_slice(chunk);
            Ok(true)
        })?;
        Ok(out)
    }

    /// A folder's uncompressed contents, a data block (32 KiB) at a time,
    /// to `sink`, which says whether to go on (false: stop there, without
    /// unpacking the rest). Only the window of its compression is kept,
    /// not the folder: LibreOffice's one folder unpacks to 1.5 GB (#482).
    pub fn stream_folder(&self, index: usize, sink: &mut dyn FnMut(&[u8]) -> Result<bool, CabError>) -> Result<(), CabError> {
        let folder = self.folders.get(index).ok_or_else(|| CabError("no such folder".into()))?;
        match folder.compression & 0x0F {
            0 => {
                for (block, _) in &folder.blocks {
                    if !sink(block)? {
                        return Ok(());
                    }
                }
            }
            1 => {
                let mut inflater = Inflater::new();
                let mut out = Vec::with_capacity(0x8000);
                for (block, size) in &folder.blocks {
                    if block.get(0..2) != Some(b"CK") {
                        return error("bad MSZIP block");
                    }
                    out.clear();
                    mszip_block(&mut inflater, &block[2..], &mut out, *size as usize)?;
                    if out.len() != *size as usize {
                        return error("MSZIP block size mismatch");
                    }
                    if !sink(&out)? {
                        return Ok(());
                    }
                }
            }
            2 => {
                // Quantum looks back into all it unpacked: the folder whole.
                let window_bits = ((folder.compression >> 8) & 0x1F) as u32;
                let mut out = Vec::new();
                super::quantum::decompress(window_bits, &folder.blocks, &mut out)?;
                sink(&out)?;
            }
            3 => {
                let window_bits = ((folder.compression >> 8) & 0x1F) as u32;
                let mut lzx = Lzx::new(window_bits)?;
                let blocks: Vec<&[u8]> = folder.blocks.iter().map(|(b, _)| &**b).collect();
                let sizes: Vec<usize> = folder.blocks.iter().map(|(_, s)| *s as usize).collect();
                lzx.decompress(&blocks, &sizes, sink)?;
            }
            other => return error(format!("unsupported compression {other}")),
        }
        Ok(())
    }

    /// Extract the files (all, or those `wanted` names, ignoring case) into
    /// `dir`. Returns the names written.
    pub fn extract(&self, dir: &Path, wanted: Option<&[String]>) -> Result<Vec<String>, CabError> {
        let mut written = Vec::new();
        let mut cache: Option<(usize, Vec<u8>)> = None;
        for file in &self.files {
            if let Some(wanted) = wanted {
                if !wanted.iter().any(|w| w.eq_ignore_ascii_case(&file.name)) {
                    continue;
                }
            }
            if cache.as_ref().map(|(i, _)| *i) != Some(file.folder) {
                cache = Some((file.folder, self.folder_data(file.folder)?));
            }
            let data = &cache.as_ref().expect("filled").1;
            let start = file.offset as usize;
            let bytes = data
                .get(start..start + file.size as usize)
                .ok_or_else(|| CabError(format!("{} is outside its folder", file.name)))?;
            // Inside `dir` only: a name cannot climb out of it (`..`) or
            // start again at the root (the folder's access was checked,
            // not each file's).
            let relative: Vec<&str> = file.name.split(['\\', '/']).filter(|c| !c.is_empty() && *c != "." && *c != ".." && !c.contains(':')).collect();
            if relative.is_empty() {
                continue;
            }
            let target = dir.join(relative.join("/"));
            if let Some(parent) = target.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            std::fs::write(&target, bytes).map_err(|e| CabError(e.to_string()))?;
            written.push(file.name.clone());
        }
        Ok(written)
    }
}

// ── Inflate (MSZIP) ────────────────────────────────────────────────────────

/// Decompress a raw deflate stream (as in ZIP files).
pub fn inflate(data: &[u8]) -> Result<Vec<u8>, CabError> {
    crate::archive::inflate::inflate(data).map_err(|e| CabError(e.0))
}

/// MSZIP: each block a deflate stream of its own, whose matches may reach
/// back into the blocks before it.
/// Unpack one MSZIP block, which the folder says is `size` bytes: no more
/// than that is unpacked (a deflate bomb in a block was unpacked whole
/// before its size was checked, #352).
fn mszip_block(inflater: &mut Inflater, block: &[u8], out: &mut Vec<u8>, size: usize) -> Result<(), CabError> {
    inflater.next_stream();
    let mut source = block;
    let start = out.len();
    loop {
        let grown = out.len() - start;
        if grown > size {
            return error("MSZIP block size mismatch");
        }
        if inflater.inflate(&mut source, out, size.saturating_add(1) - grown).map_err(|e| CabError(e.0))? {
            return Ok(());
        }
    }
}

/// A canonical Huffman code: (code, length) to symbol lookups by length.
struct Huffman {
    /// Number of codes of each length.
    counts: [u16; 17],
    /// Symbols ordered by code.
    symbols: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Self {
        let mut counts = [0u16; 17];
        for &length in lengths {
            counts[length as usize] += 1;
        }
        counts[0] = 0;
        let mut offsets = [0u16; 17];
        for length in 1..16 {
            offsets[length + 1] = offsets[length] + counts[length];
        }
        let mut symbols = vec![0u16; lengths.len()];
        for (symbol, &length) in lengths.iter().enumerate() {
            if length != 0 {
                symbols[offsets[length as usize] as usize] = symbol as u16;
                offsets[length as usize] += 1;
            }
        }
        Self { counts, symbols }
    }
}

// ── LZX ────────────────────────────────────────────────────────────────────

/// LZX's bit order: 16-bit little-endian words, most significant bit first.
/// The input is a folder's data blocks, read as one stream (they are not
/// copied into one, #482); past their end it reads zeros.
struct MsbBits<'a> {
    blocks: &'a [&'a [u8]],
    /// The block being read and the position in it.
    block: usize,
    at: usize,
    buffer: u32,
    left: u32,
}

impl<'a> MsbBits<'a> {
    fn new(blocks: &'a [&'a [u8]]) -> Self {
        MsbBits { blocks, block: 0, at: 0, buffer: 0, left: 0 }
    }

    /// The next byte of the stream, if there is one.
    fn byte(&mut self) -> Option<u8> {
        loop {
            let block = self.blocks.get(self.block)?;
            if let Some(&byte) = block.get(self.at) {
                self.at += 1;
                return Some(byte);
            }
            self.block += 1;
            self.at = 0;
        }
    }

    fn u32(&mut self) -> Result<u32, CabError> {
        let mut bytes = [0u8; 4];
        for byte in bytes.iter_mut() {
            *byte = self.byte().ok_or_else(|| CabError("LZX data ends early".into()))?;
        }
        Ok(u32::from_le_bytes(bytes))
    }

    fn ensure(&mut self, n: u32) {
        while self.left < n {
            let lo = self.byte().unwrap_or(0) as u32;
            let hi = self.byte().unwrap_or(0) as u32;
            self.buffer |= ((hi << 8) | lo) << (16 - self.left);
            self.left += 16;
        }
    }

    fn peek(&mut self, n: u32) -> u32 {
        self.ensure(n);
        if n == 0 {
            0
        } else {
            self.buffer >> (32 - n)
        }
    }

    fn remove(&mut self, n: u32) {
        self.buffer = if n >= 32 { 0 } else { self.buffer << n };
        self.left -= n;
    }

    fn bits(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        if n > 16 {
            let high = self.bits(n - 16);
            return (high << 16) | self.bits(16);
        }
        let value = self.peek(n);
        self.remove(n);
        value
    }

    fn decode(&mut self, huffman: &Huffman) -> Result<u16, CabError> {
        // Canonical codes, most significant bit first.
        self.ensure(16);
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for length in 1..17 {
            code |= ((self.buffer >> (32 - length)) & 1) as i32;
            let count = huffman.counts[length as usize] as i32;
            if code - count < first {
                self.remove(length);
                return Ok(huffman.symbols[(index + (code - first)) as usize]);
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        error("bad LZX code")
    }

    fn align16(&mut self) {
        if self.left > 0 {
            self.ensure(16);
        }
        let drop = self.left & 15;
        self.remove(drop);
    }
}

struct Lzx {
    window_bits: u32,
    main_lengths: Vec<u8>,
    length_lengths: [u8; 249],
    position_slots: usize,
}

fn position_tables() -> ([u32; 51], [u8; 51]) {
    let mut base = [0u32; 51];
    let mut extra = [0u8; 51];
    let mut j = 0u8;
    for i in (0..51).step_by(2) {
        extra[i] = j;
        if i + 1 < 51 {
            extra[i + 1] = j;
        }
        if i != 0 && j < 17 {
            j += 1;
        }
    }
    for i in 1..51 {
        base[i] = base[i - 1] + (1u32 << extra[i - 1]);
    }
    (base, extra)
}

impl Lzx {
    fn new(window_bits: u32) -> Result<Self, CabError> {
        let position_slots = match window_bits {
            15 => 30,
            16 => 32,
            17 => 34,
            18 => 36,
            19 => 38,
            20 => 42,
            21 => 50,
            _ => return error("unsupported LZX window"),
        };
        Ok(Self {
            window_bits,
            main_lengths: vec![0; 256 + position_slots * 8],
            length_lengths: [0; 249],
            position_slots,
        })
    }

    /// Read code lengths for `lengths[first..last]` through a pretree, as
    /// deltas from their previous values.
    fn read_lengths(bits: &mut MsbBits, lengths: &mut [u8], first: usize, last: usize) -> Result<(), CabError> {
        let mut pre = [0u8; 20];
        for length in pre.iter_mut() {
            *length = bits.bits(4) as u8;
        }
        let pretree = Huffman::new(&pre);
        let mut x = first;
        while x < last {
            let z = bits.decode(&pretree)?;
            match z {
                17 => {
                    let run = bits.bits(4) as usize + 4;
                    for _ in 0..run {
                        if x < last {
                            lengths[x] = 0;
                            x += 1;
                        }
                    }
                }
                18 => {
                    let run = bits.bits(5) as usize + 20;
                    for _ in 0..run {
                        if x < last {
                            lengths[x] = 0;
                            x += 1;
                        }
                    }
                }
                19 => {
                    let run = bits.bits(1) as usize + 4;
                    let z = bits.decode(&pretree)? as i32;
                    let value = ((lengths[x] as i32 - z + 17) % 17) as u8;
                    for _ in 0..run {
                        if x < last {
                            lengths[x] = value;
                            x += 1;
                        }
                    }
                }
                _ => {
                    lengths[x] = ((lengths[x] as i32 - z as i32 + 17) % 17) as u8;
                    x += 1;
                }
            }
        }
        Ok(())
    }

    /// Decompress a folder's data: `input` is its blocks' compressed bytes
    /// and `frames` their uncompressed sizes; each frame goes to `sink`,
    /// which says whether to go on.
    fn decompress(&mut self, input: &[&[u8]], frames: &[usize], sink: &mut dyn FnMut(&[u8]) -> Result<bool, CabError>) -> Result<(), CabError> {
        let (position_base, extra_bits) = position_tables();
        let window_size = 1usize << self.window_bits;
        let mut window = vec![0u8; window_size];
        let mut window_pos = 0usize;
        let mut bits = MsbBits::new(input);
        let (mut r0, mut r1, mut r2) = (1u32, 1u32, 1u32);
        let mut block_type = 0u32;
        let mut block_remaining = 0usize;
        let mut block_length = 0usize;
        let mut main = Huffman::new(&[0]);
        let mut length = Huffman::new(&[0]);
        let mut aligned = Huffman::new(&[0]);
        let intel_filesize = if bits.bits(1) == 1 { bits.bits(32) as i64 } else { 0 };
        let mut intel_position = 0i64;
        let mut frame_index = 0usize;
        let main_count = 256 + self.position_slots * 8;
        for &frame_size in frames {
            let mut frame_left = frame_size;
            let frame_start = window_pos;
            while frame_left > 0 {
                if block_remaining == 0 {
                    block_type = bits.bits(3);
                    let high = bits.bits(16);
                    let low = bits.bits(8);
                    block_remaining = ((high << 8) | low) as usize;
                    block_length = block_remaining;
                    match block_type {
                        2 | 1 => {
                            if block_type == 2 {
                                let mut lengths = [0u8; 8];
                                for l in lengths.iter_mut() {
                                    *l = bits.bits(3) as u8;
                                }
                                aligned = Huffman::new(&lengths);
                            }
                            Self::read_lengths(&mut bits, &mut self.main_lengths, 0, 256)?;
                            Self::read_lengths(&mut bits, &mut self.main_lengths, 256, main_count)?;
                            main = Huffman::new(&self.main_lengths);
                            Self::read_lengths(&mut bits, &mut self.length_lengths, 0, 249)?;
                            length = Huffman::new(&self.length_lengths);
                        }
                        3 => {
                            // Align to the byte stream, then R0-R2 stored.
                            if bits.left == 0 {
                                bits.ensure(16);
                            }
                            bits.left = 0;
                            bits.buffer = 0;
                            r0 = bits.u32()?;
                            r1 = bits.u32()?;
                            r2 = bits.u32()?;
                        }
                        _ => return error("bad LZX block type"),
                    }
                }
                let mut run = block_remaining.min(frame_left);
                block_remaining -= run;
                frame_left -= run;
                if block_type == 3 {
                    while run > 0 {
                        let byte = bits.byte().ok_or_else(|| CabError("LZX data ends early".into()))?;
                        window[window_pos] = byte;
                        window_pos = (window_pos + 1) & (window_size - 1);
                        run -= 1;
                    }
                    if block_remaining == 0 && block_length & 1 == 1 {
                        // An odd-length stored block is padded to a word.
                        bits.byte();
                    }
                    continue;
                }
                // `run` may end inside a match: the overrun is taken from the
                // next frame's share.
                let mut produced = 0usize;
                while produced < run {
                    let element = bits.decode(&main)? as usize;
                    if element < 256 {
                        window[window_pos] = element as u8;
                        window_pos = (window_pos + 1) & (window_size - 1);
                        produced += 1;
                        continue;
                    }
                    let element = element - 256;
                    let mut match_length = element & 7;
                    if match_length == 7 {
                        match_length += bits.decode(&length)? as usize;
                    }
                    match_length += 2;
                    let slot = element >> 3;
                    let offset = match slot {
                        0 => r0,
                        1 => {
                            std::mem::swap(&mut r0, &mut r1);
                            r0
                        }
                        2 => {
                            std::mem::swap(&mut r0, &mut r2);
                            r0
                        }
                        _ => {
                            let extra = extra_bits[slot] as u32;
                            let mut offset = position_base[slot] - 2;
                            if block_type == 2 && extra >= 3 {
                                offset += bits.bits(extra - 3) << 3;
                                offset += bits.decode(&aligned)? as u32;
                            } else {
                                offset += bits.bits(extra);
                            }
                            r2 = r1;
                            r1 = r0;
                            r0 = offset;
                            offset
                        }
                    };
                    let mut from = (window_pos + window_size - offset as usize) & (window_size - 1);
                    for _ in 0..match_length {
                        window[window_pos] = window[from];
                        window_pos = (window_pos + 1) & (window_size - 1);
                        from = (from + 1) & (window_size - 1);
                    }
                    produced += match_length;
                }
                if produced > run {
                    // A match ran past the planned run: it ends within the
                    // block and frame.
                    let over = produced - run;
                    if over > block_remaining || over > frame_left {
                        return error("LZX match crosses a frame");
                    }
                    block_remaining -= over;
                    frame_left -= over;
                }
            }
            // The frame's output, with CALL targets translated back.
            let mut frame: Vec<u8> = (0..frame_size).map(|i| window[(frame_start + i) & (window_size - 1)]).collect();
            undo_e8(&mut frame, frame_index, intel_position, intel_filesize);
            frame_index += 1;
            intel_position += frame_size as i64;
            if !sink(&frame)? {
                return Ok(());
            }
            // Each frame starts on a 16-bit boundary of the input.
            bits.align16();
        }
        Ok(())
    }
}

/// The frames after which LZX translates no more CALL targets: the first
/// 1 GB of a stream (32768 frames of 32 KB), as Microsoft's compressor
/// does. LibreOffice's one cabinet folder unpacks to 1.5 GB: every CALL
/// in the last third of it (the Visual C++ runtime among them) was
/// "translated back" from a target never translated, and msvcp140.dll's
/// export table came out broken (#482).
const LZX_E8_FRAMES: usize = 32768;

/// Undo LZX's E8 (x86 CALL) preprocessing in one frame of output, frame
/// number `frame_index`, whose first byte is at `position` of the stream.
fn undo_e8(frame: &mut [u8], frame_index: usize, position: i64, filesize: i64) {
    if filesize == 0 || frame.len() <= 10 || frame_index >= LZX_E8_FRAMES {
        return;
    }
    let mut i = 0usize;
    while i < frame.len() - 10 {
        if frame[i] != 0xE8 {
            i += 1;
            continue;
        }
        let current = position + i as i64;
        let absolute = i32::from_le_bytes([frame[i + 1], frame[i + 2], frame[i + 3], frame[i + 4]]) as i64;
        if absolute >= -current && absolute < filesize {
            let relative = if absolute >= 0 { absolute - current } else { absolute + filesize };
            frame[i + 1..i + 5].copy_from_slice(&(relative as i32).to_le_bytes());
        }
        i += 5;
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// Compare with a reference extraction: OTW_TEST_CAB=file.cab
    /// OTW_TEST_CAB_REF=dir (skipped without them).
    #[test]
    fn extracts_like_the_reference() {
        let (Ok(cab), Ok(reference)) = (std::env::var("OTW_TEST_CAB"), std::env::var("OTW_TEST_CAB_REF")) else {
            return;
        };
        let set = CabSet::open(Path::new(&cab)).unwrap();
        let out = crate::win32::crt::TestDir::new("cab").kept();
        let names = set.extract(&out, None).unwrap();
        assert!(!names.is_empty(), "no files in {cab}");
        eprintln!("{cab}: {} files as the reference", names.len());
        for name in names {
            let ours = std::fs::read(out.join(&name)).unwrap();
            let theirs = std::fs::read(Path::new(&reference).join(&name)).unwrap();
            assert!(ours == theirs, "{name} differs");
        }
        let _ = std::fs::remove_dir_all(out);
    }

    /// A cabinet of `folders` stored folders that all start at the same
    /// one data block, holding "hi", which says it uncompresses to
    /// `uncompressed` bytes; no files.
    fn cabinet(folders: u16, uncompressed: u16) -> Vec<u8> {
        let header = 36;
        let block = header + 8 * folders as usize;
        let mut data = vec![0u8; block];
        data[0..4].copy_from_slice(b"MSCF");
        data[16..20].copy_from_slice(&((block + 10) as u32).to_le_bytes());
        data[26..28].copy_from_slice(&folders.to_le_bytes());
        for folder in 0..folders as usize {
            let at = header + folder * 8;
            data[at..at + 4].copy_from_slice(&(block as u32).to_le_bytes());
            data[at + 4..at + 6].copy_from_slice(&1u16.to_le_bytes());
        }
        // CFDATA: checksum, compressed and uncompressed sizes, the bytes.
        data.extend_from_slice(&[0, 0, 0, 0, 2, 0]);
        data.extend_from_slice(&uncompressed.to_le_bytes());
        data.extend_from_slice(b"hi");
        data
    }

    #[test]
    fn a_corrupt_cabinet_is_refused_before_it_is_copied_or_unpacked() {
        // #348: the header's numbers are the file's, and a program hands
        // OTW the file (FDICopy, an installer's cabinet).
        let one = parse(&Arc::new(cabinet(1, 2))).unwrap();
        assert_eq!(&*one.folders[0].blocks[0].0, b"hi");
        assert_eq!(one.folders[0].blocks[0].1, 2);
        // 65535 folders naming the same block: refused, not 65535 copies.
        assert!(parse(&Arc::new(cabinet(0xFFFF, 2))).is_err());
        // A block that says it unpacks to more than 32 KiB.
        assert!(parse(&Arc::new(cabinet(1, 0x8001))).is_err());
        assert!(parse(&Arc::new(cabinet(1, 0x8000))).is_ok());
    }

    #[test]
    fn inflate_stored_and_fixed_blocks() {
        // "hello hello hello" with fixed Huffman codes (zlib.compressobj(wbits=-15)).
        let data = [0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x57, 0xc8, 0x40, 0x90, 0x00];
        let mut out = Vec::new();
        mszip_block(&mut Inflater::new(), &data, &mut out, usize::MAX).unwrap();
        assert_eq!(out, b"hello hello hello");
        // The next block may refer back into this one.
        let data = crate::archive::deflate::deflate(b"hello hello hello", 6);
        let mut inflater = Inflater::new();
        mszip_block(&mut inflater, &data, &mut out, usize::MAX).unwrap();
        mszip_block(&mut inflater, &[0x03, 0x00], &mut out, usize::MAX).unwrap();
        assert_eq!(out.len(), 34);
    }

    #[test]
    fn an_mszip_block_unpacks_no_more_than_its_folder_says() {
        // #352: a block of a few KiB that unpacks to 16 MiB, in a folder
        // that says 32 KiB, is refused after about 32 KiB, not unpacked.
        let bomb = crate::archive::deflate::deflate(&vec![0u8; 16 << 20], 6);
        let mut out = Vec::new();
        assert!(mszip_block(&mut Inflater::new(), &bomb, &mut out, 0x8000).is_err());
        assert!(out.len() < 0x8000 + 1024, "{} bytes unpacked", out.len());
        // A block of exactly its size is unpacked.
        let data = crate::archive::deflate::deflate(&[7u8; 0x8000], 6);
        let mut out = Vec::new();
        mszip_block(&mut Inflater::new(), &data, &mut out, 0x8000).unwrap();
        assert_eq!(out, [7u8; 0x8000]);
    }

    /// #482: a folder is handed out a data block at a time, and no more
    /// of it is unpacked once the reader has what it wants.
    #[test]
    fn a_folder_streams_a_block_at_a_time_and_stops_when_asked() {
        let big = vec![5u8; 0x8000 * 3 + 10];
        let set = CabSet::read_owned(crate::win32::msi::testing::cabinet(&[("big", &big)]), |_| error("one cabinet")).unwrap();
        let mut sizes = Vec::new();
        set.stream_folder(0, &mut |chunk| {
            sizes.push(chunk.len());
            Ok(true)
        })
        .unwrap();
        assert_eq!(sizes, [0x8000, 0x8000, 0x8000, 10]);
        let mut seen = 0;
        set.stream_folder(0, &mut |_| {
            seen += 1;
            Ok(seen < 2)
        })
        .unwrap();
        assert_eq!(seen, 2);
        assert_eq!(set.folder_data(0).unwrap(), big);
    }

    /// LZX reads a folder's data blocks as one bit stream without copying
    /// them into one (#482): here a stored LZX block whose header, R0-R2
    /// and bytes are split across two data blocks mid-value.
    #[test]
    fn lzx_reads_across_data_blocks() {
        // Bits, most significant first in 16-bit little-endian words: no
        // E8 translation (0), block type 3 (011), its size in 24 bits (7),
        // and 4 bits of padding to the word.
        let bits: u32 = (0b0011 << 28) | (7 << 4);
        let mut stream = Vec::new();
        for word in [(bits >> 16) as u16, bits as u16] {
            stream.extend_from_slice(&word.to_le_bytes());
        }
        for r in [1u32, 1, 1] {
            stream.extend_from_slice(&r.to_le_bytes());
        }
        stream.extend_from_slice(b"abcdefg\0");
        let (first, second) = stream.split_at(9);
        let folder = Folder { compression: 3 | (15 << 8), blocks: vec![(Bytes::owned(first.to_vec()), 3), (Bytes::owned(second.to_vec()), 4)] };
        let set = CabSet { folders: vec![folder], files: Vec::new() };
        let mut frames = Vec::new();
        set.stream_folder(0, &mut |chunk| {
            frames.push(chunk.to_vec());
            Ok(true)
        })
        .unwrap();
        assert_eq!(frames, [b"abc".to_vec(), b"defg".to_vec()]);
    }

    /// #482: CALL targets are translated back in the first 32768 frames
    /// (1 GB) of a stream only; a CALL after that was stored as it is.
    #[test]
    fn lzx_translates_calls_in_the_first_gigabyte_only() {
        let call = |target: i32| {
            let mut frame = vec![0x90u8; 32];
            frame[4] = 0xE8;
            frame[5..9].copy_from_slice(&target.to_le_bytes());
            frame
        };
        let filesize = 12_000_000;
        // In the first frame: absolute 0x1000 at position 4 is relative 0xFFC.
        let mut first = call(0x1000);
        undo_e8(&mut first, 0, 0, filesize);
        assert_eq!(first, call(0x1000 - 4));
        // The last frame of the first gigabyte still translates.
        let position = (LZX_E8_FRAMES as i64 - 1) * 0x8000;
        let mut last = call(0x1000);
        undo_e8(&mut last, LZX_E8_FRAMES - 1, position, filesize);
        assert_eq!(last, call((0x1000 - (position + 4)) as i32));
        // After it, the bytes are left as they are.
        for index in [LZX_E8_FRAMES, LZX_E8_FRAMES + 16000] {
            let mut late = call(0x1000);
            undo_e8(&mut late, index, index as i64 * 0x8000, filesize);
            assert_eq!(late, call(0x1000), "frame {index}");
        }
        // No translation without a file size, or in a frame of 10 bytes.
        let mut off = call(0x1000);
        undo_e8(&mut off, 0, 0, 0);
        assert_eq!(off, call(0x1000));
        let mut short = call(0x1000)[..10].to_vec();
        undo_e8(&mut short, 0, 0, filesize);
        assert_eq!(short, call(0x1000)[..10]);
    }
}
