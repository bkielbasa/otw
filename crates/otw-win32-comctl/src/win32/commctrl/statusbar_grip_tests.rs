//! The room a status bar's last part leaves for the size grip (#1303) and
//! the width its text is measured by (#1304), replayed from Windows
//! Server 2025 (`scripts/windows-oracle/sb1303.c`, run 50934911185, kept
//! as `testdata/sb1303-windows.txt` and `sb1303v6-windows.txt`; Server
//! 2022 the same but for the bars' height, 1 more or less) and, for the
//! text, `sb1291v6-windows.txt`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::font;

const V5: &str = include_str!("../testdata/sb1303-windows.txt");
const V6: &str = include_str!("../testdata/sb1303v6-windows.txt");
const FONTS_V5: &str = include_str!("../testdata/sb1343-windows.txt");
const FONTS_V6: &str = include_str!("../testdata/sb1343v6-windows.txt");
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const WS_MAXIMIZE_PARENT: bool = true;

/// SB_GETRECT 2 and 1 of a bar with parts (100, 200, -1) made in a parent
/// of `parent_style`, `width` wide.
fn rects(themed: bool, theme_off: bool, parent_style: u32, width: i32, style: u32, maximized: bool) -> (Rect, Rect) {
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(8);
    let (parent, hwnd) = (0x300, 0x400);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.uxtheme.themed = themed;
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: parent, style: parent_style, width, height: 300, visible: true, nc_override: Some((0, 0, 0, 0)), ..Default::default() });
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd, parent, style: user::WS_CHILD | style, class: "msctls_statusbar32".into(), title: "Ready".into(), visible: true, ..Default::default() });
    }
    status_proc(&ctx, &mut memory, hwnd, 0x0001, 0, 0);
    for (i, edge) in [100u32, 200, u32::MAX].iter().enumerate() {
        memory.write_u32(0x2_1000 + i as u32 * 4, *edge).unwrap();
    }
    status_proc(&ctx, &mut memory, hwnd, 0x404, 3, 0x2_1000);
    {
        let mut shared = ctx.shared.borrow_mut();
        if theme_off {
            shared.uxtheme.unthemed_windows.insert(hwnd);
        }
        shared.gui.window_mut(parent).unwrap().maximized = maximized;
    }
    let mut rect = |part: u32| {
        assert_eq!(status_proc(&ctx, &mut memory, hwnd, 0x40A, part, 0x2_0000), 1);
        gdi::read_rect(&mut memory, 0x2_0000).unwrap()
    };
    let two = rect(2);
    (two, rect(1))
}

/// The (l, t, r) of `SB_GETRECT n` in a replayed line.
fn windows_rect(line: &str, n: u32) -> (i32, i32, i32) {
    let rest = &line[line.find(&format!("SB_GETRECT 2 ("))
        .map(|at| if n == 2 { at + "SB_GETRECT 2 (".len() } else { line[at..].find("1 (").unwrap() + at + 3 })
        .unwrap()..];
    let v: Vec<i32> = rest[..rest.find(')').unwrap()].split(", ").map(|n| n.parse().unwrap()).collect();
    (v[0], v[1], v[2])
}

/// The lines of the replay's block headed `name`.
fn block<'a>(oracle: &'a str, name: &str) -> Vec<&'a str> {
    let header = format!("  {name}");
    let mut lines = oracle.lines().skip_while(|l| *l != header);
    assert!(lines.next().is_some(), "{name}");
    lines.take_while(|l| l.starts_with("    ")).collect()
}

/// A bar leaves 18 at its right for the grip, 16 when it draws themed
/// (version 6 with its theme on), and nothing in a maximized parent; the
/// theme taken off and given back changes it at once.
#[test]
fn a_status_bars_last_part_leaves_the_room_windows_does_for_the_grip() {
    let thick = WS_OVERLAPPEDWINDOW;
    let plain = WS_OVERLAPPEDWINDOW & !user::WS_THICKFRAME;
    let mut cases: Vec<(String, u32, i32, u32)> = Vec::new();
    for width in [200, 404, 1000] {
        cases.push((format!("WS_OVERLAPPEDWINDOW, client {width}, SBARS_SIZEGRIP"), thick, width, SBARS_SIZEGRIP));
        cases.push((format!("WS_OVERLAPPEDWINDOW, client {width}, no grip"), thick, width, 0));
    }
    for (name, parent, width, style) in [
        ("CCS_TOP, no grip", thick, 404, CCS_TOP),
        ("CCS_TOP | SBARS_SIZEGRIP", thick, 404, CCS_TOP | SBARS_SIZEGRIP),
        ("WS_POPUP | WS_THICKFRAME, no grip", user::WS_POPUP | user::WS_THICKFRAME, 286, 0),
        ("WS_POPUP | WS_THICKFRAME, SBARS_SIZEGRIP", user::WS_POPUP | user::WS_THICKFRAME, 286, SBARS_SIZEGRIP),
        ("WS_POPUP | WS_CAPTION, no grip", user::WS_POPUP | 0x00C0_0000, 284, 0),
        ("WS_POPUP | WS_CAPTION, SBARS_SIZEGRIP", user::WS_POPUP | 0x00C0_0000, 284, SBARS_SIZEGRIP),
        ("WS_CHILD of a sizable window, no grip", user::WS_CHILD, 300, 0),
        ("WS_CHILD of a sizable window, SBARS_SIZEGRIP", user::WS_CHILD, 300, SBARS_SIZEGRIP),
        ("no WS_THICKFRAME, no grip", plain, 404, 0),
        ("no WS_THICKFRAME, SBARS_SIZEGRIP", plain, 404, SBARS_SIZEGRIP),
    ] {
        cases.push((name.into(), parent, width, style));
    }
    let mut checked = 0;
    for (oracle, v6) in [(V5, false), (V6, true)] {
        for (name, parent, width, style) in &cases {
            for line in block(oracle, name) {
                let label = line.trim_start().split(':').next().unwrap();
                let theme_off = match label {
                    "themed" | "theme back" | "after WM_SIZE" => false,
                    "theme off" | "theme off, SB_SETPARTS again" => true,
                    other => panic!("{other}"),
                };
                let (two, one) = rects(v6, theme_off, *parent, *width, *style, false);
                let (l, t, r) = windows_rect(line, 2);
                assert_eq!((two.left, two.top, two.right), (l, t, r), "{name}: {line}");
                let (l, t, r) = windows_rect(line, 1);
                assert_eq!((one.left, one.top, one.right), (l, t, r), "{name}: {line}");
                checked += 1;
            }
        }
    }
    // 16 cases: version 6 prints five lines each (themed, theme off, parts
    // again, theme back, WM_SIZE), version 5 two.
    assert_eq!(checked, 16 * 5 + 16 * 2);
    // A parent maximized: none, in both versions, with and without the
    // style, and the bar made before it or after; restored, the usual.
    for (oracle, v6) in [(V5, false), (V6, true)] {
        for (name, style) in [("made in the maximized parent, SBARS_SIZEGRIP", SBARS_SIZEGRIP), ("made in the maximized parent, no grip", 0)] {
            for line in block(oracle, name) {
                let (two, _) = rects(v6, line.contains("theme off"), thick, 1024, style, WS_MAXIMIZE_PARENT);
                assert_eq!((two.left, two.top, two.right), windows_rect(line, 2), "{name}: {line}");
                assert_eq!(two.right, 1024);
            }
        }
        let (restored, _) = rects(v6, false, thick, 404, SBARS_SIZEGRIP, false);
        let line = block(oracle, "restored again, SBARS_SIZEGRIP")[0];
        assert_eq!(restored.right, windows_rect(line, 2).2, "{line}");
    }
    assert_eq!((grip_room(0, false, false, false), grip_room(SBARS_SIZEGRIP, false, false, false), grip_room(0, true, false, false)), (0, 18, 18));
    assert_eq!((grip_room(SBARS_SIZEGRIP, false, true, false), grip_room(0, true, true, false), grip_room(0, false, true, false)), (16, 16, 0));
    assert_eq!((grip_room(SBARS_SIZEGRIP, true, false, true), grip_room(SBARS_SIZEGRIP, true, true, true)), (0, 0));
}

/// #1304: a bar's text is measured as drawn (kerned) while the bar draws
/// themed and as GetTextExtentPoint32 gives it once its theme is taken
/// off, in a themed program: in DejaVu Sans 16, "AVATAR To office" is
/// 128 and 136, and a part 135 wide cuts it off only in the second case
/// (sb1291v6-windows.txt: "Twelve chars here" fits a part 96 wide
/// themed, 97 after SetWindowTheme(L"", L"")).
#[test]
fn a_status_bars_text_is_measured_by_the_bars_own_theme() {
    let oracle = include_str!("../testdata/sb1291v6-windows.txt");
    let line = oracle.lines().find(|l| l.starts_with("    icon 0: cut at part widths 90: cut 96: fits")).unwrap();
    assert!(line.contains("cut 96: fits"), "themed");
    let off = oracle.lines().skip_while(|l| *l != "  theme off:").find(|l| l.starts_with("    icon 0:")).unwrap();
    assert!(off.contains("cut 97: fits"), "theme off");
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(8);
    let (parent, hwnd) = (0x300, 0x400);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.uxtheme.themed = true;
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: parent, width: 400, height: 300, visible: true, ..Default::default() });
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd, parent, style: user::WS_CHILD, class: "msctls_statusbar32".into(), width: 400, height: 20, visible: true, ..Default::default() });
    }
    let dejavu = font(&ctx, "DejaVu Sans", -16);
    if !crate::win32::ttfont::handle_font(&ctx.shared.borrow(), dejavu).is_some_and(|f| f.face.win_family == "DejaVu Sans") {
        eprintln!("skipping: DejaVu Sans is not in the fonts folder");
        return;
    }
    status_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, dejavu, 1);
    let units: Vec<u16> = "AVATAR To office".encode_utf16().collect();
    assert_eq!(status_font(&ctx, hwnd).width(&ctx, &units), 128, "themed");
    ctx.shared.borrow_mut().uxtheme.unthemed_windows.insert(hwnd);
    assert_eq!(status_font(&ctx, hwnd).width(&ctx, &units), 136, "theme off");
    for (off, cut) in [(false, false), (true, true)] {
        if off {
            ctx.shared.borrow_mut().uxtheme.unthemed_windows.insert(hwnd);
        } else {
            ctx.shared.borrow_mut().uxtheme.unthemed_windows.remove(&hwnd);
        }
        with_status(&ctx, hwnd, |s| s.parts = vec![135, -1]);
        unicode::write_wide(&mut memory, 0x2_2000, &units, true);
        assert_eq!(status_proc(&ctx, &mut memory, hwnd, 0x40B, 0, 0x2_2000), 1);
        assert_eq!(status_text_cut(&ctx, hwnd, 0), cut, "theme off: {off}");
    }
}

const HIT_V5: &str = include_str!("../testdata/sb1316-windows.txt");
const HIT_V6: &str = include_str!("../testdata/sb1316v6-windows.txt");

/// One look of the hit-test round: the bar (`name` is the case's header
/// line in the oracle, `look` the line's label) made as it was, its
/// window `width` x `height` in the parent's client, and WM_NCHITTEST's
/// answers along each of the oracle's rows (screen columns, relative to
/// the bar's left, runs `[from..to]=answer`).
fn hit_rows(v6: bool, name: &str, look: &str, header: &str, rows: &[&str]) -> Vec<String> {
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(8);
    let (parent, hwnd) = (0x300, 0x400);
    let word = |marker: &str| header[header.find(marker).unwrap() + marker.len()..].split([' ', ',', ';']).next().unwrap().to_string();
    let style = u32::from_str_radix(&word("style "), 16).unwrap();
    let ex_style = u32::from_str_radix(&word("ex "), 16).unwrap();
    let (width, height): (i32, i32) = (word("window ").parse().unwrap(), header.rsplit(" x ").next().unwrap().trim().parse().unwrap());
    let maximized = name.starts_with("maximized");
    let parent_style = if name.starts_with("WS_POPUP | WS_CAPTION") { user::WS_POPUP | 0x00C0_0000 } else { WS_OVERLAPPEDWINDOW };
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.uxtheme.themed = v6;
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: parent, style: parent_style, x: 100, y: 100, width: width + 40, height: 300, visible: true, nc_override: Some((0, 0, 0, 0)), maximized, ..Default::default() });
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd, parent, style: user::WS_CHILD | style, ex_style, class: "msctls_statusbar32".into(), title: "Ready".into(), visible: true, ..Default::default() });
    }
    status_proc(&ctx, &mut memory, hwnd, 0x0001, 0, 0);
    {
        let mut shared = ctx.shared.borrow_mut();
        let bar = shared.gui.window_mut(hwnd).unwrap();
        (bar.x, bar.y, bar.width, bar.height) = (10, 200, width, height);
        if look.starts_with("theme off") {
            shared.uxtheme.unthemed_windows.insert(hwnd);
        }
    }
    let rect = user::window_screen_rect(&ctx.shared.borrow().gui, hwnd);
    rows.iter()
        .map(|row| {
            let at: i32 = row.trim_start().strip_prefix("row ").unwrap().split(':').next().unwrap().parse().unwrap();
            let mut runs: Vec<(i32, i32, u32)> = Vec::new();
            for x in rect.left - 2..=rect.right + 1 {
                let lparam = (x as u32 & 0xFFFF) | (((rect.top + at) as u32 & 0xFFFF) << 16);
                let answer = status_proc(&ctx, &mut memory, hwnd, 0x0084, 0, lparam);
                match runs.last_mut() {
                    Some(run) if run.2 == answer => run.1 = x - rect.left,
                    _ => runs.push((x - rect.left, x - rect.left, answer)),
                }
            }
            let runs: Vec<String> = runs.iter().map(|(from, to, answer)| format!(" [{from}..{to}]={}", *answer as i32)).collect();
            format!("row {at}:{}", runs.concat())
        })
        .collect()
}

/// #1342, replayed from Windows Server 2025 and 2022 (sb1303.c round 1316,
/// run 50978914639, `testdata/sb1316-windows.txt` and
/// `sb1316v6-windows.txt`): a bar answers WM_NCHITTEST with
/// HTBOTTOMRIGHT from 17 columns before its right (15 when it draws
/// themed), HTBOTTOMLEFT over the first 18 (16) when mirrored, whatever
/// the row, where it leaves room for a grip (the style or a sizable
/// parent; none in a maximized parent); the rest is the window's own.
#[test]
fn a_status_bars_grip_zone_is_as_windows_for_each_bar_kind_and_parent_state() {
    let mut checked = 0;
    for (oracle, v6) in [(HIT_V5, false), (HIT_V6, true)] {
        let lines: Vec<&str> = oracle.lines().skip_while(|l| *l != "round hit").skip(1).take_while(|l| *l != "round height").collect();
        let mut name = "";
        let mut at = 0;
        while at < lines.len() {
            let line = lines[at];
            if !line.starts_with("    ") {
                name = line.trim();
                at += 1;
                continue;
            }
            let look = line.trim().split(':').next().unwrap();
            let rows: Vec<&str> = lines[at + 1..at + 6].to_vec();
            let seen = hit_rows(v6, name, look, line, &rows);
            for (seen, windows) in seen.iter().zip(&rows) {
                assert_eq!(seen, windows.trim(), "{name}: {look}");
            }
            checked += 1;
            at += 6;
        }
    }
    // Version 5 prints one look of each of 8 cases, version 6 three or
    // four of them.
    assert_eq!(checked, 8 + 20);
}

/// #1342: a bar measures its own height when it is made and at each
/// WM_SETFONT, by the theme it has then: 23 whatever its font while it
/// draws themed, a line and 7 (20 at least) when its theme is off;
/// SetWindowTheme, WM_SIZE and SB_SETPARTS change nothing until the next
/// WM_SETFONT (sb1303.c round 1316, run 50978914639: "made", "WM_SETFONT",
/// "theme off, WM_SETFONT", "theme back, WM_SETFONT" and "theme back,
/// WM_SIZE" of `sb1316v6-windows.txt`, in the Segoe UI 9 of the bar's own
/// font, where the unthemed bar is 22; version 5 22).
#[test]
fn a_status_bar_measures_its_height_by_its_own_theme_when_made_and_at_wm_setfont() {
    // What Windows printed for the bar's own font (tmHeight 15).
    let steps = |oracle: &str| -> Vec<(String, i32)> {
        let lines: Vec<&str> = oracle.lines().skip_while(|l| *l != "  Segoe UI -12: tmHeight 15, tmExternalLeading 0, tmAscent 12").skip(1).take_while(|l| l.starts_with("    ")).collect();
        lines.iter().map(|l| (l.trim().split(':').next().unwrap().to_string(), l.split("window ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap())).collect()
    };
    let v6 = steps(HIT_V6);
    let v5 = steps(HIT_V5);
    assert_eq!(v6.iter().map(|(_, h)| *h).collect::<Vec<_>>(), [23, 23, 23, 23, 23, 22, 23, 23, 42]);
    assert_eq!(v5.iter().map(|(_, h)| *h).collect::<Vec<_>>(), [22, 22, 22, 22, 22]);
    let mut memory = crate::win32::nt6::testing::Sparse::new(8);
    let (parent, hwnd) = (0x300, 0x400);
    for themed in [true, false] {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.uxtheme.themed = themed;
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: parent, width: 404, height: 300, visible: true, nc_override: Some((0, 0, 0, 0)), ..Default::default() });
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd, parent, style: user::WS_CHILD, class: "msctls_statusbar32".into(), title: "Ready".into(), visible: true, ..Default::default() });
        }
        let segoe = crate::win32::controls::command_link_fonts(&ctx).1;
        if !super::test_support::has_selawik(&ctx, segoe) {
            eprintln!("skipping: Segoe UI is not Selawik here");
            return;
        }
        let high = |ctx: &ApiContext| ctx.shared.borrow().gui.window(hwnd).map(|w| w.height).unwrap();
        let mut seen = Vec::new();
        status_proc(&ctx, &mut memory, hwnd, 0x0001, 0, 0);
        seen.push(high(&ctx));
        status_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, segoe, 1);
        seen.push(high(&ctx));
        status_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, segoe, 1);
        seen.push(high(&ctx));
        status_proc(&ctx, &mut memory, hwnd, 0x0005, 0, 404 | (300 << 16));
        seen.push(high(&ctx));
        // The parent made larger and the bar told.
        ctx.shared.borrow_mut().gui.window_mut(parent).unwrap().height = 340;
        status_proc(&ctx, &mut memory, hwnd, 0x0005, 0, 404 | (340 << 16));
        seen.push(high(&ctx));
        // SetWindowTheme(L"", L""): the same height until WM_SETFONT.
        ctx.shared.borrow_mut().uxtheme.unthemed_windows.insert(hwnd);
        status_proc(&ctx, &mut memory, hwnd, 0x0005, 0, 404 | (340 << 16));
        status_proc(&ctx, &mut memory, hwnd, 0x404, 0, 0);
        seen.push(high(&ctx));
        status_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, segoe, 1);
        seen.push(high(&ctx));
        // SetWindowTheme(NULL, NULL): the same again, until WM_SETFONT.
        ctx.shared.borrow_mut().uxtheme.unthemed_windows.remove(&hwnd);
        status_proc(&ctx, &mut memory, hwnd, 0x0005, 0, 404 | (340 << 16));
        seen.push(high(&ctx));
        status_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, segoe, 1);
        seen.push(high(&ctx));
        let expected: [i32; 9] = if themed { [23, 23, 23, 23, 23, 23, 22, 22, 23] } else { [22, 22, 22, 22, 22, 22, 22, 22, 22] };
        assert_eq!(seen, expected, "the program themed: {themed}");
    }
}

/// The numbers of a "round fonts" line of `sb1343-windows.txt`: its
/// lfHeight, tmHeight, tmInternalLeading, and the bar's height (the one
/// with its theme off in `sb1343v6-windows.txt`).
fn font_lines(text: &str, face: &str) -> Vec<(i32, i32, i32, i32)> {
    let number = |line: &str, marker: &str| -> i32 { line[line.find(marker).unwrap() + marker.len()..].split([' ', ',', ':']).next().unwrap().parse().unwrap() };
    text.lines()
        .filter(|l| l.starts_with(&format!("  {face} w400 h-")))
        .map(|l| {
            let bar = if l.contains("theme off ") { number(l, "theme off ") } else { number(l, "bar ") };
            (-number(l, " h"), number(l, "tmHeight "), number(l, "intlead "), bar)
        })
        .collect()
}

/// #1343, as Windows (sb1303.c round 1343, run 50987798704, Windows
/// Server 2025 and 2022, `sb1343-windows.txt`, and with the theme off
/// `sb1343v6-windows.txt`): a bar whose font is a TrueType one is as high
/// as the font's tmHeight and tmInternalLeading and 4, 20 at least, in
/// every size of Segoe UI from -6 to -60 pixels (234 lines of 8 faces and
/// the stock fonts fit the rule); a themed bar is 23.
#[test]
fn a_status_bar_in_a_truetype_font_is_as_high_as_its_text_and_leading_and_4() {
    let mut memory = crate::win32::nt6::testing::Sparse::new(8);
    let (parent, hwnd) = (0x300, 0x400);
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: parent, width: 404, height: 300, visible: true, nc_override: Some((0, 0, 0, 0)), ..Default::default() });
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd, parent, style: user::WS_CHILD, class: "msctls_statusbar32".into(), title: "Ready".into(), visible: true, ..Default::default() });
    }
    let segoe = crate::win32::controls::command_link_fonts(&ctx).1;
    if !super::test_support::has_selawik(&ctx, segoe) {
        eprintln!("skipping: Segoe UI is not Selawik here");
        return;
    }
    status_proc(&ctx, &mut memory, hwnd, 0x0001, 0, 0);
    let (v5, v6) = (font_lines(FONTS_V5, "Segoe UI"), font_lines(FONTS_V6, "Segoe UI"));
    assert_eq!(v5, v6, "version 5 and version 6 with the theme off");
    assert!(v5.len() >= 28);
    for (height, line, leading, bar) in v5 {
        assert_eq!(bar, 20.max(line + leading + 4), "Windows: Segoe UI -{height}");
        let handle = font(&ctx, "Segoe UI", -height);
        let metrics = crate::win32::ttfont::handle_font(&ctx.shared.borrow(), handle).unwrap().text_metrics();
        status_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, handle, 1);
        let got = ctx.shared.borrow().gui.window(hwnd).map(|w| w.height).unwrap();
        // (Selawik is Segoe UI's size to a pixel in most sizes: where it
        // is not, the bar follows the font's own tmHeight and leading.)
        assert_eq!(got, 20.max(metrics.height + metrics.internal_leading + 4), "Segoe UI -{height}: tmHeight {} leading {}", metrics.height, metrics.internal_leading);
        if (metrics.height, metrics.internal_leading) == (line, leading) {
            assert_eq!(got, bar, "Segoe UI -{height}");
        }
    }
    // The themed bar: 23 whatever the font.
    ctx.shared.borrow_mut().uxtheme.themed = true;
    status_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, font(&ctx, "Segoe UI", -32), 1);
    assert_eq!(ctx.shared.borrow().gui.window(hwnd).map(|w| w.height).unwrap(), 23);
}

/// #1343, as Windows (the same run, "round min height and borders"):
/// SB_SETMINHEIGHT answers 0 and does not change the bar until its next
/// WM_SIZE or WM_SETFONT; then the bar is as high as its font needs or
/// the minimum and 2, whichever is more (min 30: 22 -> 32, 50 -> 52; 10
/// leaves it; Segoe UI -20: 40 stays at 30 and is 62 at 60).
#[test]
fn sb_setminheight_makes_the_bar_the_minimum_and_2_at_the_next_wm_size() {
    let mut memory = crate::win32::nt6::testing::Sparse::new(8);
    let (parent, hwnd) = (0x300, 0x400);
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: parent, width: 404, height: 300, visible: true, nc_override: Some((0, 0, 0, 0)), ..Default::default() });
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd, parent, style: user::WS_CHILD, class: "msctls_statusbar32".into(), title: "Ready".into(), visible: true, ..Default::default() });
    }
    let segoe = crate::win32::controls::command_link_fonts(&ctx).1;
    if !super::test_support::has_selawik(&ctx, segoe) {
        eprintln!("skipping: Segoe UI is not Selawik here");
        return;
    }
    let lines: Vec<&str> = FONTS_V5.lines().skip_while(|l| *l != "round min height and borders").collect();
    let number = |line: &str, marker: &str| -> i32 { line[line.find(marker).unwrap() + marker.len()..].split([' ', ',', ':']).next().unwrap().parse().unwrap() };
    let mut checked = 0;
    for line in lines.iter().filter(|l| l.contains("Segoe UI -20, min") || l.contains("Segoe UI -32, min")) {
        let (font_height, minimum) = (if line.contains("-20") { -20 } else { -32 }, number(line, ", min "));
        let handle = font(&ctx, "Segoe UI", font_height);
        status_proc(&ctx, &mut memory, hwnd, 0x0001, 0, 0);
        status_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, handle, 1);
        let high = |ctx: &ApiContext| ctx.shared.borrow().gui.window(hwnd).map(|w| w.height).unwrap();
        assert_eq!(status_proc(&ctx, &mut memory, hwnd, 0x408, minimum as u32, 0), 0, "{line}");
        assert_eq!(high(&ctx), number(line, "immediately "), "{line}");
        status_proc(&ctx, &mut memory, hwnd, 0x0005, 0, 404 | (300 << 16));
        assert_eq!(high(&ctx), number(line, "after WM_SIZE "), "{line}");
        status_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, handle, 1);
        assert_eq!(high(&ctx), number(line, "after WM_SETFONT "), "{line}");
        // A bar of another font starts anew.
        status_proc(&ctx, &mut memory, hwnd, 0x408, 0, 0);
        checked += 1;
    }
    assert_eq!(checked, 3);
    let _ = FONTS_V6;
}
