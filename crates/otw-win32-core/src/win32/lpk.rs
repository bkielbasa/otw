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
        offset_dx(&self.advances, &self.offsets, 1)
    }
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

    /// Nothing is shaped without a shaper registered (the core alone).
    #[test]
    fn without_a_shaper_the_text_keeps_gdis_path() {
        let linked = Linked { fonts: Vec::new(), glyphs: Vec::new(), starts: Vec::new() };
        assert!(shape(&linked, &wide("abc"), false, None).is_none());
        assert!(shape(&linked, &wide("سلام"), false, None).is_none());
    }
}
