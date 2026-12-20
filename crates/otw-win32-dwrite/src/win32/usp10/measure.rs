//! A shaped item measured: clusters, logical widths, caret positions and hits, ScriptBreak, ScriptJustify and tab stops.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The glyphs of each cluster, by the characters' clusters
/// (`pwLogClust`): for each character, the range of glyphs of its
/// cluster, and the clusters as (first character, characters, glyphs).
pub(super) fn clusters(clusters: &[u16], glyph_count: usize, reversed: bool) -> Vec<(usize, usize, core::ops::Range<usize>)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < clusters.len() {
        let c = clusters[i];
        let start = i;
        while i < clusters.len() && clusters[i] == c {
            i += 1;
        }
        let c = usize::from(c).min(glyph_count.saturating_sub(1));
        let glyphs = if !reversed {
            let end = clusters.get(i).map_or(glyph_count, |&n| usize::from(n)).max(c + 1).min(glyph_count);
            c..end
        } else {
            let low = clusters.get(i).map_or(0, |&n| usize::from(n) + 1).min(c);
            low..c + 1
        };
        out.push((start, i - start, glyphs));
    }
    out
}

/// ScriptGetLogicalWidths: each character's width, its cluster's
/// advances shared among its characters: character k of n in a cluster
/// W wide ends at floor((k + 1) W / n) from the cluster's first
/// character, in logical order whatever the direction. Measured on
/// Windows (#850, run 50334625634, DejaVu Sans): lam fatha alef (one
/// ligature and its mark, 14) is 4 5 5, shin dagesh qamats (16) 5 5 6,
/// beh fatha (7) 3 4, the ffi of "office" (23) 7 8 8.
pub fn logical_widths(cluster_of: &[u16], advances: &[i32], reversed: bool) -> Vec<i32> {
    let mut widths = vec![0; cluster_of.len()];
    for (start, count, glyphs) in clusters(cluster_of, advances.len(), reversed) {
        let total: i32 = advances.get(glyphs).map_or(0, |a| a.iter().sum());
        let n = count as i32;
        for (k, w) in widths[start..start + count].iter_mut().enumerate() {
            let k = k as i32;
            *w = (k + 1) * total / n - k * total / n;
        }
    }
    widths
}

/// Characters a caret stops around: `count` characters from `start`,
/// `at` from the run's first character's leading edge (a right-to-left
/// run's right end), `width` wide. A cluster shared among its characters
/// is a unit for each: `index` of the `of` characters of the cluster at
/// `span_at`, `span` wide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaretUnit {
    pub start: usize,
    pub count: usize,
    pub at: i32,
    pub width: i32,
    pub index: i32,
    pub of: i32,
    pub span_at: i32,
    pub span: i32,
}

impl CaretUnit {
    /// A unit that is no part of a shared cluster.
    pub fn alone(start: usize, count: usize, at: i32, width: i32) -> CaretUnit {
        CaretUnit { start, count, at, width, index: 0, of: 1, span_at: at, span: width }
    }
}

/// Where ScriptCPtoX and ScriptXtoCP have a run's characters, as
/// measured on Windows (#850, run 50334625634, DejaVu Sans and Tahoma;
/// ScriptStringCPtoX and ScriptStringXtoCP answer the same):
/// - a cluster of several characters whose `whole` is false is shared
///   among them, the edges at floor(k W / n) from the cluster's *left*:
///   beh fatha (7 wide, right to left) is beh 4 and fatha 3, beh fatha
///   shadda 3 2 2, lam fatha alef (14) 5 5 4, the ffi of "office" (23,
///   left to right) 7 8 8. (The logical widths of the same clusters are
///   counted from the first character instead: `logical_widths`.)
/// - a cluster that is `whole` is one unit: each of its characters has
///   the cluster's edges (shin dagesh lamed: shin 28..12 and dagesh
///   28..12; "x acute": 0..15 both), and ScriptXtoCP's trailing edge of
///   it is its character count (`whole_cluster`).
pub fn caret_units(cluster_of: &[u16], advances: &[i32], reversed: bool, whole: impl Fn(usize, usize, core::ops::Range<usize>) -> bool) -> Vec<CaretUnit> {
    let mut units = Vec::with_capacity(cluster_of.len());
    let mut at = 0;
    for (start, count, glyphs) in clusters(cluster_of, advances.len(), reversed) {
        let total: i32 = advances.get(glyphs.clone()).map_or(0, |a| a.iter().sum());
        if count == 1 || whole(start, count, glyphs) {
            units.push(CaretUnit::alone(start, count, at, total));
        } else {
            let n = count as i32;
            for k in 0..n {
                // From the cluster's left: a right-to-left cluster's
                // first character is its rightmost.
                let (from, to) = if reversed { (total - (n - k) * total / n, total - (n - k - 1) * total / n) } else { (k * total / n, (k + 1) * total / n) };
                units.push(CaretUnit { start: start + k as usize, count: 1, at: at + from, width: to - from, index: k, of: n, span_at: at, span: total });
            }
        }
        at += total;
    }
    units
}

/// Whether ScriptXtoCP has a right-to-left run's leftmost pixel (x 0)
/// in its last character (`x_to_cp`): the scripts with fNeedsCaretInfo
/// (Hebrew; Arabic has it past the end).
pub fn far_edge_inside(script: u16) -> bool {
    script_info(script).props[3] != 0
}

/// Whether a caret cannot go inside a cluster of `script` (`mark`:
/// one of its characters after the first is a combining mark, or one
/// of its glyphs a diacritic): the scripts whose SCRIPT_PROPERTIES have
/// fNeedsCaretInfo (Hebrew, Thai, the Indic ones), and a letter with
/// its combining marks in a script that is not complex (Latin "x
/// acute"). Arabic's clusters are shared among their characters, marks
/// and all (measured, `caret_units`).
pub fn whole_cluster(script: u16, mark: bool) -> bool {
    let info = script_info(script);
    info.props[3] != 0 || (mark && info.props[1] == 0)
}

/// ScriptCPtoX: the leading (or with `trailing` the trailing) edge of
/// character `cp`, from the run's left.
pub fn cp_to_x(cp: i32, trailing: bool, units: &[CaretUnit], reversed: bool) -> i32 {
    let total: i32 = units.iter().map(|u| u.width).sum();
    let chars: usize = units.iter().map(|u| u.count).sum();
    let from_start = if cp < 0 {
        0
    } else if cp as usize >= chars {
        total
    } else {
        units.iter().find(|u| (u.start..u.start + u.count).contains(&(cp as usize))).map_or(total, |u| if trailing { u.at + u.width } else { u.at })
    };
    if reversed {
        total - from_start
    } else {
        from_start
    }
}

/// ScriptXtoCP: the character at `x` and whether `x` is nearer its
/// trailing edge (then how many characters the caret passes: 1, or a
/// whole cluster's count) than its leading one (0); before the run's
/// start -1 and trailing, at or past its end the character count and
/// leading. Measured on Windows (#850, run 50334625634): a left-to-right
/// character has the pixels from its left edge to before its right one
/// ("office": o, 14 wide, is 0/0 at 0..6 and 0/1 at 7..13); a
/// right-to-left one those after its right edge's pixel down to its left
/// edge's (salam, 49 wide: x 0 is past the end, 4/0; meem is 3/1 at
/// 1..7 and 3/0 at 8..15; seen 0/1 at 30..39, 0/0 at 40..49). Inside a
/// shared cluster the character is not the one whose (whole-pixel) edges
/// ScriptCPtoX gives but the exact n-th part of the cluster `x` is in,
/// trailing from that part's middle on: in "office" the ffi ligature
/// (23 wide at 14, f f i at 14, 21 and 29) answers the first f up to
/// x 21 (1/0 at 14..17, 1/1 at 18..21), and lam fatha alef (14) from its
/// right lam 0/0 at 0..2 and 0/1 at 3..4, the fatha 1/0 at 5..6 and 1/1
/// at 7..9, alef 2/0 at 10..11 and 2/1 at 12..13.
///
/// `inclusive` (`far_edge_inside`): a right-to-left run of a script whose
/// carets go by clusters has x 0 in its last character, not past its end
/// (Hebrew "shin dagesh lamed", 28 wide: lamed, 12 wide, is 2/1 at 0..6
/// and 2/0 at 7..12, and only x -1 is 3/0).
pub fn x_to_cp(x: i32, units: &[CaretUnit], reversed: bool, inclusive: bool) -> (i32, i32) {
    let total: i32 = units.iter().map(|u| u.width).sum();
    let chars: i32 = units.iter().map(|u| u.count as i32).sum();
    let from_start = if reversed { total - x } else { x };
    if from_start < 0 {
        return (-1, 1);
    }
    for (i, u) in units.iter().enumerate().filter(|(_, u)| u.index == 0) {
        if from_start < u.span_at + u.span || (reversed && inclusive && from_start == total && u.span_at + u.span == total && u.span > 0) {
            let (inside, n) = ((from_start - u.span_at).max(0), u.of.max(1));
            let k = (inside * n / u.span.max(1)).min(n - 1);
            let trailing = 2 * n * inside >= (2 * k + 1) * u.span;
            let unit = units.get(i + k as usize).unwrap_or(u);
            return (unit.start as i32, if trailing { unit.count as i32 } else { 0 });
        }
    }
    (chars, 0)
}

/// ScriptBreak: each code unit's SCRIPT_LOGATTR (Unicode's line breaking,
/// `analyzer::line_breakpoints`): fSoftBreak and fWordStop where a line
/// may break before it, fWhiteSpace, fCharStop where a cursor may stop
/// (not inside a surrogate pair, not before a combining mark).
pub fn script_break(text: &[u16]) -> Vec<u8> {
    let points = analyzer::line_breakpoints(text, true, true);
    let mut out = vec![0u8; text.len()];
    for (at, code, units) in analyzer::code_points(text) {
        let before = points[at] & 3;
        let mut attr = 0;
        if at > 0 && matches!(before, analyzer::CAN_BREAK | analyzer::MUST_BREAK) {
            attr |= LA_SOFT_BREAK | LA_WORD_STOP;
        }
        if points[at] & 0x10 != 0 || code == u32::from(ZWSP) {
            attr |= LA_WHITE_SPACE;
        }
        if !analyzer::is_mark(code) || at == 0 {
            attr |= LA_CHAR_STOP;
        }
        out[at] = attr;
        if units == 2 {
            out[at + 1] = attr & LA_WHITE_SPACE;
        }
    }
    out
}

const LA_INVALID: u8 = 16;

/// Viramas (and Khmer's coeng, Myanmar's asat-virama, Sinhala's al-lakuna):
/// the consonant after one is in its cluster.
fn is_virama(code: u32) -> bool {
    matches!(code, 0x094D | 0x09CD | 0x0A4D | 0x0ACD | 0x0B4D | 0x0BCD | 0x0C4D | 0x0CCD | 0x0D4D | 0x0DCA | 0x0E3A | 0x0F84 | 0x1039 | 0x17D2 | 0xA8C4)
}

pub(super) fn is_thai(code: u32) -> bool {
    (0x0E00..=0x0EFF).contains(&code)
}

/// Thai's and Lao's marks that sit right above the consonant: the vowel
/// signs above (mai han akat, sara i to sara uee), maitaikhu and
/// nikhahit. A consonant takes one of them.
fn is_thai_above(code: u32) -> bool {
    matches!(code, 0x0E31 | 0x0E34..=0x0E37 | 0x0E47 | 0x0E4D | 0x0EB1 | 0x0EB4..=0x0EB7 | 0x0EBB | 0x0ECD)
}

/// Whether Windows' Thai engine marks the mark `code`, after the
/// characters `before`, fInvalid. Measured on Windows 10.0.26100 (#829,
/// runs 50312675457 and 50315332375, ScriptBreak by a Thai item's
/// analysis):
/// - at the start of the text it is (sara i alone: 1);
/// - after a leading vowel it is (sara e, sara i: 0 1);
/// - a second mark right above the consonant is (ko kai, sara i, sara i;
///   mai han akat, sara i; sara i, nikhahit; maitaikhu, sara i; sara i,
///   mai ek, sara i: the last one each time), while a vowel below with
///   one above, two tone marks, thanthakhat and a tone, or a tone and
///   then the vowel are not;
/// - after a space, a digit, a full stop or a Latin letter it is not.
pub(super) fn thai_mark_is_invalid(before: &[(usize, u32, usize)], code: u32) -> bool {
    let marks = before.iter().rev().take_while(|p| analyzer::is_mark(p.1)).count();
    let Some(base) = before.len().checked_sub(marks + 1).map(|b| before[b].1) else { return true };
    if matches!(base, 0x0E40..=0x0E44 | 0x0EC0..=0x0EC4) {
        return true;
    }
    is_thai_above(code) && before[before.len() - marks..].iter().any(|p| is_thai_above(p.1))
}

/// ScriptBreak with its SCRIPT_ANALYSIS (#799): `script_break`, then
/// the item's script's own rules. A script that needs caret information
/// (SCRIPT_PROPERTIES::fNeedsCaretInfo: Thai, the Indic scripts...)
/// stops the caret at its clusters alone, a consonant joined by a virama
/// to the one before not a stop; one whose engine finds invalid
/// sequences (fInvalidLogAttr) marks fInvalid on a combining mark with
/// no letter to sit on (at the item's start, after a space or a
/// non-letter).
pub fn script_break_for(text: &[u16], analysis: Analysis) -> Vec<u8> {
    let mut out = script_break(text);
    let info = script_info(analysis.script());
    let (caret, invalid) = (info.props[3] != 0, info.props[9] != 0);
    if !caret && !invalid {
        return out;
    }
    let points = analyzer::code_points(text);
    for (k, &(at, code, _)) in points.iter().enumerate() {
        let before = k.checked_sub(1).map(|p| points[p].1);
        if caret && before.is_some_and(is_virama) && char::from_u32(code).is_some_and(char::is_alphabetic) {
            out[at] &= !LA_CHAR_STOP;
        }
        if invalid && analyzer::is_mark(code) {
            let bad = if is_thai(code) {
                thai_mark_is_invalid(&points[..k], code)
            } else {
                !before.is_some_and(|b| analyzer::is_mark(b) || (char::from_u32(b).is_some_and(char::is_alphabetic) && !analyzer::is_whitespace(b)))
            };
            if bad {
                out[at] |= LA_INVALID;
                if is_thai(code) {
                    out[at] |= LA_CHAR_STOP;
                }
            }
        }
    }
    out
}

/// ScriptJustify, and SSA_FIT over a whole string: glyphs from left to
/// right with their SCRIPT_VISATTRs and advances, `dx` more or less
/// width, a kashida at least `min_kashida` wide, shared as Windows
/// shares it (`lpk::justified_kashida`, measured: more to the kashida
/// points of Arabic words, else to the blanks but one that ends the
/// glyphs, else to every glyph but the last; less from every glyph;
/// what is left over to the last takers).
pub fn justify(visattrs: &[u16], advances: &[i32], dx: i32, min_kashida: i32) -> Vec<i32> {
    let kinds: Vec<u8> = visattrs.iter().map(|&a| (a & 0xF) as u8).collect();
    let zero: Vec<bool> = visattrs.iter().map(|&a| a & ZERO_WIDTH != 0).collect();
    let diacritics: Vec<bool> = visattrs.iter().map(|&a| a & DIACRITIC != 0).collect();
    crate::win32::lpk::justified_kashida(&kinds, &zero, &diacritics, advances, dx, min_kashida)
}

/// Whether ScriptJustify answers S_FALSE and leaves the advances as they
/// were (`lpk::justify_does_nothing`: nothing takes the width; a
/// zero-width character does, #929).
/// (Windows, #865: run 50362900312, uspprobe's `sj` lines; run
/// 50375119556, the USP guest's made-up lines: "0 4" 147 wider and
/// "0 2 2 4 ..." 24 narrower are S_FALSE, one glyph alone S_OK.)
pub fn justify_does_nothing(visattrs: &[u16], dx: i32) -> bool {
    let kinds: Vec<u8> = visattrs.iter().map(|&a| (a & 0xF) as u8).collect();
    let diacritics: Vec<bool> = visattrs.iter().map(|&a| a & DIACRITIC != 0).collect();
    crate::win32::lpk::justify_does_nothing(&kinds, &diacritics, dx)
}

/// The width a tab takes at `x` (SSA_TAB, SCRIPT_TABDEF): to the next of
/// the tab stops (`stops`, in average character widths, or quarters of
/// `scale` when it is not 0) after the origin, or every 8 average
/// characters (one stop alone: every that many).
pub fn tab_width(stops: &[i32], scale: i32, origin: i32, average: i32, x: i32) -> i32 {
    let unit = |v: i32| if scale != 0 { v * scale / 4 } else { v * average };
    let origin = if origin != 0 { unit(origin) } else { 0 };
    let (every, stops) = match stops {
        [one] => (unit(*one), &[][..]),
        _ => (if scale != 0 { 32 * scale / 4 } else { 8 * average }, stops),
    };
    for &stop in stops {
        let at = origin + unit(stop.abs());
        if at > x {
            return at - x;
        }
    }
    if every <= 0 {
        return 0;
    }
    ((x - origin).div_euclid(every) + 1) * every - (x - origin)
}
