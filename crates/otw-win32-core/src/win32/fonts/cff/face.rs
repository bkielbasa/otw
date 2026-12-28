//! What a face keeps of its CFF outlines (`FaceData::parse`), and what
//! `FaceData` answers from them: a glyph's contours as the points every
//! caller of `outline` takes, its box, and its own lines and cubics for
//! the callers that hand out curves as the font has them (GDI's
//! GetGlyphOutline, DirectWrite's geometry sink).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;
use std::sync::Mutex;

use super::{quads, Cff, Contour, Glyph};
use crate::win32::fonts::limits::Trace;
use crate::win32::fonts::FaceData;

/// A glyph's box in font units: x min, y min, x max, y max.
type Box = (i16, i16, i16, i16);

pub struct Outlines {
    font: Cff,
    /// The table in the file: where it starts and its length.
    table: (usize, usize),
    /// The boxes of the glyphs asked about so far.
    boxes: Mutex<HashMap<u16, Box>>,
}

impl Outlines {
    /// The CFF outlines of the face with `tables` in `data`: none for a
    /// face with TrueType outlines, without a `CFF ` or `CFF2` table, or
    /// with a malformed one.
    pub fn of(data: &[u8], tables: &HashMap<[u8; 4], (usize, usize)>) -> Option<Outlines> {
        if tables.contains_key(b"glyf") {
            return None;
        }
        let table = *tables.get(b"CFF ").or_else(|| tables.get(b"CFF2"))?;
        let font = Cff::parse(data.get(table.0..table.0.checked_add(table.1)?)?)?;
        Some(Outlines { font, table, boxes: Mutex::new(HashMap::new()) })
    }

    fn bytes<'a>(&self, data: &'a [u8]) -> &'a [u8] {
        data.get(self.table.0..self.table.0 + self.table.1).unwrap_or(&[])
    }

    /// The glyph as its charstring draws it; none for a glyph the font
    /// lacks or a malformed charstring.
    pub fn glyph(&self, data: &[u8], glyph: u16) -> Option<Glyph> {
        self.font.glyph(self.bytes(data), glyph)
    }

    pub fn is_cff2(&self) -> bool {
        self.font.is_cff2()
    }

    /// The glyph's box (`quads::bounds`), outwards to whole units.
    pub fn bounds(&self, data: &[u8], glyph: u16) -> Box {
        if let Some(&known) = self.boxes.lock().expect("cff boxes").get(&glyph) {
            return known;
        }
        let whole = |v: f32| v.clamp(-32768.0, 32767.0) as i16;
        let found = self
            .glyph(data, glyph)
            .and_then(|g| quads::bounds(&g.contours))
            .map_or((0, 0, 0, 0), |b| (whole(b.0.floor()), whole(b.1.floor()), whole(b.2.ceil()), whole(b.3.ceil())));
        self.boxes.lock().expect("cff boxes").insert(glyph, found);
        found
    }

    /// The glyph's contours as points with on-curve flags, through `m`,
    /// added to `out`. `snap`: 0, in font units; else the 64ths of a
    /// pixel in a unit, each point rounded to a whole 64th before `m`
    /// (as `FaceData::outline_in_64ths` asks). The snap and what the glyph
    /// may cost are `trace`'s.
    pub(in crate::win32::fonts) fn outline_into(&self, data: &[u8], glyph: u16, m: [f32; 6], trace: &mut Trace, out: &mut Vec<Vec<(f32, f32, bool)>>) {
        let snap = trace.snap;
        let Some(drawn) = self.font.glyph_within(self.bytes(data), glyph, trace) else { return trace.refuse() };
        let snapped = |v: f32| if snap > 0.0 { (f64::from(v) * snap + 0.5).floor() as f32 } else { v };
        for contour in quads::quadratic(&drawn.contours) {
            out.push(
                contour
                    .into_iter()
                    .map(|(x, y, on)| {
                        let (x, y) = (snapped(x), snapped(y));
                        (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5], on)
                    })
                    .collect(),
            );
        }
    }
}

impl crate::win32::fonts::FontDb {
    /// Whether `face`'s font has CFF outlines, from its table directory
    /// (a TrueType font's file is not read for it).
    pub fn has_cff_outlines(&self, face: usize) -> bool {
        self.table(face, b"CFF ").is_some() || self.table(face, b"CFF2").is_some()
    }
}

impl FaceData {
    /// Whether the face's outlines are CFF ones (an OpenType font with a
    /// `CFF ` or `CFF2` table, PostScript outlines to Windows).
    pub fn is_cff(&self) -> bool {
        self.cff.is_some()
    }

    /// The glyph's own lines and cubic Béziers in font units (x right, y
    /// up), as the font's charstring draws them; None for a face with
    /// TrueType outlines.
    pub fn cubic_outline(&self, glyph: u16) -> Option<Vec<Contour>> {
        let cff = self.cff.as_ref()?;
        Some(cff.glyph(&self.data, glyph).map(|g| g.contours).unwrap_or_default())
    }

    /// The advance width the glyph's charstring names, where the face has
    /// CFF outlines that name widths (`CFF2` leaves them to `hmtx`).
    pub fn cff_width(&self, glyph: u16) -> Option<f32> {
        self.cff.as_ref()?.glyph(&self.data, glyph)?.width
    }
}
