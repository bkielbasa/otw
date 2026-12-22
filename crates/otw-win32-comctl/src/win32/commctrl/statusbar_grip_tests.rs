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
