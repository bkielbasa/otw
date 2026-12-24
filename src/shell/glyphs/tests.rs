#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::gfx::{Region, Surface};

const PAPER: Rgb = 0xFFFFFF;
const INK: Rgb = 0x000000;

/// `text` drawn black on white, at (2, 2) in a surface wide enough.
fn drawn(text: &str, bold: bool, height: i32) -> (Surface, i32) {
    let mut surface = Surface::new(400, 40, 24);
    surface.pixels.fill(PAPER);
    let w = {
        let mut p = Painter { clip: Region::from_rect(surface.bounds()), surface: &mut surface, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
        p.utext_sized(2, 2, text, INK, bold, height)
    };
    (surface, w)
}

/// The same, through the ANSI painter (what the shell drew before).
fn drawn_ansi(bytes: &[u8], bold: bool, height: i32) -> Surface {
    let mut surface = Surface::new(400, 40, 24);
    surface.pixels.fill(PAPER);
    let mut p = Painter { clip: Region::from_rect(surface.bounds()), surface: &mut surface, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
    p.text_sized(2, 2, bytes, INK, bold, height);
    surface
}

/// The pixels of columns `from..to` that are not the paper.
fn ink(surface: &Surface, from: i32, to: i32) -> usize {
    (0..surface.height).flat_map(|y| (from..to).map(move |x| (x, y))).filter(|&(x, y)| surface.get(x, y) != Some(PAPER)).count()
}

fn columns(surface: &Surface, from: i32, to: i32) -> Vec<Option<Rgb>> {
    (0..surface.height).flat_map(|y| (from..to).map(move |x| (x, y))).map(|(x, y)| surface.get(x, y)).collect()
}

#[test]
fn graphemes_keep_marks_emoji_sequences_and_flags_whole() {
    fn all(t: &str) -> Vec<&str> {
        graphemes(t).collect()
    }
    assert_eq!(all("Zażółć"), ["Z", "a", "ż", "ó", "ł", "ć"]);
    // A letter and a combining acute.
    assert_eq!(all("e\u{301}x"), ["e\u{301}", "x"]);
    // An emoji with its presentation selector, with a skin tone, and a
    // family joined with zero width joiners.
    assert_eq!(all("\u{2764}\u{FE0F}\u{1F44D}\u{1F3FD}"), ["\u{2764}\u{FE0F}", "\u{1F44D}\u{1F3FD}"]);
    assert_eq!(all("\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}!"), ["\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}", "!"]);
    // Two flags: regional indicators pair up.
    assert_eq!(all("\u{1F1F5}\u{1F1F1}\u{1F1E9}\u{1F1EA}"), ["\u{1F1F5}\u{1F1F1}", "\u{1F1E9}\u{1F1EA}"]);
    assert_eq!(all("a\r\nb"), ["a", "\r\n", "b"]);
    assert_eq!(all(""), Vec::<&str>::new());
}

#[test]
fn boundaries_step_over_a_grapheme_whole() {
    let text = "a\u{1F44D}\u{1F3FD}e\u{301}";
    assert_eq!(next_boundary(text, 1), 1 + 8);
    assert_eq!(prev_boundary(text, 9), 1);
    assert_eq!(next_boundary(text, 9), text.len());
    assert_eq!(prev_boundary(text, text.len()), 9);
    assert_eq!(prev_boundary(text, 0), 0);
    assert!(is_boundary(text, 9) && !is_boundary(text, 5) && is_boundary(text, 0) && is_boundary(text, text.len()));
}

#[test]
fn text_of_the_code_page_is_the_bitmap_face_pixel_for_pixel() {
    // ASCII, Latin-1 (ó), Windows-1252 (–) and OTW's symbols (▼, …): the
    // look the shell always had.
    let text = "Hello \u{F3} \u{2013} \u{25BC} \u{2026}";
    let (unicode, w) = drawn(text, false, 13);
    let ansi = drawn_ansi(&crate::win32::unicode::string_to_ansi(text), false, 13);
    assert_eq!(unicode.pixels, ansi.pixels);
    assert_eq!(w, gfx::pick_face(13, false).text_width(&crate::win32::unicode::string_to_ansi(text)));
    assert_eq!(width(text), w);
}

#[test]
fn polish_letters_are_drawn_from_a_truetype_font_not_as_question_marks() {
    // #686: "Zażółć" was "Za?ó??".
    let face = gfx::pick_face(13, false);
    let (surface, w) = drawn("\u{17C}", false, 13);
    assert!(w > 2 && w < 13, "ż is a letter's width: {w}");
    assert!(ink(&surface, 2, 2 + w) > 8, "ż has ink");
    let question = drawn_ansi(b"?", false, 13);
    assert_ne!(columns(&surface, 0, 16), columns(&question, 0, 16), "ż is not drawn as '?'");
    // Its dot is above the x-height: ink in the rows above where 'z' starts.
    let (z, _) = drawn("z", false, 13);
    let top_row = |s: &Surface| (0..s.height).find(|&y| (0..16).any(|x| s.get(x, y) != Some(PAPER))).unwrap();
    assert!(top_row(&surface) < top_row(&z), "ż's dot sits over the letter");
    // Every Polish letter has a glyph, measured as drawn.
    for c in "ąćęłńśźżĄĆĘŁŃŚŹŻ".chars() {
        let text = c.to_string();
        let (s, w) = drawn(&text, false, 13);
        assert!(w > 0 && ink(&s, 0, 40) > 4, "{c} drawn");
        assert_eq!(width(&text), w);
    }
    // Text around them keeps its bitmap letters, in their places.
    let (mixed, _) = drawn("Za\u{17C}", false, 13);
    let (plain, _) = drawn("Za", false, 13);
    let za = face.text_width(b"Za");
    assert_eq!(columns(&mixed, 0, 2 + za), columns(&plain, 0, 2 + za));
}

#[test]
fn bold_text_takes_the_bold_truetype_face() {
    let (regular, _) = drawn("\u{142}", false, 13);
    let (bold, _) = drawn("\u{142}", true, 13);
    assert!(ink(&bold, 0, 40) > ink(&regular, 0, 40), "ł in bold has more ink");
}

#[test]
fn an_emoji_is_drawn_from_the_emoji_font() {
    let (surface, w) = drawn("\u{1F600}", false, 13);
    assert!(w >= 8, "😀 is about a cell wide: {w}");
    assert!(ink(&surface, 2, 2 + w) > 20, "😀 has ink");
    let question = drawn_ansi(b"??", false, 13);
    assert_ne!(columns(&surface, 0, 20), columns(&question, 0, 20));
    // It is not a missing glyph's box either.
    let (boxed, _) = drawn("\u{10FFFD}", false, 13);
    assert_ne!(columns(&surface, 0, 20), columns(&boxed, 0, 20));
    // With a skin tone or a presentation selector: the same glyph, one
    // advance.
    assert_eq!(width("\u{1F600}\u{FE0F}"), w);
    let (thumb, tw) = drawn("\u{1F44D}", false, 13);
    let (toned, tt) = drawn("\u{1F44D}\u{1F3FD}", false, 13);
    assert_eq!((tw, thumb.pixels), (tt, toned.pixels));
}

#[test]
fn a_character_no_font_has_is_a_box_not_a_question_mark() {
    let face = gfx::pick_face(13, false);
    let (surface, w) = drawn("\u{10FFFD}", false, 13);
    assert_eq!(w, missing_advance(face));
    // The box: its left and right sides are inked from its top to the
    // baseline, and its middle is empty.
    let bottom = 2 + face.ascent - 1;
    let top = 2 + (face.ascent - face.ascent * 3 / 4).max(1);
    for y in top..=bottom {
        assert_eq!(surface.get(3, y), Some(INK), "left side at {y}");
        assert_eq!(surface.get(2 + w - 2, y), Some(INK), "right side at {y}");
    }
    assert_eq!(surface.get(2 + w / 2, (top + bottom) / 2), Some(PAPER));
}

#[test]
fn a_combining_mark_is_drawn_over_its_letter_taking_no_room() {
    let (marked, w) = drawn("e\u{301}", false, 13);
    let (plain, pw) = drawn("e", false, 13);
    assert_eq!(w, pw);
    assert!(ink(&marked, 0, 40) > ink(&plain, 0, 40), "the acute is drawn");
}

#[test]
fn truetype_glyphs_are_smoothed_onto_what_is_under_them() {
    let mut surface = Surface::new(40, 30, 24);
    surface.pixels.fill(0x0000FF);
    {
        let mut p = Painter { clip: Region::from_rect(surface.bounds()), surface: &mut surface, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
        p.utext_sized(2, 2, "\u{15A}", 0xFF0000, false, 20);
    }
    // Edge pixels mix red into the blue under them.
    assert!(surface.pixels.iter().any(|&c| c != 0x0000FF && c != 0xFF0000 && c & 0x00FF00 == 0));
    // Nothing is drawn outside the clip.
    let mut clipped = Surface::new(40, 30, 24);
    clipped.pixels.fill(PAPER);
    {
        let mut p = Painter { clip: Region::from_rect(Rect::new(0, 0, 5, 30)), surface: &mut clipped, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
        p.utext_sized(2, 2, "\u{15A}\u{15A}", INK, false, 20);
    }
    assert_eq!(ink(&clipped, 5, 40), 0);
}

#[test]
fn fit_cuts_whole_graphemes_and_ends_with_an_ellipsis() {
    let text = "Za\u{17C}\u{F3}\u{142}\u{107} g\u{119}\u{15B}l\u{105} ja\u{17A}\u{144} \u{1F600}";
    assert_eq!(fit(text, 1000), text);
    for max in 10..width(text) {
        let cut = fit(text, max);
        assert!(cut.ends_with(ELLIPSIS), "{cut}");
        let kept = &cut[..cut.len() - ELLIPSIS.len()];
        assert!(text.starts_with(kept) && is_boundary(text, kept.len()), "{cut} keeps whole graphemes");
        assert!(width(&cut) <= max || kept.is_empty(), "{cut} fits {max}");
    }
    // An emoji with its skin tone goes whole or not at all.
    let thumbs = "ab\u{1F44D}\u{1F3FD}cd";
    for max in 0..width(thumbs) {
        let cut = fit(thumbs, max);
        assert!(!cut.contains('\u{1F44D}') || cut.contains('\u{1F3FD}'), "{cut:?}");
    }
}

#[test]
fn wrap_breaks_at_spaces_and_a_long_word_between_graphemes() {
    let lines = wrap("Za\u{17C}\u{F3}\u{142}\u{107} g\u{119}\u{15B}l\u{105} ja\u{17A}\u{144}", width("Za\u{17C}\u{F3}\u{142}\u{107} g"));
    assert_eq!(lines, ["Za\u{17C}\u{F3}\u{142}\u{107}", "g\u{119}\u{15B}l\u{105}", "ja\u{17A}\u{144}"]);
    let word = "\u{17C}\u{F3}\u{142}w\u{1F44D}\u{1F3FD}\u{17C}\u{F3}\u{142}w";
    let max = width("\u{17C}\u{F3}\u{142}w");
    let lines = wrap(word, max);
    assert!(lines.len() >= 2);
    assert_eq!(lines.concat(), word);
    for line in &lines {
        assert!(width(line) <= max || graphemes(line).count() == 1, "{line}");
        assert!(is_boundary(word, word.find(line.as_str()).unwrap()));
    }
    assert_eq!(wrap("", 50), [""]);
}

#[test]
fn mnemonics_underline_a_unicode_letter() {
    let face = gfx::pick_face(13, false);
    let mut surface = Surface::new(100, 20, 24);
    surface.pixels.fill(PAPER);
    let w = {
        let mut p = Painter { clip: Region::from_rect(surface.bounds()), surface: &mut surface, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
        p.umnemonic(0, 0, "&\u{17B}\u{F3}\u{142}w && co", INK)
    };
    assert_eq!(w, width("\u{17B}\u{F3}\u{142}w & co"));
    assert_eq!(mnemonic_width_in(face, "&\u{17B}\u{F3}\u{142}w && co"), w);
    let under = width("\u{17B}");
    let y = face.ascent + 1;
    assert!((0..under).all(|x| surface.get(x, y) == Some(INK)), "Ż is underlined");
    assert_eq!(plain("&\u{17B}\u{F3}\u{142}w && co"), "\u{17B}\u{F3}\u{142}w & co");
}
