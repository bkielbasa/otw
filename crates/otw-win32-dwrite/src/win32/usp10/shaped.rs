//! Shaping and placing an item: its glyphs, clusters, advances and offsets.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Shaping and placing ──────────────────────────────────────────────────

/// What ScriptShape makes of a run: its glyphs (in visual order: a right
/// to left run's reversed), each character's cluster (`pwLogClust`) and
/// each glyph's SCRIPT_VISATTR.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shaped {
    pub glyphs: Vec<LinkedGlyph>,
    pub clusters: Vec<u16>,
    pub visattrs: Vec<u16>,
}

/// Simple shaping: a glyph per character (`glyph_of` its glyph, given
/// the character's first code unit and its code point, mirrored in a
/// right-to-left run); a combining mark a glyph of the cluster of the
/// character before it; a control character, tab or joiner the blank
/// glyph, of no width. With fNoGlyphIndex the glyphs are the code units.
pub fn shape(text: &[u16], analysis: Analysis, blank: u16, glyph_of: impl FnMut(usize, u32) -> LinkedGlyph) -> Shaped {
    finish(shape_logical(text, analysis, blank, glyph_of), analysis)
}

/// Simple shaping in logical order (`shape` before a right-to-left run
/// is turned round).
pub fn shape_logical(text: &[u16], analysis: Analysis, blank: u16, glyph_of: impl FnMut(usize, u32) -> LinkedGlyph) -> Logical {
    shape_logical_with(text, analysis, blank, None, glyph_of)
}

/// `shape_logical`; `compose`: a letter and its one combining mark are
/// the precomposed character's glyph when the letter's font (of
/// `fonts`, by its index) has one: `compose(font, character)` its glyph
/// there, 0 for none. Uniscribe's ScriptShape and string analysis do
/// (measured); DirectWrite's shaping, not measured, keeps the two.
pub fn shape_logical_with(text: &[u16], analysis: Analysis, blank: u16, compose: Option<&dyn Fn(usize, u32) -> u16>, glyph_of: impl FnMut(usize, u32) -> LinkedGlyph) -> Logical {
    shape_logical_how(text, analysis, blank, compose, false, glyph_of)
}

/// The dotted circle a mark with no letter is shaped on.
pub(super) const DOTTED_CIRCLE: u32 = 0x25CC;

/// Whether a character of a Hebrew item is one a point stands on: the
/// Hebrew letters, the Yiddish digraphs, the nun hafukha and the
/// presentation forms (measured: alef, U+05F0, U+05C6 and U+FB2A carry
/// a sheva; a space, a no-break space, a dotted circle, the maqaf, the
/// paseq, the sof pasuq and the geresh do not).
fn hebrew_letter(code: u32) -> bool {
    matches!(code, 0x05C6 | 0x05D0..=0x05EA | 0x05F0..=0x05F2 | 0xFB1D | 0xFB1F..=0xFB4F)
}

/// Whether a Hebrew point cannot stand on `base` (a letter) with the
/// points `before` it there, so that ScriptShape gives it a dotted
/// circle of its own (#948; Windows Server 2025 10.0.26100, run
/// 50498365137, uspprobe's `marks945` lines of bet with every two of 23
/// points and accents, kept as `usp10/testdata/hebrew948-windows.txt`,
/// DejaVu Sans and Liberation Sans): a shin or sin dot on any letter but
/// shin, and every point after one there; a hataf vowel with another
/// vowel (sheva, hiriq to qamats, qubuts, qamats qatan) and a vowel with
/// a hataf, either way round (sheva with hiriq is a pair); holam with
/// holam haser. The rest of the pairs are kept.
fn hebrew_point_is_invalid(base: u32, before: &[u32], code: u32) -> bool {
    let dot = |c: u32| matches!(c, 0x05C1 | 0x05C2);
    let vowel = |c: u32| matches!(c, 0x05B0..=0x05B8 | 0x05BB | 0x05C7);
    let hataf = |c: u32| matches!(c, 0x05B1..=0x05B3);
    let holam = |c: u32| matches!(c, 0x05B9 | 0x05BA);
    ((dot(code) || before.iter().any(|&c| dot(c))) && base != 0x05E9)
        || (vowel(code) && before.iter().any(|&c| vowel(c) && (hataf(c) || hataf(code))))
        || (holam(code) && before.iter().any(|&c| holam(c)))
}

/// Whether ScriptShape puts Hebrew point `later`, written after `earlier`
/// on the same letter, before it (#948, the `marks945` lines as for
/// `hebrew_point_is_invalid`; on a shin, `shin ...` lines): the shin and
/// sin dots go first, then dagesh and rafe, then holam and holam haser;
/// ole and the upper dot go after the vowels, meteg, dagesh, rafe and
/// holam, and after the accents below (etnahta, merkha, lower dot). The
/// other pairs keep their order (an accent below and a vowel either way
/// round, ole and the upper dot; the other accents were not measured).
fn hebrew_point_goes_before(earlier: u32, later: u32) -> bool {
    let rank = |c: u32| match c {
        0x05C1 | 0x05C2 => 0,
        0x05BC | 0x05BF => 1,
        0x05B9 | 0x05BA => 2,
        _ => 3,
    };
    let point = |c: u32| matches!(c, 0x0591 | 0x05A5 | 0x05B0..=0x05BD | 0x05BF | 0x05C5 | 0x05C7);
    rank(later) < 3 && rank(later) < rank(earlier) || (matches!(earlier, 0x05AB | 0x05C4) && point(later))
}

/// Whether ScriptShape puts dotted circles into a run of this script in
/// a font with these GSUB and GPOS tables (`shape_logical_how`). A
/// Hebrew run has them only in a font whose GSUB and GPOS both list the
/// `hebr` script; with either table or the script missing from it
/// Windows shapes a point with no letter on no circle (#949, Windows
/// Server 2025, run 50509428693, `r1002` lines: DejaVu Sans and
/// Liberation Sans with GSUB, GPOS, or the `hebr` script of either taken
/// out, a sheva alone one glyph). Tahoma, Arial and Segoe UI show none
/// for another reason: Uniscribe puts the circle in, and their own
/// GSUB's `ccmp` lookups take it out again (run 50510770440: Tahoma with
/// its ligatures that start with U+25CC taken out shapes a sheva on the
/// circle; DejaVu Sans with a ligature of the circle and each point into
/// the point alone added to its `hebr` `ccmp`, without) — which OTW's
/// GSUB does as it applies the font's lookups to the circle's glyph.
pub(super) fn shapes_circles(s: u16, gsub: Option<&[u8]>, gpos: Option<&[u8]>) -> bool {
    match s {
        script::HEBREW => [opentype::Layout::gsub(gsub), opentype::Layout::gpos(gpos)].iter().all(|t| t.scripts().contains(&shaping::script_tag(s))),
        _ => matches!(s, script::ARABIC | script::THAI),
    }
}

/// `shape_logical_with`; `circles`: a mark of an Arabic or Hebrew item
/// that has no letter to stand on is shaped on a dotted circle (U+25CC,
/// `glyph_of` its glyph, none when the font has none), which starts the
/// mark's cluster and has no justification class. Measured on Windows
/// (#913; Windows Server 2025 10.0.26100.34034, run 50482272516,
/// uspprobe's `circle9` lines, kept as
/// `usp10/testdata/circle913-windows.txt`; DejaVu Sans, Tahoma and
/// Liberation Sans):
/// - an Arabic mark with nothing but such marks before it in its item:
///   a fatha alone is [circle, fatha], shadda and fatha two circles and
///   two clusters, fatha and beh [circle, fatha] [beh]. After anything
///   else it is of that character's cluster and has no circle: a space,
///   a no-break space, a tatweel, a joiner, the Arabic comma;
/// - a Hebrew point not after a Hebrew letter (`hebrew_letter`; or a
///   point that stands on one, or a joiner after either): alone, after
///   other such points, after a space, after Hebrew punctuation, after
///   U+0301 and after a dotted circle of the text itself. That is
///   DejaVu Sans and Liberation Sans; in Tahoma the font's own GSUB
///   takes the circle out again, and a font without the `hebr` script in
///   its GSUB and GPOS has none (`shapes_circles`, #949);
/// - a mark of another script in such an item (U+0301 after a beh, a
///   fatha after an alef) has none.
pub fn shape_logical_how(text: &[u16], analysis: Analysis, blank: u16, compose: Option<&dyn Fn(usize, u32) -> u16>, circles: bool, mut glyph_of: impl FnMut(usize, u32) -> LinkedGlyph) -> Logical {
    let control = analysis.script() == script::CONTROL;
    // The glyphs in logical order, and the logical glyph each code unit's
    // cluster starts at.
    let mut glyphs: Vec<LinkedGlyph> = Vec::with_capacity(text.len());
    let mut attrs: Vec<u16> = Vec::with_capacity(text.len());
    let mut unit_of: Vec<usize> = Vec::with_capacity(text.len());
    let mut cluster_of = vec![0usize; text.len()];
    let blank_glyph = |glyph: u16| LinkedGlyph { font: 0, glyph, visible: false };
    if analysis.no_glyph_index() {
        for (i, &unit) in text.iter().enumerate() {
            cluster_of[i] = i;
            unit_of.push(i);
            // (A control item's characters are blanks on a bitmap face as
            // on a TrueType one: U+0001, U+0007, U+007F, class 4; #1474.)
            let justify = if unit == 0x20 || control { JUSTIFY_BLANK } else { JUSTIFY_CHARACTER };
            if is_joiner(unit) {
                // (No class, as with glyph indices below.)
                glyphs.push(blank_glyph(0x20));
                attrs.push(CLUSTER_START | ZERO_WIDTH);
            } else {
                glyphs.push(LinkedGlyph { font: 0, glyph: unit, visible: true });
                attrs.push(justify | CLUSTER_START);
            }
        }
    } else {
        // A letter with one combining mark whose precomposed character the
        // letter's font has is that one glyph (Windows, #829, run
        // 50312675457: "a" and U+0301 in DejaVu Sans, Tahoma, Verdana,
        // Carlito shape as a-acute's glyph, both characters its cluster;
        // "x" with one, and "e" with two, keep their mark glyphs). Arabic,
        // Hebrew and the other complex scripts compose in their fonts'
        // own tables instead.
        let compose = compose.filter(|_| !has_engine(analysis.script()));
        let points = analyzer::code_points(text);
        // An Arabic item's letters have the classes of their forms.
        let forms = (analysis.script() == script::ARABIC).then(|| {
            let options = shaping::Options::of(analysis);
            arabic::forms_linked(text, options.link_before, options.link_after)
        });
        // Whether the character before can carry a mark.
        let mut based = false;
        // The Hebrew letter the points are on, and its points so far.
        let (mut letter, mut on_letter) = (0u32, Vec::new());
        for (k, &(at, code, units)) in points.iter().enumerate() {
            let unit = text[at];
            let bare = circles
                && match analysis.script() {
                    script::ARABIC => !based && u16::try_from(code).is_ok_and(arabic_mark),
                    script::HEBREW => u16::try_from(code).is_ok_and(hebrew_mark) && (!based || hebrew_point_is_invalid(letter, &on_letter, code)),
                    // A Thai mark where the Thai engine finds it invalid
                    // (#950: mai han-akat alone, or before ko kai).
                    script::THAI => is_thai(code) && analyzer::is_mark(code) && thai_mark_is_invalid(&points[..k], code),
                    _ => false,
                };
            let circle = if bare { Some(glyph_of(at, DOTTED_CIRCLE)).filter(|g| g.glyph != 0) } else { None };
            based = match analysis.script() {
                script::HEBREW => hebrew_letter(code) || (based && circle.is_none() && (u16::try_from(code).is_ok_and(|u| hebrew_mark(u) || is_joiner(u)))),
                _ => circle.is_none(),
            };
            if hebrew_letter(code) {
                (letter, on_letter) = (code, Vec::new());
            } else if based && u16::try_from(code).is_ok_and(hebrew_mark) {
                on_letter.push(code);
            }
            if let Some(circle) = circle {
                // The circle starts the mark's cluster.
                for c in cluster_of.iter_mut().skip(at).take(units) {
                    *c = glyphs.len();
                }
                unit_of.extend([at, at]);
                glyphs.extend([circle, glyph_of(at, code)]);
                attrs.extend([CLUSTER_START, DIACRITIC]);
                continue;
            }
            // (A space inside a Hebrew item is a character like its
            // letters to Windows' justification: uJustification 2, where
            // a Latin item's is 4; run 50315332375.)
            // A zero-width joiner, non-joiner or space has no class
            // (SCRIPT_JUSTIFY_NONE) in a Latin, Cyrillic, Greek, digit,
            // punctuation or ideograph item as in an Arabic one, and
            // every glyph of a control item — a bidi mark or control, a
            // tab, a line or paragraph end, a control character with a
            // glyph or without — is a blank (SCRIPT_JUSTIFY_BLANK).
            // Windows, #929, run 50481723269, uspprobe's `zero60` lines
            // (DejaVu Sans, Tahoma and Segoe UI alike): "a" ZWJ "b" is
            // classes 2 0 2, the joiner fZeroWidth and a cluster of its
            // own; LRM alone 4 with fZeroWidth; U+0001 4 with the
            // missing glyph's width. (A Hebrew item's zero-width space
            // is a character; what its joiners are depends on the font.)
            let justify = match &forms {
                Some(forms) if arabic::classed(code) => u16::from(arabic::justification(code, forms[at])),
                _ if control => JUSTIFY_BLANK,
                _ if is_joiner(unit) && !(unit == ZWSP && analysis.script() == script::HEBREW) => 0,
                // (and so are the other spaces and the line separator:
                // U+2003, U+2009 and U+2028 between Latin letters are
                // class 4, #944's `zero60` lines.)
                _ if matches!(code, 0x20 | 0x2000..=0x200A | 0x2028) && analysis.script() != script::HEBREW => JUSTIFY_BLANK,
                _ => JUSTIFY_CHARACTER,
            };
            if let Some(compose) = compose.filter(|_| k > 0 && analyzer::is_mark(code) && !points.get(k + 1).is_some_and(|p| analyzer::is_mark(p.1))) {
                let (before_at, before, _) = points[k - 1];
                let composed = u16::try_from(before).ok().zip(u16::try_from(code).ok()).and_then(|(b, m)| crate::win32::unicode::compose(b, m));
                let base = cluster_of[before_at];
                if let (Some(composed), true) = (composed, !analyzer::is_mark(before) && base + 1 == glyphs.len() && attrs[base] & (CLUSTER_START | ZERO_WIDTH) == CLUSTER_START) {
                    let glyph = compose(glyphs[base].font, u32::from(composed));
                    if glyph != 0 && glyphs[base].visible {
                        glyphs[base].glyph = glyph;
                        for c in cluster_of.iter_mut().skip(at).take(units) {
                            *c = base;
                        }
                        continue;
                    }
                }
            }
            // (U+061C, the Arabic letter mark, is in the Arabic item it
            // stands in, and like the other bidi marks the blank glyph
            // of no width there: #816, measured on Windows.)
            // (U+007F in a control item is the font's missing glyph at
            // its width, as U+0001 is: #929, `zero60`.)
            let hebrew = analysis.script() == script::HEBREW;
            // (#944: a Hebrew item's zero-width space is a character of
            // the font, its own glyph, class 2 and no fZeroWidth, as the
            // word joiner is; DejaVu Sans: 2798.)
            let font_zwsp = hebrew && unit == ZWSP && glyph_of(at, code).glyph != 0;
            let zero = (is_joiner(unit) && !font_zwsp) || code == 0x061C || (control && (matches!(code, 0x09 | 0x0A | 0x0D) || (code >= 0x1C && code != 0x7F))) || unit == 0x09;
            // A mark of another script in an Arabic or Hebrew item is a
            // cluster of its own, a character (#947: beh, U+0301 and a
            // Hebrew item's alef, fatha are two clusters; the mark's
            // glyph is fDiacritic and fZeroWidth by its GDEF class, as in
            // DejaVu Sans, or neither, as in Liberation Sans).
            let own_marks = matches!(analysis.script(), script::ARABIC | script::HEBREW);
            let foreign = own_marks
                && analyzer::is_mark(code)
                && !matches!(code, 0x034F | 0x180B..=0x180D | 0xFE00..=0xFE0F | 0xE0100..=0xE01EF)
                && u16::try_from(code).map_or(true, |u| !(if hebrew { hebrew_mark(u) } else { arabic_mark(u) }));
            // (An item of variation selectors alone is a cluster each,
            // a character: two in DejaVu Sans are glyphs 5207 5208,
            // classes 2 2, #950's `vs945` lines.)
            let selectors = analysis.script() == script::VARIATION_SELECTOR;
            // (So is the grapheme joiner in an Arabic item: beh, U+034F,
            // beh in DejaVu Sans is glyphs 5258 1366 from the right,
            // clusters 1 1 0; #979, run 50481723269, `zero60` lines.)
            let arabic_cgj = unit == 0x034F && analysis.script() == script::ARABIC;
            // (A control item's selector, after an embedding code, is a
            // blank of its own as the code is: RLE, U+FE00 is glyphs 3 3,
            // each a cluster, fZeroWidth; #988, `vs945`.)
            if ((0xFE00..=0xFE0F).contains(&unit) || arabic_cgj) && !glyphs.is_empty() && !selectors && !control {
                // A variation selector the font has no sequence for is
                // no glyph, of the cluster before it ("a" U+FE0F "b" in
                // DejaVu Sans: glyphs 68 69, clusters 0 0 1; `zero60`;
                // after an alef, a beh, ko kai alike: #950, `vs945`).
                cluster_of[at] = cluster_of[at.saturating_sub(1)];
                continue;
            }
            unit_of.push(at);
            let thai = analysis.script() == script::THAI;
            if !glyphs.is_empty() && ((hebrew && matches!(unit, ZWJ | ZWNJ)) || (thai && unit == ZWJ) || (unit == 0x034F && !own_marks)) {
                // A Hebrew item's joiner, and U+034F (the grapheme
                // joiner) in an item of a script that composes no
                // marks of its own, is of the cluster of the character
                // before it: the blank glyph, no class, fZeroWidth (#944:
                // alef, ZWJ, bet in DejaVu Sans is classes 2 0zn 0,
                // clusters 2 2 0; "a", U+034F `2 0zn`; a Thai item's
                // zero-width joiner the same, #950).
                let owner = cluster_of[at.saturating_sub(1)];
                for c in cluster_of.iter_mut().skip(at).take(units) {
                    *c = owner;
                }
                glyphs.push(blank_glyph(blank));
                attrs.push(ZERO_WIDTH);
                continue;
            }
            if zero {
                cluster_of[at] = glyphs.len();
                glyphs.push(blank_glyph(blank));
                attrs.push(justify | CLUSTER_START | ZERO_WIDTH);
            } else if analyzer::is_mark(code) && !glyphs.is_empty() && !foreign && !selectors {
                // In the cluster of the character before it.
                let owner = cluster_of[at.saturating_sub(1)];
                for c in cluster_of.iter_mut().skip(at).take(units) {
                    *c = owner;
                }
                glyphs.push(glyph_of(at, code));
                attrs.push(DIACRITIC);
                continue;
            } else {
                let code = if analysis.mirrors() { analyzer::mirrored(code) } else { code };
                cluster_of[at] = glyphs.len();
                glyphs.push(glyph_of(at, code));
                attrs.push(justify | CLUSTER_START);
            }
            for c in cluster_of.iter_mut().skip(at + 1).take(units - 1) {
                *c = glyphs.len() - 1;
            }
        }
    }
    // A letter's Hebrew points in the order ScriptShape puts them, which
    // the font's tables then see (#948: bet, sheva, dagesh in Liberation
    // Sans is the bet-dagesh ligature and the sheva).
    if circles && analysis.script() == script::HEBREW {
        for g in 1..glyphs.len() {
            let mut at = g;
            let movable = |unit_of: &[usize], g: usize| attrs[g] == DIACRITIC && hebrew_mark(text[unit_of[g]]);
            while at > 0
                && movable(&unit_of, at)
                && movable(&unit_of, at - 1)
                && cluster_of[unit_of[at]] == cluster_of[unit_of[at - 1]]
                && hebrew_point_goes_before(u32::from(text[unit_of[at - 1]]), u32::from(text[unit_of[at]]))
            {
                glyphs.swap(at - 1, at);
                unit_of.swap(at - 1, at);
                at -= 1;
            }
        }
    }
    Logical { glyphs, attrs, unit_of, cluster_of }
}

/// A run's glyphs in the order Uniscribe gives them: a right-to-left
/// run's from its right, a cluster naming its rightmost glyph (its first
/// character's).
pub fn finish(run: Logical, analysis: Analysis) -> Shaped {
    let Logical { mut glyphs, mut attrs, cluster_of, .. } = run;
    let m = glyphs.len();
    // (After GSUB, which keeps a cluster start's class.)
    // A Hebrew letter whose cluster has more glyphs (a point, a joiner)
    // has no class: alef, qamats, bet is classes 0 0dzn 2 in logical
    // order (#944, run 50481723269, `zero60` lines).
    if analysis.script() == script::HEBREW && !analysis.no_glyph_index() {
        for g in 0..attrs.len().saturating_sub(1) {
            if attrs[g] & CLUSTER_START != 0 && attrs[g] & 0xF == JUSTIFY_CHARACTER && attrs[g + 1] & CLUSTER_START == 0 {
                attrs[g] &= !0xF;
            }
        }
    }
    // A Thai cluster's last glyph is a character (class 2) when another
    // cluster follows it, every other glyph has no class: ko kai, ZWSP,
    // kho khai is classes 2 2 0, ko kai, ZWJ, kho khai 0 2 0, mai
    // han-akat alone on its circle and then ko kai 0 2 0 (#950, runs
    // 50481723269 and 50482272516, DejaVu Sans).
    if analysis.script() == script::THAI && !analysis.no_glyph_index() {
        for g in 0..attrs.len() {
            let last = attrs.get(g + 1).is_none_or(|&a| a & CLUSTER_START != 0);
            attrs[g] = (attrs[g] & !0xF) | if last && g + 1 < attrs.len() { JUSTIFY_CHARACTER } else { 0 };
        }
    }
    if analysis.script() == script::ARABIC && !analysis.rtl() {
        // An Arabic item that reads left to right has its glyphs from
        // the right all the same, with fLogicalOrder too, its clusters
        // counted from the left (#947: the Arabic comma and a fatha at
        // paragraph level 0 are glyphs fatha, comma, clusters 0 0).
        glyphs.reverse();
        attrs.reverse();
        return Shaped { glyphs, clusters: cluster_of.iter().map(|&c| c as u16).collect(), visattrs: attrs };
    }
    if !analysis.reversed() {
        return Shaped { glyphs, clusters: cluster_of.iter().map(|&c| c as u16).collect(), visattrs: attrs };
    }
    glyphs.reverse();
    attrs.reverse();
    let clusters = cluster_of.iter().map(|&c| (m - 1 - c.min(m.saturating_sub(1))) as u16).collect();
    Shaped { glyphs, clusters, visattrs: attrs }
}
