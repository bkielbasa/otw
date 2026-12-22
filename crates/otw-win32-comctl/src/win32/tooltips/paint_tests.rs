//! Tests of a tip's painting and its NM_CUSTOMDRAW notifications.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::test_support::{PARENT, PARENT_PROC, TEXT, TI, TOOL, create_tip, hover, info, program, send, text_at};

/// #729: a shown tip is painted in COLOR_INFOBK with its text in
/// COLOR_INFOTEXT, past the code page too (linked fonts); a balloon
/// is a rounded region with its stem pointing at the pointer.
#[test]
fn a_tip_paints_its_text_on_infobk() {
    let (ctx, mut p) = program(4, true);
    let tip = create_tip(&ctx, &mut p, 0);
    let t = text_at(&mut p, TEXT, "Zażółć 漢字", true);
    info(&mut p, 0, 0, PARENT, 5, TOOL, t, 0);
    send(&ctx, &mut p, tip, TTM_ADDTOOLW, 0, TI);
    hover(&ctx, &mut p, tip, 20, 20);
    send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
    paint(&ctx, &mut p, tip);
    let shared = ctx.shared.borrow();
    let window = shared.gui.window(tip).unwrap();
    let surface = &shared.gdi.surfaces[&tip];
    let (back, fore) = (sys_color(24), sys_color(23));
    let pixels: Vec<u32> = (1..window.height - 1).flat_map(|y| (1..window.width - 1).map(move |x| (x, y))).filter_map(|(x, y)| surface.get(x, y)).collect();
    assert!(pixels.iter().filter(|&&c| c == back).count() > pixels.len() / 2, "on COLOR_INFOBK");
    assert!(pixels.iter().filter(|&&c| c == fore).count() > 20, "its text in COLOR_INFOTEXT");
    drop(shared);
    let region = balloon_region(120, 60, true, 30);
    assert!(region.contains(30, 0), "the stem's tip at the top");
    assert!(!region.contains(0, BALLOON_STEMHEIGHT), "a rounded corner");
    assert!(region.contains(60, 40) && !region.contains(100, 2));
    let region = balloon_region(120, 60, false, 30);
    assert!(region.contains(30, 59), "the stem's tip at the bottom");
}

/// #1013: a tip tells its tool's window of its measuring and drawing
/// with NM_CUSTOMDRAW and heeds its answers as `draw1013.c` ("tip")
/// saw comctl32 5 and 6 do on Windows Server 2025 (run 50516098386;
/// Server 2022 the same but for the fields left unset), its nineteen
/// cases replayed: tracking tips (to the parent or to a child window,
/// TTS_NOPREFIX, TTM_SETMAXTIPWIDTH, a balloon) shown, repainted,
/// moved and hidden, and tips shown by the pointer, with the answers
/// CDRF_NOTIFYPOSTPAINT, CDRF_NOTIFYITEMDRAW, CDRF_NEWFONT (a font
/// and red put in the DC), CDRF_SKIPDEFAULT at measuring, drawing or
/// both. Each notification's window, id, stage, flags and answer, in
/// order with TTN_SHOW and TTN_POP (a repaint repeated by one side's
/// window manager and not the other's counted once). The rectangles:
/// as it measures the text's size in the tip's font; as it draws
/// from the window's corners (OTW's fonts are not Windows'), a
/// balloon's top from where its text's room starts (#1041). The
/// window's size against the
/// plain case's, and whether red is left in the tip.
#[test]
fn a_tip_tells_its_tools_window_of_its_drawing_as_windows() {
    const CHILD: u32 = 0x180;
    // (name, style, tracking, to the child, answers at measuring and
    // drawing, a font put, red put, red without CDRF_NEWFONT,
    // TTM_SETMAXTIPWIDTH, the text.)
    type Case = (&'static str, u32, bool, bool, (u32, u32), bool, bool, bool, i32, &'static str);
    let (t, long) = ("A tip", "A longer tip that breaks into lines");
    let (post, item, newfont, skip) = (CDRF_NOTIFYPOSTPAINT, 0x20, CDRF_NEWFONT, CDRF_SKIPDEFAULT);
    let cases: [Case; 19] = [
        ("tracking, to the parent, answered 0", 0, true, false, (0, 0), false, false, false, -1, t),
        ("tracking, TTS_NOPREFIX, answered 0", TTS_NOPREFIX, true, false, (0, 0), false, false, false, -1, t),
        ("tracking, to the child, answered 0", 0, true, true, (0, 0), false, false, false, -1, t),
        ("tracking, CDRF_NOTIFYPOSTPAINT", 0, true, false, (post, post), false, false, false, -1, t),
        ("tracking, CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT", 0, true, false, (item | post, item | post), false, false, false, -1, t),
        ("tracking, CDRF_NEWFONT, nothing put in the DC", 0, true, false, (newfont, newfont), false, false, false, -1, t),
        ("tracking, CDRF_NEWFONT, a 30-pixel Arial and red put in the DC at both", 0, true, false, (newfont, newfont), true, true, false, -1, t),
        ("tracking, CDRF_NEWFONT, the font put at measuring only", 0, true, false, (newfont, 0), true, false, false, -1, t),
        ("tracking, CDRF_NEWFONT, the font and red put at drawing only", 0, true, false, (0, newfont), true, true, false, -1, t),
        ("tracking, red put in the DC without CDRF_NEWFONT", 0, true, false, (post, post), false, false, true, -1, t),
        ("tracking, CDRF_SKIPDEFAULT at both", 0, true, false, (skip, skip), false, false, false, -1, t),
        ("tracking, CDRF_SKIPDEFAULT at measuring only", 0, true, false, (skip, 0), false, false, false, -1, t),
        ("tracking, CDRF_SKIPDEFAULT at drawing only", 0, true, false, (0, skip), false, false, false, -1, t),
        ("tracking, CDRF_SKIPDEFAULT | CDRF_NOTIFYPOSTPAINT at drawing", 0, true, false, (0, skip | post), false, false, false, -1, t),
        ("tracking, TTM_SETMAXTIPWIDTH 60, answered 0", 0, true, false, (0, 0), false, false, false, 60, long),
        ("tracking, balloon, answered CDRF_NOTIFYPOSTPAINT", TTS_BALLOON, true, false, (post, post), false, false, false, -1, t),
        ("the pointer, to the parent, answered 0", 0, false, false, (0, 0), false, false, false, -1, t),
        ("the pointer, to the parent, CDRF_NOTIFYPOSTPAINT", 0, false, false, (post, post), false, false, false, -1, t),
        ("the pointer, to the child, answered 0", 0, false, true, (0, 0), false, false, false, -1, t),
    ];
    let c_hex = |v: u32| if v == 0 { "0".to_string() } else { format!("{v:#x}") };
    // A line as compared: the text's size as "text", the rest from
    // the window's corners (a balloon's top from its text's room).
    let normal = |line: &str, (w, h): (i32, i32), text: (i32, i32), balloon: bool| -> String {
        let line = line.trim();
        if !line.contains("NM_CUSTOMDRAW") {
            return line.to_string();
        }
        let (head, answer) = line.split_once(" -> ").unwrap();
        let head = head.split(" dc font").next().unwrap();
        let words: Vec<&str> = head.split(' ').collect();
        let at = words.iter().position(|&w| w == "rc").unwrap();
        let n = |i: usize| words[at + i].parse::<i32>().unwrap();
        let flags = u32::from_str_radix(words.last().unwrap().trim_start_matches("0x"), 16).unwrap();
        let rect = if flags & DT_CALCRECT != 0 {
            assert_eq!((n(1), n(2), n(3), n(4)), (0, 0, text.0, text.1), "{line}: the text's size");
            "text".to_string()
        } else if balloon {
            // (A balloon's from its sides, its top from where its
            // text's room starts and its bottom from the window's
            // bottom moved down as far, as `balloon_text_rect`
            // places it, #1041: OTW's line is not Windows' 15.)
            format!("{} {} {} {}", n(1), n(2) - (h - text.1), n(3) - w, n(4) - h - (h - text.1))
        } else {
            format!("{} {} {} {}", n(1), n(2), n(3) - w, n(4) - h)
        };
        let answer = u32::from_str_radix(answer.trim_start_matches("0x"), 16).unwrap();
        format!("{} rc {rect} {} uDrawFlags {} -> {}", words[..at].join(" "), words[at + 6..words.len() - 2].join(" "), c_hex(flags), c_hex(answer))
    };
    // Lines in units (a stage and its CDDS_POSTPAINT), a unit
    // repeated at once counted once.
    let units = |lines: Vec<String>| -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for line in lines {
            match out.last_mut() {
                Some(last) if line.contains(" POSTPAINT ") => *last = format!("{last} | {line}"),
                _ => out.push(line),
            }
        }
        out.dedup();
        out
    };
    let lf = crate::win32::gdi::LogFont { height: -30, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: b"Arial".to_vec() };
    let mut checked = 0;
    for (oracle, themed) in [(include_str!("../testdata/draw1013-windows.txt"), false), (include_str!("../testdata/draw1013v6-windows.txt"), true)] {
        let section: Vec<&str> = oracle.lines().skip_while(|l| !l.starts_with("tip (#1013)")).skip(1).take_while(|l| !l.starts_with("tree")).collect();
        let starts: Vec<usize> = (0..section.len()).filter(|&i| section[i].starts_with("    ") && !section[i].starts_with("     ")).collect();
        assert_eq!(starts.len(), cases.len());
        let mut plain = None;
        for (n, &start) in starts.iter().enumerate() {
            let (name, style, tracking, to_child, answers, font, red, red_always, max_width, text) = cases[n];
            assert_eq!(section[start].trim().trim_end_matches(':'), name);
            let lines = &section[start + 1..starts.get(n + 1).copied().unwrap_or(section.len())];
            let size_line = lines.iter().find(|l| l.trim_start().starts_with("shown, window")).unwrap();
            let words: Vec<&str> = size_line.split([' ', ',', ';']).filter(|w| !w.is_empty()).collect();
            let windows_size: (i32, i32) = (words[2].parse().unwrap(), words[4].parse().unwrap());
            let windows_red = !size_line.contains(" 0 red");
            let windows_text = lines.iter().find(|l| l.contains("uDrawFlags 0x4") || l.contains("uDrawFlags 0x6") || l.contains("uDrawFlags 0xc")).map(|l| {
                let w: Vec<&str> = l.split(' ').collect();
                let at = w.iter().position(|&x| x == "rc").unwrap();
                (w[at + 3].parse::<i32>().unwrap(), w[at + 4].parse::<i32>().unwrap())
            }).unwrap();
            // The steps and what Windows did in each.
            let steps: Vec<(&str, Vec<String>)> = {
                let mut steps = Vec::new();
                for l in lines {
                    if l.starts_with("     ") && !l.starts_with("      ") {
                        steps.push((l.trim().trim_end_matches(':'), Vec::new()));
                    } else if !l.trim_start().starts_with("shown,") {
                        steps.last_mut().unwrap().1.push(normal(l, windows_size, windows_text, style & TTS_BALLOON != 0));
                    }
                }
                steps
            };
            let (ctx, mut p) = program(4, true);
            ctx.shared.borrow_mut().uxtheme.themed = themed;
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: CHILD, wndproc: PARENT_PROC, parent: PARENT, style: WS_CHILD, x: 50, y: 50, width: 300, height: 200, visible: true, class: "Program".into(), ..Default::default() });
            p.ctx = Some(ctx.clone());
            p.draw_answers = answers;
            p.put_font = font.then(|| ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf.clone())));
            p.put_red = red;
            p.red_always = red_always;
            let tip = create_tip(&ctx, &mut p, style);
            let words = text_at(&mut p, TEXT, text, true);
            let owner = if to_child { CHILD } else { PARENT };
            if tracking {
                info(&mut p, 0, TTF_TRACK | TTF_ABSOLUTE, owner, 1, Rect::default(), words, 0);
            } else {
                info(&mut p, 0, TTF_IDISHWND, owner, u64::from(CHILD), Rect::default(), words, 0);
            }
            send(&ctx, &mut p, tip, TTM_ADDTOOLW, 0, TI);
            if max_width > -1 {
                send(&ctx, &mut p, tip, TTM_SETMAXTIPWIDTH, 0, max_width as u32);
            }
            send(&ctx, &mut p, tip, TTM_TRACKPOSITION, 0, 300 | (250 << 16));
            p.drawn.clear();
            let mut ours_size = (0, 0);
            for (step, expected) in &steps {
                match *step {
                    "shown" => {
                        send(&ctx, &mut p, tip, TTM_TRACKACTIVATE, 1, TI);
                    }
                    "repainted" => {
                        user::invalidate(&mut ctx.shared.borrow_mut().gui, tip, None, true, false);
                        user::update_window(&ctx, &mut p, tip);
                    }
                    "moved (TTM_TRACKPOSITION 320,260)" => {
                        send(&ctx, &mut p, tip, TTM_TRACKPOSITION, 0, 320 | (260 << 16));
                    }
                    "hidden" => {
                        send(&ctx, &mut p, tip, TTM_TRACKACTIVATE, 0, TI);
                    }
                    "the pointer on the child" => {
                        ctx.shared.borrow_mut().gui.cursor = (300, 250);
                        let msg = 0x2_3000;
                        crate::win32::x64::write_struct(&mut p, &crate::win32::x64::MSG, msg, &[CHILD, WM_MOUSEMOVE, 0, 150 | (100 << 16)]);
                        send(&ctx, &mut p, tip, TTM_RELAYEVENT, 0, msg);
                        send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
                    }
                    "TTM_POP" => {
                        send(&ctx, &mut p, tip, TTM_POP, 0, 0);
                    }
                    other => panic!("{other}"),
                }
                if *step == "shown" || *step == "the pointer on the child" {
                    ours_size = ctx.shared.borrow().gui.window(tip).map(|w| (w.width, w.height)).unwrap();
                }
                let shown: Vec<u16> = with_tip(&ctx, tip, |t| t.text.clone());
                let (_, tw, th) = layout_text(&ctx, tip, &shown);
                let ours: Vec<String> = p.drawn.drain(..).map(|l| normal(&l, ours_size, (tw, th), style & TTS_BALLOON != 0)).collect();
                assert_eq!(units(ours), units(expected.clone()), "themed {themed}, {name}: {step}");
                checked += 1;
            }
            // The size against the plain tip's, and the red.
            let (windows_plain, ours_plain) = *plain.get_or_insert((windows_size, ours_size));
            if style & TTS_BALLOON == 0 && max_width < 0 {
                let grown = |a: (i32, i32), b: (i32, i32)| (a.0 > b.0, a.1 > b.1);
                if font {
                    assert_eq!(grown(ours_size, ours_plain), grown(windows_size, windows_plain), "themed {themed}, {name}: grown");
                } else {
                    assert_eq!((ours_size.0 - ours_plain.0, ours_size.1 - ours_plain.1), (windows_size.0 - windows_plain.0, windows_size.1 - windows_plain.1), "themed {themed}, {name}: the size");
                }
            }
            if tracking {
                // Shown again to look at its pixels.
                send(&ctx, &mut p, tip, TTM_TRACKACTIVATE, 1, TI);
                let shared = ctx.shared.borrow();
                let surface = &shared.gdi.surfaces[&tip];
                let (w, h) = ours_size;
                let reds = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|&(x, y)| surface.get(x, y).is_some_and(|c| c & 0xFF_FFFF == 0xFF_0000)).count();
                assert_eq!(reds > 0, windows_red, "themed {themed}, {name}: red");
            }
        }
    }
    assert_eq!(checked, 2 * (16 * 4 + 3 * 2));
}

/// #1041: where a balloon draws its title and text and what
/// NM_CUSTOMDRAW tells of it, replayed from Windows Server 2025
/// (`scripts/windows-oracle/tip1041.c`, run 50546953512, kept as
/// `testdata/tip1041-windows.txt` and `tip1041v6-windows.txt`; Server
/// 2022 the same but for version 6's text widths): tracked balloons
/// with the stem at the top (TTF_ABSOLUTE, a point in the middle or
/// at the top) and at the bottom (a point at the screen's bottom), of
/// one, two and four lines, with a title (no icon, TTI_INFO,
/// TTI_INFO_LARGE) and with TTM_SETMARGIN. Each case's window size,
/// stem side and text size are Windows'; the rectangle CDDS_PREPAINT
/// and CDDS_POSTPAINT tell, the title's DrawText rectangle's corner
/// and the text's are compared.
#[test]
fn a_balloon_places_its_title_and_text_as_windows() {
    let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !(c.is_ascii_digit() || c == '-')).filter(|n| !n.is_empty() && *n != "-").map(|n| n.parse().unwrap()).collect() };
    let mut checked = 0;
    for (oracle, themed) in [(include_str!("../testdata/tip1041-windows.txt"), false), (include_str!("../testdata/tip1041v6-windows.txt"), true)] {
        let lines: Vec<&str> = oracle.lines().collect();
        let starts: Vec<usize> = (0..lines.len()).filter(|&i| lines[i].starts_with("    ") && !lines[i].starts_with("     ")).collect();
        assert_eq!(starts.len(), 5 * 11, "themed {themed}");
        for (n, &start) in starts.iter().enumerate() {
            let name = lines[start].trim().trim_end_matches(':');
            let case = &lines[start + 1..starts.get(n + 1).copied().unwrap_or(lines.len())];
            let repainted = case.iter().position(|l| l.trim() == "repainted:").unwrap();
            let rc = |l: &str| -> Rect {
                let n = numbers(l.split(" rc ").nth(1).unwrap().split(" uDrawFlags").next().unwrap());
                Rect::new(n[0], n[1], n[2], n[3])
            };
            // The text's size: the measuring stage's rectangle.
            let measured = rc(case.iter().find(|l| l.contains("PREPAINT rc 0 0")).unwrap());
            let pre = rc(case[repainted..].iter().find(|l| l.contains("NM_CUSTOMDRAW PREPAINT")).unwrap());
            let post = rc(case[repainted..].iter().find(|l| l.contains("NM_CUSTOMDRAW POSTPAINT")).unwrap());
            // window X,Y W x H, ...; rows: 0: .. 1: A..B
            let window = case.iter().find(|l| l.trim_start().starts_with("window ")).unwrap();
            let w = numbers(window.split(", client").next().unwrap());
            let size = (w[2], w[3]);
            let first = numbers(window.split(" 1: ").nth(1).unwrap().split(' ').next().unwrap());
            let below = first[1] - first[0] < 4;
            let margin = if name.starts_with("TTM_SETMARGIN") { Rect::new(5, 6, 7, 8) } else { Rect::default() };
            let margin = if themed { Rect::default() } else { margin };
            let icon = if name.contains("TTI_INFO_LARGE") { 4 } else if name.contains("TTI_INFO") { 1 } else { 0 };
            let titled = name.contains("title");
            let row = titled.then_some(if themed { BALLOON_TITLE_ROW_V6 } else { 15.max(if icon != 0 { 16 } else { 0 }) + 6 });
            let (told, title, text) = balloon_layout(themed, size, measured.height(), row, icon, below, margin);
            let single = !name.contains("lines") && !titled;
            let short = Rect::new(told.left, told.top, told.right - 1, told.bottom - 1);
            let ours_post = if !themed && single { short } else { told };
            assert_eq!((short, ours_post), (pre, post), "themed {themed}, {name}, below {below}: NM_CUSTOMDRAW");
            // The title's and the text's DrawText (the last ones,
            // which draw).
            let drawn: Vec<(Rect, &str)> = case[repainted..]
                .iter()
                .filter(|l| l.contains("DrawTextW") && !l.contains("flags 0xc") && !l.contains("flags 0xe"))
                .map(|l| {
                    let n = numbers(l.split(" rect ").nth(1).unwrap().split(" ->").next().unwrap());
                    (Rect::new(n[0], n[1], n[2], n[3]), l.rsplit('"').nth(1).unwrap())
                })
                .collect();
            if let Some((x, y)) = title {
                let (r, _) = drawn.iter().find(|(_, t)| *t == "Title" || t.starts_with("A much")).unwrap();
                assert_eq!((r.left, r.top), (x, y), "themed {themed}, {name}, below {below}: the title");
            }
            if let Some((r, _)) = drawn.iter().find(|(_, t)| t.starts_with("A ") && !t.starts_with("A much")) {
                assert_eq!((r.left, r.top), (text.left, text.top), "themed {themed}, {name}, below {below}: the text");
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 2 * 55);
}
