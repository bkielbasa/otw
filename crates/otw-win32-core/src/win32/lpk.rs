//! GDI's text of complex scripts (#798), as Windows' language pack
//! (LPK.DLL) does it: ExtTextOutW, TextOutW, DrawTextW and the text
//! extents hand a line with characters of a complex script — Arabic and
//! Hebrew (right to left), the Indic and South-East Asian scripts,
//! combining marks, bidi controls — to Uniscribe, which reorders its runs
//! by their bidi levels, joins Arabic, makes the font's ligatures and puts
//! marks on their bases (ScriptStringAnalyse with SSA_GLYPHS |
//! SSA_FALLBACK, then ScriptStringOut). Text with none of them keeps
//! GDI's own path, a glyph per character at its advance: Windows draws
//! plain Latin text without the font's ligatures or kerning.
//!
//! The shaping engine is Uniscribe's, in the DirectWrite leaf crate
//! (`win32::usp10`), above the core: the core asks it through the DLL
//! registry ([`Dll::shape_line`](crate::win32::dlls::Dll::shape_line)),
//! with the text already linked to its fonts (`ttfont::Linked`). Without
//! a shaper registered (the core's own unit tests) the text keeps GDI's
//! path.
//!
//! ETO_IGNORELANGUAGE keeps a line out of it, ETO_RTLREADING (or the DC's
//! TA_RTLREADING alignment) makes its paragraph right to left, and text
//! by glyph index (ETO_GLYPH_INDEX) is never shaped: it is what shaping
//! made.
//!
//! #809: DrawTextW's DT_RTLREADING draws its lines as ExtTextOut with
//! ETO_RTLREADING (DT_LEFT, DT_CENTER and DT_RIGHT still place them);
//! ExtTextOutW's ETO_PDY pairs give the clusters their widths and rises;
//! GetCharacterPlacementW with GCP_REORDER reports a shaped line in
//! display order ([`placement`]).
//!
//! #819: GetCharacterPlacementW gives GCP_CLASSIN's preset classes to the
//! bidi algorithm ([`Shaping`]), shapes a line without GCP_REORDER as
//! text already in display order, makes diacritics zero-width without
//! GCP_DIACRITIC ([`zero_width_marks`]) and justifies with GCP_JUSTIFY
//! ([`Line::justify`]). #820: DrawTextW's prefix underline goes under the
//! prefixed character's glyphs where the shaped line draws them
//! ([`cluster_span`]).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    fontlink,
    ttfont::{Font, Linked, LinkedGlyph},
};

/// ExtTextOut: the paragraph is right to left.
pub const ETO_RTLREADING: u32 = 0x80;
/// ExtTextOut: the text is drawn as it is, unshaped and in logical order.
pub const ETO_IGNORELANGUAGE: u32 = 0x1000;
/// SetTextAlign: the paragraph is right to left.
pub const TA_RTLREADING: u32 = 0x100;

/// Whether a character is of a script the language pack shapes or
/// orders: Hebrew to N'Ko and the Arabic blocks (right to left), the
/// Indic and South-East Asian scripts, Tibetan, Myanmar, Khmer,
/// Mongolian, combining marks, the bidi controls, and Hebrew's and
/// Arabic's presentation forms.
pub fn is_complex_char(code: u32) -> bool {
    matches!(
        code,
        0x0300..=0x036F
            | 0x0483..=0x0489
            | 0x0590..=0x08FF
            | 0x0900..=0x0DFF
            | 0x0E00..=0x0FFF
            | 0x1000..=0x109F
            | 0x1780..=0x18AF
            | 0x1950..=0x19DF
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x200E
            | 0x200F
            | 0x202A..=0x202E
            | 0x2066..=0x2069
            | 0x20D0..=0x20FF
            | 0xFB1D..=0xFDFF
            | 0xFE20..=0xFE2F
            | 0xFE70..=0xFEFE
            | 0x10800..=0x10FFF
            | 0x1E800..=0x1EFFF
    )
}

/// Whether a line needs the language pack (`is_complex_char`). Checked on
/// every line GDI draws or measures, so a quick look at the code units
/// first: none of these is below U+0300.
pub fn needs_shaping(units: &[u16]) -> bool {
    if units.iter().all(|&u| u < 0x300) {
        return false;
    }
    fontlink::code_points(units).into_iter().any(|(_, code)| is_complex_char(code))
}

/// Whether ExtTextOut's options (and the DC's alignment) let a line be
/// shaped, and whether its paragraph is right to left.
pub fn direction(options: u32, text_align: u32) -> Option<bool> {
    if options & (ETO_IGNORELANGUAGE | crate::win32::ttfont::ETO_GLYPH_INDEX) != 0 {
        return None;
    }
    Some(options & ETO_RTLREADING != 0 || text_align & TA_RTLREADING != 0)
}

/// A line shaped: its glyphs from left to right, in the fonts of the
/// linked text it was shaped from (`fonts`, the DC's first).
#[derive(Clone, Default)]
pub struct Line {
    pub fonts: Vec<Font>,
    pub glyphs: Vec<LinkedGlyph>,
    /// Each glyph's advance, in logical units.
    pub advances: Vec<i32>,
    /// Each glyph's GOFFSET: (du, dv), dv up.
    pub offsets: Vec<(i32, i32)>,
    /// The first code unit of each glyph's cluster.
    pub owners: Vec<usize>,
    /// Each code unit's logical width (its cluster's advance shared
    /// among its characters), as GetTextExtentExPoint reports them.
    pub widths: Vec<i32>,
    /// Each code unit's bidi embedding level (its item's): odd is right
    /// to left. Empty when the shaper did not say.
    pub levels: Vec<u8>,
    /// Each code unit's GetCharacterPlacement class (GCPCLASS_*).
    pub classes: Vec<u8>,
    /// ExtTextOut's ETO_PDY: how far up the pen moves after each glyph
    /// besides its offsets (empty: nowhere).
    pub rises: Vec<i32>,
}

impl Line {
    /// The line's width.
    pub fn width(&self) -> i32 {
        self.advances.iter().sum()
    }

    /// The glyphs as ExtTextOutW(ETO_GLYPH_INDEX | ETO_PDY) draws them:
    /// how far the first moves from the origin (x, and y down), and each
    /// glyph's (dx, dy up) to the next.
    pub fn pdy(&self) -> ((i32, i32), Vec<i32>) {
        let (start, mut dx) = offset_dx(&self.advances, &self.offsets, 1);
        for (g, &rise) in self.rises.iter().enumerate() {
            if let Some(dy) = dx.get_mut(g * 2 + 1) {
                *dy += rise;
            }
        }
        (start, dx)
    }

    /// The cluster each code unit is of: the first code unit of it (the
    /// greatest glyph owner not past the unit).
    pub fn cluster_of(&self, unit: usize) -> usize {
        self.owners.iter().copied().filter(|&o| o <= unit).max().unwrap_or(0)
    }

    /// ExtTextOut's ETO_PDY rises (each code unit's, y up) given to the
    /// clusters: the sum of a cluster's after its last glyph from the
    /// left, where the pen leaves it.
    pub fn set_rises(&mut self, rises: &[i32]) {
        let mut out = vec![0; self.glyphs.len()];
        let mut owners: Vec<usize> = self.owners.clone();
        owners.sort_unstable();
        owners.dedup();
        for (k, &owner) in owners.iter().enumerate() {
            let end = owners.get(k + 1).copied().unwrap_or(rises.len().max(owner + 1));
            let sum: i32 = (owner..end).map(|u| rises.get(u).copied().unwrap_or(0)).sum();
            if let Some(last) = self.owners.iter().rposition(|&o| o == owner) {
                out[last] += sum;
            }
        }
        self.rises = out;
    }
}

/// GCPCLASS_LATIN, _HEBREW (and _ARABIC), _NEUTRAL, _LOCALNUMBER and
/// _LATINNUMBER: GetCharacterPlacement's classes of characters.
pub const GCPCLASS_LATIN: u8 = 1;
pub const GCPCLASS_HEBREW: u8 = 2;
pub const GCPCLASS_NEUTRAL: u8 = 3;
pub const GCPCLASS_LOCALNUMBER: u8 = 4;
pub const GCPCLASS_LATINNUMBER: u8 = 5;

/// What GetCharacterPlacementW reports of a line it reorders
/// (GCP_REORDER) as the language pack does: the characters in display
/// order (lpOutString); for each character where it went (lpOrder: in
/// the glyphs with glyph shaping, else in the output string); the
/// distances (lpDx) and glyphs (lpGlyphs) in display order; each
/// character's caret position (lpCaretPos, in input order: its leading
/// edge, the right one in right-to-left text) and class (lpClass).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Placement {
    pub out: Vec<u16>,
    pub order: Vec<u32>,
    pub dx: Vec<i32>,
    pub carets: Vec<i32>,
    pub classes: Vec<u8>,
    pub glyphs: Vec<u16>,
    pub width: i32,
}

/// The code units of a line in display order: each code point's units
/// kept together, the runs at each level from the highest down to the
/// lowest odd one reversed (UAX #9 rule L2).
pub fn visual_units(units: &[u16], levels: &[u8]) -> Vec<usize> {
    let points = fontlink::code_points(units);
    let level = |k: usize| levels.get(points[k].0).copied().unwrap_or(0);
    let mut order: Vec<usize> = (0..points.len()).collect();
    let highest = (0..points.len()).map(level).max().unwrap_or(0);
    let lowest_odd = (0..points.len()).map(level).filter(|l| l % 2 == 1).min().unwrap_or(highest + 1);
    let mut at = highest;
    while at >= lowest_odd && at > 0 {
        let mut i = 0;
        while i < order.len() {
            if level(order[i]) < at {
                i += 1;
                continue;
            }
            let start = i;
            while i < order.len() && level(order[i]) >= at {
                i += 1;
            }
            order[start..i].reverse();
        }
        at -= 1;
    }
    let mut out = Vec::with_capacity(units.len());
    for k in order {
        let start = points[k].0;
        let end = points.get(k + 1).map_or(units.len(), |p| p.0);
        out.extend(start..end);
    }
    out
}

/// GetCharacterPlacementW's outputs for a shaped line of `units`:
/// `glyphs` (GCP_GLYPHSHAPE or GCP_LIGATE) the shaped glyphs, else a
/// glyph per character (`nominal`, of its code unit) in display order.
///
/// Unless `diacritics` (GCP_DIACRITIC), a combining mark is a zero-width
/// character: its share of its cluster's width goes to the character
/// before it.
pub fn placement(line: &Line, units: &[u16], glyphs: bool, diacritics: bool, nominal: impl Fn(usize) -> u16) -> Placement {
    let n = units.len();
    let rtl = |u: usize| line.levels.get(u).is_some_and(|l| l % 2 == 1);
    let visual = visual_units(units, &line.levels);
    let out: Vec<u16> = visual.iter().map(|&u| units[u]).collect();
    let classes = (0..n).map(|u| line.classes.get(u).copied().unwrap_or(GCPCLASS_LATIN)).collect();
    let widths = if diacritics { line.widths.clone() } else { zero_width_marks(line, units) };
    let width_of = |u: usize| widths.get(u).copied().unwrap_or(0);
    // Each cluster's left edge and width, by its first code unit.
    let mut boxes: Vec<(usize, i32, i32)> = Vec::new();
    let (order, dx, glyph_ids) = if glyphs {
        let mut x = 0;
        for (g, &owner) in line.owners.iter().enumerate() {
            let advance = line.advances[g];
            match boxes.iter_mut().find(|b| b.0 == owner) {
                Some(b) => {
                    let right = (b.1 + b.2).max(x + advance);
                    b.1 = b.1.min(x);
                    b.2 = right - b.1;
                }
                None => boxes.push((owner, x, advance)),
            }
            x += advance;
        }
        let order = (0..n).map(|u| {
            let cluster = line.cluster_of(u);
            line.owners.iter().position(|&o| o == cluster).unwrap_or(0) as u32
        });
        (order.collect(), line.advances.clone(), line.glyphs.iter().map(|g| g.glyph).collect())
    } else {
        let mut x = 0;
        let mut order = vec![0u32; n];
        for (p, &u) in visual.iter().enumerate() {
            order[u] = p as u32;
            boxes.push((u, x, width_of(u)));
            x += width_of(u);
        }
        (order, visual.iter().map(|&u| width_of(u)).collect(), visual.iter().map(|&u| nominal(u)).collect())
    };
    // Each character's leading edge: its cluster's left (right to left:
    // right) edge moved past the characters of the cluster before it.
    let carets = (0..n)
        .map(|u| {
            let cluster = if glyphs { line.cluster_of(u) } else { u };
            let Some(&(_, left, width)) = boxes.iter().find(|b| b.0 == cluster) else { return 0 };
            let before: i32 = (cluster..u).map(width_of).sum();
            if rtl(u) { left + width - before } else { left + before }
        })
        .collect();
    Placement { out, order, dx, carets, classes, glyphs: glyph_ids, width: line.width() }
}

/// Where a character is drawn in a shaped line (glyphs from the left,
/// the cluster each is of and its advance): its cluster's glyphs' left
/// and the sum of their advances. DrawText's prefix underline goes
/// there (#820), as Uniscribe's SSA_HOTKEY does.
pub fn cluster_span(owners: &[usize], advances: &[i32], unit: usize) -> Option<(i32, i32)> {
    let cluster = owners.iter().copied().filter(|&o| o <= unit).max()?;
    let first = owners.iter().position(|&o| o == cluster)?;
    let left = advances[..first].iter().sum();
    let width = owners.iter().zip(advances).filter(|(&o, _)| o == cluster).map(|(_, &a)| a).sum();
    Some((left, width))
}

/// A line's logical widths with each combining mark's share of its
/// cluster's width given to the code unit before it in the cluster
/// (GetCharacterPlacement without GCP_DIACRITIC: diacritics are
/// zero-width characters).
pub fn zero_width_marks(line: &Line, units: &[u16]) -> Vec<i32> {
    let mut widths = line.widths.clone();
    widths.resize(units.len(), 0);
    for (start, code) in fontlink::code_points(units) {
        if start == 0 || !crate::win32::collate::combining(code) || line.cluster_of(start) > start - 1 {
            continue;
        }
        let units_of = if code > 0xFFFF { 2 } else { 1 };
        let moved: i32 = widths[start..start + units_of].iter().sum();
        widths[start..start + units_of].iter_mut().for_each(|w| *w = 0);
        // The code point before it (its first unit).
        let before = if start >= 2 && (0xDC00..0xE000).contains(&units[start - 1]) && (0xD800..0xDC00).contains(&units[start - 2]) { start - 2 } else { start - 1 };
        widths[before] += moved;
    }
    widths
}

impl Line {
    /// GetCharacterPlacement's GCP_JUSTIFY (with GCP_MAXEXTENT): the line
    /// widened to `target`, the extra space shared among its spaces, or
    /// among its clusters when it has none; never after the rightmost
    /// glyph, so the ink spans the width. Each share goes to the
    /// cluster's logical width (its first code unit's) and to the
    /// advance of its rightmost glyph. Trailing spaces must be gone
    /// already (`trailing_spaces`).
    pub fn justify(&mut self, units: &[u16], target: i32) {
        let extra = target - self.width();
        if extra <= 0 || self.glyphs.is_empty() {
            return;
        }
        let last = *self.owners.last().unwrap_or(&0);
        let mut clusters: Vec<usize> = self.owners.clone();
        clusters.sort_unstable();
        clusters.dedup();
        let spaces: Vec<usize> = clusters.iter().copied().filter(|&c| units.get(c) == Some(&0x20) && c != last).collect();
        let chosen = if spaces.is_empty() { clusters.into_iter().filter(|&c| c != last).collect() } else { spaces };
        let chosen = if chosen.is_empty() { vec![last] } else { chosen };
        let share = justify_shares(extra, chosen.len());
        for (&cluster, add) in chosen.iter().zip(share) {
            if let Some(w) = self.widths.get_mut(cluster) {
                *w += add;
            }
            if let Some(g) = self.owners.iter().rposition(|&o| o == cluster) {
                self.advances[g] += add;
            }
        }
    }
}

/// `extra` shared among `count`: as evenly as can be, the first ones a
/// unit more.
pub fn justify_shares(extra: i32, count: usize) -> Vec<i32> {
    let count = count.max(1) as i32;
    (0..count).map(|k| extra / count + i32::from(k < extra % count)).collect()
}

/// How many spaces end the text.
pub fn trailing_spaces(units: &[u16]) -> usize {
    units.iter().rev().take_while(|&&u| u == 0x20).count()
}

/// ExtTextOutW's ETO_PDY pairs (y up) for glyphs with these advances
/// and GOFFSETs (dv up), `dir` -1 for glyphs drawn from the right; and
/// how far the first glyph moves from the origin (x, and y down).
pub fn offset_dx(advances: &[i32], offsets: &[(i32, i32)], dir: i32) -> ((i32, i32), Vec<i32>) {
    let count = advances.len();
    let mut dx = vec![0i32; count * 2];
    let mut start = (0, 0);
    for i in 0..count {
        dx[i * 2] = advances[i];
        let (du, dv) = offsets.get(i).copied().unwrap_or((0, 0));
        if i == 0 {
            start = (du * dir, -dv);
        } else {
            dx[(i - 1) * 2] += du * dir;
            dx[(i - 1) * 2 + 1] += dv;
        }
        dx[i * 2] -= du * dir;
        dx[i * 2 + 1] -= dv;
    }
    (start, dx)
}

/// `units`, linked to their fonts, shaped as the language pack shapes a
/// line: None when it needs no shaping (`needs_shaping`) or no shaper is
/// registered. `rtl`: the paragraph is right to left; `dx`: ExtTextOut's
/// lpDx (each code unit's advance), given to the clusters.
pub fn shape(linked: &Linked, units: &[u16], rtl: bool, dx: Option<&[i32]>) -> Option<Line> {
    shape_with(linked, units, &Shaping { rtl, dx, ..Shaping::default() })
}

/// How a line is shaped: its paragraph's direction, ExtTextOut's lpDx,
/// GetCharacterPlacement's preset classes (GCP_CLASSIN: lpClass, a
/// GCPCLASS_* per code unit, 0 for the character's own; lpClass[0]'s
/// GCPCLASS_PREBOUND* and POSTBOUND* bits the reading order around the
/// string), and the SCRIPT_CONTROL and SCRIPT_STATE bits Uniscribe is
/// given (the state's uBidiLevel is the paragraph's, `rtl`).
#[derive(Clone, Copy, Default)]
pub struct Shaping<'a> {
    pub rtl: bool,
    pub dx: Option<&'a [i32]>,
    pub classes: Option<&'a [u8]>,
    pub control: u32,
    pub state: u16,
}

/// `shape` as `how` says. Text with no complex script is shaped too when
/// preset classes make some of it right to left (GCPCLASS_HEBREW,
/// GCPCLASS_LOCALNUMBER, a right-to-left bound).
pub fn shape_with(linked: &Linked, units: &[u16], how: &Shaping) -> Option<Line> {
    if !needs_shaping(units) && !how.classes.is_some_and(classes_reorder) {
        return None;
    }
    crate::win32::dlls::registry::shape_line(linked, units, how)
}

/// Whether GetCharacterPlacement's preset classes make some of a line
/// right to left: a GCPCLASS_HEBREW (GCPCLASS_ARABIC) or
/// GCPCLASS_LOCALNUMBER, or lpClass[0]'s GCPCLASS_PREBOUNDRTL or
/// GCPCLASS_POSTBOUNDRTL.
pub fn classes_reorder(classes: &[u8]) -> bool {
    classes.iter().any(|&c| matches!(c & 0x0F, 2 | 4)) || classes.first().is_some_and(|&c| c & (GCPCLASS_PREBOUNDRTL | GCPCLASS_POSTBOUNDRTL) != 0)
}

/// lpClass[0]'s bounds: right to left before and after the string.
pub const GCPCLASS_PREBOUNDRTL: u8 = 0x40;
pub const GCPCLASS_POSTBOUNDRTL: u8 = 0x10;

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    /// Latin, Polish, Greek, Cyrillic, CJK and emoji keep GDI's path;
    /// Arabic, Hebrew, Devanagari, Thai, a combining acute and a bidi
    /// mark go to the language pack.
    #[test]
    fn only_complex_text_is_shaped() {
        for plain in ["Hello", "Zażółć gęślą jaźń", "Ελληνικά", "Кириллица", "日本語", "\u{1F600} ok", ""] {
            assert!(!needs_shaping(&wide(plain)), "{plain}");
        }
        for complex in ["سلام", "שלום", "a b שלום", "नमस्ते", "สวัสดี", "a\u{301}", "x\u{200F}y", "\u{FEFB}", "\u{202E}abc"] {
            assert!(needs_shaping(&wide(complex)), "{complex}");
        }
        // A byte-order mark is not Arabic's presentation forms.
        assert!(!needs_shaping(&wide("\u{FEFF}abc")));
    }

    /// ETO_IGNORELANGUAGE and glyph indices are drawn as they are;
    /// ETO_RTLREADING and TA_RTLREADING make the paragraph right to
    /// left.
    #[test]
    fn options_choose_the_direction() {
        assert_eq!(direction(0, 0), Some(false));
        assert_eq!(direction(ETO_RTLREADING, 0), Some(true));
        assert_eq!(direction(0, TA_RTLREADING | 6), Some(true));
        assert_eq!(direction(ETO_IGNORELANGUAGE, 0), None);
        assert_eq!(direction(crate::win32::ttfont::ETO_GLYPH_INDEX | ETO_RTLREADING, 0), None);
    }

    /// GOFFSETs as ETO_PDY pairs: a mark's offset moves it and the
    /// glyph after it comes back; a first glyph's offset moves the
    /// origin.
    #[test]
    fn offsets_become_pdy_pairs() {
        let ((sx, sy), dx) = offset_dx(&[10, 0, 8], &[(0, 0), (-3, 6), (0, 0)], 1);
        assert_eq!((sx, sy), (0, 0));
        assert_eq!(dx, vec![7, 6, 3, -6, 8, 0]);
        let ((sx, sy), dx) = offset_dx(&[5], &[(2, 1)], 1);
        assert_eq!((sx, sy), (2, -1));
        assert_eq!(dx, vec![3, -1]);
        let line = Line { advances: vec![10, 0, 8], offsets: vec![(0, 0), (-3, 6), (0, 0)], ..Line::default() };
        assert_eq!(line.width(), 18);
        assert_eq!(line.pdy().1.iter().step_by(2).sum::<i32>(), 18, "the pairs add up to the width");
    }

    /// UAX #9 rule L2: a right-to-left run reversed, a left-to-right one
    /// inside it (level 2) back in its order; a surrogate pair stays a
    /// pair.
    #[test]
    fn display_order_reverses_the_runs_by_level() {
        assert_eq!(visual_units(&wide("abcd"), &[0, 0, 0, 0]), [0, 1, 2, 3]);
        assert_eq!(visual_units(&wide("abcd"), &[0, 1, 1, 0]), [0, 2, 1, 3]);
        assert_eq!(visual_units(&wide("abcde"), &[1, 1, 2, 2, 1]), [4, 2, 3, 1, 0]);
        assert_eq!(visual_units(&wide("a\u{1F600}b"), &[1, 1, 1, 1]), [3, 1, 2, 0]);
    }

    /// GetCharacterPlacement of salam as the shaper gives it (three
    /// glyphs from the left: meem, lam-alef, seen): with glyph shaping
    /// lpOrder points into the glyphs, lpDx is the glyphs' advances;
    /// without, a glyph per character in display order. The carets are
    /// each character's right edge (right to left), in input order.
    #[test]
    fn placement_of_a_shaped_right_to_left_line() {
        let line = Line {
            glyphs: [449u16, 848, 775].iter().map(|&glyph| LinkedGlyph { font: 0, glyph, visible: true }).collect(),
            advances: vec![10, 12, 8],
            offsets: vec![(0, 0); 3],
            owners: vec![3, 1, 0],
            widths: vec![8, 6, 6, 10],
            levels: vec![1; 4],
            classes: vec![GCPCLASS_HEBREW; 4],
            ..Line::default()
        };
        let units = wide("\u{633}\u{644}\u{627}\u{645}");
        let shaped = placement(&line, &units, true, true, |_| 0);
        assert_eq!(shaped.out, wide("\u{645}\u{627}\u{644}\u{633}"));
        assert_eq!(shaped.glyphs, [449, 848, 775]);
        assert_eq!(shaped.order, [2, 1, 1, 0]);
        assert_eq!(shaped.dx, [10, 12, 8]);
        // seen 22..30 (right 30), lam-alef 10..22: lam at 22, alef 16;
        // meem 0..10, right 10.
        assert_eq!(shaped.carets, [30, 22, 16, 10]);
        assert_eq!(shaped.classes, [GCPCLASS_HEBREW; 4]);
        assert_eq!(shaped.width, 30);
        let plain = placement(&line, &units, false, true, |u| 100 + u as u16);
        assert_eq!(plain.glyphs, [103, 102, 101, 100]);
        assert_eq!(plain.order, [3, 2, 1, 0]);
        assert_eq!(plain.dx, [10, 6, 6, 8]);
        assert_eq!(plain.carets, [30, 22, 16, 10]);
    }

    /// Left to right, a caret is the character's left edge.
    #[test]
    fn placement_of_a_left_to_right_line() {
        let line = Line {
            glyphs: vec![LinkedGlyph { font: 0, glyph: 1, visible: true }, LinkedGlyph { font: 0, glyph: 2, visible: true }],
            advances: vec![5, 7],
            offsets: vec![(0, 0); 2],
            owners: vec![0, 1],
            widths: vec![5, 7],
            levels: vec![0, 0],
            ..Line::default()
        };
        let p = placement(&line, &wide("ab"), true, true, |_| 0);
        assert_eq!((p.order, p.carets, p.out), (vec![0, 1], vec![0, 5], wide("ab")));
    }

    /// ETO_PDY's y of a cluster's characters moves the pen up after the
    /// cluster's last glyph from the left.
    #[test]
    fn pdy_rises_go_after_their_clusters() {
        let mut line = Line { advances: vec![10, 12, 8], offsets: vec![(0, 0); 3], owners: vec![3, 1, 0], ..Line::default() };
        line.glyphs = vec![LinkedGlyph { font: 0, glyph: 1, visible: true }; 3];
        line.set_rises(&[1, 2, 3, 4]);
        // meem (3): 4; lam-alef (1, 2): 5; seen (0): 1.
        assert_eq!(line.rises, [4, 5, 1]);
        assert_eq!(line.pdy().1, [10, 4, 12, 5, 8, 1]);
        assert_eq!(line.cluster_of(2), 1);
    }

    /// A character's place in a shaped line (#820): its cluster's glyphs,
    /// wherever they are from the left. Shalom right to left (final mem,
    /// vav, lamed, shin from the left): shin, unit 0, is the rightmost
    /// glyph; a code unit inside a cluster is its cluster's.
    #[test]
    fn a_character_is_under_its_clusters_glyphs() {
        let owners = [3, 2, 1, 0];
        let advances = [9, 4, 8, 11];
        assert_eq!(cluster_span(&owners, &advances, 0), Some((21, 11)));
        assert_eq!(cluster_span(&owners, &advances, 3), Some((0, 9)));
        // Salam: lam-alef (1, 2) one glyph; a mark glyph after its base.
        assert_eq!(cluster_span(&[3, 1, 0], &[10, 12, 8], 2), Some((10, 12)));
        assert_eq!(cluster_span(&[0, 0, 2], &[7, 0, 5], 1), Some((0, 7)));
        assert_eq!(cluster_span(&[], &[], 0), None);
    }

    /// GetCharacterPlacement without GCP_DIACRITIC (#819): a combining
    /// mark's share of its cluster goes to its base, the mark is
    /// zero-width; a mark alone in its cluster keeps its width.
    #[test]
    fn diacritics_are_zero_width_without_gcp_diacritic() {
        let line = Line { owners: vec![2, 0], widths: vec![5, 5, 8], ..Line::default() };
        // shin, dagesh, lamed.
        let units = wide("\u{5e9}\u{5bc}\u{5dc}");
        assert_eq!(zero_width_marks(&line, &units), [10, 0, 8]);
        let alone = Line { owners: vec![1, 0], widths: vec![6, 3], ..Line::default() };
        assert_eq!(zero_width_marks(&alone, &wide("a\u{301}")), [6, 3]);
        // In the placement: lpDx in display order (lamed, dagesh, shin).
        let line = Line { owners: vec![2, 0, 0], advances: vec![8, 10, 0], offsets: vec![(0, 0); 3], widths: vec![5, 5, 8], levels: vec![1; 3], ..Line::default() };
        let mut line = line;
        line.glyphs = vec![LinkedGlyph { font: 0, glyph: 1, visible: true }; 3];
        assert_eq!(placement(&line, &units, false, false, |_| 0).dx, [8, 0, 10]);
        assert_eq!(placement(&line, &units, false, true, |_| 0).dx, [8, 5, 5]);
    }

    /// GCP_JUSTIFY (#819): the extra width goes to the spaces (not one
    /// at the right end), or to every cluster but the rightmost glyph's;
    /// the logical widths and the glyphs' advances both grow.
    #[test]
    fn justify_widens_the_spaces_or_the_clusters() {
        assert_eq!(justify_shares(7, 3), [3, 2, 2]);
        assert_eq!(justify_shares(2, 4), [1, 1, 0, 0]);
        assert_eq!((trailing_spaces(&wide("ab  ")), trailing_spaces(&wide("  ")), trailing_spaces(&wide("a"))), (2, 2, 0));
        let glyph = LinkedGlyph { font: 0, glyph: 1, visible: true };
        // "a b" left to right, 5 each: 11 more to the space.
        let mut line = Line { glyphs: vec![glyph; 3], owners: vec![0, 1, 2], advances: vec![5, 5, 5], widths: vec![5, 5, 5], ..Line::default() };
        line.justify(&wide("a b"), 26);
        assert_eq!((line.advances.clone(), line.widths.clone(), line.width()), (vec![5, 16, 5], vec![5, 16, 5], 26));
        // Alef, bet, gimel right to left (gimel, bet, alef from the
        // left): no spaces, so the clusters but alef's, the rightmost
        // glyph; bet (first in logical order) takes the odd unit.
        let mut line = Line { glyphs: vec![glyph; 3], owners: vec![2, 1, 0], advances: vec![5, 5, 5], widths: vec![5, 5, 5], ..Line::default() };
        line.justify(&wide("\u{5d0}\u{5d1}\u{5d2}"), 20);
        assert_eq!(line.advances, [7, 8, 5]);
        assert_eq!(line.widths, [5, 8, 7]);
        // Narrower than the line: unchanged.
        line.justify(&wide("\u{5d0}\u{5d1}\u{5d2}"), 3);
        assert_eq!(line.width(), 20);
    }

    /// Preset classes that make a line right to left send it to the
    /// shaper: Hebrew, a local number, a right-to-left bound.
    #[test]
    fn preset_classes_that_reorder() {
        assert!(classes_reorder(&[GCPCLASS_HEBREW, 0]));
        assert!(classes_reorder(&[0, GCPCLASS_LOCALNUMBER]));
        assert!(classes_reorder(&[GCPCLASS_PREBOUNDRTL]));
        assert!(!classes_reorder(&[GCPCLASS_LATIN, GCPCLASS_NEUTRAL, 0]));
        assert!(!classes_reorder(&[0x80]), "GCPCLASS_PREBOUNDLTR");
    }

    /// Nothing is shaped without a shaper registered (the core alone).
    #[test]
    fn without_a_shaper_the_text_keeps_gdis_path() {
        let linked = Linked { fonts: Vec::new(), glyphs: Vec::new(), starts: Vec::new() };
        assert!(shape(&linked, &wide("abc"), false, None).is_none());
        assert!(shape(&linked, &wide("سلام"), false, None).is_none());
    }
}
