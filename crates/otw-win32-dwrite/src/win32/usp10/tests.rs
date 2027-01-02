//! Uniscribe's behaviours, as the USP10 guest (scripts/guests/usp10.c)
//! saw them in the headless runner, pinned without a program: the
//! items, shapes, positions and breaks of the pure functions, and the
//! calls on a memory DC whose widths and pixels must be GDI's own.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::script::*;
use super::*;
use crate::win32::nt6::testing::Sparse;

fn w(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn items_of(text: &str) -> Vec<(usize, u16, bool, u8)> {
    itemize(&w(text), false).into_iter().map(|it| (it.pos, it.analysis.script(), it.analysis.rtl(), it.analysis.level())).collect()
}

#[test]
fn characters_have_wines_scripts() {
    let one = |c: &str| char_script(&w(c), 0);
    assert_eq!(one("a"), (LATIN, 1));
    assert_eq!(one("ż"), (LATIN, 1));
    assert_eq!(one("1"), (NUMERIC, 1));
    assert_eq!(one("²"), (NUMERIC2, 1));
    assert_eq!(one(","), (PUNCTUATION2, 1));
    assert_eq!(one("."), (PUNCTUATION, 1));
    // (Windows puts the Latin-1 symbols in the Latin letters' item,
    // #1002.)
    assert_eq!(one("«"), (LATIN, 1));
    assert_eq!(one(" "), (CR, 1));
    assert_eq!(one("\t"), (CONTROL, 1));
    assert_eq!(one("Ж"), (CYRILLIC, 1));
    assert_eq!(one("α"), (GREEK, 1));
    assert_eq!(one("漢"), (CJK_HAN, 1));
    assert_eq!(one("の"), (KANA, 1));
    assert_eq!(one("한"), (HANGUL, 1));
    assert_eq!(one("א"), (HEBREW, 1));
    assert_eq!(one("ب"), (ARABIC, 1));
    assert_eq!(one("😀"), (SURROGATES, 2));
}

#[test]
fn polish_is_one_latin_item() {
    assert_eq!(items_of("Zażółć gęślą jaźń"), [(0, LATIN, false, 0)]);
}

#[test]
fn mixed_scripts_are_items_of_their_own_with_spaces_kept_before() {
    // "Żółw " | "漢字 " | "😀": the guest's line.
    assert_eq!(items_of("Żółw 漢字 😀"), [(0, LATIN, false, 0), (5, CJK_HAN, false, 0), (8, SURROGATES, false, 0)]);
    assert_eq!(items_of("日本語のテキスト"), [(0, CJK_HAN, false, 0), (3, KANA, false, 0)]);
}

#[test]
fn latin_punctuation_digits_and_controls_are_items() {
    assert_eq!(items_of("Hello, world!"), [(0, LATIN, false, 0), (5, PUNCTUATION2, false, 0), (7, LATIN, false, 0), (12, PUNCTUATION, false, 0)]);
    assert_eq!(items_of("a\tb"), [(0, LATIN, false, 0), (1, CONTROL, false, 0), (2, LATIN, false, 0)]);
    assert_eq!(items_of("ab12"), [(0, LATIN, false, 0), (2, NUMERIC, false, 0)]);
    // Leading spaces take what follows them.
    assert_eq!(items_of("  ab"), [(0, LATIN, false, 0)]);
}

/// #945 (Windows, run 50481723269, `zero60` lines): the paragraph
/// separator is an item of the control script, at the paragraph's level
/// (fRTL in a right-to-left one); the line separator is a Latin letter.
#[test]
fn the_paragraph_separator_is_a_control_item_at_the_paragraphs_level() {
    for level in [0u8, 1] {
        let got: Vec<(usize, u16, bool)> = itemize_with(&w("a\u{2029}b"), &Controls::at_level(level)).into_iter().map(|it| (it.pos, it.analysis.script(), it.analysis.rtl())).collect();
        assert_eq!(got, [(0, LATIN, false), (1, CONTROL, level == 1), (2, LATIN, false)], "level {level}");
        let got: Vec<(usize, u16)> = itemize_with(&w("a\u{2028}b"), &Controls::at_level(level)).into_iter().map(|it| (it.pos, it.analysis.script())).collect();
        assert_eq!(got, [(0, LATIN)], "level {level}");
    }
}

/// #948 (Windows, run 50498365137, `marks945` lines): a letter's Hebrew
/// points in ScriptShape's order, and the pairs that put the second on
/// a dotted circle; each character its own code as its glyph.
#[test]
fn hebrew_points_are_ordered_and_checked_as_on_windows() {
    let shaped = |text: &str| -> (Vec<u16>, Vec<u16>) {
        let units = w(text);
        let logical = shape_logical_how(&units, Analysis::new(HEBREW, true, 1), 3, None, true, |_, code| LinkedGlyph { font: 0, glyph: code as u16, visible: true });
        let clusters = logical.cluster_of.iter().map(|&c| c as u16).collect();
        (logical.glyphs.iter().map(|g| g.glyph).collect(), clusters)
    };
    // Alef, sheva, dagesh: the dagesh first; holam after dagesh, before
    // a vowel; ole after the vowel; etnahta and sheva kept.
    assert_eq!(shaped("\u{5d0}\u{5b0}\u{5bc}").0, [0x5D0, 0x5BC, 0x5B0]);
    assert_eq!(shaped("\u{5d1}\u{5b8}\u{5b9}\u{5bc}").0, [0x5D1, 0x5BC, 0x5B9, 0x5B8]);
    assert_eq!(shaped("\u{5d1}\u{5ab}\u{5b0}").0, [0x5D1, 0x5B0, 0x5AB]);
    assert_eq!(shaped("\u{5d1}\u{591}\u{5b0}").0, [0x5D1, 0x591, 0x5B0]);
    // On a shin its dot goes first, whatever the order.
    assert_eq!(shaped("\u{5e9}\u{5b8}\u{5bc}\u{5c1}").0, [0x5E9, 0x5C1, 0x5BC, 0x5B8]);
    // A hataf after a vowel and a shin dot on a bet are on circles, and
    // so is every point after that dot; sheva with hiriq is a pair.
    assert_eq!(shaped("\u{5d1}\u{5b4}\u{5b1}"), (vec![0x5D1, 0x5B4, 0x25CC, 0x5B1], vec![0, 0, 2]));
    assert_eq!(shaped("\u{5d1}\u{5c1}\u{5bc}"), (vec![0x5D1, 0x25CC, 0x5C1, 0x25CC, 0x5BC], vec![0, 1, 3]));
    assert_eq!(shaped("\u{5d1}\u{5b0}\u{5b4}").0, [0x5D1, 0x5B0, 0x5B4]);
    assert_eq!(shaped("\u{5d1}\u{5b9}\u{5ba}").0, [0x5D1, 0x5B9, 0x25CC, 0x5BA]);
}

#[test]
fn a_combining_mark_and_a_joiner_join_their_neighbours() {
    // (The letters after the mark are the next item: #868.)
    // (and they are of the marked item's own script: #889.)
    assert_eq!(items_of("e\u{301}x"), [(0, DIACRITICAL, false, 0), (2, LATIN, false, 0)]);
    assert_eq!(items_of("xe\u{301}"), [(0, DIACRITICAL, false, 0)]);
    assert_eq!(items_of("a\u{200d}b"), [(0, LATIN, false, 0)]);
}

#[test]
fn right_to_left_text_is_itemized_by_its_levels() {
    assert_eq!(items_of("abc אבג"), [(0, LATIN, false, 0), (4, HEBREW, true, 1)]);
    assert_eq!(items_of("שלום abc"), [(0, HEBREW, true, 1), (4, LATIN, false, 0)]);
    // A right-to-left paragraph.
    let items = itemize(&w("abc"), true);
    assert_eq!((items[0].analysis.level(), items[0].analysis.rtl()), (2, false));
}

#[test]
fn layout_reverses_runs_by_their_levels() {
    assert_eq!(layout(&[0, 1, 1, 0]), (vec![0, 2, 1, 3], vec![0, 2, 1, 3]));
    assert_eq!(layout(&[1, 1, 1]), (vec![2, 1, 0], vec![2, 1, 0]));
    assert_eq!(layout(&[1, 2, 2, 1]).0, vec![3, 1, 2, 0]);
    assert_eq!(layout(&[0, 0]).0, vec![0, 1]);
}

fn glyph(at: usize, code: u32) -> LinkedGlyph {
    let _ = at;
    LinkedGlyph { font: 0, glyph: code as u16, visible: true }
}

#[test]
fn shaping_gives_a_glyph_per_character_and_blank_justification_to_spaces() {
    let shaped = shape(&w("a b"), Analysis::new(LATIN, false, 0), 3, glyph);
    assert_eq!(shaped.glyphs.iter().map(|g| g.glyph).collect::<Vec<_>>(), [0x61, 0x20, 0x62]);
    assert_eq!(shaped.clusters, [0, 1, 2]);
    assert_eq!(shaped.visattrs, [0x12, 0x14, 0x12]);
}

#[test]
fn a_surrogate_pair_and_a_combining_mark_are_one_cluster() {
    let shaped = shape(&w("😀x"), Analysis::new(SURROGATES, false, 0), 3, glyph);
    assert_eq!((shaped.glyphs.len(), shaped.clusters.clone()), (2, vec![0, 0, 1]));
    // A letter with no precomposed form keeps its mark's glyph.
    let shaped = shape(&w("x\u{301}"), Analysis::new(LATIN, false, 0), 3, glyph);
    assert_eq!(shaped.clusters, [0, 0]);
    assert_eq!(shaped.visattrs, [0x12, DIACRITIC]);
    // One with one is the precomposed character's glyph, when the font
    // has it (Windows, #829, run 50312675457); two marks stay.
    let latin = Analysis::new(LATIN, false, 0);
    let has = |_: usize, code: u32| code as u16;
    let composed = shape_logical_with(&w("e\u{301}"), latin, 3, Some(&has), glyph);
    assert_eq!((composed.glyphs.iter().map(|g| g.glyph).collect::<Vec<_>>(), composed.cluster_of.clone()), (vec![0xE9], vec![0, 0]));
    let lacks = |_: usize, _: u32| 0u16;
    assert_eq!(shape_logical_with(&w("e\u{301}"), latin, 3, Some(&lacks), glyph).glyphs.len(), 2);
    assert_eq!(shape_logical_with(&w("e\u{301}\u{301}"), latin, 3, Some(&has), glyph).glyphs.len(), 3);
    assert_eq!(shape_logical_with(&w("x\u{301}"), latin, 3, Some(&has), glyph).glyphs.len(), 2, "no precomposed x acute");
    // A Hebrew item's marks are its font's tables' business.
    assert_eq!(shape_logical_with(&w("\u{5e9}\u{5bc}"), Analysis::new(HEBREW, true, 1), 3, Some(&has), glyph).glyphs.len(), 2);
    // Without the font's say (DirectWrite's shaping): the two glyphs.
    assert_eq!(shape(&w("e\u{301}"), latin, 3, glyph).glyphs.len(), 2);
}

#[test]
fn controls_and_joiners_are_the_blank_glyph_of_no_width() {
    let shaped = shape(&w("\t"), Analysis::new(CONTROL, false, 0), 3, glyph);
    assert_eq!((shaped.glyphs[0].glyph, shaped.visattrs[0] & ZERO_WIDTH), (3, ZERO_WIDTH));
    let shaped = shape(&w("a\u{200d}b"), Analysis::new(LATIN, false, 0), 3, glyph);
    assert_eq!((shaped.glyphs[1].glyph, shaped.visattrs[1] & ZERO_WIDTH), (3, ZERO_WIDTH));
}

#[test]
fn a_right_to_left_run_is_shaped_from_its_right_with_mirrored_brackets() {
    let shaped = shape(&w("א(ב"), Analysis::new(HEBREW, true, 1), 3, glyph);
    assert_eq!(shaped.glyphs.iter().map(|g| g.glyph).collect::<Vec<_>>(), [0x5D1, 0x29, 0x5D0]);
    assert_eq!(shaped.clusters, [2, 1, 0]);
}

#[test]
fn no_glyph_index_gives_the_characters() {
    let mut analysis = Analysis::new(LATIN, false, 0);
    analysis.0 |= 1 << 15;
    let shaped = shape(&w("ab"), analysis, 3, |_, _| panic!("no glyph lookup"));
    assert_eq!(shaped.glyphs.iter().map(|g| g.glyph).collect::<Vec<_>>(), [0x61, 0x62]);
}

#[test]
fn logical_widths_share_a_clusters_advance() {
    assert_eq!(logical_widths(&[0, 0], &[10], false), [5, 5]);
    assert_eq!(logical_widths(&[0, 0], &[11], false), [5, 6]);
    assert_eq!(logical_widths(&[0, 1, 1], &[4, 10], false), [4, 5, 5]);
    // Right to left: a character's cluster is its rightmost glyph.
    assert_eq!(logical_widths(&[1, 0], &[3, 7], true), [7, 3]);
    // As Windows shares them (#850, run 50334625634, DejaVu Sans,
    // ScriptGetLogicalWidths): each character ends at floor((k + 1) W / n)
    // from the cluster's first, right to left too.
    // "office": o, the ffi ligature (23), c, e.
    assert_eq!(logical_widths(&[0, 1, 1, 1, 2, 3], &[14, 23, 13, 14], false), [14, 7, 8, 8, 13, 14]);
    // lam fatha alef: the mark's glyph and the ligature (14).
    assert_eq!(logical_widths(&[1, 1, 1], &[0, 14], true), [4, 5, 5]);
    // shin dagesh qamats lamed: lamed 12; the marks; shin 16.
    assert_eq!(logical_widths(&[3, 3, 3, 0], &[12, 0, 0, 16], true), [5, 5, 6, 12]);
    // beh fatha beh, and with a shadda (one glyph for both marks).
    assert_eq!(logical_widths(&[2, 2, 0], &[24, 0, 7], true), [3, 4, 24]);
    assert_eq!(logical_widths(&[2, 2, 2, 0], &[24, 0, 7], true), [2, 2, 3, 24]);
}

/// Each character a caret unit of its own, these wide.
fn plain_units(widths: &[i32]) -> Vec<CaretUnit> {
    let mut at = 0;
    widths
        .iter()
        .enumerate()
        .map(|(start, &width)| {
            at += width;
            CaretUnit::alone(start, 1, at - width, width)
        })
        .collect()
}

#[test]
fn cp_to_x_and_back_left_to_right() {
    let units = plain_units(&[10, 10, 10]);
    assert_eq!(cp_to_x(1, false, &units, false), 10);
    assert_eq!(cp_to_x(1, true, &units, false), 20);
    assert_eq!(cp_to_x(3, false, &units, false), 30);
    assert_eq!(cp_to_x(-1, false, &units, false), 0);
    assert_eq!(x_to_cp(-1, &units, false, false), (-1, 1));
    assert_eq!(x_to_cp(0, &units, false, false), (0, 0));
    assert_eq!(x_to_cp(4, &units, false, false), (0, 0));
    assert_eq!(x_to_cp(5, &units, false, false), (0, 1));
    assert_eq!(x_to_cp(12, &units, false, false), (1, 0));
    assert_eq!(x_to_cp(30, &units, false, false), (3, 0));
}

#[test]
fn cp_to_x_and_back_right_to_left() {
    let units = plain_units(&[10, 10, 10]);
    assert_eq!(cp_to_x(0, false, &units, true), 30);
    assert_eq!(cp_to_x(0, true, &units, true), 20);
    assert_eq!(cp_to_x(2, true, &units, true), 0);
    assert_eq!(x_to_cp(29, &units, true, false), (0, 0));
    assert_eq!(x_to_cp(21, &units, true, false), (0, 1));
    assert_eq!(x_to_cp(-1, &units, true, false), (3, 0));
    // A right-to-left character has its right edge's pixel, not its left
    // one's (Windows: x 0 of a right-to-left run is past its end, and x
    // at its width its first character).
    assert_eq!(x_to_cp(0, &units, true, false), (3, 0));
    assert_eq!(x_to_cp(30, &units, true, false), (0, 0));
    assert_eq!(x_to_cp(31, &units, true, false), (-1, 1));
}

/// ScriptCPtoX's edges and ScriptXtoCP's answers for x from -1 to the
/// run's width, as the windows-oracle printed them (`cp/trailing`).
fn edges_and_hits(units: &[CaretUnit], reversed: bool) -> (Vec<(i32, i32)>, String) {
    // (A whole cluster's script is one with fNeedsCaretInfo here.)
    let inclusive = units.iter().any(|u| u.count > 1);
    let chars: usize = units.iter().map(|u| u.count).sum();
    let total: i32 = units.iter().map(|u| u.width).sum();
    let edges = (0..chars as i32).map(|cp| (cp_to_x(cp, false, units, reversed), cp_to_x(cp, true, units, reversed))).collect();
    let hits: Vec<String> = (-1..=total).map(|x| x_to_cp(x, units, reversed, inclusive)).map(|(cp, trailing)| format!("{cp}/{trailing}")).collect();
    (edges, hits.join(" "))
}

/// What Windows answers inside clusters (#850, run 50334625634,
/// scripts/windows-oracle/uspprobe.c's `edges DejaVu Sans ...` lines:
/// ScriptCPtoX and ScriptXtoCP, and ScriptStringCPtoX and
/// ScriptStringXtoCP the same).
#[test]
fn clusters_are_shared_or_whole_as_windows_has_them() {
    let split = |_: usize, _: usize, _: core::ops::Range<usize>| false;
    let whole = |_: usize, _: usize, _: core::ops::Range<usize>| true;
    // beh fatha beh: beh.fina 24, the fatha, beh.init 7; Arabic's
    // clusters are shared, the larger part on the right.
    let (edges, hits) = edges_and_hits(&caret_units(&[2, 2, 0], &[24, 0, 7], true, split), true);
    assert_eq!(edges, [(31, 27), (27, 24), (24, 0)]);
    assert_eq!(hits, "3/0 3/0 2/1 2/1 2/1 2/1 2/1 2/1 2/1 2/1 2/1 2/1 2/1 2/1 2/0 2/0 2/0 2/0 2/0 2/0 2/0 2/0 2/0 2/0 2/0 2/0 1/1 1/0 1/0 0/1 0/1 0/0 0/0");
    // beh fatha shadda beh: 7 among three.
    let (edges, hits) = edges_and_hits(&caret_units(&[2, 2, 2, 0], &[24, 0, 7], true, split), true);
    assert_eq!(edges, [(31, 28), (28, 26), (26, 24), (24, 0)]);
    assert!(hits.ends_with("3/0 2/1 2/0 1/1 1/0 0/1 0/0 0/0"), "{hits}");
    // lam fatha alef: one ligature and its mark.
    let (edges, hits) = edges_and_hits(&caret_units(&[1, 1, 1], &[0, 14], true, split), true);
    assert_eq!(edges, [(14, 9), (9, 4), (4, 0)]);
    assert_eq!(hits, "3/0 3/0 2/1 2/1 2/0 2/0 1/1 1/1 1/1 1/0 1/0 0/1 0/1 0/0 0/0 0/0");
    // salam: meem, lam-alef, seen.
    let (edges, hits) = edges_and_hits(&caret_units(&[2, 1, 1, 0], &[15, 14, 20], true, split), true);
    assert_eq!(edges, [(49, 29), (29, 22), (22, 15), (15, 0)]);
    assert_eq!(
        hits,
        "4/0 4/0 3/1 3/1 3/1 3/1 3/1 3/1 3/1 3/0 3/0 3/0 3/0 3/0 3/0 3/0 3/0 2/1 2/1 2/1 2/0 2/0 2/0 2/0 1/1 1/1 1/1 1/0 1/0 1/0 1/0 0/1 0/1 0/1 0/1 0/1 0/1 0/1 0/1 0/1 0/1 0/0 0/0 0/0 0/0 0/0 0/0 0/0 0/0 0/0 0/0"
    );
    // "office": the ffi ligature shared from the left.
    let (edges, hits) = edges_and_hits(&caret_units(&[0, 1, 1, 1, 2, 3], &[14, 23, 13, 14], false, split), false);
    assert_eq!(edges, [(0, 14), (14, 21), (21, 29), (29, 37), (37, 50), (50, 64)]);
    assert!(hits.starts_with("-1/1 0/0 0/0 0/0 0/0 0/0 0/0 0/0 0/1 0/1 0/1 0/1 0/1 0/1 0/1 1/0 1/0 1/0 1/0 1/1 1/1 1/1 1/1 2/0"), "{hits}");
    assert!(hits.ends_with("5/1 6/0"), "{hits}");
    // Hebrew: shin dagesh lamed. The cluster is whole: both characters
    // have its edges, and its trailing half answers 2 characters.
    let (edges, hits) = edges_and_hits(&caret_units(&[2, 2, 0], &[12, 0, 16], true, whole), true);
    assert_eq!(edges, [(28, 12), (28, 12), (12, 0)]);
    assert_eq!(hits, "3/0 2/1 2/1 2/1 2/1 2/1 2/1 2/1 2/0 2/0 2/0 2/0 2/0 2/0 0/2 0/2 0/2 0/2 0/2 0/2 0/2 0/2 0/0 0/0 0/0 0/0 0/0 0/0 0/0 0/0");
    // "x acute": a letter and its mark, left to right.
    let (edges, hits) = edges_and_hits(&caret_units(&[0, 0], &[15, 0], false, whole), false);
    assert_eq!(edges, [(0, 15), (0, 15)]);
    assert_eq!(hits, "-1/1 0/0 0/0 0/0 0/0 0/0 0/0 0/0 0/0 0/2 0/2 0/2 0/2 0/2 0/2 0/2 2/0");
    // Which clusters are whole: the scripts with fNeedsCaretInfo, and a
    // letter with its marks outside the complex scripts ("x acute", and
    // "a acute" that is one glyph: 0..14 both); Arabic's never.
    assert!(whole_cluster(HEBREW, true) && whole_cluster(HEBREW, false));
    assert!(whole_cluster(THAI, false) && whole_cluster(DEVANAGARI, false));
    assert!(whole_cluster(LATIN, true) && !whole_cluster(LATIN, false));
    assert!(!whole_cluster(ARABIC, true) && !whole_cluster(ARABIC, false));
    assert!(far_edge_inside(HEBREW) && !far_edge_inside(ARABIC));
}

#[test]
fn breaks_fall_after_spaces() {
    let attrs = script_break(&w("Hello world"));
    assert_eq!(attrs[5], LA_WHITE_SPACE | LA_CHAR_STOP);
    assert_eq!(attrs[6], LA_SOFT_BREAK | LA_WORD_STOP | LA_CHAR_STOP);
    assert!(attrs.iter().all(|a| a & LA_CHAR_STOP != 0));
    assert_eq!(attrs[0] & LA_SOFT_BREAK, 0);
    // No stop inside a pair or before a mark.
    let attrs = script_break(&w("😀e\u{301}"));
    assert_eq!(attrs[1] & LA_CHAR_STOP, 0);
    assert_eq!(attrs[3] & LA_CHAR_STOP, 0);
    // Ideographs break between each other.
    assert_ne!(script_break(&w("漢字"))[1] & LA_SOFT_BREAK, 0);
}

#[test]
fn justify_widens_the_blanks_else_the_characters() {
    assert_eq!(justify(&[0x12, 0x14, 0x12], &[10, 5, 10], 4, 1), [10, 9, 10]);
    assert_eq!(justify(&[0x12, 0x12, 0x12], &[10, 10, 10], 3, 1), [11, 12, 10]);
    assert_eq!(justify(&[0x12, 0x14], &[10, 5], 0, 1), [10, 5]);
    // Windows' ScriptJustify (#829, run 50315332375, DejaVu Sans).
    let latin = |text: &str| text.chars().map(|c| if c == ' ' { 0x14 } else { 0x12 }).collect::<Vec<u16>>();
    // "ab cd ef": the spaces, what is left over to the last.
    assert_eq!(justify(&latin("ab cd ef"), &[14, 15, 8, 13, 15, 8, 14, 8], 13, 1), [14, 15, 14, 13, 15, 15, 14, 8]);
    assert_eq!(justify(&latin("ab cd ef"), &[14, 15, 8, 13, 15, 8, 14, 8], -5, 1), [14, 15, 8, 12, 14, 7, 13, 7]);
    // A space that ends the glyphs takes nothing.
    assert_eq!(justify(&latin("ab cd ef "), &[14, 15, 8, 13, 15, 8, 14, 8, 8], 13, 1), [14, 15, 14, 13, 15, 15, 14, 8, 8]);
    assert_eq!(justify(&latin("ab "), &[14, 15, 8], 13, 1), [20, 22, 8]);
    assert_eq!(justify(&latin("ab "), &[14, 15, 8], -5, 1), [13, 13, 6]);
    assert_eq!(justify(&latin(" cd"), &[8, 13, 15], 13, 1), [21, 13, 15]);
    // No blank: every glyph but the last.
    assert_eq!(justify(&latin("abcdef"), &[14, 15, 13, 15, 14, 8], 13, 1), [16, 17, 16, 18, 17, 8]);
    assert_eq!(justify(&latin("abcdef"), &[14, 15, 13, 15, 14, 8], -5, 1), [14, 14, 12, 14, 13, 7]);
    // Hebrew "shalom olam", its space a character: 15 12 6 14 8 15 6 12 16.
    assert_eq!(justify(&[0x12; 9], &[15, 12, 6, 14, 8, 15, 6, 12, 16], 13, 1), [16, 13, 7, 16, 10, 17, 8, 14, 16]);
    assert_eq!(justify(&[0x12; 9], &[15, 12, 6, 14, 8, 15, 6, 12, 16], -5, 1), [15, 12, 6, 14, 7, 14, 5, 11, 15]);
    assert_eq!(justify(&[0x12; 4], &[15, 6, 12, 16], 13, 1), [19, 10, 17, 16]);
    assert_eq!(justify(&[0x12; 4], &[15, 6, 12, 16], -5, 1), [14, 5, 11, 14]);
    // A Hebrew item's space is no blank.
    let shaped = shape(&w("\u{5d0} \u{5d1}"), Analysis::new(HEBREW, true, 1), 3, glyph);
    assert_eq!(shaped.visattrs.iter().map(|a| a & 0xF).collect::<Vec<_>>(), [2, 2, 2]);
}

#[test]
fn tabs_go_to_the_next_stop() {
    // Every 8 average characters (7 wide).
    assert_eq!(tab_width(&[], 0, 0, 7, 10), 46);
    assert_eq!(tab_width(&[], 0, 0, 7, 56), 56);
    // One stop: every that many.
    assert_eq!(tab_width(&[4], 0, 0, 7, 10), 18);
    // Stops, then every 8.
    assert_eq!(tab_width(&[10, 20], 0, 0, 1, 5), 5);
    assert_eq!(tab_width(&[10, 20], 0, 0, 1, 15), 5);
    assert_eq!(tab_width(&[10, 20], 0, 0, 1, 25), 7);
    // In quarters of iScale.
    assert_eq!(tab_width(&[8], 4, 0, 7, 3), 5);
}

#[test]
fn script_properties_are_windows_bit_fields() {
    assert_eq!(properties(LATIN), [9, 0, 0, 0, 4, 0, 0, 0]);
    // Hebrew: complex, needs caret information, HEBREW_CHARSET.
    assert_eq!(u32::from_le_bytes(properties(HEBREW)[..4].try_into().unwrap()), 0x0d | 1 << 17 | 1 << 19 | 177 << 20);
    // Control: complex, fControl.
    assert_eq!(u32::from_le_bytes(properties(CONTROL)[..4].try_into().unwrap()), 0x09 | 1 << 17 | 1 << 28);
    assert_eq!(SCRIPTS.len(), 85);
}

#[test]
fn complexity_and_digit_substitution() {
    assert!(is_complex(&w("abc שלום"), 1));
    assert!(!is_complex(&w("Zażółć"), 1));
    assert!(is_complex(&w("abc1"), 2));
    assert!(!is_complex(&w("abc"), 2));
    assert!(is_complex(&w("abc"), 4));
    assert_eq!(digit_substitution(0x415)[..5], [9, 0, 0x15, 0, 1]);
    assert_eq!(digit_substitution(0x401)[..5], [1, 0, 1, 0, 0]);
    assert_eq!(digit_substitution(0x400)[..5], [9, 0, 9, 0, 1]);
}

// ── Calls on a DC ──

fn gdi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

/// A 32-bit program's call of USP10.dll through the system call
/// interface: its HRESULT (or pointer).
fn usp(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::nt6::testing::call32(ctx, memory, "USP10.dll", name, args) as u32
}

const FACE: &str = "Segoe UI";

fn fonts_present() -> bool {
    let db = crate::win32::fonts::db();
    let ok = ["Selawik", "Droid Sans Fallback", "Noto Emoji"].iter().all(|f| db.family_index(f).is_some());
    if !ok {
        eprintln!("skipping: the fonts folder lacks Selawik, Droid Sans Fallback or Noto Emoji");
    }
    ok
}

/// A memory DC with a white 320×40 bitmap and Segoe UI at -16.
fn dc(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
    let _ = memory.write_bytes(0x100, b"DISPLAY\0");
    let screen = gdi(ctx, memory, "CreateDCA", &[0x100, 0, 0, 0]);
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[screen]);
    let bitmap = gdi(ctx, memory, "CreateCompatibleBitmap", &[screen, 320, 40]);
    gdi(ctx, memory, "SelectObject", &[hdc, bitmap]);
    gdi(ctx, memory, "PatBlt", &[hdc, 0, 0, 320, 40, 0x00FF_0062]);
    let mut logfont = vec![0u8; 60];
    logfont[..4].copy_from_slice(&(-16i32).to_le_bytes());
    logfont[16..20].copy_from_slice(&400i32.to_le_bytes());
    logfont[28..28 + FACE.len()].copy_from_slice(FACE.as_bytes());
    let _ = memory.write_bytes(0x200, &logfont);
    let font = gdi(ctx, memory, "CreateFontIndirectA", &[0x200]);
    gdi(ctx, memory, "SelectObject", &[hdc, font]);
    gdi(ctx, memory, "SetBkMode", &[hdc, 1]);
    hdc
}

fn put_text(memory: &mut Sparse, at: u32, text: &str) -> u32 {
    let units = w(text);
    let _ = memory.write_bytes(at, &units.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>());
    units.len() as u32
}

/// GetPixel of each pixel, row by row (read at once, #937).
fn pixels(ctx: &ApiContext, memory: &mut Sparse, hdc: u32) -> Vec<u32> {
    crate::win32::gdi::pixels(ctx, memory, hdc, 320, 40)
}

fn extent(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, len: u32) -> i32 {
    gdi(ctx, memory, "GetTextExtentPoint32W", &[hdc, 0x1000, len, 0x900]);
    memory.read_u32(0x900).unwrap() as i32
}

/// ScriptStringAnalyse of the text at 0x1000 with these flags: the
/// analysis.
fn analyse_text(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, len: u32, flags: u32, width: i32) -> u32 {
    let hr = usp(ctx, memory, "ScriptStringAnalyse", &[hdc, 0x1000, len, len * 2 + 16, u32::MAX, flags, width as u32, 0, 0, 0, 0, 0, 0x800]);
    assert_eq!(hr, S_OK);
    memory.read_u32(0x800).unwrap()
}

#[test]
fn a_string_measures_and_draws_as_textoutw_with_its_linked_fonts() {
    if !fonts_present() {
        return;
    }
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let a = dc(&ctx, &mut memory);
    let b = dc(&ctx, &mut memory);
    let len = put_text(&mut memory, 0x1000, "Żółw 漢字 😀");
    let ssa = analyse_text(&ctx, &mut memory, b, len, SSA_GLYPHS | SSA_FALLBACK, 0);
    // Its size: GetTextExtentPoint32W's width, the font's height.
    let size = usp(&ctx, &mut memory, "ScriptString_pSize", &[ssa]);
    let width = memory.read_u32(size).unwrap() as i32;
    assert_eq!(width, extent(&ctx, &mut memory, a, len));
    let out = usp(&ctx, &mut memory, "ScriptString_pcOutChars", &[ssa]);
    assert_eq!(memory.read_u32(out), Some(len));
    assert_eq!(usp(&ctx, &mut memory, "ScriptString_pLogAttr", &[ssa]), 0, "no SSA_BREAK");
    // The same pixels as TextOutW.
    gdi(&ctx, &mut memory, "TextOutW", &[a, 4, 8, 0x1000, len]);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringOut", &[ssa, 4, 8, 0, 0, 0, 0, 0]), S_OK);
    let (pa, pb) = (pixels(&ctx, &mut memory, a), pixels(&ctx, &mut memory, b));
    assert!(pa.iter().any(|&p| p != 0xFFFFFF), "TextOutW drew");
    assert_eq!(pa, pb);
    // The end of the last character is the width; past it, the end.
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringCPtoX", &[ssa, len - 1, 1, 0x900]), S_OK);
    assert_eq!(memory.read_u32(0x900).unwrap() as i32, width);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringXtoCP", &[ssa, width as u32, 0x900, 0x904]), S_OK);
    assert_eq!((memory.read_u32(0x900), memory.read_u32(0x904)), (Some(len), Some(0)));
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringXtoCP", &[ssa, u32::MAX, 0x900, 0x904]), S_OK);
    assert_eq!((memory.read_u32(0x900), memory.read_u32(0x904)), (Some(u32::MAX), Some(1)));
    // The logical widths add up to it, character by character as
    // GetTextExtentExPointW gives them (the emoji's pair shared).
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringGetLogicalWidths", &[ssa, 0xA00]), S_OK);
    let widths: Vec<i32> = (0..len).map(|i| memory.read_u32(0xA00 + i * 4).unwrap() as i32).collect();
    assert_eq!(widths.iter().sum::<i32>(), width);
    gdi(&ctx, &mut memory, "GetTextExtentExPointW", &[a, 0x1000, len, 0, 0, 0xB00, 0x900]);
    let ex: Vec<i32> = (0..len).map(|i| memory.read_u32(0xB00 + i * 4).unwrap() as i32).collect();
    assert_eq!(widths[0], ex[0]);
    assert_eq!(widths[..8].iter().sum::<i32>(), ex[7]);
    let _ = memory.write_u32(0x800, ssa);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringFree", &[0x800]), S_OK);
    assert_eq!(memory.read_u32(0x800), Some(0));
}

#[test]
fn without_fallback_a_character_the_font_lacks_is_the_default_glyph() {
    if !fonts_present() {
        return;
    }
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let hdc = dc(&ctx, &mut memory);
    let len = put_text(&mut memory, 0x1000, "a漢");
    // ScriptGetCMap: S_FALSE and glyph 0 for 漢.
    let _ = memory.write_u32(0x700, 0);
    assert_eq!(usp(&ctx, &mut memory, "ScriptGetCMap", &[hdc, 0x700, 0x1000, len, 0, 0x900]), S_FALSE);
    let glyphs = memory.read_bytes(0x900, 4).unwrap();
    assert_ne!(u16::from_le_bytes([glyphs[0], glyphs[1]]), 0);
    assert_eq!(u16::from_le_bytes([glyphs[2], glyphs[3]]), 0);
    // The string's width: 'a' and the default glyph's advance.
    let ssa = analyse_text(&ctx, &mut memory, hdc, len, SSA_GLYPHS, 0);
    let linked = analyse_text(&ctx, &mut memory, hdc, len, SSA_GLYPHS | SSA_LINK, 0);
    let width = |memory: &mut Sparse, ssa: u32| {
        let size = usp(&ctx, memory, "ScriptString_pSize", &[ssa]);
        memory.read_u32(size).unwrap()
    };
    assert_ne!(width(&mut memory, ssa), width(&mut memory, linked), "the ideograph's width is its linked font's");
    let (font, _) = ttfont::dc_font(&ctx, hdc).unwrap();
    assert_eq!(width(&mut memory, ssa) as i32, font.char_advance('a' as u32) + font.advance(0));
}

#[test]
fn the_item_chain_shapes_places_and_draws_as_textoutw() {
    if !fonts_present() {
        return;
    }
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let a = dc(&ctx, &mut memory);
    let b = dc(&ctx, &mut memory);
    let len = put_text(&mut memory, 0x1000, "Hello");
    // ScriptItemize(chars, 5, 8, NULL, NULL, items, &count)
    assert_eq!(usp(&ctx, &mut memory, "ScriptItemize", &[0x1000, len, 8, 0, 0, 0x2000, 0x2100]), S_OK);
    assert_eq!(memory.read_u32(0x2100), Some(1));
    assert_eq!((memory.read_u32(0x2000), memory.read_u32(0x2004).map(|a| a & 0x3FF)), (Some(0), Some(u32::from(LATIN))));
    assert_eq!(memory.read_u32(0x2008), Some(5), "the item after the last");
    // ScriptShape(hdc, &cache, chars, 5, 16, &item.a, glyphs, clusters,
    // visattrs, &count)
    let _ = memory.write_u32(0x2200, 0);
    assert_eq!(usp(&ctx, &mut memory, "ScriptShape", &[b, 0x2200, 0x1000, len, 16, 0x2004, 0x2300, 0x2400, 0x2500, 0x2600]), S_OK);
    assert_ne!(memory.read_u32(0x2200), Some(0), "a cache made");
    assert_eq!(memory.read_u32(0x2600), Some(5));
    // Too few glyphs: E_OUTOFMEMORY.
    assert_eq!(usp(&ctx, &mut memory, "ScriptShape", &[b, 0x2200, 0x1000, len, 4, 0x2004, 0x2300, 0x2400, 0x2500, 0x2600]), E_OUTOFMEMORY);
    // ScriptPlace(hdc 0: from the cache, ...).
    assert_eq!(usp(&ctx, &mut memory, "ScriptPlace", &[0, 0x2200, 0x2300, 5, 0x2500, 0x2004, 0x2700, 0x2800, 0x2900]), S_OK);
    let advances: Vec<i32> = (0..5).map(|i| memory.read_u32(0x2700 + i * 4).unwrap() as i32).collect();
    assert_eq!(advances.iter().sum::<i32>(), extent(&ctx, &mut memory, a, len));
    let abc: Vec<i32> = (0..3).map(|i| memory.read_u32(0x2900 + i * 4).unwrap() as i32).collect();
    assert_eq!(abc.iter().sum::<i32>(), advances.iter().sum::<i32>());
    // ScriptTextOut: TextOutW's pixels.
    gdi(&ctx, &mut memory, "TextOutW", &[a, 4, 8, 0x1000, len]);
    assert_eq!(usp(&ctx, &mut memory, "ScriptTextOut", &[b, 0x2200, 4, 8, 0, 0, 0x2004, 0, 0, 0x2300, 5, 0x2700, 0, 0x2800]), S_OK);
    assert_eq!(pixels(&ctx, &mut memory, a), pixels(&ctx, &mut memory, b));
    // ScriptCPtoX / ScriptXtoCP over the run.
    assert_eq!(usp(&ctx, &mut memory, "ScriptCPtoX", &[2, 0, 5, 5, 0x2400, 0x2500, 0x2700, 0x2004, 0x900]), S_OK);
    assert_eq!(memory.read_u32(0x900).unwrap() as i32, advances[0] + advances[1]);
    assert_eq!(usp(&ctx, &mut memory, "ScriptXtoCP", &[advances[0] as u32, 5, 5, 0x2400, 0x2500, 0x2700, 0x2004, 0x900, 0x904]), S_OK);
    assert_eq!((memory.read_u32(0x900), memory.read_u32(0x904)), (Some(1), Some(0)));
    // The cache's height and font properties; freeing it.
    assert_eq!(usp(&ctx, &mut memory, "ScriptCacheGetHeight", &[0, 0x2200, 0x900]), S_OK);
    let (font, _) = ttfont::dc_font(&ctx, b).unwrap();
    assert_eq!(memory.read_u32(0x900).unwrap() as i32, font.text_metrics().height);
    let _ = memory.write_u32(0x910, 16);
    assert_eq!(usp(&ctx, &mut memory, "ScriptGetFontProperties", &[0, 0x2200, 0x910]), S_OK);
    let props = memory.read_bytes(0x914, 8).unwrap();
    assert_eq!(u16::from_le_bytes([props[0], props[1]]), font.glyph(0x20), "wgBlank");
    assert_eq!(u16::from_le_bytes([props[2], props[3]]), 0, "wgDefault");
    let _ = memory.write_u32(0x910, 12);
    assert_eq!(usp(&ctx, &mut memory, "ScriptGetFontProperties", &[0, 0x2200, 0x910]), E_INVALIDARG);
    assert_eq!(usp(&ctx, &mut memory, "ScriptFreeCache", &[0x2200]), S_OK);
    assert_eq!(memory.read_u32(0x2200), Some(0));
    // No cache and no DC: E_PENDING.
    assert_eq!(usp(&ctx, &mut memory, "ScriptCacheGetHeight", &[0, 0x2200, 0x900]), E_PENDING);
}

#[test]
fn a_cp_out_of_range_invalidates_the_analysis() {
    if !fonts_present() {
        return;
    }
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let hdc = dc(&ctx, &mut memory);
    let len = put_text(&mut memory, 0x1000, "abc");
    let ssa = analyse_text(&ctx, &mut memory, hdc, len, SSA_GLYPHS, 0);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringValidate", &[ssa]), S_OK);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringCPtoX", &[ssa, 3, 0, 0x900]), E_INVALIDARG);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringValidate", &[ssa]), S_FALSE);
    let _ = memory.write_u32(0x800, ssa);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringFree", &[0x800]), E_INVALIDARG);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringFree", &[0x800]), E_INVALIDARG, "freed once");
}

#[test]
fn analyse_clips_breaks_tabs_and_hides_passwords() {
    if !fonts_present() {
        return;
    }
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let hdc = dc(&ctx, &mut memory);
    let (font, _) = ttfont::dc_font(&ctx, hdc).unwrap();
    let len = put_text(&mut memory, 0x1000, "abc def");
    let a = font.char_advance('a' as u32);
    // SSA_CLIP: what fits in the width.
    let ssa = analyse_text(&ctx, &mut memory, hdc, len, SSA_GLYPHS | SSA_CLIP, a + font.char_advance('b' as u32) + 1);
    let out = usp(&ctx, &mut memory, "ScriptString_pcOutChars", &[ssa]);
    assert_eq!(memory.read_u32(out), Some(2));
    // SSA_BREAK: the break after the space.
    let ssa = analyse_text(&ctx, &mut memory, hdc, len, SSA_GLYPHS | SSA_BREAK, 0);
    let attrs = usp(&ctx, &mut memory, "ScriptString_pLogAttr", &[ssa]);
    let attrs = memory.read_bytes(attrs, len as usize).unwrap();
    assert_eq!(attrs[4] & LA_SOFT_BREAK, LA_SOFT_BREAK);
    assert_eq!(attrs[3] & LA_WHITE_SPACE, LA_WHITE_SPACE);
    // SSA_PASSWORD: the first character, every time.
    let ssa = analyse_text(&ctx, &mut memory, hdc, len, SSA_GLYPHS | SSA_PASSWORD, 0);
    let size = usp(&ctx, &mut memory, "ScriptString_pSize", &[ssa]);
    assert_eq!(memory.read_u32(size).unwrap() as i32, a * len as i32);
    // SSA_TAB: to the next 8 average characters.
    let len = put_text(&mut memory, 0x1000, "a\tb");
    let ssa = analyse_text(&ctx, &mut memory, hdc, len, SSA_GLYPHS | SSA_TAB, 0);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringCPtoX", &[ssa, 2, 0, 0x900]), S_OK);
    assert_eq!(memory.read_u32(0x900).unwrap() as i32, 8 * font.text_metrics().average_width);
}

#[test]
fn a_right_to_left_run_lies_to_the_right_of_the_left_to_right_one() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let db = crate::win32::fonts::db();
    if db.family_index("DejaVu Sans").is_none() || !fonts_present() {
        return;
    }
    let hdc = dc(&ctx, &mut memory);
    let len = put_text(&mut memory, 0x1000, "ab אב");
    let ssa = analyse_text(&ctx, &mut memory, hdc, len, SSA_GLYPHS | SSA_FALLBACK, 0);
    let x = |memory: &mut Sparse, cp: u32, trailing: u32| {
        assert_eq!(usp(&ctx, memory, "ScriptStringCPtoX", &[ssa, cp, trailing, 0x900]), S_OK);
        memory.read_u32(0x900).unwrap() as i32
    };
    let size = usp(&ctx, &mut memory, "ScriptString_pSize", &[ssa]);
    let width = memory.read_u32(size).unwrap() as i32;
    // א's leading edge is the right end; ב's trailing edge is where the
    // Hebrew run starts, after "ab ".
    assert_eq!(x(&mut memory, 3, 0), width);
    assert_eq!(x(&mut memory, 4, 1), x(&mut memory, 2, 1));
    // ScriptStringGetOrder: the Hebrew glyphs are drawn last, reversed
    // within their run (glyphs already in visual order).
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringGetOrder", &[ssa, 0xA00]), S_OK);
    let order: Vec<u32> = (0..5).map(|i| memory.read_u32(0xA00 + i * 4).unwrap()).collect();
    assert_eq!(order, [0, 1, 2, 3, 4]);
}

#[test]
fn a_selection_is_drawn_in_the_highlight_colours() {
    if !fonts_present() {
        return;
    }
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let hdc = dc(&ctx, &mut memory);
    let len = put_text(&mut memory, 0x1000, "abcd");
    let ssa = analyse_text(&ctx, &mut memory, hdc, len, SSA_GLYPHS, 0);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringOut", &[ssa, 0, 0, 0, 0, 1, 3, 0]), S_OK);
    let highlight = gfx::rgb_to_colorref(gdi::sys_color(13));
    let (font, _) = ttfont::dc_font(&ctx, hdc).unwrap();
    let left = font.char_advance('a' as u32);
    let right = left + font.char_advance('b' as u32) + font.char_advance('c' as u32);
    let row: Vec<u32> = (0..320).map(|x| gdi(&ctx, &mut memory, "GetPixel", &[hdc, x, 1])).collect();
    assert_eq!(row[(left + 1) as usize], highlight);
    assert_eq!(row[(right - 1) as usize], highlight);
    assert_eq!(row[(right + 2) as usize], 0xFFFFFF);
    assert_eq!(row[0], 0xFFFFFF);
    // The DC's colours as they were.
    assert_eq!(gdi(&ctx, &mut memory, "GetBkMode", &[hdc]), 1);
}

#[test]
fn properties_layout_and_digits_through_the_calls() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    assert_eq!(usp(&ctx, &mut memory, "ScriptGetProperties", &[0x900, 0x904]), S_OK);
    assert_eq!(memory.read_u32(0x904), Some(85));
    let table = memory.read_u32(0x900).unwrap();
    let latin = memory.read_u32(table + 4).unwrap();
    assert_eq!(memory.read_bytes(latin, 8).unwrap(), properties(LATIN));
    // Windows' script 93 (#950, `props945`): 001a0000 00000000.
    assert_eq!(properties(VARIATION_SELECTOR), [0, 0, 0x1A, 0, 0, 0, 0, 0]);
    // And its script 88 (#983, `props945`): the same.
    assert_eq!(properties(SYMBOL), [0, 0, 0x1A, 0, 0, 0, 0, 0]);
    // (ScriptIsComplex takes a symbol as Latin text, as before.)
    assert!(!is_complex(&[0x54, 0x79, 0x2019], 1));
    assert_eq!(usp(&ctx, &mut memory, "ScriptGetProperties", &[0, 0]), E_INVALIDARG);
    // ScriptLayout of levels 0 1 1 0.
    let _ = memory.write_bytes(0xA00, &[0, 1, 1, 0]);
    assert_eq!(usp(&ctx, &mut memory, "ScriptLayout", &[4, 0xA00, 0xB00, 0xC00]), S_OK);
    assert_eq!((0..4).map(|i| memory.read_u32(0xB00 + i * 4).unwrap()).collect::<Vec<_>>(), [0, 2, 1, 3]);
    // ScriptIsComplex.
    let len = put_text(&mut memory, 0x1000, "Zażółć");
    assert_eq!(usp(&ctx, &mut memory, "ScriptIsComplex", &[0x1000, len, 1]), S_FALSE);
    let len = put_text(&mut memory, 0x1000, "שלום");
    assert_eq!(usp(&ctx, &mut memory, "ScriptIsComplex", &[0x1000, len, 1]), S_OK);
    // Digit substitution: English digits, nothing substituted.
    assert_eq!(usp(&ctx, &mut memory, "ScriptRecordDigitSubstitution", &[0x409, 0xD00]), S_OK);
    assert_eq!(memory.read_bytes(0xD00, 5).unwrap(), [9, 0, 9, 0, 1]);
    let _ = memory.write_u32(0xD10, 0xFFFF_FFFF);
    let _ = memory.write_u32(0xD20, 0xFFFF);
    assert_eq!(usp(&ctx, &mut memory, "ScriptApplyDigitSubstitution", &[0xD00, 0xD10, 0xD20]), S_OK);
    assert_eq!(memory.read_u32(0xD10), Some(0xFFFE_0009));
    assert_eq!(memory.read_u32(0xD20), Some(0xFEFF));
    // Egypt's Arabic: digits by context (Windows, #829, run 50325078160:
    // the record 1, 1, SCRIPT_DIGITSUBSTITUTE_CONTEXT applies as
    // uDefaultLanguage 1, fContextDigits 1, fDigitSubstitute 1).
    let _ = memory.write_bytes(0xD00, &[1, 0, 1, 0, 0, 0, 0, 0]);
    let _ = memory.write_u32(0xD10, 0);
    let _ = memory.write_u32(0xD20, 0);
    assert_eq!(usp(&ctx, &mut memory, "ScriptApplyDigitSubstitution", &[0xD00, 0xD10, 0xD20]), S_OK);
    assert_eq!((memory.read_u32(0xD10), memory.read_u32(0xD20)), (Some(0x1_0001), Some(0x100)));
    assert_eq!(applied_digit_substitution(&[1, 0, 0x29, 0, 2]), Some((1, false, true)), "national");
    assert_eq!(applied_digit_substitution(&[1, 0, 0x29, 0, 3]), Some((0x29, false, true)), "traditional");
    assert_eq!(applied_digit_substitution(&[1, 0, 1, 0, 4]), None);
    assert_eq!(usp(&ctx, &mut memory, "ScriptRecordDigitSubstitution", &[0x409, 0]), E_POINTER);
}

#[test]
fn every_function_has_its_32_and_64_bit_entry() {
    use crate::win32::dlls::Dll;
    for name in [
        "ScriptStringAnalyse", "ScriptStringOut", "ScriptString_pSize", "ScriptString_pcOutChars", "ScriptString_pLogAttr", "ScriptStringCPtoX",
        "ScriptStringXtoCP", "ScriptStringGetLogicalWidths", "ScriptStringFree", "ScriptItemize", "ScriptShape", "ScriptPlace", "ScriptTextOut",
        "ScriptBreak", "ScriptCPtoX", "ScriptXtoCP", "ScriptGetCMap", "ScriptGetFontProperties", "ScriptGetProperties", "ScriptFreeCache",
        "ScriptIsComplex", "ScriptRecordDigitSubstitution", "ScriptApplyDigitSubstitution", "ScriptLayout", "ScriptGetLogicalWidths",
        "ScriptJustify", "ScriptCacheGetHeight",
    ] {
        assert!(DLL.arg_count32("USP10.dll", name).flatten().is_some(), "{name}");
        assert!(DLL.arg_count64("usp10.dll", &ImportName::ByName(name.into())).flatten().is_some(), "{name}");
    }
    assert_eq!(DLL.arg_count32("gdi32.dll", "ScriptItemize"), None);
}

#[test]
fn a_64_bit_program_gets_its_pointers_whole() {
    if !fonts_present() {
        return;
    }
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    let hdc = dc(&ctx, &mut memory);
    let len = put_text(&mut memory, 0x1000, "Żółw");
    // SCRIPT_TABDEF and the analysis are pointers of 8 bytes.
    let _ = memory.write_u64(0x800, u64::MAX);
    let args: Vec<u64> = vec![u64::from(hdc), 0x1000, u64::from(len), 24, u64::from(u32::MAX), u64::from(SSA_GLYPHS), 0, 0, 0, 0, 0, 0, 0x800];
    let outcome = call(&ctx, &mut memory, "ScriptStringAnalyse", &args).unwrap();
    assert_eq!(outcome.wide, Some(0));
    let ssa = memory.read_u64(0x800).unwrap();
    assert!(ssa != 0 && ssa < 1 << 32);
    let size = call(&ctx, &mut memory, "ScriptString_pSize", &[ssa]).unwrap().wide.unwrap();
    assert_eq!(size, ssa);
    assert_eq!(memory.read_u32(size as u32).unwrap() as i32, extent(&ctx, &mut memory, hdc, len));
    // A SCRIPT_CACHE of 8 bytes.
    let _ = memory.write_u64(0x700, 0);
    assert_eq!(call(&ctx, &mut memory, "ScriptCacheGetHeight", &[u64::from(hdc), 0x700, 0x900]).unwrap().wide, Some(0));
    assert_ne!(memory.read_u64(0x700), Some(0));
}

// ── SCRIPT_CONTROL and SCRIPT_STATE (#795): Wine's itemizer tests, run on
// Windows (dlls/gdi32/tests/uniscribe.c: test_ScriptItemize) ──

/// (position, script, fRTL, fLayoutRTL, uBidiLevel, fOverrideDirection)
fn items_with(text: &str, controls: Controls) -> Vec<(usize, u16, bool, bool, u8, bool)> {
    itemize_with(&w(text), &controls)
        .into_iter()
        .map(|it| (it.pos, it.analysis.script(), it.analysis.rtl(), it.analysis.layout_rtl(), it.analysis.level(), it.analysis.override_direction()))
        .collect()
}

const NONE: Controls = Controls { control: None, state: None };

fn state(state: u16) -> Controls {
    Controls { control: Some(0), state: Some(state) }
}

#[test]
fn without_control_and_state_items_keep_their_scripts_levels() {
    // test2 / t21: no bidi algorithm; Arabic at its script's level 1.
    let text = "123-52\u{64a}\u{64f}\u{633}\u{627}\u{648}\u{650}\u{64a}71.";
    let items = items_with(text, NONE);
    assert_eq!(items.iter().map(|i| (i.0, i.4)).collect::<Vec<_>>(), [(0, 0), (3, 0), (4, 0), (6, 1), (13, 0), (15, 0)]);
    assert!(items[3].2 && items[3].1 == ARABIC);
    // Hebrew alone: one item, right to left.
    assert_eq!(items_with("\u{5e9}\u{5dc}\u{5d5}\u{5dd}", NONE), [(0, HEBREW, true, true, 1, false)]);
}

#[test]
fn numbers_beside_right_to_left_text_are_at_level_2() {
    // t22: the numbers and the '-' between them one item at level 2; the
    // digits after the Arabic laid out right to left.
    let text = "123-52\u{64a}\u{64f}\u{633}\u{627}\u{648}\u{650}\u{64a}71.";
    assert_eq!(
        items_with(text, state(0)),
        [(0, NUMERIC, false, false, 2, false), (6, ARABIC, true, true, 1, false), (13, NUMERIC, false, true, 2, false), (15, PUNCTUATION, false, false, 0, false)]
    );
    // t481: "ש 123." — the number at 2, the full stop at the paragraph's 0.
    assert_eq!(items_with("\u{5e9} 123.", state(0)), [(0, HEBREW, true, true, 1, false), (2, NUMERIC, false, true, 2, false), (5, PUNCTUATION, false, false, 0, false)]);
    // t491, t541: a separator between digits joins them.
    assert_eq!(items_with("\u{5e9} 12.12", state(0)), [(0, HEBREW, true, true, 1, false), (2, NUMERIC, false, true, 2, false)]);
    assert_eq!(items_with("\u{5e9} 12+12", state(0)), [(0, HEBREW, true, true, 1, false), (2, NUMERIC, false, true, 2, false)]);
    // t511: after Latin the number is laid out left to right.
    assert_eq!(
        items_with("\u{5e9} ab.12", state(0)),
        [(0, HEBREW, true, true, 1, false), (1, LATIN, false, false, 0, false), (4, PUNCTUATION, false, false, 0, false), (5, NUMERIC, false, false, 2, false)]
    );
    // Left-to-right text alone: no levels at all.
    assert_eq!(items_with("abc 12", state(0)), [(0, LATIN, false, false, 0, false), (4, NUMERIC, false, false, 0, false)]);
}

#[test]
fn override_direction_keeps_every_item_at_the_paragraphs_level() {
    // t482: fOverrideDirection at level 0.
    assert_eq!(
        items_with("\u{5e9} 123.", state(1 << 5)),
        [(0, HEBREW, false, false, 0, true), (2, NUMERIC, false, true, 0, true), (5, PUNCTUATION, false, false, 0, true)]
    );
}

#[test]
fn merge_neutral_items_joins_neutrals_to_the_strong_text() {
    let merge = Controls { control: Some(1 << 24), state: Some(1) };
    // t2b2 / t2b3: "ABC-DEF ءأؤ" in a right-to-left paragraph.
    let text = "ABC-DEF \u{621}\u{623}\u{624}";
    assert_eq!(items_with(text, state(1)).iter().map(|i| (i.0, i.4)).collect::<Vec<_>>(), [(0, 2), (3, 2), (4, 2), (7, 1)]);
    assert_eq!(items_with(text, merge), [(0, LATIN, false, false, 2, false), (7, ARABIC, true, true, 1, false)]);
    // t62 / t63: "שלום." — the full stop joins the Hebrew.
    assert_eq!(items_with("\u{5e9}\u{5dc}\u{5d5}\u{5dd}.", state(1)).len(), 2);
    assert_eq!(items_with("\u{5e9}\u{5dc}\u{5d5}\u{5dd}.", merge), [(0, HEBREW, true, true, 1, false)]);
}

#[test]
fn legacy_bidi_class_makes_plus_and_minus_neutral() {
    assert_eq!(analyzer::bidi_strengths(&w("a+1 "), false), [2, 1, 1, 0]);
    assert_eq!(analyzer::bidi_strengths(&w("a+1 "), true), [2, 0, 1, 0]);
    // "1+2" after Hebrew in a left-to-right paragraph: '+' between two
    // European digits is one of them, as a legacy neutral it is not.
    let text = w("\u{5e9}1+2");
    assert_eq!(analyzer::bidi_resolve(&text, false, false).levels, [1, 2, 2, 2]);
    assert_eq!(analyzer::bidi_resolve(&text, false, true).levels, [1, 2, 1, 2]);
}

#[test]
fn digit_substitute_gives_the_languages_digits() {
    // uDefaultLanguage Arabic, fDigitSubstitute: the digits an Arabic
    // numeric item that ScriptShape draws with U+0660..U+0669.
    let arabic = Controls { control: Some(0x01), state: Some(1 << 8) };
    let items = itemize_with(&w("abc 123"), &arabic);
    assert_eq!(items.iter().map(|it| (it.pos, it.analysis.script())).collect::<Vec<_>>(), [(0, LATIN), (4, ARABIC_NUMERIC)]);
    assert!(items[1].analysis.digit_substitute());
    assert_eq!(substituted('1' as u32, items[1].analysis), 0x661);
    assert_eq!(substituted('1' as u32, items[0].analysis), '1' as u32);
    // English: European digits stay.
    let english = Controls { control: Some(0x09), state: Some(1 << 8) };
    assert_eq!(itemize_with(&w("abc 123"), &english)[1].analysis.script(), NUMERIC);
    // fContextDigits: the digits of the text before them (Thai), else
    // the default language's.
    let context = Controls { control: Some(0x09 | 1 << 16), state: Some(1 << 8) };
    let items = itemize_with(&w("\u{e01}\u{e02} 12"), &context);
    assert_eq!(items.last().unwrap().analysis.script(), THAI_NUMERIC);
    assert_eq!(substituted('2' as u32, items.last().unwrap().analysis), 0xE52);
    assert_eq!(language_digits(0x29), Some(PERSIAN));
    assert_eq!(native_zero(PERSIAN), Some(0x6F0));
}

/// A hidden prefix is not there for the items: salam with a prefix
/// before its lam is one Arabic item (the prefix alone would be an item
/// of its own between two), and a prefix that starts an item is in it.
#[test]
fn a_hidden_prefix_is_in_the_item_of_the_character_after_it() {
    let bidi = Controls { control: Some(0), state: Some(0) };
    let text = w("\u{633}&\u{644}\u{627}\u{645}");
    let (hidden, hotkey) = hotkey_prefixes(&text);
    assert_eq!(hotkey, Some(2));
    assert!(itemize_classes(&text, &bidi, None).len() > 1);
    let items = itemize_hidden(&text, &hidden, &bidi, None);
    assert_eq!(items.iter().map(|i| (i.pos, i.analysis.script(), i.analysis.rtl())).collect::<Vec<_>>(), [(0, ARABIC, true)]);
    let text = w("ab &\u{5e9}\u{5dc}");
    let (hidden, _) = hotkey_prefixes(&text);
    let items = itemize_hidden(&text, &hidden, &bidi, None);
    assert_eq!(items.last().map(|i| (i.pos, i.analysis.script())), Some((3, HEBREW)));
    // With nothing hidden: the text's own items.
    assert_eq!(itemize_hidden(&text, &[false; 6], &bidi, None).len(), itemize_classes(&text, &bidi, None).len());
}

#[test]
fn hotkey_prefixes_are_drawtexts() {
    assert_eq!(hotkey_prefixes(&w("&File")), (vec![true, false, false, false, false], Some(1)));
    // "&&" is a '&'; a '&' at the end is drawn.
    assert_eq!(hotkey_prefixes(&w("a&&b&")), (vec![false, true, false, false, false], None));
    // The first single prefix marks the hotkey; every prefix is hidden.
    assert_eq!(hotkey_prefixes(&w("&&&x&y")), (vec![true, false, true, false, true, false], Some(3)));
}

#[test]
fn logical_widths_given_become_the_clusters_advances() {
    let mut advances = vec![5, 5, 5];
    apply_logical_widths(&[0, 1, 2], &mut advances, false, &[20, 30, 40]);
    assert_eq!(advances, [20, 30, 40]);
    // A cluster of two characters (one glyph) takes both widths.
    let mut advances = vec![5, 5];
    apply_logical_widths(&[0, 0, 1], &mut advances, false, &[10, 10, 7]);
    assert_eq!(advances, [20, 7]);
    // A base and its mark: the difference on the base.
    let mut advances = vec![6, 0];
    apply_logical_widths(&[0, 0], &mut advances, false, &[4, 5]);
    assert_eq!(advances, [9, 0]);
    // Right to left: glyphs from the right.
    let mut advances = vec![5, 5];
    apply_logical_widths(&[1, 0], &mut advances, true, &[8, 9]);
    assert_eq!(advances, [9, 8]);
}

#[test]
fn raster_glyphs_are_drawn_as_their_characters_at_their_advances() {
    assert_eq!(raster_units(&[0x41, 0, 0x1F600], &[7, 3, 10]), (vec![0x41, 0x20, 0xD83D, 0xDE00], vec![7, 3, 10, 0]));
}

fn analyse_with(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, len: u32, flags: u32, width: i32, control: u32, state: u32, dx: u32) -> u32 {
    let hr = usp(ctx, memory, "ScriptStringAnalyse", &[hdc, 0x1000, len, len * 2 + 16, u32::MAX, flags, width as u32, control, state, dx, 0, 0, 0x800]);
    assert_eq!(hr, S_OK);
    memory.read_u32(0x800).unwrap()
}

fn string_width(ctx: &ApiContext, memory: &mut Sparse, ssa: u32) -> i32 {
    let size = usp(ctx, memory, "ScriptString_pSize", &[ssa]);
    memory.read_u32(size).unwrap() as i32
}

/// DrawText of `text` at (4, 8), single line, no clip (DrawTextA: what
/// a program's DrawTextW of Latin text comes to).
fn draw_text(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, text: &str) {
    for (i, v) in [4i32, 8, 300, 40].iter().enumerate() {
        let _ = memory.write_u32(0x980 + i as u32 * 4, *v as u32);
    }
    let _ = memory.write_bytes(0x3000, text.as_bytes());
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName("DrawTextA".into()), &[hdc, 0x3000, text.len() as u32, 0x980, 0x20 | 0x100], 0)
        .expect("DrawTextA handled");
}

#[test]
fn a_hotkey_string_hides_its_prefix_and_underlines_as_drawtext() {
    if !fonts_present() {
        return;
    }
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let (a, b) = (dc(&ctx, &mut memory), dc(&ctx, &mut memory));
    put_text(&mut memory, 0x1000, "File");
    let file = extent(&ctx, &mut memory, a, 4);
    let len = put_text(&mut memory, 0x1000, "&File");
    let amp_file = extent(&ctx, &mut memory, a, len);
    let plain = analyse_text(&ctx, &mut memory, b, len, SSA_GLYPHS, 0);
    assert_eq!(string_width(&ctx, &mut memory, plain), amp_file);
    for flags in [SSA_HOTKEY, SSA_HIDEHOTKEY, SSA_HOTKEYONLY] {
        let ssa = analyse_text(&ctx, &mut memory, b, len, SSA_GLYPHS | flags, 0);
        assert_eq!(string_width(&ctx, &mut memory, ssa), file, "{flags:#x}: the '&' has no width");
        let out = usp(&ctx, &mut memory, "ScriptString_pcOutChars", &[ssa]);
        assert_eq!(memory.read_u32(out), Some(len));
        assert_eq!(usp(&ctx, &mut memory, "ScriptStringCPtoX", &[ssa, 1, 0, 0x900]), S_OK);
        // The '&' and F are one cluster and share F's cell (Windows,
        // #829, run 50325078160: F at 5 of 10).
        let f = memory.read_u32(0x900).unwrap() as i32;
        assert_eq!(usp(&ctx, &mut memory, "ScriptStringCPtoX", &[ssa, 1, 1, 0x900]), S_OK);
        let end = memory.read_u32(0x900).unwrap() as i32;
        assert!(f > 0 && f == end / 2, "F is the right half of its cell: {f}..{end}");
        assert_eq!(usp(&ctx, &mut memory, "ScriptStringCPtoX", &[ssa, 0, 0, 0x900]), S_OK);
        assert_eq!(memory.read_u32(0x900), Some(0), "the '&' starts the line");
    }
    // SSA_HOTKEY: DrawTextW's pixels, its prefix underline included.
    let ssa = analyse_text(&ctx, &mut memory, b, len, SSA_GLYPHS | SSA_HOTKEY, 0);
    draw_text(&ctx, &mut memory, a, "&File");
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringOut", &[ssa, 4, 8, 0, 0, 0, 0, 0]), S_OK);
    let (pa, pb) = (pixels(&ctx, &mut memory, a), pixels(&ctx, &mut memory, b));
    assert_eq!(pa, pb);
    // SSA_HOTKEYONLY: the underline alone, one row.
    let (c, d) = (dc(&ctx, &mut memory), dc(&ctx, &mut memory));
    let ssa = analyse_text(&ctx, &mut memory, c, len, SSA_GLYPHS | SSA_HOTKEYONLY, 0);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringOut", &[ssa, 4, 8, 0, 0, 0, 0, 0]), S_OK);
    let only = pixels(&ctx, &mut memory, c);
    let rows: Vec<usize> = (0..40).filter(|&y| only[y * 320..(y + 1) * 320].iter().any(|&p| p != 0xFFFFFF)).collect();
    assert_eq!(rows.len(), 1, "{rows:?}");
    // …the row DrawText's underline is in.
    let inked: Vec<usize> = (0..pa.len()).filter(|&i| only[i] != 0xFFFFFF).collect();
    assert!(inked.iter().all(|&i| pa[i] != 0xFFFFFF));
    // SSA_HIDEHOTKEY: TextOutW's "File".
    let ssa = analyse_text(&ctx, &mut memory, d, len, SSA_GLYPHS | SSA_HIDEHOTKEY, 0);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringOut", &[ssa, 4, 8, 0, 0, 0, 0, 0]), S_OK);
    let (e, f) = (dc(&ctx, &mut memory), pixels(&ctx, &mut memory, d));
    put_text(&mut memory, 0x1000, "File");
    gdi(&ctx, &mut memory, "TextOutW", &[e, 4, 8, 0x1000, 4]);
    assert_eq!(pixels(&ctx, &mut memory, e), f);
}

/// SSA_FIT's shares as Windows gives them (#829, run 50305170450:
/// "Fit this line" in Segoe UI, advances 12 6 8 7 8 14 6 10 7 6 6 14 13).
#[test]
fn fit_widens_the_blanks_and_narrows_the_last_glyphs() {
    let advances = [12, 6, 8, 7, 8, 14, 6, 10, 7, 6, 6, 14, 13];
    let visattrs: Vec<u16> = "Fit this line".chars().map(|c| if c == ' ' { 0x14 } else { 0x12 }).collect();
    // 10 less: the last ten glyphs one less each.
    assert_eq!(justify(&visattrs, &advances, -10, 4), [12, 6, 8, 6, 7, 13, 5, 9, 6, 5, 5, 13, 12]);
    // 40 more: 20 to each space.
    assert_eq!(justify(&visattrs, &advances, 40, 4), [12, 6, 8, 27, 8, 14, 6, 10, 27, 6, 6, 14, 13]);
}

#[test]
fn fit_justifies_and_pidx_sets_the_widths() {
    if !fonts_present() {
        return;
    }
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let hdc = dc(&ctx, &mut memory);
    let len = put_text(&mut memory, 0x1000, "Fit this line");
    let natural = extent(&ctx, &mut memory, hdc, len);
    let wide = analyse_text(&ctx, &mut memory, hdc, len, SSA_GLYPHS | SSA_FIT, natural + 40);
    // ScriptString_pSize stays the string's own width; the logical
    // widths are the fitted ones (Windows, #829, runs 50305170450 and
    // 50312675457).
    assert_eq!(string_width(&ctx, &mut memory, wide), natural);
    let narrow = analyse_text(&ctx, &mut memory, hdc, len, SSA_GLYPHS | SSA_FIT, natural - 4);
    assert_eq!(string_width(&ctx, &mut memory, narrow), natural);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringGetLogicalWidths", &[narrow, 0xA00]), S_OK);
    let widths: Vec<i32> = (0..len).map(|i| memory.read_u32(0xA00 + i * 4).unwrap() as i32).collect();
    assert_eq!(widths.iter().sum::<i32>(), natural - 4);
    let (font, _) = ttfont::dc_font(&ctx, hdc).unwrap();
    // The last four glyphs a pixel less each.
    let own: Vec<i32> = "Fit this line".chars().map(|c| font.char_advance(c as u32)).collect();
    assert_eq!(widths.iter().zip(&own).map(|(w, o)| o - w).collect::<Vec<_>>(), [0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1]);
    // 40 wider: the blanks take three times the average advance each,
    // and every glyph but the last shares the rest (#865, `lpk::justified`).
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringGetLogicalWidths", &[wide, 0xA00]), S_OK);
    let widths: Vec<i32> = (0..len).map(|i| memory.read_u32(0xA00 + i * 4).unwrap() as i32).collect();
    let limit = 3 * (own[..12].iter().sum::<i32>() / 12);
    assert!(2 * limit < 40, "the blanks' limit {limit} is under what is asked");
    let wider = crate::win32::lpk::justified(&[2, 2, 2, 4, 2, 2, 2, 2, 4, 2, 2, 2, 2], &[], &own, 40);
    assert_eq!(widths, wider);
    assert_eq!(widths.iter().sum::<i32>(), natural + 40);
    let letters: i32 = [0, 1, 2, 4, 5, 6, 7, 9, 10, 11].iter().map(|&i| widths[i] - own[i]).sum();
    assert!(widths[3] - own[3] >= limit && letters > 0 && widths[12] == own[12], "{widths:?} from {own:?}");
    // piDx: the caller's widths.
    let len = put_text(&mut memory, 0x1000, "abc");
    for (i, v) in [20u32, 30, 40].iter().enumerate() {
        let _ = memory.write_u32(0x1800 + i as u32 * 4, *v);
    }
    let ssa = analyse_with(&ctx, &mut memory, hdc, len, SSA_GLYPHS, 0, 0, 0, 0x1800);
    assert_eq!(string_width(&ctx, &mut memory, ssa), 90);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringCPtoX", &[ssa, 2, 0, 0x900]), S_OK);
    assert_eq!(memory.read_u32(0x900), Some(50));
    // SSA_DZWG: a joiner shown, with a width.
    let len = put_text(&mut memory, 0x1000, "a\u{200d}b");
    let plain = analyse_text(&ctx, &mut memory, hdc, len, SSA_GLYPHS, 0);
    let shown = analyse_text(&ctx, &mut memory, hdc, len, SSA_GLYPHS | SSA_DZWG, 0);
    assert!(string_width(&ctx, &mut memory, shown) > string_width(&ctx, &mut memory, plain));
}

#[test]
fn analyse_takes_the_callers_control_and_state_but_ssa_rtls_level() {
    if !fonts_present() {
        return;
    }
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let hdc = dc(&ctx, &mut memory);
    let len = put_text(&mut memory, 0x1000, "ab אב");
    // uBidiLevel 1 in the state is not the paragraph's: "ab" stays left.
    let _ = memory.write_u32(0x1900, 0);
    let _ = memory.write_u32(0x1904, 1);
    let ssa = analyse_with(&ctx, &mut memory, hdc, len, SSA_GLYPHS | SSA_FALLBACK, 0, 0x1900, 0x1904, 0);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringCPtoX", &[ssa, 0, 0, 0x900]), S_OK);
    assert_eq!(memory.read_u32(0x900), Some(0));
    // SSA_RTL: the Hebrew first, "ab" at the right.
    let ssa = analyse_with(&ctx, &mut memory, hdc, len, SSA_GLYPHS | SSA_FALLBACK | SSA_RTL, 0, 0, 0, 0);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringCPtoX", &[ssa, 0, 0, 0x900]), S_OK);
    assert_ne!(memory.read_u32(0x900), Some(0));
}

#[test]
fn the_system_raster_font_is_measured_and_drawn_as_textoutw() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let (a, b) = (dc(&ctx, &mut memory), dc(&ctx, &mut memory));
    let system = gdi(&ctx, &mut memory, "GetStockObject", &[13]);
    gdi(&ctx, &mut memory, "SelectObject", &[a, system]);
    gdi(&ctx, &mut memory, "SelectObject", &[b, system]);
    assert!(!ttfont::is_truetype(&ctx, a), "the System font is a raster font");
    // (A program's TextOutW and GetTextExtentPoint32W of Latin text in a
    // raster font are the A calls.)
    let text = "System &Ok";
    let len = put_text(&mut memory, 0x1000, text);
    let _ = memory.write_bytes(0x3000, text.as_bytes());
    let ssa = analyse_text(&ctx, &mut memory, b, len, SSA_GLYPHS, 0);
    gdi(&ctx, &mut memory, "GetTextExtentPoint32A", &[a, 0x3000, len, 0x900]);
    let (ext_w, ext_h) = (memory.read_u32(0x900), memory.read_u32(0x904));
    let size = usp(&ctx, &mut memory, "ScriptString_pSize", &[ssa]);
    assert_eq!((memory.read_u32(size), memory.read_u32(size + 4)), (ext_w, ext_h), "GetTextExtentPoint32's size");
    assert_eq!(ext_h, Some(16), "the System font's cell");
    gdi(&ctx, &mut memory, "TextOutA", &[a, 4, 8, 0x3000, len]);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringOut", &[ssa, 4, 8, 0, 0, 0, 0, 0]), S_OK);
    let pa = pixels(&ctx, &mut memory, a);
    assert!(pa.iter().any(|&p| p != 0xFFFFFF));
    assert_eq!(pa, pixels(&ctx, &mut memory, b));
    // Its hotkey as DrawText's.
    let (c, d) = (dc(&ctx, &mut memory), dc(&ctx, &mut memory));
    gdi(&ctx, &mut memory, "SelectObject", &[c, system]);
    gdi(&ctx, &mut memory, "SelectObject", &[d, system]);
    let ssa = analyse_text(&ctx, &mut memory, d, len, SSA_GLYPHS | SSA_HOTKEY, 0);
    draw_text(&ctx, &mut memory, c, text);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringOut", &[ssa, 4, 8, 0, 0, 0, 0, 0]), S_OK);
    let pc = pixels(&ctx, &mut memory, c);
    // The underline: a row of ink a pixel under the baseline.
    let row = (8 + gfx::system_face().ascent + 1) as usize * 320;
    assert!(pc[row..row + 320].iter().filter(|&&p| p != 0xFFFFFF).count() >= 4, "the underline");
    assert_eq!(pc, pixels(&ctx, &mut memory, d));
}

/// (position, level, fRTL, fLayoutRTL) of each item.
fn item_places(text: &str, controls: Controls) -> Vec<(usize, u8, bool, bool)> {
    itemize_with(&w(text), &controls).into_iter().map(|it| (it.pos, it.analysis.level(), it.analysis.rtl(), it.analysis.layout_rtl())).collect()
}

/// Signs beside numbers and fDigitSubstitute's digits, as Windows
/// itemizes them (#851, run 50334625634, `items3` lines).
#[test]
fn signs_beside_numbers_and_substituted_digits_are_windows_items() {
    // A right-to-left paragraph: the sign is in the number's item.
    for text in ["12$", "$12", "12%"] {
        assert_eq!(item_places(text, state(1)), [(0, 2, false, true)], "{text}");
    }
    assert_eq!(item_places("a 12$", state(1)), [(0, 2, false, false), (2, 2, false, false)]);
    // After Hebrew in a left-to-right one.
    assert_eq!(item_places("\u{5d0} 12$", state(0)), [(0, 1, true, true), (2, 2, false, true)]);
    // A number at level 0 keeps its signs apart, and brackets always.
    assert_eq!(item_places("12$", state(0)).len(), 2);
    assert_eq!(item_places("12.5", state(0)).len(), 3);
    assert_eq!(item_places("(12)", state(1)).len(), 3);
    // fDigitSubstitute (Arabic, Egypt) in a left-to-right paragraph: the
    // digits at level 2, fLayoutRTL 0, their signs with them.
    let substitute = Controls { control: Some(0x0C01), state: Some(1 << 8) };
    for text in ["123", "12", "1", "12$", "$12", "12.5", "12%", "12-34"] {
        assert_eq!(item_places(text, substitute), [(0, 2, false, false)], "{text}");
    }
    // A space is no part of the digits' item.
    assert_eq!(item_places("abc 123", substitute), [(0, 0, false, false), (4, 2, false, false)]);
    assert_eq!(item_places("123 abc", substitute), [(0, 2, false, false), (3, 0, false, false)]);
    assert_eq!(item_places("abc 123 def", substitute), [(0, 0, false, false), (4, 2, false, false), (7, 0, false, false)]);
    assert_eq!(item_places("12 34", substitute), [(0, 2, false, false), (2, 0, false, false), (3, 2, false, false)]);
    assert_eq!(item_places("a 12$", substitute), [(0, 0, false, false), (2, 2, false, false)]);
    assert_eq!(item_places("(12)", substitute), [(0, 0, false, false), (1, 2, false, false), (3, 0, false, false)]);
    // Beside Hebrew the digits lay out right to left, as without it.
    assert_eq!(item_places("\u{5d0} 12", substitute), [(0, 1, true, true), (2, 2, false, true)]);
    // In a right-to-left paragraph: after Latin letters not.
    let substitute_rtl = Controls { control: Some(0x0C01), state: Some(1 << 8 | 1) };
    assert_eq!(item_places("123", substitute_rtl), [(0, 2, false, true)]);
    assert_eq!(item_places("abc 123", substitute_rtl), [(0, 2, false, false), (4, 2, false, false)]);
}

/// fNumericOverride's items as Windows gives them (#867, run
/// 50334625634, uspprobe's `items3` lines with numericoverride 1): each
/// text at a paragraph level, and its items' (position, level, fRTL,
/// fLayoutRTL).
#[test]
fn numeric_override_items_are_windows() {
    type Places = [(usize, u8, bool, bool)];
    let table: &[(&str, u16, &Places)] = &[
        ("abc 123", 0, &[(0, 0, false, false), (4, 0, false, false)]),
        ("abc 123", 1, &[(0, 2, false, false), (3, 1, true, true)]),
        ("123", 0, &[(0, 0, false, false)]),
        ("123", 1, &[(0, 1, true, true)]),
        ("123 abc", 0, &[(0, 0, false, false), (4, 0, false, false)]),
        ("123 abc", 1, &[(0, 1, true, true), (4, 2, false, false)]),
        ("abc 123 def", 0, &[(0, 0, false, false), (4, 0, false, false), (8, 0, false, false)]),
        ("abc 123 def", 1, &[(0, 2, false, false), (3, 1, true, true), (8, 2, false, false)]),
        ("\u{5d0} 123", 0, &[(0, 1, true, true), (1, 0, false, false)]),
        ("\u{5d0} 123", 1, &[(0, 1, true, true), (2, 1, true, true)]),
        ("\u{5d0} 12", 0, &[(0, 1, true, true), (1, 0, false, false)]),
        ("\u{5d0} 12", 1, &[(0, 1, true, true), (2, 1, true, true)]),
        ("12 \u{5d0}", 0, &[(0, 0, false, false), (3, 1, true, true)]),
        ("12 \u{5d0}", 1, &[(0, 1, true, true), (3, 1, true, true)]),
        ("\u{5d0} 12 \u{5d1}", 0, &[(0, 1, true, true), (1, 0, false, false), (5, 1, true, true)]),
        ("\u{5d0} 12 \u{5d1}", 1, &[(0, 1, true, true), (2, 1, true, true), (5, 1, true, true)]),
        ("a 12", 0, &[(0, 0, false, false), (2, 0, false, false)]),
        ("a 12", 1, &[(0, 2, false, false), (1, 1, true, true)]),
        ("12$", 0, &[(0, 0, false, false), (2, 0, false, false)]),
        ("12$", 1, &[(0, 1, true, true), (2, 1, true, true)]),
        ("$12", 0, &[(0, 0, false, false), (1, 0, false, false)]),
        ("$12", 1, &[(0, 1, true, true), (1, 1, true, true)]),
        ("12 34", 0, &[(0, 0, false, false)]),
        ("12 34", 1, &[(0, 1, true, true)]),
        ("a 12$", 0, &[(0, 0, false, false), (2, 0, false, false), (4, 0, false, false)]),
        ("a 12$", 1, &[(0, 2, false, false), (1, 1, true, true), (4, 1, true, true)]),
        ("12.5", 0, &[(0, 0, false, false), (2, 0, false, false), (3, 0, false, false)]),
        ("12.5", 1, &[(0, 1, true, true), (2, 1, true, true), (3, 1, true, true)]),
        ("12%", 0, &[(0, 0, false, false), (2, 0, false, false)]),
        ("12%", 1, &[(0, 1, true, true), (2, 1, true, true)]),
        ("\u{5d0} 12$", 0, &[(0, 1, true, true), (1, 0, false, false), (4, 0, false, false)]),
        ("\u{5d0} 12$", 1, &[(0, 1, true, true), (2, 1, true, true), (4, 1, true, true)]),
        ("\u{5d0}12", 0, &[(0, 1, true, true), (1, 0, false, false)]),
        ("\u{5d0}12", 1, &[(0, 1, true, true), (1, 1, true, true)]),
        ("12", 0, &[(0, 0, false, false)]),
        ("12", 1, &[(0, 1, true, true)]),
        ("1", 0, &[(0, 0, false, false)]),
        ("1", 1, &[(0, 1, true, true)]),
        ("\u{5d0}\u{61c}12", 0, &[(0, 1, true, true), (1, 1, true, true), (2, 0, false, false)]),
        ("\u{5d0}\u{61c}12", 1, &[(0, 1, true, true), (1, 1, true, true)]),
        ("\u{61c}", 0, &[(0, 1, true, true)]),
        ("\u{61c}", 1, &[(0, 1, true, true)]),
        ("\u{633}\u{61c}", 0, &[(0, 1, true, true)]),
        ("\u{633}\u{61c}", 1, &[(0, 1, true, true)]),
        ("a\u{61c}b", 0, &[(0, 0, false, false), (1, 1, true, true), (2, 0, false, false)]),
        ("a\u{61c}b", 1, &[(0, 2, false, false), (1, 1, true, true), (2, 2, false, false)]),
        ("\u{633} 12", 0, &[(0, 1, true, true), (1, 0, false, false)]),
        ("\u{633} 12", 1, &[(0, 1, true, true)]),
        ("\u{633}12", 0, &[(0, 1, true, true), (1, 0, false, false)]),
        ("\u{633}12", 1, &[(0, 1, true, true)]),
        ("12 \u{633}", 0, &[(0, 0, false, false), (3, 1, true, true)]),
        ("12 \u{633}", 1, &[(0, 1, true, true)]),
        ("\u{5d0}\u{2067}1\u{2069}\u{5d1}", 0, &[(0, 1, true, true), (1, 0, false, false), (4, 1, true, true)]),
        ("\u{5d0}\u{2067}1\u{2069}\u{5d1}", 1, &[(0, 1, true, true), (1, 2, false, false), (2, 1, true, true), (3, 2, false, false), (4, 1, true, true)]),
        ("\u{5d0}\u{2067}12 a\u{2069}\u{5d1}", 0, &[(0, 1, true, true), (1, 0, false, false), (7, 1, true, true)]),
        ("\u{5d0}\u{2067}12 a\u{2069}\u{5d1}", 1, &[(0, 1, true, true), (1, 2, false, false), (2, 1, true, true), (5, 2, false, false), (7, 1, true, true)]),
        ("\u{2067}12\u{2069}", 0, &[(0, 0, false, false), (1, 0, false, false), (3, 0, false, false)]),
        ("\u{2067}12\u{2069}", 1, &[(0, 2, false, false), (1, 1, true, true), (3, 2, false, false)]),
        ("a\u{2067}12\u{2069}b", 0, &[(0, 0, false, false), (2, 0, false, false), (4, 0, false, false)]),
        ("a\u{2067}12\u{2069}b", 1, &[(0, 2, false, false), (2, 1, true, true), (4, 2, false, false)]),
        ("\u{5d0} 12 34 \u{5d1}", 0, &[(0, 1, true, true), (1, 0, false, false), (8, 1, true, true)]),
        ("\u{5d0} 12 34 \u{5d1}", 1, &[(0, 1, true, true), (2, 1, true, true), (8, 1, true, true)]),
        ("\u{5d0} 1+2 \u{5d1}", 0, &[(0, 1, true, true), (1, 0, false, false), (3, 0, false, false), (4, 0, false, false), (6, 1, true, true)]),
        ("\u{5d0} 1+2 \u{5d1}", 1, &[(0, 1, true, true), (2, 1, true, true), (3, 1, true, true), (4, 1, true, true), (6, 1, true, true)]),
        ("\u{5d0} 12,5 \u{5d1}", 0, &[(0, 1, true, true), (1, 0, false, false), (4, 0, false, false), (5, 0, false, false), (7, 1, true, true)]),
        ("\u{5d0} 12,5 \u{5d1}", 1, &[(0, 1, true, true), (2, 1, true, true), (4, 1, true, true), (5, 1, true, true), (7, 1, true, true)]),
        ("12 a", 0, &[(0, 0, false, false), (3, 0, false, false)]),
        ("12 a", 1, &[(0, 1, true, true), (3, 2, false, false)]),
        ("12 \u{5d0} 34", 0, &[(0, 0, false, false), (3, 1, true, true), (4, 0, false, false)]),
        ("12 \u{5d0} 34", 1, &[(0, 1, true, true), (3, 1, true, true), (5, 1, true, true)]),
        ("\u{661}\u{662}", 0, &[(0, 2, false, true)]),
        ("\u{661}\u{662}", 1, &[(0, 2, false, true)]),
        ("a \u{661}\u{662}", 0, &[(0, 0, false, false), (2, 2, false, true)]),
        ("a \u{661}\u{662}", 1, &[(0, 2, false, false), (1, 1, true, true), (2, 2, false, true)]),
        ("\u{5d0} \u{661}\u{662}", 0, &[(0, 1, true, true), (2, 2, false, true)]),
        ("\u{5d0} \u{661}\u{662}", 1, &[(0, 1, true, true), (2, 2, false, true)]),
        ("12-34", 0, &[(0, 0, false, false), (2, 0, false, false), (3, 0, false, false)]),
        ("12-34", 1, &[(0, 1, true, true), (2, 1, true, true), (3, 1, true, true)]),
        ("(12)", 0, &[(0, 0, false, false), (1, 0, false, false), (3, 0, false, false)]),
        ("(12)", 1, &[(0, 1, true, true), (1, 1, true, true), (3, 1, true, true)]),
    ];
    let mut wrong = Vec::new();
    for &(text, level, expected) in table {
        let got = item_places(text, Controls { control: Some(1 << 22), state: Some(level) });
        if got != expected {
            wrong.push(format!("{:?} level {level}: {got:?}, Windows {expected:?}", text.escape_unicode().to_string()));
        }
    }
    assert!(wrong.is_empty(), "{} of {} differ:\n{}", wrong.len(), table.len(), wrong.join("\n"));
}

/// Letters with a combining mark are an item apart from the letters
/// after them (#868, run 50362900312, `items3` lines of the mark texts):
/// each text at a paragraph level and its items' (position, level).
#[test]
fn letters_with_a_mark_are_items_of_their_own_as_on_windows() {
    let table: &[(&str, u16, &[(usize, u8)])] = &[
        ("x\u{301}", 0, &[(0, 0)]), // x acute
        ("x\u{301}", 1, &[(0, 2)]), // x acute
        ("ab x\u{301} cd", 0, &[(0, 0), (3, 0), (6, 0)]), // ab x acute cd
        ("ab x\u{301} cd", 1, &[(0, 2), (3, 2), (6, 2)]), // ab x acute cd
        ("abx\u{301}cd", 0, &[(0, 0), (4, 0)]), // abx acute cd
        ("abx\u{301}cd", 1, &[(0, 2), (4, 2)]), // abx acute cd
        ("x\u{301}y", 0, &[(0, 0), (2, 0)]), // x acute y
        ("x\u{301}y", 1, &[(0, 2), (2, 2)]), // x acute y
        ("ab\u{301}", 0, &[(0, 0)]), // ab acute
        ("ab\u{301}", 1, &[(0, 2)]), // ab acute
        ("\u{e9}", 0, &[(0, 0)]), // e-acute
        ("\u{e9}", 1, &[(0, 2)]), // e-acute
        ("ab \u{e9} cd", 0, &[(0, 0)]), // ab e-acute cd
        ("ab \u{e9} cd", 1, &[(0, 2)]), // ab e-acute cd
        ("\u{436}\u{301}", 0, &[(0, 0)]), // zhe acute
        ("\u{436}\u{301}", 1, &[(0, 2)]), // zhe acute
        ("ab \u{436}\u{301} cd", 0, &[(0, 0), (3, 0), (6, 0)]), // ab zhe acute cd
        ("ab \u{436}\u{301} cd", 1, &[(0, 2), (3, 2), (6, 2)]), // ab zhe acute cd
        ("\u{3b1}\u{301}", 0, &[(0, 0)]), // alpha acute
        ("\u{3b1}\u{301}", 1, &[(0, 2)]), // alpha acute
        ("1\u{301}", 0, &[(0, 0)]), // 1 acute
        ("1\u{301}", 1, &[(0, 2)]), // 1 acute
        (" \u{301}", 0, &[(0, 0)]), // space acute
        (" \u{301}", 1, &[(0, 2)]), // space acute
        ("\u{301}", 0, &[(0, 0)]), // acute
        ("\u{301}", 1, &[(0, 2)]), // acute
        ("\u{301}a", 0, &[(0, 0), (1, 0)]), // acute a
        ("\u{301}a", 1, &[(0, 2), (1, 2)]), // acute a
        ("a\u{301}\u{301}b", 0, &[(0, 0), (3, 0)]), // a acute acute b
        ("a\u{301}\u{301}b", 1, &[(0, 2), (3, 2)]), // a acute acute b
        ("a\u{301}b\u{301}c", 0, &[(0, 0), (4, 0)]), // a acute b acute c
        ("a\u{301}b\u{301}c", 1, &[(0, 2), (4, 2)]), // a acute b acute c
        ("a\u{301} b\u{301}", 0, &[(0, 0)]), // a acute space b acute
        ("a\u{301} b\u{301}", 1, &[(0, 2)]), // a acute space b acute
        ("x\u{301} \u{5d0}", 0, &[(0, 0), (3, 1)]), // x acute space alef
        ("x\u{301} \u{5d0}", 1, &[(0, 2), (2, 1)]), // x acute space alef
        ("\u{5d0} x\u{301}", 0, &[(0, 1), (1, 0)]), // alef space x acute
        ("\u{5d0} x\u{301}", 1, &[(0, 1), (2, 2)]), // alef space x acute
        ("a\u{200d}b", 0, &[(0, 0)]), // a ZWJ b
        ("a\u{200d}b", 1, &[(0, 2)]), // a ZWJ b
        ("a\u{301}12", 0, &[(0, 0), (2, 0)]), // a acute 12
        ("a\u{301}12", 1, &[(0, 2), (2, 2)]), // a acute 12
        ("12a\u{301}", 0, &[(0, 0), (2, 0)]), // 12 a acute
        ("12a\u{301}", 1, &[(0, 2), (2, 2)]), // 12 a acute
        ("a.\u{301}", 0, &[(0, 0), (1, 0)]), // a dot acute
        ("a.\u{301}", 1, &[(0, 2), (1, 2)]), // a dot acute
        ("a\u{20dd}b", 0, &[(0, 0), (2, 0)]), // a enclosing circle b
        ("a\u{20dd}b", 1, &[(0, 2), (2, 2)]), // a enclosing circle b
        ("a\u{483}b", 0, &[(0, 0)]), // a titlo b
        ("a\u{483}b", 1, &[(0, 2)]), // a titlo b
        ("\u{436}\u{483}", 0, &[(0, 0), (1, 0)]), // zhe titlo
        ("\u{436}\u{483}", 1, &[(0, 2), (1, 2)]), // zhe titlo
        ("a\u{5b0}b", 0, &[(0, 0), (1, 1), (2, 0)]), // a sheva b
        ("a\u{5b0}b", 1, &[(0, 2), (1, 1), (2, 2)]), // a sheva b
        ("a\u{64e}b", 0, &[(0, 0), (2, 0)]), // a fatha b
        ("a\u{64e}b", 1, &[(0, 2), (2, 2)]), // a fatha b
        ("abcx\u{301}", 0, &[(0, 0)]), // abcx acute
        ("abcx\u{301}", 1, &[(0, 2)]), // abcx acute
        ("x\u{301}abc", 0, &[(0, 0), (2, 0)]), // x acute abc
        ("x\u{301}abc", 1, &[(0, 2), (2, 2)]), // x acute abc
        ("a b\u{301}", 0, &[(0, 0), (2, 0)]), // a space b acute
        ("a b\u{301}", 1, &[(0, 2), (2, 2)]), // a space b acute
        ("a\u{fe20}b", 0, &[(0, 0), (2, 0)]), // a half mark b
        ("a\u{fe20}b", 1, &[(0, 2), (2, 2)]), // a half mark b
        ("a\u{1dc0}b", 0, &[(0, 0), (2, 0)]), // a 1dc0 b
        ("a\u{1dc0}b", 1, &[(0, 2), (2, 2)]), // a 1dc0 b
        ("ab", 0, &[(0, 0)]), // ab
        ("ab", 1, &[(0, 2)]), // ab
        ("a b", 0, &[(0, 0)]), // a b
        ("a b", 1, &[(0, 2)]), // a b
        ("\u{436}", 0, &[(0, 0)]), // zhe
        ("\u{436}", 1, &[(0, 2)]), // zhe
        ("a\u{436}", 0, &[(0, 0), (1, 0)]), // a zhe
        ("a\u{436}", 1, &[(0, 2), (1, 2)]), // a zhe
        ("a\u{436}\u{301}", 0, &[(0, 0), (1, 0)]), // a zhe acute
        ("a\u{436}\u{301}", 1, &[(0, 2), (1, 2)]), // a zhe acute
    ];
    let mut wrong = Vec::new();
    for &(text, level, expected) in table {
        let got: Vec<(usize, u8)> = itemize_with(&w(text), &state(level)).into_iter().map(|it| (it.pos, it.analysis.level())).collect();
        if got != expected {
            wrong.push(format!("{:?} level {level}: {got:?}, Windows {expected:?}", text.escape_unicode().to_string()));
        }
    }
    assert!(wrong.is_empty(), "{} of {} differ:\n{}", wrong.len(), table.len(), wrong.join("\n"));
}

/// One line of ScriptItemize's answer on Windows: the text, the
/// paragraph's level (None: no SCRIPT_CONTROL and SCRIPT_STATE), and
/// each item's (position, Windows' script number, level).
type MarkRow = (Vec<u16>, Option<u16>, Vec<(usize, u16, u8)>);

/// The rows of `testdata/marks-windows.txt` (uspprobe's `items3 marks5`
/// lines of run 50468559694, its `marks6` and `markclass` lines of run
/// 50469329291; Windows Server 2025 10.0.26100.34034) and of
/// `testdata/joiners912-windows.txt` (its `marks9` lines of run
/// 50482272516: joiners before marks).
fn mark_rows() -> Vec<(String, MarkRow)> {
    let hex = |s: &str| s.split(' ').map(|h| u16::from_str_radix(h, 16).unwrap()).collect::<Vec<u16>>();
    // "[0 73 2] [2 5 2]": position, script, level.
    let triples = |s: &str| -> Vec<(usize, u16, u8)> {
        s.split('[')
            .skip(1)
            .map(|item| {
                let mut n = item.trim().trim_end_matches(']').split(' ').map(|v| v.parse::<u32>().unwrap());
                (n.next().unwrap() as usize, n.next().unwrap() as u16, n.next().unwrap() as u8)
            })
            .collect()
    };
    // " level0 [..] level1 [..] nocontrol [..]" of one text.
    let modes = |name: &str, text: &[u16], s: &str, out: &mut Vec<(String, MarkRow)>| {
        let (l0, rest) = s.trim().strip_prefix("level0").unwrap().split_once("level1").unwrap();
        let (l1, none) = rest.split_once("nocontrol").unwrap();
        for (level, items) in [(Some(0), l0), (Some(1), l1), (None, none)] {
            out.push((name.to_string(), (text.to_vec(), level, triples(items))));
        }
    };
    let mut out = Vec::new();
    for line in include_str!("testdata/marks-windows.txt").lines().chain(include_str!("testdata/joiners912-windows.txt").lines()) {
        if let Some(rest) = line.strip_prefix("items3 marks5 ") {
            // "NAME (HEX) control level 1 substitute 0 numericoverride 0: hr=00000000 [0 script 73 level 2 rtl 0 ...] ..."
            let (name, rest) = rest.split_once(" (").unwrap();
            let (text, rest) = rest.split_once(") ").unwrap();
            let (how, items) = rest.split_once(": hr=00000000").unwrap();
            let level = if how.starts_with("no control") { None } else { Some(u16::from(how.contains("level 1"))) };
            let items = items
                .split('[')
                .skip(1)
                .map(|item| {
                    let words: Vec<&str> = item.split(' ').collect();
                    (words[0].parse().unwrap(), words[2].parse().unwrap(), words[4].parse().unwrap())
                })
                .collect();
            out.push((name.to_string(), (hex(text), level, items)));
        } else if let Some(rest) = line.strip_prefix("marks6 ").or(line.strip_prefix("marks9 ")) {
            let (name, rest) = rest.split_once(" (").unwrap();
            let (text, rest) = rest.split_once("):").unwrap();
            modes(name, &hex(text), rest, &mut out);
        } else if let Some(rest) = line.strip_prefix("markclass ") {
            let (code, rest) = rest.split_once(": a_b").unwrap();
            let c = u16::from_str_radix(code, 16).unwrap();
            let (a_b, rest) = rest.split_once(" alone").unwrap();
            let (alone, rest) = rest.split_once(" space_").unwrap();
            let (space, rest) = rest.split_once(" 1_").unwrap();
            let (one, zhe) = rest.split_once(" zhe_zhe").unwrap();
            modes(&format!("a {code} b"), &[0x61, c, 0x62], a_b, &mut out);
            modes(code, &[c], alone, &mut out);
            modes(&format!("space {code}"), &[0x20, c], space, &mut out);
            modes(&format!("1 {code}"), &[0x31, c], one, &mut out);
            modes(&format!("zhe {code} zhe"), &[0x436, c, 0x436], zhe, &mut out);
        }
    }
    out
}

/// The rest of the marks' items (#889), every row Windows answered
/// (`mark_rows`): the items' positions and levels, which of them have
/// the marked item's own script (Windows' 73, `DIACRITICAL` here), and
/// for the Latin, Cyrillic, Hebrew and Arabic ones their script.
#[test]
fn the_marks_items_scripts_and_levels_are_windows() {
    // Windows' numbers of the scripts OTW numbers otherwise.
    let script_of = |windows: u16| match windows {
        5 => Some(LATIN),
        8 => Some(CYRILLIC),
        24 => Some(HEBREW),
        26 => Some(ARABIC),
        73 => Some(DIACRITICAL),
        _ => None,
    };
    // (Among them #912's: the Arabic signs that are no marks, U+A673
    // and U+FE2E, code points Windows has no script for, a mark of
    // Devanagari, Thai, Han or kana alone in a right-to-left paragraph,
    // a variation selector with nothing before it, and joiners before
    // marks.)
    let rows = mark_rows();
    assert_eq!(rows.len(), 9129 + 28 * 3);
    let mut wrong = Vec::new();
    let mut checked = 0;
    for (name, (text, level, expected)) in &rows {
        checked += 1;
        let controls = level.map_or(NONE, state);
        let got = itemize_with(text, &controls);
        let same = got.len() == expected.len()
            && got.iter().zip(expected).all(|(it, &(pos, script, lvl))| {
                it.pos == pos && it.analysis.level() == lvl && (it.analysis.script() == DIACRITICAL) == (script == 73) && script_of(script).is_none_or(|s| s == it.analysis.script())
            });
        if !same {
            let got: Vec<(usize, u16, u8)> = got.iter().map(|it| (it.pos, it.analysis.script(), it.analysis.level())).collect();
            wrong.push(format!("{name} {level:?}: {got:?}, Windows {expected:?}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {checked} differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// ScriptItemizeOpenType's items of the marks' texts (#911), every row
/// Windows answered (run 50482272516, uspprobe's `tags9` lines): each
/// item's position, level and direction, its script where OTW numbers
/// Windows' one, and its OpenType tag.
#[test]
fn script_itemize_open_types_marks_are_windows() {
    let script_of = |windows: u16| match windows {
        1 => Some(CR),
        2 => Some(PUNCTUATION),
        3 => Some(PUNCTUATION2),
        4 => Some(NUMERIC),
        5 => Some(LATIN),
        7 => Some(GREEK),
        8 => Some(CYRILLIC),
        9 => Some(ARMENIAN),
        10 => Some(GEORGIAN),
        23 => Some(CONTROL),
        24 => Some(HEBREW),
        26 => Some(ARABIC),
        27 => Some(ARABIC_NUMERIC),
        30 => Some(SYRIAC),
        31 => Some(THAI),
        34 => Some(DEVANAGARI),
        66 => Some(THAANA),
        73 => Some(DIACRITICAL),
        93 => Some(VARIATION_SELECTOR),
        _ => None,
    };
    let mut wrong = Vec::new();
    let mut checked = 0;
    // (And #950's variation selectors, run 50498365137.)
    let selectors = include_str!("testdata/vs950-windows.txt").lines();
    for line in include_str!("testdata/tags911-windows.txt").lines().chain(selectors) {
        // "tags9 NAME (HEX) level L: hr=00000000 [0 script 5 level 2 rtl 0 tag latn] ..."
        let Some(line) = line.strip_prefix("tags9 ") else { continue };
        let (name, rest) = line.split_once(" (").unwrap();
        let (text, rest) = rest.split_once(") level ").unwrap();
        let (level, items) = rest.split_once(": hr=00000000").unwrap();
        let text: Vec<u16> = text.split(' ').map(|h| u16::from_str_radix(h, 16).unwrap()).collect();
        let level: u16 = level.parse().unwrap();
        let expected: Vec<(usize, u16, u8, bool, String)> = items
            .split('[')
            .skip(1)
            .map(|item| {
                let w: Vec<&str> = item.trim().trim_end_matches(']').split(' ').collect();
                (w[0].parse().unwrap(), w[2].parse().unwrap(), w[4].parse().unwrap(), w[6] == "1", w[8].replace('-', "\0"))
            })
            .collect();
        checked += 1;
        let got = itemize_open_type(&text, &state(level));
        let same = got.len() == expected.len()
            && got.iter().zip(&expected).all(|(it, (pos, script, lvl, rtl, tag))| {
                let known = script_of(*script);
                it.pos == *pos && it.analysis.level() == *lvl && it.analysis.rtl() == *rtl && known.is_none_or(|s| s == it.analysis.script() && item_tag(s) == tag.as_bytes())
            });
        if !same {
            let got: Vec<(usize, u16, u8, bool)> = got.iter().map(|it| (it.pos, it.analysis.script(), it.analysis.level(), it.analysis.rtl())).collect();
            wrong.push(format!("{name} {level}: {got:?}, Windows {expected:?}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {checked} differ:\n{}", wrong.len(), wrong.join("\n"));
    assert_eq!(checked, 758);
}

/// A variation selector (and U+0301) after a control character, as
/// Windows' ScriptItemize itemizes it with a SCRIPT_CONTROL and a
/// SCRIPT_STATE at paragraph levels 0 and 1 (#988, run 50504287109,
/// `testdata/vs988-windows.txt`): each item's position, script (where
/// OTW numbers Windows' one), level, fRTL and fOverrideDirection.
#[test]
fn a_selector_after_a_control_character_is_itemized_as_on_windows() {
    let script_of = |windows: u32| match windows {
        5 => Some(LATIN),
        23 => Some(CONTROL),
        24 => Some(HEBREW),
        26 => Some(ARABIC),
        73 => Some(DIACRITICAL),
        93 => Some(VARIATION_SELECTOR),
        _ => None,
    };
    let mut wrong = Vec::new();
    let mut checked = 0;
    for line in include_str!("testdata/vs988-windows.txt").lines() {
        // "vs979 NAME (HEX) level L: [0 script 23 level 0 rtl 0 override 0] ..."
        let Some(line) = line.strip_prefix("vs979 ") else { continue };
        let (name, rest) = line.split_once(" (").unwrap();
        let (text, rest) = rest.split_once(") level ").unwrap();
        let (level, items) = rest.split_once(':').unwrap();
        let text: Vec<u16> = text.split(' ').map(|h| u16::from_str_radix(h, 16).unwrap()).collect();
        let level: u16 = level.parse().unwrap();
        let expected: Vec<Vec<u32>> = items.split('[').skip(1).map(|item| item.split(|c: char| !c.is_ascii_digit()).filter_map(|v| v.parse().ok()).collect()).collect();
        let got = itemize_with(&text, &state(level));
        checked += 1;
        let same = got.len() == expected.len()
            && got.iter().zip(&expected).all(|(it, w)| {
                it.pos as u32 == w[0] && script_of(w[1]).is_none_or(|s| s == it.analysis.script()) && u32::from(it.analysis.level()) == w[2] && u32::from(it.analysis.rtl()) == w[3] && u32::from(it.analysis.override_direction()) == w[4]
            });
        if !same {
            let got: Vec<(usize, u16, u8, bool, bool)> = got.iter().map(|it| (it.pos, it.analysis.script(), it.analysis.level(), it.analysis.rtl(), it.analysis.override_direction())).collect();
            wrong.push(format!("{name} {level}: {got:?}, Windows {items}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {checked} differ:\n{}", wrong.len(), wrong.join("\n"));
    assert_eq!(checked, 210);
}

/// The symbols are a script of their own (#983): "a", the character,
/// "b" as Windows' ScriptItemize itemizes it with no SCRIPT_CONTROL and
/// with fMergeNeutralItems (run 50504287109, `testdata/
/// symbol983-windows.txt`: the 2222 characters of the BMP whose item is
/// Windows' script 88, general punctuation, letterlike symbols, arrows,
/// operators, technical symbols, box drawing, shapes and dingbats):
/// where the items start, and script 88 as OTW's `SYMBOL`, which stays
/// an item of its own with the flag too ("Ty" U+2019 is two items either
/// way, where "Ty." is one with it).
#[test]
fn symbols_are_items_of_their_own_with_neutrals_merged_too() {
    let mut wrong = Vec::new();
    let mut checked = 0;
    for line in include_str!("testdata/symbol983-windows.txt").lines() {
        // "q979 2019 plain 0:5 1:88 2:5 merge 0:5 1:88 2:5"
        let Some(rest) = line.strip_prefix("q979 ") else { continue };
        let (code, rest) = rest.split_once(" plain ").unwrap();
        let (plain, merge) = rest.split_once(" merge ").unwrap();
        let code = u16::from_str_radix(code, 16).unwrap();
        let text = [0x61, code, 0x62];
        for (name, windows, controls) in [("plain", plain, Controls::default()), ("merge", merge, Controls { control: Some(1 << 24), state: None })] {
            let items: Vec<(usize, u32)> = windows.split(' ').map(|item| item.split_once(':').unwrap()).map(|(p, s)| (p.parse().unwrap(), s.parse().unwrap())).collect();
            let got = itemize_with(&text, &controls);
            checked += 1;
            let same = got.len() == items.len() && got.iter().zip(&items).all(|(it, &(pos, s))| it.pos == pos && (s == 88) == (it.analysis.script() == SYMBOL));
            if !same {
                let got: Vec<(usize, u16)> = got.iter().map(|it| (it.pos, it.analysis.script())).collect();
                wrong.push(format!("U+{code:04X} {name}: {got:?}, Windows {windows}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {checked} differ:\n{}", wrong.len(), wrong.join("\n"));
    assert_eq!(checked, 2 * 2222);
}

/// #1002: ScriptItemize of "a", each character of U+0020 to U+02FF and
/// U+2000 to U+2BFF (and each other BMP character of scripts 0, 23 and
/// 195), "b", with no SCRIPT_CONTROL and with
/// fMergeNeutralItems and no SCRIPT_STATE, as Windows Server 2025 makes
/// it (run 50509428693, items979.c's `q979` lines): the same items, and
/// each of Windows' script numbers always one of OTW's (the Latin
/// letters' 5 LATIN, the symbols' 88 SYMBOL, the control script's 23
/// CONTROL, the unassigned code points' 0 UNDEFINED, the emoji's 195
/// EMOJI).
#[test]
fn items_between_letters_are_windows_plain_and_merged() {
    let mut wrong = Vec::new();
    let mut checked = 0;
    let mut map: std::collections::BTreeMap<u32, u16> = [(5, LATIN), (88, SYMBOL), (23, CONTROL), (0, UNDEFINED), (195, EMOJI)].into_iter().collect();
    for line in include_str!("testdata/items1002-windows.txt").lines() {
        // "q979 2139 plain 0:5 1:195 2:5 merge 0:5 1:195 2:5"
        let Some(rest) = line.strip_prefix("q979 ") else { continue };
        let (code, rest) = rest.split_once(" plain ").unwrap();
        let (plain, merge) = rest.split_once(" merge ").unwrap();
        let code = u16::from_str_radix(code, 16).unwrap();
        let text = [0x61, code, 0x62];
        for (name, windows, controls) in [("plain", plain, Controls::default()), ("merge", merge, Controls { control: Some(1 << 24), state: None })] {
            let items: Vec<(usize, u32)> = windows.split(' ').map(|item| item.split_once(':').unwrap()).map(|(p, s)| (p.parse().unwrap(), s.parse().unwrap())).collect();
            let got = itemize_with(&text, &controls);
            checked += 1;
            let same = got.len() == items.len()
                && got.iter().zip(&items).all(|(it, &(pos, s))| it.pos == pos && *map.entry(s).or_insert(it.analysis.script()) == it.analysis.script());
            if !same {
                let got: Vec<(usize, u16)> = got.iter().map(|it| (it.pos, it.analysis.script())).collect();
                wrong.push(format!("U+{code:04X} {name}: {got:?}, Windows {windows}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {checked} differ:\n{}", wrong.len(), wrong.join("\n"));
    assert_eq!(checked, 2 * 5186);
    // ScriptItemizeOpenType's tags: `latn` for the symbols and the
    // emoji, none for the unassigned and the control script; script
    // 195's SCRIPT_PROPERTIES those of script 88 (run 50510770440,
    // items979.c's `e1002` lines).
    assert_eq!(item_tag(SYMBOL), *b"latn");
    assert_eq!(item_tag(EMOJI), *b"latn");
    assert_eq!(item_tag(UNDEFINED), [0; 4]);
    assert_eq!(item_tag(CONTROL), [0; 4]);
    assert_eq!(properties(EMOJI), [0, 0, 0x1A, 0, 0, 0, 0, 0]);
    assert_eq!(properties(SYMBOL), properties(EMOJI));
    // No two of Windows' scripts are one of OTW's.
    let mut ours: Vec<u16> = map.values().copied().collect();
    ours.sort_unstable();
    ours.dedup();
    assert_eq!(ours.len(), map.len(), "{map:?}");
}

/// #1002 and #1012: fMergeNeutralItems merges punctuation and digits into
/// the letters' item where Windows does, with no SCRIPT_STATE and within
/// each level with one; and a mark makes the run of its character an
/// item apart as on Windows (run 50509428693, items979.c's `m1002` lines:
/// every three of 16 characters, U+0301 among them, with no
/// SCRIPT_CONTROL, with the flag and no state, and with the flag and a
/// state of level 0, each item's level too).
#[test]
fn neutral_items_merge_and_marks_as_on_windows() {
    let mut wrong = Vec::new();
    let mut checked = 0;
    let mut map: std::collections::BTreeMap<u32, u16> = [(5, LATIN), (2, PUNCTUATION), (3, PUNCTUATION2), (4, NUMERIC), (88, SYMBOL), (24, HEBREW), (26, ARABIC), (27, ARABIC_NUMERIC), (73, DIACRITICAL)].into_iter().collect();
    for line in include_str!("testdata/merge1002-windows.txt").lines() {
        // "m1002 0061 002e 05d0 plain 0:5 1:2 2:24 merge 0:5 2:24 state 0:5:0 2:24:1"
        let Some(rest) = line.strip_prefix("m1002 ") else { continue };
        let (codes, rest) = rest.split_once(" plain ").unwrap();
        let (plain, rest) = rest.split_once(" merge ").unwrap();
        let (merge, with_state) = rest.split_once(" state ").unwrap();
        let text: Vec<u16> = codes.split(' ').map(|c| u16::from_str_radix(c, 16).unwrap()).collect();
        let runs = [
            ("plain", plain, Controls::default()),
            ("merge", merge, Controls { control: Some(1 << 24), state: None }),
            ("state", with_state, Controls { control: Some(1 << 24), state: Some(0) }),
        ];
        for (name, windows, controls) in runs {
            let items: Vec<Vec<u32>> = windows.split(' ').map(|item| item.split(':').map(|v| v.parse().unwrap()).collect()).collect();
            let got = itemize_with(&text, &controls);
            checked += 1;
            let same = got.len() == items.len()
                && got.iter().zip(&items).all(|(it, w)| {
                    it.pos == w[0] as usize && *map.entry(w[1]).or_insert(it.analysis.script()) == it.analysis.script() && w.get(2).is_none_or(|&l| l == u32::from(it.analysis.level()))
                });
            if !same {
                let got: Vec<(usize, u16, u8)> = got.iter().map(|it| (it.pos, it.analysis.script(), it.analysis.level())).collect();
                wrong.push(format!("{codes} {name}: {got:?}, Windows {windows}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {checked} differ:\n{}", wrong.len(), wrong.join("\n"));
    assert_eq!(checked, 3 * 4096);
}

/// The marked item's own script (#889): its SCRIPT_PROPERTIES are those
/// of Windows' script 73 (run 50362900312, the `scripts` line: lang 9,
/// complex, fNeedsCaretInfo, fCDM, fAmbiguousCharSet), and its item is
/// shaped as its letters are.
#[test]
fn the_marked_items_script_has_windows_properties_and_shapes_as_letters() {
    let p = properties(DIACRITICAL);
    assert_eq!(u32::from_le_bytes(p[..4].try_into().unwrap()), 9 | 1 << 17 | 1 << 19);
    assert_eq!(u32::from_le_bytes(p[4..].try_into().unwrap()), 1 << 1 | 1 << 2);
    assert!(is_complex_script(DIACRITICAL) && !has_engine(DIACRITICAL));
    assert!(whole_cluster(DIACRITICAL, true));
    let items = itemize_with(&w("x\u{301}y"), &state(0));
    assert_eq!(items.iter().map(|it| (it.pos, it.analysis.script())).collect::<Vec<_>>(), [(0, DIACRITICAL), (2, LATIN)]);
    // "a" and U+0301 as the precomposed glyph, both characters its
    // cluster, as in a Latin item (Windows, #829).
    let glyph = |_: usize, code: u32| LinkedGlyph { font: 0, glyph: code as u16, visible: true };
    let composed = |_: usize, code: u32| code as u16;
    let run = finish(shape_logical_with(&w("a\u{301}"), items[0].analysis, 3, Some(&composed), glyph), items[0].analysis);
    assert_eq!(run.glyphs.iter().map(|g| g.glyph).collect::<Vec<_>>(), [0xE1]);
    assert_eq!(run.clusters, [0, 0]);
    assert_eq!(shaping::script_tag(DIACRITICAL), *b"latn");
    // The titlo and its like are Latin characters; U+0485 a mark.
    assert_eq!(char_script(&[0x483], 0), (LATIN, 1));
    assert_eq!(char_script(&[0x2DE0], 0), (LATIN, 1));
    assert!(joining_mark(0x485) && !latin_mark(0x485) && latin_mark(0xFE2F) && !joining_mark(0xFE2F));
}

/// #865: ScriptJustify's S_FALSE (`justify_does_nothing`), and the
/// blanks' limit from the average of the glyphs that have a class, as
/// the USP guest's made-up lines gave them on Windows (run 50375119556).
#[test]
fn script_justify_says_s_false_when_no_glyph_takes_the_width() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let mut call = |classes: &[u16], advances: &[i32], dx: i32| {
        for (i, (c, a)) in classes.iter().zip(advances).enumerate() {
            let _ = memory.write_bytes(0x1000 + i as u32 * 2, &c.to_le_bytes());
            let _ = memory.write_u32(0x1100 + i as u32 * 4, *a as u32);
        }
        // (psva, piAdvance, cGlyphs, iDx, iMinKashida, piJustify)
        let hr = usp(&ctx, &mut memory, "ScriptJustify", &[0x1000, 0x1100, classes.len() as u32, dx as u32, 1, 0x1200]);
        let out: Vec<i32> = (0..classes.len() as u32).map(|i| memory.read_u32(0x1200 + i * 4).unwrap() as i32).collect();
        (hr, out)
    };
    assert_eq!(call(&[0, 4], &[10, 10], 147), (S_FALSE, vec![10, 10]));
    assert_eq!(call(&[0, 0, 2], &[16, 10, 13], 21), (S_FALSE, vec![16, 10, 13]));
    assert_eq!(call(&[0, 2, 2, 4, 2], &[10, 10, 10, 10, 10], -24), (S_FALSE, vec![10, 10, 10, 10, 10]));
    assert_eq!(call(&[0, 4], &[4, 13], -5), (S_FALSE, vec![4, 13]));
    // A zero-width character takes width like any other (#929; Windows,
    // run 50470916569, `sj6 z 56`: two of them, 0 and 20 wide, 71 wider
    // is S_OK and 71 to the first).
    assert_eq!(call(&[2 | ZERO_WIDTH, 2 | ZERO_WIDTH], &[0, 20], 71), (S_OK, vec![71, 20]));
    assert_eq!(call(&[2 | ZERO_WIDTH, 2], &[0, 8], 5), (S_OK, vec![5, 8]));
    // One glyph alone: S_OK, and as it was.
    assert_eq!(call(&[2], &[8], 1), (S_OK, vec![8]));
    assert_eq!(call(&[2, 2], &[8, 8], 3), (S_OK, vec![11, 8]));
    assert_eq!(call(&[2, 2], &[8, 8], -3), (S_OK, vec![7, 6]));
    // The limit: three times the average of the glyphs before the last
    // that have a class (7, 7, 14 and 10: 9), not of the 2 with none.
    assert_eq!(call(&[2, 0, 2, 2, 4, 2], &[7, 2, 7, 14, 10, 12], 57), (S_OK, vec![14, 2, 14, 22, 45, 12]));
    assert_eq!(call(&[2, 0, 2, 4, 2, 2, 2, 2, 4], &[5, 6, 9, 20, 12, 18, 1, 19, 20], 94), (S_OK, vec![13, 6, 17, 64, 20, 26, 10, 28, 20]));
    assert_eq!(call(&[2, 0, 4, 4, 2, 0, 4], &[11, 3, 3, 5, 15, 8, 10], 48), (S_OK, vec![11, 3, 27, 29, 15, 8, 10]));
}

/// uJustification of the Arabic letters as Windows' ScriptShape gives
/// them (#849, run 50470916569, uspprobe's `letter6` lines in DejaVu
/// Sans — Tahoma's are the same): every letter alone, before a beh,
/// between two and after one, the glyphs listed from the left. The
/// class is the letter's in the form it takes.
#[test]
fn arabic_letters_have_the_class_of_their_form_as_on_windows() {
    let mut classes = std::collections::BTreeSet::new();
    let mut count = 0;
    let mut wrong = Vec::new();
    for line in include_str!("testdata/letter849-windows.txt").lines() {
        let code = u16::from_str_radix(&line["letter6 DejaVu Sans ".len()..][..4], 16).unwrap();
        let measured = |word: &str| -> Vec<u8> { line.split_once(word).unwrap().1.split_whitespace().map_while(|t| t.parse().ok()).collect() };
        // (The text, and the measured glyphs from the left: a
        // right-to-left item's last character first.)
        for (text, word) in [(vec![code], " alone "), (vec![code, 0x628], " first "), (vec![0x628, code, 0x628], " middle "), (vec![0x628, code], " last ")] {
            let forms = arabic::forms(&text);
            let got: Vec<u8> = text.iter().zip(&forms).rev().map(|(&c, &form)| arabic::justification(u32::from(c), form)).collect();
            if got != measured(word) {
                wrong.push(format!("U+{code:04X}{word}{got:?}"));
            }
            classes.extend(got);
        }
        count += 1;
    }
    assert!(wrong.is_empty(), "{wrong:?}");
    assert_eq!(count, 254);
    // Arabic Extended-A joins (#928): a beh after U+08A0 is final, one
    // after U+08AA (right-joining) or U+08C9 is not, and behs around
    // U+08C9 do not join through it.
    use arabic::Form::*;
    assert_eq!(arabic::forms(&[0x628, 0x8A0, 0x628]), [Init, Medi, Fina]);
    assert_eq!(arabic::forms(&[0x628, 0x8AA, 0x628]), [Init, Fina, Isol]);
    assert_eq!(arabic::forms(&[0x628, 0x8AD, 0x628]), [Isol, None, Isol]);
    assert_eq!(arabic::forms(&[0x628, 0x8C9, 0x628]), [Isol, None, Isol]);
    // The grapheme joiner ends what the beh before it reads but not
    // what the one after it reads (#979, run 50481723269, `zero60`: beh,
    // U+034F, beh is an isolated beh and a final one); another mark
    // joins both.
    assert_eq!(arabic::forms(&[0x628, 0x34F, 0x628]), [Isol, None, Fina]);
    assert_eq!(arabic::forms(&[0x628, 0x64E, 0x628]), [Init, None, Fina]);
    assert_eq!(classes.into_iter().collect::<Vec<_>>(), [0, 7, 8, 9, 10, 11, 12, 13, 14, 15]);
    // A space in the item is an Arabic blank; a joiner, a mark and
    // punctuation have no class.
    assert_eq!(arabic::justification(0x20, arabic::Form::None), 1);
    for code in [0x200D, 0x064E, 0x060C, 0x061F] {
        assert!(arabic::classed(code) && arabic::justification(code, arabic::Form::None) == 0);
    }
    assert!(!arabic::classed(0x31));
}

/// An Arabic item's glyphs are shaped with those classes: salam is
/// seen (initial, 14), lam (medial, 7), alef (final, 9), meem (alone,
/// 0), a space between words 1 and a zero-width joiner none.
#[test]
fn an_arabic_items_glyphs_have_their_letters_classes() {
    let analysis = Analysis::new(script::ARABIC, true, 1);
    let classes = |text: &str| -> Vec<u16> {
        let text: Vec<u16> = text.encode_utf16().collect();
        let run = shape_logical(&text, analysis, 0, |_, code| LinkedGlyph { font: 0, glyph: code as u16, visible: true });
        run.attrs.iter().map(|a| a & 0xF).collect()
    };
    assert_eq!(classes("\u{633}\u{644}\u{627}\u{645}"), [14, 7, 9, 0]);
    assert_eq!(classes("\u{628}\u{628} \u{628}\u{640}\u{628}"), [0, 9, 1, 0, 8, 9]);
    assert_eq!(classes("\u{628}\u{200d}"), [0, 0]);
    // A Latin item's are characters and blanks as before.
    let latin = shape_logical(&[0x61, 0x20], Analysis::new(script::LATIN, false, 0), 0, |_, code| LinkedGlyph { font: 0, glyph: code as u16, visible: true });
    assert_eq!(latin.attrs.iter().map(|a| a & 0xF).collect::<Vec<_>>(), [2, 4]);
}

/// ScriptTextOut's and ScriptStringOut's kashidas (#849, run
/// 50470916569, `drawn6`): a glyph that may have them and is a
/// kashida's width wider or more keeps its advance behind kashida
/// glyphs; under it, and any other glyph, is only wider.
#[test]
fn justified_glyphs_are_drawn_behind_kashidas() {
    // Three behs 24 7 7, the medial one 15 wider, kashidas 7 wide.
    assert_eq!(with_kashidas(&[24, 22, 7], &[24, 7, 7], &[true; 3], 7), [(Some(0), 24), (None, 7), (None, 1), (None, 7), (Some(1), 7), (Some(2), 7)]);
    assert_eq!(with_kashidas(&[24, 13, 7], &[24, 7, 7], &[true; 3], 7), [(Some(0), 24), (Some(1), 13), (Some(2), 7)]);
    // A blank widened, and a line with no kashida glyph.
    assert_eq!(with_kashidas(&[24, 22, 7], &[24, 7, 7], &[true, false, true], 7), [(Some(0), 24), (Some(1), 22), (Some(2), 7)]);
    assert_eq!(with_kashidas(&[24, 22], &[24, 7], &[true; 2], 0), [(Some(0), 24), (Some(1), 22)]);
}

/// Where ScriptTextOut draws the narrower kashida (#931; Windows Server
/// 2025 10.0.26100.34034, run 50481723269, uspprobe's `drawn60` lines
/// in `testdata/drawn60-windows.txt`): each glyph of three behs, salam,
/// "beh, space, two behs" and "beh, tatweel, beh" in DejaVu Sans made 1
/// (or 13) to 64 (or 31) wider. Under the kashida's 7, and for the
/// space at any width, the picture is the wider cell; else it is that
/// of `lpk::kashida_fill_drawn`'s kashidas before the glyph.
#[test]
fn kashidas_are_drawn_where_windows_draws_them() {
    let (mut cells, mut filled, mut told_apart) = (0, 0, 0);
    for line in include_str!("testdata/drawn60-windows.txt").lines().filter(|l| l.contains(" glyph ") && l.contains(" class ")) {
        let number = |word: &str| -> i32 { line.split_once(word).unwrap().1.split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap() };
        let (class, more) = (number(" class "), number(" +"));
        // (As ScriptTextOut and ScriptStringOut ask: no blank takes one.)
        let takes = class != 1 && class != 4;
        let list = with_kashidas(&[10 + more], &[10], &[takes], 7);
        if line.contains("the wider cell") {
            assert_eq!(list, [(Some(0), 10 + more)], "{line}");
            cells += 1;
            continue;
        }
        let fill: Vec<i32> = list[..list.len() - 1].iter().map(|&(_, advance)| advance).collect();
        assert_eq!(list.last(), Some(&(Some(0), 10)), "{line}");
        assert_eq!(fill, crate::win32::lpk::kashida_fill_drawn(more, 7), "{line}");
        let odd = fill.iter().position(|&w| w != 7).unwrap_or(0);
        assert!(line.contains(&format!(" {} kashidas the odd one {odd} ({} wide);", fill.len(), fill[odd])), "{line}: {fill:?}");
        filled += 1;
        // The lines that tell the layouts apart: not the first narrower.
        told_apart += usize::from(fill.len() > 2 && !line.contains(&format!(" {} kashidas the odd one 0 (", fill.len())));
    }
    assert!(cells >= 30 && filled >= 300 && told_apart >= 200, "{cells} {filled} {told_apart}");
}

/// #2849 (`btn2849.c`, run 53271822195, Windows Server 2025): under
/// fMergeNeutralItems (with or without a SCRIPT_STATE, at paragraph
/// levels 0 and 1), control items (script 23: U+200E, U+200F, U+202A,
/// U+202C, U+0009, U+0001) stay barriers and never give their script to
/// adjacent punctuation or digits ("All Local Drives (\u{200E}C:\u{200E})"
/// keeps ')' in punctuation script 2, not script 23); unassigned code
/// points (0), emoji (195) and symbols (88) absorb them.
#[test]
fn control_items_stay_barriers_when_neutrals_merge() {
    const STRINGS: [(&str, &str); 11] = [
        ("drives_lrm", "All Local Drives (\u{200E}C:\u{200E})"),
        ("drives_plain", "All Local Drives (C:)"),
        ("parens_lrm", "(\u{200E}C:\u{200E})"),
        ("date_lrm", "\u{200E}12/\u{200E}29/\u{200E}2026"),
        ("date_rlm", "\u{200F}12/\u{200F}29/\u{200F}2026"),
        ("mid_lrm", "a(\u{200E}b:\u{200E})c"),
        ("dot_lrm_a", ".\u{200E}a"),
        ("a_lrm_dot", "a\u{200E}."),
        ("num_lrm_dot", "1\u{200E}."),
        ("dot_lrm_num", ".\u{200E}1"),
        ("close_lrm_open", ")\u{200E}("),
    ];
    let map: std::collections::BTreeMap<u32, u16> = [
        (0, UNDEFINED),
        (1, CR),
        (2, PUNCTUATION),
        (3, PUNCTUATION2),
        (4, NUMERIC),
        (5, LATIN),
        (23, CONTROL),
        (24, HEBREW),
        (88, SYMBOL),
        (195, EMOJI),
    ]
    .into_iter()
    .collect();
    let mut wrong = Vec::new();
    let mut checked = 0;
    for line in include_str!("testdata/btn2849-items-windows.txt").lines() {
        let (label, text, rest, is_str) = if let Some(rest) = line.strip_prefix("str2849 ") {
            let (name, rest) = rest.split_once(" plain ").unwrap();
            let src = STRINGS.iter().find(|&&(k, _)| k == name).unwrap().1;
            (name.to_string(), src.encode_utf16().collect::<Vec<u16>>(), rest, true)
        } else if let Some(rest) = line.strip_prefix("m2849 ") {
            let (codes, rest) = rest.split_once(" plain ").unwrap();
            let units: Vec<u16> = codes.split(' ').map(|c| u16::from_str_radix(c, 16).unwrap()).collect();
            (codes.to_string(), units, rest, false)
        } else {
            continue;
        };
        if !is_str {
            let controls_in = text.iter().filter(|&&u| matches!(u, 0x200E | 0x200F | 0x202A | 0x202C | 0x0009 | 0x0001)).count();
            if controls_in > 1 || text.iter().any(|&u| matches!(u, 0x0001 | 0x202A | 0x202C)) {
                continue;
            }
        }
        let (plain, rest) = rest.split_once(" merge ").unwrap();
        let (merge, rest) = rest.split_once(" state0 ").unwrap();
        let (state0, state1) = rest.split_once(" state1 ").unwrap();
        let runs = [
            ("plain", plain, Controls::default()),
            ("merge", merge, Controls { control: Some(1 << 24), state: None }),
            ("state0", state0, Controls { control: Some(1 << 24), state: Some(0) }),
            ("state1", state1, Controls { control: Some(1 << 24), state: Some(1) }),
        ];
        for (mode, windows, controls) in runs {
            let want: Vec<Vec<u32>> = windows.split(' ').map(|it| it.split(':').map(|v| v.parse().unwrap()).collect()).collect();
            let got = itemize_with(&text, &controls);
            checked += 1;
            let same = got.len() == want.len()
                && got.iter().zip(&want).all(|(it, w)| {
                    it.pos == w[0] as usize
                        && map[&w[1]] == it.analysis.script()
                        && w.get(2).is_none_or(|&l| l == u32::from(it.analysis.level()))
                        && w.get(3).is_none_or(|&r| (r != 0) == it.analysis.rtl())
                });
            if !same {
                let got: Vec<(usize, u16, u8, bool)> = got.iter().map(|it| (it.pos, it.analysis.script(), it.analysis.level(), it.analysis.rtl())).collect();
                wrong.push(format!("{label} {mode}: {got:?}, Windows {windows}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {checked} differ:\n{}", wrong.len(), wrong.into_iter().take(30).collect::<Vec<_>>().join("\n"));
    assert!(checked >= 4000, "{checked}");
}
