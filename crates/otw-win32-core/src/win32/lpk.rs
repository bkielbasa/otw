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
//! text already in display order and justifies with GCP_JUSTIFY
//! ([`Line::justify`]). #833: its arrays as Windows fills them, measured
//! ([`placement`], [`justified`]). #820: DrawTextW's prefix underline goes under the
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
    // ETO_PDY draws the characters as they come, as ETO_IGNORELANGUAGE
    // does: on Windows (#820, #829, run 50315332375, Tahoma and the
    // System font) ExtTextOutW(ETO_PDY) of salam with no rise is not
    // what lpDx alone draws (shaped, reordered) but pixel for pixel
    // ExtTextOutW(ETO_IGNORELANGUAGE) with the same widths.
    if options & (ETO_IGNORELANGUAGE | crate::win32::ttfont::ETO_GLYPH_INDEX | crate::win32::ttfont::ETO_PDY) != 0 {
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
    /// Each code unit's leading and trailing edge from the line's left,
    /// as ScriptStringCPtoX has them (a right-to-left character's
    /// leading edge is its right one). Empty when the shaper did not
    /// say.
    pub edges: Vec<(i32, i32)>,
    /// Each code unit's bidi embedding level (its item's): odd is right
    /// to left. Empty when the shaper did not say.
    pub levels: Vec<u8>,
    /// Each code unit's GetCharacterPlacement class (GCPCLASS_*).
    pub classes: Vec<u8>,
    /// ExtTextOut's ETO_PDY: how far up the pen moves after each glyph
    /// besides its offsets (empty: nowhere).
    pub rises: Vec<i32>,
    /// Each glyph's SCRIPT_VISATTR::uJustification (empty: a space's
    /// SCRIPT_JUSTIFY_BLANK, any other's SCRIPT_JUSTIFY_CHARACTER).
    pub kinds: Vec<u8>,
    /// The glyphs that are diacritics (SCRIPT_VISATTR::fDiacritic; empty:
    /// none).
    pub diacritics: Vec<bool>,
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

/// What GetCharacterPlacementW reports of a shaped line: the characters
/// in display order (lpOutString); for each character the glyph it is
/// drawn with (lpOrder); the glyphs and their distances from left to
/// right (lpGlyphs, lpDx); each character's caret position (lpCaretPos)
/// and class (lpClass).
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

/// GetCharacterPlacementW's outputs for a shaped line of `units` (the
/// text in logical order). `from`: for each of those units the caller's
/// code unit; `reorder`: GCP_REORDER (without it the caller's string was
/// in display order already, and `from` says where each unit stood).
///
/// As Windows fills them, measured on Windows 10.0.26100 (#833, runs
/// 50312675457 and 50315332375, Tahoma, Segoe UI and DejaVu Sans):
/// - lpGlyphs and lpDx are the shaped glyphs and their advances from
///   left to right whatever GCP_GLYPHSHAPE, GCP_LIGATE and GCP_DIACRITIC
///   say (salam with GCP_REORDER alone: 3 glyphs, the lam-alef among
///   them; a mark's lpDx is its glyph's advance, 0 in DejaVu Sans);
/// - lpOrder is the glyph a character is drawn with: the glyph of its
///   cluster (salam: 2 1 1 0); in a left-to-right cluster of several
///   glyphs each character its own ("x", U+0301 in DejaVu Sans: 0 1);
/// - a right-to-left cluster's characters all have its last glyph (shin
///   with a dagesh, then lamed: 2 2 0), but an Arabic letter's marks
///   each their own (beh, fatha, beh: 2 1 0, carets 30 23 23 where the
///   glyphs are 24, 0 and 7 wide; run 50315332375);
/// - lpCaretPos is that glyph's leading edge: its left edge, and right
///   to left its right edge less one (salam, 55 wide: 54 30 30 13);
/// - lpClass with GCP_REORDER is GCPCLASS_ARABIC (2) for a character at
///   an odd level and GCPCLASS_LATIN (1) for the others, a space and a
///   bracket among Hebrew letters 2, a space beside Latin ones 1;
///   without GCP_REORDER every character is 1 and its caret a left edge
///   (salam in display order: order 0 1 1 2, carets 0 14 14 31).
///
/// The arrays are in the caller's order.
pub fn placement(line: &Line, units: &[u16], from: &[usize], reorder: bool) -> Placement {
    let n = units.len();
    let caller = |u: usize| from.get(u).copied().unwrap_or(u);
    let rtl = |u: usize| reorder && line.levels.get(u).is_some_and(|l| l % 2 == 1);
    let visual = visual_units(units, &line.levels);
    let out: Vec<u16> = visual.iter().map(|&u| units[u]).collect();
    let mut lefts = Vec::with_capacity(line.advances.len());
    let mut x = 0;
    for &advance in &line.advances {
        lefts.push(x);
        x += advance;
    }
    let mut order = vec![0u32; n];
    let mut carets = vec![0i32; n];
    let mut classes = vec![GCPCLASS_LATIN; n];
    let mut owners: Vec<usize> = line.owners.clone();
    owners.sort_unstable();
    owners.dedup();
    for (k, &owner) in owners.iter().enumerate() {
        let end = owners.get(k + 1).copied().unwrap_or(n).min(n);
        let glyphs: Vec<usize> = (0..line.owners.len().min(line.advances.len())).filter(|&g| line.owners[g] == owner).collect();
        let Some(&last) = glyphs.last() else { continue };
        // The cluster's characters as the caller has them.
        let mut chars: Vec<usize> = (owner..end).collect();
        chars.sort_by_key(|&u| caller(u));
        let arabic_cluster = reorder && units.get(owner).is_some_and(|&u| matches!(u, 0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF));
        for (at, &u) in chars.iter().enumerate() {
            // (An Arabic letter's marks each their own glyph, counted
            // from the letter on the right: `at` from the last.)
            let own = arabic_cluster && glyphs.len() == chars.len();
            let glyph = if rtl(u) && own {
                glyphs[glyphs.len() - 1 - at]
            } else if rtl(u) {
                last
            } else {
                glyphs[at.min(glyphs.len() - 1)]
            };
            let to = caller(u);
            if to >= n {
                continue;
            }
            order[to] = glyph as u32;
            carets[to] = if rtl(u) { lefts[glyph] + line.advances[glyph] - 1 } else { lefts[glyph] };
            if rtl(u) {
                classes[to] = GCPCLASS_HEBREW;
            }
        }
    }
    Placement { out, order, dx: line.advances.clone(), carets, classes, glyphs: line.glyphs.iter().map(|g| g.glyph).collect(), width: line.width() }
}

/// Whether a character is a letter of a right-to-left script (Hebrew,
/// Arabic, Syriac, Thaana, N'Ko and their presentation forms).
pub fn is_rtl_char(code: u32) -> bool {
    matches!(code, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFC | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF) && !matches!(code, 0x0660..=0x0669 | 0x06F0..=0x06F9)
}

/// The pixels DrawTextW's prefix underline (and ScriptStringOut's
/// SSA_HOTKEY one) covers for a character drawn in `span` (its
/// cluster's left and width): the cluster's cell, and for a
/// right-to-left letter that cell one pixel to the right. Measured on
/// Windows (#820, #829, run 50315332375, Tahoma at x 10): "&File"'s F,
/// 13 wide at 10, is underlined 10..22; "&shalom"'s shin, 20 wide at
/// 48, 49..68, and "sh&alom"'s lamed, 15 wide at 33, 34..48, with
/// DT_RTLREADING as without.
pub fn underline_span(span: (i32, i32), code: u32) -> (i32, i32) {
    (span.0 + i32::from(is_rtl_char(code)), span.1)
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

/// SCRIPT_VISATTR::uJustification: a character, a blank, and Arabic's
/// blank and letters (SCRIPT_JUSTIFY_ARABIC_NORMAL to _SEEN_M).
pub const JUSTIFY_CHARACTER: u8 = 2;
pub const JUSTIFY_BLANK: u8 = 4;
pub const JUSTIFY_ARABIC_BLANK: u8 = 1;
pub const JUSTIFY_ARABIC_NORMAL: u8 = 7;
pub const JUSTIFY_ARABIC_KASHIDA: u8 = 8;
pub const JUSTIFY_ARABIC_ALEF: u8 = 9;
pub const JUSTIFY_ARABIC_HA: u8 = 10;
pub const JUSTIFY_ARABIC_RA: u8 = 11;
pub const JUSTIFY_ARABIC_BA: u8 = 12;
pub const JUSTIFY_ARABIC_BARA: u8 = 13;
pub const JUSTIFY_ARABIC_SEEN: u8 = 14;
pub const JUSTIFY_ARABIC_SEEN_M: u8 = 15;

/// Whether a glyph of this class parts the words of a line and takes
/// width as a blank or a character does.
fn parts_words(kind: u8) -> bool {
    matches!(kind, JUSTIFY_ARABIC_BLANK | JUSTIFY_CHARACTER | JUSTIFY_BLANK)
}

/// `amount` shared evenly among `takers`, the last ones one more of what
/// does not divide.
fn share(out: &mut [i32], takers: &[usize], amount: i32) {
    let count = takers.len() as i32;
    if count == 0 {
        return;
    }
    let (each, rest) = (amount / count, (amount % count) as usize);
    for (k, &i) in takers.iter().enumerate() {
        out[i] += each + i32::from(takers.len() - k <= rest);
    }
}

/// `dx` more width among the blanks and characters before the last
/// glyph (`class` each glyph's class): the blanks up to three times
/// `average`, then every taker (see `justified`).
///
/// `lost`: the glyphs whose share is not theirs to keep — a diacritic
/// with a blank's or a character's class that stands where the kashida
/// of the KASHIDA, SEEN or SEEN_M after it would go (#930, see
/// `justified_kashida`). Such a blank is first among the blanks, and
/// what it would have goes evenly to the other takers; with blanks in
/// the line such a character is no taker, with none it is the first
/// taker and its share goes to no glyph. Past the blanks' limit every
/// blank has the limit and the lost one's goes with the rest: to the
/// other blanks when there is no character, else as a rest that counts
/// the lost characters among the characters (#943).
fn widen(out: &mut [i32], class: &dyn Fn(usize) -> u8, lost: &dyn Fn(usize) -> bool, average: i32, dx: i32) -> bool {
    let n = out.len();
    let mut takers: Vec<usize> = (0..n.saturating_sub(1)).filter(|&i| parts_words(class(i))).collect();
    takers.sort_by_key(|&i| !lost(i));
    let blanks: Vec<usize> = takers.iter().copied().filter(|&i| class(i) != JUSTIFY_CHARACTER).collect();
    // (A character that is no taker still counts among the characters
    // for the rest's quarter, #943.)
    let lost_characters = takers.iter().filter(|&&i| class(i) == JUSTIFY_CHARACTER && lost(i)).count();
    if !blanks.is_empty() {
        takers.retain(|&i| class(i) != JUSTIFY_CHARACTER || !lost(i));
    }
    let characters: Vec<usize> = takers.iter().copied().filter(|&i| class(i) == JUSTIFY_CHARACTER).collect();
    if takers.is_empty() {
        return false;
    }
    let mut rest = dx;
    if !blanks.is_empty() {
        let limit = 3 * average;
        let all = dx <= limit * blanks.len() as i32;
        let mut theirs = vec![0; n];
        if all {
            share(&mut theirs, &blanks, dx);
        } else {
            blanks.iter().for_each(|&b| theirs[b] = limit);
        }
        let mut over = 0;
        for &b in &blanks {
            if lost(b) {
                over += theirs[b];
            } else {
                out[b] += theirs[b];
            }
        }
        takers.retain(|&i| !lost(i));
        if all {
            share(out, &takers, over);
            return over > 0 && takers.is_empty();
        }
        rest = dx - limit * blanks.len() as i32 + over;
        if characters.is_empty() {
            // Past the limit with no character: the rest to the blanks
            // (which, with no lost one among them, is as if they had
            // shared it all).
            share(out, &takers, rest);
            return takers.is_empty();
        }
        let count = (characters.len() + lost_characters) as i32;
        if rest / count < (average + 2) / 4 {
            let odd = rest % count;
            share(out, &takers, rest - odd);
            for &i in &characters[characters.len() - odd as usize..] {
                out[i] += 1;
            }
            return false;
        }
    }
    let mut theirs = vec![0; n];
    share(&mut theirs, &takers, rest);
    for &i in takers.iter().filter(|&&i| !lost(i)) {
        out[i] += theirs[i];
    }
    false
}

/// Glyphs from left to right (their uJustification, whether they are
/// zero-width, their advances) made `dx` wider or narrower with no
/// kashida: GetCharacterPlacement's GCP_JUSTIFY, and what
/// `justified_kashida` (ScriptJustify, SSA_FIT) does for a line with no
/// Arabic letter's class.
/// As Windows shares it (measured, #829, #833 and #865, Windows
/// 10.0.26100, runs 50305170450, 50312675457, 50315332375 and
/// 50362900312: Segoe UI, Tahoma, DejaVu Sans and the System font, and
/// ScriptJustify alone over made-up glyphs, uspprobe's `sj` lines, every
/// one of whose 2750 wider lines of blanks and characters this gives):
/// - more width goes to the blanks, but not to one that is the last
///   glyph ("ab cd ef" 13 wider: 6 and 7 to the spaces; "ab cd ef " the
///   same, the last space as it was), what an even share leaves over to
///   the last of them;
/// - a blank takes at most three times the average advance of the
///   glyphs before the last (those of no class and zero-width ones not
///   counted, the average rounded down: 7 0-class 2, 7, 14, a blank of
///   10 and a last glyph made 57 wider has the average 9 of four
///   glyphs and gives 7 7 8 and the blank 35; run 50375119556, the USP
///   guest's made-up lines): past that, when the line has character glyphs too,
///   every blank has that much and the rest goes to every taker, blank
///   and character, but the last glyph ("ab cd" of 8 8 4 7 8 made 40
///   wider: the average 6, the space 18, then 22 over four takers:
///   13 13 28 13 8). A rest under a quarter of the average (rounded)
///   for each character first gives the last characters one each of
///   what does not divide among the characters, and the takers the
///   rest;
/// - with no blank, to every character glyph but the last ("abcdef" 13
///   wider: 14 15 13 15 14 8 becomes 16 17 16 18 17 8; Hebrew, whose
///   space is a character like its letters: "shalom" 15 6 12 16
///   becomes 19 10 17 16);
/// - a glyph of no class (SCRIPT_JUSTIFY_NONE: a mark, a joiner) takes
///   none, and Arabic letters none (GCP_JUSTIFY without GCP_KASHIDA
///   widens Arabic at its spaces only);
/// - fZeroWidth changes nothing but the average: a zero-width blank or
///   character takes its share like any other (#929, run 50470916569,
///   the `sj6 z` lines: two zero-width characters made 71 wider give
///   the first 71, and "2z 2 0" made 4 wider is 2 2 0; kept in
///   `testdata/justify929-windows.txt`);
/// - less width is taken from every glyph, the last and those of no
///   class too, what does not divide from the last ones ("ab cd ef" 5
///   narrower: its last five glyphs one less), and an advance may go
///   under 0; a single glyph, or a line whose first glyph has no class,
///   is left as it is. fZeroWidth and fDiacritic change nothing there
///   (#929, run 50483223736).
pub fn justified(kinds: &[u8], zero_width: &[bool], advances: &[i32], dx: i32) -> Vec<i32> {
    let mut out = advances.to_vec();
    let n = kinds.len().min(out.len());
    let zero = |i: usize| zero_width.get(i).copied().unwrap_or(false);
    let class = |i: usize| kinds[i];
    if dx == 0 || n == 0 {
        return out;
    }
    if dx < 0 {
        if n >= 2 && class(0) != 0 {
            let all: Vec<usize> = (0..n).collect();
            let mut less = vec![0; n];
            share(&mut less, &all, -dx);
            for (o, l) in out.iter_mut().zip(less) {
                *o -= l;
            }
        }
        return out;
    }
    let counted: Vec<i32> = (0..n - 1).filter(|&i| !zero(i) && kinds[i] != 0).map(|i| advances[i]).collect();
    let average = if counted.is_empty() { 0 } else { counted.iter().sum::<i32>().max(0) / counted.len() as i32 };
    widen(&mut out[..n], &class, &|_| false, average, dx);
    out
}

/// The kashida points of a line of glyphs from left to right, by their
/// uJustification: for each word that has one, the glyph that is the
/// point and the glyph that takes its width (None: the point is there
/// but its width is lost). As Windows' ScriptJustify chooses them
/// (measured, #849: runs 50362900312 and 50468767157, uspprobe's `sj`
/// lines of made-up classes — all 30600 lines of up to four glyphs over
/// every class, and every random one of up to eleven; run 50334625634,
/// the items of 60 Arabic words in DejaVu Sans and Tahoma):
/// - the words are the runs between glyphs of class 1, 2 or 4 (blanks
///   and characters) before the last glyph;
/// - a word's point is its glyph of the highest priority: KASHIDA (8),
///   then SEEN (14) and SEEN_M (15), HA (10), ALEF (9), a BARA (13)
///   followed by a BA (12), BARA, RA (11), NORMAL (7), BA; of equals
///   the first, but the last plain BARA. The line's last glyph is a
///   point only as KASHIDA, SEEN or SEEN_M;
/// - KASHIDA, SEEN and SEEN_M take the width themselves; the others
///   give it to the glyph after them, "BARA then BA" to the one after
///   the BA. A taker past the line's end is no point at all ("0 7",
///   "7 13 12": nothing to stretch); one that is a blank or a character
///   before the last glyph is a point whose width is lost ("7 1 8" 13
///   wider: 7 to the KASHIDA and the first word's 6 to no glyph);
/// - a KASHIDA, SEEN or SEEN_M with diacritics (fDiacritic glyphs, its
///   marks) before it gives the width to the first of them: the kashida
///   is drawn left of the letter's marks (run 50470916569, the `sj6`
///   lines: "0d 8 1 11 4" 81 wider with iMinKashida 7 is 41 to the
///   diacritic and 40 to the last glyph). That diacritic has it
///   whatever its own class (#930): one that is a blank or a character
///   still parts the words, and takes the kashida of the letter after
///   it ("15 1d 14" 64 wider: two points, 32 to the SEEN_M and 32 to
///   the diacritic; "11 4d 14" 53 wider with iMinKashida 7: 27 to the
///   diacritic and the RA's 26, whose taker is that blank, to no
///   glyph).
pub fn kashida_points(kinds: &[u8], diacritics: &[bool]) -> Vec<(usize, Option<usize>)> {
    let n = kinds.len();
    let own = |k: u8| matches!(k, JUSTIFY_ARABIC_KASHIDA | JUSTIFY_ARABIC_SEEN | JUSTIFY_ARABIC_SEEN_M);
    let bara_ba = |i: usize| kinds[i] == JUSTIFY_ARABIC_BARA && kinds.get(i + 1) == Some(&JUSTIFY_ARABIC_BA);
    let priority = |i: usize| match kinds[i] {
        JUSTIFY_ARABIC_KASHIDA => 9,
        JUSTIFY_ARABIC_SEEN | JUSTIFY_ARABIC_SEEN_M => 8,
        JUSTIFY_ARABIC_HA => 7,
        JUSTIFY_ARABIC_ALEF => 6,
        JUSTIFY_ARABIC_BARA if bara_ba(i) => 5,
        JUSTIFY_ARABIC_BARA => 4,
        JUSTIFY_ARABIC_RA => 3,
        JUSTIFY_ARABIC_NORMAL => 2,
        JUSTIFY_ARABIC_BA => 1,
        _ => 0,
    };
    let mut points = Vec::new();
    let mut start = 0;
    while start < n {
        let end = (start..n).find(|&i| i + 1 < n && parts_words(kinds[i])).unwrap_or(n);
        let mut best: Option<(usize, u8)> = None;
        for i in start..end {
            let p = priority(i);
            if p == 0 || (i + 1 >= n && !own(kinds[i])) {
                continue;
            }
            if best.is_none_or(|(_, b)| p > b || (p == b && p == 4)) {
                best = Some((i, p));
            }
        }
        if let Some((point, p)) = best {
            let taker = if own(kinds[point]) {
                (0..point).rev().find(|&i| !diacritics.get(i).copied().unwrap_or(false)).map_or(0, |i| i + 1)
            } else if p == 5 {
                point + 2
            } else {
                point + 1
            };
            if taker < n {
                points.push((point, (own(kinds[point]) || taker + 1 >= n || !parts_words(kinds[taker])).then_some(taker)));
            }
        }
        start = end + 1;
    }
    points
}

/// Uniscribe's ScriptJustify, and ScriptStringAnalyse's SSA_FIT: glyphs
/// from left to right made `dx` wider or narrower, a kashida at least
/// `min_kashida` wide (iMinKashida). A line with no Arabic letter's
/// class (7 to 15), one glyph alone and a narrower line go by
/// `justified`. With one, as Windows shares the width (measured, #849:
/// the same runs as `kashida_points`, whose `sj` lines — 38000 of run
/// 50362900312 and 46900 of run 50468767157, the second with lines of
/// up to eleven glyphs, any amount up to 300 and any iMinKashida — this
/// gives every one of; and the 9980 lines of run 50470916569 with
/// fDiacritic, fZeroWidth and glyphs that start no cluster):
/// - with iMinKashida over 0 and kashida points, the width goes to
///   min(points, dx / iMinKashida) of them, those with a taker first,
///   evenly, the earlier ones one more of what does not divide; a
///   point's share with no taker is lost (the line then ends up less
///   than `dx` wider). A point whose taker an earlier point has (the
///   letter after two diacritics whose first takes the kashida of the
///   word before them too) counts as no point when it is in the line's
///   last word ("7 0d 1d 8" 89 wider: 89 to the diacritic) and as one
///   with no taker before it ("7 0d 1d 8 2 7" 89 wider: 45 to the
///   diacritic, 44 lost; #943, runs 50510770440, 50511538084 and
///   50511844354, uspprobe's `sj1002` lines, all 26424 of them, kept as
///   `testdata/justify1002-windows.txt`, and 11 of the 14 `sj60` lines
///   that differed);
/// - else (no point, iMinKashida 0 or less, or `dx` under iMinKashida)
///   the blanks and characters before the last glyph take it as in
///   `justified`, the blanks' limit three times the average advance of
///   those takers and of the kashida points' takers (zero-width glyphs
///   and diacritics not counted; 5 when none is left to count);
/// - with no blank or character before the last glyph either: a line
///   that has kashida points and iMinKashida over `dx` shares the width
///   among all its glyphs, the last ones one more ("9 12 0" 4 wider with
///   iMinKashida 7: 1 1 2); any other is left as it is.
///
/// A diacritic with a blank's or a character's class that takes the
/// kashida of the KASHIDA, SEEN or SEEN_M after it (ScriptShape makes
/// none: a mark's class is 0) keeps nothing of the blanks' and
/// characters' width (#930; runs 50470916569 and 50481723269, the
/// `sj6` and `sj60` lines, every one of the 12151 Windows returned for;
/// #943, the 6000 random `sj1012` lines of run 50517668098, kept in
/// `testdata/justify1012-windows.txt`, every one too):
/// - as a blank it is the first of the blanks, and what would be its
///   share goes evenly to the other blanks and characters ("4 4 12 1d
///   15" 58 wider with iMinKashida 0: 19 19 20 among three blanks, the
///   diacritic's 19 then 9 and 10 to the two others: 28 30). Past the
///   blanks' limit (three times the average) with no character every
///   blank has the limit, the diacritic's and the rest going evenly to
///   the others ("8 0 4 1 1d 8 10z 4" of 11 18 11 4 18 8 10 12 94 wider:
///   the limit 24, then 23 more to each of the two others: 47 47). With no
///   other blank or character before the last glyph Windows'
///   ScriptJustify never returns (all 235 such lines measured, and no
///   other); here the line is left as it is;
/// - as a character in a line with blanks it is no taker, but it counts
///   among the characters for the rest past the blanks' limit ("0 1 1 0
///   2 2d 8 1z" of 12 13 14 12 14 2 8 6 83 wider: the blanks 39 each,
///   the rest 5 under a quarter of the average for each of two
///   characters, so 4 to the three takers and the odd one to the
///   character: 40 40 3); with no
///   blank it is the first of the characters and its share goes to no
///   glyph ("11 2 2d 8" 85 wider with iMinKashida 0: 42 lost, 43 to
///   the character before it; "7 2d 8" 43 wider with iMinKashida 200:
///   nothing moves).
pub fn justified_kashida(kinds: &[u8], zero_width: &[bool], diacritics: &[bool], advances: &[i32], dx: i32, min_kashida: i32) -> Vec<i32> {
    justified_or_stuck(kinds, zero_width, diacritics, advances, dx, min_kashida).0
}

/// `justified_kashida`, and whether Windows' ScriptJustify never
/// returns for the line (it is then as it was).
fn justified_or_stuck(kinds: &[u8], zero_width: &[bool], diacritics: &[bool], advances: &[i32], dx: i32, min_kashida: i32) -> (Vec<i32>, bool) {
    let n = kinds.len().min(advances.len());
    if dx <= 0 || n < 2 {
        return (justified(kinds, zero_width, advances, dx), false);
    }
    let zero = |i: usize| zero_width.get(i).copied().unwrap_or(false);
    let diacritic = |i: usize| diacritics.get(i).copied().unwrap_or(false);
    let kinds = &kinds[..n];
    let mut out = advances.to_vec();
    let points = kashida_points(kinds, diacritics);
    if min_kashida > 0 && !points.is_empty() {
        // A point whose taker an earlier point has already: in the line's
        // last word it is no point at all, before it a point whose share
        // is lost (#943).
        let mut shares: Vec<Option<usize>> = Vec::with_capacity(points.len());
        for &(point, taker) in &points {
            let last_word = !(point + 1..n - 1).any(|i| parts_words(kinds[i]));
            match taker {
                Some(t) if shares.contains(&Some(t)) => {
                    if !last_word {
                        shares.push(None);
                    }
                }
                _ => shares.push(taker),
            }
        }
        let used = shares.len().min((dx / min_kashida) as usize);
        if used > 0 {
            let takers = shares.iter().filter_map(|&t| t).map(Some).chain(shares.iter().filter(|t| t.is_none()).map(|_| None)).take(used);
            let (each, rest) = (dx / used as i32, (dx % used as i32) as usize);
            for (k, taker) in takers.enumerate() {
                if let Some(taker) = taker {
                    out[taker] += each + i32::from(k < rest);
                }
            }
            return (out, false);
        }
    }
    let class = |i: usize| kinds[i];
    if !(0..n - 1).any(|i| parts_words(kinds[i])) {
        if min_kashida > 0 && !points.is_empty() {
            share(&mut out[..n], &(0..n).collect::<Vec<_>>(), dx);
        }
        return (out, false);
    }
    let counted: Vec<i32> = (0..n).filter(|&i| !zero(i) && !diacritic(i) && ((i + 1 < n && parts_words(kinds[i])) || points.iter().any(|p| p.1 == Some(i)))).map(|i| advances[i]).collect();
    let average = if counted.is_empty() { 5 } else { counted.iter().sum::<i32>().max(0) / counted.len() as i32 };
    // The diacritics that stand where a kashida would go.
    let lost = |i: usize| points.iter().any(|&(point, taker)| taker == Some(i) && point != i && matches!(kinds[point], JUSTIFY_ARABIC_KASHIDA | JUSTIFY_ARABIC_SEEN | JUSTIFY_ARABIC_SEEN_M));
    let stuck = widen(&mut out[..n], &class, &lost, average, dx);
    (out, stuck)
}

/// Whether ScriptJustify answers S_FALSE and leaves the advances as
/// they were: of two glyphs or more, made narrower when the first glyph
/// is of no class, or made wider with no blank or character before the
/// last glyph and no kashida point, whatever iMinKashida ("0 7" 13
/// wider, "13 12" with iMinKashida 0). (A line with a point and
/// iMinKashida 0, or whose points all lose their width, is S_OK and
/// unchanged; one glyph alone S_OK.)
/// Windows, #865 and #849: every `sj` line of runs 50362900312,
/// 50468767157 and 50470916569 that it returned for (100385, 785 of
/// them S_FALSE).
pub fn justify_does_nothing(kinds: &[u8], diacritics: &[bool], dx: i32) -> bool {
    let n = kinds.len();
    if n < 2 || dx == 0 {
        return false;
    }
    if dx < 0 {
        return kinds[0] == 0;
    }
    !kinds[..n - 1].iter().any(|&k| parts_words(k)) && kashida_points(kinds, diacritics).is_empty()
}

/// The kashida glyphs that fill `extra` more width before a glyph, each
/// `width` wide: their advances from left to right, ceil(extra / width)
/// of them, the first as much narrower as makes the sum `extra`. None
/// when `extra` is under a kashida's width.
/// As Windows lists them in GetCharacterPlacementW's GCP_KASHIDA
/// (measured, #833 and #849: run 50334625634, salam in DejaVu Sans,
/// kashida 7 wide, 13 wider is two kashidas 6 and 7 before the seen,
/// 40 wider six of 5 7 7 7 7 7; run 50470916569, `sweep5`: every amount
/// from 1 to 120 on eight lines in DejaVu Sans and Tahoma). Drawn, the
/// narrower one stands elsewhere: `kashida_fill_drawn`.
pub fn kashida_fill(extra: i32, width: i32) -> Vec<i32> {
    if width <= 0 || extra < width {
        return Vec::new();
    }
    let count = (extra + width - 1) / width;
    let mut out = vec![width; count as usize];
    out[0] = extra - (count - 1) * width;
    out
}

/// The kashida glyphs ScriptTextOut with piJustify and ScriptStringOut
/// after SSA_FIT draw to fill `extra` more width before a glyph, each
/// `width` wide: `kashida_fill`'s count, but the narrower one is the
/// last but one from the left, not the first (GetCharacterPlacementW's
/// list). Measured on Windows (#931, run 50481723269, `drawn60`, kept
/// in the usp10 tests' `drawn60-windows.txt`): DejaVu Sans, kashida 7
/// wide, every amount from 7 to 64 before each glyph of four items —
/// the picture is that of 7s with the odd one last but one (15 wider:
/// 7 1 7; 23: 7 7 2 7; two kashidas: the first, as in the list), and of
/// no other layout unless the pictures cannot be told apart (whole
/// multiples; Tahoma's flat kashida at any place).
pub fn kashida_fill_drawn(extra: i32, width: i32) -> Vec<i32> {
    let mut out = kashida_fill(extra, width);
    if out.len() > 2 {
        let odd = out.len() - 2;
        out.swap(0, odd);
    }
    out
}

/// GetCharacterPlacementW's GCP_KASHIDA: `placement` of a line (as
/// `placement` gives it) whose glyphs are `stretch` wider each, the
/// font's kashida glyph `kashida` (its index and advance) put before
/// each such glyph (`kashida_fill`). lpGlyphs and lpDx grow; lpOrder
/// stays as it was, so a character at or after a kashida names the
/// glyph now at its old place, and lpCaretPos is that glyph's edge
/// (Windows, run 50334625634: salam 13 wider is glyphs 1390 5366 1385
/// 1385 5293, lpDx 15 14 6 7 20, lpOrder 2 1 1 0 as before and carets
/// 34 28 28 14 — the seen's caret the first kashida's right edge less
/// one).
pub fn insert_kashidas(placement: &mut Placement, stretch: &[i32], kashida: (u16, i32)) {
    let (mut glyphs, mut dx) = (Vec::new(), Vec::new());
    for (g, (&glyph, &advance)) in placement.glyphs.iter().zip(&placement.dx).enumerate() {
        for fill in kashida_fill(stretch.get(g).copied().unwrap_or(0), kashida.1) {
            glyphs.push(kashida.0);
            dx.push(fill);
        }
        glyphs.push(glyph);
        dx.push(advance);
    }
    let edges = |dx: &[i32]| {
        let mut x = 0;
        let lefts: Vec<i32> = dx.iter().map(|&advance| (x, x += advance).0).collect();
        (lefts, x)
    };
    let (was, _) = edges(&placement.dx);
    let (lefts, x) = edges(&dx);
    for (i, &glyph) in placement.order.iter().enumerate() {
        let glyph = glyph as usize;
        if glyph < placement.dx.len() && i < placement.carets.len() {
            // A caret at its glyph's left stays at the left of the glyph
            // now there; one at the right (a right-to-left character's,
            // a pixel inside) as far from the right.
            let from_right = was[glyph] + placement.dx[glyph] - placement.carets[i];
            placement.carets[i] = if placement.carets[i] == was[glyph] { lefts[glyph] } else { lefts[glyph] + dx[glyph] - from_right };
        }
    }
    placement.glyphs = glyphs;
    placement.dx = dx;
    placement.width = x;
}

impl Line {
    /// Each glyph's uJustification: `kinds`, or by its character.
    fn justify_kinds(&self, units: &[u16]) -> Vec<u8> {
        if self.kinds.len() == self.glyphs.len() {
            return self.kinds.clone();
        }
        self.owners.iter().map(|&o| if units.get(o) == Some(&0x20) { JUSTIFY_BLANK } else { JUSTIFY_CHARACTER }).collect()
    }

    /// GCP_JUSTIFY with GCP_KASHIDA: how much wider each glyph is to be
    /// by kashidas, the font's kashida `width` wide, for the line to be
    /// `target` wide; None when no kashida is used (the line is not
    /// wider by a kashida's width, or has no kashida point), and then
    /// `justify` widens it. The advances stay as they are: the kashidas
    /// are glyphs of their own (`insert_kashidas`).
    /// As Windows does it (measured, #833: run 50470916569, `sweep5`,
    /// 720 lines of DejaVu Sans and Tahoma, every one): ScriptJustify's
    /// kashida points over the whole line with iMinKashida the
    /// kashida's width (" beh beh beh " 13 wider: 6 and 7 before the
    /// medial beh, the spaces as they were; 3 wider: the first space).
    pub fn kashida_stretch(&self, units: &[u16], target: i32, width: i32) -> Option<Vec<i32>> {
        let extra = target - self.width();
        if width <= 0 || extra < width || self.glyphs.is_empty() {
            return None;
        }
        let kinds = self.justify_kinds(units);
        if kashida_points(&kinds, &self.diacritics).is_empty() {
            return None;
        }
        let wider = justified_kashida(&kinds, &[], &self.diacritics, &self.advances, extra, width);
        Some(wider.iter().zip(&self.advances).map(|(new, old)| new - old).collect())
    }

    /// GetCharacterPlacement's GCP_JUSTIFY (with GCP_MAXEXTENT): the line
    /// widened to `target` as Windows widens it (`justified`): the extra
    /// to its spaces, the one that ends the line left alone ("ab cd ef "
    /// keeps its last space, and nMaxFit counts it); with no space to
    /// every glyph but the last; Hebrew to all its glyphs but a space
    /// that ends the line. Each glyph's share goes to its cluster's
    /// logical width (its first code unit's) too.
    pub fn justify(&mut self, units: &[u16], target: i32) {
        self.justify_how(units, target, false);
    }

    /// `justify` for GCP_KASHIDA in a font with no kashida glyph: the
    /// width shared as ScriptJustify with iMinKashida 0 shares it, the
    /// Arabic letters counted in the blanks' limit (#946, run
    /// 50498365137: DejaVu Sans without U+0640, "ab beh beh beh cd" 88
    /// wider is 19 20 44 24 7 7 44 19 15 as SSA_FIT makes it, where
    /// GCP_JUSTIFY alone gives the spaces 47).
    pub fn justify_without_kashida(&mut self, units: &[u16], target: i32) {
        self.justify_how(units, target, true);
    }

    fn justify_how(&mut self, units: &[u16], target: i32, arabic: bool) {
        let extra = target - self.width();
        if extra <= 0 || self.glyphs.is_empty() {
            return;
        }
        let kinds = self.justify_kinds(units);
        let wider = if arabic { justified_kashida(&kinds, &[], &self.diacritics, &self.advances, extra, 0) } else { justified(&kinds, &[], &self.advances, extra) };
        for (g, (&new, old)) in wider.iter().zip(self.advances.iter_mut()).enumerate() {
            if let Some(w) = self.owners.get(g).and_then(|&o| self.widths.get_mut(o)) {
                *w += new - *old;
            }
            *old = new;
        }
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
    /// Shaped whatever the text (GetCharacterPlacementW: its arrays are
    /// the shaper's for plain text too; DrawTextW: `draw_text_line`).
    pub force: bool,
    /// DrawText's prefixes: the code units that are a hidden '&' (not
    /// shaped, each in the cluster of the character after it, as
    /// Uniscribe's SSA_HOTKEY has them).
    pub hidden: Option<&'a [bool]>,
}

/// `shape` as `how` says. Text with no complex script is shaped too when
/// preset classes make some of it right to left (GCPCLASS_HEBREW,
/// GCPCLASS_LOCALNUMBER, a right-to-left bound).
pub fn shape_with(linked: &Linked, units: &[u16], how: &Shaping) -> Option<Line> {
    if !needs_line(units, how) {
        return None;
    }
    crate::win32::dlls::registry::shape_line(linked, units, how)
}

/// Whether a line goes to the language pack as `how` says: it has a
/// complex script (`needs_shaping`), preset classes reorder it, or its
/// paragraph is right to left (ETO_RTLREADING, TA_RTLREADING,
/// DT_RTLREADING) and it has a character that is no letter. Windows
/// orders text with no right-to-left letter at all as a right-to-left
/// paragraph then, whatever the font (#817, measured on Windows
/// 10.0.26100, run 50312675457, in Tahoma, Segoe UI, DejaVu Sans and the
/// System font alike): "abc." is drawn ".abc", "abc!" "!abc", "12." ".12",
/// ".abc" "abc.", while "abc", "abc. def" and "(abc)" stay. Letters alone
/// stay as they are, so they keep GDI's path.
pub fn needs_line(units: &[u16], how: &Shaping) -> bool {
    how.force || needs_shaping(units) || how.classes.is_some_and(classes_reorder) || (how.rtl && rtl_paragraph_reorders(units))
}

/// Whether text with no complex script may be ordered differently in a
/// right-to-left paragraph: it has a character that is not a letter (a
/// neutral or a number, which the paragraph's direction can take).
pub fn rtl_paragraph_reorders(units: &[u16]) -> bool {
    fontlink::code_points(units).into_iter().any(|(_, code)| !char::from_u32(code).is_some_and(char::is_alphabetic))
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

    /// GetCharacterPlacement of salam as Windows answers it in Tahoma
    /// (#833, run 50312675457: glyphs 993 1020 947 from the left, meem,
    /// lam-alef, seen, advances 14 17 24): lpOrder 2 1 1 0, the carets
    /// each glyph's right edge less one, the classes 2.
    #[test]
    fn placement_of_a_shaped_right_to_left_line() {
        let line = Line {
            glyphs: [993u16, 1020, 947].iter().map(|&glyph| LinkedGlyph { font: 0, glyph, visible: true }).collect(),
            advances: vec![14, 17, 24],
            offsets: vec![(0, 0); 3],
            owners: vec![3, 1, 0],
            widths: vec![24, 9, 8, 14],
            levels: vec![1; 4],
            ..Line::default()
        };
        let units = wide("\u{633}\u{644}\u{627}\u{645}");
        let shaped = placement(&line, &units, &[0, 1, 2, 3], true);
        assert_eq!(shaped.out, wide("\u{645}\u{627}\u{644}\u{633}"));
        assert_eq!(shaped.glyphs, [993, 1020, 947]);
        assert_eq!(shaped.order, [2, 1, 1, 0]);
        assert_eq!(shaped.dx, [14, 17, 24]);
        assert_eq!(shaped.carets, [54, 30, 30, 13]);
        assert_eq!(shaped.classes, [GCPCLASS_HEBREW; 4]);
        assert_eq!(shaped.width, 55);
        // Without GCP_REORDER the caller's "meem alef lam seen" was in
        // display order (the text shaped is its logical order, each unit
        // from the caller's 3 2 1 0): order 0 1 1 2, the carets left
        // edges 0 14 14 31, every class 1.
        let display = placement(&line, &units, &[3, 2, 1, 0], false);
        assert_eq!((display.order, display.carets, display.classes), (vec![0, 1, 1, 2], vec![0, 14, 14, 31], vec![GCPCLASS_LATIN; 4]));
    }

    /// Left to right a caret is the glyph's left edge, and the
    /// characters of a cluster with as many glyphs take one each
    /// (Windows, DejaVu Sans, run 50315332375: "x", U+0301, "b" is order
    /// 0 1 2, carets 0 15 15; "office" with its ffi ligature 0 1 1 1 2 3,
    /// carets 0 14 14 14 37 50).
    #[test]
    fn placement_of_a_left_to_right_line() {
        let glyph = |glyph: u16| LinkedGlyph { font: 0, glyph, visible: true };
        let line = Line { glyphs: vec![glyph(91), glyph(690), glyph(69)], advances: vec![15, 0, 15], owners: vec![0, 0, 2], widths: vec![15, 0, 15], levels: vec![0; 3], ..Line::default() };
        let p = placement(&line, &wide("x\u{301}b"), &[0, 1, 2], true);
        assert_eq!((p.order, p.carets, p.classes, p.dx), (vec![0, 1, 2], vec![0, 15, 15], vec![GCPCLASS_LATIN; 3], vec![15, 0, 15]));
        let line = Line { glyphs: vec![glyph(82), glyph(5044), glyph(70), glyph(72)], advances: vec![14, 23, 13, 14], owners: vec![0, 1, 4, 5], widths: vec![14, 8, 8, 7, 13, 14], levels: vec![0; 6], ..Line::default() };
        let p = placement(&line, &wide("office"), &[0, 1, 2, 3, 4, 5], true);
        assert_eq!((p.order, p.carets, p.out), (vec![0, 1, 1, 1, 2, 3], vec![0, 14, 14, 14, 37, 50], wide("office")));
    }

    /// Mixed text (Windows, DejaVu Sans, run 50315332375, "ab shalom"
    /// with GCP_REORDER: order 0 1 2 6 5 4 3, lpDx 14 15 8 15 6 12 16,
    /// carets 0 14 29 85 69 57 51, classes 1 1 1 2 2 2 2), and a Hebrew
    /// cluster of two glyphs (shin, dagesh, lamed: order 2 2 0, lpDx
    /// 12 0 16, carets 27 27 11).
    #[test]
    fn placement_of_mixed_text_and_of_a_hebrew_mark() {
        let glyph = LinkedGlyph { font: 0, glyph: 1, visible: true };
        let line = Line { glyphs: vec![glyph; 7], advances: vec![14, 15, 8, 15, 6, 12, 16], owners: vec![0, 1, 2, 6, 5, 4, 3], widths: vec![14, 15, 8, 16, 12, 6, 15], levels: vec![0, 0, 0, 1, 1, 1, 1], ..Line::default() };
        let p = placement(&line, &wide("ab \u{5e9}\u{5dc}\u{5d5}\u{5dd}"), &[0, 1, 2, 3, 4, 5, 6], true);
        assert_eq!((p.order, p.carets, p.classes), (vec![0, 1, 2, 6, 5, 4, 3], vec![0, 14, 29, 85, 69, 57, 51], vec![1, 1, 1, 2, 2, 2, 2]));
        assert_eq!(p.out, wide("ab \u{5dd}\u{5d5}\u{5dc}\u{5e9}"));
        let line = Line { glyphs: vec![glyph; 3], advances: vec![12, 0, 16], owners: vec![2, 0, 0], widths: vec![16, 0, 12], levels: vec![1; 3], ..Line::default() };
        let p = placement(&line, &wide("\u{5e9}\u{5bc}\u{5dc}"), &[0, 1, 2], true);
        assert_eq!((p.order, p.carets, p.dx), (vec![2, 2, 0], vec![27, 27, 11], vec![12, 0, 16]));
        // An Arabic letter's mark has its own glyph (Windows, DejaVu
        // Sans, beh fatha beh: order 2 1 0, carets 30 23 23); lam-alef,
        // one glyph of two letters, is both letters' (salam: 2 1 1 0).
        let line = Line { glyphs: vec![glyph; 3], advances: vec![24, 0, 7], owners: vec![2, 0, 0], widths: vec![7, 0, 24], levels: vec![1; 3], ..Line::default() };
        let p = placement(&line, &wide("\u{628}\u{64e}\u{628}"), &[0, 1, 2], true);
        assert_eq!((p.order, p.carets), (vec![2, 1, 0], vec![30, 23, 23]));
        let line = Line { glyphs: vec![glyph; 3], advances: vec![15, 14, 20], owners: vec![3, 1, 0], widths: vec![20, 7, 7, 15], levels: vec![1; 4], ..Line::default() };
        let p = placement(&line, &wide("\u{633}\u{644}\u{627}\u{645}"), &[0, 1, 2, 3], true);
        assert_eq!((p.order, p.carets), (vec![2, 1, 1, 0], vec![48, 28, 28, 14]));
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

    /// Justification as Windows shares it (#829, #833, run 50315332375,
    /// DejaVu Sans; ScriptJustify, SSA_FIT and GCP_JUSTIFY alike).
    #[test]
    fn justified_widens_the_blanks_or_the_characters_and_narrows_all() {
        let latin = |text: &str| text.chars().map(|c| if c == ' ' { JUSTIFY_BLANK } else { JUSTIFY_CHARACTER }).collect::<Vec<u8>>();
        let j = |kinds: &[u8], advances: &[i32], dx: i32| justified(kinds, &[], advances, dx);
        // "ab cd ef": the spaces, what is left over to the last.
        assert_eq!(j(&latin("ab cd ef"), &[14, 15, 8, 13, 15, 8, 14, 8], 13), [14, 15, 14, 13, 15, 15, 14, 8]);
        assert_eq!(j(&latin("ab cd ef"), &[14, 15, 8, 13, 15, 8, 14, 8], -5), [14, 15, 8, 12, 14, 7, 13, 7]);
        // A space that ends the glyphs takes nothing.
        assert_eq!(j(&latin("ab cd ef "), &[14, 15, 8, 13, 15, 8, 14, 8, 8], 13), [14, 15, 14, 13, 15, 15, 14, 8, 8]);
        assert_eq!(j(&latin("ab "), &[14, 15, 8], 13), [20, 22, 8]);
        assert_eq!(j(&latin("ab "), &[14, 15, 8], -5), [13, 13, 6]);
        assert_eq!(j(&latin(" cd"), &[8, 13, 15], 13), [21, 13, 15]);
        // No blank: every glyph but the last.
        assert_eq!(j(&latin("abcdef"), &[14, 15, 13, 15, 14, 8], 13), [16, 17, 16, 18, 17, 8]);
        assert_eq!(j(&latin("abcdef"), &[14, 15, 13, 15, 14, 8], -5), [14, 14, 12, 14, 13, 7]);
        // GCP_JUSTIFY of "abcdef" 5 narrower: "abcde" (71) widened to 74.
        assert_eq!(j(&latin("abcde"), &[14, 15, 13, 15, 14], 3), [14, 16, 14, 16, 14]);
        // Hebrew "shalom olam", its space a character: 15 12 6 14 8 15 6 12 16.
        assert_eq!(j(&[2; 9], &[15, 12, 6, 14, 8, 15, 6, 12, 16], 13), [16, 13, 7, 16, 10, 17, 8, 14, 16]);
        assert_eq!(j(&[2; 9], &[15, 12, 6, 14, 8, 15, 6, 12, 16], -5), [15, 12, 6, 14, 7, 14, 5, 11, 15]);
        assert_eq!(j(&[2; 4], &[15, 6, 12, 16], 13), [19, 10, 17, 16]);
        assert_eq!(j(&[2; 4], &[15, 6, 12, 16], -5), [14, 5, 11, 14]);
        // "shalom olam " with the space that ends the line a blank of
        // its own (from the left: olam, space, shalom, then that space):
        // every glyph but it, one more to the last four takers.
        assert_eq!(j(&[2, 2, 2, 2, 2, 2, 2, 2, 2, 4], &[15, 12, 6, 14, 8, 15, 6, 12, 16, 8], 13), [16, 13, 7, 15, 9, 17, 8, 14, 18, 8]);
        // Arabic: the space takes it all (8 becomes 48); letters alone
        // take none. A zero-width character is a taker like any other
        // (#929; Windows, `sj6 z 1175`: classes 2z 2 0 of 7 1 12 made
        // 4 wider gain 2 2 0), a glyph of no class is none.
        assert_eq!(j(&[7, 7, 1, 7, 7], &[10, 10, 8, 10, 10], 40), [10, 10, 48, 10, 10]);
        assert_eq!(j(&[7, 7, 7], &[14, 17, 24], 20), [14, 17, 24]);
        assert_eq!(justified(&[2, 2, 2], &[false, true, false], &[5, 0, 5], 4), [7, 2, 5]);
        assert_eq!(justified(&[2, 0, 2], &[false, true, false], &[5, 0, 5], 4), [9, 0, 5]);
        assert_eq!(justified(&[2, 2, 0], &[true, false, false], &[7, 1, 12], 4), [9, 3, 12]);
        assert_eq!(j(&latin("ab"), &[5, 5], 0), [5, 5]);
    }

    /// A blank is widened to three times the average advance, then
    /// every glyph but the last (#865: ScriptJustify alone over made-up
    /// glyphs, run 50362900312, uspprobe's `sj` lines; and the System
    /// font's GCP_JUSTIFY, runs 50334625634 and 50341476912).
    #[test]
    fn justified_widens_a_blank_to_its_limit_then_every_taker() {
        let j = |kinds: &[u8], advances: &[i32], dx: i32| justified(kinds, &[], advances, dx);
        // "ab cd" in the System font, 8 8 4 7 8: the average of the first
        // four is 6, the space's limit 18.
        let ab_cd = [2, 2, 4, 2, 2];
        assert_eq!(j(&ab_cd, &[8, 8, 4, 7, 8], 13), [8, 8, 17, 7, 8]);
        assert_eq!(j(&ab_cd, &[8, 8, 4, 7, 8], 18), [8, 8, 22, 7, 8]);
        // One past it: the space 18, and the one left is under a quarter
        // of the average for each of the three characters, so the last
        // character has it.
        assert_eq!(j(&ab_cd, &[8, 8, 4, 7, 8], 19), [8, 8, 22, 8, 8]);
        assert_eq!(j(&ab_cd, &[8, 8, 4, 7, 8], 40), [13, 13, 28, 13, 8]);
        // Ten-wide glyphs "aa a aa a", the limit 30 a blank.
        let line = [2, 2, 4, 2, 4, 2, 2, 4, 2];
        let tens = [10; 9];
        assert_eq!(j(&line, &tens, 60), [10, 10, 30, 10, 30, 10, 10, 30, 10]);
        // "aa a aa": 60 goes to the two blanks; 62 leaves 2 for the
        // four characters before the last, under 3 each: the last two
        // one each; 66 leaves 6, still under 3 each: 6 % 4 = 2 to the
        // last two characters and 4 over the six takers, the last four.
        assert_eq!(j(&line[..7], &tens[..7], 60), [10, 10, 40, 10, 40, 10, 10]);
        assert_eq!(j(&line[..7], &tens[..7], 62), [10, 10, 40, 11, 40, 11, 10]);
        assert_eq!(j(&line[..7], &tens[..7], 66), [10, 10, 41, 12, 41, 12, 10]);
        // 3 for each of the four characters and over: evenly to the six
        // takers, the last ones first.
        assert_eq!(j(&line[..7], &tens[..7], 73), [12, 12, 42, 12, 42, 13, 10]);
        // A glyph of no class takes nothing when the line widens, and is
        // counted in the average; one flagged zero-width is not counted
        // (the average 12, the blank's limit 36) and takes its share of
        // the 14 left.
        assert_eq!(j(&[2, 0, 4, 2, 2], &[10, 10, 10, 10, 10], 50), [16, 10, 47, 17, 10]);
        assert_eq!(justified(&[2, 2, 4, 2, 2], &[false, true, false, false, false], &[12, 0, 12, 12, 12], 50), [15, 3, 52, 16, 12]);
        // Glyphs the font lacks (0 wide) are characters: "ab shalom cd"
        // in the System font to 109, and Arabic "salam alaykum" to 102.
        assert_eq!(j(&[2, 2, 4, 2, 2, 2, 2, 4, 2, 2], &[8, 8, 4, 0, 0, 0, 0, 4, 7, 8], 70), [13, 13, 19, 6, 6, 6, 6, 19, 13, 8]);
        assert_eq!(j(&[2, 2, 2, 2, 2, 4, 2, 2, 2, 2], &[0, 0, 0, 0, 0, 4, 0, 0, 0, 0], 98), [10, 11, 11, 11, 11, 15, 11, 11, 11, 0]);
    }

    /// Narrower: every glyph gives, a mark and the last one too, and
    /// none is kept at 0 (#865, run 50362900312, `sj` lines).
    #[test]
    fn justified_narrows_every_glyph_and_not_a_line_that_starts_with_no_class() {
        let j = |kinds: &[u8], advances: &[i32], dx: i32| justified(kinds, &[], advances, dx);
        assert_eq!(j(&[2, 0, 4, 2], &[10, 0, 10, 10], -6), [9, -1, 8, 8]);
        assert_eq!(j(&[2, 2], &[1, 1], -5), [-1, -2]);
        assert_eq!(j(&[7, 7, 1, 7], &[10, 10, 10, 10], -4), [9, 9, 9, 9]);
        // One glyph, or no class on the first: as it was.
        assert_eq!(j(&[2], &[10], -4), [10]);
        assert_eq!(j(&[0, 2, 2], &[10, 10, 10], -4), [10, 10, 10]);
        assert_eq!(justified(&[0, 2, 2], &[true, false, false], &[0, 10, 10], -4), [0, 10, 10]);
        // A zero-width character first gives like any other (#929, run
        // 50483223736: all 1000 narrower lines with the flags).
        assert_eq!(justified(&[2, 2, 2], &[true, false, false], &[0, 10, 10], -4), [-1, 9, 8]);
    }

    /// GCP_JUSTIFY on a line: the glyphs' advances and their clusters'
    /// logical widths both grow.
    #[test]
    fn justify_widens_the_line_and_its_logical_widths() {
        let glyph = LinkedGlyph { font: 0, glyph: 1, visible: true };
        // "a b" left to right, 5 each: 11 more to the space.
        let mut line = Line { glyphs: vec![glyph; 3], owners: vec![0, 1, 2], advances: vec![5, 5, 5], widths: vec![5, 5, 5], ..Line::default() };
        line.justify(&wide("a b"), 26);
        assert_eq!((line.advances.clone(), line.widths.clone(), line.width()), (vec![5, 16, 5], vec![5, 16, 5], 26));
        // Alef, bet, gimel right to left (gimel, bet, alef from the
        // left): no blank, so every glyph but the last from the left,
        // alef's; bet's, the later taker, has the odd unit.
        let mut line = Line { glyphs: vec![glyph; 3], owners: vec![2, 1, 0], advances: vec![5, 5, 5], widths: vec![5, 5, 5], ..Line::default() };
        line.justify(&wide("\u{5d0}\u{5d1}\u{5d2}"), 20);
        assert_eq!(line.advances, [7, 8, 5]);
        assert_eq!(line.widths, [5, 8, 7]);
        // The shaper's kinds are used when it gave them: Arabic letters
        // take nothing.
        let mut line = Line { glyphs: vec![glyph; 3], owners: vec![2, 1, 0], advances: vec![5, 5, 5], widths: vec![5, 5, 5], kinds: vec![JUSTIFY_ARABIC_NORMAL; 3], ..Line::default() };
        line.justify(&wide("\u{633}\u{644}\u{645}"), 20);
        assert_eq!(line.width(), 15);
        // Narrower than the line: unchanged.
        line.justify(&wide("\u{633}\u{644}\u{645}"), 3);
        assert_eq!(line.width(), 15);
    }

    #[test]
    fn a_right_to_left_letters_underline_is_a_pixel_to_the_right() {
        assert_eq!(underline_span((0, 13), 'F' as u32), (0, 13));
        assert_eq!(underline_span((38, 20), 0x5E9), (39, 20));
        assert_eq!(underline_span((23, 15), 0x5DC), (24, 15));
        assert_eq!(underline_span((5, 9), 0x633), (6, 9));
        // A digit among Arabic letters reads left to right.
        assert_eq!(underline_span((5, 9), 0x661), (5, 9));
        assert!(is_rtl_char(0xFB2A) && !is_rtl_char(0x41) && !is_rtl_char(0x200F));
    }

    /// GetCharacterPlacementW shapes plain text too (`Shaping::force`),
    /// and a right-to-left paragraph orders text with no letter of a
    /// right-to-left script (#817).
    #[test]
    fn a_line_is_shaped_when_forced_or_when_its_paragraph_reorders_it() {
        let rtl = Shaping { rtl: true, ..Shaping::default() };
        // Windows (run 50312675457): "abc." is drawn ".abc" with
        // ETO_RTLREADING, "12." ".12", ".abc" "abc."; "abc" stays.
        for text in ["abc.", "abc!", "a b.", "12.", "abc...", ".abc", "abc. def", "(abc)"] {
            assert!(needs_line(&wide(text), &rtl), "{text}");
            assert!(!needs_line(&wide(text), &Shaping::default()), "{text}");
        }
        assert!(!needs_line(&wide("abc"), &rtl));
        assert!(needs_line(&wide("abc"), &Shaping { force: true, ..Shaping::default() }));
        assert!(rtl_paragraph_reorders(&wide("a b")) && !rtl_paragraph_reorders(&wide("ab")));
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

    /// Numbers after a word of a kept line ("c 1 2 a 3": `after(line, "c")`
    /// is 1 2).
    fn numbers(text: &str) -> Vec<i32> {
        text.split(';').next().unwrap_or("").split_whitespace().map_while(|t| t.parse().ok()).collect()
    }

    /// ScriptJustify as Windows 10.0.26100 justified 2500 lines (#849):
    /// every 59th line of run 50362900312, every 131st and 20th of run
    /// 50468767157's patterns and random lines, every 10th and 4th of run
    /// 50470916569's narrower and flagged ones. Each is "c" the glyphs'
    /// uJustification (0x100: no cluster start, 0x200: fDiacritic, 0x400:
    /// fZeroWidth), "a" their advances, iDx, iMinKashida, the HRESULT and
    /// what each glyph gained. (The lines Windows never returned for,
    /// those with a diacritic of a class of its own and those with a
    /// zero-width character are in `testdata/justify929-windows.txt`
    /// and `justify930-windows.txt`.)
    #[test]
    fn justified_kashida_is_windows_on_the_kept_lines() {
        let mut modes = [0; 3];
        let mut wrong_hr = Vec::new();
        for line in include_str!("testdata/justify849-windows.txt").lines() {
            let field = |word: &str| numbers(line.split_once(word).unwrap().1);
            let (flags, advances, dx, min) = (field(" c "), field(" a "), field(" dx ")[0], field(" min ")[0]);
            let says_nothing = line.contains("hr=1:");
            let gained = numbers(line.split_once(": ").unwrap().1);
            let kinds: Vec<u8> = flags.iter().map(|f| (f & 0xF) as u8).collect();
            let zero: Vec<bool> = flags.iter().map(|f| f & 0x400 != 0).collect();
            let diacritics: Vec<bool> = flags.iter().map(|f| f & 0x200 != 0).collect();
            let out = justified_kashida(&kinds, &zero, &diacritics, &advances, dx, min);
            let got: Vec<i32> = out.iter().zip(&advances).map(|(o, a)| o - a).collect();
            assert_eq!(got, gained, "{line}");
            if justify_does_nothing(&kinds, &diacritics, dx) != says_nothing {
                wrong_hr.push(line);
            }
            let points = kashida_points(&kinds, &diacritics);
            modes[if dx > 0 && min > 0 && !points.is_empty() && dx >= min { 0 } else if kinds.iter().any(|&k| k >= JUSTIFY_ARABIC_NORMAL) { 1 } else { 2 }] += 1;
        }
        // Lines widened by kashidas, Arabic ones widened without, and
        // lines with no Arabic class.
        assert!(modes.iter().all(|&m| m > 300), "{modes:?}");
        assert!(wrong_hr.is_empty(), "{} {:?}", wrong_hr.len(), &wrong_hr[..wrong_hr.len().min(12)]);
    }

    /// ScriptJustify with zero-width characters (#929) as Windows
    /// 10.0.26100 justified them (the file's head names the runs): a
    /// glyph with fZeroWidth and uJustification 2 takes its share like
    /// any character, wider and narrower.
    #[test]
    fn a_zero_width_character_takes_its_share_as_on_windows() {
        let (mut wider, mut narrower) = (0, 0);
        for line in include_str!("testdata/justify929-windows.txt").lines().filter(|l| !l.starts_with('#')) {
            let field = |word: &str| numbers(line.split_once(word).unwrap().1);
            let (flags, advances, dx, min) = (field(" c "), field(" a "), field(" dx ")[0], field(" min ")[0]);
            let kinds: Vec<u8> = flags.iter().map(|f| (f & 0xF) as u8).collect();
            let zero: Vec<bool> = flags.iter().map(|f| f & 0x400 != 0).collect();
            let diacritics: Vec<bool> = flags.iter().map(|f| f & 0x200 != 0).collect();
            let out = justified_kashida(&kinds, &zero, &diacritics, &advances, dx, min);
            let got: Vec<i32> = out.iter().zip(&advances).map(|(o, a)| o - a).collect();
            assert_eq!(got, numbers(line.split_once(": ").unwrap().1), "{line}");
            assert_eq!(justify_does_nothing(&kinds, &diacritics, dx), line.contains("hr=1:"), "{line}");
            if dx < 0 {
                narrower += 1;
            } else {
                assert!((0..kinds.len()).any(|i| zero[i] && kinds[i] == JUSTIFY_CHARACTER), "{line}");
                wider += 1;
            }
        }
        assert_eq!((wider, narrower), (428, 250));
    }

    /// ScriptJustify with diacritics that have a class of their own
    /// (#930), as Windows 10.0.26100 justified them (the file's head
    /// names the runs): a blank or a character that is a diacritic
    /// before a KASHIDA, SEEN or SEEN_M takes that letter's kashida and
    /// nothing else; and the lines Windows never returned for are those
    /// where such a blank is the only taker.
    #[test]
    fn justified_kashida_is_windows_with_classed_diacritics() {
        let (mut returned, mut stuck_lines, mut classed) = (0, 0, 0);
        for line in include_str!("testdata/justify930-windows.txt").lines().filter(|l| !l.starts_with('#')) {
            let field = |word: &str| numbers(line.split_once(word).unwrap().1);
            let (flags, advances, dx, min) = (field(" c "), field(" a "), field(" dx ")[0], field(" min ")[0]);
            let kinds: Vec<u8> = flags.iter().map(|f| (f & 0xF) as u8).collect();
            let zero: Vec<bool> = flags.iter().map(|f| f & 0x400 != 0).collect();
            let diacritics: Vec<bool> = flags.iter().map(|f| f & 0x200 != 0).collect();
            let (out, stuck) = justified_or_stuck(&kinds, &zero, &diacritics, &advances, dx, min);
            assert_eq!(stuck, line.ends_with("HANG"), "{line}");
            if stuck {
                assert_eq!(out, advances, "{line}");
                stuck_lines += 1;
                continue;
            }
            let got: Vec<i32> = out.iter().zip(&advances).map(|(o, a)| o - a).collect();
            assert_eq!(got, numbers(line.split_once(": ").unwrap().1), "{line}");
            assert_eq!(justify_does_nothing(&kinds, &diacritics, dx), line.contains("hr=1:"), "{line}");
            returned += 1;
            classed += usize::from((0..kinds.len()).any(|i| diacritics[i] && parts_words(kinds[i])));
        }
        assert_eq!((returned, stuck_lines), (1338, 235));
        assert!(classed > 1000, "{classed}");
    }

    /// GCP_KASHIDA and SSA_FIT in a font with Arabic letters and no
    /// kashida glyph (#946: DejaVu Sans without U+0640, run 50498365137;
    /// `testdata/nokashida946-windows.txt`): no kashida, the width to
    /// the blanks (and Latin letters) as GCP_JUSTIFY gives it, a word
    /// alone not widened at all.
    #[test]
    fn a_font_without_a_kashida_widens_as_on_windows() {
        let mut wrong = Vec::new();
        let mut checked = 0;
        for line in include_str!("testdata/nokashida946-windows.txt").lines().filter(|l| !l.starts_with('#')) {
            let field = |word: &str| numbers(line.split_once(word).unwrap().1);
            let (classes, dx, more) = (field("; classes "), field("; dx "), field("; +")[0]);
            let kinds: Vec<u8> = classes.iter().map(|&c| c as u8).collect();
            let shaped = Line { glyphs: dx.iter().map(|_| LinkedGlyph { font: 0, glyph: 1, visible: true }).collect(), advances: dx.clone(), kinds: kinds.clone(), ..Line::default() };
            let mut gcp = shaped.clone();
            gcp.justify_without_kashida(&[], shaped.width() + more);
            let gcp = gcp.advances;
            let fit = justified_kashida(&kinds, &[], &[], &dx, more, 0);
            checked += 1;
            if gcp != field("; gcp dx ") || fit != field("; fit ") {
                wrong.push(format!("{line} | OTW gcp {gcp:?} fit {fit:?}"));
            }
        }
        assert_eq!(checked, 168);
        assert!(wrong.is_empty(), "{} of {checked} differ:\n{}", wrong.len(), wrong.join("\n"));
    }

    /// ScriptJustify with two diacritics before a KASHIDA, SEEN or SEEN_M
    /// glyph (#943) as Windows 10.0.26100 justified them: every class of
    /// the diacritics, the letter and the glyphs beside them
    /// (`testdata/justify943-windows.txt`, run 50498365137).
    #[test]
    fn two_diacritics_before_a_kashida_letter_are_windows() {
        let mut wrong = Vec::new();
        let mut checked = 0;
        for line in include_str!("testdata/justify943-windows.txt").lines().filter(|l| !l.starts_with('#')) {
            let field = |word: &str| numbers(line.split_once(word).unwrap().1);
            let (flags, advances, dx, min) = (field(" c "), field(" a "), field(" dx ")[0], field(" min ")[0]);
            let kinds: Vec<u8> = flags.iter().map(|f| (f & 0xF) as u8).collect();
            let zero: Vec<bool> = flags.iter().map(|f| f & 0x400 != 0).collect();
            let diacritics: Vec<bool> = flags.iter().map(|f| f & 0x200 != 0).collect();
            let (out, stuck) = justified_or_stuck(&kinds, &zero, &diacritics, &advances, dx, min);
            let got: Vec<i32> = out.iter().zip(&advances).map(|(o, a)| o - a).collect();
            checked += 1;
            if stuck || got != numbers(line.split_once(": ").unwrap().1) || justify_does_nothing(&kinds, &diacritics, dx) != line.contains("hr=1:") {
                wrong.push(format!("{line} | OTW {got:?}{}", if stuck { " stuck" } else { "" }));
            }
        }
        assert_eq!(checked, 8640 + 4563);
        assert!(wrong.is_empty(), "{} of {checked} differ:\n{}", wrong.len(), wrong.join("\n"));
    }

    /// Two points with one taker (#943): the first diacritic before a
    /// KASHIDA, SEEN or SEEN_M that the word before it gives its width to
    /// too. Windows 10.0.26100 (`testdata/justify1002-windows.txt`, runs
    /// 50510770440, 50511538084 and 50511844354, and 11 `sj60` lines of
    /// run 50481723269): in the line's last word the second is no point,
    /// before it one whose share is lost.
    #[test]
    fn two_points_with_one_taker_are_windows() {
        let mut wrong = Vec::new();
        let mut checked = 0;
        for line in include_str!("testdata/justify1002-windows.txt").lines().filter(|l| !l.starts_with('#')) {
            let field = |word: &str| numbers(line.split_once(word).unwrap().1);
            let (flags, advances, dx, min) = (field(" c "), field(" a "), field(" dx ")[0], field(" min ")[0]);
            let kinds: Vec<u8> = flags.iter().map(|f| (f & 0xF) as u8).collect();
            let zero: Vec<bool> = flags.iter().map(|f| f & 0x400 != 0).collect();
            let diacritics: Vec<bool> = flags.iter().map(|f| f & 0x200 != 0).collect();
            let got: Vec<i32> = justified_kashida(&kinds, &zero, &diacritics, &advances, dx, min).iter().zip(&advances).map(|(o, a)| o - a).collect();
            checked += 1;
            if got != numbers(line.split_once(": ").unwrap().1) {
                wrong.push(format!("{line} | OTW {got:?}"));
            }
        }
        assert_eq!(checked, 8285);
        assert!(wrong.is_empty(), "{} of {checked} differ:\n{}", wrong.len(), wrong.join("\n"));
        let d = |at: &[usize], n: usize| (0..n).map(|i| at.contains(&i)).collect::<Vec<bool>>();
        let gained = |kinds: &[u8], advances: &[i32]| -> Vec<i32> {
            justified_kashida(kinds, &[], &d(&[1, 2], kinds.len()), advances, 89, 1).iter().zip(advances).map(|(o, a)| o - a).collect()
        };
        // The letter in the last word: no point of its own.
        assert_eq!(gained(&[7, 0, 1, 8], &[13, 5, 6, 12]), [0, 89, 0, 0]);
        // Before it: two shares, the letter's lost.
        assert_eq!(gained(&[7, 0, 1, 8, 2, 7], &[13, 5, 6, 12, 9, 10]), [0, 45, 0, 0, 0, 0]);
    }

    /// A diacritic with a blank's or a character's class that has the
    /// kashida of the letter after it, with no kashida used (#943), as
    /// Windows 10.0.26100 justified it (`testdata/justify1012-windows.txt`:
    /// run 50517668098's 6000 random `sj1012` lines, and `sj60` lines
    /// 1006, 1908 and 2369 of run 50481723269): past the blanks' limit
    /// with no character, every blank has the limit, the diacritic's goes
    /// with the rest to the other blanks; a character that is no taker
    /// still counts for the rest's quarter.
    #[test]
    fn a_lost_diacritic_past_the_limit_is_windows() {
        let mut wrong = Vec::new();
        let mut checked = 0;
        for line in include_str!("testdata/justify1012-windows.txt").lines().filter(|l| !l.starts_with('#')) {
            let field = |word: &str| numbers(line.split_once(word).unwrap().1);
            let (flags, advances, dx, min) = (field(" c "), field(" a "), field(" dx ")[0], field(" min ")[0]);
            let kinds: Vec<u8> = flags.iter().map(|f| (f & 0xF) as u8).collect();
            let zero: Vec<bool> = flags.iter().map(|f| f & 0x400 != 0).collect();
            let diacritics: Vec<bool> = flags.iter().map(|f| f & 0x200 != 0).collect();
            let (out, stuck) = justified_or_stuck(&kinds, &zero, &diacritics, &advances, dx, min);
            let got: Vec<i32> = out.iter().zip(&advances).map(|(o, a)| o - a).collect();
            checked += 1;
            if stuck || justify_does_nothing(&kinds, &diacritics, dx) || got != numbers(line.split_once(": ").unwrap().1) {
                wrong.push(format!("{line} | OTW {got:?} stuck {stuck}"));
            }
        }
        assert_eq!(checked, 6003);
        assert!(wrong.is_empty(), "{} of {checked} differ:\n{}", wrong.len(), wrong.join("\n"));
        let gained = |kinds: &[u8], diacritics: &[usize], advances: &[i32], dx: i32| -> Vec<i32> {
            let d: Vec<bool> = (0..kinds.len()).map(|i| diacritics.contains(&i)).collect();
            justified_kashida(kinds, &[], &d, advances, dx, 0).iter().zip(advances).map(|(o, a)| o - a).collect()
        };
        // The average 8, the limit 24: 24 each to the blanks, the
        // diacritic's 24 and the 22 over shared by the two others.
        assert_eq!(gained(&[8, 0, 4, 1, 1, 8, 10, 4], &[4], &[11, 18, 11, 4, 18, 8, 10, 12], 94), [0, 0, 47, 47, 0, 0, 0, 0]);
        // Two blanks at the limit 39, the rest 5 for one character and
        // the diacritic: under a quarter of the average each, so the odd
        // one to the character.
        assert_eq!(gained(&[0, 1, 1, 0, 2, 2, 8, 1], &[5], &[12, 13, 14, 12, 14, 2, 8, 6], 83), [0, 40, 40, 0, 3, 0, 0, 0]);
    }

    /// A diacritic with a class of its own before a letter that takes
    /// its kashida itself (#930).
    #[test]
    fn a_classed_diacritic_takes_the_kashida_of_the_letter_after_it() {
        let d = |at: usize, n: usize| (0..n).map(|i| i == at).collect::<Vec<bool>>();
        let gained = |kinds: &[u8], diacritics: &[bool], advances: &[i32], dx: i32, min: i32| -> Vec<i32> {
            justified_kashida(kinds, &[], diacritics, advances, dx, min).iter().zip(advances).map(|(o, a)| o - a).collect()
        };
        // It parts the words and has the kashida: two points.
        assert_eq!(kashida_points(&[15, 1, 14], &d(1, 3)), [(0, Some(0)), (2, Some(1))]);
        assert_eq!(gained(&[15, 1, 14], &d(1, 3), &[9, 14, 13], 64, 1), [32, 32, 0]);
        // The RA's taker is that blank (lost); the SEEN's is it too.
        assert_eq!(gained(&[11, 4, 14], &d(1, 3), &[13, 9, 17], 53, 7), [0, 27, 0]);
        // No kashida used: as a blank its share goes on to the others.
        assert_eq!(gained(&[4, 4, 12, 1, 15], &d(3, 5), &[19, 3, 15, 2, 8], 58, 0), [28, 30, 0, 0, 0]);
        assert_eq!(gained(&[2, 7, 4, 14, 4, 1, 4], &d(2, 7), &[8, 14, 12, 9, 10, 20, 17], 89, 0), [9, 0, 0, 0, 40, 40, 0]);
        // As a character: no taker beside blanks; with none, the first
        // taker, and its share is lost.
        assert_eq!(gained(&[2, 14, 4, 8], &d(0, 4), &[1, 3, 9, 13], 78, 200), [0, 0, 78, 0]);
        assert_eq!(gained(&[11, 2, 2, 8], &d(2, 4), &[2, 20, 7, 11], 85, 0), [0, 43, 0, 0]);
        assert_eq!(gained(&[7, 2, 8], &d(1, 3), &[6, 12, 15], 43, 200), [0, 0, 0]);
        // The only taker: Windows never returns; nothing moves here.
        assert_eq!(justified_or_stuck(&[1, 14, 0], &[], &d(0, 3), &[17, 16, 17], 89, 0), (vec![17, 16, 17], true));
        // A diacritic before a letter that is not its word's point is a
        // blank like any other.
        assert_eq!(gained(&[7, 1, 1, 14, 0, 7, 8], &[false, true, true, false, false, false, false], &[3, 16, 3, 1, 1, 8, 10], 32, 200), [0, 16, 16, 0, 0, 0, 0]);
    }

    /// The kashida points, one a word: the highest class, the first of
    /// equals but the last plain BARA; the width to the glyph after it,
    /// to a KASHIDA or SEEN itself.
    #[test]
    fn kashida_points_are_a_words_highest_class() {
        let points = |kinds: &[u8]| kashida_points(kinds, &[]);
        // salam as ScriptShape gives it, from the left: meem (alone, 0),
        // lam-alef (7), seen (initial, 14): the seen, which takes it.
        assert_eq!(points(&[0, 7, 14]), [(2, Some(2))]);
        // A tatweel before anything.
        assert_eq!(points(&[14, 8, 9]), [(1, Some(1))]);
        // Three behs (final 9, medial 12, initial 0): the alef class,
        // the width to the glyph right of it.
        assert_eq!(points(&[9, 12, 0]), [(0, Some(1))]);
        // BARA followed by BA: two glyphs on; a plain BARA: the last.
        assert_eq!(points(&[13, 12, 0]), [(0, Some(2))]);
        assert_eq!(points(&[13, 0, 13, 0]), [(2, Some(3))]);
        // Two words: a point each; the first's taker is the blank, so
        // its share goes to no glyph.
        assert_eq!(points(&[7, 1, 8]), [(0, None), (2, Some(2))]);
        // The line's last glyph is a point only as a KASHIDA or SEEN.
        assert_eq!(points(&[0, 9]), []);
        assert_eq!(points(&[0, 14]), [(1, Some(1))]);
        // A SEEN's marks left of it take its kashida.
        assert_eq!(kashida_points(&[9, 0, 0, 14], &[false, true, true, false]), [(3, Some(1))]);
    }

    #[test]
    fn justified_kashida_shares_among_as_many_points_as_fit() {
        let j = |kinds: &[u8], advances: &[i32], dx: i32, min: i32| justified_kashida(kinds, &[], &[], advances, dx, min);
        // Two words with a point each, 13 wider: one kashida of 7 fits,
        // the first point's; 14: both.
        assert_eq!(j(&[9, 12, 0, 1, 9, 12, 0], &[24, 7, 7, 8, 24, 7, 7], 13, 7), [24, 20, 7, 8, 24, 7, 7]);
        assert_eq!(j(&[9, 12, 0, 1, 9, 12, 0], &[24, 7, 7, 8, 24, 7, 7], 15, 7), [24, 15, 7, 8, 24, 14, 7]);
        // Under a kashida: the blank, as a line with no Arabic.
        assert_eq!(j(&[9, 12, 0, 1, 9, 12, 0], &[24, 7, 7, 8, 24, 7, 7], 6, 7), [24, 7, 7, 14, 24, 7, 7]);
        // No blank and under a kashida: every glyph, the last ones more.
        assert_eq!(j(&[9, 12, 0], &[24, 7, 7], 5, 7), [25, 9, 9]);
        // iMinKashida 0: no kashida; nothing takes the width.
        assert_eq!(j(&[9, 12, 0], &[24, 7, 7], 5, 0), [24, 7, 7]);
        assert!(justify_does_nothing(&[0, 0], &[], 5) && !justify_does_nothing(&[2, 0], &[], 5) && !justify_does_nothing(&[9, 12, 0], &[], 5) && justify_does_nothing(&[0, 0, 7], &[], 5));
    }

    #[test]
    fn kashida_fill_is_whole_kashidas_after_a_narrower_first() {
        assert_eq!(kashida_fill(6, 7), [] as [i32; 0]);
        assert_eq!(kashida_fill(7, 7), [7]);
        assert_eq!(kashida_fill(13, 7), [6, 7]);
        assert_eq!(kashida_fill(40, 7), [5, 7, 7, 7, 7, 7]);
        assert_eq!(kashida_fill(40, 0), [] as [i32; 0]);
        // Drawn (#931): the narrower one last but one.
        assert_eq!(kashida_fill_drawn(6, 7), [] as [i32; 0]);
        assert_eq!(kashida_fill_drawn(7, 7), [7]);
        assert_eq!(kashida_fill_drawn(13, 7), [6, 7]);
        assert_eq!(kashida_fill_drawn(15, 7), [7, 1, 7]);
        assert_eq!(kashida_fill_drawn(21, 7), [7, 7, 7]);
        assert_eq!(kashida_fill_drawn(40, 7), [7, 7, 7, 7, 5, 7]);
    }

    /// GCP_KASHIDA and SSA_FIT as Windows 10.0.26100 widened eight lines
    /// in DejaVu Sans and Tahoma by 1 to 120 (#833, #849; the file's
    /// head names the runs): the kashida glyphs before the takers, the
    /// carets with lpOrder as it was; under a kashida's width and with
    /// no kashida point, GCP_JUSTIFY's blanks; SSA_FIT's widths
    /// ScriptJustify's with the kashida's width.
    #[test]
    fn gcp_kashida_and_ssa_fit_are_windows_on_the_kept_lines() {
        let (mut with, mut without) = (0, 0);
        for line in include_str!("testdata/kashida833-windows.txt").lines().filter(|l| !l.starts_with('#')) {
            let field = |word: &str| numbers(line.split_once(word).unwrap().1);
            let kashida = field("; kashida ");
            let (classes, glyphs, dx, order, carets) = (field("; classes "), field("; glyphs "), field("; dx "), field("; order "), field("; carets "));
            let more = field("; +")[0];
            let kinds: Vec<u8> = classes.iter().map(|&c| c as u8).collect();
            let shaped = Line { glyphs: glyphs.iter().map(|&g| LinkedGlyph { font: 0, glyph: g as u16, visible: true }).collect(), advances: dx.clone(), kinds: kinds.clone(), ..Line::default() };
            let mut placement = Placement { order: order.iter().map(|&o| o as u32).collect(), dx: dx.clone(), carets, glyphs: glyphs.iter().map(|&g| g as u16).collect(), width: shaped.width(), ..Placement::default() };
            match shaped.kashida_stretch(&[], shaped.width() + more, kashida[1]) {
                Some(stretch) => {
                    insert_kashidas(&mut placement, &stretch, (kashida[0] as u16, kashida[1]));
                    assert_eq!(placement.glyphs.iter().map(|&g| i32::from(g)).collect::<Vec<_>>(), field("; gcp glyphs "), "{line}");
                    assert_eq!(placement.dx, field("; gcp dx "), "{line}");
                    assert_eq!(placement.carets, field("; gcp carets "), "{line}");
                    assert_eq!(placement.width, placement.dx.iter().sum::<i32>());
                    with += 1;
                }
                None => {
                    assert_eq!(justified(&kinds, &[], &dx, more), field("; gcp dx "), "{line}");
                    without += 1;
                }
            }
            assert_eq!(justified_kashida(&kinds, &[], &[], &dx, more, kashida[1]), field("; fit "), "{line}");
        }
        assert!(with > 200 && without > 100, "{with} {without}");
    }
}
