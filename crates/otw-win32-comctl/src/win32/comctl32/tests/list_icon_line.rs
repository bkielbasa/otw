#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_icons::{lv_origin, lv_rect};
use super::list_scroll::list_bar;
use super::*;

/// One list of a replay of lv1084: the image lists by size, the fonts.
pub(super) struct Bench<'a> {
    pub(super) ctx: &'a ApiContext,
    pub(super) v6: bool,
}

impl Bench<'_> {
    fn images(&self, size: i32) -> u32 {
        if size == 0 {
            return 0;
        }
        image_list_of(self.ctx, 0x00AB_0000 + size as u32, size)
    }

    fn style(&self, program: &mut Program, lv: u32, view: u32) {
        let old = self.ctx.shared.borrow().gui.window(lv).unwrap().style;
        user::set_style(self.ctx, program, lv, -16, (old & !3) | view);
    }

    fn explorer(&self, program: &mut Program, lv: u32) {
        assert_eq!(crate::win32::uxtheme::set_window_theme(self.ctx, program, lv, Some("Explorer".to_string()), None), 0);
    }

    /// lv1066.c's `make1084` without its theme, font, images and
    /// spacing: 30 items in a list 150 x 120, or 300 x 90 with
    /// LVS_ALIGNLEFT.
    fn make(&self, program: &mut Program, view: u32, across: bool, size: (i32, i32)) -> u32 {
        sized_list(self.ctx, program, view | LVS_AUTOARRANGE | 0x40 | if across { LVS_ALIGNLEFT } else { 0 }, size.0, size.1)
    }

    /// The list of one of lv1066.c's runs (`run1125`), made in the
    /// view its first step names, of 30 items; G steps before that one
    /// change the system's icon metrics before the list is made.
    pub(super) fn start(&self, program: &mut Program, run: &str) -> u32 {
        let mut steps = run.split(' ');
        let view = loop {
            let step = steps.next().unwrap();
            match step.strip_prefix('G') {
                Some(kind) => self.system(program, kind),
                None => break step,
            }
        };
        let lv = self.make(program, view_named(&view[1..]), false, (150, 120));
        self.fill(program, lv);
        lv
    }

    fn fill(&self, program: &mut Program, lv: u32) {
        for index in 0..30 {
            insert_item(self.ctx, program, lv, Some(&format!("Item {index}")), index, 0, 0);
        }
    }

    /// LVM_GETITEMSPACING of large icons.
    fn large(&self, program: &mut Program, lv: u32) -> (i32, i32) {
        let spacing = listview_proc(self.ctx, program, lv, 0x1033, 0, 0);
        ((spacing & 0xFFFF) as i32, (spacing >> 16) as i32)
    }

    /// The bar's page and its position after a line on, another, a line
    /// back and, from the start, a notch of the wheel.
    fn lines(&self, program: &mut Program, lv: u32, across: bool) -> (i32, [i32; 4]) {
        let (msg, bar) = if across { (0x0114, 0) } else { (0x0115, 1) };
        let mut go = |code: u32| {
            listview_proc(self.ctx, program, lv, msg, code, 0);
            list_bar(self.ctx, lv, bar).2
        };
        assert_eq!(go(6), 0);
        let (a, b, c) = (go(1), go(1), go(0));
        assert_eq!(go(6), 0);
        let page = list_bar(self.ctx, lv, bar).3 as i32;
        listview_proc(self.ctx, program, lv, 0x020A, (-120i16 as u16 as u32) << 16, 0);
        let wheel = list_bar(self.ctx, lv, 1).2;
        listview_proc(self.ctx, program, lv, 0x0115, 6, 0);
        (page, [a, b, c, wheel])
    }

    /// One of lv1066.c's G steps: the system's icon metrics set and no
    /// window told (SystemParametersInfoW; G0 as Windows has them, G1 a
    /// spacing of 90 x 100, G2 the title font Arial -20, G3 a spacing
    /// of 10 x 20, G4 90 x 100 by SPI_ICONHORIZONTALSPACING and
    /// SPI_ICONVERTICALSPACING, G5 no title wrap).
    fn system(&self, program: &mut Program, kind: &str) {
        const AT: u32 = 0x7_1000;
        let spi = |program: &mut Program, action: u32, value: u32, data: u32| {
            let answer = crate::win32::unicode::dispatch(self.ctx, program, "USER32.dll", "SystemParametersInfoW", &[action, value, data, 0], 0);
            assert_eq!(answer.map(|o| o.value), Some(1), "SystemParametersInfoW({action:#x})");
        };
        if kind == "4" {
            spi(program, 0x0D, 90, 0);
            spi(program, 0x18, 100, 0);
            return;
        }
        let (spacing, wrap, face, height) = match kind {
            "0" => ((75, 75), 1, "Segoe UI", -12),
            "1" => ((90, 100), 1, "Segoe UI", -12),
            "2" => ((75, 75), 1, "Arial", -20),
            "3" => ((10, 20), 1, "Segoe UI", -12),
            "5" => ((75, 75), 0, "Segoe UI", -12),
            other => panic!("G{other}"),
        };
        let mut metrics = Vec::new();
        for number in [108, spacing.0, spacing.1, wrap, height, 0, 0, 0, 400, 0, 0] {
            metrics.extend_from_slice(&(number as i32).to_le_bytes());
        }
        for unit in face.encode_utf16().chain(core::iter::repeat(0)).take(32) {
            metrics.extend_from_slice(&unit.to_le_bytes());
        }
        program.write_bytes(AT, &metrics).unwrap();
        spi(program, 0x2E, 108, AT);
    }

    /// The system's icon metrics against a line of lv1066.c's
    /// `system1125`: "SM_CXICONSPACING 90 SM_CYICONSPACING 100 SM_CXICON
    /// 32 SM_CYICON 32 SM_CXSMICON 16, icon metrics 90 x 100 wrap 1 font
    /// 'Segoe UI' -12".
    fn system_is(&self, line: &str) {
        let n = numbers(line);
        let gui = &self.ctx.shared.borrow().gui;
        let metrics = user::icon_metrics(gui);
        let font = user::icon_title_font(gui);
        assert_eq!((metrics.spacing, user::ICON_SIZE, metrics.spacing, i32::from(metrics.wrap), font.height), ((n[0], n[1]), n[2], (n[5], n[6]), n[7], -n[8]), "{line}");
        assert!(line.contains(&format!("font '{}' ", String::from_utf8_lossy(&font.face))), "{line}");
    }

    /// One of lv1066.c's `step1125` steps: image lists (L large, S
    /// small, X state, of the size named, 0 for none), views (V by the
    /// style, M by LVM_SETVIEW), fonts (F Segoe UI 9, Fa Arial -20, F0
    /// none), check boxes (C1, C0), the Explorer theme (E, E0), a
    /// spacing set (P 60 x 40, R -1), WM_THEMECHANGED (H),
    /// WM_SYSCOLORCHANGE (Y), WM_SETTINGCHANGE (T and its kinds) and
    /// the system's icon metrics (G, `system`).
    pub(super) fn step(&self, program: &mut Program, lv: u32, step: &str, (segoe, arial): (u32, u32)) {
        if let Some(kind) = step.strip_prefix('G') {
            return self.system(program, kind);
        }
        let ctx = self.ctx;
        let mut send = |msg: u32, wparam: u32, lparam: u32| {
            listview_proc(ctx, program, lv, msg, wparam, lparam);
        };
        match step.split_at(1) {
            ("L", size) => send(0x1003, 0, self.images(size.parse().unwrap())),
            ("S", size) => send(0x1003, 1, self.images(size.parse().unwrap())),
            ("X", size) => send(0x1003, 2, self.images(size.parse().unwrap())),
            ("F", "") => send(user::WM_SETFONT, segoe, 1),
            ("F", "a") => send(user::WM_SETFONT, arial, 1),
            ("F", "0") => send(user::WM_SETFONT, 0, 1),
            ("C", on) => send(0x1036, 4, if on == "1" { 4 } else { 0 }),
            ("E", "") => self.explorer(program, lv),
            ("E", "0") => assert_eq!(crate::win32::uxtheme::set_window_theme(ctx, program, lv, None, None), 0),
            // (lv1271's P1..P9: lv1066.c's `spacings1271`.)
            ("P", n) => {
                let (x, y) = [(60, 40), (50, 50), (59, 59), (70, 60), (90, 90), (100, 40), (45, 80), (80, 30), (43, 43), (120, 120)][n.parse::<usize>().unwrap_or(0)];
                send(0x1035, 0, at(x, y));
            }
            ("R", _) => send(0x1035, 0, u32::MAX),
            ("H", _) => send(0x031A, 0, 0),
            ("Y", _) => send(0x0015, 0, 0),
            ("T", "") => send(0x001A, 0, 0),
            ("T", "i") => send(0x001A, 0x22, 0),
            ("T", "w") => send(0x001A, 0x14, 0),
            ("T", "n") => send(0x001A, 0x2A, 0),
            ("T", "x") => send(0x001A, 0x2E, 0),
            ("T", "h") => send(0x001A, 0x0D, 0),
            ("T", "s") => send(0x001A, 0x18, 0),
            // (A named setting: only that there is a name counts.)
            ("T", "c") => send(0x001A, 0, 0x1000),
            ("V", view) => self.style(program, lv, view_named(view)),
            // (Version 5 has no LVM_SETVIEW: Windows' list stays.)
            ("M", view) if self.v6 => send(0x108E, view_named(view), 0),
            ("M", _) => {}
            // (lv1219: item 0's state image index.)
            ("I", index) => drop(super::list_selection::set_item_state(ctx, program, lv, 0, index.parse::<u32>().unwrap() << 12, 0xF000)),
            // (lv1308: item 4 put at a point by LVM_SETITEMPOSITION32,
            // LVM_ARRANGE, LVS_AUTOARRANGE taken away and given back.)
            ("o", n) => {
                const AT: u32 = 0x7_1000;
                let (x, y) = [(0, 0), (3, 4), (-20, 300), (100, 50), (64, 2), (21, 150)][n.parse::<usize>().unwrap()];
                program.write_bytes(AT, &[(x as i32).to_le_bytes(), (y as i32).to_le_bytes()].concat()).unwrap();
                listview_proc(ctx, program, lv, 0x1031, 4, AT);
            }
            ("a", _) => send(0x1016, 0, 0),
            ("z", on) => {
                let old = ctx.shared.borrow().gui.window(lv).unwrap().style;
                user::set_style(ctx, program, lv, -16, (old & !LVS_AUTOARRANGE) | if on == "1" { LVS_AUTOARRANGE } else { 0 });
            }
            other => panic!("{other:?}"),
        }
    }

    /// A line of the probe's against the list: the large spacing, the
    /// lines, and the wheel's notch where the page is Windows' (its
    /// lines are as many as the page has room for, 3 at most).
    fn compare(&self, program: &mut Program, lv: u32, across: bool, line: &str) {
        let n = numbers(line.split_once(": tm ").unwrap().1);
        // tm, large 2, small 2, client 2, min, max, page, pos, line,
        // line, back, page, top, wheel.
        assert_eq!(self.large(program, lv), (n[1], n[2]), "version 6 {}: {line}", self.v6);
        assert_eq!((n[11], n[12], n[13]), (if across { n[1] } else { n[2] } / 2, n[11] * 2, n[11]), "Windows' line is half the spacing: {line}");
        // (LVS_ALIGNLEFT's columns, #1307: the client area, and as many
        // columns as Windows' bar across reaches, a column the spacing
        // across; the last label's width aside. Version 6's are as high as
        // fit above the bar across, version 5's the client's 86: version
        // 6's 30 small icons of 96 x 19 in Segoe UI 9 reach 0..912, ten
        // columns of three, version 5's of 96 x 16 0..524, six of five.
        // Not with Arial -20, whose stand-in in OTW is not Windows' Arial
        // (#1301): its tmHeight is 22 for Windows' 23, so version 6's large
        // icons of 59 have labels of two lines 2 lower than Windows' and
        // no vertical bar (Windows' client 279 x 69); its tmAveCharWidth
        // is 12 for Windows' 9, so version 6's small icons are 208 apart
        // for Windows' 160 (16 of it and the images, `column_base`) and
        // reach 0..3002 for 0..2330; and its labels are 1 to 4 pixels
        // other than Windows' (large icons' ranges 1766 for 1763, 2002 for
        // 1999 in version 5, 1289 for 1293 in version 6), #1312.)
        if across && !line.contains("Arial") {
            let cell = if line.trim_start().starts_with("LVS_ICON") { n[1] } else { n[3] };
            // (The last column starts before the range's end, which is
            // at most its cell and 2 past it.)
            let columns = |last: i32| (last - 2) / cell + 1;
            let bar = list_bar(self.ctx, lv, 0);
            assert_eq!((client_size(self.ctx, lv), columns(bar.1), bar.3 as i32), ((n[5], n[6]), columns(n[8]), n[9]), "version 6 {}: the columns: {line}", self.v6);
        }
        let (page, ours) = self.lines(program, lv, across);
        assert_eq!(ours[..3], n[11..14], "version 6 {}: {line}", self.v6);
        if !across && page == n[9] {
            assert_eq!(ours[3], n[16], "version 6 {}: the wheel: {line}", self.v6);
        }
    }
}

fn numbers(text: &str) -> Vec<i32> {
    text.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect()
}

/// #1084: a line of an icon view's bars is half the large icons'
/// spacing, and that spacing is a number the list keeps
/// (`measure_icon_spacing`), which version 6 takes from the large images
/// only in the large icon view: a version 6 small icon list with images
/// of 16 scrolls a line of 21 (half of 43), version 5's 29 (half of
/// 59). Replayed from Windows Server 2025 (`scripts/windows-oracle/
/// lv1066.c` rounds lv1084 and lv1084b, runs 50804595342 and
/// 50804930302, kept as `testdata/lv1084-windows.txt` and
/// `lv1084v6-windows.txt`; Server 2022 the same), for both versions:
/// each list of "lv1084 lines" and "sizes" (both icon views, top and
/// left aligned, four fonts, with and without the Explorer theme, small
/// and large images of 0 to 48, LVM_SETICONSPACING), the steps of
/// "lv1084 changes" on one list, and lv1084b's runs of image lists
/// given and taken away between changes of view, by the style and, in
/// version 6, by LVM_SETVIEW. Compared: LVM_GETITEMSPACING's large
/// spacing, the bar's position after a line, another and one back, and
/// the wheel's notch where the page is Windows'.
#[test]
fn a_line_of_the_icons_bars_is_half_the_large_spacing_the_list_keeps_as_on_windows() {
    for (oracle, v6) in [(include_str!("../../testdata/lv1084-windows.txt"), false), (include_str!("../../testdata/lv1084v6-windows.txt"), true)] {
        let (ctx, mut program, _) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let bench = Bench { ctx: &ctx, v6 };
        let segoe = font_handle(&ctx, "Segoe UI", -12);
        let arial = font_handle(&ctx, "Arial", -20);
        let lines: Vec<&str> = oracle.lines().collect();
        let section = |name: &'static str| -> Vec<&str> { lines.iter().copied().skip_while(|l| *l != name).skip(1).take_while(|l| l.starts_with(' ')).collect() };
        // The lists made one by one.
        let mut made = 0;
        for line in section("lv1084 lines").into_iter().chain(section("lv1084 sizes")) {
            let name = line.trim().split_once(": tm ").unwrap().0;
            let parts: Vec<&str> = name.split(", ").collect();
            let view = if parts[0].starts_with("LVS_ICON") { LVS_ICON } else { LVS_SMALLICON };
            let across = parts[0].ends_with("LVS_ALIGNLEFT");
            let images = numbers(parts.iter().find(|p| p.starts_with("small ")).unwrap());
            let spacing = parts.iter().find_map(|p| p.strip_prefix("spacing ")).map(numbers).unwrap_or(vec![0, 0]);
            let size = parts.last().filter(|p| p.starts_with("150 x ")).map_or(if across { (300, 90) } else { (150, 120) }, |p| (150, numbers(p)[1]));
            let lv = bench.make(program, view, across, size);
            if parts.contains(&"Explorer") {
                bench.explorer(program, lv);
            }
            if !parts[1].starts_with("default") {
                let (face, height) = parts[1].rsplit_once(' ').unwrap();
                listview_proc(&ctx, program, lv, user::WM_SETFONT, font_handle(&ctx, face, height.parse().unwrap()), 1);
            }
            for (which, size) in [(1, images[0]), (0, images[1])] {
                if size != 0 {
                    listview_proc(&ctx, program, lv, 0x1003, which, bench.images(size));
                }
            }
            if spacing[0] != 0 {
                listview_proc(&ctx, program, lv, 0x1035, 0, at(spacing[0], spacing[1]));
            }
            bench.fill(program, lv);
            bench.compare(program, lv, across, line);
            made += 1;
        }
        assert_eq!(made, 2 * (4 * 2 * 9 * 2 + 2 * 2 * 2 * 2) + 8);
        // One list changed step by step.
        let mut steps = 0;
        let mut lv = 0;
        for line in section("lv1084 changes") {
            let Some(line) = line.strip_prefix("  ") else {
                lv = bench.make(program, if line.trim() == "LVS_ICON" { LVS_ICON } else { LVS_SMALLICON }, false, (150, 120));
                listview_proc(&ctx, program, lv, user::WM_SETFONT, segoe, 1);
                bench.fill(program, lv);
                continue;
            };
            let mut lv_send = |msg: u32, wparam: u32, lparam: u32| {
                listview_proc(&ctx, program, lv, msg, wparam, lparam);
            };
            match line.split_once(": tm ").unwrap().0 {
                "as made, Segoe UI -12, no images" => {}
                "small images 16" => lv_send(0x1003, 1, bench.images(16)),
                "large images 32" => lv_send(0x1003, 0, bench.images(32)),
                "small images 32" => lv_send(0x1003, 1, bench.images(32)),
                "WM_SETFONT Arial -20" => lv_send(user::WM_SETFONT, arial, 1),
                "LVM_SETICONSPACING 100 x 90" => lv_send(0x1035, 0, at(100, 90)),
                "LVM_SETICONSPACING -1" => lv_send(0x1035, 0, u32::MAX),
                "SetWindowTheme Explorer" => bench.explorer(program, lv),
                "WM_SETFONT Segoe UI -12" => lv_send(user::WM_SETFONT, segoe, 1),
                "the other icon view" => {
                    let other = if view_of(&ctx, lv) == LVS_ICON { LVS_SMALLICON } else { LVS_ICON };
                    bench.style(program, lv, other);
                }
                "large images none" => lv_send(0x1003, 0, 0),
                "small images none" => lv_send(0x1003, 1, 0),
                other => panic!("{other}"),
            }
            bench.compare(program, lv, false, line);
            steps += 1;
        }
        assert_eq!(steps, 24);
        // lv1084b: image lists and views in turn.
        let mut steps = 0;
        let mut lv = 0;
        let mut setview = false;
        for line in lines.iter().copied().skip_while(|l| !l.starts_with("lv1084b ")).take_while(|l| *l != "done") {
            if let Some(run) = line.strip_prefix("lv1084b ") {
                setview = run.starts_with("LVM_SETVIEW");
                let first = run.split_once(": ").unwrap().1.split(' ').next().unwrap();
                lv = bench.make(program, view_named(&first[1..]), false, (150, 120));
                bench.fill(program, lv);
                continue;
            }
            // (Version 5 has no LVM_SETVIEW: Windows' list stays as made.)
            if setview && !v6 {
                continue;
            }
            let (step, rest) = line.trim().split_once(": ").unwrap();
            let n = numbers(rest);
            match step.split_at(1) {
                ("L", size) => drop(listview_proc(&ctx, program, lv, 0x1003, 0, bench.images(size.parse().unwrap()))),
                ("S", size) => drop(listview_proc(&ctx, program, lv, 0x1003, 1, bench.images(size.parse().unwrap()))),
                ("F", _) => drop(listview_proc(&ctx, program, lv, user::WM_SETFONT, segoe, 1)),
                ("R", _) => drop(listview_proc(&ctx, program, lv, 0x1035, 0, u32::MAX)),
                ("A", _) => drop(listview_proc(&ctx, program, lv, 0x1016, 0, 0)),
                ("V", view) if setview => drop(listview_proc(&ctx, program, lv, 0x108E, view_named(view), 0)),
                ("V", view) => bench.style(program, lv, view_named(view)),
                other => panic!("{other:?}"),
            }
            assert_eq!(bench.large(program, lv), (n[0], n[1]), "version 6 {v6}: {line}");
            // (The probe names the view by the style, which LVM_SETVIEW
            // leaves; the view is the list's.)
            if let (true, Some(&want)) = (matches!(view_of(&ctx, lv), LVS_ICON | LVS_SMALLICON), n.get(4)) {
                assert_eq!(want, n[1] / 2, "{line}");
                let ours = bench.lines(program, lv, false).1;
                assert_eq!(ours[..3], [want, want * 2, want], "version 6 {v6}, by LVM_SETVIEW {setview}: {line}");
            }
            steps += 1;
        }
        assert_eq!(steps, if v6 { 2 * 62 } else { 62 });
    }
}

/// LV_VIEW_* (and the LVS_* style of the same number) of a step's name.
fn view_named(name: &str) -> u32 {
    match name {
        "icon" => LVS_ICON,
        "report" => LVS_REPORT,
        "small" => LVS_SMALLICON,
        "list" => LVS_LIST,
        other => panic!("{other}"),
    }
}

/// #1125: WM_SETTINGCHANGE takes version 6's large icons' spacing
/// again, from sizes the list keeps of its image lists, and the height
/// from the state images when they are higher: a small icon list with
/// check boxes and no images has 43 x 56 after it (the check boxes' 13
/// and 43), where it had 43 x 43. Replayed from Windows Server 2025
/// (`scripts/windows-oracle/lv1066.c` rounds lv1125 and lv1125b, run
/// 50810622124, kept as `testdata/lv1125-windows.txt` and
/// `lv1125v6-windows.txt`; Server 2022 the same), for both versions:
/// every run of steps (image lists given and taken away, views, fonts,
/// check boxes, the theme, a spacing set and -1, WM_THEMECHANGED,
/// WM_SYSCOLORCHANGE and WM_SETTINGCHANGE of eight kinds), those that
/// change the system's icon metrics (G) too: the 43 is what the system
/// says when the list takes it (#1201, `take_icon_gap`), and rounds
/// lv1201 and lv1201b (runs 50833985995 and 50836355499,
/// `testdata/lv1201-windows.txt` and `lv1201v6-windows.txt`) have more
/// of them, the system's metrics after each change
/// (`Bench::system_is`), lists made after a change, and check boxes
/// over a state list.
/// Compared after each step: LVM_GETITEMSPACING's large spacing and, in
/// the icon views, the line of the bar (where the spacing is 0 x 0, after
/// the system's of 32 x 32, a line of 0 that SB_LINEDOWN does not move,
/// #1225).
#[test]
fn wm_settingchange_takes_the_large_spacing_from_the_sizes_the_list_keeps_as_on_windows() {
    let mut counts = Vec::new();
    for (oracle, v6) in [
        (include_str!("../../testdata/lv1125-windows.txt"), false),
        (include_str!("../../testdata/lv1125v6-windows.txt"), true),
        (include_str!("../../testdata/lv1201-windows.txt"), false),
        (include_str!("../../testdata/lv1201v6-windows.txt"), true),
    ] {
        let (ctx, mut program, _) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let bench = Bench { ctx: &ctx, v6 };
        let segoe = font_handle(&ctx, "Segoe UI", -12);
        let arial = font_handle(&ctx, "Arial", -20);
        let (mut lv, mut steps, mut changed, mut systems, mut name) = (0, 0, 0, 0, "");
        let (mut system, mut made) = (None, false);
        for line in oracle.lines() {
            if let Some(run) = line.strip_prefix("lv1125: ") {
                name = run;
                lv = bench.start(program, run);
                made = false;
                continue;
            }
            let Some((step, rest)) = line.strip_prefix("  ").and_then(|l| l.split_once(": ")) else { continue };
            // (The probe prints the system's metrics after a G step
            // before that step's line; a G step before the list is made
            // has no line of its own.)
            if let Some(what) = step.strip_prefix("system ") {
                if what.starts_with('G') && made {
                    system = Some(rest);
                } else if what.starts_with('G') {
                    assert!(name.starts_with(what), "{name}: {line}");
                    bench.system_is(rest);
                    systems += 1;
                }
                continue;
            }
            made = true;
            let was = bench.large(program, lv);
            bench.step(program, lv, step, (segoe, arial));
            if let (true, Some(system)) = (step.starts_with('G'), system.take()) {
                bench.system_is(system);
                systems += 1;
            }
            let n = numbers(rest);
            steps += 1;
            assert_eq!(bench.large(program, lv), (n[0], n[1]), "version 6 {v6}, {name}: {line}");
            changed += usize::from(step.starts_with('T') && was != (n[0], n[1]));
            if let (true, Some(at)) = (matches!(view_of(&ctx, lv), LVS_ICON | LVS_SMALLICON), rest.find(" line ")) {
                let want = numbers(&rest[at..])[0];
                assert_eq!(want, n[1] / 2, "{line}");
                let ours = bench.lines(program, lv, false).1;
                assert_eq!(ours[..3], [want, want * 2, want], "version 6 {v6}, {name}: {line}");
            }
        }
        // (Each file ends with the system's metrics as it found them.)
        assert_eq!(user::icon_metrics(&ctx.shared.borrow().gui), user::IconMetrics::default(), "version 6 {v6}");
        counts.push((steps, changed, systems));
    }
    // (Steps; WM_SETTINGCHANGEs that changed the spacing; the system's
    // metrics compared.)
    assert_eq!(counts, [(787, 28, 0), (787, 85, 0), (382, 17, 84), (382, 24, 84)]);
}

/// LVM_SETICONSPACING's -1 spelled as the whole lParam (R, (LPARAM)-1)
/// and as its halves (Q, MAKELPARAM(-1, -1), 0xFFFFFFFF in a 64-bit
/// program), halves of -1 (K 60 x -1, J -1 x 40, N -1 x 0) and 60 x 40
/// with the upper 32 bits set (U), as Windows Server 2025 and 2022
/// answer them (#1187; `scripts/windows-oracle/lv1066.c` round lv1187,
/// run 50840327198, `testdata/lv1187-windows.txt` and
/// `lv1187v6-windows.txt`, each the 64-bit program's then the 32-bit
/// one's). The images' spacing again for 0xFFFFFFFF but in a 64-bit
/// version 5 program, which keeps both halves of -1 and answers 65535 x
/// 65535; a half of -1 kept and answered as 65535 with images or not,
/// a set spacing or not; a whole -1 with nothing set changes nothing.
/// Compared after each step: what LVM_SETICONSPACING answered and
/// LVM_GETITEMSPACING's large spacing, and the bar's line in the icon
/// views where neither half is 65535 (Windows' cells are then 65535
/// that way, OTW's the images', `set_spacing`).
#[test]
fn lvm_seticonspacing_takes_minus_one_whole_or_by_halves_as_on_windows() {
    let mut counts = Vec::new();
    for (oracle, v6) in [(include_str!("../../testdata/lv1187-windows.txt"), false), (include_str!("../../testdata/lv1187v6-windows.txt"), true)] {
        let (mut ptr_size, mut lv, mut name, mut answered) = (0u32, 0, "", None);
        let mut setup: Option<(ApiContext, Program, (u32, u32))> = None;
        let (mut steps, mut answers, mut wide) = (0, 0, 0);
        for line in oracle.lines() {
            if let Some(bits) = line.strip_prefix("lv1066: ").and_then(|l| l.strip_suffix("-bit")) {
                ptr_size = bits.parse::<u32>().unwrap() / 8;
                let (ctx, program, _) = program_list(ptr_size, 0);
                ctx.shared.borrow_mut().uxtheme.themed = v6;
                let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
                setup = Some((ctx, program, fonts));
                continue;
            }
            let Some((ctx, program, (segoe, arial))) = setup.as_mut() else { continue };
            let (ctx, segoe, arial) = (&*ctx, *segoe, *arial);
            let bench = Bench { ctx, v6 };
            if let Some(run) = line.strip_prefix("lv1125: ") {
                name = run;
                lv = bench.start(program, run);
                continue;
            }
            let Some(rest) = line.strip_prefix("  ") else { continue };
            if rest.starts_with("system ") {
                continue;
            }
            let what = format!("version 6 {v6}, {} bits, {name}: {line}", ptr_size * 8);
            if let Some((step, answer)) = rest.split_once(" answers ") {
                let (narrow, whole) = match step {
                    "R" => (u32::MAX, u64::MAX),
                    "Q" => (u32::MAX, u64::from(u32::MAX)),
                    "K" => (at(60, -1), u64::from(at(60, -1))),
                    "J" => (at(-1, 40), u64::from(at(-1, 40))),
                    "N" => (at(-1, 0), u64::from(at(-1, 0))),
                    "U" if ptr_size == 8 => (at(60, 40), 0xFFFF_FFFF_0000_0000 | u64::from(at(60, 40))),
                    "U" => (at(60, 40), u64::from(at(60, 40))),
                    other => panic!("{other}"),
                };
                let args = [u64::from(lv), 0x1035, 0, if ptr_size == 8 { whole } else { u64::from(narrow) }];
                wide += usize::from(args[3] > u64::from(u32::MAX));
                let got = crate::win32::x64::with_whole(ctx, &args, || listview_proc(ctx, program, lv, 0x1035, 0, narrow));
                let n = numbers(answer);
                assert_eq!(((got & 0xFFFF) as i32, (got >> 16) as i32), (n[0], n[1]), "LVM_SETICONSPACING: {what}");
                answered = Some(step);
                answers += 1;
                continue;
            }
            let Some((step, rest)) = rest.split_once(": ") else { continue };
            if answered.take() != Some(step) {
                bench.step(program, lv, step, (segoe, arial));
            }
            steps += 1;
            let n = numbers(rest);
            assert_eq!(bench.large(program, lv), (n[0], n[1]), "{what}");
            if let (true, Some(at)) = (matches!(view_of(ctx, lv), LVS_ICON | LVS_SMALLICON) && n[0] != 65535 && n[1] != 65535, rest.find(" line ")) {
                let want = numbers(&rest[at..])[0];
                assert_eq!(bench.lines(program, lv, false).1[..3], [want, want * 2, want], "{what}");
            }
        }
        counts.push((steps, answers, wide));
    }
    // (Steps; LVM_SETICONSPACINGs of -1 and its halves; of them with an
    // lParam wider than 32 bits.)
    assert_eq!(counts, [(224, 70, 7), (224, 70, 7)]);
}

/// #1125 itself: a version 6 small icon list with no images that has
/// had check boxes answers a large spacing of 43 x 56 after
/// WM_SETTINGCHANGE (Windows: "Vsmall C1 C0 T"), 43 x 43 before it and
/// after a WM_SETTINGCHANGE of the wallpaper; a change of view then
/// forgets the check boxes that are off ("Vsmall C1 C0 Vlist"), and
/// version 5 never looks at them.
#[test]
fn check_boxes_make_the_large_spacing_higher_at_wm_settingchange_in_version_6() {
    for v6 in [true, false] {
        let (ctx, mut program, _) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let bench = Bench { ctx: &ctx, v6 };
        let lv = bench.make(program, LVS_SMALLICON, false, (150, 120));
        bench.fill(program, lv);
        listview_proc(&ctx, program, lv, 0x1036, 4, 4);
        listview_proc(&ctx, program, lv, 0x1036, 4, 0);
        assert_eq!(bench.large(program, lv), (43, 43));
        listview_proc(&ctx, program, lv, 0x001A, 0x14, 0);
        assert_eq!(bench.large(program, lv), (43, 43), "SPI_SETDESKWALLPAPER");
        listview_proc(&ctx, program, lv, 0x001A, 0, 0);
        assert_eq!(bench.large(program, lv), if v6 { (43, 56) } else { (43, 43) }, "version 6 {v6}");
        bench.style(program, lv, LVS_LIST);
        assert_eq!(bench.large(program, lv), (43, 43), "version 6 {v6}");
    }
    // Which settings: the fonts and metrics, and nothing named.
    for (wparam, lparam, takes) in [(0, 0, true), (0x22, 0, true), (0x2A, 0, true), (0x2E, 0, true), (0x14, 0, false), (0x0D, 0, false), (0x18, 0, false), (0, 0x1000, false)] {
        assert_eq!(settings_measure_spacing(wparam, lparam), takes, "{wparam:#x}");
    }
}


/// #1201: check boxes are a state image list of the list's own, in the
/// place of one the program gave. Replayed from Windows Server 2025
/// (`scripts/windows-oracle/lv1066.c` rounds lv1201 and lv1201b, runs
/// 50833985995 and 50836355499, kept as `testdata/lv1201-windows.txt`
/// and `lv1201v6-windows.txt`; Server 2022 the same but for one line
/// where a list made anew came to the destroyed one's address), every
/// step of every run, for both
/// versions: whether the list has LVS_EX_CHECKBOXES, item 0's state
/// image, what LVM_GETIMAGELIST(LVSIL_STATE) answers (none, the list
/// the program gave last, or another and its images' size and count:
/// the check boxes', "13 x 13 of 2" in version 6 and as large as the
/// list's images in version 5), whether the list the program gave last
/// still is one (version 6 destroys it as check boxes are turned on;
/// both destroy the state list they have as check boxes are turned
/// off), and what LVM_SETIMAGELIST of a state list answers.
#[test]
fn check_boxes_are_a_state_list_in_the_place_of_the_programs_as_on_windows() {
    let mut counts = Vec::new();
    for (oracle, v6) in [(include_str!("../../testdata/lv1201-windows.txt"), false), (include_str!("../../testdata/lv1201v6-windows.txt"), true)] {
        let (ctx, mut program, _) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let bench = Bench { ctx: &ctx, v6 };
        let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
        let size_of = |list: u32| ctx.shared.borrow().ext.get::<crate::win32::commctrl::ImageLists>().get(&list).map(|l| (l.width, l.height, l.images.len()));
        // (The list, the state list the program gave last, and what
        // Windows' LVM_SETIMAGELIST answered for the step to come.)
        let (mut lv, mut given, mut answer, mut name) = (0, 0, None, "");
        // (Steps; those with check boxes' own list; those after which
        // the list given is no list; LVM_SETIMAGELIST's answers.)
        let (mut steps, mut own, mut destroyed, mut answers) = (0, 0, 0, 0);
        for line in oracle.lines() {
            if let Some(run) = line.strip_prefix("lv1125: ") {
                name = run;
                lv = bench.start(program, run);
                given = 0;
                continue;
            }
            if let Some((_, what)) = line.strip_prefix("  X").and_then(|l| l.split_once(" answers ")) {
                answer = Some(what);
                continue;
            }
            let Some((step, rest)) = line.strip_prefix("  ").and_then(|l| l.split_once(": ")) else { continue };
            if step.starts_with("system") {
                continue;
            }
            let said = format!("version 6 {v6}, {name}: {line}");
            match step.strip_prefix('X') {
                Some(size) => {
                    let list = bench.images(size.parse().unwrap());
                    let old = listview_proc(&ctx, program, lv, 0x1003, 2, list);
                    let ours = if old == 0 { "none" } else if old == given { "the list given before" } else { "another list" };
                    assert_eq!(Some(ours), answer.take(), "LVM_SETIMAGELIST: {said}");
                    answers += 1;
                    if list != 0 {
                        given = list;
                    }
                }
                None => bench.step(program, lv, step, fonts),
            }
            let state = &rest[rest.find(" boxes ").unwrap()..];
            let n = numbers(state);
            let boxes = listview_proc(&ctx, program, lv, 0x1037, 0, 0) & 4 != 0;
            let image = listview_proc(&ctx, program, lv, 0x102C, 0, 0xF000) >> 12;
            assert_eq!((i32::from(boxes), image as i32), (n[0], n[1]), "{said}");
            let list = listview_proc(&ctx, program, lv, 0x1002, 2, 0);
            let rest = state.split_once(" state list ").unwrap().1;
            // ("none", "given" or "another of 13 x 13 of 2", then for a
            // run that gave a list " given 16 x 16 of 3" or " given no
            // list (count 0)".)
            let (which, alive) = match (rest.strip_prefix("given given "), rest.split_once(" given ")) {
                (Some(alive), _) => ("given", Some(alive)),
                (None, Some((which, alive))) => (which, Some(alive)),
                (None, None) => (rest, None),
            };
            match which {
                "none" => assert_eq!(list, 0, "{said}"),
                "given" => assert_eq!(list, given, "{said}"),
                another => {
                    let n = numbers(another);
                    assert!(another.starts_with("another of ") && list != 0 && list != given, "{said}");
                    assert_eq!(size_of(list), Some((n[0], n[1], n[2] as usize)), "{said}");
                    own += 1;
                }
            }
            if let Some(alive) = alive {
                let n = numbers(alive);
                match alive.starts_with("no list") {
                    true => {
                        assert_eq!(size_of(given), None, "the list given is destroyed: {said}");
                        destroyed += 1;
                    }
                    false => assert_eq!(size_of(given).map(|size| (size.0, size.1)), Some((n[0], n[1])), "the list given is one still: {said}"),
                }
            }
            steps += 1;
        }
        counts.push((steps, own, destroyed, answers));
    }
    assert_eq!(counts, [(382, 48, 8, 38), (382, 48, 64, 38)]);
}

/// #1201 in a few lines of Windows' (lv1066.c rounds lv1125 and
/// lv1201): the large icons' spacing is the images and what the
/// system's icon spacing is more than its icons when the list takes it,
/// and a list with no font set takes the system's icon title font.
#[test]
fn the_large_spacing_and_the_lists_own_font_follow_the_systems_icon_metrics() {
    // (The run; version 5's and version 6's large spacing after it.)
    let runs = [
        // WM_SETTINGCHANGE takes it in both versions.
        ("Vsmall G1 T", (58, 68), (58, 68)),
        ("Vicon L32 G1 T", (90, 100), (90, 100)),
        ("Vsmall L16 G1 T", (74, 84), (58, 68)),
        ("Vsmall G1 Tn", (58, 68), (58, 68)),
        ("Vsmall G1 Tw", (43, 43), (43, 43)),
        ("Vsmall G1 Th", (43, 43), (43, 43)),
        ("Vsmall G1 T G0", (58, 68), (58, 68)),
        ("Vsmall G1 T G0 T", (43, 43), (43, 43)),
        ("Vsmall G4 T", (58, 68), (58, 68)),
        // A system's spacing of the icons' size: nothing between them.
        ("Vsmall G3 T", (0, 0), (0, 0)),
        ("Vicon L32 G3 T", (32, 32), (32, 32)),
        // Version 6 takes it whenever it takes the spacing; version 5
        // keeps what it took at the last WM_SETTINGCHANGE.
        ("Vicon G1 Vsmall Vicon", (43, 43), (58, 68)),
        ("Vsmall G1 Mlist", (43, 43), (58, 68)),
        ("Vicon L32 G1 L16", (59, 59), (74, 84)),
        ("Vicon G1 L32", (75, 75), (90, 100)),
        ("Vsmall G1 L32", (75, 75), (43, 43)),
        ("Vicon G1 T L16 G0 L32", (90, 100), (75, 75)),
        // A list takes it as it is made.
        ("G1 Vicon", (58, 68), (58, 68)),
        ("G1 Vicon G0 L32", (90, 100), (75, 75)),
        ("G1 Vsmall G0 Vicon", (58, 68), (43, 43)),
        // Nothing else takes it.
        ("Vicon G1 X32", (43, 43), (43, 43)),
        ("Vicon G1 C1", (43, 43), (43, 43)),
        ("Vicon G1 S16", (43, 43), (43, 43)),
        ("Vicon L32 G1 L0", (75, 75), (75, 75)),
        ("Vicon G1 Fa", (43, 43), (43, 43)),
        ("Vicon G1 E", (43, 43), (43, 43)),
        ("Vsmall G1 H", (43, 43), (43, 43)),
        ("Vsmall G1 Y", (43, 43), (43, 43)),
    ];
    // (The run; whether the list's font is then the system's Arial
    // -20: Windows' font is 23 high for it and 15 for Segoe UI 9.)
    let fonts = [
        ("Vsmall G2", false),
        ("Vsmall G2 T", true),
        ("Vsmall G2 Ti", true),
        ("Vsmall G2 Tn", true),
        ("Vsmall G2 Tx", true),
        ("Vsmall G2 Tw", false),
        ("Vsmall G2 Th", false),
        ("Vsmall G2 Tc", false),
        ("Vsmall G2 H", false),
        ("Vsmall G2 Y", false),
        ("Vsmall G2 Vlist Vsmall", false),
        ("Vsmall G2 S16", false),
        ("Vsmall G2 C1", false),
        ("Vsmall G2 F0", true),
        ("Vsmall G2 F F0", true),
        ("Vsmall G2 T G0", true),
        ("Vsmall G2 T G0 T", false),
        // A list takes it as it is made.
        ("G2 Vsmall G0", true),
        ("G2 Vsmall G0 T", false),
        ("G2 Vsmall G0 F0", false),
    ];
    for v6 in [false, true] {
        let (ctx, mut program, _) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let bench = Bench { ctx: &ctx, v6 };
        let segoe = font_handle(&ctx, "Segoe UI", -12);
        let arial = font_handle(&ctx, "Arial", -20);
        let run_steps = |program: &mut Program, run: &str| {
            bench.system(program, "0");
            let lv = bench.start(program, run);
            for step in run.split(' ').skip_while(|step| !step.starts_with('V')).skip(1) {
                bench.step(program, lv, step, (segoe, arial));
            }
            lv
        };
        for (run, five, six) in runs {
            let lv = run_steps(program, run);
            assert_eq!(bench.large(program, lv), if v6 { six } else { five }, "version 6 {v6}: {run}");
        }
        for (run, systems) in fonts {
            let lv = run_steps(program, run);
            let font = listview_proc(&ctx, program, lv, 0x0031, 0, 0);
            let face = match ctx.shared.borrow().gdi.objects.get(&font) {
                Some(crate::win32::gdi::GdiObject::Font(font)) => (String::from_utf8_lossy(&font.face).into_owned(), font.height),
                other => panic!("{run}: WM_GETFONT answers {other:?}"),
            };
            assert_eq!(face, if systems { ("Arial".to_string(), -20) } else { ("Segoe UI".to_string(), -12) }, "version 6 {v6}: {run}");
        }
        // A font the program set stays ("Vsmall F G2 T": 15 high).
        let lv = run_steps(program, "Vsmall F G2 T");
        assert_eq!(listview_proc(&ctx, program, lv, 0x0031, 0, 0), segoe, "version 6 {v6}");
        bench.system(program, "0");
    }
}

/// #1124: the small images' room stays when their list is taken away
/// (`small_room`): LVM_GETITEMSPACING(TRUE) stays 112 wide and item
/// 0's icon rectangle 16 wide (20 with the Explorer theme) in the
/// small icon, list and report views, in both versions; version 6
/// looks at the lists again at a change of view, version 5 never. And
/// #1187's first point: a version 6 list in large icons answers a
/// small spacing of its own (`measure_small_in_icons`), 96 x 16 as
/// made whatever its small images. And #1205: the state images and
/// check boxes in the rows and in the width (`row_images`,
/// `count_column`), the column each version measures at a change of
/// view (`note_view`), what version 6 answers in list and report views
/// (`small_answer`) and the settings that measure the rows. Replayed
/// from Windows Server 2025 (`scripts/windows-oracle/lv1066.c` rounds
/// lv1125, lv1125b, lv1124 and lv1205, runs 50810622124, 50814177245
/// and 50827234073, kept as `testdata/lv1125*-windows.txt`,
/// `lv1124*-windows.txt` and `lv1205*-windows.txt`; Server 2022 the
/// same), and #1201's round lv1201 (run 50833985995,
/// `lv1201*-windows.txt`: check boxes over a state list the program
/// gave, and the system's icon metrics changed): every run of steps.
/// Compared after each step, in
/// every view: LVM_GETITEMSPACING(TRUE)'s width, until the run sets a
/// font other than Segoe UI 9 (the widths count the font's characters
/// and labels, which are not Windows' in OTW's stand-ins for the other
/// fonts); its height where the font's cell is Windows' (Arial -20: 23
/// there, 22 here); in lv1124's and lv1205's lines the width of item
/// 0's icon rectangle outside large icons (with the state images in
/// version 6's small icons, #1219); and in lv1205's a
/// list view's LVM_GETCOLUMNWIDTH. A width with the widest label in it
/// is a pixel under Windows' (OTW's "Item 29" is 38 wide in its Segoe
/// UI, Windows' 39): those are counted apart.
#[test]
fn the_small_images_room_stays_when_their_list_is_taken_away_as_on_windows() {
    let mut counts = Vec::new();
    let mut lefts_counted = Vec::new();
    let mut wrong = Vec::new();
    for (oracle, v6, parts) in [
        (include_str!("../../testdata/lv1125-windows.txt"), false, false),
        (include_str!("../../testdata/lv1125v6-windows.txt"), true, false),
        (include_str!("../../testdata/lv1124-windows.txt"), false, true),
        (include_str!("../../testdata/lv1124v6-windows.txt"), true, true),
        (include_str!("../../testdata/lv1205-windows.txt"), false, true),
        (include_str!("../../testdata/lv1205v6-windows.txt"), true, true),
        (include_str!("../../testdata/lv1201-windows.txt"), false, true),
        (include_str!("../../testdata/lv1201v6-windows.txt"), true, true),
    ] {
        let (ctx, mut program, _) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let bench = Bench { ctx: &ctx, v6 };
        let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
        let others = [("t", "Tahoma", -11), ("c", "Courier New", -16), ("s", "Segoe UI", -20), ("r", "Times New Roman", -24), ("b", "Segoe UI Bold", -12), ("m", "MS Sans Serif", -11), ("v", "Verdana", -13), ("g", "Georgia", -15), ("n", "Consolas", -13)]
            .map(|(letter, face, height)| (letter, font_handle(&ctx, face, height)));
        let (mut lv, mut name) = (0, "");
        // Whether the run has set another font; how much narrower OTW's
        // widest label is.
        let (mut fonted, mut narrower) = (false, 0);
        let (mut steps, mut widths, mut labelled, mut heights, mut icons, mut columns, mut lefts) = (0, 0, 0, 0, 0, 0, 0);
        for line in oracle.lines() {
            if let Some(run) = line.strip_prefix("lv1125: ") {
                name = run;
                lv = bench.start(program, run);
                // (A list made while the system's icon title font is
                // Arial -20 has that font, and counts sixteen of its
                // characters, which OTW's Arial has as Windows' since #1377:
                // "G2 Vsmall" 176 x 24 in version 5, 144 x 27 in version 6,
                // kept after the font goes back, #1225.)
                fonted = false;
                let font = ListFont::of(&ctx, lv);
                let widest = (0..30).map(|index| font.width(&format!("Item {index}").encode_utf16().collect::<Vec<_>>())).max().unwrap();
                narrower = 39 - widest;
                continue;
            }
            let Some((step, rest)) = line.strip_prefix("  ").and_then(|l| l.split_once(": ")) else { continue };
            if step.starts_with("system") {
                continue;
            }
            match others.iter().find(|(letter, _)| step.strip_prefix('F') == Some(letter)) {
                Some(&(_, font)) => drop(listview_proc(&ctx, program, lv, user::WM_SETFONT, font, 1)),
                None => bench.step(program, lv, step, fonts),
            }
            // (G2 makes the system's icon title font Arial -20, which
            // a list with no font set takes later.)
            fonted |= (step.starts_with('F') && !matches!(step, "F" | "F0")) || step == "G2";
            let view = view_of(&ctx, lv);
            let n = numbers(rest);
            let small = listview_proc(&ctx, program, lv, 0x1033, 1, 0);
            let ours = ((small & 0xFFFF) as i32, (small >> 16) as i32);
            let mut check = |what: &str, ours: i32, theirs: i32| {
                if ours != theirs {
                    wrong.push(format!("version 6 {v6}, {name}: {step}: {what} {ours} for {theirs}"));
                }
            };
            if !fonted {
                if ours.0 + narrower == n[2] && narrower != 0 {
                    labelled += 1;
                } else {
                    check("width", ours.0, n[2]);
                    widths += 1;
                }
                if let (LVS_LIST, Some(at)) = (view, rest.find(" column ")) {
                    let column = listview_proc(&ctx, program, lv, 0x101D, 0, 0) as i32;
                    check("column", column, ours.0);
                    check("Windows' column", numbers(&rest[at..])[0], n[2]);
                    columns += 1;
                }
            }
            if ListFont::of(&ctx, lv).text_height() == n[4] {
                check("height", ours.1, n[3]);
                heights += 1;
            }
            steps += 1;
            // (#1213: where version 6's small icons start across, at their
            // points or 2 right of them: item 0's bounds' left; "Vsmall
            // S32 X48" at their points, placed again 120 wide, #1264,
            // `wide_small_flush`.)
            if let (true, LVS_SMALLICON, Some(at)) = (v6, view, rest.find(" bounds ")) {
                check("bounds' left", lv_rect(&ctx, program, lv, 0, 0).0, numbers(&rest[at..])[0]);
                lefts += 1;
            }
            if let (true, Some(at)) = (parts && view != LVS_ICON, rest.find(" icon ")) {
                let want = numbers(&rest[at..rest.find(" label ").unwrap()]);
                // (Negative tops scrolled away: the width is of the
                // first and third numbers, which are not.)
                let rect = lv_rect(&ctx, program, lv, 0, LVIR_ICON);
                check("icon", rect.2 - rect.0, want[2] - want[0]);
                icons += 1;
            }
        }
        counts.push((steps, widths, labelled, heights, icons, columns));
        lefts_counted.push(lefts);
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.iter().take(80).cloned().collect::<Vec<_>>().join("\n"));
    // (Version 6's small icons' bounds' left compared, #1213; "Vsmall S32
    // X48" too, #1264.)
    assert_eq!(lefts_counted, [0, 558, 0, 97, 0, 476, 0, 243]);
    // (Steps; widths the same and a label's pixel under; heights, icon
    // rectangles and a list view's columns compared.)
    assert_eq!(
        counts,
        [(787, 747, 0, 787, 0, 0), (787, 747, 0, 787, 0, 0), (255, 252, 0, 255, 131, 0), (255, 252, 0, 255, 132, 0), (743, 630, 0, 723, 654, 99), (743, 630, 0, 723, 656, 100), (382, 325, 0, 382, 271, 16), (382, 325, 0, 382, 271, 19)]
    );
}

/// #1319: version 5's small icons under LVS_AUTOARRANGE stay where they
/// were arranged when images, a state list, check boxes or a font are
/// given (rows of 16 under bounds 17 high: "Vsmall S16" 0,16 0,32),
/// through the list and report views, until WM_SETTINGCHANGE,
/// LVM_SETICONSPACING, the large icons or the like arrange them in the
/// rows the font and images make (`hold_arrangement`). Replayed from
/// Windows Server 2025 (`scripts/windows-oracle/lv1066.c` rounds lv1125,
/// lv1124 and lv1205, runs 50810622124, 50814177245 and 50827234073):
/// items 0 to 2's LVM_GETITEMPOSITION after each step in small icons,
/// with the Segoe UI 9 of Windows' cells (Arial -20's are 23 there, 22
/// here: those steps and the ones after them left out). Compared: their
/// points, where Windows has the three down a column: with a state image
/// as far right as the state images are wide ("Vsmall C1 T" 16,0 16,17
/// 16,34, #1333), and from large icons in the order of the large icons'
/// rows ("Vicon L32 C1 Vsmall" 32,0 32,66 32,132, #1317).
#[test]
fn version_5s_small_icons_stay_in_their_rows_as_on_windows() {
    let mut counts = Vec::new();
    let mut wrong = Vec::new();
    for oracle in [include_str!("../../testdata/lv1125-windows.txt"), include_str!("../../testdata/lv1124-windows.txt"), include_str!("../../testdata/lv1205-windows.txt")] {
        let (ctx, mut program, _) = program_list(4, 0);
        let program = &mut program;
        let bench = Bench { ctx: &ctx, v6: false };
        let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
        let (mut lv, mut name, mut fonted, mut compared) = (0, "", false, 0);
        for line in oracle.lines() {
            if let Some(run) = line.strip_prefix("lv1125: ") {
                (name, lv, fonted) = (run, bench.start(program, run), run.starts_with("G2"));
                continue;
            }
            let Some((step, rest)) = line.strip_prefix("  ").and_then(|l| l.split_once(": ")) else { continue };
            if lv == 0 || step.starts_with("system") {
                continue;
            }
            // (Only the fonts the bench gives.)
            fonted |= (step.starts_with('F') && !matches!(step, "F" | "F0")) || step == "G2";
            if fonted {
                lv = 0;
                continue;
            }
            bench.step(program, lv, step, fonts);
            let (Some(at), LVS_SMALLICON) = (rest.find(" at "), view_of(&ctx, lv)) else { continue };
            let theirs = signed(&rest[at..rest.find(" bounds ").unwrap()]);
            // (Their rows: where Windows has items 0 to 2 down a column.)
            if theirs[0] != theirs[2] || theirs[2] != theirs[4] {
                continue;
            }
            let ours: Vec<i32> = (0..3).flat_map(|index| <[i32; 2]>::from(super::list_icons::lv_position(&ctx, program, lv, index).1)).collect();
            compared += 1;
            if ours[..] != theirs[..6] {
                wrong.push(format!("{name}: {step}: OTW {ours:?} for {:?}", &theirs[..6]));
            }
        }
        counts.push(compared);
    }
    assert!(wrong.is_empty(), "{} wrong ({counts:?}):\n{}", wrong.len(), wrong.iter().take(80).cloned().collect::<Vec<_>>().join("\n"));
    // (Steps compared in lv1125, lv1124 and lv1205.)
    assert_eq!(counts, [532, 88, 384]);
}

/// "a b c d" of a line after `key` (negative numbers too).
pub(super) fn rect_after(line: &str, key: &str) -> [i32; 4] {
    let rest = &line[line.find(key).unwrap() + key.len()..];
    let n: Vec<i32> = rest.split(' ').take(4).map(|n| n.parse().unwrap()).collect();
    [n[0], n[1], n[2], n[3]]
}

/// #1219: the state images and check boxes in the small icon and list
/// views' items, replayed from Windows Server 2025 (Server 2022 the
/// same but for the ink of the theme's check boxes and of the bar's
/// edge; `scripts/windows-oracle/lv1066.c` round lv1219, run
/// 50844082241, `testdata/lv1219-windows.txt` and
/// `lv1219v6-windows.txt`). After each step, from item 0's image's
/// left (the views' origins are #1207's and #1208's; version 6's small
/// icons' bounds' left in the client area too, #1213): its
/// icon rectangle's width, where its bounds, label and selection start,
/// in a list view where LVM_GETITEMPOSITION puts it; what LVM_HITTEST
/// finds along its row (the first and the last pixel of each of its
/// parts); and where the paint puts the state image, the small image
/// and the check box (the first column of Windows' ink, the box's edges
/// being the theme's or the classic ones). Report views (no columns in
/// the probe) are left out.
#[test]
fn state_images_and_check_boxes_in_the_small_icon_and_list_views_as_on_windows() {
    let mut wrong = Vec::new();
    let mut counts = Vec::new();
    for (oracle, v6) in [(include_str!("../../testdata/lv1219-windows.txt"), false), (include_str!("../../testdata/lv1219v6-windows.txt"), true)] {
        let (ctx, mut program, _) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let bench = Bench { ctx: &ctx, v6 };
        let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
        let (mut lv, mut name, mut step) = (0, "", "");
        // Windows' and OTW's item 0's icon rectangle and bounds at the
        // last step.
        let (mut theirs, mut ours) = ([0; 4], (0, 0, 0, 0));
        let mut wbounds = [0; 4];
        let (mut parts, mut hits, mut inks) = (0, 0, 0);
        for line in oracle.lines() {
            if let Some(run) = line.strip_prefix("lv1125: ") {
                (name, lv) = (run, bench.start(program, run));
                continue;
            }
            let Some(rest) = line.strip_prefix("  ") else { continue };
            if rest.starts_with("system") || rest.contains(" answers ") || lv == 0 {
                continue;
            }
            let view = view_of(&ctx, lv);
            let mut check = |what: &str, ours: i32, theirs: i32| {
                if ours != theirs {
                    wrong.push(format!("version 6 {v6}, {name}: {step}: {what} {ours} for {theirs}"));
                }
            };
            if let Some(select) = rest.strip_prefix("select ") {
                if view != LVS_REPORT {
                    let n = rect_after(select, "");
                    let rect = lv_rect(&ctx, program, lv, 0, 3);
                    check("select's left", rect.0 - ours.0, n[0] - theirs[0]);
                }
            } else if let Some(along) = rest.strip_prefix("hits at y ") {
                if view == LVS_REPORT {
                    continue;
                }
                let (_, list) = along.split_once(": ").unwrap();
                let points: Vec<(i32, i32, u32)> = list
                    .split(' ')
                    .map(|p| {
                        let (x, what) = p.split_once(':').unwrap();
                        let (item, flags) = what.split_once('/').unwrap();
                        (x.parse().unwrap(), item.parse().unwrap(), u32::from_str_radix(flags, 16).unwrap())
                    })
                    .collect();
                let bounds = lv_rect(&ctx, program, lv, 0, 0);
                let y = (bounds.1 + bounds.3) / 2;
                for (i, &(x, item, flags)) in points.iter().enumerate() {
                    // (Where a label's text ends is its width in the font,
                    // a pixel under Windows' in OTW's Segoe UI for some:
                    // a label's part and what is after it are compared at
                    // their start.)
                    let end = points.get(i + 1).map_or(x, |next| next.0 - 1);
                    let end = if matches!(flags, 2 | 8) { end } else { x };
                    if item != 0 || x < 0 || flags == 1 {
                        continue;
                    }
                    for at in [x, end] {
                        let got = hit_at(&ctx, program, lv, at - theirs[0] + ours.0, y);
                        if got != (0, flags) {
                            wrong.push(format!("version 6 {v6}, {name}: {step}: the hit {} from the image found {got:?} for {flags:x}", at - theirs[0]));
                        }
                    }
                    hits += 1;
                }
            } else if let Some(ink) = rest.strip_prefix("ink:") {
                if view == LVS_REPORT {
                    continue;
                }
                // (Windows' ink of item 0: from its bounds' left on.)
                let runs: Vec<(i32, i32)> = ink
                    .split(' ')
                    .filter(|r| !r.is_empty())
                    .map(|r| {
                        let (a, b) = r.split_once('-').unwrap();
                        (a.parse().unwrap(), b.parse().unwrap())
                    })
                    .filter(|&(a, _)| a < wbounds[2])
                    .collect();
                let font = ListFont::of(&ctx, lv);
                let layout = IconLayout::of(&ctx, lv, view, &font, &[]);
                let rects = item_rects(&ctx, program, lv, 0).unwrap();
                let state = listview_proc(&ctx, program, lv, 0x102C, 0, 0xF000);
                let (small, image, states) = with_list(&ctx, lv, |list| (list.images[1], list.image_rooms[1].0, list.images[2]));
                let mut want: Vec<(i32, i32)> = Vec::new();
                let state_at = layout.state_image_at(&rects, state);
                let boxed = state_at.and_then(|(x, ..)| layout.check_box_left(x));
                if let (Some((x, ..)), None) = (state_at, boxed) {
                    let width = list_image(&ctx, states, -1).0.map_or(0, |size| size.0);
                    want.push((x, x + width - 1));
                }
                if small != 0 {
                    let x = layout.image_at(&rects).0;
                    match want.last_mut() {
                        Some(last) if last.1 + 1 == x => last.1 = x + image - 1,
                        _ => want.push((x, x + image - 1)),
                    }
                }
                // (What is in the client area: version 5's small icons'
                // state image is left of it.)
                let from = |(a, b): (i32, i32)| (a.max(0) - ours.0, b - ours.0);
                let want: Vec<(i32, i32)> = want.into_iter().filter(|&(_, b)| b >= 0).map(from).collect();
                let mut runs: Vec<(i32, i32)> = runs.into_iter().map(|(a, b)| (a - theirs[0], b - theirs[0])).collect();
                if let Some(left) = boxed.filter(|&left| left >= 0) {
                    // (The box's first column of ink: the classic box's
                    // edge at its left, the theme's a pixel in.)
                    let left = left - ours.0;
                    check("check box", left + i32::from(v6), runs.first().map_or(i32::MIN, |r| r.0));
                    runs.retain(|r| r.0 > left + 12);
                }
                if runs != want {
                    wrong.push(format!("version 6 {v6}, {name}: {step}: ink from the image {want:?} for {runs:?}"));
                }
                inks += 1;
            } else {
                let (named, rest) = rest.split_once(": ").unwrap();
                step = named;
                bench.step(program, lv, step, fonts);
                let view = view_of(&ctx, lv);
                if view == LVS_REPORT {
                    continue;
                }
                theirs = rect_after(rest, " icon ");
                wbounds = rect_after(rest, " bounds ");
                let label = rect_after(rest, " label ");
                ours = lv_rect(&ctx, program, lv, 0, 1);
                let (bounds, our_label) = (lv_rect(&ctx, program, lv, 0, 0), lv_rect(&ctx, program, lv, 0, 2));
                let mut check = |what: &str, ours: i32, theirs: i32| {
                    if ours != theirs {
                        wrong.push(format!("version 6 {v6}, {name}: {step}: {what} {ours} for {theirs}"));
                    }
                };
                check("icon", ours.2 - ours.0, theirs[2] - theirs[0]);
                // (Version 6's small icons' place across, #1213.)
                if v6 && view == LVS_SMALLICON {
                    check("bounds' left in the client", bounds.0, wbounds[0]);
                    // (And down, where they were placed again, #1214.)
                    check("bounds' top in the client", bounds.1, wbounds[1]);
                }
                check("bounds' left", bounds.0 - ours.0, wbounds[0] - theirs[0]);
                check("label's left", our_label.0 - ours.0, label[0] - theirs[0]);
                if view == LVS_LIST {
                    let at = numbers(&rest[rest.find(" at ").unwrap()..rest.find(" bounds ").unwrap()]);
                    let (_, point) = super::list_icons::lv_position(&ctx, program, lv, 0);
                    check("position", point.0 - ours.0, at[0] - theirs[0]);
                }
                // (The probe's line of the icon views' bar, which leaves
                // the list at its top for the hits and the ink: "Vsmall E
                // S16 X16" bounds 2 -487 before it, #1214.)
                if matches!(view, LVS_ICON | LVS_SMALLICON) {
                    for code in [6, 1, 6] {
                        listview_proc(&ctx, program, lv, 0x0115, code, 0);
                    }
                }
                parts += 1;
            }
        }
        counts.push((parts, hits, inks));
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.iter().take(80).cloned().collect::<Vec<_>>().join("\n"));
    // (Steps; parts of item 0 hit; rows of ink compared.)
    assert_eq!(counts, [(71, 117, 71), (71, 141, 71)]);
}

/// #1219: the state image is drawn, of the state list by the item's
/// index (1 its first image, none for 0), at a list view's cell's left
/// and the item's image after the state images' room (16 in version 5,
/// 19 in version 6); in version 6's small icons at the icon rectangle's
/// left and the image at its right; and the check boxes as boxes 2 into
/// their 16 in a version 5 list view (lv1219, run 50844082241: ink at
/// 0..15 and 19..34 of "Vlist S16 X16 I1" in version 6, 2..14 of "Vlist
/// C1" in version 5).
#[test]
fn state_images_and_check_boxes_are_drawn_before_the_items_images() {
    use crate::win32::{commctrl::{ImageList, ImageLists}, gfx::Rect, icon::IconImage};
    let square = |colour: u32| IconImage { width: 16, height: 16, pixels: vec![Some(colour); 256] };
    // (Where the state image and the item's image are from the icon
    // rectangle's left.)
    for (v6, view, state_at, image_at) in [(false, LVS_LIST, -16, 0), (true, LVS_LIST, -19, 0), (true, LVS_SMALLICON, 0, 19)] {
        let (ctx, mut program, list) = program_list(4, view);
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let (states, small) = (0x00A1_0001, 0x00A1_0002);
        let mut images = ImageList::new(16, 16, 0, 4, 4);
        images.push(vec![square(0xFF0000), square(0x00FF00)]);
        ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().insert(states, images);
        let mut images = ImageList::new(16, 16, 0, 4, 4);
        images.push(vec![square(0x0000FF)]);
        ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().insert(small, images);
        listview_proc(&ctx, &mut program, list, 0x1003, 1, small);
        listview_proc(&ctx, &mut program, list, 0x1003, 2, states);
        for index in 0..3 {
            insert_item(&ctx, &mut program, list, Some(&format!("Item {index}")), index, 0, 0);
            let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVITEM, 0x5_1000);
            for (field, value) in [(0, LVIF_IMAGE), (1, index), (2, 0), (7, 0)] {
                view.set(&mut program, field, value);
            }
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x104C, 0, 0x5_1000), 1, "LVM_SETITEMW");
        }
        for (index, state) in [(0, 1), (1, 2), (2, 0)] {
            super::list_selection::set_item_state(&ctx, &mut program, list, index, state << 12, 0xF000);
        }
        listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
        // (Each item's icon rectangle's left and its middle row.)
        let mut at = |index: u32| {
            let icon = lv_rect(&ctx, &mut program, list, index, 1);
            (icon.0, (icon.1 + icon.3) / 2)
        };
        let items = [at(0), at(1), at(2)];
        let what = format!("version 6 {v6}, view {view}");
        let pixel = |(left, row): (i32, i32), x: i32| list_pixel(&ctx, list, left + x, row);
        assert_eq!(pixel(items[0], state_at), 0xFF0000, "{what}: index 1, the first image");
        assert_eq!(pixel(items[1], state_at + 15), 0x00FF00, "{what}: index 2, the second");
        assert!(!matches!(pixel(items[2], state_at + 8), 0xFF0000 | 0x00FF00), "{what}: index 0, none");
        for item in items {
            assert_eq!(pixel(item, image_at), 0x0000FF, "{what}: the image after the state images");
            assert_ne!(pixel(item, image_at - 1), 0x0000FF, "{what}: not before");
        }
        let (left, _) = items[0];
        let rows = items.map(|item| item.1);
        // Check boxes in the place of the state list: a box drawn at 2
        // in version 5, nothing for an item of index 0.
        if !v6 {
            listview_proc(&ctx, &mut program, list, 0x1036, 4, 4);
            super::list_selection::set_item_state(&ctx, &mut program, list, 2, 0, 0xF000);
            listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
            let cell = left + state_at;
            let boxed = |row: i32| super::header_filters::dark_pixels(&ctx, list, Rect::new(cell, row - 7, cell + 16, row + 7));
            assert!(boxed(rows[0]) > 10, "{what}: a box");
            assert_eq!(list_pixel(&ctx, list, cell + 1, rows[0]) & 0xFF, 0xFF, "{what}: 2 into the state image");
            assert_eq!(boxed(rows[2]), 0, "{what}: none for index 0");
        }
    }
}

/// LVM_HITTEST at (x, y): the item and the flags.
pub(super) fn hit_at(ctx: &ApiContext, program: &mut Program, lv: u32, x: i32, y: i32) -> (i32, u32) {
    for (offset, value) in [(0, x as u32), (4, y as u32), (8, 0), (12, 0)] {
        program.write_u32(0x7_1000 + offset, value).unwrap();
    }
    let item = listview_proc(ctx, program, lv, 0x1012, 0, 0x7_1000) as i32;
    (item, program.read_u32(0x7_1008).unwrap())
}

/// #1205 in a few lines of Windows' (lv1066.c rounds lv1125b and
/// lv1205): the steps of a run, then LVM_GETITEMSPACING(TRUE) in
/// version 5 and in version 6. Widths with the widest label in them
/// are given less that label (Windows' 39).
#[test]
fn state_images_views_and_settings_in_the_small_spacing() {
    // (The run; version 5's and version 6's answers; whether the widest
    // label is in each.)
    let runs: [(&str, (i32, i32), (i32, i32), (bool, bool)); 22] = [
        // State images make the rows higher at once, the width later.
        ("Vsmall X32", (96, 33), (96, 33), (false, false)),
        ("Vsmall X16", (96, 17), (96, 19), (false, false)),
        ("Vsmall X16 S16", (112, 17), (131, 19), (false, false)),
        ("Vsmall X16 Vlist Vsmall", (96, 17), (115, 19), (false, false)),
        ("Vsmall X16 X0 S16", (112, 17), (112, 19), (false, false)),
        ("Vsmall C1 Vlist Vsmall", (96, 17), (112, 19), (false, false)),
        // Version 6 keeps the highest state images, version 5 none.
        ("Vsmall X32 X16", (96, 17), (96, 33), (false, false)),
        ("Vsmall X32 X0", (96, 16), (96, 33), (false, false)),
        ("Vsmall X32 X0 S16", (112, 17), (112, 19), (false, false)),
        // Version 5's check boxes are as large as its images.
        ("Vsmall L32 C1", (96, 33), (96, 19), (false, false)),
        ("Vsmall S16 L32 C1", (112, 17), (112, 19), (false, false)),
        ("Vsmall C1 C0", (96, 16), (96, 19), (false, false)),
        ("Vsmall S32 S0 C1", (128, 33), (128, 19), (false, false)),
        // The column each version measures.
        ("Vlist Vsmall", (12, 16), (96, 19), (true, false)),
        ("Vsmall Vlist Vsmall", (96, 16), (96, 19), (false, false)),
        ("Vlist Vicon", (96, 16), (96, 16), (false, false)),
        ("Vsmall S16 Vlist Vicon", (28, 17), (28, 16), (true, true)),
        ("Vicon X32 Vsmall", (44, 33), (131, 33), (true, false)),
        // Version 6 in list and report views.
        ("Vsmall X16 Vlist", (96, 17), (31, 17), (false, true)),
        ("Vsmall Vlist Vreport", (96, 16), (12, 19), (false, true)),
        ("Vicon L32 Vreport", (12, 16), (44, 19), (true, true)),
        // The non-client metrics measure version 6's rows.
        ("Vsmall E Tn", (96, 16), (96, 20), (false, false)),
    ];
    for v6 in [false, true] {
        let (ctx, mut program, _) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let bench = Bench { ctx: &ctx, v6 };
        for (run, five, six, labels) in runs {
            let mut steps = run.split(' ');
            let lv = bench.make(program, view_named(&steps.next().unwrap()[1..]), false, (150, 120));
            bench.fill(program, lv);
            let font = ListFont::of(&ctx, lv);
            let widest = (0..30).map(|index| font.width(&format!("Item {index}").encode_utf16().collect::<Vec<_>>())).max().unwrap();
            for step in steps {
                bench.step(program, lv, step, (0, 0));
            }
            let small = listview_proc(&ctx, program, lv, 0x1033, 1, 0);
            let (want, label) = if v6 { (six, labels.1) } else { (five, labels.0) };
            assert_eq!(((small & 0xFFFF) as i32, (small >> 16) as i32), (want.0 + if label { widest } else { 0 }, want.1), "version 6 {v6}: {run}");
        }
    }
}

/// #1205, the width's font: small images given count sixteen of the
/// font's characters, its average one in version 6 and a "0" in
/// version 5 (`ListFont::column_base`), and stay so when the font
/// changes. Windows' lines of lv1205 say so in its own fonts (the
/// average character and a "0" are on each line, and differ in five of
/// the fonts), and a list here in whatever stands in for Arial -20.
#[test]
fn small_images_given_count_sixteen_of_the_fonts_characters() {
    for (oracle, v6) in [(include_str!("../../testdata/lv1205-windows.txt"), false), (include_str!("../../testdata/lv1205v6-windows.txt"), true)] {
        // Windows' own: each "Vsmall F? S16".
        let (mut run, mut fonts) = ("", 0);
        for line in oracle.lines() {
            if let Some(name) = line.strip_prefix("lv1125: ") {
                run = name;
                continue;
            }
            let steps: Vec<&str> = run.split(' ').collect();
            let Some(rest) = line.strip_prefix("  S16: ") else { continue };
            if steps.len() != 3 || steps[0] != "Vsmall" || !steps[1].starts_with('F') || steps[2] != "S16" {
                continue;
            }
            let n = numbers(rest);
            let metrics = numbers(&rest[rest.find(" ave ").unwrap()..]);
            let (average, zero) = (metrics[0], metrics[1]);
            assert_eq!(n[2], 16 + 16 * if v6 { average } else { zero }, "version 6 {v6}: {run}: {line}");
            fonts += usize::from(average != zero);
        }
        assert!(fonts >= 4, "version 6 {v6}: fonts that tell the average from a \"0\": {fonts}");
        // OTW's.
        let (ctx, mut program, _) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let bench = Bench { ctx: &ctx, v6 };
        let arial = font_handle(&ctx, "Arial", -20);
        let small = |program: &mut Program, lv: u32| listview_proc(&ctx, program, lv, 0x1033, 1, 0) as i32 & 0xFFFF;
        let lv = bench.make(program, LVS_SMALLICON, false, (150, 120));
        bench.fill(program, lv);
        listview_proc(&ctx, program, lv, user::WM_SETFONT, arial, 1);
        assert_eq!(small(program, lv), 96, "version 6 {v6}: a font by itself counts nothing");
        let font = ListFont::of(&ctx, lv);
        let unit = if v6 { font.truetype.as_ref().unwrap().text_metrics().average_width } else { font.extent_width(&[u16::from(b'0')]) };
        assert!(unit > 6, "{unit}");
        listview_proc(&ctx, program, lv, 0x1003, 1, bench.images(16));
        assert_eq!(small(program, lv), 16 + 16 * unit, "version 6 {v6}");
        listview_proc(&ctx, program, lv, user::WM_SETFONT, font_handle(&ctx, "Segoe UI", -12), 1);
        assert_eq!(small(program, lv), 16 + 16 * unit, "version 6 {v6}: the font changes nothing");
        listview_proc(&ctx, program, lv, 0x1003, 1, bench.images(32));
        assert_eq!(small(program, lv), 128, "version 6 {v6}: counted again in Segoe UI 9");
        // A change of view counts in version 6 alone ("Vsmall Fa Vlist
        // Vsmall" 144 x 27; version 5's stays 96 x 24).
        let lv = bench.make(program, LVS_SMALLICON, false, (150, 120));
        bench.fill(program, lv);
        listview_proc(&ctx, program, lv, user::WM_SETFONT, arial, 1);
        bench.style(program, lv, LVS_LIST);
        bench.style(program, lv, LVS_SMALLICON);
        assert_eq!(small(program, lv), if v6 { 16 * unit } else { 96 }, "version 6 {v6}");
    }
}

/// #1124 itself: small images of 16 given to a small icon list and
/// taken away again leave a small spacing 112 wide and an icon
/// rectangle 16 wide, in both versions (Windows: "Vsmall S16 S0"); a
/// change of view makes version 6 forget them ("Vsmall S16 S0 Vlist
/// Vsmall" 96 x 19), not version 5 (112 x 17). And #1187's first point:
/// a version 6 list made in large icons answers 96 x 16 for the small
/// spacing whatever small images it has ("Vicon S16"), where version 5
/// answers 112 x 17.
#[test]
fn small_images_taken_away_leave_their_room_until_version_6_changes_view() {
    for v6 in [true, false] {
        let (ctx, mut program, _) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let bench = Bench { ctx: &ctx, v6 };
        let small = |program: &mut Program, lv: u32| {
            let spacing = listview_proc(&ctx, program, lv, 0x1033, 1, 0);
            ((spacing & 0xFFFF) as i32, (spacing >> 16) as i32)
        };
        let icon = |program: &mut Program, lv: u32| {
            let rect = lv_rect(&ctx, program, lv, 0, LVIR_ICON);
            rect.2 - rect.0
        };
        let row = if v6 { 19 } else { 17 };
        let lv = bench.make(program, LVS_SMALLICON, false, (150, 120));
        bench.fill(program, lv);
        assert_eq!((small(program, lv).0, icon(program, lv)), (96, 0), "version 6 {v6}");
        listview_proc(&ctx, program, lv, 0x1003, 1, bench.images(16));
        assert_eq!((small(program, lv), icon(program, lv)), ((112, row), 16), "version 6 {v6}");
        assert_eq!(listview_proc(&ctx, program, lv, 0x1003, 1, 0), bench.images(16));
        assert_eq!(listview_proc(&ctx, program, lv, 0x1002, 1, 0), 0, "LVM_GETIMAGELIST: the list is gone");
        assert_eq!((small(program, lv), icon(program, lv)), ((112, row), 16), "version 6 {v6}: the room stays");
        bench.style(program, lv, LVS_LIST);
        assert_eq!(icon(program, lv), if v6 { 0 } else { 16 }, "version 6 {v6}: in list view");
        bench.style(program, lv, LVS_SMALLICON);
        assert_eq!((small(program, lv), icon(program, lv)), if v6 { ((96, 19), 0) } else { ((112, 17), 16) }, "version 6 {v6}: after a change of view");
        // Large icons.
        let lv = bench.make(program, LVS_ICON, false, (150, 120));
        bench.fill(program, lv);
        assert_eq!(small(program, lv), (96, 16), "version 6 {v6}");
        listview_proc(&ctx, program, lv, 0x1003, 1, bench.images(16));
        assert_eq!(small(program, lv), if v6 { (96, 16) } else { (112, 17) }, "version 6 {v6}: small images in large icons");
        listview_proc(&ctx, program, lv, 0x1003, 0, bench.images(32));
        assert_eq!(small(program, lv), if v6 { (96, 16) } else { (112, 17) }, "version 6 {v6}: large images given");
        listview_proc(&ctx, program, lv, user::WM_SETFONT, 0, 1);
        assert_eq!(small(program, lv), if v6 { (96, 33) } else { (112, 17) }, "version 6 {v6}: WM_SETFONT measures");
    }
}

/// The signed numbers of a line.
fn signed(text: &str) -> Vec<i32> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(|c: char| c.is_ascii_digit()) {
        let negative = rest[..at].ends_with('-');
        let end = rest[at..].find(|c: char| !c.is_ascii_digit()).map_or(rest.len(), |end| at + end);
        let value: i32 = rest[at..end].parse().unwrap();
        found.push(if negative { -value } else { value });
        rest = &rest[end..];
    }
    found
}

/// #1186: an icon view's bar and its list go together over changes of
/// view, image lists, font and LVM_ARRANGE: SB_TOP leaves the bar at 0,
/// a line down a line further (21 after "Vicon L32 Vsmall L16 F A S16"
/// in version 6, not 19) and the list as far (LVM_GETORIGIN's y 19 from
/// -2 there), and back in large icons the origin is 0,0. Replayed from
/// Windows Server 2025 (`scripts/windows-oracle/lv1066.c` round lv1186,
/// run 50823049349, kept as `testdata/lv1186-windows.txt` and
/// `lv1186v6-windows.txt`; Server 2022 the same), for both versions:
/// lv1084b's runs and eight more, by the style and, in version 6, by
/// LVM_SETVIEW. Compared after each step in the icon views:
/// LVM_GETORIGIN and SB_VERT's position after the step, SB_TOP,
/// SB_LINEDOWN and SB_TOP again. And #1214: in version 6's small icons
/// the list and its bar are apart after some steps, where the items were
/// placed again past where they were (`place_small_again`) and the
/// origin kept inside the view: "Vicon Vsmall" 283 with the bar at 0,
/// "Vicon L32 Vsmall" 0 with the bar at 2.
#[test]
fn the_icons_bar_and_origin_go_together_over_changes_of_view_and_images_as_on_windows() {
    for (oracle, v6) in [(include_str!("../../testdata/lv1186-windows.txt"), false), (include_str!("../../testdata/lv1186v6-windows.txt"), true)] {
        let (ctx, mut program, _) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let bench = Bench { ctx: &ctx, v6 };
        let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
        let (mut lv, mut setview, mut name) = (0, false, "");
        let (mut steps, mut compared, mut apart, mut across) = (0, 0, 0, 0);
        for line in oracle.lines() {
            if let Some(run) = line.strip_prefix("lv1084b ") {
                setview = run.starts_with("LVM_SETVIEW");
                name = run.split_once(": ").unwrap().1;
                lv = bench.make(program, view_named(&name.split(' ').next().unwrap()[1..]), false, (150, 120));
                bench.fill(program, lv);
                continue;
            }
            let Some((step, rest)) = line.strip_prefix("  ").and_then(|l| l.split_once(": ")) else { continue };
            // (Version 5 has no LVM_SETVIEW: Windows' list stays as made.)
            if setview && !v6 {
                continue;
            }
            match step.split_at(1) {
                ("A", _) => drop(listview_proc(&ctx, program, lv, 0x1016, 0, 0)),
                ("V", view) if setview => drop(listview_proc(&ctx, program, lv, 0x108E, view_named(view), 0)),
                _ => bench.step(program, lv, step, fonts),
            }
            steps += 1;
            let n = numbers(rest);
            assert_eq!(bench.large(program, lv), (n[0], n[1]), "version 6 {v6}: {name}: {line}");
            // (The probe asks where the style names an icon view, which
            // LVM_SETVIEW leaves; the view is the list's.)
            if !matches!(view_of(&ctx, lv), LVS_ICON | LVS_SMALLICON) || !rest.contains(" origin ") {
                continue;
            }
            let small6 = v6 && view_of(&ctx, lv) == LVS_SMALLICON;
            let mut seen = Vec::new();
            for (tag, code) in [(" origin ", None), (" top ", Some(6)), (" at ", Some(1)), (" back ", Some(6))] {
                if let Some(code) = code {
                    listview_proc(&ctx, program, lv, 0x0115, code, 0);
                }
                let want = signed(&rest[rest.find(tag).unwrap()..]);
                assert_eq!(want[0], 1, "LVM_GETORIGIN answers: {line}");
                let origin = lv_origin(&ctx, program, lv);
                seen.push(((origin.0, origin.1, list_bar(&ctx, lv, 1).2), (want[1], want[2], want[3])));
            }
            let [(ours_after, after), (ours_top, top), (ours_at, at), (ours_back, back)] = seen[..] else { panic!() };
            let what = format!("version 6 {v6}, by LVM_SETVIEW {setview}: {name}: {line}");
            // The bar: at the top, a line down, at the top again.
            assert_eq!((top.2, at.2, back.2), (0, n[1] / 2, 0), "{what}");
            assert_eq!((ours_top.2, ours_at.2, ours_back.2), (top.2, at.2, back.2), "{what}");
            // The list goes as far as its bar, and back.
            assert_eq!((at.1 - top.1, back), (at.2, top), "{what}");
            assert_eq!((ours_at.1 - ours_top.1, ours_back), (at.2, ours_top), "{what}");
            // Where the list is, after the step and with its bar at the
            // top: at its items' top, 2 above in version 6's small icons,
            // but where they were placed again (#1214: 283 and 592 with
            // the bar at 0, 283 with it at 285, 0 with it at 2).
            assert_eq!((ours_after.1, ours_after.2, ours_top.1), (after.1, after.2, top.1), "{what}");
            apart += usize::from(after.1 - after.2 != if small6 { -2 } else { 0 } || top.1 != if small6 { -2 } else { 0 });
            // Across: 0, but in version 6's small icons -2 until the list
            // takes its place across again with small or state images
            // (#1213: "Vicon L32 Vsmall S16 L16 A" 0 from A on, "Vicon
            // X16 Vsmall" 0).
            assert_eq!([ours_after.0, ours_top.0, ours_at.0, ours_back.0], [after.0, top.0, at.0, back.0], "{what}");
            across += usize::from(small6 && top.0 == 0);
            compared += 1;
        }
        // (Steps, those in an icon view, those whose list and bar were
        // apart or whose list was not at its items' top, and version 6's
        // small icons at their points across.)
        assert_eq!((steps, compared, apart, across), if v6 { (218, 179, 20, 15) } else { (109, 97, 0, 0) }, "version 6 {v6}");
    }
}

/// #1214: version 6's small icons placed again past where the others
/// still are (`place_small_again`) and the list kept inside its view
/// (`sync_list_scroll`), replayed from Windows Server 2025
/// (`scripts/windows-oracle/lv1066.c` rounds lv1124, lv1125, lv1201,
/// lv1205 and lv1219, `testdata/lv1124v6-windows.txt`,
/// `lv1125v6-windows.txt`, `lv1201v6-windows.txt`, `lv1205v6-windows.txt`
/// and `lv1219v6-windows.txt`; Server 2022 the same). After each step in
/// small icons: items 0 to 4's LVM_GETITEMPOSITION ("Vsmall S32" 0,594
/// 0,627 ..., "Vicon Vsmall" 0,285 0,304 ...), item 0's bounds' top in
/// the client area (where the list is down: "Vsmall X32 C1" -458, the
/// last page) and SB_VERT's range; then the probe's line of the bar
/// (SB_TOP, SB_LINEDOWN, SB_TOP), which leaves the list at its top.
///
/// WM_SETFONT leaves the items where they were ("Vsmall L16 Fa" 0,19
/// with rows of 27, `hold_arrangement`), and SetWindowTheme the view's
/// range ("Vsmall E" 0..575 with bounds 18 high, `theme_keeps_view`), or
/// with check boxes places them again ("Vsmall X16 C1 E" at 0,580 in rows
/// of 20) (#1279).
///
/// Set aside: the steps of a run from the first whose small icons'
/// rows (LVM_GETITEMSPACING(TRUE)) are not Windows', OTW's stand-ins for
/// the other fonts having other cells (Segoe UI, Tahoma and Arial have
/// Windows' since #1377), except that items held where WM_SETFONT found
/// them must have Windows' points.
#[test]
fn version_6s_small_icons_are_placed_again_past_where_the_others_still_are_as_on_windows() {
    let mut wrong = Vec::new();
    let mut counts = Vec::new();
    for oracle in [
        include_str!("../../testdata/lv1124v6-windows.txt"),
        include_str!("../../testdata/lv1125v6-windows.txt"),
        include_str!("../../testdata/lv1201v6-windows.txt"),
        include_str!("../../testdata/lv1205v6-windows.txt"),
        include_str!("../../testdata/lv1219v6-windows.txt"),
    ] {
        let (ctx, mut program, _) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = true;
        let bench = Bench { ctx: &ctx, v6: true };
        let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
        let others = [("t", "Tahoma", -11), ("c", "Courier New", -16), ("s", "Segoe UI", -20), ("r", "Times New Roman", -24), ("b", "Segoe UI Bold", -12), ("m", "MS Sans Serif", -11), ("v", "Verdana", -13), ("g", "Georgia", -15), ("n", "Consolas", -13)]
            .map(|(letter, face, height)| (letter, font_handle(&ctx, face, height)));
        let (mut lv, mut name) = (0, "");
        // Whether the run's small icons were in rows of another height
        // than Windows' (a stand-in font's cells).
        let mut skewed = false;
        // Steps compared, those the same; set aside for the font's cells.
        let (mut compared, mut same, mut for_font) = (0, 0, 0);
        for line in oracle.lines() {
            if let Some(run) = line.strip_prefix("lv1125: ") {
                (name, lv, skewed) = (run, bench.start(program, run), false);
                continue;
            }
            // (A step's own line: the view's name after it.)
            let Some((step, rest)) = line.strip_prefix("  ").and_then(|l| l.split_once(": ")) else { continue };
            if lv == 0 || step.contains(' ') || !["icon ", "small ", "list ", "report "].iter().any(|view| rest.starts_with(view)) {
                continue;
            }
            match others.iter().find(|(letter, _)| step.strip_prefix('F') == Some(letter)) {
                Some(&(_, font)) => drop(listview_proc(&ctx, program, lv, user::WM_SETFONT, font, 1)),
                None => bench.step(program, lv, step, fonts),
            }
            let view = view_of(&ctx, lv);
            if !matches!(view, LVS_ICON | LVS_SMALLICON) {
                continue;
            }
            if view == LVS_SMALLICON {
                let at = rest.find(" at ").unwrap();
                let theirs = (signed(&rest[at..rest.find(" bounds ").unwrap()]), rect_after(rest, " bounds ")[1], signed(&rest[rest.find(" SB_VERT ").unwrap()..])[1]);
                let points: Vec<i32> = (0..5).flat_map(|index| <[i32; 2]>::from(super::list_icons::lv_position(&ctx, program, lv, index).1)).collect();
                let ours = (points, lv_rect(&ctx, program, lv, 0, 0).1, list_bar(&ctx, lv, 1).1);
                compared += 1;
                // (The rows: LVM_GETITEMSPACING(TRUE)'s height, Windows'
                // on the line.)
                let their_row = numbers(&rest[rest.find(" small ").unwrap()..])[1];
                // (Items held where WM_SETFONT found them, in the rows of
                // before while those were Windows' too, do not depend on
                // the new font's cells: their points are compared.)
                let held = !skewed && theirs.0[3] - theirs.0[1] != their_row;
                skewed |= (listview_proc(&ctx, program, lv, 0x1033, 1, 0) >> 16) as i32 != their_row;
                if ours == theirs {
                    same += 1;
                } else if skewed && !(held && ours.0 != theirs.0) {
                    for_font += 1;
                } else {
                    wrong.push(format!("{name}: {step}: OTW {ours:?} for {theirs:?}"));
                }
            }
            for code in [6, 1, 6] {
                listview_proc(&ctx, program, lv, 0x0115, code, 0);
            }
        }
        counts.push((compared, same, for_font));
    }
    // (#1421: WM_SETTINGCHANGE's new spacing places held items again
    // past where they are, `settings_spacing_again`; the font it makes
    // again keeps the view, `font_keeps_view`.)
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.iter().take(80).cloned().collect::<Vec<_>>().join("\n"));
    // (Small icon steps compared, those the same, those set aside for
    // the font's cells: lv1124, lv1125, lv1201, lv1205, lv1219; since
    // Segoe UI, Tahoma and Arial have Windows' cells (#1377), and Courier
    // New and Times New Roman (#1432), only fonts OTW has no Windows
    // measure of.)
    assert_eq!(counts, [(97, 97, 0), (558, 558, 0), (243, 243, 0), (476, 464, 12), (48, 48, 0)]);
}

/// #1279: version 6's small icons under LVS_AUTOARRANGE stay where they
/// were over WM_SETFONT, their bounds and range those of the new font
/// (lv1205v6 "Vsmall Fs S16": Segoe UI -20 keeps 0,19 with bounds 2 2 61
/// 34 and SB_VERT 0..588), until a change of view puts them in the new
/// rows ("Vsmall Fs Vlist Vsmall" 0,32, 0..965) or small images place
/// them again past where they are (0,608 0,640); SetWindowTheme
/// keeps the view's range though the bounds are 18 high ("Vsmall E"
/// 0..575), and with check boxes places them again in the theme's rows
/// of 20 ("Vsmall X16 C1 E" 0,580, 0..604).
#[test]
fn version_6s_small_icons_stay_over_a_font_and_keep_their_range_over_the_theme() {
    let (ctx, mut program, _) = program_list(4, 0);
    let program = &mut program;
    ctx.shared.borrow_mut().uxtheme.themed = true;
    let bench = Bench { ctx: &ctx, v6: true };
    let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
    let big = font_handle(&ctx, "Segoe UI", -20);
    let state = |program: &mut Program, lv: u32| {
        // (Item 1's point, item 0's bounds' top and bottom, SB_VERT's
        // last.)
        // (Asked in the probe's order: the points, then the bounds.)
        let point = super::list_icons::lv_position(&ctx, program, lv, 1).1;
        let bounds = lv_rect(&ctx, program, lv, 0, 0);
        (point, (bounds.1, bounds.3), list_bar(&ctx, lv, 1).1)
    };
    for (run, after) in [
        ("Vsmall Fs", ((0, 19), (2, 34), 588)),
        ("Vsmall Fs S16", ((0, 640), (2, 34), 965)),
        ("Vsmall Fs Vlist Vsmall", ((0, 32), (0, 32), 965)),
        ("Vsmall E", ((0, 19), (2, 20), 575)),
        ("Vsmall E T", ((0, 20), (2, 21), 604)),
        ("Vsmall X16 C1 E", ((0, 600), (2, 21), 604)),
    ] {
        let lv = bench.start(program, run);
        for step in run.split(' ').skip(1) {
            // (The probe's line of the bar after each step before.)
            for code in [6, 1, 6] {
                listview_proc(&ctx, program, lv, 0x0115, code, 0);
            }
            match step {
                "Fs" => drop(listview_proc(&ctx, program, lv, user::WM_SETFONT, big, 1)),
                _ => bench.step(program, lv, step, fonts),
            }
        }
        assert_eq!(state(program, lv), after, "{run}");
    }
}

/// #1421: WM_SETTINGCHANGE over version 6's small icons held by
/// WM_SETFONT in rows of another font (Windows Server 2025 and 2022,
/// `lv1066.c` rounds lv1125 and lv1201, `testdata/lv1125v6-windows.txt`
/// and `lv1201v6-windows.txt`). A new system spacing (G1, 90 x 100) places
/// them again past where they are, the origin following them to 594, and
/// then from the first cell: "Vsmall L16 Fa G1 T" item 1 at 0,27, item
/// 0's bounds from -592, SB_VERT 0..815; without it, at 2 ("Vsmall L16 Fa
/// T"). The list's own font made again (G2 Arial -20 and back) keeps the
/// view, though the rows are 19 again: "Vsmall G2 F0 G0 T" 0..583, as
/// after F0; arranged again, it is taken again ("Vsmall G2 T G0 T" 0..575).
#[test]
fn version_6s_small_icons_held_by_a_font_follow_wm_settingchange_as_on_windows() {
    let (ctx, mut program, _) = program_list(4, 0);
    let program = &mut program;
    ctx.shared.borrow_mut().uxtheme.themed = true;
    let bench = Bench { ctx: &ctx, v6: true };
    let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
    let state = |program: &mut Program, lv: u32| {
        // (Item 1's point, item 0's bounds' top and bottom, SB_VERT's
        // last; the points asked first, as the probe does.)
        let point = super::list_icons::lv_position(&ctx, program, lv, 1).1;
        let bounds = lv_rect(&ctx, program, lv, 0, 0);
        (point, (bounds.1, bounds.3), list_bar(&ctx, lv, 1).1)
    };
    for (run, after) in [
        ("Vsmall L16 Fa G1 T", ((0, 27), (-592, -565), 815)),
        ("Vsmall L16 Fa T", ((0, 27), (2, 29), 815)),
        ("Vsmall L16 G1 T", ((0, 19), (2, 21), 575)),
        ("Vsmall G2 F0", ((0, 19), (2, 29), 583)),
        ("Vsmall G2 F0 G0 T", ((0, 19), (2, 21), 583)),
        ("Vsmall G2 F F0 G0 T", ((0, 19), (2, 21), 583)),
        ("Vsmall G2 T G0 T", ((0, 19), (2, 21), 575)),
    ] {
        let lv = bench.start(program, run);
        for step in run.split(' ').skip(1) {
            // (The probe's line of the bar after each step before.)
            for code in [6, 1, 6] {
                listview_proc(&ctx, program, lv, 0x0115, code, 0);
            }
            bench.step(program, lv, step, fonts);
        }
        assert_eq!(state(program, lv), after, "{run}");
        // (G steps change the system: back as it was.)
        bench.step(program, lv, "G0", fonts);
    }
}

/// #1213: version 6's small icons start 2 right of their points
/// (LVM_GETORIGIN's x -2, item 0's bounds from 2) until the list takes
/// its place across again with small images, a state list or the
/// Explorer theme it measured its rows with: small images given leave
/// it, WM_SETTINGCHANGE of any setting takes it ("Vsmall S16 Tw" 0); the
/// theme alone does not ("Vsmall E Tw" -2), measured with it does
/// ("Vsmall E T" 0); a state list taken away puts it back ("Vsmall X16
/// Vlist Vsmall X0" 0, then -2). Windows Server 2025, lv1066.c rounds
/// lv1205 and lv1125 (`testdata/lv1205v6-windows.txt`,
/// `lv1125v6-windows.txt`).
#[test]
fn version_6s_small_icons_take_their_place_across_again_as_on_windows() {
    for (run, wanted) in [("Vsmall S16 Tw", &[-2, -2, 0][..]), ("Vsmall E Tw", &[-2, -2, -2]), ("Vsmall E T", &[-2, -2, 0]), ("Vsmall X16 Vlist Vsmall X0", &[-2, -2, 0, -2])] {
        let (ctx, mut program, _) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = true;
        let bench = Bench { ctx: &ctx, v6: true };
        let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
        let lv = bench.start(program, run);
        let mut got = vec![lv_origin(&ctx, program, lv).0];
        for step in run.split(' ').skip(1) {
            bench.step(program, lv, step, fonts);
            if view_of(&ctx, lv) == LVS_SMALLICON {
                let x = lv_origin(&ctx, program, lv).0;
                assert_eq!(lv_rect(&ctx, program, lv, 0, 0).0, -x, "{run}: {step}: bounds' left");
                got.push(x);
            }
        }
        assert_eq!(got, wanted, "{run}");
    }
}

/// #1186 itself: a version 6 list made in large icons with large images
/// of 32, changed to small icons, given large images of 16, a font,
/// LVM_ARRANGE and small images of 16 goes a line of 21 from the top
/// (Windows: "at 1,-2,19 pos 21"), its origin 2 above its bar, and back
/// in large icons answers an origin of 0,0 and a line of 29.
#[test]
fn a_version_6_list_from_large_icons_scrolls_its_first_line_whole_after_arrange_and_small_images() {
    let (ctx, mut program, _) = program_list(4, 0);
    let program = &mut program;
    ctx.shared.borrow_mut().uxtheme.themed = true;
    let bench = Bench { ctx: &ctx, v6: true };
    let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
    let lv = bench.make(program, LVS_ICON, false, (150, 120));
    bench.fill(program, lv);
    for step in ["L32", "Vsmall", "L16", "F"] {
        bench.step(program, lv, step, fonts);
    }
    listview_proc(&ctx, program, lv, 0x1016, 0, 0);
    bench.step(program, lv, "S16", fonts);
    let go = |program: &mut Program, code: u32| {
        listview_proc(&ctx, program, lv, 0x0115, code, 0);
        (list_bar(&ctx, lv, 1).2, lv_origin(&ctx, program, lv).1)
    };
    assert_eq!([go(program, 6), go(program, 1), go(program, 1), go(program, 6)], [(0, -2), (21, 19), (42, 40), (0, -2)]);
    bench.step(program, lv, "Vicon", fonts);
    assert_eq!(lv_origin(&ctx, program, lv), (0, 0));
    assert_eq!([go(program, 6), go(program, 1), go(program, 6)], [(0, 0), (29, 29), (0, 0)]);
}

/// #1226: a program's SystemParametersInfo(SPI_SETICONMETRICS) with
/// SPIF_UPDATEINIFILE | SPIF_SENDCHANGE tells its top-level windows
/// WM_SETTINGCHANGE (0x2E, "WindowMetrics") inside the call, and a list
/// view that is one takes the new spacing at once, as "Vsmall G1 T"
/// does (58 x 68 for a spacing of 90 x 100); SPIF_SENDCHANGE alone, or
/// SPIF_UPDATEINIFILE alone, tells nobody (spi1226.c), and the list keeps
/// what it had (43 x 43).
#[test]
fn a_set_of_the_icon_metrics_with_sendchange_rearranges_a_top_level_list() {
    for v6 in [false, true] {
        for (flags, want) in [(3, (58, 68)), (2, (43, 43)), (1, (43, 43))] {
            let (ctx, mut program, _) = program_list(4, 0);
            let program = &mut program;
            ctx.shared.borrow_mut().uxtheme.themed = v6;
            let bench = Bench { ctx: &ctx, v6 };
            bench.system(program, "0");
            let params = user::CreateParams { class: "SysListView32".into(), style: 0x9000_0000 | 2 | LVS_AUTOARRANGE | 0x40, x: 10, y: 10, width: 150, height: 120, ..Default::default() };
            let lv = user::create_window(&ctx, program, params);
            bench.fill(program, lv);
            assert_eq!(bench.large(program, lv), (43, 43));
            const AT: u32 = 0x7_1000;
            let mut metrics = Vec::new();
            for number in [108, 90, 100, 1, -12, 0, 0, 0, 400, 0, 0] {
                metrics.extend_from_slice(&(number as i32).to_le_bytes());
            }
            for unit in "Segoe UI".encode_utf16().chain(core::iter::repeat(0)).take(32) {
                metrics.extend_from_slice(&unit.to_le_bytes());
            }
            program.write_bytes(AT, &metrics).unwrap();
            let answer = crate::win32::unicode::dispatch(&ctx, program, "USER32.dll", "SystemParametersInfoW", &[0x2E, 108, AT, flags], 0);
            assert_eq!(answer.map(|o| o.value), Some(1));
            assert_eq!(bench.large(program, lv), want, "version 6 {v6}, fWinIni {flags}");
        }
    }
}
