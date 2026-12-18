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
pub fn placement(line: &Line, units: &[u16], glyphs: bool, nominal: impl Fn(usize) -> u16) -> Placement {
    let n = units.len();
    let rtl = |u: usize| line.levels.get(u).is_some_and(|l| l % 2 == 1);
    let visual = visual_units(units, &line.levels);
    let out: Vec<u16> = visual.iter().map(|&u| units[u]).collect();
    let classes = (0..n).map(|u| line.classes.get(u).copied().unwrap_or(GCPCLASS_LATIN)).collect();
    let width_of = |u: usize| line.widths.get(u).copied().unwrap_or(0);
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
    if !needs_shaping(units) {
        return None;
    }
    crate::win32::dlls::registry::shape_line(linked, units, rtl, dx)
}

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
        let shaped = placement(&line, &units, true, |_| 0);
        assert_eq!(shaped.out, wide("\u{645}\u{627}\u{644}\u{633}"));
        assert_eq!(shaped.glyphs, [449, 848, 775]);
        assert_eq!(shaped.order, [2, 1, 1, 0]);
        assert_eq!(shaped.dx, [10, 12, 8]);
        // seen 22..30 (right 30), lam-alef 10..22: lam at 22, alef 16;
        // meem 0..10, right 10.
        assert_eq!(shaped.carets, [30, 22, 16, 10]);
        assert_eq!(shaped.classes, [GCPCLASS_HEBREW; 4]);
        assert_eq!(shaped.width, 30);
        let plain = placement(&line, &units, false, |u| 100 + u as u16);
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
        let p = placement(&line, &wide("ab"), true, |_| 0);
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

    /// Nothing is shaped without a shaper registered (the core alone).
    #[test]
    fn without_a_shaper_the_text_keeps_gdis_path() {
        let linked = Linked { fonts: Vec::new(), glyphs: Vec::new(), starts: Vec::new() };
        assert!(shape(&linked, &wide("abc"), false, None).is_none());
        assert!(shape(&linked, &wide("سلام"), false, None).is_none());
    }
}
