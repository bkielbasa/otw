//! The faces of the fonts folder, kept between starts (#1993): each
//! file's path, size and write time with the faces `describe_all` made
//! of it. A start whose files are as the index says reads no font file to
//! list them; a file added, changed or gone is read (or dropped) alone.
//!
//! The file: `OTWFIDX` and a version byte, then per font file its path,
//! size, write time and faces; numbers little-endian, a string its
//! length (u32) and UTF-8 bytes, a list its count (u32) and items.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use super::Face;

// (Version 2: every file listed passed `limits::sound`, #2475.)
const MAGIC: &[u8; 8] = b"OTWFIDX\x02";

/// A font file as its folder lists it: what tells a changed one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub size: u64,
    /// Its write time, in 100 ns units since 1601 (0: unknown).
    pub written: u64,
}

/// The index: by path, the file's stamp and faces (none: a file with no
/// face OTW draws, kept so it is not read again).
pub type Index = HashMap<String, (Stamp, Vec<Face>)>;

/// The index's bytes, its files in path order.
pub fn encode(index: &Index) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    let mut paths: Vec<&String> = index.keys().collect();
    paths.sort();
    put32(&mut out, paths.len() as u32);
    for path in paths {
        let (stamp, faces) = &index[path];
        put_str(&mut out, path);
        out.extend_from_slice(&stamp.size.to_le_bytes());
        out.extend_from_slice(&stamp.written.to_le_bytes());
        put32(&mut out, faces.len() as u32);
        for face in faces {
            put_face(&mut out, face);
        }
    }
    out
}

/// The index in `bytes`; None for another version or a broken file.
pub fn decode(bytes: &[u8]) -> Option<Index> {
    let mut at = Reader { bytes, at: 0 };
    if at.take(MAGIC.len())? != MAGIC {
        return None;
    }
    let mut index = Index::new();
    for _ in 0..at.u32()? {
        let path = at.string()?;
        let stamp = Stamp { size: at.u64()?, written: at.u64()? };
        let count = at.u32()? as usize;
        let mut faces = Vec::with_capacity(count.min(256));
        for _ in 0..count {
            faces.push(at.face()?);
        }
        index.insert(path, (stamp, faces));
    }
    (at.at == bytes.len()).then_some(index)
}

fn put32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_str(out: &mut Vec<u8>, text: &str) {
    put32(out, text.len() as u32);
    out.extend_from_slice(text.as_bytes());
}

fn put_face(out: &mut Vec<u8>, face: &Face) {
    put32(out, face.index);
    for text in [&face.family, &face.face_name, &face.full_name, &face.postscript, &face.win_family, &face.win_subfamily] {
        put_str(out, text);
    }
    for value in [face.weight, face.stretch, face.style] {
        put32(out, value);
    }
    out.push(u8::from(face.symbol));
    for value in [face.units_per_em, face.ascent, face.descent, face.win_ascent, face.win_descent] {
        put16(out, value);
    }
    put16(out, face.line_gap as u16);
    put16(out, face.cap_height);
    put16(out, face.x_height);
    put16(out, face.underline_position as u16);
    put16(out, face.underline_thickness);
    put16(out, face.strikeout_position as u16);
    put16(out, face.strikeout_thickness);
    put16(out, face.glyph_count);
    put32(out, face.instance.len() as u32);
    for value in &face.instance {
        put32(out, value.to_bits());
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let out = self.bytes.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(out)
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    fn string(&mut self) -> Option<String> {
        let n = self.u32()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }
    fn face(&mut self) -> Option<Face> {
        let index = self.u32()?;
        let mut texts = Vec::with_capacity(6);
        for _ in 0..6 {
            texts.push(self.string()?);
        }
        let [family, face_name, full_name, postscript, win_family, win_subfamily]: [String; 6] = texts.try_into().ok()?;
        let (weight, stretch, style) = (self.u32()?, self.u32()?, self.u32()?);
        let symbol = self.u8()? != 0;
        let (units_per_em, ascent, descent, win_ascent, win_descent) = (self.u16()?, self.u16()?, self.u16()?, self.u16()?, self.u16()?);
        let line_gap = self.u16()? as i16;
        let (cap_height, x_height) = (self.u16()?, self.u16()?);
        let (underline_position, underline_thickness) = (self.u16()? as i16, self.u16()?);
        let (strikeout_position, strikeout_thickness) = (self.u16()? as i16, self.u16()?);
        let glyph_count = self.u16()?;
        let count = self.u32()? as usize;
        let mut instance = Vec::with_capacity(count.min(64));
        for _ in 0..count {
            instance.push(f32::from_bits(self.u32()?));
        }
        Some(Face {
            file: 0,
            index,
            family,
            face_name,
            full_name,
            postscript,
            win_family,
            win_subfamily,
            weight,
            stretch,
            style,
            symbol,
            units_per_em,
            ascent,
            descent,
            win_ascent,
            win_descent,
            line_gap,
            cap_height,
            x_height,
            underline_position,
            underline_thickness,
            strikeout_position,
            strikeout_thickness,
            glyph_count,
            instance,
        })
    }
}
