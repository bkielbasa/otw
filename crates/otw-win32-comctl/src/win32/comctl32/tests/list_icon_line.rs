#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_scroll::list_bar;
use super::*;

/// One list of a replay of lv1084: the image lists by size, the fonts.
struct Bench<'a> {
    ctx: &'a ApiContext,
    v6: bool,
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

    /// A line of the probe's against the list: the large spacing, the
    /// lines, and the wheel's notch where the page is Windows' (its
    /// lines are as many as the page has room for, 3 at most).
    fn compare(&self, program: &mut Program, lv: u32, across: bool, line: &str) {
        let n = numbers(line.split_once(": tm ").unwrap().1);
        // tm, large 2, small 2, client 2, min, max, page, pos, line,
        // line, back, page, top, wheel.
        assert_eq!(self.large(program, lv), (n[1], n[2]), "version 6 {}: {line}", self.v6);
        assert_eq!((n[11], n[12], n[13]), (if across { n[1] } else { n[2] } / 2, n[11] * 2, n[11]), "Windows' line is half the spacing: {line}");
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
                // (The second line on from the first: in version 6 the
                // first after "Vicon L32 Vsmall L16 F A S16" goes 19, the
                // bar 2 off its list, #1186.)
                let ours = bench.lines(program, lv, false).1;
                assert_eq!(ours[1] - ours[0], want, "version 6 {v6}, by LVM_SETVIEW {setview}: {line}");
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
/// WM_SYSCOLORCHANGE and WM_SETTINGCHANGE of eight kinds) but those
/// that change the system's icon metrics (G), which OTW's are not.
/// Compared after each step: LVM_GETITEMSPACING's large spacing and, in
/// the icon views, the line of the bar. Not compared: LVM_SETICONSPACING
/// of -1 that Windows answers with 43 x 43 (OTW: 65535, #1187).
#[test]
fn wm_settingchange_takes_the_large_spacing_from_the_sizes_the_list_keeps_as_on_windows() {
    for (oracle, v6) in [(include_str!("../../testdata/lv1125-windows.txt"), false), (include_str!("../../testdata/lv1125v6-windows.txt"), true)] {
        let (ctx, mut program, _) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let bench = Bench { ctx: &ctx, v6 };
        let segoe = font_handle(&ctx, "Segoe UI", -12);
        let arial = font_handle(&ctx, "Arial", -20);
        let (mut lv, mut skip, mut steps, mut changed, mut name) = (0, false, 0, 0, "");
        for line in oracle.lines() {
            if let Some(run) = line.strip_prefix("lv1125: ") {
                skip = run.split(' ').any(|step| step.starts_with('G'));
                name = run;
                if !skip {
                    lv = bench.make(program, view_named(&run.split(' ').next().unwrap()[1..]), false, (150, 120));
                    bench.fill(program, lv);
                }
                continue;
            }
            let Some((step, rest)) = line.strip_prefix("  ").and_then(|l| l.split_once(": ")) else { continue };
            if skip || step.starts_with("system") {
                continue;
            }
            let was = bench.large(program, lv);
            let mut send = |msg: u32, wparam: u32, lparam: u32| {
                listview_proc(&ctx, program, lv, msg, wparam, lparam);
            };
            match step.split_at(1) {
                ("L", size) => send(0x1003, 0, bench.images(size.parse().unwrap())),
                ("S", size) => send(0x1003, 1, bench.images(size.parse().unwrap())),
                ("X", size) => send(0x1003, 2, bench.images(size.parse().unwrap())),
                ("F", "") => send(user::WM_SETFONT, segoe, 1),
                ("F", "a") => send(user::WM_SETFONT, arial, 1),
                ("F", "0") => send(user::WM_SETFONT, 0, 1),
                ("C", on) => send(0x1036, 4, if on == "1" { 4 } else { 0 }),
                ("E", "") => bench.explorer(program, lv),
                ("E", "0") => assert_eq!(crate::win32::uxtheme::set_window_theme(&ctx, program, lv, None, None), 0),
                ("P", _) => send(0x1035, 0, at(60, 40)),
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
                ("V", view) => bench.style(program, lv, view_named(view)),
                // (Version 5 has no LVM_SETVIEW: Windows' list stays.)
                ("M", view) if v6 => send(0x108E, view_named(view), 0),
                ("M", _) => {}
                other => panic!("{other:?}"),
            }
            let n = numbers(rest);
            steps += 1;
            if step == "R" && (n[0], n[1]) == (43, 43) {
                continue;
            }
            assert_eq!(bench.large(program, lv), (n[0], n[1]), "version 6 {v6}: {line}");
            changed += usize::from(step.starts_with('T') && was != (n[0], n[1]));
            // (Small images given to a list that came from large icons:
            // OTW's bar is 2 off its list, #1186.)
            let off = v6 && name == "Vicon X16 Vsmall S32 Vicon" && step == "S32";
            if let (true, false, Some(at)) = (matches!(view_of(&ctx, lv), LVS_ICON | LVS_SMALLICON), off, rest.find(" line ")) {
                let want = numbers(&rest[at..])[0];
                assert_eq!(want, n[1] / 2, "{line}");
                let ours = bench.lines(program, lv, false).1;
                assert_eq!(ours[1] - ours[0], want, "version 6 {v6}, {name}: {line}");
            }
        }
        assert_eq!((steps, changed), if v6 { (617, 55) } else { (617, 0) }, "version 6 {v6}");
    }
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
