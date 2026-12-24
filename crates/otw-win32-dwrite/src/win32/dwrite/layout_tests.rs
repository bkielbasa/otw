//! The typesetting of text layouts (#1948), on clusters made up here: the
//! line breaking, placing and hit testing Windows' DirectWrite showed for
//! simple text (`text1948.cpp`), whatever the font.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

/// Clusters of one unit each: `text`'s characters, each `width` wide (a
/// blank's `blank`), a line 10 above the baseline and 3 below; breaks
/// after blanks and newlines, as the line breaker says.
fn clusters(text: &str, width: f32, blank: f32) -> Vec<Cluster> {
    let units: Vec<char> = text.chars().collect();
    units
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            let next = units.get(i + 1).copied();
            let mut flags = 0;
            if c.is_whitespace() {
                flags |= WHITESPACE;
            }
            if c == '\n' || c == '\r' && next != Some('\n') {
                flags |= NEWLINE | MUST_BREAK | CAN_WRAP;
            }
            if c == '\r' {
                flags |= CARRIAGE;
            }
            if c == '\t' {
                flags |= TAB;
            }
            if (c == ' ' || c == '\t' || c == '-') && next != Some(' ') || next.is_none() {
                flags |= CAN_WRAP;
            }
            let w = if c == '\n' || c == '\r' || c == '\t' { 0.0 } else if c == ' ' { blank } else { width };
            Cluster { start: i as u32, length: 1, width: w, flags, above: 10.0, below: 3.0, ink: (!c.is_whitespace()).then_some([0.0, -8.0, w, 0.0]) }
        })
        .collect()
}

fn params(max_width: f32) -> Params {
    Params { max_width, max_height: 100.0, empty: (10.0, 3.0), ..Params::default() }
}

fn lengths(t: &Typeset) -> Vec<(u32, u32, u32)> {
    t.lines.iter().map(|l| (l.length, l.trailing, l.newline)).collect()
}

#[test]
fn words_wrap_after_blanks_and_a_word_too_wide_breaks_between_characters() {
    // "Hello world" (each letter 6, a blank 3): in 200 one line; in 40
    // "Hello " and "world", the blank trailing; in 0 a character a line
    // but for the blank after "o", as Windows has hello200/40/0.
    let c = clusters("Hello world", 6.0, 3.0);
    let one = typeset(&c, &params(200.0));
    assert_eq!(lengths(&one), [(11, 0, 0)]);
    assert_eq!((one.width, one.width_trailing, one.height), (63.0, 63.0, 13.0));
    let two = typeset(&c, &params(40.0));
    assert_eq!(lengths(&two), [(6, 1, 0), (5, 0, 0)]);
    assert_eq!((two.width, two.width_trailing), (30.0, 33.0));
    assert_eq!(two.lines[1].top, 13.0);
    let narrow = typeset(&c, &params(0.0));
    assert_eq!(lengths(&narrow).len(), 10);
    assert_eq!(lengths(&narrow)[4], (2, 1, 0));
    // A whole word never breaks inside it.
    let whole = typeset(&c, &Params { wrapping: WHOLE_WORD, ..params(0.0) });
    assert_eq!(lengths(&whole), [(6, 1, 0), (5, 0, 0)]);
    // Nor does anything without wrapping.
    assert_eq!(lengths(&typeset(&c, &Params { wrapping: NO_WRAP, ..params(0.0) })), [(11, 0, 0)]);
}

#[test]
fn newlines_end_lines_and_one_at_the_end_leaves_an_empty_line() {
    // "a\r\nb\nc\r": CR LF one newline of two units (run.breaks).
    let c = clusters("a\r\nb\nc\r", 6.0, 3.0);
    let t = typeset(&c, &params(200.0));
    assert_eq!(lengths(&t), [(3, 2, 2), (2, 1, 1), (2, 1, 1), (0, 0, 0)]);
    assert_eq!(t.lines[3].start, 7);
    assert_eq!(t.height, 52.0);
    // No text: one empty line in the format's font.
    let empty = typeset(&[], &params(200.0));
    assert_eq!(lengths(&empty), [(0, 0, 0)]);
    assert_eq!((empty.height, empty.lines[0].baseline), (13.0, 10.0));
}

#[test]
fn a_tab_goes_to_the_next_stop() {
    // "ab\tc" with stops every 48: the tab from 12 to 48.
    let c = clusters("ab\tc", 6.0, 3.0);
    let t = typeset(&c, &Params { tab_stop: 48.0, ..params(200.0) });
    assert_eq!(t.lines[0].widths, [6.0, 6.0, 36.0, 6.0]);
    assert_eq!(t.width, 54.0);
}

#[test]
fn alignment_moves_lines_and_justification_widens_blanks() {
    let c = clusters("aa bb cc", 10.0, 5.0);
    // In 60: "aa bb " (45 wide without its blank) and "cc".
    let base = params(60.0);
    let trailing = typeset(&c, &Params { align: 1, ..base.clone() });
    assert_eq!((trailing.lines[0].x, trailing.lines[1].x), (15.0, 40.0));
    assert_eq!(trailing.left, 15.0);
    let center = typeset(&c, &Params { align: 2, ..base.clone() });
    assert_eq!(center.lines[1].x, 20.0);
    // Justified: the first line's one inner blank takes the 15 left, the
    // trailing one not; the last line stays as it is.
    let justified = typeset(&c, &Params { align: 3, ..base.clone() });
    assert_eq!(justified.lines[0].widths, [10.0, 10.0, 20.0, 10.0, 10.0, 5.0]);
    assert_eq!(justified.lines[0].width, 60.0);
    assert_eq!(justified.lines[1].widths, [10.0, 10.0]);
    // Paragraph alignment: far and centre in a box 100 high.
    assert_eq!(typeset(&c, &Params { paragraph: 1, ..base.clone() }).top, 74.0);
    assert_eq!(typeset(&c, &Params { paragraph: 2, ..base }).top, 37.0);
}

#[test]
fn line_spacing_uniform_and_proportional() {
    let c = clusters("ab", 6.0, 3.0);
    let uniform = typeset(&c, &Params { spacing: (1, 20.0, 16.0), ..params(100.0) });
    assert_eq!((uniform.lines[0].height, uniform.lines[0].baseline), (20.0, 16.0));
    let proportional = typeset(&c, &Params { spacing: (2, 2.0, 0.5), ..params(100.0) });
    assert_eq!((proportional.lines[0].height, proportional.lines[0].baseline), (26.0, 5.0));
}

#[test]
fn trimming_cuts_at_a_character_or_word_with_the_sign_after() {
    // "aaa bbb ccc" (60) no wrapping in 50, a sign 12 wide: by character
    // "aaa bb" fits with the sign (33 + 12), "aaa bbb" not; by word "aaa"
    // (its blank not shown).
    let c = clusters("aaa bbb ccc", 6.0, 3.0);
    let base = Params { wrapping: NO_WRAP, sign: Some((12.0, None)), ..params(50.0) };
    let by_char = typeset(&c, &Params { trimming: 1, ..base.clone() });
    let line = &by_char.lines[0];
    assert!(line.trimmed);
    assert_eq!((line.shown, line.width, line.sign_x), (6, 45.0, Some(33.0)));
    assert_eq!(line.length, 11, "the line keeps its text");
    let by_word = typeset(&c, &Params { trimming: 2, ..base.clone() });
    assert_eq!((by_word.lines[0].shown, by_word.lines[0].width), (3, 30.0));
    // Without a sign, as much as fits.
    let bare = typeset(&c, &Params { trimming: 1, sign: None, ..base });
    assert_eq!((bare.lines[0].shown, bare.lines[0].width), (9, 48.0));
}

#[test]
fn hit_tests_find_clusters_lines_and_the_end() {
    let c = clusters("Hello world", 6.0, 3.0);
    let t = typeset(&c, &params(40.0));
    // Inside "e": leading half, then trailing half.
    let (trailing, inside, hit) = t.hit_point(&c, 7.0, 5.0);
    assert_eq!((trailing, inside, hit.position, hit.left), (false, true, 1, 6.0));
    assert!(t.hit_point(&c, 10.0, 5.0).0);
    // Past the first line's end: its last cluster (the blank), trailing,
    // outside; below the text: the last line.
    let (trailing, inside, hit) = t.hit_point(&c, 500.0, 5.0);
    assert_eq!((trailing, inside, hit.position), (true, false, 5));
    let (_, inside, hit) = t.hit_point(&c, 7.0, 50.0);
    assert_eq!((inside, hit.position, hit.top), (false, 7, 13.0));
    // Positions: a cluster's edges; past the end, the end of the last line.
    assert_eq!(t.hit_position(&c, 6, false).0, 0.0);
    assert_eq!(t.hit_position(&c, 6, true).0, 6.0);
    let (x, y, hit) = t.hit_position(&c, 100, false);
    assert_eq!((x, y, hit.position, hit.length), (30.0, 13.0, 11, 0));
    // A range over both lines: a rectangle for each, moved by the origin.
    let ranges = t.hit_range(&c, 3, 5, (100.0, 200.0));
    assert_eq!(ranges.len(), 2);
    assert_eq!((ranges[0].position, ranges[0].length, ranges[0].left, ranges[0].width), (3, 3, 118.0, 15.0));
    assert_eq!((ranges[1].position, ranges[1].length, ranges[1].top), (6, 2, 213.0));
    // An empty range: a caret.
    assert_eq!(t.hit_range(&c, 0, 0, (0.0, 0.0)).len(), 1);
    // Past a line's newline: the newline, leading.
    let lines = clusters("a\nb", 6.0, 3.0);
    let t = typeset(&lines, &params(100.0));
    let (trailing, _, hit) = t.hit_point(&lines, 50.0, 5.0);
    assert_eq!((trailing, hit.position, hit.width), (false, 1, 0.0));
}

#[test]
fn the_narrowest_width_is_the_widest_word_and_overhang_the_inks_reach() {
    let c = clusters("ab abcd\tx", 6.0, 3.0);
    assert_eq!(min_width(&c, 48.0), 24.0);
    let t = typeset(&c, &params(200.0));
    let p = params(200.0);
    // The ink of 8 above the baseline (10 down): 2 inside the top.
    let o = t.overhang(&c, &p);
    assert_eq!((o[0], o[1]), (-0.0, -2.0));
    assert_eq!(typeset(&[], &p).overhang(&[], &p), [-0.0, -0.0, -200.0, -100.0]);
}
