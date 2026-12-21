#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_icons::{lv_origin, lv_rect};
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

    /// One of lv1066.c's `step1125` steps: image lists (L large, S
    /// small, X state, of the size named, 0 for none), views (V by the
    /// style, M by LVM_SETVIEW), fonts (F Segoe UI 9, Fa Arial -20, F0
    /// none), check boxes (C1, C0), the Explorer theme (E, E0), a
    /// spacing set (P 60 x 40, R -1), WM_THEMECHANGED (H),
    /// WM_SYSCOLORCHANGE (Y) and WM_SETTINGCHANGE (T and its kinds).
    fn step(&self, program: &mut Program, lv: u32, step: &str, (segoe, arial): (u32, u32)) {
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
            ("V", view) => self.style(program, lv, view_named(view)),
            // (Version 5 has no LVM_SETVIEW: Windows' list stays.)
            ("M", view) if self.v6 => send(0x108E, view_named(view), 0),
            ("M", _) => {}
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
            bench.step(program, lv, step, (segoe, arial));
            let n = numbers(rest);
            steps += 1;
            if step == "R" && (n[0], n[1]) == (43, 43) {
                continue;
            }
            assert_eq!(bench.large(program, lv), (n[0], n[1]), "version 6 {v6}: {line}");
            changed += usize::from(step.starts_with('T') && was != (n[0], n[1]));
            if let (true, Some(at)) = (matches!(view_of(&ctx, lv), LVS_ICON | LVS_SMALLICON), rest.find(" line ")) {
                let want = numbers(&rest[at..])[0];
                assert_eq!(want, n[1] / 2, "{line}");
                let ours = bench.lines(program, lv, false).1;
                assert_eq!(ours[..3], [want, want * 2, want], "version 6 {v6}, {name}: {line}");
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

/// Whether a run of lv1066.c's steps turns check boxes on over a state
/// list the program gave: Windows' check boxes take that list's place
/// (and destroy it), where OTW keeps it in its place (#1201).
fn boxes_over_a_state_list(run: &str) -> bool {
    let mut given = false;
    for step in run.split(' ') {
        match step.split_at(1) {
            ("X", size) => given = size != "0",
            ("C", "1") if given => return true,
            _ => {}
        }
    }
    false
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
/// same): every run of steps but those that change the system's icon
/// metrics (G) and those that turn check boxes on over a state list
/// (`boxes_over_a_state_list`, #1201). Compared after each step, in
/// every view: LVM_GETITEMSPACING(TRUE)'s width, until the run sets a
/// font other than Segoe UI 9 (the widths count the font's characters
/// and labels, which are not Windows' in OTW's stand-ins for the other
/// fonts); its height where the font's cell is Windows' (Arial -20: 23
/// there, 22 here); in lv1124's and lv1205's lines the width of item
/// 0's icon rectangle outside large icons while the list has had no
/// state images (they are not in OTW's rectangles, #1219); and in lv1205's a
/// list view's LVM_GETCOLUMNWIDTH. A width with the widest label in it
/// is a pixel under Windows' (OTW's "Item 29" is 38 wide in its Segoe
/// UI, Windows' 39): those are counted apart.
#[test]
fn the_small_images_room_stays_when_their_list_is_taken_away_as_on_windows() {
    let mut counts = Vec::new();
    let mut wrong = Vec::new();
    for (oracle, v6, parts) in [
        (include_str!("../../testdata/lv1125-windows.txt"), false, false),
        (include_str!("../../testdata/lv1125v6-windows.txt"), true, false),
        (include_str!("../../testdata/lv1124-windows.txt"), false, true),
        (include_str!("../../testdata/lv1124v6-windows.txt"), true, true),
        (include_str!("../../testdata/lv1205-windows.txt"), false, true),
        (include_str!("../../testdata/lv1205v6-windows.txt"), true, true),
    ] {
        let (ctx, mut program, _) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let bench = Bench { ctx: &ctx, v6 };
        let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
        let others = [("t", "Tahoma", -11), ("c", "Courier New", -16), ("s", "Segoe UI", -20), ("r", "Times New Roman", -24), ("b", "Segoe UI Bold", -12), ("m", "MS Sans Serif", -11), ("v", "Verdana", -13), ("g", "Georgia", -15), ("n", "Consolas", -13)]
            .map(|(letter, face, height)| (letter, font_handle(&ctx, face, height)));
        let (mut lv, mut skip, mut name) = (0, false, "");
        // Whether the run has set another font, and has had state
        // images; how much narrower OTW's widest label is.
        let (mut fonted, mut stated, mut narrower) = (false, false, 0);
        let (mut steps, mut widths, mut labelled, mut heights, mut icons, mut columns) = (0, 0, 0, 0, 0, 0);
        for line in oracle.lines() {
            if let Some(run) = line.strip_prefix("lv1125: ") {
                skip = run.split(' ').any(|step| step.starts_with('G')) || boxes_over_a_state_list(run);
                name = run;
                if !skip {
                    lv = bench.make(program, view_named(&run.split(' ').next().unwrap()[1..]), false, (150, 120));
                    bench.fill(program, lv);
                    (fonted, stated) = (false, false);
                    let font = ListFont::of(&ctx, lv);
                    let widest = (0..30).map(|index| font.width(&format!("Item {index}").encode_utf16().collect::<Vec<_>>())).max().unwrap();
                    narrower = 39 - widest;
                }
                continue;
            }
            let Some((step, rest)) = line.strip_prefix("  ").and_then(|l| l.split_once(": ")) else { continue };
            if skip || step.starts_with("system") {
                continue;
            }
            match others.iter().find(|(letter, _)| step.strip_prefix('F') == Some(letter)) {
                Some(&(_, font)) => drop(listview_proc(&ctx, program, lv, user::WM_SETFONT, font, 1)),
                None => bench.step(program, lv, step, fonts),
            }
            fonted |= step.starts_with('F') && !matches!(step, "F" | "F0");
            stated |= step.starts_with(['X', 'C']);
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
            if let (true, Some(at)) = (parts && view != LVS_ICON && !stated, rest.find(" icon ")) {
                let want = numbers(&rest[at..rest.find(" label ").unwrap()]);
                // (Negative tops scrolled away: the width is of the
                // first and third numbers, which are not.)
                let rect = lv_rect(&ctx, program, lv, 0, LVIR_ICON);
                check("icon", rect.2 - rect.0, want[2] - want[0]);
                icons += 1;
            }
        }
        counts.push((steps, widths, labelled, heights, icons, columns));
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.iter().take(80).cloned().collect::<Vec<_>>().join("\n"));
    // (Steps; widths the same and a label's pixel under; heights, icon
    // rectangles and a list view's columns compared.)
    assert_eq!(counts, [(608, 570, 27, 599, 0, 0), (608, 575, 22, 599, 0, 0), (255, 229, 23, 252, 127, 0), (255, 243, 9, 252, 128, 0), (724, 554, 57, 641, 478, 97), (724, 547, 64, 641, 480, 98)]);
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
/// LVM_SETVIEW. Compared after each step in the icon views: SB_VERT's
/// position after SB_TOP, SB_LINEDOWN and SB_TOP again; how far
/// LVM_GETORIGIN went with it; the origin's y where Windows' list is at
/// its items' top (version 5: everywhere), and its x but in version 6's
/// small icons.
#[test]
fn the_icons_bar_and_origin_go_together_over_changes_of_view_and_images_as_on_windows() {
    for (oracle, v6) in [(include_str!("../../testdata/lv1186-windows.txt"), false), (include_str!("../../testdata/lv1186v6-windows.txt"), true)] {
        let (ctx, mut program, _) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let bench = Bench { ctx: &ctx, v6 };
        let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
        let (mut lv, mut setview, mut name) = (0, false, "");
        let (mut steps, mut compared, mut placed, mut settled) = (0, 0, 0, 0);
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
            // Where the list is with its bar at the top: at its items'
            // top, 2 above in version 6's small icons. (Windows' is
            // elsewhere after some steps, 283 or 592 down with the bar
            // at 0: not OTW's, #1214.)
            if top.1 == if small6 { -2 } else { 0 } {
                assert_eq!(ours_top.1, top.1, "{what}");
                placed += 1;
                // (And after the step, before anything scrolls: Windows'
                // small icons a view was changed to are at 0 with the bar
                // at 2 until then, #1214.)
                if after == top {
                    assert_eq!((ours_after.1, ours_after.2), (after.1, after.2), "{what}");
                    settled += 1;
                }
            }
            // Across: 0, but in version 6's small icons, where Windows'
            // is -2 until the list has small images and is arranged
            // (OTW's: 0, #1213).
            if small6 {
                assert!(matches!(top.0, 0 | -2) && (after.0, at.0, back.0) == (top.0, top.0, top.0), "{what}");
            } else {
                assert_eq!([ours_after.0, ours_top.0, ours_at.0, ours_back.0], [after.0, top.0, at.0, back.0], "{what}");
            }
            compared += 1;
        }
        // (Steps, those in an icon view, those with Windows' list at its
        // items' top, and those of them there before anything scrolled.)
        assert_eq!((steps, compared, placed, settled), if v6 { (218, 179, 159, 128) } else { (109, 97, 97, 97) }, "version 6 {v6}");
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
