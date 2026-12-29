//! ID2D1RenderTarget::DrawTextLayout (#2909), as Scintilla draws its text:
//! the lines of OTW's IDWriteTextLayout, their glyphs rasterized and put
//! into the target as DrawGlyphRun puts a run. Lines' baselines are on
//! whole pixels unless D2D1_DRAW_TEXT_OPTIONS_NO_SNAP; underlines,
//! strikethroughs, drawing effects and inline objects are not drawn.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// D2D1_DRAW_TEXT_OPTIONS_NO_SNAP and _CLIP.
const NO_SNAP: u32 = 1;
const CLIP: u32 = 2;

/// DrawTextLayout(origin by value, layout, brush, options).
pub(super) fn draw_layout(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, target: &Target, a: &[u64]) {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let (origin, layout, brush, options) = if memory.is_arm64() {
        ((f32::from_bits(memory.xmm(0) as u32), f32::from_bits(memory.xmm(1) as u32)), arg(1), arg(2), arg(3) as u32)
    } else {
        ((f32::from_bits(arg(1) as u32), f32::from_bits((arg(1) >> 32) as u32)), arg(2), arg(3), arg(4) as u32)
    };
    let Some(Object::Brush { color, opacity, .. }) = object(ctx, brush) else { return };
    let Some((built, laid)) = super::super::text::built(ctx, memory, layout as u32) else {
        if traced() {
            eprintln!("[d2d] DrawTextLayout: {layout:#x} is no layout of OTW's");
        }
        return;
    };
    let mut target = target.clone();
    if options & CLIP != 0 {
        let box_of = [origin.0, origin.1, origin.0 + laid.max_width, origin.1 + laid.max_height];
        let mode = target.antialias;
        shapes::push_clip(&mut target, box_of, mode);
    }
    let ppd = target.dpi.0 / 96.0;
    let m = target.transform;
    for line in &built.typeset.lines {
        let mut baseline = origin.1 + line.top + line.baseline;
        if options & NO_SNAP == 0 && m[1] == 0.0 && m[3] != 0.0 {
            baseline = (((baseline * m[3] + m[5]) * ppd).round() / ppd - m[5]) / m[3];
        }
        // The line's clusters, those of one font and size drawn as one.
        let mut i = line.first;
        while i < line.shown {
            let Some(font) = built.glyphs[i].font.and_then(|f| built.fonts.get(f).cloned().flatten()) else {
                i += 1;
                continue;
            };
            let db = db_of(ctx, font.set);
            let data = face_data(ctx, &db, font.face);
            let mut glyphs = Vec::new();
            let mut j = i;
            while j < line.shown && built.glyphs[j].font == built.glyphs[i].font {
                let mut pen = origin.0 + line.xs[j - line.first];
                for (&glyph, &advance) in built.glyphs[j].glyphs.iter().zip(&built.glyphs[j].advances) {
                    let (x, y) = shapes::place(&target, (pen, baseline));
                    glyphs.push((glyph, x, y));
                    pen += advance;
                }
                j += 1;
            }
            let scale = font.size * ppd / data.units_per_em as f32;
            let s = [scale * m[0], -scale * m[1], -scale * m[2], scale * m[3]];
            let rendered = fonts::render_at(&data, &glyphs, s, &[]);
            paint_coverage(ctx, memory, this, &target, rendered, color, opacity);
            i = j;
        }
    }
}
