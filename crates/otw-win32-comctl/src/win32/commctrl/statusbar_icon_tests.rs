//! A status bar part's icon (#1291), replayed from Windows Server 2025,
//! comctl32 version 5 and 6 (`scripts/windows-oracle/sb1291.c`, run
//! 50900365383, kept as `testdata/sb1291-windows.txt` and
//! `sb1291v6-windows.txt`; Server 2022 the same but for a text's width
//! by a pixel).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

const V5: &str = include_str!("../testdata/sb1291-windows.txt");
const V6: &str = include_str!("../testdata/sb1291v6-windows.txt");
const SB_SETTEXTW: u32 = 0x40B;
const SB_GETTEXTW: u32 = 0x40D;
const SB_GETTEXTLENGTHW: u32 = 0x40C;
const SB_SETPARTS: u32 = 0x404;
const SB_SIMPLE: u32 = 0x409;
const SB_SETICON: u32 = 0x40F;
const SB_GETICON: u32 = 0x414;
/// The probe's icons: 16, 24 and 32 square.
const ICONS: [(u32, i32); 3] = [(0x50_0016, 16), (0x50_0024, 24), (0x50_0032, 32)];
const RED: u32 = 0xFF_0000;

/// A bar 784 wide and `height` high (a sizable parent's: room for the
/// grip) with the probe's icons.
fn bar(height: i32) -> (ApiContext, crate::win32::nt6::testing::Sparse, u32) {
    let ctx = ApiContext::default();
    let memory = crate::win32::nt6::testing::Sparse::new(8);
    let hwnd = 0x400;
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd, class: "msctls_statusbar32".into(), style: SBARS_SIZEGRIP, width: 784, height, visible: true, ..Default::default() });
        for (handle, size) in ICONS {
            let image = crate::win32::icon::IconImage { width: size, height: size, pixels: vec![Some(RED); (size * size) as usize] };
            shared.gui.icons.insert(handle, crate::win32::icon::Icon { large: image.clone(), small: image });
        }
    }
    (ctx, memory, hwnd)
}

fn set_parts(ctx: &ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, hwnd: u32, edges: &[i32]) {
    for (i, edge) in edges.iter().enumerate() {
        memory.write_u32(0x2_1000 + i as u32 * 4, *edge as u32).unwrap();
    }
    assert_eq!(status_proc(ctx, memory, hwnd, SB_SETPARTS, edges.len() as u32, 0x2_1000), 1);
}

fn set_text(ctx: &ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, hwnd: u32, wparam: u32, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    unicode::write_wide(memory, 0x2_2000, &units, true);
    assert_eq!(status_proc(ctx, memory, hwnd, SB_SETTEXTW, wparam, 0x2_2000), 1);
}

fn icon_named(name: &str) -> u32 {
    match name {
        "icon16" => ICONS[0].0,
        "icon24" => ICONS[1].0,
        "icon32" => ICONS[2].0,
        _ => 0,
    }
}

/// The (l, t, r, b) after `marker` in `line`.
fn rect_after(line: &str, marker: &str) -> Option<Rect> {
    let rest = &line[line.find(marker)? + marker.len()..];
    if !rest.starts_with('(') {
        return None;
    }
    let n: Vec<i32> = rest[1..rest.find(')')?].split(", ").map(|n| n.parse().unwrap()).collect();
    Some(Rect::new(n[0], n[1], n[2], n[3]))
}

/// SB_GETICON after each SB_SETICON, SB_SIMPLE and SB_SETPARTS of the
/// probe, as Windows answers it in both versions: a part's icon while
/// the part is there (SB_SETPARTS with fewer parts drops it for good),
/// -1's apart from the parts' and kept in and out of simple mode, a
/// part set in simple mode kept; SB_SETICON answers 1 even for a part
/// there is not and for 255, which keep nothing; NULL takes it off.
#[test]
fn sb_geticon_answers_as_windows() {
    for oracle in [V5, V6] {
        let (ctx, mut memory, hwnd) = bar(22);
        set_parts(&ctx, &mut memory, hwnd, &[200, 400, -1]);
        let mut seen = 0;
        let mut check = |ctx: &ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, label: &str| {
            let line = oracle.lines().find_map(|l| l.strip_prefix(&format!("  {label}: "))).unwrap_or_else(|| panic!("{label}"));
            let words: Vec<&str> = line.split(' ').collect();
            for pair in words.chunks(2) {
                let part: i32 = pair[0].parse().unwrap();
                assert_eq!(status_proc(ctx, memory, hwnd, SB_GETICON, part as u32, 0), icon_named(pair[1]), "{label}: SB_GETICON {part}");
            }
            seen += 1;
        };
        let set = |ctx: &ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, part: i32, icon: u32| {
            assert_eq!(status_proc(ctx, memory, hwnd, SB_SETICON, part as u32, icon), 1, "SB_SETICON {part}");
        };
        set_parts(&ctx, &mut memory, hwnd, &[100, 200, 300, -1]);
        check(&ctx, &mut memory, "made, 4 parts");
        set(&ctx, &mut memory, 0, ICONS[0].0);
        set(&ctx, &mut memory, 2, ICONS[2].0);
        set(&ctx, &mut memory, 5, ICONS[0].0);
        set(&ctx, &mut memory, 255, ICONS[1].0);
        check(&ctx, &mut memory, "after SB_SETICON 0, 2, 5, 255");
        set(&ctx, &mut memory, -1, ICONS[1].0);
        check(&ctx, &mut memory, "after SB_SETICON -1");
        status_proc(&ctx, &mut memory, hwnd, SB_SIMPLE, 1, 0);
        check(&ctx, &mut memory, "SB_SIMPLE TRUE");
        set(&ctx, &mut memory, -1, ICONS[2].0);
        set(&ctx, &mut memory, 1, ICONS[0].0);
        check(&ctx, &mut memory, "after SB_SETICON -1, 1 in simple mode");
        status_proc(&ctx, &mut memory, hwnd, SB_SIMPLE, 0, 0);
        check(&ctx, &mut memory, "SB_SIMPLE FALSE");
        set_parts(&ctx, &mut memory, hwnd, &[200, -1]);
        check(&ctx, &mut memory, "SB_SETPARTS 200, -1");
        set_parts(&ctx, &mut memory, hwnd, &[100, 200, 300, -1]);
        check(&ctx, &mut memory, "SB_SETPARTS 4 again");
        set(&ctx, &mut memory, 0, 0);
        set(&ctx, &mut memory, -1, 0);
        check(&ctx, &mut memory, "after SB_SETICON 0 NULL, -1 NULL");
        set(&ctx, &mut memory, 1, ICONS[0].0);
        set(&ctx, &mut memory, 1, ICONS[0].0);
        check(&ctx, &mut memory, "after");
        assert_eq!(seen, 10);
    }
}

/// Where each part's icon and text go, for every drawing line of both
/// versions (themed, the theme taken off, classic; with and without the
/// grip; SBT_NOBORDERS, SBT_POPOUT, SBT_OWNERDRAW; simple mode; 16, 24
/// and 32; the bar's own font and DejaVu Sans 16): the icon at its own
/// size, centred in the part's height rounded toward 0 (the box of its
/// colours is that, cut to the bar); a text at the left moved right by
/// the icon and 4, the icon at the part's left and 2 in; a centred text
/// moved by half of that, a right-aligned one not at all, the icon 4
/// before the text (the ink of DejaVu Sans's R starts a pixel in). The
/// text's own place is OTW's (its font), so it is compared as a move
/// (of its ink's right: ClearType puts a pixel before DejaVu's T).
#[test]
fn a_parts_icon_goes_where_windows_draws_it() {
    let mut lines = 0;
    for (oracle, v6) in [(V5, false), (V6, true)] {
        for line in oracle.lines().filter(|l| l.contains("icon's colours")) {
            let field = |name: &str| -> String { line.split(&format!("{name} ")).nth(1).unwrap().split([',', ':']).next().unwrap().to_string() };
            let part: i32 = field("part").parse().unwrap();
            let flags = u32::from_str_radix(&field("flags"), 16).unwrap();
            let size: i32 = field("icon").parse().unwrap();
            let height: i32 = line.split(" x ").nth(1).unwrap().split(';').next().unwrap().parse().unwrap();
            let text = if line.contains("text \"\\t\\tRight\"") { "\t\tRight" } else if line.contains("text \"\\tCentred\"") { "\tCentred" } else { "Text" };
            let colours = rect_after(line, "icon's colours ").unwrap();
            let ink = rect_after(line, "ink with the icon ");
            let alone = rect_after(line, "text alone ");
            let windows_rect = rect_after(line, "SB_GETRECT 1 ");

            let (ctx, mut memory, hwnd) = bar(height);
            ctx.shared.borrow_mut().uxtheme.themed = v6 && line.starts_with("  themed");
            set_parts(&ctx, &mut memory, hwnd, &[200, 400, -1]);
            let (target, index) = if part == -1 {
                status_proc(&ctx, &mut memory, hwnd, SB_SIMPLE, 1, 0);
                (255, 0)
            } else {
                (part as u32, part as usize)
            };
            set_text(&ctx, &mut memory, hwnd, target | flags, text);
            let layout = |ctx: &ApiContext| {
                let rects = status_rects(ctx, hwnd);
                let status = with_status(ctx, hwnd, |s| s.clone());
                let texts = status_texts(ctx, &status, &status_font(ctx, hwnd), &rects);
                (rects[index], texts[index].at, texts[index].icon.clone())
            };
            let (_, without, none) = layout(&ctx);
            assert!(none.is_none());
            let icon = ICONS.iter().find(|i| i.1 == size).unwrap().0;
            status_proc(&ctx, &mut memory, hwnd, SB_SETICON, part as u32, icon);
            let (rect, with, placed) = layout(&ctx);
            let (ix, iy, image) = placed.unwrap_or_else(|| panic!("{line}"));
            assert_eq!((image.width, image.height), (size, size), "its own size: {line}");
            if let Some(windows) = windows_rect {
                assert_eq!((rect.left, rect.top), (windows.left, windows.top), "{line}");
            }
            // Its rows, cut to the bar, as Windows's colours.
            assert_eq!((iy.max(0), (iy + size).min(height)), (colours.top, colours.bottom), "rows: {line}");
            let moved = with.0 - without.0;
            match (text, ink, alone) {
                ("Text", _, _) => {
                    assert_eq!(ix - rect.left, colours.left - rect.left, "at the left and 2 in: {line}");
                    assert_eq!(ix - rect.left, 2, "{line}");
                    if flags & SBT_OWNERDRAW == 0 {
                        let (ink, alone) = (ink.unwrap(), alone.unwrap());
                        assert_eq!(moved, ink.right - alone.right, "the text moved by the icon and 4: {line}");
                    }
                }
                (_, Some(ink), Some(alone)) => {
                    assert_eq!(moved, ink.right - alone.right, "the text moved: {line}");
                    assert_eq!(with.0 - (ix + size), 4, "{line}");
                    let moved_icon = rect_after(line, "with the text ").unwrap();
                    assert_eq!((moved_icon.top, moved_icon.bottom), (colours.top, colours.bottom), "{line}");
                    assert!((4..=5).contains(&(ink.left - moved_icon.right)), "the icon 4 before the text's ink: {line}");
                }
                // An owner-drawn part's tabs are no text: its icon at the left.
                _ => assert_eq!(ix - rect.left, colours.left - windows_rect.unwrap().left, "{line}"),
            }
            lines += 1;
        }
    }
    assert_eq!(lines, 35 + 70);
}

/// When a text counts as cut off for the tooltip (#1267's rule): wider
/// than the part less 3, and less the icon and 5, as each sweep of the
/// probe found it, part widths from the text's less 4 to its and 48:
/// the width GetTextExtentPoint32 gives in version 5 and with the theme
/// taken off, DrawText's (kerned) in a themed version 6.
#[test]
fn a_text_is_cut_off_as_windows_decides_with_an_icon() {
    let mut sweeps = 0;
    for (oracle, v6) in [(V5, false), (V6, true)] {
        let mut theme_off = false;
        let mut width = 0;
        for line in oracle.lines().take_while(|l| !l.starts_with("drawing")) {
            if line == "  theme off:" {
                theme_off = true;
            }
            if let Some(rest) = line.strip_prefix("  cut off: the text is ") {
                let n: Vec<i32> = rest.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect();
                width = if v6 && !theme_off { n[1] } else { n[0] };
            }
            let Some(rest) = line.strip_prefix("    icon ") else { continue };
            let icon: i32 = rest.split(':').next().unwrap().parse().unwrap();
            let n: Vec<i32> = rest.split_once("widths ").unwrap().1.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect();
            let (from, fits) = (n[0], n[1]);
            for part in from..=from + 52 {
                let windows = part < fits;
                assert_eq!(cut_off(width, part, (icon > 0).then_some(icon)), windows, "{line}: text {width} in {part}");
            }
            sweeps += 1;
        }
    }
    assert_eq!(sweeps, 8 + 16);
    // As a bar decides it: a text that fits its part is cut off once
    // the part has an icon it no longer fits beside.
    let (ctx, mut memory, hwnd) = bar(22);
    let text: Vec<u16> = "Twelve chars here".encode_utf16().collect();
    let width = status_font(&ctx, hwnd).width(&ctx, &text);
    set_parts(&ctx, &mut memory, hwnd, &[width + 3, -1]);
    set_text(&ctx, &mut memory, hwnd, 0, "Twelve chars here");
    assert!(!status_text_cut(&ctx, hwnd, 0), "fits in its width and 3");
    status_proc(&ctx, &mut memory, hwnd, SB_SETICON, 0, ICONS[0].0);
    set_text(&ctx, &mut memory, hwnd, 0, "Twelve chars here");
    assert!(status_text_cut(&ctx, hwnd, 0), "not beside a 16 icon");
    set_parts(&ctx, &mut memory, hwnd, &[width + 3 + 21, -1]);
    set_text(&ctx, &mut memory, hwnd, 0, "Twelve chars here");
    assert!(!status_text_cut(&ctx, hwnd, 0), "beside it in 21 more");
}

/// The icon's pixels are drawn: a 16 one in the part, a 32 one in a bar
/// 22 high from its top row to its bottom one, over the bar's edge; a
/// handle that is no icon draws nothing.
#[test]
fn a_status_bar_draws_its_parts_icons() {
    for themed in [false, true] {
        let (ctx, mut memory, hwnd) = bar(22);
        ctx.shared.borrow_mut().uxtheme.themed = themed;
        set_parts(&ctx, &mut memory, hwnd, &[200, 400, -1]);
        status_proc(&ctx, &mut memory, hwnd, SB_SETICON, 0, ICONS[0].0);
        status_proc(&ctx, &mut memory, hwnd, SB_SETICON, 1, ICONS[2].0);
        status_proc(&ctx, &mut memory, hwnd, SB_SETICON, 2, 0x1234);
        set_text(&ctx, &mut memory, hwnd, 1 | SBT_OWNERDRAW, "");
        paint_status(&ctx, &mut memory, hwnd);
        let surface = ctx.shared.borrow().gdi.surfaces[&hwnd].clone();
        let at = |x: i32, y: i32| surface.get(x, y).unwrap() & 0xFF_FFFF;
        // 16 in part 0 (0, 2, 200, 22): from (2, 4) to (18, 20).
        assert_eq!((at(2, 4), at(17, 19)), (RED, RED), "themed {themed}");
        assert_ne!(at(1, 4), RED);
        assert_ne!(at(2, 3), RED);
        assert_ne!(at(18, 19), RED);
        assert_ne!(at(2, 20), RED);
        // 32 in part 1 (202, 2, 400, 22), owner-drawn: from (204, -4).
        assert_eq!((at(204, 0), at(235, 21)), (RED, RED));
        assert_ne!(at(236, 10), RED);
        assert!((402..766).all(|x| (0..22).all(|y| at(x, y) != RED)), "no icon in part 2");
    }
}

/// In simple mode SB_GETTEXT and SB_GETTEXTLENGTH answer the simple
/// text for a part (not for 255); out of it the part's own.
#[test]
fn sb_gettext_answers_the_simple_text_in_simple_mode() {
    for oracle in [V5, V6] {
        let (ctx, mut memory, hwnd) = bar(22);
        set_parts(&ctx, &mut memory, hwnd, &[200, 400, -1]);
        set_text(&ctx, &mut memory, hwnd, 1, "One");
        status_proc(&ctx, &mut memory, hwnd, SB_SIMPLE, 1, 0);
        set_text(&ctx, &mut memory, hwnd, 255, "Simple");
        let lengths = |ctx: &ApiContext, memory: &mut crate::win32::nt6::testing::Sparse| -> String {
            [0, 1, 255].map(|part| format!("{part} {:x}", status_proc(ctx, memory, hwnd, SB_GETTEXTLENGTHW, part, 0))).join(", ")
        };
        let line = oracle.lines().find_map(|l| l.strip_prefix("  simple, parts' texts \"\" and \"One\", simple \"Simple\": SB_GETTEXTLENGTHW ")).unwrap();
        assert_eq!(lengths(&ctx, &mut memory), line);
        for part in 0..2 {
            let got = status_proc(&ctx, &mut memory, hwnd, SB_GETTEXTW, part, 0x2_3000);
            let shown = String::from_utf16_lossy(&unicode::read_wstr(&mut memory, 0x2_3000));
            assert!(oracle.contains(&format!("  simple: SB_GETTEXTW {part} -> {got:x} \"{shown}\"")), "{part}: {got:x} {shown}");
        }
        status_proc(&ctx, &mut memory, hwnd, SB_SIMPLE, 0, 0);
        let line = oracle.lines().find_map(|l| l.strip_prefix("  not simple: SB_GETTEXTLENGTHW ")).unwrap();
        assert_eq!(lengths(&ctx, &mut memory), line);
    }
}
