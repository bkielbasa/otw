//! What the font reader asks of a font file before it trusts it (#2473,
//! #2475). A font file is untrusted input: a web page's, a document's, a
//! download the user double-clicked. [`sound`] is the one gate every font
//! passes, wherever it comes from (the fonts folder, the registry,
//! AddFontResource, AddFontMemResourceEx, DirectWrite's loaders); what it
//! cannot see (an outline that refers to itself, a character map of
//! overlapping ranges) is bounded where it is read, by [`Trace`] and the
//! limits here. A font over a limit is not drawn; nothing panics or runs
//! without end.

#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::installed::Refusal;
use super::{be16, be32, describe_all, Face};

/// The largest font file read (Windows' largest own font, a CJK
/// collection, is about 35 MiB).
pub const MAX_FONT_BYTES: usize = 64 << 20;
/// The most faces a collection may have.
pub(super) const MAX_FACES: usize = 64;
/// The most named instances of a variable font listed.
pub(super) const MAX_INSTANCES: usize = 1024;
/// The most `name` records read.
pub(super) const MAX_NAMES: usize = 8192;
/// Characters a character map is asked for: more than Unicode has.
pub(super) const MAX_CHARACTERS: usize = 0x12_0000;
/// The last Unicode code point.
pub(super) const LAST_CHARACTER: u32 = 0x10_FFFF;

/// Components one glyph is made of, those of its components included.
const MAX_COMPONENTS: usize = 4096;
/// How deep composite glyphs nest.
const MAX_DEPTH: u32 = 8;
/// Points one glyph has, those of its components included.
const MAX_POINTS: usize = 1 << 18;
/// Point deltas of `gvar` read for one glyph.
const MAX_DELTAS: usize = 1 << 24;
/// Numbers and operators of charstrings one CFF glyph runs through, those
/// of its subroutines and of an accented letter's parts included.
const MAX_STEPS: usize = 200_000;
/// The bytes of the DICTs of one CFF font (the Top DICT, each Font DICT
/// and each Private DICT, which may all name the same bytes). A CJK font
/// has some tens of thousands.
pub(super) const MAX_DICT_BYTES: usize = 1 << 20;
/// The furthest a point is from the origin, in font units (a point is
/// at most 32,768 from it, a component's offset as far again).
const FURTHEST: f32 = (1 << 18) as f32;

/// Where the faces of a font file's bytes start: a collection's table
/// directories (at most [`MAX_FACES`]), or the file's one.
fn face_offsets(data: &[u8]) -> Vec<usize> {
    if data.starts_with(b"ttcf") {
        (0..(be32(data, 8) as usize).min(MAX_FACES)).map(|i| be32(data, 12 + i * 4) as usize).collect()
    } else {
        vec![0]
    }
}

/// A face of a font file that [`sound`] accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoundFace {
    /// Where its table directory is.
    pub offset: usize,
    /// PostScript outlines (`OTTO`).
    pub postscript: bool,
}

/// The faces of `bytes` when they are a font file: an sfnt or a
/// collection of them, no larger than [`MAX_FONT_BYTES`], every face's
/// table directory and tables inside the file, with a `head` table of a
/// possible size and units per em. Only headers are looked at, so the
/// buffer `files::read_headers` fills will do.
pub fn sound(bytes: &[u8]) -> Result<Vec<SoundFace>, Refusal> {
    if bytes.len() > MAX_FONT_BYTES {
        return Err(Refusal::TooBig);
    }
    if bytes.len() < 12 {
        return Err(Refusal::NotAFont);
    }
    if bytes.starts_with(b"ttcf") {
        let count = be32(bytes, 8) as usize;
        if count == 0 || count > MAX_FACES {
            return Err(Refusal::NotAFont);
        }
        if bytes.len() < 12 + count * 4 {
            return Err(Refusal::Damaged);
        }
    }
    face_offsets(bytes).into_iter().map(|offset| sound_face(bytes, offset)).collect()
}

/// The faces OTW draws of a font file's bytes, as file `file` of a
/// database: none when it is not [`sound`]. Every font read, a
/// program's own and an installed one alike, comes through here.
pub fn faces(bytes: &[u8], file: usize) -> Vec<Face> {
    let sound = sound(bytes).unwrap_or_default();
    sound.into_iter().enumerate().flat_map(|(index, face)| describe_all(bytes, file, face.offset, index as u32)).collect()
}

fn sound_face(bytes: &[u8], offset: usize) -> Result<SoundFace, Refusal> {
    let version = bytes.get(offset..offset + 12).ok_or(Refusal::Damaged)?;
    let postscript = version.starts_with(b"OTTO");
    if !(postscript || version.starts_with(&[0, 1, 0, 0]) || version.starts_with(b"true")) {
        return Err(Refusal::NotAFont);
    }
    let count = be16(bytes, offset + 4) as usize;
    let directory = bytes.get(offset + 12..offset + 12 + count * 16).filter(|d| !d.is_empty()).ok_or(Refusal::Damaged)?;
    let mut head = None;
    for record in directory.chunks_exact(16) {
        let (at, length) = (be32(record, 8) as usize, be32(record, 12) as usize);
        if at + length > bytes.len() {
            return Err(Refusal::Damaged);
        }
        if record.starts_with(b"head") {
            head = Some((at, length));
        }
    }
    let (head, length) = head.ok_or(Refusal::MissingTable("head"))?;
    // (An em is 16 to 16384 units.)
    if length < 54 || be32(bytes, head + 12) != 0x5F0F_3CF5 || !(16..=16384).contains(&be16(bytes, head + 18)) {
        return Err(Refusal::Damaged);
    }
    Ok(SoundFace { offset, postscript })
}

/// Whether a CFF glyph's points may be at (`x`, `y`), in font units: twice
/// as far out as a charstring's numbers go, and near enough that the
/// quadratics' control points are within `FURTHEST` too.
pub(super) fn near((x, y): (f32, f32)) -> bool {
    x.abs() <= FURTHEST / 4.0 && y.abs() <= FURTHEST / 4.0
}

/// A length in font units worked out in floating point (a varied
/// advance), as a whole number small enough to add others to.
pub(super) fn design(v: f32) -> i32 {
    v.round().clamp(-8_388_608.0, 8_388_608.0) as i32
}

/// A name a face goes by, cut to 256 characters (LF_FULLFACESIZE is 64):
/// each named instance keeps its own copies.
pub(super) fn short_name(name: String) -> String {
    if name.len() <= 256 { name } else { name.chars().take(256).collect() }
}

/// Drawing one glyph: where a variable font's instance is, how points
/// are rounded, and what it has cost so far. A glyph over a limit, or
/// whose file is not one, is refused whole: it has no outline.
pub(super) struct Trace<'a> {
    /// The normalized coordinates of the variable font's axes.
    pub coords: &'a [f32],
    /// 0: in font units; else the 64ths of a pixel in a unit
    /// (`outline_in_64ths`).
    pub snap: f64,
    components: usize,
    points: usize,
    deltas: usize,
    steps: usize,
    refused: bool,
}

impl<'a> Trace<'a> {
    pub fn new(coords: &'a [f32], snap: f64) -> Self {
        Trace { coords, snap, components: 0, points: 0, deltas: 0, steps: 0, refused: false }
    }

    /// The glyph is not drawn.
    pub fn refuse(&mut self) {
        self.refused = true;
    }

    pub fn refused(&self) -> bool {
        self.refused
    }

    /// Another component, `depth` deep: whether to go on.
    pub fn component(&mut self, depth: u32) -> bool {
        self.components += 1;
        self.refused |= self.components > MAX_COMPONENTS || depth > MAX_DEPTH;
        !self.refused
    }

    /// `n` more points: whether to go on.
    pub fn points(&mut self, n: usize) -> bool {
        self.points = self.points.saturating_add(n);
        self.refused |= self.points > MAX_POINTS;
        !self.refused
    }

    /// Another number or operator of a charstring: whether to go on.
    pub fn step(&mut self) -> bool {
        self.steps += 1;
        self.refused |= self.steps > MAX_STEPS;
        !self.refused
    }

    /// `n` more point deltas: whether to go on.
    pub fn deltas(&mut self, n: usize) -> bool {
        self.deltas = self.deltas.saturating_add(n);
        self.refused |= self.deltas > MAX_DELTAS;
        !self.refused
    }

    /// The outline drawn: none when it was refused or a point is nowhere
    /// a glyph's can be (a component scaled up over and over).
    pub fn finish(&self, contours: Vec<Vec<(f32, f32, bool)>>) -> Vec<Vec<(f32, f32, bool)>> {
        let furthest = FURTHEST * (self.snap as f32).max(1.0);
        let near = |v: f32| v.abs() <= furthest;
        if self.refused || !contours.iter().flatten().all(|&(x, y, _)| near(x) && near(y)) {
            return Vec::new();
        }
        contours
    }
}
