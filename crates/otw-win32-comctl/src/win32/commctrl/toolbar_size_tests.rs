//! Tests of a toolbar's hit testing, font, button sizes and divider as Windows has them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{HOT_BUTTONS, TB_HWND, add_buttons, font, has_selawik, hot_toolbar, item_rect, labelled_toolbar, pixel, size_of_buttons};

/// #918: TB_HITTEST answers a button's index, a negative for a
/// separator and off the buttons, the count above them: every line
/// tabs917 printed on Windows (Server 2022 and 2025, comctl32
/// version 5, run 50482346371) for ten toolbars, from Windows' own
/// TB_GETITEMRECTs, the row just under a TBSTYLE_FLAT toolbar's
/// buttons too, where Windows answers the count once more (#971).
#[test]
fn tb_hittest_answers_as_windows_does() {
    const ORACLE: &str = include_str!("../testdata/tabs917-windows.txt");
    // (separator, hidden) of each toolbar's buttons, by its name.
    let plain = (false, false);
    let (sep, hidden) = ((true, false), (false, true));
    let toolbars: [(&str, &[(bool, bool)]); 10] = [
        ("two buttons", &[plain, plain]),
        ("two buttons, TBSTYLE_FLAT", &[plain, plain]),
        ("two buttons, TBSTYLE_LIST", &[plain, plain]),
        ("a button, a separator 8 wide, two buttons", &[plain, sep, plain, plain]),
        ("a button, a hidden one, a button", &[plain, hidden, plain]),
        ("a button, a disabled one, a button", &[plain, plain, plain]),
        ("a button, one with TBSTATE_WRAP, two buttons", &[plain, plain, plain, plain]),
        ("separator, button, two separators, button, separator", &[sep, plain, sep, sep, plain, sep]),
        ("one button", &[plain]),
        ("no buttons", &[]),
    ];
    let mut lines = ORACLE.lines().skip_while(|l| !l.starts_with("  a toolbar 300 x 60")).skip(1).peekable();
    let mut checked = 0;
    for (name, kinds) in toolbars {
        let head = lines.next().unwrap().trim_start();
        let rest = head.strip_prefix(name).and_then(|r| r.strip_prefix("; TB_GETITEMRECT")).unwrap_or_else(|| panic!("{name}: {head}"));
        // " 0:0,2..23,24 1:23,2..46,24"; a hidden button's has "(0)".
        let rects: Vec<Rect> = rest
            .split_whitespace()
            .map(|part| {
                let numbers: Vec<i32> = part.split_once(':').unwrap().1.trim_end_matches("(0)").split([',', '.']).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect();
                Rect::new(numbers[0], numbers[1], numbers[2], numbers[3])
            })
            .collect();
        assert_eq!(rects.len(), kinds.len(), "{name}");
        while let Some(line) = lines.peek().copied().and_then(|l| l.trim_start().strip_prefix("TB_HITTEST along x at y ")) {
            lines.next();
            let (y, windows) = line.split_once(':').unwrap();
            let y: i32 = y.parse().unwrap();
            let mut ours = String::new();
            let mut last = i32::MIN;
            for x in -3..303 {
                let hit = hit_test(&rects, kinds, name.ends_with("TBSTYLE_FLAT"), x, y);
                if hit != last {
                    ours += &format!(" {x}:{hit}");
                    last = hit;
                }
            }
            assert_eq!(ours, windows, "{name}, y {y}");
            checked += 1;
        }
    }
    assert_eq!(checked, 10 * 11);
}

/// #918: the message itself, as the MIRROR guest sends it (Windows:
/// "TB_HITTEST 5 inside button 0: 0; 30 past button 1: -3").
#[test]
fn tb_hittest_reads_its_point_and_answers_past_the_last_button() {
    for ptr in [4, 8] {
        let (ctx, mut memory, hwnd) = labelled_toolbar(ptr, 0);
        add_buttons(&ctx, &mut memory, hwnd, &[(0, 800, 0, ""), (1, 801, 0, "")]);
        let (first, second) = (item_rect(&ctx, &mut memory, hwnd, 0), item_rect(&ctx, &mut memory, hwnd, 1));
        let mut hit = |x: i32, y: i32| {
            let _ = memory.write_u32(0x2_9000, x as u32);
            let _ = memory.write_u32(0x2_9004, y as u32);
            toolbar_proc(&ctx, &mut memory, hwnd, 0x445, 0, 0x2_9000) as i32
        };
        assert_eq!(hit(first.left + 5, first.top + 8), 0, "{ptr}");
        assert_eq!(hit(second.left + 5, second.top + 8), 1, "{ptr}");
        assert_eq!(hit(second.right + 30, first.top + 8), -3, "{ptr}");
        assert_eq!(hit(-1, first.top + 8), -3, "{ptr}");
    }
}

// ── #985: the bars' own font; a toolbar's top margin ─────────────

/// A toolbar made as the MIRROR guest's "leftovers" makes it (#985):
/// a child 300 x 28 of a window, CCS_NOPARENTALIGN | CCS_NORESIZE and
/// `style`, through WM_NCCREATE and WM_CREATE, TB_SETBITMAPSIZE 0 x 0
/// (with `font` given first, 0: none), buttons "First" and "Second"
/// (I_IMAGENONE, BTNS_AUTOSIZE). Their rectangles and WM_GETFONT.
fn leftover_toolbar(style: u32, font: impl Fn(&ApiContext) -> u32) -> (Option<(Rect, Rect)>, u32, u32) {
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(8);
    let hwnd = 0x700;
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x300, width: 420, height: 340, visible: true, ..Default::default() });
        shared.gui.windows.push(crate::win32::GuestWindow {
            hwnd,
            parent: 0x300,
            class: "ToolbarWindow32".into(),
            style: user::WS_CHILD | CCS_NOPARENTALIGN | CCS_NORESIZE | style,
            width: 300,
            height: 28,
            visible: true,
            ..Default::default()
        });
    }
    toolbar_proc(&ctx, &mut memory, hwnd, user::WM_NCCREATE, 0, 0);
    toolbar_proc(&ctx, &mut memory, hwnd, 0x0001, 0, 0);
    let segoe = crate::win32::controls::command_link_fonts(&ctx).1;
    let got = toolbar_proc(&ctx, &mut memory, hwnd, 0x0031, 0, 0);
    let given = font(&ctx);
    if given != 0 {
        toolbar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, given, 0);
    }
    toolbar_proc(&ctx, &mut memory, hwnd, 0x420, 0, 0); // TB_SETBITMAPSIZE 0 x 0
    add_buttons(&ctx, &mut memory, hwnd, &[(I_IMAGENONE, 1, BTNS_AUTOSIZE, "First"), (I_IMAGENONE, 2, BTNS_AUTOSIZE, "Second")]);
    let rects = has_selawik(&ctx, segoe).then(|| (item_rect(&ctx, &mut memory, hwnd, 0), item_rect(&ctx, &mut memory, hwnd, 1)));
    (rects, got, segoe)
}

/// #985: a toolbar has a font before WM_SETFONT, Segoe UI 9, which
/// WM_GETFONT answers and its labels are measured in; its rows of
/// buttons start 2 down, a TBSTYLE_FLAT one's at 0, CCS_NODIVIDER or
/// not. Windows Server 2022 and 2025, comctl32 version 5: the MIRROR
/// guest's "leftovers" (runs 50496433591, 50497192720: "the
/// toolbar's TB_GETITEMRECT 0: 0 2 33 23") and
/// `scripts/windows-oracle/bars985.c` (run 50504366329: WM_GETFONT
/// "Segoe UI" -12, lines of 15, "First" 22 and "Second" 39 wide;
/// "TBSTYLE_LIST | CCS_NODIVIDER, bitmaps 0 x 0, no images" 0,2..33,23
/// 33,2..83,23; with TBSTYLE_FLAT 0,0..33,21; in DEFAULT_GUI_FONT
/// 0,2..30,21 30,2..78,21).
#[test]
fn a_toolbar_is_in_segoe_ui_9_and_its_buttons_are_2_down() {
    let none = |_: &ApiContext| 0;
    let (rects, got, segoe) = leftover_toolbar(TBSTYLE_LIST | CCS_NODIVIDER, none);
    assert!(segoe != 0 && got == segoe, "WM_GETFONT: the bars' font");
    let Some(rects) = rects else {
        eprintln!("skipping: Segoe UI is not Selawik here");
        return;
    };
    // Segoe UI 9 has lines of 15, and so has OTW's stand-in Selawik
    // asked for as Segoe UI (#1083): the buttons are a line and 6
    // high, 21, as on Windows.
    let line = {
        let ctx = ApiContext::default();
        let segoe = crate::win32::controls::command_link_fonts(&ctx).1;
        LabelFont::of(&ctx, segoe).height()
    };
    assert_eq!(line, 15, "Segoe UI -12");
    assert_eq!(rects, (Rect::new(0, 2, 33, 23), Rect::new(33, 2, 83, 23)));
    assert_eq!(leftover_toolbar(TBSTYLE_LIST | CCS_NODIVIDER | TBSTYLE_FLAT, none).0, Some((Rect::new(0, 0, 33, 21), Rect::new(33, 0, 83, 21))), "flat");
    let gui = |ctx: &ApiContext| font(ctx, "MS Shell Dlg", -11);
    assert_eq!(leftover_toolbar(TBSTYLE_LIST | CCS_NODIVIDER, gui).0, Some((Rect::new(0, 2, 30, 21), Rect::new(30, 2, 78, 21))), "DEFAULT_GUI_FONT");
    assert_eq!((top_margin(CCS_NODIVIDER), top_margin(CCS_NODIVIDER | TBSTYLE_FLAT), top_margin(0), top_margin(TBSTYLE_FLAT)), (2, 0, 2, 0), "in the client area, the divider above it (#1027)");
}

/// #1261: the same two buttons in MS Shell Dlg (DEFAULT_GUI_FONT), a
/// TrueType font at every size, and in Microsoft Sans Serif, at the ems 8
/// points are at 100, 125 and 150 %, plain and TBSTYLE_LIST: Windows Server
/// 2025's TB_GETITEMRECTs (`scripts/windows-oracle/width1377.c` round 1261
/// `controls`, run 52391317710, kept as `testdata/controls1261-windows.txt`).
#[test]
fn a_toolbar_in_default_gui_font_grows_with_the_display_setting() {
    const ORACLE: &str = include_str!("../testdata/controls1261-windows.txt");
    let mut checked = 0;
    for line in ORACLE.lines().filter_map(|l| l.strip_prefix("bar \"")) {
        let (face, rest) = line.split_once("\" ").unwrap();
        let (asked, rects) = rest.split_once(": ").unwrap();
        let (em, list) = asked.split_once(" list ").unwrap();
        let em: i32 = em.parse().unwrap();
        let n: Vec<i32> = rects.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect();
        let style = if list == "1" { TBSTYLE_LIST } else { 0 };
        let ours = leftover_toolbar(style | CCS_NODIVIDER, |ctx| {
            let handle = font(ctx, face, em);
            let truetype = matches!(LabelFont::of(ctx, handle), LabelFont::TrueType { .. });
            assert_eq!(truetype, face != "MS Sans Serif", "{face}: MS Sans Serif stays a bitmap font");
            handle
        });
        let Some(ours) = ours.0 else {
            eprintln!("skipping: Segoe UI is not Selawik here");
            return;
        };
        assert_eq!(ours, (Rect::new(n[0], n[1], n[2], n[3]), Rect::new(n[4], n[5], n[6], n[7])), "{line}");
        checked += 1;
    }
    assert_eq!(checked, 18);
}

// ── #1008: what else bars985.c found ─────────────────────────────

/// A toolbar as `scripts/windows-oracle/bars985.c` makes it: a child
/// 300 x 40 at 10,150 (CCS_NOPARENTALIGN | CCS_NORESIZE and `style`),
/// WM_NCCREATE and WM_CREATE, `font` given (0: none), TB_SETBITMAPSIZE
/// 0 x 0 if `bitmap0`, the standard small images if `standard`, and
/// "First", "Second" (BTNS_AUTOSIZE) and "Ab" (not). Its client height,
/// TB_GETBUTTONSIZE and the three TB_GETITEMRECTs.
fn bars985_toolbar(style: u32, bitmap0: bool, font: impl Fn(&ApiContext) -> u32, standard: bool) -> (i32, (i32, i32), Vec<Rect>) {
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(8);
    let hwnd = 0x700;
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x300, width: 420, height: 340, visible: true, ..Default::default() });
        shared.gui.windows.push(crate::win32::GuestWindow {
            hwnd,
            parent: 0x300,
            class: "ToolbarWindow32".into(),
            style: user::WS_CHILD | CCS_NOPARENTALIGN | CCS_NORESIZE | style,
            x: 10,
            y: 150,
            width: 300,
            height: 40,
            visible: true,
            ..Default::default()
        });
    }
    toolbar_proc(&ctx, &mut memory, hwnd, user::WM_NCCREATE, 0, 0);
    toolbar_proc(&ctx, &mut memory, hwnd, 0x0001, 0, 0);
    let given = font(&ctx);
    if given != 0 {
        toolbar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, given, 0);
    }
    if bitmap0 {
        toolbar_proc(&ctx, &mut memory, hwnd, 0x420, 0, 0);
    }
    if standard {
        // HINST_COMMCTRL, IDB_STD_SMALL_COLOR
        for (at, value) in [(0x2_6000, u32::MAX), (0x2_6004, u32::MAX), (0x2_6008, 0), (0x2_600C, 0)] {
            memory.write_u32(at, value).unwrap();
        }
        assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x413, 15, 0x2_6000), 0, "TB_ADDBITMAP");
    }
    let image = |i: i32| if standard { i } else { I_IMAGENONE };
    add_buttons(&ctx, &mut memory, hwnd, &[(image(0), 1, BTNS_AUTOSIZE, "First"), (image(1), 2, BTNS_AUTOSIZE, "Second"), (image(2), 3, 0, "Ab")]);
    let rects = (0..3).map(|i| item_rect(&ctx, &mut memory, hwnd, i)).collect();
    (client(&ctx, hwnd).1, size_of_buttons(&ctx, &mut memory, hwnd), rects)
}

/// #1008: a toolbar's buttons as Windows Server 2022 and 2025 size
/// them, comctl32 version 5 (`scripts/windows-oracle/bars985.c`, run
/// 50504366329, kept as `testdata/bars985-windows.txt`), every
/// toolbar of that run replayed. In the bar's own font, Segoe UI 9,
/// the lines are 15 high there and here (Selawik with Segoe UI's cell,
/// #1083), so the heights are Windows' own, as in DEFAULT_GUI_FONT.
#[test]
fn a_toolbars_buttons_are_as_windows_sizes_them() {
    const ORACLE: &str = include_str!("../testdata/bars985-windows.txt");
    let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect() };
    let mut checked = 0;
    let mut failed = Vec::new();
    for line in ORACLE.lines().filter_map(|l| l.strip_prefix("  toolbar, ")) {
        let (name, rest) = line.split_once(": window ").unwrap();
        let gui = name.ends_with("DEFAULT_GUI_FONT");
        let style = [("TBSTYLE_LIST", TBSTYLE_LIST), ("TBSTYLE_FLAT", TBSTYLE_FLAT), ("CCS_NODIVIDER", CCS_NODIVIDER)].iter().filter(|(n, _)| name.split(", ").next().unwrap().split(" | ").any(|p| p == *n)).fold(0, |s, (_, v)| s | v);
        let shell = |ctx: &ApiContext| if gui { font(ctx, "MS Shell Dlg", -11) } else { 0 };
        let (client_height, size, rects) = bars985_toolbar(style, name.contains("bitmaps 0 x 0"), shell, name.contains("standard images"));
        // (A TBSTYLE_LIST button's height is the larger of the line
        // and the image, 16: the same in both fonts.)
        let taller = if gui || (style & TBSTYLE_LIST != 0 && !name.contains("bitmaps 0 x 0")) {
            0
        } else {
            let ctx = ApiContext::default();
            let segoe = crate::win32::controls::command_link_fonts(&ctx).1;
            if !has_selawik(&ctx, segoe) {
                eprintln!("skipping {name}: Segoe UI is not Selawik here");
                continue;
            }
            assert_eq!(LabelFont::of(&ctx, segoe).height(), 15);
            0
        };
        let (head, items) = rest.split_once("; TB_GETITEMRECT").unwrap();
        let w = numbers(head);
        // 10,150..310,190 client 300 x 40; TB_GETBUTTONSIZE 51 x 21; TB_GETPADDING 7,6
        // (Without CCS_NODIVIDER the divider is non-client, #1027.)
        let mut bad = Vec::new();
        if client_height != w[5] { bad.push(format!("client {client_height} want {}", w[5])); }
        if size != (w[6], w[7] + taller) { bad.push(format!("size {size:?} want {:?}", (w[6], w[7] + taller))); }
        let windows: Vec<Rect> = items.split_whitespace().map(|item| {
            let n = numbers(item.split_once(':').unwrap().1);
            Rect::new(n[0], n[1], n[2], n[3] + taller)
        }).collect();
        if rects != windows { bad.push(format!("rects {rects:?} want {windows:?}")); }
        if !bad.is_empty() { failed.push(format!("{name}: {}", bad.join("; "))); }
        checked += 1;
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    assert!(checked >= 3, "{checked}");
}

/// #1008: a toolbar's bitmap size and the buttons' size it makes, step
/// by step, as Windows Server 2022 and 2025 have them, comctl32
/// version 5 (`scripts/windows-oracle/bars1008.c`, run 50509578644,
/// kept as `testdata/bars1008-windows.txt`; both images the same):
/// the bitmaps are 16 x 16 until told otherwise (the standard small
/// images too), a side of 0 is 1, TB_SETBITMAPSIZE without labels
/// makes the buttons the images and 7, 6. Labels in Segoe UI 9: a line
/// of 15 there and here (#1083; the test takes a line under the image,
/// and a TBSTYLE_LIST button, as much higher as OTW's line is, which
/// is by nothing). A TBSTYLE_LIST toolbar is 27 wide as made, the
/// image and 27 after TB_SETBITMAPSIZE (#1028).
#[test]
fn a_toolbars_bitmap_size_sizes_its_buttons_as_on_windows() {
    const ORACLE: &str = include_str!("../testdata/bars1008-windows.txt");
    let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect() };
    let ctx = ApiContext::default();
    let segoe = crate::win32::controls::command_link_fonts(&ctx).1;
    if !has_selawik(&ctx, segoe) {
        eprintln!("skipping: Segoe UI is not Selawik here");
        return;
    }
    let line = LabelFont::of(&ctx, segoe).height();
    assert_eq!(line, 15, "Segoe UI 9's line, as on Windows");
    let mut lines = ORACLE.lines().skip_while(|l| !l.starts_with("toolbars")).skip(1).peekable();
    let mut failed = Vec::new();
    let mut checked = 0;
    while let Some(name) = lines.next_if(|l| l.starts_with("  toolbar, ")).map(|l| l.trim_start_matches("  toolbar, ")) {
        let list = name.starts_with("TBSTYLE_LIST");
        let labels = !name.contains("no labels");
        let standard = name.contains("standard images");
        let set = name.split_once("bitmaps ").map(|(_, size)| {
            let n = numbers(size);
            (n[0], n[1])
        });
        let bitmap = set.map_or((16, 16), |(w, h)| (w.max(1), h.max(1)));
        // How much higher OTW's buttons are for its line of 16.
        let taller = match (labels, list) {
            (false, _) => 0,
            (true, false) => line - 15,
            (true, true) => bitmap.1.max(line) - bitmap.1.max(15),
        };
        let (c, mut memory, hwnd) = labelled_toolbar(8, if list { TBSTYLE_LIST } else { 0 });
        let ctx = c;
        toolbar_proc(&ctx, &mut memory, hwnd, user::WM_NCCREATE, 0, 0);
        toolbar_proc(&ctx, &mut memory, hwnd, 0x0001, 0, 0);
        let mut steps = Vec::new();
        steps.push(("made", size_of_buttons(&ctx, &mut memory, hwnd)));
        let lparam = |(w, h): (i32, i32)| w as u32 | (h as u32) << 16;
        if let Some(size) = set {
            toolbar_proc(&ctx, &mut memory, hwnd, 0x420, 0, lparam(size));
            steps.push(("after TB_SETBITMAPSIZE", size_of_buttons(&ctx, &mut memory, hwnd)));
        }
        if standard {
            for (at, value) in [(0x2_6000, u32::MAX), (0x2_6004, u32::MAX), (0x2_6008, 0), (0x2_600C, 0)] {
                memory.write_u32(at, value).unwrap();
            }
            toolbar_proc(&ctx, &mut memory, hwnd, 0x413, 15, 0x2_6000);
            steps.push(("after TB_ADDBITMAP IDB_STD_SMALL_COLOR", size_of_buttons(&ctx, &mut memory, hwnd)));
        }
        let image = |i: i32| if standard { i } else { I_IMAGENONE };
        let texts = if labels { ["First", "Second", "Ab"] } else { [""; 3] };
        add_buttons(&ctx, &mut memory, hwnd, &[(image(0), 1, 0, texts[0]), (image(1), 2, 0, texts[1]), (image(2), 3, 0, texts[2])]);
        steps.push(("after the buttons", size_of_buttons(&ctx, &mut memory, hwnd)));
        if let Some(size) = set {
            toolbar_proc(&ctx, &mut memory, hwnd, 0x420, 0, lparam(size));
            steps.push(("after TB_SETBITMAPSIZE again", size_of_buttons(&ctx, &mut memory, hwnd)));
        }
        let labelled_yet = |step: &str| labels && (step.starts_with("after the buttons") || step.ends_with("again"));
        for (step, ours) in steps {
            let windows = lines.next().unwrap();
            assert!(windows.trim_start().starts_with(step), "{name}: {step} / {windows}");
            let n = numbers(windows.rsplit_once("TB_GETBUTTONSIZE").unwrap().1);
            let want = (n[0], n[1] + if labelled_yet(step) { taller } else { 0 });
            if ours != want {
                failed.push(format!("{name}, {step}: {ours:?}, Windows {want:?}"));
            }
            checked += 1;
        }
        let windows = numbers(lines.next().unwrap().trim_start().strip_prefix("button 2:").unwrap());
        let ours = item_rect(&ctx, &mut memory, hwnd, 2);
        let want = Rect::new(windows[0], windows[1], windows[2], windows[3] + taller);
        if ours != want {
            failed.push(format!("{name}, button 2: {ours:?}, Windows {want:?}"));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    assert!(checked >= 30, "{checked}");
}

/// #1027: a toolbar's divider is outside its client area, replayed
/// from Windows Server 2025, comctl32 version 5
/// (`scripts/windows-oracle/nc1018.c`, run 50516485587, kept as
/// `testdata/nc1018-windows.txt`; Server 2022 the same): after
/// TB_AUTOSIZE a toolbar of three unlabelled buttons with the standard
/// images has a client area of its rows and 4, starting 2 down
/// without CCS_NODIVIDER (3 with WS_BORDER), its buttons 2 down in it
/// (a flat one's at its top); one of a size given keeps it, the
/// divider taken from its client area. (Where a parent-aligned
/// WS_BORDER or CCS_BOTTOM toolbar goes is not compared.)
#[test]
fn a_toolbars_divider_is_outside_its_client_area_as_on_windows() {
    const ORACLE: &str = include_str!("../testdata/nc1018-windows.txt");
    let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !(c.is_ascii_digit() || c == '-')).filter(|n| !n.is_empty() && *n != "-").map(|n| n.parse().unwrap()).collect() };
    let mut lines = ORACLE.lines().skip_while(|l| !l.starts_with("divider")).skip(1).peekable();
    let mut checked = 0;
    let mut failed = Vec::new();
    while let Some(name) = lines.next_if(|l| l.starts_with("  toolbar, ")).map(|l| l.trim_start_matches("  toolbar, ").split_once(": style").unwrap().0) {
        let mut rows = Vec::new();
        while let Some(line) = lines.next_if(|l| l.starts_with("   ")) {
            rows.push(line);
        }
        if name.contains("labels") {
            continue;
        }
        let sized = name.contains("CCS_NORESIZE");
        let style = [("TBSTYLE_FLAT", TBSTYLE_FLAT), ("CCS_NODIVIDER", CCS_NODIVIDER), ("WS_BORDER", user::WS_BORDER), ("CCS_BOTTOM", 0x3)]
            .iter()
            .filter(|(n, _)| name.split(", ").next().unwrap().split(" | ").any(|p| p == *n))
            .fold(if sized { CCS_NOPARENTALIGN | CCS_NORESIZE } else { 0 }, |s, (_, v)| s | v);
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        let hwnd = 0x700;
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x300, width: 404, height: 301, visible: true, nc_override: Some((0, 0, 0, 0)), ..Default::default() });
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd, parent: 0x300, class: "ToolbarWindow32".into(), style: user::WS_CHILD | user::WS_VISIBLE | style, x: 10, y: 150, width: 300, height: 40, visible: true, ..Default::default() });
        }
        toolbar_proc(&ctx, &mut memory, hwnd, user::WM_NCCREATE, 0, 0);
        toolbar_proc(&ctx, &mut memory, hwnd, 0x0001, 0, 0);
        for (at, value) in [(0x2_6000, u32::MAX), (0x2_6004, u32::MAX), (0x2_6008, 0), (0x2_600C, 0)] {
            memory.write_u32(at, value).unwrap();
        }
        toolbar_proc(&ctx, &mut memory, hwnd, 0x413, 15, 0x2_6000);
        add_buttons(&ctx, &mut memory, hwnd, &[(0, 1, 0, ""), (1, 2, 0, ""), (2, 3, 0, "")]);
        toolbar_proc(&ctx, &mut memory, hwnd, 0x421, 0, 0);
        let at = rows.iter().position(|r| r.contains("TB_AUTOSIZE")).unwrap();
        // window 0,0..404,28 client 404 x 26 at 0,2; TB_GETBUTTONSIZE 23 x 22; button 0 0,2..23,24; ...
        let w = numbers(rows[at + 1].split_once("; WM_NCCALCSIZE").unwrap().0);
        let window = ctx.shared.borrow().gui.window(hwnd).unwrap().clone();
        let (l, t, r, b) = user::nc_insets(&window);
        let button = item_rect(&ctx, &mut memory, hwnd, 0);
        let placed = name.contains("WS_BORDER") || name.contains("CCS_BOTTOM");
        // (A WS_BORDER toolbar is 2 wider on Windows, its border
        // outside its parent.)
        let ours = (if placed { w[4] } else { window.width - l - r }, window.height - t - b, l, t, button);
        let want = (w[4], w[5], w[6], w[7], Rect::new(w[11], w[12], w[13], w[14]));
        if ours != want {
            failed.push(format!("{name}: client {ours:?}, Windows {want:?}"));
        }
        if !placed && (window.width, window.height) != (w[2] - w[0], w[3] - w[1]) {
            failed.push(format!("{name}: window {} x {}, Windows {} x {}", window.width, window.height, w[2] - w[0], w[3] - w[1]));
        }
        checked += 1;
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    assert!(checked >= 7, "{checked}");
}

/// #1027: the divider is drawn above the client area: a line in
/// COLOR_3DSHADOW, one in COLOR_3DHILIGHT, then the client area
/// (Windows' screen down a toolbar, nc1018.c, run 50516485587: rows
/// "0 shadow 1 hilight 2 face"); CCS_NODIVIDER taken away by
/// TB_SETSTYLE moves the client area down 2.
#[test]
fn a_toolbars_divider_is_drawn_above_its_client_area() {
    let (ctx, mut program) = hot_toolbar(4, 0, &HOT_BUTTONS);
    let before = program.rect_of(&ctx, 0);
    let style = style_of(&ctx, TB_HWND);
    program.send(&ctx, 0x438, 0, style & 0xFFFF & !CCS_NODIVIDER);
    let window = ctx.shared.borrow().gui.window(TB_HWND).unwrap().clone();
    assert_eq!(user::nc_insets(&window), (0, 2, 0, 0));
    assert_eq!(client(&ctx, TB_HWND), (600, 38));
    assert_eq!(program.rect_of(&ctx, 0), before, "the same place in the client area");
    let s = program.paint(&ctx);
    assert_eq!((pixel(&s, 590, 0), pixel(&s, 590, 1), pixel(&s, 590, 2)), (sys_color(16), sys_color(20), sys_color(15)));
    program.send(&ctx, 0x438, 0, style & 0xFFFF);
    let window = ctx.shared.borrow().gui.window(TB_HWND).unwrap().clone();
    assert_eq!(user::nc_insets(&window), (0, 0, 0, 0), "CCS_NODIVIDER again");
}

/// #1028: a toolbar's TB_GETBUTTONSIZE step by step before and after
/// it has labels, replayed from Windows Server 2025, comctl32 version 5
/// (`scripts/windows-oracle/nc1018.c`, run 50516485587, kept as
/// `testdata/nc1018-windows.txt`; Server 2022 the same): a TBSTYLE_LIST
/// toolbar starts 27 x 22; TB_SETBITMAPSIZE of a new size makes the
/// buttons the images and 7 across (a TBSTYLE_LIST toolbar's the old
/// images' width and 4 more), labels or none, and as high as the
/// labels and images make them; WM_SETFONT, TB_SETMAXTEXTROWS,
/// TB_SETBUTTONWIDTH, TB_SETEXTENDEDSTYLE and TB_ADDSTRING measure a
/// TBSTYLE_LIST toolbar without labels as if its label were as wide as
/// the images. Labels are in Segoe UI 9 there and Selawik here (a line
/// of 15 in both, #1083), so what a label's width makes is left to
/// #1008's tests; the heights where labels show are taken as much
/// higher as OTW's line is, which is by nothing.
#[test]
fn a_toolbars_buttons_size_before_and_after_labels_as_on_windows() {
    const ORACLE: &str = include_str!("../testdata/nc1018-windows.txt");
    let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect() };
    let segoe = crate::win32::controls::command_link_fonts(&ApiContext::default()).1;
    let line = {
        let ctx = ApiContext::default();
        if !has_selawik(&ctx, segoe) {
            eprintln!("skipping: Segoe UI is not Selawik here");
            return;
        }
        LabelFont::of(&ctx, segoe).height()
    };
    assert_eq!(line, 15, "Segoe UI 9's line, as on Windows");
    let mut lines = ORACLE.lines().skip_while(|l| !l.starts_with("list")).peekable();
    let mut failed = Vec::new();
    let mut checked = 0;
    while let Some(section) = lines.next() {
        assert!(section.starts_with("list"), "{section}");
        while let Some(name) = lines.next_if(|l| l.starts_with("  ")).map(|l| l.trim_start()) {
            let list = name.starts_with("TBSTYLE_LIST") && !name.contains("added by");
            let (c, mut memory, hwnd) = labelled_toolbar(8, if list { TBSTYLE_LIST } else { 0 } | if name.contains("TBSTYLE_FLAT") { TBSTYLE_FLAT } else { 0 });
            let ctx = c;
            toolbar_proc(&ctx, &mut memory, hwnd, user::WM_NCCREATE, 0, 0);
            toolbar_proc(&ctx, &mut memory, hwnd, 0x0001, 0, 0);
            let gui = font(&ctx, "MS Shell Dlg", -11);
            let arial = font(&ctx, "Arial", -30);
            let mut labels = false;
            let mut strings = false;
            let mut gui_font = false;
            let mut bitmap_height = 16;
            while let Some(step) = lines.next_if(|l| l.starts_with("    ")).map(|l| l.trim_start()) {
                if let Some((index, rect)) = step.strip_prefix("button 1:").map(|r| (1, r)).or_else(|| step.strip_prefix("button 0:").map(|r| (0, r))) {
                    let n = numbers(rect);
                    let ours = item_rect(&ctx, &mut memory, hwnd, index);
                    if !labels && ours != Rect::new(n[0], n[1], n[2], n[3]) {
                        failed.push(format!("{name}, {step}: {ours:?}"));
                    }
                    continue;
                }
                let (when, size) = step.split_once(": TB_GETBUTTONSIZE ").unwrap();
                let set_size = when.strip_prefix("after TB_SETBITMAPSIZE ").map(numbers);
                match when {
                    "made" => {}
                    _ if set_size.is_some() => {
                        let n = set_size.as_ref().unwrap();
                        toolbar_proc(&ctx, &mut memory, hwnd, 0x420, 0, n[0] as u32 | (n[1] as u32) << 16);
                    }
                    "after WM_SETFONT" => {
                        gui_font = !name.contains("Arial");
                        toolbar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, if gui_font { gui } else { arial }, 0);
                    }
                    "after TB_SETPADDING" => {
                        let n = numbers(name.split_once("TB_SETPADDING ").unwrap().1);
                        toolbar_proc(&ctx, &mut memory, hwnd, 0x457, 0, n[0] as u32 | (n[1] as u32) << 16);
                    }
                    "after TB_SETBUTTONSIZE 30 x 28" => {
                        toolbar_proc(&ctx, &mut memory, hwnd, 0x41F, 0, 30 | 28 << 16);
                    }
                    "after two buttons" => {
                        add_buttons(&ctx, &mut memory, hwnd, &[(0, 1, BTNS_AUTOSIZE, ""), (1, 2, 0, "")]);
                    }
                    "after a button" => {
                        add_buttons(&ctx, &mut memory, hwnd, &[(2, 3, 0, "")]);
                    }
                    "after TB_SETIMAGELIST 0" => {
                        toolbar_proc(&ctx, &mut memory, hwnd, 0x430, 0, 0);
                    }
                    "after it" if name.ends_with("TB_SETMAXTEXTROWS 0") => {
                        toolbar_proc(&ctx, &mut memory, hwnd, 0x43C, 0, 0);
                    }
                    "after it" if name.ends_with("WM_SETFONT") => {
                        gui_font = true;
                        toolbar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, gui, 0);
                    }
                    "after it" => {
                        toolbar_proc(&ctx, &mut memory, hwnd, 0x43B, 0, 0);
                    }
                    "after TB_SETBUTTONSIZE" => {
                        let n = name.split_once("TB_SETBUTTONSIZE ").map(|(_, size)| numbers(size)).unwrap();
                        toolbar_proc(&ctx, &mut memory, hwnd, 0x41F, 0, n[0] as u32 | (n[1] as u32) << 16);
                    }
                    "after TB_SETBUTTONWIDTH" => {
                        toolbar_proc(&ctx, &mut memory, hwnd, 0x43B, 0, 60 | 80 << 16);
                    }
                    "after TB_SETBUTTONWIDTH 0..0" => {
                        toolbar_proc(&ctx, &mut memory, hwnd, 0x43B, 0, 0);
                    }
                    "after TB_SETSTYLE" | "after SetWindowLong" => {
                        let style = style_of(&ctx, hwnd) ^ TBSTYLE_LIST;
                        toolbar_proc(&ctx, &mut memory, hwnd, 0x438, 0, style & 0xFFFF);
                    }
                    "after TB_SETEXTENDEDSTYLE" => {
                        toolbar_proc(&ctx, &mut memory, hwnd, 0x454, 0, TBSTYLE_EX_MIXEDBUTTONS);
                    }
                    "after TB_SETMAXTEXTROWS" | "after TB_SETMAXTEXTROWS 0" => {
                        toolbar_proc(&ctx, &mut memory, hwnd, 0x43C, 0, 0);
                    }
                    "after TB_SETMAXTEXTROWS 1" => {
                        toolbar_proc(&ctx, &mut memory, hwnd, 0x43C, 1, 0);
                    }
                    "after TB_ADDBITMAP" | "after the standard images and buttons" => {
                        for (at, value) in [(0x2_6000, u32::MAX), (0x2_6004, u32::MAX), (0x2_6008, 0), (0x2_600C, 0)] {
                            memory.write_u32(at, value).unwrap();
                        }
                        toolbar_proc(&ctx, &mut memory, hwnd, 0x413, 15, 0x2_6000);
                        if when != "after TB_ADDBITMAP" {
                            add_buttons(&ctx, &mut memory, hwnd, &[(0, 1, 0, ""), (1, 2, 0, ""), (2, 3, 0, "")]);
                        }
                    }
                    "after the buttons" | "after labelled buttons" => {
                        labels = when == "after labelled buttons" || name.contains("then labelled buttons");
                        let std = name.contains("with the standard images");
                        let image = |i: i32| if std { i } else { I_IMAGENONE };
                        let texts = if labels { ["First", "Second", "Ab"] } else { [""; 3] };
                        if std {
                            for (at, value) in [(0x2_6000, u32::MAX), (0x2_6004, u32::MAX), (0x2_6008, 0), (0x2_600C, 0)] {
                                memory.write_u32(at, value).unwrap();
                            }
                            toolbar_proc(&ctx, &mut memory, hwnd, 0x413, 15, 0x2_6000);
                        }
                        add_buttons(&ctx, &mut memory, hwnd, &[(image(0), 1, 0, texts[0]), (image(1), 2, 0, texts[1]), (image(2), 3, 0, texts[2])]);
                    }
                    "after TB_ADDSTRING" => {
                        strings = true;
                        let _ = memory.write_bytes(0x2_1000, b"First\0Second\0\0");
                        toolbar_proc(&ctx, &mut memory, hwnd, 0x41C, 0, 0x2_1000);
                    }
                    other => panic!("{name}: {other}"),
                }
                let ours = size_of_buttons(&ctx, &mut memory, hwnd);
                if let Some(n) = &set_size {
                    bitmap_height = n[1].max(1);
                }
                let n = numbers(size);
                let mut want = (n[0], n[1]);
                if labels || strings {
                    // A label's width is the font's: only what the
                    // images make across is compared; a line is 16
                    // here, 15 there.
                    if labels && set_size.is_none() {
                        continue;
                    }
                    if !gui_font {
                        want.1 += if style_of(&ctx, hwnd) & TBSTYLE_LIST != 0 { bitmap_height.max(line) - bitmap_height.max(15) } else { line - 15 };
                    }
                }
                if ours != want {
                    failed.push(format!("{name}, {when}: {ours:?}, Windows {want:?}"));
                }
                checked += 1;
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    assert!(checked >= 80, "{checked}");
}

/// #1040: TB_SETPADDING, TB_SETIMAGELIST (a list of another size,
/// none), the standard images after TB_SETBITMAPSIZE and where the
/// first row of buttons is, replayed from Windows Server 2025,
/// comctl32 versions 5 and 6 (`scripts/windows-oracle/tb1040.c`, run
/// 50547136013, kept as `testdata/tb1040-windows.txt` and
/// `tb1040v6-windows.txt`; Server 2022 the same). Compared at each
/// step: TB_GETBUTTONSIZE, TB_GETPADDING and the buttons' rectangles.
/// Labels are in Segoe UI 9 there and OTW's face here: a labelled
/// toolbar with a padding is compared by how far its sizes are from
/// the same toolbar's with 7 x 6 (Windows' and ours), elsewhere a
/// label's width is left out and a line taken as OTW's. (What
/// BTNS_AUTOSIZE buttons keep across TB_SETIMAGELIST and version 6's
/// widths after WM_SETFONT: #1086, `toolbar_width_tests`.)
#[test]
fn a_toolbar_pads_and_sizes_its_buttons_by_its_images_as_windows() {
    let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit() && c != '-').filter(|n| !n.is_empty() && *n != "-").map(|n| n.parse().unwrap()).collect() };
    // A step's line: (TB_GETBUTTONSIZE, TB_GETPADDING, rectangles).
    type Seen = ((i32, i32), (i32, i32), Vec<Rect>);
    let parse = |rest: &str| -> Seen {
        let mut parts = rest.split("; ");
        let n = numbers(parts.next().unwrap());
        let rects = parts.map(|p| numbers(p)).map(|n| Rect::new(n[1], n[2], n[3], n[4])).collect();
        ((n[0], n[1]), (n[2], n[3]), rects)
    };
    let mut checked = 0;
    for (oracle, v6) in [(include_str!("../testdata/tb1040-windows.txt"), false), (include_str!("../testdata/tb1040v6-windows.txt"), true)] {
        // (section, case, steps)
        let mut cases: Vec<(&str, &str, Vec<&str>)> = Vec::new();
        let mut section = "";
        for line in oracle.lines().skip(1) {
            if let Some(step) = line.strip_prefix("    ") {
                cases.last_mut().unwrap().2.push(step);
            } else if let Some(name) = line.strip_prefix("  ") {
                cases.push((section, name, Vec::new()));
            } else {
                section = line;
            }
        }
        assert_eq!(cases.len(), 50 + 8 + 4 + 8 + 12, "v6 {v6}");
        // Each case run here: what each step showed, and Windows'.
        let run = |section: &str, name: &str, steps: &[&str]| -> Vec<(String, Seen, Seen, bool)> {
            let list = name.starts_with("TBSTYLE_LIST");
            let style = if section == "1040 tops" {
                let mut style = 0;
                for (flag, value) in [("TBSTYLE_FLAT", TBSTYLE_FLAT), ("TBSTYLE_LIST", TBSTYLE_LIST), ("TBSTYLE_TRANSPARENT", TBSTYLE_TRANSPARENT), ("TBSTYLE_WRAPABLE", 0x200)] {
                    if name.split(", ").next().unwrap().contains(flag) {
                        style |= value;
                    }
                }
                style
            } else if list {
                TBSTYLE_LIST
            } else {
                0
            };
            let (ctx, mut memory, hwnd) = labelled_toolbar(8, style);
            ctx.shared.borrow_mut().uxtheme.themed = v6;
            toolbar_proc(&ctx, &mut memory, hwnd, user::WM_NCCREATE, 0, 0);
            toolbar_proc(&ctx, &mut memory, hwnd, 0x0001, 0, 0);
            let images = |memory: &mut dyn GuestMemory, size: i32| {
                let handle = new_image_list(&ctx, memory, size, size);
                let blank = IconImage { width: size, height: size, pixels: vec![None; (size * size) as usize] };
                ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().get_mut(&handle).unwrap().push(vec![blank; 3]);
                handle
            };
            let (big, small) = (images(&mut memory, 24), images(&mut memory, 16));
            let labels = name.contains("then labelled") || name.contains(", labels");
            let autosize = name.contains("BTNS_AUTOSIZE");
            let add = |memory: &mut crate::win32::nt6::testing::Sparse, std: u8, labels: bool, autosize: bool| {
                if std == 1 {
                    for (at, value) in [(0x2_6000, u32::MAX), (0x2_6004, u32::MAX), (0x2_6008, 0), (0x2_600C, 0)] {
                        memory.write_u32(at, value).unwrap();
                    }
                    toolbar_proc(&ctx, memory, hwnd, 0x413, 0, 0x2_6000);
                }
                let texts = if labels { ["First", "Second", "Ab"] } else { [""; 3] };
                let style = if autosize { BTNS_AUTOSIZE } else { 0 };
                let image = |i: i32| if std > 0 { i } else { I_IMAGENONE };
                add_buttons(&ctx, memory, hwnd, &[(image(0), 1, style, texts[0]), (image(1), 2, style, texts[1]), (image(2), 3, style, texts[2])]);
            };
            let mut out = Vec::new();
            for step in steps {
                if let Some(answer) = step.strip_prefix("TB_SETPADDING -> ") {
                    let n = numbers(name.split_once("TB_SETPADDING ").unwrap().1);
                    let side = |n: i32| if n < 0 { 0xFFFF } else { n as u32 };
                    let old = toolbar_proc(&ctx, &mut memory, hwnd, 0x457, 0, side(n[0]) | side(n[1]) << 16);
                    let w = numbers(answer);
                    assert_eq!((old & 0xFFFF, old >> 16), (w[0] as u32, w[1] as u32), "v6 {v6}, {name}");
                    continue;
                }
                if let Some(answer) = step.strip_prefix("TB_ADDBITMAP -> ") {
                    for (at, value) in [(0x2_6000, u32::MAX), (0x2_6004, u32::MAX), (0x2_6008, 0), (0x2_600C, 0)] {
                        memory.write_u32(at, value).unwrap();
                    }
                    let first = toolbar_proc(&ctx, &mut memory, hwnd, 0x413, 15, 0x2_6000);
                    let list = toolbar_proc(&ctx, &mut memory, hwnd, 0x431, 0, 0);
                    let size = ctx.shared.borrow().ext.get::<ImageLists>().get(&list).map(|l| (l.width, l.height));
                    assert_eq!(format!("{first}, its image list set {} x {}", size.unwrap().0, size.unwrap().1), answer, "v6 {v6}, {name}");
                    continue;
                }
                let (when, rest) = step.split_once(": ").unwrap();
                match when {
                    "made" | "after TB_SETPADDING" => {}
                    "after TB_SETBITMAPSIZE" => {
                        let n = numbers(name.split_once("TB_SETBITMAPSIZE ").unwrap().1);
                        toolbar_proc(&ctx, &mut memory, hwnd, 0x420, 0, n[0] as u32 | (n[1] as u32) << 16);
                    }
                    _ if when.starts_with("after TB_SETBITMAPSIZE ") => {
                        let n = numbers(when);
                        toolbar_proc(&ctx, &mut memory, hwnd, 0x420, 0, n[0] as u32 | (n[1] as u32) << 16);
                    }
                    "after TB_SETBUTTONSIZE 5 x 5" => {
                        toolbar_proc(&ctx, &mut memory, hwnd, 0x41F, 0, 5 | 5 << 16);
                    }
                    "after WM_SETFONT" => {
                        let gui = font(&ctx, "MS Shell Dlg", -11);
                        toolbar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, gui, 0);
                    }
                    "after TB_AUTOSIZE" => {
                        toolbar_proc(&ctx, &mut memory, hwnd, 0x421, 0, 0);
                    }
                    "after TB_SETMAXTEXTROWS 0" => {
                        toolbar_proc(&ctx, &mut memory, hwnd, 0x43C, 0, 0);
                    }
                    "after TB_SETIMAGELIST 24 x 24" => {
                        toolbar_proc(&ctx, &mut memory, hwnd, 0x430, 0, big);
                    }
                    "after TB_SETIMAGELIST 16 x 16" => {
                        toolbar_proc(&ctx, &mut memory, hwnd, 0x430, 0, small);
                    }
                    "after TB_SETIMAGELIST 0" | "after TB_SETIMAGELIST 0 again" => {
                        toolbar_proc(&ctx, &mut memory, hwnd, 0x430, 0, 0);
                    }
                    "after TB_ADDBITMAP" => {}
                    "after the buttons" => match section {
                        "1040 padding" => add(&mut memory, u8::from(name.contains("standard images")), labels, false),
                        "1040 image lists" => add(&mut memory, 2, labels, autosize),
                        _ => add(&mut memory, 1, labels, false),
                    },
                    "after unlabelled buttons" => {
                        if name.contains("first") {
                            add(&mut memory, 0, false, true);
                        } else {
                            add(&mut memory, 2, false, false);
                        }
                    }
                    other => panic!("v6 {v6}, {name}: {other}"),
                }
                let count = toolbar_proc(&ctx, &mut memory, hwnd, 0x418, 0, 0);
                let ours: Seen = (
                    size_of_buttons(&ctx, &mut memory, hwnd),
                    {
                        let pad = toolbar_proc(&ctx, &mut memory, hwnd, 0x456, 0, 0);
                        ((pad & 0xFFFF) as i32, (pad >> 16) as i32)
                    },
                    (0..count.min(3)).map(|i| item_rect(&ctx, &mut memory, hwnd, i)).collect(),
                );
                // The labels' line: OTW's, not 15.
                let m = metrics(&ctx, hwnd);
                let mut want = parse(rest);
                let shown = labels && count > 0;
                if shown && section != "1040 padding" {
                    let line = m.text_height;
                    let grow = if m.list { m.bitmap.1.max(line) - m.bitmap.1.max(15) } else { line - 15 };
                    want.0 .1 += grow;
                    for r in &mut want.2 {
                        r.bottom += grow;
                    }
                }
                out.push((when.to_string(), ours, want, shown || autosize || name.contains("first")));
            }
            out
        };
        let reference = |name: &str| name.replace(&name[name.find("TB_SETPADDING ").unwrap()..name.find(", then").unwrap()], "TB_SETPADDING 7 x 6");
        for (section, name, steps) in &cases {
            let ran = run(section, name, steps);
            let ref_case = (*section == "1040 padding" && name.contains("labelled")).then(|| {
                let other = reference(name);
                let (s, n, st) = cases.iter().find(|c| c.1 == other).unwrap();
                run(s, n, st)
            });
            for (i, (when, ours, want, loose)) in ran.iter().enumerate() {
                let what = format!("v6 {v6}, {name}, {when}");
                assert_eq!(ours.1, want.1, "{what}: TB_GETPADDING");
                assert_eq!(ours.2.len(), want.2.len(), "{what}: buttons");
                for (o, w) in ours.2.iter().zip(&want.2) {
                    assert_eq!(o.top, w.top, "{what}: the buttons' top");
                }
                if let Some(r) = &ref_case {
                    let (_, ours_ref, want_ref, _) = &r[i];
                    let d = |a: (i32, i32), b: (i32, i32)| (a.0 - b.0, a.1 - b.1);
                    assert_eq!(d(ours.0, ours_ref.0), d(want.0, want_ref.0), "{what}: from 7 x 6's");
                } else if !*loose {
                    assert_eq!((ours.0, &ours.2), (want.0, &want.2), "{what}");
                } else if when.contains("TB_SET") && !name.contains("BTNS_AUTOSIZE") {
                    // The images' size makes the buttons, labels or none.
                    assert_eq!(ours.0, want.0, "{what}");
                } else {
                    assert_eq!(ours.0 .1, want.0 .1, "{what}: height");
                }
                checked += 1;
            }
        }
    }
    assert!(checked >= 400, "{checked}");
}
