//! GDI+'s text: string formats, and laying a string out in a rectangle as
//! DrawString, MeasureString, MeasureCharacterRanges and AddPathString do
//! (lines broken at spaces, alignment both ways, the em/6 margins of the
//! generic default format, hotkey prefixes, ellipsis trimming), with the
//! glyphs of OTW's TrueType fonts and the fonts linked to them; and the
//! glyphs' outlines as a path, which DrawString fills.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    fonts,
    gdi::LogFont,
    ttfont::{self, Font},
};

use super::geom::{Path, Pt, RectF, BEZIER, CLOSE, LINE, START};

/// StringFormatFlags.
pub const NO_FIT_BLACK_BOX: u32 = 0x4;
pub const MEASURE_TRAILING_SPACES: u32 = 0x800;
pub const NO_WRAP: u32 = 0x1000;
pub const LINE_LIMIT: u32 = 0x2000;
pub const NO_CLIP: u32 = 0x4000;

/// StringAlignment.
pub const NEAR: u32 = 0;
pub const CENTER: u32 = 1;
pub const FAR: u32 = 2;

/// StringTrimming.
pub const TRIM_NONE: u32 = 0;
pub const TRIM_CHARACTER: u32 = 1;
pub const TRIM_ELLIPSIS_CHARACTER: u32 = 3;
pub const TRIM_ELLIPSIS_PATH: u32 = 5;

/// HotkeyPrefix.
pub const HOTKEY_SHOW: u32 = 1;
pub const HOTKEY_HIDE: u32 = 2;

/// FontStyle.
pub const BOLD: u32 = 1;
pub const ITALIC: u32 = 2;
pub const UNDERLINE: u32 = 4;
pub const STRIKEOUT: u32 = 8;

#[derive(Clone, Debug, PartialEq)]
pub struct StringFormat {
    pub flags: u32,
    pub align: u32,
    pub line_align: u32,
    pub trimming: u32,
    pub hotkey: u32,
    pub tab_first: f32,
    pub tabs: Vec<f32>,
    /// GenericTypographic's: no margins.
    pub typographic: bool,
    pub ranges: Vec<(i32, i32)>,
    pub language: u32,
    pub digits: u32,
}

impl Default for StringFormat {
    fn default() -> Self {
        StringFormat { flags: 0, align: NEAR, line_align: NEAR, trimming: TRIM_CHARACTER, hotkey: 0, tab_first: 0.0, tabs: Vec::new(), typographic: false, ranges: Vec::new(), language: 0, digits: 0 }
    }
}

impl StringFormat {
    pub fn typographic() -> StringFormat {
        StringFormat { flags: NO_CLIP | LINE_LIMIT | NO_FIT_BLACK_BOX, trimming: TRIM_NONE, typographic: true, ..StringFormat::default() }
    }
}

/// A font ready to lay text out: the face standing for its family (and
/// the LOGFONT that chose it, for linked fonts), the em in world units,
/// and the family's design metrics.
#[derive(Clone)]
pub struct TextFont {
    pub base: Font,
    pub lf: LogFont,
    pub em: f32,
    pub style: u32,
    /// Bold asked of a face without it: drawn twice, a little apart.
    pub embolden: bool,
}

/// The face for a family and style, and the LOGFONT that selects it.
pub fn realize(state: &ttfont::State, family: &str, style: u32, em: f32) -> Option<TextFont> {
    let lf = LogFont {
        height: -(em.round().max(1.0) as i32),
        width: 0,
        escapement: 0,
        weight: if style & BOLD != 0 { 700 } else { 400 },
        italic: style & ITALIC != 0,
        underline: false,
        strike: false,
        charset: 1,
        pitch: 0,
        quality: 0,
        orientation: 0,
        out_precision: 0,
        clip_precision: 0,
        face: family.as_bytes().to_vec(),
    };
    let base = Font::realize_in(fonts::db(), state, &lf)?;
    let embolden = style & BOLD != 0 && base.face.weight < 600;
    Some(TextFont { base, lf, em, style, embolden })
}

/// Design metrics of a face: em, cell ascent, cell descent and line
/// spacing (the OS/2 Windows metrics, or hhea's when the line gap makes
/// lines further apart).
pub fn design_metrics(data: &fonts::FaceData) -> (f32, f32, f32, f32) {
    let be16 = |t: &[u8], at: usize| t.get(at..at + 2).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]));
    let em = data.units_per_em.max(1) as f32;
    let (mut ascent, mut descent) = data.table(b"OS/2").map_or((0.0, 0.0), |t| (be16(t, 74) as f32, be16(t, 76) as f32));
    let hhea = data.table(b"hhea");
    let (h_asc, h_desc, h_gap) = hhea.map_or((0.0, 0.0, 0.0), |t| (be16(t, 4) as i16 as f32, be16(t, 6) as i16 as f32, be16(t, 8) as i16 as f32));
    if ascent + descent <= 0.0 {
        ascent = h_asc;
        descent = -h_desc;
    }
    if ascent + descent <= 0.0 {
        ascent = em * 0.9;
        descent = em * 0.25;
    }
    let spacing = (ascent + descent).max(h_asc - h_desc + h_gap);
    (em, ascent, descent, spacing)
}

impl TextFont {
    fn scale(&self, font: &Font) -> f32 {
        self.em / font.data.units_per_em.max(1) as f32
    }

    /// Ascent and line height in world units.
    pub fn metrics(&self) -> (f32, f32) {
        let (em, ascent, _, spacing) = design_metrics(&self.base.data);
        (ascent * self.em / em, spacing * self.em / em)
    }
}

/// A glyph placed: the font (index into the run's fonts), the glyph and
/// its origin on the baseline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub font: usize,
    pub glyph: u16,
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Default)]
pub struct Layout {
    pub fonts: Vec<Font>,
    pub glyphs: Vec<Placed>,
    /// Underlines and strikeouts, and the hotkey's underline.
    pub decorations: Vec<RectF>,
    /// The box of the laid-out text (with margins), as MeasureString
    /// gives it.
    pub bounds: RectF,
    /// Code units of the text laid out, and lines.
    pub fitted: usize,
    pub lines: usize,
    /// Each code unit's box (character ranges).
    pub boxes: Vec<Option<RectF>>,
    /// Where DrawString clips (None: it does not).
    pub clip: Option<RectF>,
}

#[derive(Clone, Copy, Debug)]
struct Item {
    /// Code units of the original text.
    start: usize,
    end: usize,
    font: usize,
    glyph: u16,
    visible: bool,
    advance: f32,
    space: bool,
    underline: bool,
}

/// Remove hotkey prefixes ("&&" is "&"): the text left, each unit's
/// place in the original, and which units the prefix marked.
fn strip_hotkeys(text: &[u16], mode: u32) -> (Vec<u16>, Vec<usize>, Vec<bool>) {
    let (mut out, mut map, mut marked) = (Vec::new(), Vec::new(), Vec::new());
    let mut i = 0;
    let mut mark = false;
    while i < text.len() {
        if mode != 0 && text[i] == b'&' as u16 {
            if text.get(i + 1) == Some(&(b'&' as u16)) {
                out.push(text[i]);
                map.push(i);
                marked.push(false);
                i += 2;
                continue;
            }
            mark = mode == HOTKEY_SHOW;
            i += 1;
            continue;
        }
        out.push(text[i]);
        map.push(i);
        marked.push(mark);
        mark = false;
        i += 1;
    }
    (out, map, marked)
}

/// Lay `text` out in `rect` (no width or height: no limit that way).
pub fn layout(state: &ttfont::State, font: &TextFont, text: &[u16], rect: RectF, format: &StringFormat) -> Layout {
    let db = fonts::db();
    let (ascent, line_h) = font.metrics();
    let pad = if format.typographic { 0.0 } else { font.em / 6.0 };
    let (stripped, map, marked) = strip_hotkeys(text, format.hotkey);
    let mut out = Layout { boxes: vec![None; text.len()], ..Layout::default() };
    // Paragraphs: lines the text breaks itself.
    let mut items_by_para: Vec<Vec<Item>> = Vec::new();
    let mut start = 0;
    let mut fonts_used: Vec<Font> = Vec::new();
    let font_index = |f: &Font, fonts_used: &mut Vec<Font>| -> usize {
        if let Some(i) = fonts_used.iter().position(|g| core::ptr::eq(g.data.as_ref(), f.data.as_ref())) {
            i
        } else {
            fonts_used.push(f.clone());
            fonts_used.len() - 1
        }
    };
    let tab_width = if format.tabs.is_empty() { font.em * 2.0 } else { format.tabs[0].max(1.0) };
    while start <= stripped.len() {
        let end = (start..stripped.len()).find(|&i| stripped[i] == b'\n' as u16).unwrap_or(stripped.len());
        let mut para_end = end;
        if para_end > start && stripped[para_end - 1] == b'\r' as u16 {
            para_end -= 1;
        }
        let units = &stripped[start..para_end];
        let linked = ttfont::link_text(db, state, &font.lf, &font.base, units);
        let mut items = Vec::with_capacity(linked.glyphs.len());
        for (k, g) in linked.glyphs.iter().enumerate() {
            let s = linked.starts[k];
            let e = linked.starts.get(k + 1).copied().unwrap_or(units.len());
            let f = &linked.fonts[g.font];
            let unit = units[s];
            let tab = unit == 9;
            let advance = if tab { tab_width } else { f.data.horizontal(g.glyph).0 as f32 * font.scale(f) };
            items.push(Item {
                start: map[start + s],
                end: map[start + e - 1] + 1,
                font: font_index(f, &mut fonts_used),
                glyph: g.glyph,
                visible: g.visible && !tab,
                advance,
                space: unit == b' ' as u16 || unit == 0xA0 || unit == 0x3000,
                underline: marked[start + s],
            });
        }
        items_by_para.push(items);
        if end >= stripped.len() {
            break;
        }
        start = end + 1;
    }
    out.fonts = fonts_used;

    let limit = if rect.w > 0.0 && format.flags & NO_WRAP == 0 { (rect.w - 2.0 * pad).max(0.0) } else { f32::INFINITY };
    // Lines: ranges of items, broken at spaces (or anywhere when a word
    // is longer than the line).
    let mut lines: Vec<Vec<Item>> = Vec::new();
    for items in items_by_para {
        if items.is_empty() {
            lines.push(Vec::new());
            continue;
        }
        let mut i = 0;
        while i < items.len() {
            let mut width = 0.0;
            let mut j = i;
            let mut last_break = None;
            while j < items.len() {
                let it = &items[j];
                if !it.space && width + it.advance > limit + 0.01 && j > i {
                    break;
                }
                width += it.advance;
                if it.space {
                    last_break = Some(j + 1);
                }
                j += 1;
            }
            let end = if j < items.len() {
                // Back to the last space, unless that leaves nothing.
                match last_break {
                    Some(b) if b > i => b,
                    _ => j,
                }
            } else {
                j
            };
            let mut line: Vec<Item> = items[i..end].to_vec();
            i = end;
            // Spaces at a break go with the line that ends there.
            while i < items.len() && items[i].space {
                line.push(items[i]);
                i += 1;
            }
            lines.push(line);
        }
    }
    let total_lines = lines.len();
    // Lines that fit the height (LineLimit: only whole ones; else the
    // last one partly too).
    let mut shown = total_lines;
    if rect.h > 0.0 {
        let whole = ((rect.h + 0.01) / line_h).floor() as usize;
        shown = if format.flags & LINE_LIMIT != 0 { whole } else { ((rect.h / line_h).ceil() as usize).max(1) };
        shown = shown.min(total_lines);
    }
    let line_width = |line: &[Item]| -> f32 {
        let n = if format.flags & MEASURE_TRAILING_SPACES != 0 { line.len() } else { line.iter().rposition(|it| !it.space).map_or(0, |p| p + 1) };
        line[..n].iter().map(|it| it.advance).sum()
    };
    // Trimming: the last line shown ends in an ellipsis when text is cut.
    let ellipsis = matches!(format.trimming, 3..=5);
    if ellipsis && shown > 0 {
        let cut = shown < total_lines || (format.flags & NO_WRAP != 0 && rect.w > 0.0 && line_width(&lines[shown - 1]) > rect.w - 2.0 * pad);
        let avail = if rect.w > 0.0 { rect.w - 2.0 * pad } else { f32::INFINITY };
        let over = line_width(&lines[shown - 1]) > avail;
        if cut || over {
            let base_font = out.fonts.iter().position(|f| core::ptr::eq(f.data.as_ref(), font.base.data.as_ref())).unwrap_or_else(|| {
                out.fonts.push(font.base.clone());
                out.fonts.len() - 1
            });
            let glyph = font.base.glyph(0x2026);
            let (glyph, count) = if glyph != 0 { (glyph, 1) } else { (font.base.glyph(b'.' as u32), 3) };
            let dot = font.base.data.horizontal(glyph).0 as f32 * font.scale(&font.base);
            let line = &mut lines[shown - 1];
            while !line.is_empty() && (line_width(line) + dot * count as f32 > avail || line.last().is_some_and(|it| it.space)) {
                line.pop();
            }
            let at = line.last().map_or(0, |it| it.end);
            for _ in 0..count {
                line.push(Item { start: at, end: at, font: base_font, glyph, visible: true, advance: dot, space: false, underline: false });
            }
        }
    }
    let lines = &lines[..shown];
    let widths: Vec<f32> = lines.iter().map(|l| line_width(l)).collect();
    let max_w = widths.iter().cloned().fold(0.0, f32::max);
    let text_h = lines.len() as f32 * line_h;
    // The box: margins, aligned in the rectangle (or about the point).
    let box_w = max_w + 2.0 * pad;
    let factor = |a: u32| match a {
        CENTER => 0.5,
        FAR => 1.0,
        _ => 0.0,
    };
    let top = if rect.h > 0.0 { rect.y + (rect.h - text_h) * factor(format.line_align) } else { rect.y - text_h * factor(format.line_align) };
    let top = if rect.h > 0.0 && format.line_align != NEAR && text_h > rect.h && format.flags & LINE_LIMIT == 0 { top.max(rect.y - (text_h - rect.h)) } else { top };
    let underline = (font.em * 0.1, (font.em / 14.0).max(1.0));
    for (n, line) in lines.iter().enumerate() {
        let lw = widths[n];
        let x0 = if rect.w > 0.0 { rect.x + pad + (rect.w - 2.0 * pad - lw) * factor(format.align) } else { rect.x + pad - (lw + 2.0 * pad) * factor(format.align) };
        let y = top + n as f32 * line_h;
        let baseline = y + ascent;
        let mut x = x0;
        for it in line {
            if it.visible && !it.space {
                out.glyphs.push(Placed { font: it.font, glyph: it.glyph, x, y: baseline });
            }
            for u in it.start..it.end.min(out.boxes.len()) {
                out.boxes[u] = Some(RectF::new(x, y, it.advance, line_h));
            }
            if it.underline {
                out.decorations.push(RectF::new(x, baseline + underline.0, it.advance, underline.1));
            }
            x += it.advance;
        }
        if lw > 0.0 {
            if font.style & UNDERLINE != 0 {
                out.decorations.push(RectF::new(x0, baseline + underline.0, lw, underline.1));
            }
            if font.style & STRIKEOUT != 0 {
                out.decorations.push(RectF::new(x0, baseline - font.em * 0.28, lw, underline.1));
            }
        }
    }
    let box_x = if rect.w > 0.0 { rect.x + (rect.w - box_w) * factor(format.align) } else { rect.x - box_w * factor(format.align) };
    out.bounds = RectF::new(box_x, top, if lines.is_empty() { 0.0 } else { box_w }, text_h);
    out.lines = lines.len();
    out.fitted = if shown == total_lines { text.len() } else { lines.last().and_then(|l| l.iter().map(|it| it.end).max()).unwrap_or(0) };
    if rect.w > 0.0 && rect.h > 0.0 && format.flags & NO_CLIP == 0 {
        out.clip = Some(rect);
    }
    out
}

/// The outlines of the laid-out glyphs (and decorations) as a path, in
/// world units, filled with the winding rule.
pub fn outline(font: &TextFont, layout: &Layout) -> Path {
    let mut path = Path::new(true);
    let passes: &[f32] = if font.embolden { &[0.0, 0.035] } else { &[0.0] };
    for placed in &layout.glyphs {
        let f = &layout.fonts[placed.font];
        let s = font.em / f.data.units_per_em.max(1) as f32;
        let slant = if f.oblique || (font.style & ITALIC != 0 && f.face.style == 0) { 0.25 } else { 0.0 };
        for &shift in passes {
            for contour in f.data.outline(placed.glyph) {
                let pts: Vec<(Pt, bool)> = contour
                    .into_iter()
                    .map(|(fx, fy, on)| ((placed.x + shift * font.em + (fx + fy * slant) * s, placed.y - fy * s), on))
                    .collect();
                add_quadratic_contour(&mut path, &pts);
            }
        }
    }
    for r in &layout.decorations {
        path.add_rectangle(*r);
    }
    path
}

/// A TrueType contour (on- and off-curve points) as a closed figure of
/// lines and cubic Béziers.
fn add_quadratic_contour(path: &mut Path, pts: &[(Pt, bool)]) {
    let n = pts.len();
    if n < 2 {
        return;
    }
    let mid = |a: Pt, b: Pt| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    // Start on a point on the curve.
    let first_on = pts.iter().position(|p| p.1);
    let start = match first_on {
        Some(i) => pts[i].0,
        None => mid(pts[0].0, pts[1].0),
    };
    let offset = first_on.unwrap_or(0);
    path.points.push(start);
    path.types.push(START);
    let mut current = start;
    let mut control: Option<Pt> = None;
    let steps = if first_on.is_some() { n } else { n + 1 };
    for k in 1..=steps {
        let (p, on) = pts[(offset + k) % n];
        let p = if k == steps { start } else { p };
        let on = on || k == steps;
        match (control, on) {
            (None, true) => {
                if p != current {
                    path.points.push(p);
                    path.types.push(LINE);
                }
                current = p;
            }
            (None, false) => control = Some(p),
            (Some(c), true) => {
                quad(path, current, c, p);
                current = p;
                control = None;
            }
            (Some(c), false) => {
                let m = mid(c, p);
                quad(path, current, c, m);
                current = m;
                control = Some(p);
            }
        }
    }
    if let Some(last) = path.types.last_mut() {
        *last |= CLOSE;
    }
    path.new_figure = true;
}

fn quad(path: &mut Path, p0: Pt, c: Pt, p1: Pt) {
    let c1 = (p0.0 + 2.0 / 3.0 * (c.0 - p0.0), p0.1 + 2.0 / 3.0 * (c.1 - p0.1));
    let c2 = (p1.0 + 2.0 / 3.0 * (c.0 - p1.0), p1.1 + 2.0 / 3.0 * (c.1 - p1.1));
    path.points.extend([c1, c2, p1]);
    path.types.extend([BEZIER, BEZIER, BEZIER]);
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn font(em: f32, style: u32) -> Option<TextFont> {
        let state = ttfont::State::default();
        realize(&state, "Arial", style, em)
    }

    #[test]
    fn hotkey_prefixes_go_and_mark_their_letter() {
        let (text, map, marked) = strip_hotkeys(&wide("&File && more"), HOTKEY_SHOW);
        assert_eq!(String::from_utf16_lossy(&text), "File & more");
        assert_eq!(map[0], 1);
        assert!(marked[0] && !marked[1]);
        let (_, _, marked) = strip_hotkeys(&wide("&File"), HOTKEY_HIDE);
        assert!(!marked[0]);
        let (text, _, _) = strip_hotkeys(&wide("&File"), 0);
        assert_eq!(text.len(), 5, "no prefix processing");
    }

    #[test]
    fn a_line_measures_its_advances_and_margins() {
        let Some(f) = font(20.0, 0) else { return };
        let state = ttfont::State::default();
        let plain = layout(&state, &f, &wide("Hello"), RectF::default(), &StringFormat::typographic());
        let padded = layout(&state, &f, &wide("Hello"), RectF::default(), &StringFormat::default());
        assert!((padded.bounds.w - plain.bounds.w - 20.0 / 3.0).abs() < 0.01, "em/6 a side");
        let (_, line_h) = f.metrics();
        assert_eq!(plain.lines, 1);
        assert!((plain.bounds.h - line_h).abs() < 0.01);
        assert!(line_h > 20.0 && line_h < 26.0, "{line_h}");
        assert_eq!(plain.glyphs.len(), 5);
        assert!(plain.glyphs.windows(2).all(|w| w[1].x > w[0].x));
        assert_eq!(plain.fitted, 5);
    }

    #[test]
    fn long_text_wraps_at_spaces_and_aligns() {
        let Some(f) = font(20.0, 0) else { return };
        let state = ttfont::State::default();
        let one = layout(&state, &f, &wide("aaaa"), RectF::default(), &StringFormat::typographic());
        let w = one.bounds.w;
        // Room for one word a line.
        let rect = RectF::new(0.0, 0.0, w * 1.5, 1000.0);
        let format = StringFormat { align: CENTER, ..StringFormat::typographic() };
        let wrapped = layout(&state, &f, &wide("aaaa aaaa aaaa"), rect, &format);
        assert_eq!(wrapped.lines, 3);
        // Centred: the word's box in the middle.
        assert!((wrapped.bounds.x - (rect.w - w) / 2.0).abs() < 0.01, "{:?}", wrapped.bounds);
        let first = wrapped.glyphs[0];
        assert!((first.x - (rect.w - w) / 2.0).abs() < 0.01);
        assert!(wrapped.glyphs[4].y > first.y, "the second word on the next line");
        // Far, vertically.
        let format = StringFormat { line_align: FAR, ..StringFormat::typographic() };
        let bottom = layout(&state, &f, &wide("a"), RectF::new(0.0, 0.0, 100.0, 100.0), &format);
        assert!((bottom.bounds.bottom() - 100.0).abs() < 0.01);
        // No wrap: one line.
        let format = StringFormat { flags: NO_WRAP, ..StringFormat::typographic() };
        assert_eq!(layout(&state, &f, &wide("aaaa aaaa aaaa"), rect, &format).lines, 1);
        // Breaks of its own.
        assert_eq!(layout(&state, &f, &wide("a\nb\r\nc"), RectF::default(), &format).lines, 3);
    }

    #[test]
    fn ellipsis_trimming_ends_a_cut_line() {
        let Some(f) = font(20.0, 0) else { return };
        let state = ttfont::State::default();
        let format = StringFormat { flags: NO_WRAP, trimming: TRIM_ELLIPSIS_CHARACTER, ..StringFormat::typographic() };
        let full = layout(&state, &f, &wide("abcdefghijklmnop"), RectF::default(), &format);
        let cut = layout(&state, &f, &wide("abcdefghijklmnop"), RectF::new(0.0, 0.0, full.bounds.w / 2.0, 100.0), &format);
        assert!(cut.bounds.w <= full.bounds.w / 2.0 + 0.01);
        let ellipsis = f.base.glyph(0x2026);
        let last = cut.glyphs.last().unwrap().glyph;
        assert!(last == ellipsis || last == f.base.glyph(b'.' as u32));
        assert!(cut.glyphs.len() < 16);
    }

    #[test]
    fn glyph_outlines_become_a_closed_path() {
        let Some(f) = font(40.0, 0) else { return };
        let state = ttfont::State::default();
        let l = layout(&state, &f, &wide("O"), RectF::default(), &StringFormat::typographic());
        let path = outline(&f, &l);
        assert_eq!(path.figures().len(), 2, "O: outside and inside");
        assert!(path.types.iter().filter(|&&t| t & CLOSE != 0).count() == 2);
        let b = path.bounds(&super::super::geom::IDENTITY);
        let (ascent, _) = f.metrics();
        assert!(b.y > 0.0 && b.bottom() <= ascent + 1.0, "above the baseline: {b:?}");
        // Underlined: a rectangle more.
        let u = TextFont { style: UNDERLINE, ..f.clone() };
        let lu = layout(&state, &u, &wide("O"), RectF::default(), &StringFormat::typographic());
        assert_eq!(outline(&u, &lu).figures().len(), 3);
    }

    #[test]
    fn quadratic_contours_convert_exactly() {
        let mut path = Path::new(true);
        // A square with one off-curve point making a curved side.
        add_quadratic_contour(&mut path, &[((0.0, 0.0), true), ((10.0, 0.0), true), ((15.0, 5.0), false), ((10.0, 10.0), true), ((0.0, 10.0), true)]);
        assert_eq!(path.types[0], START);
        assert_eq!(path.types.last().unwrap() & CLOSE, CLOSE);
        assert!(path.points.contains(&(10.0, 10.0)));
        // All off-curve points: starts between the first two.
        let mut ring = Path::new(true);
        add_quadratic_contour(&mut ring, &[((0.0, 0.0), false), ((10.0, 0.0), false), ((10.0, 10.0), false), ((0.0, 10.0), false)]);
        assert_eq!(ring.points[0], (5.0, 0.0));
        assert_eq!(ring.points.len(), 13);
    }
}
