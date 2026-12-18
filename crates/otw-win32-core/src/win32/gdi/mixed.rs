//! Wide text in a bitmap face that lacks some of its characters (#708).
//!
//! OTW's bitmap faces (the System font, MS Sans Serif, MS Shell Dlg: the
//! stock fonts, `gfx`) have the code page's characters alone. A line of
//! TextOutW, ExtTextOutW or DrawTextW with others in it ("Żółw ąę 😀 漢字")
//! keeps the face for every character it has, and takes the rest one by
//! one from TrueType fonts, as Windows' font linking does: DejaVu Sans
//! first (the bitmap faces past 13, 16 and 20 pixels are rendered from
//! it), then the fonts linked to it (`fontlink`: Droid Sans Fallback,
//! Nanum Gothic, Noto Emoji), sized to the face's cell and set on its
//! baseline. A character no font has is DejaVu Sans' missing glyph (a
//! box), never '?'. The shell draws its own text the same way
//! (src/shell/glyphs.rs).
//!
//! What is measured is what is drawn: GetTextExtentPoint32W,
//! GetTextExtentExPointW, GetCharacterPlacementW and DrawTextW's lines
//! take each character's advance from the font it is drawn in, and
//! ExtTextOutW's lpDx places the characters of both kinds.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    fontlink,
    gdi::{self, DcAttrs, LogFont},
    gfx::{self, FontFace, Rect, Target},
    ttfont::{self, Font},
    unicode, ApiContext, GuestMemory,
};

/// The family the characters a bitmap face lacks are drawn in first.
pub const FIRST: &str = "DejaVu Sans";

/// The bitmap faces' byte for a character, when they have it: the code
/// page's characters, which come back from their byte as themselves.
pub fn bitmap_byte(code: u32) -> Option<u8> {
    if code > 0xFFFF || code == 0xFEFF {
        return None;
    }
    let byte = unicode::ansi_byte(code as u16);
    (unicode::ansi_to_wide(&[byte]) == [code as u16]).then_some(byte)
}

/// Whether wide text has a character the bitmap faces lack.
pub fn lacks(units: &[u16]) -> bool {
    fontlink::code_points(units).into_iter().any(|(_, code)| bitmap_byte(code).is_none())
}

/// What a character of the line is drawn with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece {
    /// The bitmap face's glyph of this byte.
    Bitmap(u8),
    /// A TrueType glyph: of `Mixed::fonts[font]`.
    Outline { font: usize, glyph: u16 },
    /// Nothing (a joiner or selector no font draws).
    Nothing,
}

/// A line laid out: each character's piece, the code unit it starts at
/// and its advance (SetTextCharacterExtra's space included).
pub struct Mixed {
    pub fonts: Vec<Font>,
    pub pieces: Vec<Piece>,
    pub starts: Vec<usize>,
    pub advances: Vec<i32>,
    /// The code units laid out.
    pub units: usize,
}

impl Mixed {
    pub fn width(&self) -> i32 {
        self.advances.iter().sum()
    }

    /// Each code unit's advance (the second of a surrogate pair: none), as
    /// GetTextExtentExPoint and GetCharacterPlacement report them.
    pub fn unit_advances(&self) -> Vec<i32> {
        let mut out = vec![0; self.units];
        for (&start, &advance) in self.starts.iter().zip(&self.advances) {
            out[start] = advance;
        }
        out
    }
}

/// The TrueType font the characters `face` lacks start from: DejaVu Sans,
/// its cell the face's, upright or italic and bold as the font asks.
pub fn fallback_logfont(face: &FontFace, lf: &LogFont) -> LogFont {
    LogFont {
        height: face.height,
        width: 0,
        escapement: 0,
        weight: if face.bold || lf.weight >= 600 { 700 } else { 400 },
        italic: lf.italic,
        underline: false,
        strike: false,
        charset: 0,
        pitch: 0,
        quality: lf.quality,
        face: FIRST.as_bytes().to_vec(),
    }
}

/// `units` laid out in `face`, what it lacks from TrueType (`FIRST` and
/// the fonts linked to it).
pub fn layout(ctx: &ApiContext, face: &FontFace, lf: &LogFont, char_extra: i32, units: &[u16]) -> Mixed {
    layout_linked(face, lf, char_extra, units, |fallback| {
        let base = Font::realize(&ctx.shared.borrow().ttfont, fallback)?;
        Some(ttfont::link_with(ctx, fallback, &base, units, true))
    })
}

/// `layout` by code that holds the process's state (a window frame
/// painted under its lock, #727): the linked fonts read while holding it.
pub fn layout_in(shared: &crate::win32::SharedState, face: &FontFace, lf: &LogFont, char_extra: i32, units: &[u16]) -> Mixed {
    layout_linked(face, lf, char_extra, units, |fallback| {
        let base = Font::realize(&shared.ttfont, fallback)?;
        Some(ttfont::link_text_as(crate::win32::fonts::db(), &shared.ttfont, fallback, &base, units, true))
    })
}

fn layout_linked(face: &FontFace, lf: &LogFont, char_extra: i32, units: &[u16], link: impl FnOnce(&LogFont) -> Option<ttfont::Linked>) -> Mixed {
    let points = fontlink::code_points(units);
    let mut mixed = Mixed { fonts: Vec::new(), pieces: Vec::new(), starts: Vec::new(), advances: Vec::new(), units: units.len() };
    let fallback = fallback_logfont(face, lf);
    let linked = lacks(units).then(|| link(&fallback)).flatten();
    if let Some(linked) = &linked {
        mixed.fonts = linked.fonts.clone();
    }
    for (k, &(start, code)) in points.iter().enumerate() {
        mixed.starts.push(start);
        if let Some(byte) = bitmap_byte(code) {
            mixed.pieces.push(Piece::Bitmap(byte));
            mixed.advances.push(face.advance(byte) + char_extra);
            continue;
        }
        let Some(g) = linked.as_ref().map(|l| l.glyphs[k]) else {
            // No TrueType font at all: the face's '?' cell.
            mixed.pieces.push(Piece::Bitmap(b'?'));
            mixed.advances.push(face.advance(b'?') + char_extra);
            continue;
        };
        if !g.visible {
            mixed.pieces.push(Piece::Nothing);
            mixed.advances.push(0);
            continue;
        }
        mixed.pieces.push(Piece::Outline { font: g.font, glyph: g.glyph });
        mixed.advances.push(mixed.fonts[g.font].advance(g.glyph) + char_extra);
    }
    mixed
}

/// The DC's bitmap face, its LOGFONT and attributes.
fn dc_face(ctx: &ApiContext, hdc: u32) -> Option<(&'static FontFace, LogFont, DcAttrs)> {
    let shared = ctx.shared.borrow();
    let attrs = shared.gdi.dcs.get(&hdc)?.attrs.clone();
    let lf = shared.gdi.font(attrs.font);
    Some((lf.face(), lf, attrs))
}

/// `units` laid out in the DC's bitmap face.
pub fn layout_on_dc(ctx: &ApiContext, hdc: u32, units: &[u16]) -> Option<(Mixed, &'static FontFace)> {
    let (face, lf, attrs) = dc_face(ctx, hdc)?;
    Some((layout(ctx, face, &lf, attrs.char_extra, units), face))
}

/// Each code unit's advance in the DC's bitmap face and its cell height.
pub fn advances_on_dc(ctx: &ApiContext, hdc: u32, units: &[u16]) -> Option<(Vec<i32>, i32)> {
    let (mixed, face) = layout_on_dc(ctx, hdc, units)?;
    Some((mixed.unit_advances(), face.height))
}

/// Draw a laid out line, its cell's top left at device (x, y), each
/// piece `step` after the one before (its advance, or lpDx's).
#[allow(clippy::too_many_arguments)]
pub fn draw(target: &mut Target<'_>, face: &FontFace, mixed: &Mixed, x: i32, y: i32, steps: &[i32], color: gfx::Rgb, antialias: bool) {
    let baseline = (y + face.ascent) as f32;
    let mut pen = x;
    for (piece, &step) in mixed.pieces.iter().zip(steps) {
        match *piece {
            Piece::Bitmap(byte) => {
                gfx::draw_text(target, face, pen, y, &[byte], color, false);
            }
            Piece::Outline { font, glyph } => {
                let contours = ttfont::glyph_at(&mixed.fonts[font], glyph, pen as f32, baseline);
                ttfont::each_coverage(&contours, |px, py, alpha| {
                    if alpha == 0 || !target.clip.contains(px, py) {
                        return;
                    }
                    let value = if !antialias || alpha == 255 {
                        if !antialias && alpha < 128 {
                            return;
                        }
                        color
                    } else {
                        let Some(under) = target.surface.get(px, py) else { return };
                        let a = alpha as u32;
                        let mix = |shift: u32| ((((color >> shift) & 0xFF) * a + ((under >> shift) & 0xFF) * (255 - a) + 127) / 255) << shift;
                        mix(16) | mix(8) | mix(0)
                    };
                    target.surface.put(px, py, value);
                });
            }
            Piece::Nothing => {}
        }
        pen += step;
    }
}

/// ExtTextOutW (and TextOutW) in the DC's bitmap face with text past it:
/// aligned, filled and clipped as the face's own text is (`gdi`'s
/// ExtTextOutA), `dx` per code unit.
#[allow(clippy::too_many_arguments)]
pub fn text_out(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, options: u32, rect: Option<Rect>, units: &[u16], dx: Option<&[i32]>) -> u32 {
    out(ctx, memory, hdc, x, y, options, rect, units, dx, true)
}

/// A line of USER's text functions (DrawTextW) at a logical point, the
/// top left of its cell, whatever the DC's alignment; clipped to `clip`.
pub fn line(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, units: &[u16], clip: Option<Rect>) {
    let options = if clip.is_some() { ttfont::ETO_CLIPPED } else { 0 };
    out(ctx, memory, hdc, x, y, options, clip, units, None, false);
}

#[allow(clippy::too_many_arguments)]
fn out(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, options: u32, rect: Option<Rect>, units: &[u16], dx: Option<&[i32]>, aligned: bool) -> u32 {
    let Some((mixed, face)) = layout_on_dc(ctx, hdc, units) else { return 0 };
    let steps: Vec<i32> = match dx {
        Some(dx) => ttfont::glyph_dx(dx, &mixed.starts, units.len(), false),
        None => mixed.advances.clone(),
    };
    let width: i32 = steps.iter().sum();
    let mut new_pos = None;
    gdi::with_dc(ctx, memory, hdc, |target, dctx| {
        let align = if aligned { dctx.attrs.text_align } else { 0 };
        let (lx, ly) = if align & 1 != 0 { dctx.attrs.pos } else { (x, y) };
        let (mut sx, mut sy) = dctx.pt(lx, ly);
        match align & 6 {
            2 => sx -= width,
            6 => sx -= width / 2,
            _ => {}
        }
        match align & 24 {
            8 => sy -= face.height,
            24 => sy -= face.ascent,
            _ => {}
        }
        let opaque = rect.filter(|_| options & ttfont::ETO_OPAQUE != 0);
        if let Some(r) = opaque {
            target.fill_rect(dctx.rect(r.left, r.top, r.right, r.bottom), &gfx::Fill::Solid(dctx.bk_color()), gfx::R2_COPYPEN, (0, 0), dctx.mono);
        } else if dctx.attrs.bk_mode == 2 {
            target.fill_rect(Rect::new(sx, sy, sx + width, sy + face.height), &gfx::Fill::Solid(dctx.bk_color()), gfx::R2_COPYPEN, (0, 0), dctx.mono);
        }
        let clip = match rect.filter(|_| options & ttfont::ETO_CLIPPED != 0) {
            Some(r) => target.clip.intersect_rect(&dctx.rect(r.left, r.top, r.right, r.bottom)),
            None => target.clip.clone(),
        };
        let mut sub = Target { surface: target.surface, clip: &clip };
        let color = dctx.text_color();
        draw(&mut sub, face, &mixed, sx, sy, &steps, color, dctx.font.quality != 3);
        if dctx.font.underline {
            let uy = sy + face.ascent + 1;
            for px in sx..sx + width {
                sub.plot(px, uy, color, gfx::R2_COPYPEN);
            }
        }
        if dctx.font.strike {
            let ky = sy + face.ascent * 2 / 3;
            for px in sx..sx + width {
                sub.plot(px, ky, color, gfx::R2_COPYPEN);
            }
        }
        if align & 1 != 0 {
            new_pos = Some((lx + width, ly));
        }
    });
    if let Some(pos) = new_pos {
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.pos = pos;
        }
    }
    1
}

#[cfg(test)]
mod tests;
