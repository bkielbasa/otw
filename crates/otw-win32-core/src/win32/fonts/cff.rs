//! CFF outlines (#2443): the `CFF ` table of an OpenType font (`OTTO`,
//! `.otf`, a member of an `.otc` collection) and the default instance of
//! a `CFF2` one, read as Adobe's Technical Notes #5176 (the Compact Font
//! Format) and #5177 (the Type 2 charstring format) and the OpenType
//! specification describe them.
//!
//! `Cff::parse` reads the table's header, its INDEXes, the Top DICT, the
//! Private DICTs (the one of a name-keyed font, those of a CID-keyed
//! font's FDArray, chosen per glyph by FDSelect), the charset and, in
//! `CFF2`, how many regions each set of deltas has. `Cff::glyph` runs a
//! glyph's charstring (`charstring`) and gives its contours of lines and
//! cubic Béziers, in font units, with the width the charstring names.
//! `quads` turns them into the points with on-curve flags the rest of the
//! font code draws, measures and fits (`FaceData::outline`), and `face`
//! is what a `FaceData` keeps of a font with these outlines.
//!
//! The bytes come from files a program or a user brings: every read is
//! checked, the operand stack holds 48 numbers (513 in `CFF2`),
//! subroutines nest 10 deep, the DICTs have a budget of bytes for the
//! whole font, and a glyph that runs too many operators or makes too many
//! points (`fonts::limits`, the budget of every glyph) or has a point
//! nowhere a glyph's can be is refused, as is anything malformed. Nothing
//! here panics or loops without an end on any input (#2473).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

#[cfg(any(test, feature = "testing"))]
pub mod build;
mod charstring;
mod face;
mod quads;
#[cfg(test)]
pub(super) mod tests;

pub use face::Outlines;

use super::limits::{self, Trace};

pub type Point = (f32, f32);

/// A piece of a contour, from where the one before it ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Segment {
    Line(Point),
    /// Two control points and the end.
    Cubic(Point, Point, Point),
}

/// A closed contour: where it starts and its pieces (the last one's end
/// joined to the start by a line where they differ).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Contour {
    pub start: Point,
    pub segments: Vec<Segment>,
}

/// A glyph as its charstring draws it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Glyph {
    pub contours: Vec<Contour>,
    /// The advance width the charstring names (its Private DICT's
    /// default, or the nominal one plus the charstring's own); none in
    /// `CFF2`, whose widths are `hmtx`'s alone.
    pub width: Option<f32>,
}

fn u8_at(d: &[u8], at: usize) -> Option<u8> {
    d.get(at).copied()
}

/// A big-endian number of `size` bytes (1 to 4).
fn be(d: &[u8], at: usize, size: usize) -> Option<u32> {
    let bytes = d.get(at..at.checked_add(size)?)?;
    Some(bytes.iter().fold(0u32, |v, &b| v << 8 | u32::from(b)))
}

/// An INDEX: where its offsets and its data are in the table.
#[derive(Clone, Copy, Debug, Default)]
struct Index {
    count: u32,
    off_size: usize,
    offsets: usize,
    /// One byte before the data: offsets count from 1.
    data: usize,
    /// Where the INDEX ends.
    end: usize,
}

impl Index {
    /// The INDEX at `at`; `wide`: `CFF2`'s, whose count is 32 bits.
    fn parse(d: &[u8], at: usize, wide: bool) -> Option<Index> {
        let head = if wide { 4 } else { 2 };
        let count = be(d, at, head)?;
        if count == 0 {
            return Some(Index { end: at + head, ..Index::default() });
        }
        let off_size = u8_at(d, at + head)? as usize;
        if !(1..=4).contains(&off_size) {
            return None;
        }
        let offsets = at + head + 1;
        let data = offsets.checked_add((count as usize).checked_add(1)?.checked_mul(off_size)?)?.checked_sub(1)?;
        let last = be(d, offsets.checked_add(count as usize * off_size)?, off_size)? as usize;
        let end = data.checked_add(last)?;
        if be(d, offsets, off_size)? != 1 || last < 1 || end > d.len() {
            return None;
        }
        Some(Index { count, off_size, offsets, data, end })
    }

    fn get<'a>(&self, d: &'a [u8], i: u32) -> Option<&'a [u8]> {
        if i >= self.count {
            return None;
        }
        let at = self.offsets + i as usize * self.off_size;
        let (from, to) = (be(d, at, self.off_size)? as usize, be(d, at + self.off_size, self.off_size)? as usize);
        if from < 1 || to < from || self.data + to > self.end {
            return None;
        }
        d.get(self.data + from..self.data + to)
    }
}

/// A DICT's entries: each operator (a two-byte one as 0x0C00 | its second
/// byte) with its operands.
type Dict = Vec<(u16, Vec<f64>)>;

/// A real number of a DICT (operator 30): nibbles of digits, '.', 'E',
/// 'E-' and '-', up to the nibble 0xF. Where it ends too.
fn real(d: &[u8], mut at: usize) -> Option<(f64, usize)> {
    let (mut mantissa, mut negative, mut fraction, mut in_fraction) = (0.0f64, false, 0i32, false);
    let (mut exponent, mut exponent_sign, mut in_exponent) = (0i32, 1i32, false);
    'bytes: loop {
        let byte = u8_at(d, at)?;
        at += 1;
        for nibble in [byte >> 4, byte & 15] {
            match nibble {
                0..=9 if in_exponent => exponent = (exponent * 10 + i32::from(nibble)).min(4000),
                0..=9 => {
                    mantissa = mantissa * 10.0 + f64::from(nibble);
                    fraction += i32::from(in_fraction);
                }
                0xA => in_fraction = true,
                0xB => in_exponent = true,
                0xC => (in_exponent, exponent_sign) = (true, -1),
                0xE => negative = true,
                0xF => break 'bytes,
                _ => return None,
            }
        }
    }
    let power = (exponent_sign * exponent - fraction.min(4000)).clamp(-400, 400);
    for _ in 0..power.abs() {
        mantissa = if power > 0 { mantissa * 10.0 } else { mantissa / 10.0 };
    }
    Some((if negative { -mantissa } else { mantissa }, at))
}

/// The DICT `d`; `left`: the bytes of DICTs the font may still have
/// (`limits::MAX_DICT_BYTES`), as a thousand Font DICTs may name the same
/// megabytes.
fn dict(d: &[u8], left: &mut usize) -> Option<Dict> {
    *left = left.checked_sub(d.len())?;
    let mut out = Vec::new();
    let mut operands = Vec::new();
    let mut at = 0;
    while at < d.len() {
        let b = d[at];
        at += 1;
        match b {
            28 => {
                operands.push(f64::from(be(d, at, 2)? as u16 as i16));
                at += 2;
            }
            29 => {
                operands.push(f64::from(be(d, at, 4)? as i32));
                at += 4;
            }
            30 => {
                let (value, end) = real(d, at)?;
                operands.push(value);
                at = end;
            }
            0..=27 => {
                let op = if b == 12 {
                    at += 1;
                    0x0C00 | u16::from(u8_at(d, at - 1)?)
                } else {
                    u16::from(b)
                };
                out.push((op, core::mem::take(&mut operands)));
            }
            32..=246 => operands.push(f64::from(b) - 139.0),
            247..=254 => {
                let low = i32::from(u8_at(d, at)?);
                at += 1;
                let high = i32::from(b);
                operands.push(f64::from(if b < 251 { (high - 247) * 256 + low + 108 } else { -(high - 251) * 256 - low - 108 }));
            }
            _ => return None,
        }
        if operands.len() > 513 {
            return None;
        }
    }
    Some(out)
}

/// An operator's `i`th operand.
fn operand(entries: &Dict, op: u16, i: usize) -> Option<f64> {
    entries.iter().find(|e| e.0 == op).and_then(|e| e.1.get(i).copied())
}

/// An operand that is an offset into the table.
fn offset(d: &[u8], value: f64) -> Option<usize> {
    (value >= 0.0 && value < d.len() as f64).then_some(value as usize)
}

/// What a charstring needs of its Private DICT.
#[derive(Clone, Copy, Debug, Default)]
struct Private {
    subrs: Option<Index>,
    default_width: f32,
    nominal_width: f32,
    /// `CFF2`: the set of deltas its charstrings blend with.
    vsindex: u16,
}

impl Private {
    /// The Private DICT a Top or Font DICT names (operator 18: its size
    /// and offset); the defaults of a DICT that names none.
    fn of(d: &[u8], entries: &Dict, wide: bool, left: &mut usize) -> Option<Private> {
        let (Some(size), Some(at)) = (operand(entries, 18, 0), operand(entries, 18, 1)) else { return Some(Private::default()) };
        let at = offset(d, at)?;
        let entries = dict(d.get(at..at.checked_add(offset(d, size)?)?)?, left)?;
        let subrs = match operand(&entries, 19, 0) {
            Some(relative) => Some(Index::parse(d, at.checked_add(offset(d, relative)?)?, wide)?),
            None => None,
        };
        let number = |op: u16| operand(&entries, op, 0).unwrap_or(0.0);
        Some(Private { subrs, default_width: number(20) as f32, nominal_width: number(21) as f32, vsindex: number(22) as u16 })
    }
}

/// The most Font DICTs of a font read (a CID-keyed `CFF ` has up to 256).
const MAX_FONT_DICTS: u32 = 1024;

/// A `CFF ` or `CFF2` table read: what running a glyph needs. It holds
/// places in the table, which every call is handed again.
#[derive(Clone, Debug)]
pub struct Cff {
    cff2: bool,
    charstrings: Index,
    global_subrs: Index,
    /// The Private DICT of each Font DICT (one in a name-keyed font).
    privates: Vec<Private>,
    /// Where FDSelect is, in a font with several Font DICTs.
    fd_select: Option<usize>,
    /// The charset: 0 to 2 a predefined one, else where it is.
    charset: usize,
    /// `CFF2`: the regions of each set of deltas (`vsindex`).
    regions: Vec<u16>,
}

impl Cff {
    /// The table `d` read, or None for one that is not CFF version 1 or
    /// 2 with Type 2 charstrings, or is malformed.
    pub fn parse(d: &[u8]) -> Option<Cff> {
        let (major, header) = (u8_at(d, 0)?, usize::from(u8_at(d, 2)?));
        let cff2 = major == 2;
        let (top, global_at) = match major {
            1 => {
                let names = Index::parse(d, header, false)?;
                let tops = Index::parse(d, names.end, false)?;
                let strings = Index::parse(d, tops.end, false)?;
                (tops.get(d, 0)?, strings.end)
            }
            2 => {
                let end = header.checked_add(be(d, 3, 2)? as usize)?;
                (d.get(header..end)?, end)
            }
            _ => return None,
        };
        let global_subrs = Index::parse(d, global_at, cff2)?;
        let mut left = limits::MAX_DICT_BYTES;
        let top = dict(top, &mut left)?;
        if operand(&top, 0x0C06, 0).is_some_and(|kind| kind != 2.0) {
            return None;
        }
        let charstrings = Index::parse(d, offset(d, operand(&top, 17, 0)?)?, cff2)?;
        let mut privates = Vec::new();
        let mut fd_select = None;
        match operand(&top, 0x0C24, 0) {
            Some(array) => {
                let fonts = Index::parse(d, offset(d, array)?, cff2)?;
                if fonts.count == 0 || fonts.count > MAX_FONT_DICTS {
                    return None;
                }
                for i in 0..fonts.count {
                    let font = dict(fonts.get(d, i)?, &mut left)?;
                    privates.push(Private::of(d, &font, cff2, &mut left)?);
                }
                fd_select = match operand(&top, 0x0C25, 0) {
                    Some(at) => Some(offset(d, at)?),
                    None => None,
                };
            }
            None => privates.push(Private::of(d, &top, cff2, &mut left)?),
        }
        let charset = match operand(&top, 15, 0) {
            Some(at) if !cff2 => offset(d, at)?,
            _ => 0,
        };
        let regions = match operand(&top, 24, 0) {
            Some(at) if cff2 => Self::regions(d, offset(d, at)?).unwrap_or_default(),
            _ => Vec::new(),
        };
        Some(Cff { cff2, charstrings, global_subrs, privates, fd_select, charset, regions })
    }

    /// How many regions each ItemVariationData of the VariationStore at
    /// `at` has (its two-byte length first).
    fn regions(d: &[u8], at: usize) -> Option<Vec<u16>> {
        let store = at + 2;
        let count = be(d, store + 6, 2)? as usize;
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let data = store.checked_add(be(d, store + 8 + i * 4, 4)? as usize)?;
            out.push(be(d, data.checked_add(4)?, 2)? as u16);
        }
        Some(out)
    }

    pub fn glyph_count(&self) -> u32 {
        self.charstrings.count
    }

    pub fn is_cff2(&self) -> bool {
        self.cff2
    }

    /// The Font DICT of a glyph (FDSelect formats 0 and 3, and `CFF2`'s 4).
    fn font_dict(&self, d: &[u8], glyph: u32) -> Option<usize> {
        let Some(at) = self.fd_select else { return Some(0) };
        // Ranges of glyphs, each with its first glyph and its Font DICT,
        // then the glyph after the last: the range that holds `glyph`.
        let ranges = |count_size: usize, fd_size: usize| {
            let count = be(d, at + 1, count_size)? as usize;
            let record = count_size + fd_size;
            let first = |i: usize| be(d, at + 1 + count_size + i * record, count_size);
            let (mut low, mut high) = (0usize, count);
            while low + 1 < high {
                let middle = (low + high) / 2;
                if first(middle)? <= glyph {
                    low = middle;
                } else {
                    high = middle;
                }
            }
            if count == 0 || first(low)? > glyph || first(low + 1)? <= glyph {
                return None;
            }
            be(d, at + 1 + count_size + low * record + count_size, fd_size).map(|fd| fd as usize)
        };
        match u8_at(d, at)? {
            0 => u8_at(d, at.checked_add(1 + glyph as usize)?).map(usize::from),
            3 => ranges(2, 1),
            4 => ranges(4, 2),
            _ => None,
        }
    }

    /// The glyph the charset gives the string `sid` (a glyph's name).
    fn glyph_of_sid(&self, d: &[u8], sid: u32) -> Option<u32> {
        let count = self.charstrings.count;
        if sid == 0 {
            return Some(0);
        }
        let at = match self.charset {
            // ISOAdobe: each glyph is the string of its number.
            0 => return (sid <= 228 && sid < count).then_some(sid),
            1 | 2 => return None,
            at => at,
        };
        let format = u8_at(d, at)?;
        let mut glyph = 1u32;
        let mut p = at + 1;
        while glyph < count {
            match format {
                0 => {
                    if be(d, p, 2)? == sid {
                        return Some(glyph);
                    }
                    glyph += 1;
                    p += 2;
                }
                1 | 2 => {
                    let (first, left) = (be(d, p, 2)?, be(d, p + 2, format as usize)?);
                    if sid >= first && sid - first <= left {
                        return Some(glyph + (sid - first)).filter(|&g| g < count);
                    }
                    glyph = glyph.checked_add(left + 1)?;
                    p += 2 + format as usize;
                }
                _ => return None,
            }
        }
        None
    }

    /// The glyph of a character code of Adobe's Standard Encoding, which
    /// `endchar` names an accented letter's two parts by.
    fn glyph_of_standard_code(&self, d: &[u8], code: u32) -> Option<u32> {
        // Runs of codes with the string of the first of each.
        const RUNS: [(u32, u32, u32); 16] = [
            (32, 126, 1),
            (161, 175, 96),
            (177, 180, 111),
            (182, 189, 115),
            (191, 191, 123),
            (193, 200, 124),
            (202, 203, 132),
            (205, 208, 134),
            (225, 225, 138),
            (227, 227, 139),
            (232, 235, 140),
            (241, 241, 144),
            (245, 245, 145),
            (248, 251, 146),
            (0, 0, 0),
            (0, 0, 0),
        ];
        let &(first, _, sid) = RUNS.iter().find(|&&(first, last, sid)| sid != 0 && (first..=last).contains(&code))?;
        self.glyph_of_sid(d, sid + code - first)
    }

    /// The glyph's contours and width; None for a glyph the font does not
    /// have or one whose charstring is malformed or over a limit. `d`:
    /// the table `parse` read.
    pub fn glyph(&self, d: &[u8], glyph: u16) -> Option<Glyph> {
        self.glyph_within(d, glyph, &mut Trace::new(&[], 0.0))
    }

    /// `glyph`, its cost counted in `trace`.
    fn glyph_within(&self, d: &[u8], glyph: u16, trace: &mut Trace) -> Option<Glyph> {
        let mut run = charstring::Run::new(self, d, trace);
        run.glyph(u32::from(glyph))?;
        let mut drawn = run.finish();
        if let Some((dx, dy, base, accent)) = drawn.accented {
            // `endchar` with four numbers: a base glyph and an accent
            // moved by (dx, dy), each drawn on its own; the accent's
            // contours first, as Windows hands them out (cff2443.c).
            let mut contours = Vec::new();
            for (part, (dx, dy)) in [(accent, (dx, dy)), (base, (0.0, 0.0))] {
                let mut run = charstring::Run::new(self, d, trace);
                run.glyph(self.glyph_of_standard_code(d, part)?)?;
                let moved = |p: Point| (p.0 + dx, p.1 + dy);
                contours.extend(run.finish().glyph.contours.into_iter().map(|c| Contour {
                    start: moved(c.start),
                    segments: c
                        .segments
                        .into_iter()
                        .map(|s| match s {
                            Segment::Line(p) => Segment::Line(moved(p)),
                            Segment::Cubic(a, b, p) => Segment::Cubic(moved(a), moved(b), moved(p)),
                        })
                        .collect(),
                }));
            }
            drawn.glyph.contours = contours;
        }
        let near = |s: &Segment| match *s {
            Segment::Line(p) => limits::near(p),
            Segment::Cubic(a, b, p) => limits::near(a) && limits::near(b) && limits::near(p),
        };
        drawn.glyph.contours.iter().all(|c| limits::near(c.start) && c.segments.iter().all(near)).then_some(drawn.glyph)
    }
}
