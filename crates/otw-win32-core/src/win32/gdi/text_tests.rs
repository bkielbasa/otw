//! Tests of DrawText's prefix, text metrics and the system colours.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

/// #550: GetTextMetrics' tmAveCharWidth is each raster face's own
/// average width (dfAvgWidth): 7 for the System font (its "x" is 8),
/// 5, 7 and 8 for MS Sans Serif 8, 10 and 12.
/// DrawText's hidden prefix in a shaped line (#853, #850): put back
/// before the prefixed character, and the underline from its leading
/// edge to the character's trailing one. Windows (run 50334625634,
/// DejaVu Sans): "F&ile", F 0..12, the '&' 12..15 and i 15..19 of
/// one cluster, is underlined 12..18 from the line's left; "s&alam",
/// the '&' 29..24 and lam 24..19 of lam-alef's cluster, 20..29 (a
/// right-to-left letter's cell a pixel to the right).
#[test]
fn a_prefix_is_put_back_and_underlined_by_its_edges() {
    let w = |t: &str| t.encode_utf16().collect::<Vec<u16>>();
    assert_eq!(prefixed(&w("File"), Some(1)), (w("F&ile"), Some(vec![false, true, false, false, false])));
    assert_eq!(prefixed(&w("File"), None), (w("File"), None));
    assert_eq!(prefixed(&w("File"), Some(9)), (w("File"), None));
    let line = crate::win32::lpk::Line { edges: vec![(0, 12), (12, 15), (15, 19), (19, 25), (25, 39)], ..Default::default() };
    assert_eq!(prefix_underline(&line, &w("F&ile"), 1), Some((12, 7)));
    let text = w("\u{633}&\u{644}\u{627}\u{645}");
    let line = crate::win32::lpk::Line { edges: vec![(49, 29), (29, 24), (24, 19), (19, 15), (15, 0)], ..Default::default() };
    assert_eq!(prefix_underline(&line, &text, 1), Some((20, 10)));
    // A prefix that ends the line has no character to underline.
    assert_eq!(prefix_underline(&line, &text, 4), None);
}

#[test]
fn get_text_metrics_gives_a_raster_fonts_own_average_width() {
    let metric = |font: &LogFont, index: usize| {
        let bytes = textmetric_bytes(font);
        i32::from_le_bytes(bytes[index * 4..index * 4 + 4].try_into().unwrap())
    };
    for (face, height, weight, cell, average) in [
        (&b"System"[..], 16, 700, 16, 7),
        (b"MS Sans Serif", -11, 400, 13, 5),
        (b"MS Sans Serif", -13, 400, 16, 7),
        (b"MS Sans Serif", -16, 400, 20, 8),
    ] {
        let font = LogFont::named(face, height, weight);
        assert_eq!((metric(&font, 0), metric(&font, 5)), (cell, average), "{} {height}", String::from_utf8_lossy(face));
    }
}

#[test]
fn get_text_metrics_gives_a_raster_fonts_windows_charset() {
    // A raster font asked for at DEFAULT_CHARSET (1) has tmCharSet its own
    // charset on Windows (raster1290-windows.txt): 0 for MS Sans Serif,
    // System, Courier, MS Serif and Fixedsys, 255 for Terminal. The
    // TEXTMETRIC's tmCharSet is the byte after tmPitchAndFamily, at 52.
    let charset_of = |face: &[u8]| {
        let font = LogFont { charset: 1, ..LogFont::named(face, 0, 400) };
        textmetric_bytes(&font)[52]
    };
    for face in [&b"MS Sans Serif"[..], b"System", b"Courier", b"MS Serif", b"Fixedsys"] {
        assert_eq!(charset_of(face), 0, "{}", String::from_utf8_lossy(face));
    }
    assert_eq!(charset_of(b"Terminal"), 255, "Terminal");
}

#[test]
fn the_tooltip_colours_are_windows_own_black_on_pale_yellow() {
    // Issue #469: ILSpy's Light theme fills its text view with WPF's
    // SystemColors.InfoColor (GetSysColor(COLOR_INFOBK)) and draws its
    // light-theme syntax colours on it; OTW's dark tooltip colour made
    // the view dark grey. Windows' defaults: InfoWindow 255 255 225,
    // InfoText 0 0 0.
    assert_eq!(sys_color(24), 0xFFFFE1, "COLOR_INFOBK");
    assert_eq!(sys_color(23), 0x000000, "COLOR_INFOTEXT");
}
