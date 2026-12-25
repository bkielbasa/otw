//! Tests of a toolbar's labels: their text, measuring, wrapping and drawing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{NAME, add_buttons, font, item_rect, labelled_toolbar, size_of_buttons, width_of};

#[test]
fn toolbar_buttons_wrap_and_separators_are_narrow() {
    let mut toolbar = Toolbar::default();
    for style in [0, BTNS_SEP, 0, 0] {
        toolbar.buttons.push(Button { style, state: TBSTATE_ENABLED, ..Default::default() });
    }
    let rects = layout(&toolbar, &Metrics::default(), 60, 2);
    assert_eq!(rects[0], Rect::new(0, 2, 23, 24));
    assert_eq!(rects[1], Rect::new(23, 2, 31, 24));
    assert_eq!(rects[2], Rect::new(31, 2, 54, 24));
    // The fourth does not fit and starts a second row.
    assert_eq!(rects[3], Rect::new(0, 24, 23, 46));
}

/// #717: a toolbar keeps its buttons' labels as UTF-16: a TBBUTTON's
/// iString (a string, or an index of TB_ADDSTRINGW's), TB_SETBUTTONINFOW;
/// TB_GETBUTTONTEXTW, TB_GETBUTTONINFOW and TB_GETSTRINGW give them
/// back whole, the A messages in the code page's form, with lengths in
/// their own characters. TBBUTTONINFO in the process's layout (its
/// lParam and pszText pointer-sized). Both layouts.
#[test]
fn a_toolbar_keeps_w_labels_whole() {
    for ptr in [4u32, 8] {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(ptr);
        let hwnd = 0x500;
        let units: Vec<u16> = NAME.encode_utf16().collect();
        let other: Vec<u16> = "Żółw ąę.txt".encode_utf16().collect();
        let ansi = unicode::wide_to_ansi(&units);
        // TB_ADDSTRINGW: two strings, double-NUL ended.
        let strings: Vec<u16> = units.iter().chain([&0]).chain(other.iter()).chain([&0, &0]).copied().collect();
        unicode::write_wide(&mut memory, 0x2_1000, &strings, false);
        assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x44D, 0, 0x2_1000), 0, "the first string's index");
        assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x45B, 64 | 1 << 16, 0x2_1800), other.len() as u32, "{ptr}: TB_GETSTRINGW");
        assert_eq!(unicode::read_wstr(&mut memory, 0x2_1800), other);
        // TB_ADDBUTTONSW: one by a string pointer, one by index 1.
        unicode::write_wide(&mut memory, 0x2_1400, &units, true);
        let size = button_size(&memory);
        for (index, (command, string)) in [(701u32, 0x2_1400u32), (702, 1)].into_iter().enumerate() {
            let at = 0x2_2000 + index as u32 * size;
            crate::win32::x64::write_struct(&mut memory, &TBBUTTON, at, &[u32::MAX - 1, command, TBSTATE_ENABLED as u32, 0, 0, 0, string]);
        }
        assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x444, 2, 0x2_2000), 1);
        assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x44B, 701, 0x2_3000), units.len() as u32, "{ptr}: TB_GETBUTTONTEXTW");
        assert_eq!(unicode::read_wstr(&mut memory, 0x2_3000), units);
        assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x44B, 702, 0), other.len() as u32, "the length alone");
        assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x42D, 701, 0x2_3000), ansi.len() as u32, "TB_GETBUTTONTEXTA");
        assert_eq!(crate::win32::read_cstr(&mut memory, 0x2_3000), ansi);
        assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x44B, 799, 0x2_3000), u32::MAX, "no such button");
        // TB_GETBUTTONINFOW (TBIF_TEXT | TBIF_COMMAND | TBIF_LPARAM).
        let info = 0x2_4000;
        let view = crate::win32::x64::View::new(&memory, &TBBUTTONINFO, info);
        for (field, value) in [(0, TBBUTTONINFO.size(ptr == 8)), (1, 0x2 | 0x20 | 0x10), (8, 0x2_5000), (9, 64)] {
            view.set(&mut memory, field, value);
        }
        // (Version 5 answers a label by index with none, version 6 with
        // the string: #1184, `toolbar_string_tests`.)
        toolbar_proc(&ctx, &mut memory, hwnd, 0x43F, 702, info);
        assert_eq!((unicode::read_wstr(&mut memory, 0x2_5000), view.get32(&mut memory, 2)), (Vec::new(), 702), "{ptr}: TB_GETBUTTONINFOW, version 5");
        ctx.shared.borrow_mut().uxtheme.themed = true;
        toolbar_proc(&ctx, &mut memory, hwnd, 0x43F, 702, info);
        assert_eq!((unicode::read_wstr(&mut memory, 0x2_5000), view.get32(&mut memory, 2)), (other.clone(), 702), "{ptr}: TB_GETBUTTONINFOW");
        toolbar_proc(&ctx, &mut memory, hwnd, 0x441, 702, info);
        assert_eq!(crate::win32::read_cstr(&mut memory, 0x2_5000), unicode::wide_to_ansi(&other), "TB_GETBUTTONINFOA");
        // TB_SETBUTTONINFOW: a new label and lParam where a 64-bit
        // process has them.
        unicode::write_wide(&mut memory, 0x2_5800, &units, true);
        for (field, value) in [(1, 0x2 | 0x10), (7, 0x1234), (8, 0x2_5800)] {
            view.set(&mut memory, field, value);
        }
        toolbar_proc(&ctx, &mut memory, hwnd, 0x440, 702, info);
        let button = with_toolbar(&ctx, hwnd, |t| t.buttons[1].clone());
        assert_eq!((button.text, button.data), (units.clone(), 0x1234), "{ptr}: TB_SETBUTTONINFOW");
    }
}

// ── #730: labels ─────────────────────────────────────────────────

/// #730: OtwForms' raw toolbar: TBSTYLE_LIST, no images (I_IMAGENONE),
/// BTNS_SHOWTEXT | BTNS_AUTOSIZE. Each button is as wide as its label
/// with no room for an image: 2 edges, the label and the padding
/// (Windows, #886); the toolbar's button size is the widest label's
/// beside an image; TB_GETITEMRECT follows. Both layouts.
#[test]
fn a_list_toolbars_autosize_buttons_are_as_wide_as_their_labels() {
    for ptr in [4u32, 8] {
        let (ctx, mut memory, hwnd) = labelled_toolbar(ptr, TBSTYLE_LIST);
        add_buttons(&ctx, &mut memory, hwnd, &[(-2, 701, BTNS_SHOWTEXT | BTNS_AUTOSIZE, NAME), (-2, 702, BTNS_SHOWTEXT | BTNS_AUTOSIZE, "Open")]);
        let (long, short) = (width_of(&ctx, NAME), width_of(&ctx, "Open"));
        assert!(long > short && short > 0);
        let height = 16.max(13) + PAD.1;
        assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), (2 * EDGE + 16 + long + PAD.0, height), "{ptr}: TB_GETBUTTONSIZE");
        let first = item_rect(&ctx, &mut memory, hwnd, 0);
        // (2 down: #985.)
        assert_eq!(first, Rect::new(0, 2, 2 * EDGE + long + PAD.0, 2 + height));
        assert_eq!(item_rect(&ctx, &mut memory, hwnd, 1), Rect::new(first.right, 2, first.right + 2 * EDGE + short + PAD.0, 2 + height));
        // TBIF_SIZE gives the width as laid out.
        let info = 0x2_4000;
        let view = crate::win32::x64::View::new(&memory, &TBBUTTONINFO, info);
        view.set(&mut memory, 0, TBBUTTONINFO.size(ptr == 8));
        view.set(&mut memory, 1, 0x40);
        toolbar_proc(&ctx, &mut memory, hwnd, 0x43F, 702, info);
        assert_eq!(view.get32(&mut memory, 6) as i32, 2 * EDGE + short + PAD.0);
    }
}

/// #730: labels under the images (no TBSTYLE_LIST): the button is as
/// wide as the widest label and a text line taller than the image
/// and its padding; a button without BTNS_AUTOSIZE takes the
/// toolbar's width. TB_ADDSTRING alone (no buttons yet) makes room
/// for a line (Wine's test_sizes).
#[test]
fn labels_under_the_images_make_the_buttons_taller_and_as_wide_as_the_widest() {
    let (ctx, mut memory, hwnd) = labelled_toolbar(4, 0);
    assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), (23, 22), "the default");
    let _ = memory.write_bytes(0x2_1000, b"One\0Two\0\0");
    assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x41C, 0, 0x2_1000), 0, "TB_ADDSTRINGA");
    assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), (PAD.0 + 16, 16 + PAD.1 + 1 + 13), "a line's room");
    add_buttons(&ctx, &mut memory, hwnd, &[(0, 1, 0, "A rather long label"), (1, 2, 0, "B")]);
    let long = width_of(&ctx, "A rather long label");
    let size = (PAD.0 + long, 16 + PAD.1 + 1 + 13);
    assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), size);
    assert_eq!(item_rect(&ctx, &mut memory, hwnd, 1), Rect::new(size.0, 2, 2 * size.0, 2 + size.1), "as wide as the widest, 2 down (#985)");
    // TB_SETBUTTONSIZE may crop the text again; never below the image
    // and its padding.
    toolbar_proc(&ctx, &mut memory, hwnd, 0x41F, 0, 3 | 3 << 16);
    assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), (16 + 7, 16 + 6));
}

/// #730: TBSTYLE_EX_MIXEDBUTTONS shows only BTNS_SHOWTEXT labels; a
/// TB_SETEXTENDEDSTYLE that changes it measures the buttons again,
/// and its mask (wParam) keeps the other styles.
#[test]
fn mixed_buttons_show_only_showtext_labels() {
    let (ctx, mut memory, hwnd) = labelled_toolbar(4, TBSTYLE_LIST);
    toolbar_proc(&ctx, &mut memory, hwnd, 0x454, 0, TBSTYLE_EX_DRAWDDARROWS);
    add_buttons(&ctx, &mut memory, hwnd, &[(0, 1, BTNS_AUTOSIZE, "Hidden label"), (-2, 2, BTNS_AUTOSIZE | BTNS_SHOWTEXT, "Shown")]);
    let with_both = size_of_buttons(&ctx, &mut memory, hwnd);
    assert_eq!(with_both.0, 2 * EDGE + 16 + width_of(&ctx, "Hidden label") + PAD.0);
    toolbar_proc(&ctx, &mut memory, hwnd, 0x454, TBSTYLE_EX_MIXEDBUTTONS, TBSTYLE_EX_MIXEDBUTTONS);
    assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x455, 0, 0), TBSTYLE_EX_MIXEDBUTTONS | TBSTYLE_EX_DRAWDDARROWS, "the mask keeps the others");
    // (Hidden labels count across still, #1086.)
    assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd).0, with_both.0);
    // The first shows no label: its image, the gap and the edges
    // (#1086, tb1086.c, run 50801590477: 24 with images of 16); the
    // second its own.
    assert_eq!(item_rect(&ctx, &mut memory, hwnd, 0).width(), 16 + LIST_GAP + 2 * EDGE);
    assert_eq!(item_rect(&ctx, &mut memory, hwnd, 1).width(), 2 * EDGE + width_of(&ctx, "Shown") + PAD.0, "I_IMAGENONE: no room for an image");
    let toolbar = with_toolbar(&ctx, hwnd, |t| t.clone());
    let m = metrics(&ctx, hwnd);
    let labels = labels(&ctx, &toolbar, &m, &rects(&ctx, hwnd));
    assert!(labels[0].is_none() && labels[1].is_some(), "only BTNS_SHOWTEXT's is drawn");
}

/// #1185: without TBSTYLE_LIST, TBSTYLE_EX_MIXEDBUTTONS hides no label
/// (tb1086.c, run 50801590477, comctl32 versions 5 and 6: the buttons
/// keep their sizes and their BTNS_AUTOSIZE widths).
#[test]
fn mixed_buttons_hide_no_label_without_list_style() {
    let (ctx, mut memory, hwnd) = labelled_toolbar(4, 0);
    add_buttons(&ctx, &mut memory, hwnd, &[(0, 1, BTNS_AUTOSIZE, "Hidden label"), (1, 2, BTNS_AUTOSIZE | BTNS_SHOWTEXT, "Shown")]);
    let before = size_of_buttons(&ctx, &mut memory, hwnd);
    let widths = [0, 1].map(|i| item_rect(&ctx, &mut memory, hwnd, i).width());
    assert_eq!(widths[0], PAD.0 + 2 * EDGE + width_of(&ctx, "Hidden label"));
    toolbar_proc(&ctx, &mut memory, hwnd, 0x454, 0, TBSTYLE_EX_MIXEDBUTTONS);
    assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), before);
    assert_eq!([0, 1].map(|i| item_rect(&ctx, &mut memory, hwnd, i).width()), widths);
    let toolbar = with_toolbar(&ctx, hwnd, |t| t.clone());
    let m = metrics(&ctx, hwnd);
    let labels = labels(&ctx, &toolbar, &m, &rects(&ctx, hwnd));
    assert!(labels[0].is_some() && labels[1].is_some(), "both are drawn");
}

/// #730: TB_SETMAXTEXTROWS(0) hides the labels and sizes the buttons
/// to their images; TB_GETTEXTROWS gives it back. TB_SETBUTTONWIDTH's
/// limits bound the width.
#[test]
fn text_rows_and_button_width_limits_size_the_buttons() {
    let (ctx, mut memory, hwnd) = labelled_toolbar(4, 0);
    add_buttons(&ctx, &mut memory, hwnd, &[(0, 1, 0, "Properties")]);
    let wide = PAD.0 + width_of(&ctx, "Properties");
    assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd).0, wide);
    assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x43B, 0, 30 | 40 << 16), 1, "TB_SETBUTTONWIDTH");
    assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd).0, 40.min(wide).max(30));
    toolbar_proc(&ctx, &mut memory, hwnd, 0x43B, 0, 90 | 120 << 16);
    assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd).0, 90.max(wide.min(120)));
    toolbar_proc(&ctx, &mut memory, hwnd, 0x43B, 0, 0xFFFF | 0xFFFF << 16);
    assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x43C, 0, 0), 1, "TB_SETMAXTEXTROWS");
    assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x43D, 0, 0), 0, "TB_GETTEXTROWS");
    assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), (PAD.0 + 16, 16 + PAD.1), "the image and its padding");
}

/// #730: a toolbar of images alone keeps the sizes it was given
/// through more buttons and the same TB_SETBITMAPSIZE, and its images
/// stay centred in their buttons; TB_SETMAXTEXTROWS measures a
/// TBSTYLE_LIST one again (#1028: Windows Server 2025 and 2022, these
/// steps in nc1018.c, run 50517496642: 30 x 28, then 43 x 22).
#[test]
fn a_toolbar_of_images_alone_keeps_its_sizes() {
    let (ctx, mut memory, hwnd) = labelled_toolbar(4, TBSTYLE_LIST);
    toolbar_proc(&ctx, &mut memory, hwnd, 0x420, 0, 16 | 16 << 16);
    toolbar_proc(&ctx, &mut memory, hwnd, 0x41F, 0, 30 | 28 << 16);
    add_buttons(&ctx, &mut memory, hwnd, &[(0, 1, BTNS_AUTOSIZE, ""), (1, 2, 0, "")]);
    toolbar_proc(&ctx, &mut memory, hwnd, 0x420, 0, 16 | 16 << 16);
    add_buttons(&ctx, &mut memory, hwnd, &[(2, 3, 0, "")]);
    assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), (30, 28));
    // (#1086, tb1086.c, run 50801590477: the image, 4 and 7.)
    assert_eq!(item_rect(&ctx, &mut memory, hwnd, 0), Rect::new(0, 2, 27, 30), "BTNS_AUTOSIZE without a label, 2 down (#985)");
    let toolbar = with_toolbar(&ctx, hwnd, |t| t.clone());
    let m = metrics(&ctx, hwnd);
    assert_eq!(image_origin(&toolbar, &m, &toolbar.buttons[1], Rect::new(30, 0, 60, 28), (16, 16)), (37, 6), "centred");
    toolbar_proc(&ctx, &mut memory, hwnd, 0x43C, 0, 0);
    assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), (43, 22), "TB_SETMAXTEXTROWS 0 measures it");
}

/// #730: a label's `&` is a mnemonic, not shown; `&&` shows one;
/// BTNS_NOPREFIX shows them as they are.
#[test]
fn a_labels_prefixes_are_taken_out() {
    let units = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    assert_eq!(shown_label(&units("&File"), false), units("File"));
    assert_eq!(shown_label(&units("Save && &Quit"), false), units("Save & Quit"));
    assert_eq!(shown_label(&units("End&"), false), units("End"));
    assert_eq!(shown_label(&units("&File"), true), units("&File"));
    let ctx = ApiContext::default();
    assert_eq!(label_width(&ctx, &LabelFont::default(), &units("&File"), false), width_of(&ctx, "File"));
}

/// #730: where a label and its image go (Wine's TOOLBAR_DrawButton):
/// a list toolbar's label right of the image place, centred on the
/// line; else below the image, centred across; a pressed button's one
/// pixel down and right. A long label is cut with "...".
#[test]
fn labels_go_beside_or_below_the_image() {
    let ctx = ApiContext::default();
    let mut toolbar = Toolbar::default();
    toolbar.buttons.push(Button { image: 0, state: TBSTATE_ENABLED, text: "Go".encode_utf16().collect(), ..Default::default() });
    let button = toolbar.buttons[0].clone();
    let rect = Rect::new(10, 2, 70, 23);
    let list = Metrics { list: true, ..Metrics::default() };
    let r = text_rect(&toolbar, &list, &button, rect);
    assert_eq!(r, Rect::new(10 + EDGE + 16 + LIST_GAP + 2, 2, 70 - EDGE, 23));
    assert_eq!(text_origin(&list, r, 12), (r.left, 2 + (21 - 13) / 2));
    assert_eq!(image_origin(&toolbar, &list, &button, rect, (16, 15)), (10 + EDGE + PAD.0 / 2, 2 + PAD.1 / 2));
    let under = Metrics { images: 1, ..Metrics::default() };
    let rect = Rect::new(0, 0, 50, 36);
    let r = text_rect(&toolbar, &under, &button, rect);
    assert_eq!(r, Rect::new(EDGE, PAD.1 / 2 + 16 + 1, 50 - EDGE, 36));
    assert_eq!(text_origin(&under, r, 10), (EDGE + (46 - 10) / 2, r.top));
    assert_eq!(image_origin(&toolbar, &under, &button, rect, (16, 15)), ((50 - 16) / 2, PAD.1 / 2));
    let pressed = Button { state: TBSTATE_ENABLED | TBSTATE_PRESSED, ..button.clone() };
    assert_eq!(text_rect(&toolbar, &under, &pressed, rect), r.offset(1, 1));
    // DT_END_ELLIPSIS.
    let long: Vec<u16> = "Properties of the selection".encode_utf16().collect();
    let cut = fit_label(&ctx, &LabelFont::default(), &long, 40);
    assert!(String::from_utf16_lossy(&cut).ends_with("...") && cut.len() < long.len(), "{}", String::from_utf16_lossy(&cut));
    assert!(width_of(&ctx, &String::from_utf16_lossy(&cut)) <= 40);
    assert_eq!(fit_label(&ctx, &LabelFont::default(), &long, 1000), long);
}

/// #730: the labels are drawn in button text; a disabled one
/// embossed (white one pixel down and right, grey over it), never in
/// the text colour; each cut at its rectangle. Past the code page
/// through linked fonts.
#[test]
fn labels_are_drawn_enabled_and_disabled() {
    use crate::win32::gfx::Region;
    let ctx = ApiContext::default();
    let face = label_face();
    let units: Vec<u16> = NAME.encode_utf16().collect();
    let line = |ctx: &ApiContext, at: (i32, i32)| vec![LabelLine { units: units.clone(), line: Some(crate::win32::ttfont::FaceLine::new(ctx, face, &units)), at }];
    let clip = Rect::new(4, 2, 4 + crate::win32::ttfont::FaceLine::new(&ctx, face, &units).width(face), 2 + face.height);
    let labels = vec![
        Some(Label { lines: line(&ctx, (4, 2)), clip, disabled: false, indeterminate: false, colour: sys_color(18), highlight: sys_color(20), etched: true }),
        Some(Label { lines: line(&ctx, (4, 22)), clip: clip.offset(0, 20), disabled: true, indeterminate: false, colour: sys_color(18), highlight: sys_color(20), etched: true }),
        Some(Label { lines: line(&ctx, (4, 42)), clip: Rect::new(4, 42, 20, 42 + face.height), disabled: false, indeterminate: false, colour: sys_color(18), highlight: sys_color(20), etched: true }),
    ];
    let (w, h) = (clip.right + 40, 70);
    let mut surface = Surface::new(w, h, 32);
    surface.pixels = vec![0x00C0C0C0; (w * h) as usize];
    let mut p = user::Painter { surface: &mut surface, clip: Region::from_rect(Rect::new(0, 0, w, h)), ox: 0, oy: 0, mirror: None, zoom: Default::default() };
    draw_labels(&mut p, &labels, &LabelFont::default());
    let count = |rows: std::ops::Range<i32>, cols: std::ops::Range<i32>, colour: u32| {
        rows.flat_map(|y| cols.clone().map(move |x| (x, y))).filter(|&(x, y)| surface.pixels[(y * w + x) as usize] & 0xFFFFFF == colour & 0xFFFFFF).count()
    };
    assert!(count(0..20, 0..w, sys_color(18)) > 20, "the enabled label in button text");
    assert_eq!(count(0..20, clip.right..w, sys_color(18)), 0, "nothing past its rectangle");
    assert!(count(20..40, 0..w, sys_color(16)) > 20, "the disabled one grey");
    assert!(count(20..40, 0..w, sys_color(20)) > 5, "over white");
    assert_eq!(count(20..40, 0..w, sys_color(18)), 0);
    assert!(count(40..60, 0..20, sys_color(18)) > 0 && count(40..60, 20..w, sys_color(18)) == 0, "cut at its rectangle");
}

/// #750 with #751: the colours NM_CUSTOMDRAW gives (clrText,
/// clrBtnHighlight, TBCDRF_NOETCHEDEFFECT) apply to every line of a
/// wrapped label, and to a TrueType one drawn on the DC (both take
/// them from `label_colours`).
#[test]
fn custom_draw_colours_apply_to_every_line_of_a_label() {
    use crate::win32::gfx::Region;
    let ctx = ApiContext::default();
    let face = label_face();
    let units: Vec<u16> = NAME.encode_utf16().collect();
    let width = crate::win32::ttfont::FaceLine::new(&ctx, face, &units).width(face);
    let lines = (0..2).map(|n| LabelLine { units: units.clone(), line: Some(crate::win32::ttfont::FaceLine::new(&ctx, face, &units)), at: (4, 2 + n * face.height) }).collect();
    let red: Rgb = 0x00FF_0000;
    let label = Label { lines, clip: Rect::new(4, 2, 4 + width, 2 + 2 * face.height), disabled: false, indeterminate: false, colour: red, highlight: sys_color(20), etched: true };
    assert_eq!(label_colours(&label), (red, None));
    let (w, h) = (width + 8, 2 * face.height + 4);
    let mut surface = Surface::new(w, h, 32);
    surface.pixels = vec![0x00C0C0C0; (w * h) as usize];
    let mut p = user::Painter { surface: &mut surface, clip: Region::from_rect(Rect::new(0, 0, w, h)), ox: 0, oy: 0, mirror: None, zoom: Default::default() };
    draw_labels(&mut p, &[Some(label)], &LabelFont::default());
    let count = |rows: std::ops::Range<i32>| rows.flat_map(|y| (0..w).map(move |x| (x, y))).filter(|&(x, y)| surface.pixels[(y * w + x) as usize] & 0xFFFFFF == red).count();
    assert!(count(2..2 + face.height) > 10, "the first line in clrText");
    assert!(count(2 + face.height..2 + 2 * face.height) > 10, "the second line in clrText");
    // Disabled: grey, embossed in clrBtnHighlight unless
    // TBCDRF_NOETCHEDEFFECT.
    let blue: Rgb = 0x0000_00FF;
    let disabled = |etched| Label { lines: Vec::new(), clip: Rect::new(0, 0, 0, 0), disabled: true, indeterminate: false, colour: red, highlight: blue, etched };
    assert_eq!(label_colours(&disabled(true)), (sys_color(16), Some(blue)));
    assert_eq!(label_colours(&disabled(false)), (sys_color(16), None));
}

// ── #750: WM_SETFONT and text rows ───────────────────────────────

/// #750: WM_SETFONT gives the toolbar a font: WM_GETFONT gives it
/// back, the labels are measured again in it and the buttons sized to
/// them (TOOLBAR_SetFont, TOOLBAR_CalcToolbar), a line as tall as the
/// font's; WM_SETFONT(0) goes back to the GUI face. A raster face
/// (MS Sans Serif at 24 pixels) is OTW's bitmap face of that size.
#[test]
fn a_toolbar_measures_its_labels_in_the_font_wm_setfont_gives() {
    let (ctx, mut memory, hwnd) = labelled_toolbar(4, 0);
    add_buttons(&ctx, &mut memory, hwnd, &[(0, 1, 0, "Properties"), (1, 2, 0, "Go")]);
    let small = size_of_buttons(&ctx, &mut memory, hwnd);
    assert_eq!(small, (PAD.0 + width_of(&ctx, "Properties"), 16 + PAD.1 + 1 + 13));
    let big = font(&ctx, "MS Sans Serif", -24);
    assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, big, 1), 0);
    assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x0031, 0, 0), big, "WM_GETFONT");
    let face = ctx.shared.borrow().gdi.font(big).face();
    assert!(face.height > 13, "a bigger face: {}", face.height);
    let units: Vec<u16> = "Properties".encode_utf16().collect();
    let wide = crate::win32::ttfont::FaceLine::new(&ctx, face, &units).width(face);
    assert!(wide > small.0 - PAD.0);
    assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), (PAD.0 + wide, 16 + PAD.1 + 1 + face.height));
    let m = metrics(&ctx, hwnd);
    assert_eq!(m.text_height, face.height);
    let toolbar = with_toolbar(&ctx, hwnd, |t| t.clone());
    let labels = labels(&ctx, &toolbar, &m, &rects(&ctx, hwnd));
    let line = &labels[0].as_ref().unwrap().lines[0];
    assert_eq!(line.units, units, "whole in the bigger button");
    assert_eq!(line.line.as_ref().unwrap().width(face), wide, "laid out in the font's face");
    toolbar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, 0, 1);
    assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), small, "the default again");
}

/// #750: a TrueType font (DejaVu Sans) measures a label as
/// GetTextExtentPoint32W does, a line as tall as its tmHeight, and its
/// labels are drawn on the DC (no bitmap-face layout).
#[test]
fn a_toolbar_in_a_truetype_font_measures_as_gdi_does() {
    let (ctx, mut memory, hwnd) = labelled_toolbar(8, TBSTYLE_LIST);
    let dejavu = font(&ctx, "DejaVu Sans", -20);
    let Some(truetype) = crate::win32::ttfont::handle_font(&ctx.shared.borrow(), dejavu).filter(|f| f.face.win_family == "DejaVu Sans") else {
        eprintln!("skipping: DejaVu Sans is not in the fonts folder");
        return;
    };
    toolbar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, dejavu, 0);
    add_buttons(&ctx, &mut memory, hwnd, &[(-2, 1, BTNS_SHOWTEXT | BTNS_AUTOSIZE, NAME)]);
    let units: Vec<u16> = NAME.encode_utf16().collect();
    let width = crate::win32::ttfont::font_text_width(&ctx, dejavu, &units);
    let height = truetype.text_metrics().height;
    assert!(height > 13);
    assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), (2 * EDGE + 16 + width + PAD.0, height + PAD.1));
    let toolbar = with_toolbar(&ctx, hwnd, |t| t.clone());
    let m = metrics(&ctx, hwnd);
    let labels = labels(&ctx, &toolbar, &m, &rects(&ctx, hwnd));
    let line = &labels[0].as_ref().unwrap().lines[0];
    assert!(line.line.is_none(), "drawn on the DC");
    assert_eq!(line.units, units);
}

/// #866: a toolbar's button text is DrawText's line in both versions
/// of comctl32, kerned, and the button is sized by it (Windows,
/// LABELS guests, run 50367668728: "AVATAR To office" in DejaVu Sans
/// 16 inks 127 pixels, DrawTextW's, and a TBSTYLE_LIST button is
/// DT_CALCRECT's 128 and 11 wide where GetTextExtentPoint32W gives
/// 136).
#[test]
fn a_toolbars_label_is_draw_texts_line() {
    let (ctx, mut memory, hwnd) = labelled_toolbar(8, TBSTYLE_LIST);
    let dejavu = font(&ctx, "DejaVu Sans", -16);
    if !crate::win32::ttfont::handle_font(&ctx.shared.borrow(), dejavu).is_some_and(|f| f.face.win_family == "DejaVu Sans") {
        eprintln!("skipping: DejaVu Sans is not in the fonts folder");
        return;
    }
    let units: Vec<u16> = "AVATAR To office".encode_utf16().collect();
    let extent = crate::win32::ttfont::font_text_width(&ctx, dejavu, &units);
    let drawn = crate::win32::gdi::font_draw_text_width(&ctx, dejavu, &units).unwrap();
    assert!(drawn < extent, "the line is kerned: {drawn} for {extent}");
    // A font as a rebar has it measures as TextOut; a toolbar's as
    // DrawText.
    assert_eq!(LabelFont::of(&ctx, dejavu).width(&ctx, &units), extent);
    assert_eq!(LabelFont::of(&ctx, dejavu).drawn().width(&ctx, &units), drawn);
    assert!(matches!(LabelFont::default().drawn(), LabelFont::Face(_)), "a bitmap face stays one");
    toolbar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, dejavu, 0);
    assert_eq!(metrics(&ctx, hwnd).font.width(&ctx, &units), drawn);
    add_buttons(&ctx, &mut memory, hwnd, &[(-2, 1, BTNS_SHOWTEXT | BTNS_AUTOSIZE, "AVATAR To office")]);
    assert_eq!(with_toolbar(&ctx, hwnd, |t| t.buttons[0].label_width), drawn);
}

/// #887, as Windows (LABELS6 guest, run 50394543470): BCM_GETIDEALSIZE
/// measures a button's label as DT_CALCRECT does, kerned: "AVATAR To
/// office" in DejaVu Sans 16, 128 wide where GetTextExtentPoint32W
/// gives 136, makes a push button 136 x 27 and a check box 148 x 21.
#[test]
fn bcm_getidealsize_measures_a_kerned_label_as_dt_calcrect() {
    let ctx = ApiContext::default();
    let dejavu = font(&ctx, "DejaVu Sans", -16);
    if !crate::win32::ttfont::handle_font(&ctx.shared.borrow(), dejavu).is_some_and(|f| f.face.win_family == "DejaVu Sans") {
        eprintln!("skipping: DejaVu Sans is not in the fonts folder");
        return;
    }
    ctx.shared.borrow_mut().uxtheme.themed = true;
    for (hwnd, style, size) in [(0x900, 0x0, (136, 27)), (0x904, 0x3, (148, 21)), (0x908, 0x3 | 0x1000, (154, 27))] {
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "Button".into(), style: user::WS_CHILD | style, title: "AVATAR To office".into(), font: dejavu, width: 50, height: 20, ..Default::default() });
        assert_eq!(crate::win32::controls::button_ideal_size(&ctx, hwnd), Some(size), "style {style:#x}");
    }
}

/// #886, as Windows (LABELS and LABELS6 guests, run 50394543470,
/// "nnnnn mm nnnnnn" 150 wide in DejaVu Sans 16, a line of 19): a
/// TBSTYLE_LIST toolbar's BTNS_AUTOSIZE button without an image
/// (I_IMAGENONE) is its label and 11 wide (161), with or without an
/// image list; one with an image its label and 31 (181); both 25
/// high; TB_GETBUTTONSIZE is 177 x 25.
#[test]
fn a_list_toolbars_button_without_an_image_keeps_no_room_for_one() {
    for images in [false, true] {
        let (ctx, mut memory, hwnd) = labelled_toolbar(8, TBSTYLE_LIST);
        let dejavu = font(&ctx, "DejaVu Sans", -16);
        if !crate::win32::ttfont::handle_font(&ctx.shared.borrow(), dejavu).is_some_and(|f| f.face.win_family == "DejaVu Sans") {
            eprintln!("skipping: DejaVu Sans is not in the fonts folder");
            return;
        }
        if images {
            let list = 0x00A1_0004;
            ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().insert(list, ImageList { width: 16, height: 16, ..Default::default() });
            toolbar_proc(&ctx, &mut memory, hwnd, 0x430, 0, list); // TB_SETIMAGELIST
        }
        toolbar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, dejavu, 0);
        const PLAIN: &str = "nnnnn mm nnnnnn";
        add_buttons(&ctx, &mut memory, hwnd, &[(-2, 1, BTNS_SHOWTEXT | BTNS_AUTOSIZE, PLAIN), (0, 2, BTNS_SHOWTEXT | BTNS_AUTOSIZE, PLAIN), (-2, 3, BTNS_SHOWTEXT | BTNS_AUTOSIZE, "x")]);
        assert_eq!(with_toolbar(&ctx, hwnd, |t| t.buttons[0].label_width), 150, "DT_CALCRECT's, as on Windows");
        let (none, image, narrow) = (item_rect(&ctx, &mut memory, hwnd, 0), item_rect(&ctx, &mut memory, hwnd, 1), item_rect(&ctx, &mut memory, hwnd, 2));
        assert_eq!((none.width(), none.height()), (161, 25), "image list: {images}");
        assert_eq!((image.width(), image.height()), (181, 25), "image list: {images}");
        assert_eq!(narrow.width(), 21, "\"x\", 10 wide");
        assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), (177, 25), "image list: {images}");
        // The label of the one without an image starts near its edge.
        let toolbar = with_toolbar(&ctx, hwnd, |t| t.clone());
        let m = metrics(&ctx, hwnd);
        let labels = labels(&ctx, &toolbar, &m, &rects(&ctx, hwnd));
        let at = |index: usize| labels[index].as_ref().unwrap().lines[0].at.0;
        assert_eq!(at(0) - none.left, EDGE + PAD.0 / 2);
        assert_eq!(at(1) - image.left, EDGE + 16 + LIST_GAP + 2);
        assert!(at(0) + 150 <= none.right && at(1) + 150 <= image.right, "the labels inside their buttons");
    }
}

/// #750: DT_WORDBREAK: words go onto a line while they fit, the
/// last line takes the rest cut with "...", one row is the label on
/// one line.
#[test]
fn a_label_wraps_at_word_breaks_onto_its_rows() {
    let ctx = ApiContext::default();
    let font = LabelFont::default();
    let units = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    let text = units("Open the selected file now");
    let room = width_of(&ctx, "Open the");
    let lines = wrap_label(&ctx, &font, &text, room, 2);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0], units("Open the"));
    let last = String::from_utf16_lossy(&lines[1]);
    assert!(last.starts_with("sel") && last.ends_with("..."), "{last}");
    assert!(width_of(&ctx, &last) <= room);
    let lines = wrap_label(&ctx, &font, &text, room, 9);
    assert_eq!(lines, vec![units("Open the"), units("selected"), units("file now")]);
    assert_eq!(wrap_label(&ctx, &font, &units("Go"), room, 3), vec![units("Go")]);
    assert_eq!(wrap_label(&ctx, &font, &text, 1000, 1), vec![text.clone()]);
    assert_eq!(wrap_label(&ctx, &font, &text, room, 1), vec![fit_label(&ctx, &font, &text, room)]);
}

/// #750: TB_SETMAXTEXTROWS(2) with TB_SETBUTTONWIDTH's limit: a
/// label wider than the button wraps onto a second line under the
/// image, the buttons a line taller; one row again cuts it with "...".
#[test]
fn more_text_rows_wrap_a_label_and_make_the_buttons_taller() {
    let (ctx, mut memory, hwnd) = labelled_toolbar(4, 0);
    add_buttons(&ctx, &mut memory, hwnd, &[(0, 1, 0, "Open the selected file"), (1, 2, 0, "Go")]);
    let cap = PAD.0 + width_of(&ctx, "Open the selected");
    toolbar_proc(&ctx, &mut memory, hwnd, 0x43B, 0, (cap as u32) << 16);
    assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), (cap, 16 + PAD.1 + 1 + 13), "one line, cut");
    assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x43C, 2, 0), 1, "TB_SETMAXTEXTROWS");
    assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x43D, 0, 0), 2);
    assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), (cap, 16 + PAD.1 + 1 + 2 * 13), "two lines");
    let toolbar = with_toolbar(&ctx, hwnd, |t| t.clone());
    let m = metrics(&ctx, hwnd);
    let labels = labels(&ctx, &toolbar, &m, &rects(&ctx, hwnd));
    let first = labels[0].as_ref().unwrap();
    let texts: Vec<String> = first.lines.iter().map(|l| String::from_utf16_lossy(&l.units)).collect();
    assert_eq!(texts, ["Open the selected", "file"]);
    assert_eq!(first.lines[1].at.1, first.lines[0].at.1 + 13, "a line below");
    assert_eq!(labels[1].as_ref().unwrap().lines.len(), 1);
    // Labels that fit stay on one line: the buttons one line tall.
    toolbar_proc(&ctx, &mut memory, hwnd, 0x43B, 0, 0xFFFF | 0xFFFF << 16);
    assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd).1, 16 + PAD.1 + 1 + 13);
}
