//! The shell's text: drawn and measured as Unicode (#686).
//!
//! The shell keeps its strings as UTF-8 and draws them here, never through
//! the ANSI code page. A character the code page has (ASCII, Latin-1, the
//! few Windows-1252 letters and OTW's symbols, `unicode::SYMBOLS`) keeps
//! the bitmap face the shell has always drawn it in, pixel for pixel; any
//! other is drawn from OTW's TrueType fonts (`fonts/`, C:\WINDOWS\FONTS):
//! DejaVu Sans first (the bitmap faces past 13, 16 and 20 pixels are
//! rendered from it, so its letters sit well beside theirs), then the
//! fonts GDI links to it (`fontlink`: Droid Sans Fallback, Nanum Gothic,
//! Noto Emoji), sized to the bitmap face's cell and smoothed onto what is
//! under them. A character no font has is a box, as Windows draws a
//! missing glyph, never '?'.
//!
//! Text is taken a grapheme at a time ([`graphemes`]): a letter and its
//! combining marks, an emoji with its variation selector, skin tone or
//! joined parts, a flag's two letters are one, so cutting text to a width
//! ([`fit`], with "…") or breaking it into lines ([`wrap`]) never splits
//! one, and a text box's caret steps over it whole.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use crate::win32::fonts::{self, Rendered};
use crate::win32::gfx::{self, FontFace, Rect, Rgb};
use crate::win32::user::Painter;
use crate::win32::{fontlink, unicode};

/// The ellipsis a cut text ends with (the bitmap faces draw it).
pub const ELLIPSIS: &str = "\u{2026}";

/// The family the characters the code page lacks are drawn in, before the
/// fonts linked to it.
const FIRST: &str = "DejaVu Sans";

// ── Graphemes ────────────────────────────────────────────────────────────

/// Combining marks: drawn over the letter before them.
pub(crate) use crate::win32::collate::combining;

/// What joins the character before it without a glyph of its own: zero
/// width joiners, variation selectors, emoji skin tones, tag characters.
fn modifier(code: u32) -> bool {
    matches!(code, 0x200C | 0x200D | 0xFE00..=0xFE0F | 0x1F3FB..=0x1F3FF | 0xE0020..=0xE007F | 0xE0100..=0xE01EF)
}

fn regional(code: u32) -> bool {
    (0x1F1E6..=0x1F1FF).contains(&code)
}

/// Where each grapheme of `text` ends after `start` (a simplified form of
/// Unicode's extended grapheme clusters: CR LF, combining marks,
/// modifiers, what a zero width joiner joins, and regional indicator
/// pairs).
fn cluster_end(text: &str, start: usize) -> usize {
    let mut chars = text[start..].char_indices().map(|(i, c)| (start + i, c));
    let Some((_, first)) = chars.next() else { return start };
    let mut prev = first as u32;
    let mut regionals = u32::from(regional(prev));
    let mut end = start + first.len_utf8();
    for (at, c) in chars {
        let code = c as u32;
        let joins = (prev == 0x0D && code == 0x0A)
            || combining(code)
            || modifier(code)
            || prev == 0x200D
            || (regional(code) && regionals % 2 == 1);
        if !joins || prev == 0x0A {
            break;
        }
        if regional(code) {
            regionals += 1;
        }
        prev = code;
        end = at + c.len_utf8();
    }
    end
}

/// `text`'s graphemes, in order.
pub fn graphemes(text: &str) -> Graphemes<'_> {
    Graphemes { text, at: 0 }
}

pub struct Graphemes<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Iterator for Graphemes<'a> {
    type Item = &'a str;
    fn next(&mut self) -> Option<&'a str> {
        if self.at >= self.text.len() {
            return None;
        }
        let end = cluster_end(self.text, self.at);
        let piece = &self.text[self.at..end];
        self.at = end;
        Some(piece)
    }
}

/// The grapheme boundary before `at` (a byte offset at a boundary).
pub fn prev_boundary(text: &str, at: usize) -> usize {
    let mut last = 0;
    let mut pos = 0;
    while pos < at.min(text.len()) {
        last = pos;
        pos = cluster_end(text, pos);
    }
    last
}

/// The grapheme boundary after `at`.
pub fn next_boundary(text: &str, at: usize) -> usize {
    if at >= text.len() {
        return text.len();
    }
    // `at` may sit inside a grapheme: go from the start of the one it is in.
    let mut pos = 0;
    while pos <= at {
        let end = cluster_end(text, pos);
        if end > at {
            return end;
        }
        pos = end;
    }
    text.len()
}

/// Whether `at` is a grapheme boundary of `text`.
pub fn is_boundary(text: &str, at: usize) -> bool {
    let mut pos = 0;
    while pos < at.min(text.len()) {
        pos = cluster_end(text, pos);
    }
    pos == at
}

// ── Laying out ───────────────────────────────────────────────────────────

/// One glyph of a line, its pen position from the line's start.
#[derive(Clone, Debug, PartialEq)]
enum Glyph {
    /// A byte of the bitmap face.
    Bitmap(u8),
    /// A TrueType glyph: the font database's face, glyph id, em in
    /// sixteenths of a pixel.
    Outline { face: usize, glyph: u16, em16: u32 },
    /// No font has the character: a box `advance` wide.
    Missing,
}

/// The bitmap face's byte for `c`, when the code page has it (and it
/// stands for `c`, not for one of OTW's symbols in a byte Latin-1 leaves
/// to control characters).
fn bitmap_byte(c: char) -> Option<u8> {
    let code = c as u32;
    if code > 0xFFFF {
        return None;
    }
    let byte = unicode::ansi_byte(code as u16);
    (unicode::ansi_to_wide(&[byte]) == [code as u16]).then_some(byte)
}

/// The face of `family` closest to the weight.
fn family_face(db: &fonts::FontDb, family: &str, bold: bool) -> Option<usize> {
    let index = db.family_index(family)?;
    db.best_match(index, if bold { 700 } else { 400 }, 5, 0)
}

/// The font database face and glyph that draw `code` (DejaVu Sans, then
/// the fonts linked to it), remembered.
fn find_glyph(code: u32, bold: bool) -> Option<(usize, u16)> {
    static FOUND: OnceLock<Mutex<HashMap<(u32, bool), Option<(usize, u16)>>>> = OnceLock::new();
    let found = FOUND.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(hit) = found.lock().unwrap_or_else(|p| p.into_inner()).get(&(code, bold)) {
        return *hit;
    }
    let db = fonts::db();
    let mut chain = vec![FIRST];
    chain.extend(fontlink::links(FIRST, false));
    let hit = chain.into_iter().find_map(|family| {
        let face = family_face(db, family, bold)?;
        let data = db.face_data(face);
        fontlink::covers(family, &data, code).then(|| (face, data.glyph_index(code)))
    });
    found.lock().unwrap_or_else(|p| p.into_inner()).insert((code, bold), hit);
    hit
}

/// A TrueType face's em (sixteenths of a pixel) for a bitmap face's cell:
/// the face's own cell (its Windows ascent and descent) as tall as it.
fn em16(db: &fonts::FontDb, face: usize, cell: i32) -> u32 {
    let info = &db.faces[face];
    let upem = f32::from(info.units_per_em.max(1));
    let cell_units = f32::from(info.win_ascent) + f32::from(info.win_descent);
    let cell_units = if cell_units > 0.0 { cell_units } else { upem * 1.2 };
    ((cell as f32 * upem / cell_units) * 16.0 + 0.5) as u32
}

fn outline_advance(face: usize, glyph: u16, em16: u32) -> i32 {
    let db = fonts::db();
    let data = db.face_data(face);
    let upem = f32::from(data.units_per_em.max(1));
    let (advance, _) = data.horizontal(glyph);
    (f32::from(advance) * em16 as f32 / 16.0 / upem + 0.5) as i32
}

/// How wide a missing glyph's box is in a face.
fn missing_advance(face: &FontFace) -> i32 {
    (face.height * 6 / 10).max(4)
}

/// `text` as glyphs with their advances, in `face` and the fonts that
/// fill in for it.
fn layout(face: &FontFace, text: &str) -> Vec<(Glyph, i32)> {
    let mut out = Vec::with_capacity(text.len());
    for cluster in graphemes(text) {
        let mut after_joiner = false;
        for (index, c) in cluster.chars().enumerate() {
            let code = c as u32;
            if index > 0 && (after_joiner || modifier(code)) {
                // A joined sequence is drawn as its first part (no font
                // here joins it), and modifiers have no glyph.
                after_joiner |= code == 0x200D;
                continue;
            }
            if let Some(byte) = bitmap_byte(c).filter(|_| index == 0 || !combining(code)) {
                out.push((Glyph::Bitmap(byte), face.advance(byte)));
                continue;
            }
            if fontlink::invisible(code) && index == 0 && code >= 0x20 {
                continue;
            }
            match find_glyph(code, face.bold) {
                Some((f, glyph)) => {
                    let em16 = em16(fonts::db(), f, face.height);
                    let advance = if index > 0 && combining(code) { 0 } else { outline_advance(f, glyph, em16) };
                    out.push((Glyph::Outline { face: f, glyph, em16 }, advance));
                }
                None if index > 0 && combining(code) => {}
                None => out.push((Glyph::Missing, missing_advance(face))),
            }
        }
    }
    out
}

/// A glyph drawn with its pen at (0, baseline 0), remembered.
fn rendered(face: usize, glyph: u16, em16: u32) -> Arc<Rendered> {
    static CACHE: OnceLock<Mutex<HashMap<(usize, u16, u32), Arc<Rendered>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(hit) = cache.lock().unwrap_or_else(|p| p.into_inner()).get(&(face, glyph, em16)) {
        return hit.clone();
    }
    let data = fonts::db().face_data(face);
    let scale = em16 as f32 / 16.0 / f32::from(data.units_per_em.max(1));
    let drawn = Arc::new(fonts::render(&data, &[(glyph, 0.0, 0.0)], [scale, 0.0, 0.0, scale]));
    let mut cache = cache.lock().unwrap_or_else(|p| p.into_inner());
    if cache.len() > 2048 {
        cache.clear();
    }
    cache.insert((face, glyph, em16), drawn.clone());
    drawn
}

fn blend(fg: Rgb, bg: Rgb, coverage: u8) -> Rgb {
    let c = u32::from(coverage);
    let mix = |shift: u32| {
        let (f, b) = ((fg >> shift) & 0xFF, (bg >> shift) & 0xFF);
        ((f * c + b * (255 - c) + 127) / 255) << shift
    };
    mix(16) | mix(8) | mix(0)
}

#[cfg(test)]
::std::thread_local! {
    /// How many glyphs this test's thread drew (what a frame costs,
    /// counted: #2517).
    pub(crate) static DRAWN: ::core::cell::Cell<usize> = const { ::core::cell::Cell::new(0) };
}

fn draw_glyphs(p: &mut Painter<'_>, face: &FontFace, x: i32, y: i32, glyphs: &[(Glyph, i32)], color: Rgb) -> i32 {
    #[cfg(test)]
    DRAWN.set(DRAWN.get() + glyphs.len());
    let mut pen = x;
    for (glyph, advance) in glyphs {
        match glyph {
            Glyph::Bitmap(byte) => {
                p.text_in(face, pen, y, &[*byte], color);
            }
            Glyph::Outline { face: f, glyph, em16 } => {
                let drawn = rendered(*f, *glyph, *em16);
                let width = (drawn.right - drawn.left).max(0);
                let (left, top) = (pen + drawn.left, y + face.ascent + drawn.top);
                for (row, line) in drawn.coverage.chunks(width.max(1) as usize).enumerate() {
                    for (col, &cover) in line.iter().enumerate() {
                        if cover == 0 {
                            continue;
                        }
                        let (px, py) = (left + col as i32, top + row as i32);
                        let colour = if cover == 255 {
                            color
                        } else {
                            match p.surface.get(px + p.ox, py + p.oy) {
                                Some(under) => blend(color, under, cover),
                                None => continue,
                            }
                        };
                        p.pixel(px, py, colour);
                    }
                }
            }
            Glyph::Missing => {
                let top = y + (face.ascent - face.ascent * 3 / 4).max(1);
                p.outline(Rect::new(pen + 1, top, pen + advance - 1, y + face.ascent), color);
            }
        }
        pen += advance;
    }
    pen - x
}

// ── Drawing and measuring ────────────────────────────────────────────────

/// The shell's text on a painter, as Unicode.
pub trait Draw {
    /// Text in the 13-pixel face. Returns its width.
    fn utext(&mut self, x: i32, y: i32, text: &str, color: Rgb, bold: bool) -> i32;
    /// Text in the face nearest `height` pixels. Returns its width.
    fn utext_sized(&mut self, x: i32, y: i32, text: &str, color: Rgb, bold: bool, height: i32) -> i32;
    /// Text in a given bitmap face (and the fonts that fill in for it).
    fn utext_in(&mut self, face: &FontFace, x: i32, y: i32, text: &str, color: Rgb) -> i32;
    /// Text with `&` mnemonics underlined (13 pixels).
    fn umnemonic(&mut self, x: i32, y: i32, text: &str, color: Rgb) -> i32;
    /// Text with `&` mnemonics underlined, in a given face.
    fn umnemonic_in(&mut self, face: &FontFace, x: i32, y: i32, text: &str, color: Rgb) -> i32;
}

impl Draw for Painter<'_> {
    fn utext(&mut self, x: i32, y: i32, text: &str, color: Rgb, bold: bool) -> i32 {
        self.utext_in(gfx::pick_face(13, bold), x, y, text, color)
    }

    fn utext_sized(&mut self, x: i32, y: i32, text: &str, color: Rgb, bold: bool, height: i32) -> i32 {
        self.utext_in(gfx::pick_face(height, bold), x, y, text, color)
    }

    fn utext_in(&mut self, face: &FontFace, x: i32, y: i32, text: &str, color: Rgb) -> i32 {
        // Zoomed (#1802): in the face the zoom's size, at its place on the
        // screen; the width given back at 100 %.
        if self.zoom.active() {
            let (zoom, face) = (self.zoom, self.zoom.face(face).unwrap_or(face));
            let w = self.unzoomed(|p| p.utext_in(face, zoom.map_x(x), zoom.map_y(y), text, color));
            return zoom.width_back(w);
        }
        let glyphs = layout(face, text);
        draw_glyphs(self, face, x, y, &glyphs, color)
    }

    fn umnemonic(&mut self, x: i32, y: i32, text: &str, color: Rgb) -> i32 {
        self.umnemonic_in(gfx::pick_face(13, false), x, y, text, color)
    }

    fn umnemonic_in(&mut self, face: &FontFace, x: i32, y: i32, text: &str, color: Rgb) -> i32 {
        if self.zoom.active() {
            let (zoom, face) = (self.zoom, self.zoom.face(face).unwrap_or(face));
            let w = self.unzoomed(|p| p.umnemonic_in(face, zoom.map_x(x), zoom.map_y(y), text, color));
            return zoom.width_back(w);
        }
        let mut pen = x;
        let mut rest = text;
        while !rest.is_empty() {
            match rest.find('&') {
                Some(at) if at + 1 < rest.len() => {
                    pen += self.utext_in(face, pen, y, &rest[..at], color);
                    let after = &rest[at + 1..];
                    let end = cluster_end(after, 0);
                    let marked = &after[..end];
                    let w = width_in(face, marked);
                    if marked != "&" {
                        self.hline(pen, pen + w, y + face.ascent + 1, color);
                    }
                    self.utext_in(face, pen, y, marked, color);
                    pen += w;
                    rest = &after[end..];
                }
                _ => {
                    pen += self.utext_in(face, pen, y, rest, color);
                    rest = "";
                }
            }
        }
        pen - x
    }
}

/// The width of text in a bitmap face (and the fonts that fill in).
pub fn width_in(face: &FontFace, text: &str) -> i32 {
    layout(face, text).iter().map(|(_, advance)| advance).sum()
}

/// The width of text in the 13-pixel regular face.
pub fn width(text: &str) -> i32 {
    width_in(gfx::pick_face(13, false), text)
}

/// The width of text in the face nearest `height` pixels.
pub fn width_sized(text: &str, bold: bool, height: i32) -> i32 {
    width_in(gfx::pick_face(height, bold), text)
}

/// The width of a label with `&` mnemonics (each `&` that marks a letter
/// takes no room; "&&" is one).
pub fn mnemonic_width_in(face: &FontFace, text: &str) -> i32 {
    width_in(face, &plain(text))
}

/// `mnemonic_width_in` the 13-pixel regular face.
pub fn mnemonic_width(text: &str) -> i32 {
    mnemonic_width_in(gfx::pick_face(13, false), text)
}

/// A label with its `&` mnemonic marks taken out ("&&" stays one '&').
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `text` cut to `max` pixels as `measure` measures it, whole graphemes,
/// with "…" when it was cut.
pub fn fit_by(text: &str, max: i32, measure: impl Fn(&str) -> i32) -> String {
    if measure(text) <= max {
        return text.to_owned();
    }
    let room = max - measure(ELLIPSIS);
    let mut end = 0;
    for cluster in graphemes(text) {
        let next = end + cluster.len();
        if measure(&text[..next]) > room {
            break;
        }
        end = next;
    }
    format!("{}{ELLIPSIS}", &text[..end])
}

/// `text` cut to `max` pixels in the 13-pixel face, with "…".
pub fn fit(text: &str, max: i32) -> String {
    fit_by(text, max, width)
}

/// One paragraph broken into lines of at most `max` pixels as `measure`
/// measures them: at spaces, and a word too long for a line of its own
/// between graphemes. At least one line ("" for no text).
pub fn wrap_by(text: &str, max: i32, measure: impl Fn(&str) -> i32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split(' ') {
        let candidate = if line.is_empty() { word.to_owned() } else { format!("{line} {word}") };
        if measure(&candidate) <= max || (line.is_empty() && measure(word) <= max) {
            line = candidate;
            continue;
        }
        if !line.is_empty() {
            lines.push(core::mem::take(&mut line));
            if measure(word) <= max {
                line = word.to_owned();
                continue;
            }
        }
        // A word wider than a line: broken between graphemes.
        for cluster in graphemes(word) {
            let longer = format!("{line}{cluster}");
            if !line.is_empty() && measure(&longer) > max {
                lines.push(core::mem::replace(&mut line, cluster.to_owned()));
            } else {
                line = longer;
            }
        }
    }
    lines.push(line);
    lines
}

/// `wrap_by` in the 13-pixel face.
pub fn wrap(text: &str, max: i32) -> Vec<String> {
    wrap_by(text, max, width)
}

#[cfg(test)]
mod tests;
