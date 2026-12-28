//! How the font database reads its files (#1993): listing a face reads
//! its table directory and the few small tables a face's description
//! comes from, never the whole file; a face's whole file is read, in one
//! read, when text first needs its glyphs.
//!
//! A cold Firefox start read every font of OTW's set from start to end,
//! 4 KiB at a time, to list them (20 MB: Droid Sans Fallback, Nanum
//! Gothic, Noto Emoji...): a file of up to 4 MiB was read whole for its
//! headers, and the drive read on ahead of reads that went on through it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use super::{be16, be32, table_directory};

/// The reads of font files: the drive's (`Disk`), or a test's.
pub trait FontFiles: Send + Sync {
    /// The file's bytes from `offset` into `out`: how many (fewer at its
    /// end).
    fn read_at(&self, path: &Path, offset: u64, out: &mut [u8]) -> Option<usize>;
    /// The whole file, in one read.
    fn read(&self, path: &Path) -> Option<Vec<u8>>;
    /// The file `path` made `bytes` (the face index).
    fn write(&self, path: &Path, bytes: &[u8]) -> bool;
}

/// The drive's files.
pub struct Disk;

impl FontFiles for Disk {
    fn read_at(&self, path: &Path, offset: u64, out: &mut [u8]) -> Option<usize> {
        // A table here and there, where the face's description is: the
        // bare-metal drive reads nothing ahead of them (two tables that
        // follow each other read in turn looked like a file read on).
        let _scattered = std::paging_in();
        let mut file = std::fs::File::open(path).ok()?;
        file.seek(SeekFrom::Start(offset)).ok()?;
        let mut done = 0;
        while done < out.len() {
            match file.read(&mut out[done..]).ok()? {
                0 => break,
                n => done += n,
            }
        }
        Some(done)
    }

    fn read(&self, path: &Path) -> Option<Vec<u8>> {
        std::fs::read(path).ok()
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> bool {
        std::fs::write(path, bytes).is_ok()
    }
}

/// The tables a face's description (`describe`, `describe_all`, `vary`)
/// reads whole.
const WHOLE: [&[u8; 4]; 8] = [b"name", b"OS/2", b"head", b"hhea", b"maxp", b"fvar", b"avar", b"MVAR"];
/// How much of `post` it reads: the header (the underline).
const POST_HEADER: usize = 32;
/// How much of `cmap` it reads at first: the header and eight encoding
/// records (whether the font has Unicode or symbol subtables).
const CMAP_HEADER: usize = 4 + 8 * 8;
/// A table directory of up to 64 tables.
const DIRECTORY: usize = 12 + 64 * 16;
/// Spans this close together are read in one read.
const NEAR: usize = 1024;

/// What describing the faces of the font file at `path` (`size` bytes
/// long) needs, read: its header, each face's table directory, the small
/// tables, `post`'s header and `cmap`'s encoding records, each at its
/// place in a buffer as long as the file (the rest zero). Neighbouring
/// spans are read in one read.
pub fn read_headers(files: &dyn FontFiles, path: &Path, size: u64) -> Option<Vec<u8>> {
    // (No font is so large; the buffer is as long as the file.)
    let size = usize::try_from(size).ok().filter(|&size| size <= super::limits::MAX_FONT_BYTES)?;
    let mut data = vec![0u8; size];
    // What was read already, not read again.
    let mut have: Vec<(usize, usize)> = Vec::new();
    let mut read = |data: &mut Vec<u8>, spans: Vec<(usize, usize)>| -> Option<()> {
        let spans = spans.into_iter().flat_map(|span| unread(span, &have)).collect();
        for (from, to) in merged(spans, size) {
            let n = files.read_at(path, from as u64, &mut data[from..to])?;
            if n < to - from {
                return None;
            }
            have.push((from, to));
        }
        Some(())
    };
    read(&mut data, vec![(0, DIRECTORY)])?;
    let offsets: Vec<usize> = if data.starts_with(b"ttcf") {
        let count = (be32(&data, 8) as usize).min(64);
        if 12 + 4 * count > DIRECTORY {
            read(&mut data, vec![(DIRECTORY, 12 + 4 * count)])?;
        }
        (0..count).map(|i| be32(&data, 12 + i * 4) as usize).collect()
    } else {
        vec![0]
    };
    read(&mut data, offsets.iter().filter(|&&at| at != 0).map(|&at| (at, at + DIRECTORY)).collect())?;
    let mut spans = Vec::new();
    let mut cmaps = Vec::new();
    for &offset in &offsets {
        for (tag, (at, length)) in table_directory(&data, offset) {
            if WHOLE.contains(&&tag) {
                spans.push((at, at + length));
            } else if &tag == b"post" {
                spans.push((at, at + length.min(POST_HEADER)));
            } else if &tag == b"cmap" {
                spans.push((at, at + length.min(CMAP_HEADER)));
                cmaps.push((at, length));
            }
        }
    }
    read(&mut data, spans)?;
    // The rest of `cmap`'s encoding records, of a font with more than
    // fit in its header's read.
    let records = cmaps.into_iter().map(|(at, length)| (at + 4, at + length.min(4 + 8 * be16(&data, at + 2) as usize))).collect();
    read(&mut data, records)?;
    Some(data)
}

/// The table directory of face `index` of the font file at `path` (`size`
/// bytes long): tag → (offset, length), read alone.
pub fn read_directory(files: &dyn FontFiles, path: &Path, size: u64, index: u32) -> Option<HashMap<[u8; 4], (usize, usize)>> {
    let mut head = vec![0u8; DIRECTORY.min(usize::try_from(size).ok()?)];
    let n = files.read_at(path, 0, &mut head)?;
    head.truncate(n);
    if !head.starts_with(b"ttcf") {
        return Some(table_directory(&head, 0));
    }
    let at = 12 + 4 * index as usize;
    let offset = if at + 4 <= head.len() {
        be32(&head, at) as u64
    } else {
        let mut word = [0u8; 4];
        (files.read_at(path, at as u64, &mut word)? == 4).then_some(())?;
        u32::from_be_bytes(word) as u64
    };
    let mut directory = vec![0u8; DIRECTORY];
    let n = files.read_at(path, offset, &mut directory)?;
    directory.truncate(n);
    Some(table_directory(&directory, 0))
}

/// Bytes `at..at + length` of the file at `path`, read alone (None when
/// the file is shorter: a table that does not fit is none).
pub fn read_span(files: &dyn FontFiles, path: &Path, at: usize, length: usize) -> Option<Vec<u8>> {
    let mut bytes = vec![0u8; length];
    (files.read_at(path, at as u64, &mut bytes)? == length).then_some(bytes)
}

/// The parts of `span` outside the spans `have`.
pub fn unread(span: (usize, usize), have: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut left = vec![span];
    for &(from, to) in have {
        left = left
            .into_iter()
            .flat_map(|(a, b)| {
                if to <= a || b <= from {
                    vec![(a, b)]
                } else {
                    [(a, from.max(a)), (to.min(b), b)].into_iter().filter(|(x, y)| x < y).collect()
                }
            })
            .collect();
    }
    left
}

/// `spans` (from, to) sorted, cut to the file's `size`, and those that
/// overlap or are `NEAR` each other joined.
pub fn merged(mut spans: Vec<(usize, usize)>, size: usize) -> Vec<(usize, usize)> {
    spans.retain_mut(|span| {
        span.1 = span.1.min(size);
        span.0 < span.1
    });
    spans.sort_unstable();
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (from, to) in spans {
        match out.last_mut() {
            Some(last) if from <= last.1 + NEAR => last.1 = last.1.max(to),
            _ => out.push((from, to)),
        }
    }
    out
}
