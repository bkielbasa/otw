//! Tests of a tip's size, lines and place against Windows' measurements.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::test_support::{BUF, PARENT, TEXT, TI, TOOL, create_tip, hover, info, program, send, text_at};

/// #885, as Windows (LABELS and LABELS6 guests, run 50394543470,
/// DejaVu Sans 16, a line of 19): a tip measures and draws its text in
/// the font WM_SETFONT gave it, as TextOut in comctl32 version 5 and
/// as DrawText, kerned, in version 6. A version 5 tip's window is its
/// text (GetTextExtentPoint32W's: 136 and 150) and 6 wide, a line
/// and 4 high: 142 and 156 by 23; a version 6 one's its text
/// (DT_CALCRECT's: 128 and 150) and 13 wide, a line and 5 high: 141
/// and 163 by 24. TTM_ADJUSTRECT's rectangles are Windows' too.
#[test]
fn a_tip_is_as_big_as_windows_makes_it_in_the_font_wm_setfont_gives() {
    let (ctx, mut p) = program(8, true);
    let tip = create_tip(&ctx, &mut p, TTS_NOPREFIX);
    let lf = crate::win32::gdi::LogFont { height: -16, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: b"DejaVu Sans".to_vec() };
    let dejavu = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf));
    if !crate::win32::ttfont::handle_font(&ctx.shared.borrow(), dejavu).is_some_and(|f| f.face.win_family == "DejaVu Sans") {
        eprintln!("skipping: DejaVu Sans is not in the fonts folder");
        return;
    }
    assert!(matches!(tip_font(&ctx, tip), LabelFont::Face(_)), "the GUI face without a font");
    send(&ctx, &mut p, tip, 0x0030, dejavu, 1);
    assert_eq!(send(&ctx, &mut p, tip, 0x0031, 0, 0), dejavu, "WM_GETFONT");
    // (text, GetTextExtentPoint32W's width, DT_CALCRECT's.)
    for (text, extent, drawn) in [("AVATAR To office", 136, 128), ("nnnnn mm nnnnnn", 150, 150)] {
        let units: Vec<u16> = text.encode_utf16().collect();
        with_tip(&ctx, tip, |t| t.text = units.clone());
        // The window is its client area and a border of 1.
        for (themed, size) in [(false, (extent + 6, 19 + 4)), (true, (drawn + 13, 19 + 5))] {
            ctx.shared.borrow_mut().uxtheme.themed = themed;
            let font = tip_font(&ctx, tip);
            assert!(matches!(font, LabelFont::TrueType { handle, lines, .. } if handle == dejavu && lines == themed), "version 6: {themed}");
            let (lines, width, height) = layout_text(&ctx, tip, &units);
            assert_eq!((lines, width, height), (vec![units.clone()], if themed { drawn } else { extent }, 19), "{text}, version 6: {themed}");
            let (w, h) = tip_size(&ctx, tip);
            assert_eq!((w + 2, h + 2), size, "{text}, version 6: {themed}");
        }
    }
    // TTM_ADJUSTRECT: a text rectangle's window rectangle, and back.
    for (themed, window) in [(false, Rect::new(97, 98, 202, 121)), (true, Rect::new(94, 98, 205, 121))] {
        ctx.shared.borrow_mut().uxtheme.themed = themed;
        let _ = crate::win32::gdi::write_rect(&mut p, BUF, Rect::new(100, 100, 200, 120));
        assert_eq!(send(&ctx, &mut p, tip, TTM_ADJUSTRECT, 1, BUF), 1);
        assert_eq!(crate::win32::gdi::read_rect(&mut p, BUF), Some(window), "version 6: {themed}");
        send(&ctx, &mut p, tip, TTM_ADJUSTRECT, 0, BUF);
        assert_eq!(crate::win32::gdi::read_rect(&mut p, BUF), Some(Rect::new(100, 100, 200, 120)));
    }
    // A tracked tip that is up takes a new text's size, and
    // TTM_GETBUBBLESIZE is its window's (a pixel more in version 6).
    for (themed, kerned, plain, bubble) in [(false, (142, 23), (156, 23), (156, 23)), (true, (141, 24), (163, 24), (164, 25))] {
        ctx.shared.borrow_mut().uxtheme.themed = themed;
        let size = |ctx: &ApiContext| ctx.shared.borrow().gui.window(tip).map(|w| (w.width, w.height)).unwrap();
        let t = text_at(&mut p, TEXT, "AVATAR To office", true);
        info(&mut p, 0, TTF_TRACK | TTF_ABSOLUTE, PARENT, 9, Rect::new(0, 0, 100, 100), t, 0);
        send(&ctx, &mut p, tip, TTM_ADDTOOLW, 0, TI);
        send(&ctx, &mut p, tip, TTM_TRACKPOSITION, 0, 10 | (10 << 16));
        send(&ctx, &mut p, tip, TTM_TRACKACTIVATE, 1, TI);
        assert_eq!(size(&ctx), kerned, "version 6: {themed}");
        let t = text_at(&mut p, TEXT, "nnnnn mm nnnnnn", true);
        info(&mut p, 0, 0, PARENT, 9, Rect::default(), t, 0);
        send(&ctx, &mut p, tip, TTM_UPDATETIPTEXTW, 0, TI);
        assert_eq!(size(&ctx), plain, "version 6: {themed}");
        assert_eq!(send(&ctx, &mut p, tip, TTM_GETBUBBLESIZE, 0, TI), bubble.0 | bubble.1 << 16, "version 6: {themed}");
        send(&ctx, &mut p, tip, TTM_TRACKACTIVATE, 0, TI);
        send(&ctx, &mut p, tip, TTM_DELTOOLW, 0, TI);
    }
}

/// #918, #971: a tracking tip's window is where TTM_TRACKPOSITION
/// says, with and without TTF_ABSOLUTE (off its tool); with
/// TTF_CENTERTIP half its window's size up and left of there; a
/// balloon's (TTS_BALLOON, whose window is its client area) at the
/// point with TTF_ABSOLUTE, 16 left of it without, half its width
/// left with TTF_CENTERTIP and not raised. Every tip tabs917 made on
/// Windows (Server 2022 and 2025, comctl32 version 5, run
/// 50482346371; the MIRROR guest's run 50472016596), before and
/// after it is moved by 37,11: "TTS_BALLOON, TTF_TRACK, off the
/// window, TTM_TRACKPOSITION 600,450: window 584,450..635,496".
#[test]
fn a_tracking_tips_window_is_at_the_point_it_is_put() {
    const ORACLE: &str = include_str!("../testdata/tabs917-windows.txt");
    let mut lines = ORACLE.lines().skip_while(|l| !l.starts_with("  tracking tooltips \"A tip\"")).skip(1);
    // "window 300,250..331,269": its left, top, width and height.
    let window = |text: &str| -> (i32, i32, i32, i32) {
        let at = text.split_once("window ").unwrap().1;
        let n: Vec<i32> = at.split([',', '.', ' ']).filter(|n| !n.is_empty()).take(4).map(|n| n.parse().unwrap()).collect();
        (n[0], n[1], n[2] - n[0], n[3] - n[1])
    };
    // Where Windows' window is from the point, as a share of its own
    // size or as a number of pixels; ours from the same point by the
    // same share of its size (its text is in another font here).
    let from = |windows: i32, size: i32, ours: i32| if windows == -(size / 2) { -(ours / 2) } else { windows };
    let mut tips = 0;
    while let Some(line) = lines.next().filter(|l| l.starts_with("    TT")) {
        let then = lines.next().unwrap();
        let (name, rest) = line.trim_start().split_once(", TTM_TRACKPOSITION ").unwrap();
        let (x, y) = rest.split_once(':').unwrap().0.split_once(',').unwrap();
        let (x, y): (u32, u32) = (x.parse().unwrap(), y.parse().unwrap());
        let style = if name.contains("TTS_BALLOON") { TTS_BALLOON } else { 0 };
        let flags = [("TTF_TRACK", TTF_TRACK), ("TTF_ABSOLUTE", TTF_ABSOLUTE), ("TTF_CENTERTIP", TTF_CENTERTIP)].iter().filter(|(n, _)| name.contains(n)).fold(0, |all, (_, bit)| all | bit);
        let (ctx, mut p) = program(4, false);
        let tip = create_tip(&ctx, &mut p, style);
        let t = text_at(&mut p, TEXT, "A tip", false);
        info(&mut p, 0, flags, PARENT, 1, Rect::default(), t, 0);
        send(&ctx, &mut p, tip, TTM_ADDTOOLA, 0, TI);
        send(&ctx, &mut p, tip, TTM_TRACKPOSITION, 0, x | (y << 16));
        info(&mut p, 0, 0, PARENT, 1, Rect::default(), 0, 0);
        send(&ctx, &mut p, tip, TTM_TRACKACTIVATE, 1, TI);
        let place = |ctx: &ApiContext| ctx.shared.borrow().gui.window(tip).map(|w| (w.x, w.y, w.width, w.height)).unwrap();
        for (at, windows, what) in [((x as i32, y as i32), window(line), ""), ((x as i32 + 37, y as i32 + 11), window(then), ", moved")] {
            if !what.is_empty() {
                send(&ctx, &mut p, tip, TTM_TRACKPOSITION, 0, at.0 as u32 | ((at.1 as u32) << 16));
            }
            let (ox, oy, ow, oh) = place(&ctx);
            let (wx, wy, ww, wh) = windows;
            assert_eq!((ox - at.0, oy - at.1), (from(wx - at.0, ww, ow), from(wy - at.1, wh, oh)), "{name}{what}: ours {ox},{oy} {ow} x {oh}, Windows' {wx},{wy} {ww} x {wh}");
        }
        tips += 1;
    }
    assert_eq!(tips, 9);
}

/// #971: a balloon's window is 26 wider than its line and 18 higher
/// and its stem (13), TTM_SETMARGIN's margins wider; TTM_ADJUSTRECT puts 12, 9, 11 and 8 round a
/// text rectangle and the margins TTM_SETMARGIN set; put with
/// TTF_ABSOLUTE it stays where it is put, past the screen's bottom
/// too. Windows (tabs968, run 50496630221, comctl32 version 5): the
/// one-line balloons, "the text 25 x 15 ..., window
/// 300,250..351,296"; "then TTM_TRACKPOSITION 300,740: window
/// 300,740..351,786".
#[test]
fn a_balloons_size_and_place_are_windows() {
    const ORACLE: &str = include_str!("../testdata/tabs968-windows.txt");
    let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit() && c != '-').filter(|n| !n.is_empty() && *n != "-").map(|n| n.parse().unwrap()).collect() };
    let lines: Vec<&str> = ORACLE.lines().skip_while(|l| !l.starts_with("  balloon tooltips")).collect();
    let mut checked = 0;
    for (at, line) in lines.iter().enumerate() {
        // (One line of text, no title: the probe's "Two\nlines" are
        // printed broken.)
        if !line.starts_with("    \"") || !line.contains("window") || line.contains("title") {
            continue;
        }
        let then = lines[at + 1];
        let text = line.trim_start().strip_prefix('"').unwrap().split('"').next().unwrap();
        let (_, rest) = line.split_once("margin ").unwrap();
        // margin, the text's width and height, its lines and their
        // height, the window, the client area, TTM_ADJUSTRECT's
        // rectangle and its answer.
        let n = numbers(rest);
        let (margin, (tw, th), window, adjusted) = (n[0], (n[1], n[2]), (n[5], n[6], n[7], n[8]), (n[15], n[16], n[17], n[18]));
        if n[3] != 1 {
            continue;
        }
        // (With TTM_SETMARGIN 5 Windows' balloon is 10 wider and 14
        // higher, "window 300,250..361,310": the margins make its
        // room higher, #981.)
        let margins = Rect::new(margin, margin, margin, margin);
        assert_eq!((window.2 - window.0, window.3 - window.1), balloon_size(false, (tw, th), th, None, 0, margins), "{text}: Windows' size");
        let (ctx, mut p) = program(4, false);
        let tip = create_tip(&ctx, &mut p, TTS_BALLOON);
        let t = text_at(&mut p, TEXT, text, false);
        info(&mut p, 0, TTF_TRACK | TTF_ABSOLUTE, PARENT, 1, Rect::default(), t, 0);
        send(&ctx, &mut p, tip, TTM_ADDTOOLA, 0, TI);
        if margin != 0 {
            let _ = crate::win32::gdi::write_rect(&mut p, 0x3_0000, Rect::new(margin, margin, margin, margin));
            send(&ctx, &mut p, tip, TTM_SETMARGIN, 0, 0x3_0000);
        }
        send(&ctx, &mut p, tip, TTM_TRACKPOSITION, 0, 300 | (250 << 16));
        info(&mut p, 0, 0, PARENT, 1, Rect::default(), 0, 0);
        send(&ctx, &mut p, tip, TTM_TRACKACTIVATE, 1, TI);
        let (_, ours_w, ours_h) = layout_text(&ctx, tip, &text.encode_utf16().collect::<Vec<u16>>());
        let place = |ctx: &ApiContext| ctx.shared.borrow().gui.window(tip).map(|w| (w.x, w.y, w.width, w.height)).unwrap();
        let (x, y, w, h) = place(&ctx);
        assert_eq!((x, y, w), (window.0, window.1, ours_w + 26 + 2 * margin), "{text}");
        assert_eq!(h, balloon_size(false, (ours_w, ours_h), tip_font(&ctx, tip).height(), None, 0, margins).1, "{text}: {h} high");
        let _ = crate::win32::gdi::write_rect(&mut p, 0x3_0000, Rect::new(100, 100, 200, 120));
        send(&ctx, &mut p, tip, TTM_ADJUSTRECT, 1, 0x3_0000);
        let r = crate::win32::gdi::read_rect(&mut p, 0x3_0000).unwrap();
        assert_eq!((r.left, r.top, r.right, r.bottom), adjusted, "{text}: TTM_ADJUSTRECT");
        let low = numbers(then.split_once("window ").unwrap().1);
        send(&ctx, &mut p, tip, TTM_TRACKPOSITION, 0, 300 | (740 << 16));
        assert_eq!((place(&ctx).0, place(&ctx).1), (low[0], low[1]), "{text}: at the screen's bottom");
        checked += 1;
    }
    assert_eq!(checked, 5);
}

/// #981: a balloon's size by its text, its font, its title (and the
/// title's icon) and TTM_SETMARGIN, in comctl32 version 5 and 6: every
/// balloon tabs980 measured on Windows (Server 2025, run 50505513634),
/// from the text's DT_CALCRECT and the title's width there.
#[test]
fn a_balloons_size_follows_its_lines_title_and_margins_as_on_windows() {
    let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit() && c != '-').filter(|n| !n.is_empty() && *n != "-").map(|n| n.parse().unwrap()).collect() };
    for (oracle, themed) in [(include_str!("../testdata/tabs980-windows.txt"), false), (include_str!("../testdata/tabs980v6-windows.txt"), true)] {
        // Version 6's titles' widths in the theme's title font.
        let theme_widths: Vec<(String, i32)> = oracle
            .lines()
            .find(|l| l.trim_start().starts_with("its metrics:"))
            .map(|l| l.split(" \"").skip(1).map(|t| (t.split('"').next().unwrap().to_string(), numbers(t.split_once("\" ").unwrap().1)[0])).collect())
            .unwrap_or_default();
        let mut checked = 0;
        for line in oracle.lines().skip_while(|l| !l.starts_with("  balloons")).skip(1).take_while(|l| l.starts_with("    ")) {
            // "A tip, title Title, TTI_INFO: font 15 high (leading 3 0), DT_CALCRECT 25 x 15, title bold 25 x 15 (font 15 high), icon 1, margin 0 0 0 0; window 75 x 76 at ..."
            let (note, rest) = line.trim_start().split_once(": font ").unwrap();
            // (Version 6 cuts this text at 100 into lines 96 wide at
            // most where DrawText's are 99: its own lines, #1003,
            // `a_version_6_tip_cuts_its_lines_as_on_windows`.)
            if themed && note == "wrapped at 100" {
                continue;
            }
            let font = numbers(rest)[0];
            let text = numbers(rest.split_once("DT_CALCRECT ").unwrap().1);
            let title = note.split_once("title ").map(|(_, t)| t.split(", ").next().unwrap().to_string());
            let title_width = title.as_ref().map(|t| {
                if themed {
                    theme_widths.iter().find(|(name, _)| name == t).unwrap_or_else(|| panic!("{t}'s width")).1
                } else {
                    numbers(rest.split_once("title bold ").unwrap().1)[0]
                }
            });
            let icon = rest.split_once("icon ").map_or(0, |(_, i)| numbers(i)[0] as u32);
            let m = numbers(rest.split_once("margin ").unwrap().1);
            let window = numbers(rest.split_once("window ").unwrap().1);
            let ours = balloon_size(themed, (text[0], text[1]), font, title_width, icon, Rect::new(m[0], m[1], m[2], m[3]));
            assert_eq!(ours, (window[0], window[1]), "version {}: {note}", if themed { 6 } else { 5 });
            checked += 1;
        }
        assert_eq!(checked, if themed { 67 } else { 68 }, "version 6 {themed}");
    }
    // tabs968's nine balloons too (lines of 15, "Two\nlines", three,
    // titles, a margin of 5).
    for (oracle, themed) in [(include_str!("../testdata/tabs968-windows.txt"), false), (include_str!("../testdata/tabs968v6-windows.txt"), true)] {
        let mut checked = 0;
        for line in oracle.lines().skip_while(|l| !l.starts_with("  balloon tooltips")).filter(|l| l.contains("lines of 15), window")) {
            let n = numbers(line.split_once("the text ").unwrap().1);
            let (text, window) = ((n[0], n[1]), (n[6] - n[4], n[7] - n[5]));
            let margin = numbers(line.split_once("margin ").unwrap().1)[0];
            // ("Title" is 25 wide in bold; the longer one 107; in
            // the theme's title font 29 and 132.)
            let title = if line.contains("A much longer title") { Some(if themed { 132 } else { 107 }) } else if line.contains("\"Title\"") { Some(if themed { 29 } else { 25 }) } else { None };
            assert_eq!(balloon_size(themed, text, 15, title, 0, Rect::new(margin, margin, margin, margin)), window, "{line}");
            checked += 1;
        }
        assert_eq!(checked, 9);
    }
}

/// #981: a version 6 balloon keeps no margins (TTM_SETMARGIN changes
/// neither its size nor TTM_ADJUSTRECT: "A tip, TTM_SETMARGIN 5 5 5
/// 5 ... window 50 x 45 ... 88,91..211,128"); a version 5 one does,
/// and is higher by its lines as `balloon_size` has it.
#[test]
fn a_version_6_balloon_has_no_margins() {
    for themed in [false, true] {
        let (ctx, mut p) = program(4, false);
        ctx.shared.borrow_mut().uxtheme.themed = themed;
        let tip = create_tip(&ctx, &mut p, TTS_BALLOON);
        with_tip(&ctx, tip, |t| t.text = "ab\nab\nab".encode_utf16().collect());
        let (_, w, h) = layout_text(&ctx, tip, &"ab\nab\nab".encode_utf16().collect::<Vec<u16>>());
        let font = tip_font(&ctx, tip).height();
        assert_eq!(h, 3 * font);
        let plain = tip_size(&ctx, tip);
        assert_eq!(plain, balloon_size(themed, (w, h), font, None, 0, Rect::default()));
        let _ = crate::win32::gdi::write_rect(&mut p, 0x3_0000, Rect::new(5, 5, 5, 5));
        send(&ctx, &mut p, tip, TTM_SETMARGIN, 0, 0x3_0000);
        let (dw, dh) = (tip_size(&ctx, tip).0 - plain.0, tip_size(&ctx, tip).1 - plain.1);
        let _ = crate::win32::gdi::write_rect(&mut p, 0x3_0000, Rect::new(100, 100, 200, 120));
        send(&ctx, &mut p, tip, TTM_ADJUSTRECT, 1, 0x3_0000);
        let r = crate::win32::gdi::read_rect(&mut p, 0x3_0000).unwrap();
        if themed {
            assert_eq!(((dw, dh), (r.left, r.top, r.right, r.bottom)), ((0, 0), (88, 91, 211, 128)));
        } else {
            assert_eq!(dw, 10);
            assert_eq!(dh, balloon_size(false, (w, h), font, None, 0, Rect::new(5, 5, 5, 5)).1 - plain.1);
            assert_eq!((r.left, r.top, r.right, r.bottom), (83, 86, 216, 133));
        }
    }
}

/// #1003: version 6 cuts a tip's lines itself, as `tips1003.c` saw
/// comctl32 6 do on Windows (Server 2025, run 50510467198): for two
/// texts, balloon and standard tips, fourteen maximum widths, the
/// strings it measured one by one (every DrawTextW at 0,y: the rest,
/// a word or character shorter each time), sized for; measured again
/// as it paints, cut at the widest line and 2, and the lines it drew;
/// the window as wide and high as the first lines and the margins.
#[test]
fn a_version_6_tip_cuts_its_lines_as_on_windows() {
    let oracle = include_str!("../testdata/tips1003v6-windows.txt");
    let quoted = |l: &str| l.split_once(" \"").unwrap().1.trim_end_matches('"').to_string();
    let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect() };
    let mut checked = 0;
    let mut lines = oracle.lines().skip_while(|l| !l.starts_with("lines")).take_while(|l| !l.starts_with("tree"));
    while let Some(line) = lines.next() {
        let Some((kind, max)) = line.trim_start().strip_suffix(':').and_then(|l| l.split_once(", TTM_SETMAXTIPWIDTH ")) else { continue };
        let max: i32 = max.parse().unwrap();
        // The calls up to the window's size.
        let mut measured: Vec<(String, i32)> = Vec::new();
        let mut painted: Vec<(String, i32)> = Vec::new();
        let mut drawn: Vec<String> = Vec::new();
        let mut window = (0, 0);
        for l in lines.by_ref() {
            let l = l.trim_start();
            if let Some(w) = l.strip_prefix("window ") {
                let n = numbers(w);
                window = (n[0], n[1]);
                break;
            }
            let Some(call) = l.strip_prefix("DrawTextW flags ") else { continue };
            let rect = numbers(call.split_once(" rect ").unwrap().1);
            if call.starts_with("0xa70") {
                drawn.push(quoted(l));
            } else if rect[0] == 0 {
                measured.push((quoted(l), rect[6] - rect[4]));
            } else {
                painted.push((quoted(l), rect[6] - rect[4]));
            }
        }
        // (The first string measured is the whole text.)
        let text = measured[0].0.clone();
        let widths: std::collections::HashMap<String, i32> = measured.iter().chain(&painted).cloned().collect();
        let cut = |max: i32| {
            let mut asked = Vec::new();
            let mut width_of = |u: &[u16]| {
                let t = String::from_utf16_lossy(u);
                asked.push(t.clone());
                *widths.get(&t).unwrap_or_else(|| panic!("{kind} at {max}: {t:?} was not measured on Windows"))
            };
            let lines: Vec<String> = tip_lines(&text.encode_utf16().collect::<Vec<_>>(), &mut width_of, Some(max), true, true).iter().map(|l| String::from_utf16_lossy(l)).collect();
            (lines, asked)
        };
        let names = |calls: &[(String, i32)]| calls.iter().map(|(t, _)| t.clone()).collect::<Vec<_>>();
        let (ours, asked) = cut(max);
        assert_eq!(asked, names(&measured), "{kind} at {max}: what is measured");
        let widest = ours.iter().map(|l| widths[l]).max().unwrap();
        // Drawn: cut again at the widest and 2.
        let (again, asked) = cut(widest + 2);
        assert_eq!(asked, names(&painted), "{kind} at {max}: what is measured as it is drawn");
        assert_eq!(again, drawn, "{kind} at {max}: the lines drawn");
        let height = ours.len() as i32 * 15;
        let size = if kind == "balloon" { balloon_size(true, (widest, height), 15, None, 0, Rect::default()) } else { (widest + 13, height + 5) };
        assert_eq!(size, window, "{kind} at {max}: the window");
        checked += 1;
    }
    assert_eq!(checked, 56);
    // A word wider alone is cut between its characters; a line feed
    // still ends a line.
    let mut ten = |u: &[u16]| u.len() as i32 * 10;
    let cut = |t: &str, max: i32, width: &mut dyn FnMut(&[u16]) -> i32| -> Vec<String> { tip_lines(&t.encode_utf16().collect::<Vec<_>>(), width, Some(max), true, true).iter().map(|l| String::from_utf16_lossy(l)).collect() };
    assert_eq!(cut("unbreakable a", 50, &mut ten), ["unbre", "akabl", "e a"]);
    assert_eq!(cut("one\ntwo three", 50, &mut ten), ["one", "two", "three"]);
    assert_eq!(cut("", 50, &mut ten), [""]);
}

/// #1009: a tip shown for the pointer starts where the cursor ends
/// below its hot spot, as `tips1003.c` saw comctl32 5 and 6 put it
/// on Windows (Server 2025, run 50510467198): every system cursor's
/// line replayed through the shape OTW shows for it, a program's own
/// cursors by their pictures; a balloon above the pointer, 16 left.
#[test]
fn a_tip_shows_below_the_pointers_cursor_as_on_windows() {
    use crate::win32::cursor::{PointerImage, Shape};
    let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit() && c != '-' && c != '+').filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect() };
    let mut checked = 0;
    for oracle in [include_str!("../testdata/tips1003-windows.txt"), include_str!("../testdata/tips1003v6-windows.txt")] {
        let standard = oracle.lines().skip_while(|l| !l.starts_with("  standard tip")).skip(1).take_while(|l| l.starts_with("    "));
        for line in standard {
            let line = line.trim_start();
            let offset = numbers(line.rsplit_once("; tip ").map_or("", |(_, t)| t.split_once(", ").unwrap().1));
            if let Some(id) = line.strip_prefix("IDC_") {
                let name = id.split([' ', '(']).next().unwrap();
                let shape = match name {
                    "ARROW" => Shape::Arrow,
                    "IBEAM" => Shape::IBeam,
                    "HAND" => Shape::Hand,
                    "CROSS" => Shape::Cross,
                    "WAIT" => Shape::Wait,
                    "APPSTARTING" => Shape::AppStarting,
                    "NO" => Shape::No,
                    "SIZEALL" => Shape::SizeAll,
                    "SIZENS" => Shape::SizeNs,
                    "SIZEWE" => Shape::SizeWe,
                    "SIZENWSE" => Shape::SizeNwse,
                    "SIZENESW" => Shape::SizeNesw,
                    "UPARROW" => Shape::UpArrow,
                    "HELP" => Shape::Help,
                    other => panic!("IDC_{other}"),
                };
                assert_eq!((0, pointer_drop(&shape.into())), (offset[0], offset[1]), "{line}");
                checked += 1;
            } else if let Some(made) = line.strip_prefix("made ") {
                // "made 32 x 32, hot spot 0,5, AND rows 0..9, XOR rows 0..-1 (...)": what
                // shows is the AND rows' and the XOR rows' together.
                let n = numbers(made.split(" (").next().unwrap());
                let (w, h, hot, and, xor) = (n[0], n[1], n[3], (n[4], n[5]), (n[6], n[7]));
                // (16 x 16 ones are one lower, 64 x 64 ones stop at 31
                // and those reaching no lower than the hot spot hide or
                // are put 0 or 1 below: not followed.)
                let lowest = and.1.max(xor.1);
                if w == 16 || w == 64 || lowest <= hot {
                    continue;
                }
                let mut pixels = vec![0u32; (w * h) as usize];
                for y in (and.0..=and.1).chain(xor.0..=xor.1) {
                    pixels[(y * w) as usize] = 0xFF00_0000;
                }
                let image = std::sync::Arc::new(PointerImage { width: w, height: h, hot: (n[2], hot), pixels });
                let pointer = crate::win32::cursor::Pointer { shape: Shape::Arrow, image: Some(image), drag: None };
                assert_eq!((0, pointer_drop(&pointer)), (offset[0], offset[1]), "{line}");
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 2 * (16 + 11));
    // A balloon: above the pointer, 16 to its left (51 x 46 there).
    let line = include_str!("../testdata/tips1003-windows.txt").lines().skip_while(|l| !l.starts_with("  balloon tip")).nth(1).unwrap();
    assert!(line.ends_with("tip 284,204..335,250, -16,-46 from the pointer"), "{line}");
    let tool = Tool { flags: TTF_IDISHWND | TTF_SUBCLASS, ..Tool::default() };
    let work = Rect::new(0, 0, 1024, 738);
    assert_eq!(placement(&tool, Rect::new(150, 150, 450, 350), (51, 46), None, (300, 250), 18, true, work, 768).0, Rect::sized(284, 204, 51, 46));
    // On the program's window: the arrow, and a hand a program set.
    let (ctx, mut p) = program(4, false);
    let tip = create_tip(&ctx, &mut p, 0);
    let t = text_at(&mut p, TEXT, "Open a file", false);
    info(&mut p, 0, 0, PARENT, 5, TOOL, t, 0);
    send(&ctx, &mut p, tip, TTM_ADDTOOLA, 0, TI);
    ctx.shared.borrow().gui.shown.set_cursor_handle(Shape::Hand.handle());
    hover(&ctx, &mut p, tip, 20, 20);
    send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
    let at = ctx.shared.borrow().gui.window(tip).map(|w| (w.x, w.y)).unwrap();
    assert_eq!(at, (120, 120 + 23), "below the hand");
}

/// #729: DrawText's lines: at line feeds always, between words where
/// a maximum width says (a long word whole), '&' prefixes out unless
/// TTS_NOPREFIX.
#[test]
fn a_tip_breaks_into_lines() {
    let mut width = |u: &[u16]| u.len() as i32 * 10;
    let lines = |t: &str, max: Option<i32>, no_prefix: bool, width: &mut dyn FnMut(&[u16]) -> i32| -> Vec<String> {
        tip_lines(&t.encode_utf16().collect::<Vec<_>>(), width, max, no_prefix, false).iter().map(|l| String::from_utf16_lossy(l)).collect()
    };
    assert_eq!(lines("one two three", None, false, &mut width), ["one two three"]);
    assert_eq!(lines("one\r\ntwo", None, false, &mut width), ["one", "two"]);
    assert_eq!(lines("one two three", Some(70), false, &mut width), ["one two", "three"]);
    assert_eq!(lines("unbreakable a", Some(50), false, &mut width), ["unbreakable", "a"]);
    assert_eq!(lines("&Save && go", None, false, &mut width), ["Save & go"]);
    assert_eq!(lines("&Save", None, true, &mut width), ["&Save"]);
}

/// #729: TTM_SETMAXTIPWIDTH makes the tip as many lines high as its
/// text breaks into, no wider than its widest; a balloon (TTS_BALLOON)
/// has its wider margins and room for its stem.
#[test]
fn the_tip_is_sized_for_its_lines() {
    let (ctx, mut p) = program(4, false);
    let tip = create_tip(&ctx, &mut p, 0);
    let (face, _) = faces();
    with_tip(&ctx, tip, |t| t.text = "one two three four".encode_utf16().collect());
    let one = tip_size(&ctx, tip);
    // (The client area: the text, 2 either side, 1 above and below.)
    assert_eq!(one, (face.text_width(b"one two three four") + 4, face.height + 2));
    send(&ctx, &mut p, tip, TTM_SETMAXTIPWIDTH, 0, face.text_width(b"one two three") as u32);
    assert_eq!(tip_size(&ctx, tip), (face.text_width(b"one two three") + 4, 2 * face.height + 2));
    let balloon = create_tip(&ctx, &mut p, TTS_BALLOON);
    assert_eq!(ctx.shared.borrow().gui.window(balloon).unwrap().style & WS_BORDER, 0, "a balloon frames its region itself");
    with_tip(&ctx, balloon, |t| t.text = "one".encode_utf16().collect());
    assert_eq!(tip_size(&ctx, balloon), balloon_size(false, (face.text_width(b"one"), face.height), face.height, None, 0, Rect::default()));
    assert_eq!(tip_size(&ctx, balloon), (face.text_width(b"one") + 26, face.height + 18 + BALLOON_STEMHEIGHT));
}

/// #729: where a tip goes: 20 pixels below the pointer, kept left of
/// the work area's right edge, above its tool when it would go past
/// the work area's bottom; centred below the tool with TTF_CENTERTIP.
#[test]
fn a_tip_stays_on_the_screen() {
    let work = Rect::new(0, 0, 1024, 740);
    let tool = Tool::default();
    let rect = Rect::new(100, 100, 200, 120);
    assert_eq!(placement(&tool, rect, (50, 20), None, (150, 110), 20, false, work, 768).0, Rect::sized(150, 130, 50, 20));
    assert_eq!(placement(&tool, rect, (50, 20), None, (1000, 110), 20, false, work, 768).0.right, 1022);
    let low = Rect::new(100, 720, 200, 740);
    assert_eq!(placement(&tool, low, (50, 20), None, (150, 730), 20, false, work, 768).0, Rect::sized(150, 698, 50, 20), "above its tool");
    let centred = Tool { flags: TTF_CENTERTIP, ..Tool::default() };
    assert_eq!(placement(&centred, rect, (50, 20), None, (0, 0), 20, false, work, 768).0, Rect::sized(125, 122, 50, 20));
}
