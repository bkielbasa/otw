//! Driver strings (GdipDrawDriverString, GdipMeasureDriverString and
//! their metafile record): glyphs the program places itself, each on its
//! baseline, with no layout, wrapping or font linking.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::geom::{Pt, RectF};
use super::text::{design_metrics, Placed, TextFont};

/// The text holds characters, not glyph indices.
pub const CMAP_LOOKUP: u32 = 1;
/// Only the first position is given; the font's advances give the rest.
pub const REALIZED_ADVANCE: u32 = 4;
/// Most characters taken of one string.
pub const MOST: usize = 1 << 16;

fn advance(font: &TextFont, glyph: u16) -> f32 {
    font.base.data.horizontal(glyph).0 as f32 * font.em / font.base.data.units_per_em.max(1) as f32
}

/// How many positions a string of `count` characters comes with.
pub fn positions_of(count: usize, options: u32) -> usize {
    if options & REALIZED_ADVANCE != 0 {
        count.min(1)
    } else {
        count
    }
}

/// The glyphs of `codes` where `positions` put them.
pub fn place(font: &TextFont, codes: &[u16], positions: &[Pt], options: u32) -> Vec<Placed> {
    let mut glyphs = Vec::with_capacity(codes.len());
    let mut pen = positions.first().copied().unwrap_or_default();
    for (i, &code) in codes.iter().enumerate() {
        let at = if options & REALIZED_ADVANCE != 0 {
            pen
        } else if let Some(&p) = positions.get(i) {
            p
        } else {
            break;
        };
        let glyph = if options & CMAP_LOOKUP != 0 { font.base.glyph(u32::from(code)) } else { code };
        glyphs.push(Placed { font: 0, glyph, x: at.0, y: at.1 });
        pen = (at.0 + advance(font, glyph), at.1);
    }
    glyphs
}

/// The box round the placed glyphs' cells: from each origin its advance
/// across, the family's cell ascent above the baseline and descent below.
/// (Not measured on Windows.)
pub fn bounds(font: &TextFont, glyphs: &[Placed]) -> RectF {
    let (em, ascent, descent, _) = design_metrics(&font.base.data);
    let (ascent, descent) = (ascent * font.em / em, descent * font.em / em);
    let mut all: Option<(f32, f32, f32, f32)> = None;
    for g in glyphs {
        let cell = (g.x, g.y - ascent, g.x + advance(font, g.glyph), g.y + descent);
        all = Some(match all {
            None => cell,
            Some(a) => (a.0.min(cell.0), a.1.min(cell.1), a.2.max(cell.2), a.3.max(cell.3)),
        });
    }
    all.map_or_else(RectF::default, |(l, t, r, b)| RectF::new(l, t, r - l, b - t))
}
