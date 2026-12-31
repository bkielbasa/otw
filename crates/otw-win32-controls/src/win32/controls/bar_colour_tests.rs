//! Scroll bars' colours and DefWindowProc's WM_CTLCOLORSCROLLBAR (#2252,
//! #2245) against Windows Server 2025's answers:
//! `testdata/scroll2252-windows.txt`, printed by
//! `scripts/windows-oracle/scroll2252.c` (run 51857731710). 7-Zip File
//! Manager's list had a dark horizontal bar in its light window: every
//! bar OTW drew for a program was in the shell's (dark) colours.
//!
//! Windows' bars are its own style's (track f0f0f0, thumb 858585; dark
//! 171717 and 959595); OTW's are its own look's two palettes. What is
//! replayed is which bar is light and which dark.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::*;
use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::theme::{self, DARK, LIGHT};
use crate::win32::user::bar_colours;
use crate::win32::uxtheme;

const KEPT: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/scroll2252-windows.txt");

const TOP: u32 = 0x30;
const CHILD: u32 = 0x31;
const BAR: u32 = 0x32;
const PROGRAM: u32 = 0x40_9000;
const DEF_PROC: u32 = 0x7000_0300;
const BAR_PROC: u32 = 0x7000_0304;
const WS_POPUP_VISIBLE: u32 = 0x9000_0000;
const WS_CHILD_VISIBLE: u32 = 0x5000_0000;
const WS_HSCROLL: u32 = user::WS_HSCROLL;
const WS_VSCROLL: u32 = user::WS_VSCROLL;

/// A program whose window procedure answers WM_CTLCOLORSCROLLBAR with
/// `brush` (0: nothing of its own) and notes who asked.
#[derive(Default)]
struct Parent {
    memory: Sparse,
    brush: u32,
    asked: Vec<(u32, u32)>,
}

impl GuestMemory for Parent {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        assert_eq!(func, PROGRAM);
        if args[1] == user::WM_CTLCOLORSCROLLBAR {
            self.asked.push((args[0], args[3]));
            return Some(self.brush);
        }
        Some(0)
    }
}

/// A popup (its procedure DefWindowProc, or the program's) with a child
/// that has bars of its own (`style`) and a horizontal SCROLLBAR
/// control; the shell's look dark, as OTW starts.
fn windows(style: u32, parent_proc: u32) -> ApiContext {
    let ctx = ApiContext {
        procs: std::rc::Rc::new([(DEF_PROC, "DefWindowProcA"), (BAR_PROC, "OTW_ScrollBarProc")].into_iter().map(|(va, name)| (va, name.to_string())).collect()),
        ..ApiContext::default()
    };
    assert_eq!(theme::mode(), theme::Mode::Dark);
    let window = |hwnd, parent, class: &str, style, (x, y, w, h): (i32, i32, i32, i32), wndproc| crate::win32::GuestWindow {
        hwnd,
        parent,
        class: class.into(),
        style,
        x,
        y,
        width: w,
        height: h,
        visible: true,
        wndproc,
        scroll: [(0, 100, 0, 20); 2],
        ..Default::default()
    };
    {
        let mut shared = ctx.shared.borrow_mut();
        let windows = &mut shared.gui.windows;
        windows.push(window(TOP, 0, "Scroll2252Top", WS_POPUP_VISIBLE, (0, 0, 400, 300), parent_proc));
        windows.push(window(CHILD, TOP, "Scroll2252Plain", WS_CHILD_VISIBLE | style, (10, 10, 150, 90), DEF_PROC));
        windows.push(window(BAR, TOP, "ScrollBar", WS_CHILD_VISIBLE, (20, 120, 150, 17), BAR_PROC));
    }
    ctx
}

fn pixel(ctx: &ApiContext, x: i32, y: i32) -> u32 {
    ctx.shared.borrow().gdi.surfaces.get(&TOP).unwrap().get(x, y).unwrap()
}

/// The colours of a bar in `rect` (from `origin` in the popup): its
/// track's, just before its far arrow, and its thumb's middle.
fn sample(ctx: &ApiContext, origin: (i32, i32), rect: Rect, vertical: bool) -> (u32, u32) {
    let length = if vertical { rect.height() } else { rect.width() };
    let arrow = crate::win32::GuestWindow::default().metrics.scroll_arrow();
    let (start, size) = user::scroll_thumb(length, arrow, 0, 100, 0, 20).unwrap();
    let across = if vertical { rect.width() } else { rect.height() } / 2;
    let at = |along: i32| {
        if vertical {
            pixel(ctx, origin.0 + rect.left + across, origin.1 + rect.top + along)
        } else {
            pixel(ctx, origin.0 + rect.left + along, origin.1 + rect.top + across)
        }
    };
    (at(length - arrow - 2), at(start + size / 2))
}

/// The child's own bars painted: (track, thumb) of its horizontal and
/// its vertical one, and the box between the two.
fn own_bars(ctx: &ApiContext) -> (Option<(u32, u32)>, Option<(u32, u32)>, Option<u32>) {
    user::paint_nc(&mut ctx.shared.borrow_mut(), CHILD);
    let window = ctx.shared.borrow().gui.window(CHILD).unwrap().clone();
    let (vertical, horizontal, corner) = user::rtl::scroll_bar_rects(&window, window.style);
    let origin = (window.x, window.y);
    (
        horizontal.map(|rect| sample(ctx, origin, rect, false)),
        vertical.map(|rect| sample(ctx, origin, rect, true)),
        corner.map(|rect| pixel(ctx, origin.0 + rect.left + 2, origin.1 + rect.top + 2)),
    )
}

/// The SCROLLBAR control painted: its (track, thumb).
fn control_bar(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> (u32, u32) {
    user::invalidate(&mut ctx.shared.borrow_mut().gui, BAR, None, true, false);
    send(ctx, memory, BAR, WM_PAINT, 0, 0);
    sample(ctx, (20, 120), Rect::new(0, 0, 150, 17), false)
}

fn colours(look: &theme::Palette) -> (u32, u32) {
    (look.scroll_track, look.scroll_thumb)
}

/// The value after `key=` in a line.
fn field<'a>(line: &'a str, key: &str) -> &'a str {
    let start = line.find(&format!("{key}=")).unwrap_or_else(|| panic!("{key} in {line}")) + key.len() + 1;
    line[start..].split_whitespace().next().unwrap()
}

#[test]
fn a_light_programs_own_bars_are_light_whichever_it_has() {
    // 7-Zip's list: only a horizontal bar. Then only a vertical one, and
    // both with the box between them.
    for style in [WS_HSCROLL, WS_VSCROLL, WS_HSCROLL | WS_VSCROLL] {
        let ctx = windows(style, DEF_PROC);
        let (horizontal, vertical, corner) = own_bars(&ctx);
        assert_eq!(horizontal.is_some(), style & WS_HSCROLL != 0);
        assert_eq!(vertical.is_some(), style & WS_VSCROLL != 0);
        assert_eq!(corner.is_some(), style == WS_HSCROLL | WS_VSCROLL);
        for bar in [horizontal, vertical].into_iter().flatten() {
            assert_eq!(bar, colours(&LIGHT), "style {style:#x}");
            assert_ne!(bar, colours(theme::palette()), "not the shell's dark ones");
        }
        assert!(corner.is_none_or(|c| c == LIGHT.scroll_track));
    }
}

#[test]
fn a_window_that_asked_for_dark_bars_keeps_them() {
    let mut memory = Parent::default();
    for style in [WS_HSCROLL, WS_VSCROLL, WS_HSCROLL | WS_VSCROLL] {
        let ctx = windows(style, DEF_PROC);
        // SetWindowTheme(hwnd, L"DarkMode_Explorer", NULL): the bars are
        // drawn again, dark.
        ctx.shared.borrow_mut().gui.window_mut(CHILD).unwrap().nc_dirty = false;
        assert_eq!(uxtheme::set_window_theme(&ctx, &mut memory, CHILD, Some("DarkMode_Explorer".into()), None), 0);
        assert!(ctx.shared.borrow().gui.window(CHILD).unwrap().nc_dirty);
        let (horizontal, vertical, corner) = own_bars(&ctx);
        for bar in [horizontal, vertical].into_iter().flatten() {
            assert_eq!(bar, colours(&DARK), "style {style:#x}");
        }
        assert!(corner.is_none_or(|c| c == DARK.scroll_track));
        // The other windows stay light, and so is this one once the name
        // is taken back.
        assert!(!bar_colours::dark(&ctx.shared.borrow(), TOP) && !bar_colours::dark(&ctx.shared.borrow(), BAR));
        assert_eq!(uxtheme::set_window_theme(&ctx, &mut memory, CHILD, None, None), 0);
        let (horizontal, vertical, _) = own_bars(&ctx);
        for bar in [horizontal, vertical].into_iter().flatten() {
            assert_eq!(bar, colours(&LIGHT), "style {style:#x}");
        }
    }
    // OTW's own dark window (the console's) names itself so.
    assert!(theme::bars(true) == &DARK && uxtheme::Theme::variant(bar_colours::DARK_BARS, uxtheme::look::Class::ScrollBar).is_some());
}

/// The probe's windows by name: what each did before it was shown.
fn named(ctx: &ApiContext, hwnd: u32, name: &str) {
    let state = &mut ctx.shared.borrow_mut().uxtheme;
    state.window_names.remove(&hwnd);
    state.dark_windows.remove(&hwnd);
    let name = name.trim_start_matches("red ");
    if name.ends_with("DarkMode_Explorer") {
        state.window_names.insert(hwnd, (Some("DarkMode_Explorer".into()), None));
    } else if name == "allowed+Explorer" {
        state.dark_windows.insert(hwnd);
        state.window_names.insert(hwnd, (Some("Explorer".into()), None));
    } else if name == "allowed" {
        state.dark_windows.insert(hwnd);
    } else if name.ends_with("Explorer") {
        state.window_names.insert(hwnd, (Some("Explorer".into()), None));
    }
    // (plain, only-*, listview-*, listbox, edit, treeview, top-level and
    // top-level-dwm20, whose DwmSetWindowAttribute is the title bar's:
    // nothing.)
}

#[test]
fn which_bars_are_dark_is_as_on_windows() {
    let ctx = windows(WS_HSCROLL | WS_VSCROLL, DEF_PROC);
    let mut memory = Parent::default();
    let mut replayed = (0, 0);
    let mut lines = KEPT.lines().peekable();
    while let Some(line) = lines.next() {
        if let Some(round) = line.strip_prefix("== pixels ") {
            // The runner's user has the light look (ShouldAppsUseDarkMode
            // 0): as a program that forces light here, where the shell
            // is dark; the second round forced dark.
            let dark = field(round, "(ShouldAppsUseDarkMode") == "1)";
            ctx.shared.borrow_mut().uxtheme.app_mode = if dark { uxtheme::APP_MODE_FORCE_DARK } else { uxtheme::APP_MODE_FORCE_LIGHT };
            continue;
        }
        let Some(bar) = line.strip_prefix("bar ") else { continue };
        let (name, rest) = bar.split_once(": ").unwrap();
        if !rest.starts_with("state=") || name.starts_with("red ") {
            continue;
        }
        let (name, which) = name.rsplit_once(' ').unwrap();
        let track = loop {
            let next = lines.next().unwrap_or_else(|| panic!("no track line after {line}"));
            if let Some(track) = next.strip_prefix("  screen track ") {
                break track;
            }
        };
        // Windows' track: f0f0f0 under a white line, or 171717.
        let windows_dark = match track.split_whitespace().nth(1).unwrap() {
            "f0f0f0" => false,
            "171717" => true,
            other => panic!("{line}: track {other}"),
        };
        let control = name.starts_with("scrollbar-control");
        let hwnd = if control { BAR } else { CHILD };
        named(&ctx, hwnd, name);
        assert_eq!(bar_colours::dark(&ctx.shared.borrow(), hwnd), windows_dark, "{line}");
        let look = if windows_dark { &DARK } else { &LIGHT };
        let drawn = if control {
            control_bar(&ctx, &mut memory)
        } else {
            let (horizontal, vertical, _) = own_bars(&ctx);
            if which == "vertical" { vertical } else { horizontal }.unwrap()
        };
        assert_eq!(drawn, colours(look), "{line}");
        if windows_dark {
            replayed.1 += 1;
        } else {
            replayed.0 += 1;
        }
    }
    assert_eq!(replayed, (25, 7), "light and dark bars replayed");
    // The box between two bars goes with them.
    assert!(KEPT.contains("bar plain sizebox: screen f0f0f0") && KEPT.contains("bar DarkMode_Explorer sizebox: screen 383838") && KEPT.contains("bar allowed+Explorer sizebox: screen 383838"));
}

#[test]
fn a_scroll_bar_control_asks_its_parent_and_a_windows_own_bars_nobody() {
    // (Windows: only the three SCROLLBAR controls asked, ids 8 to 10.)
    assert!(KEPT.contains("\nWM_CTLCOLORSCROLLBAR sent by: id8=5 id9=5 id10=5\n"));
    let ctx = windows(WS_HSCROLL | WS_VSCROLL, PROGRAM);
    let mut memory = Parent::default();
    // A parent with no brush of its own (DefWindowProc's answer, or
    // none): the control's own track.
    for brush in [0, user::def_window_proc(&ctx, &mut memory, TOP, user::WM_CTLCOLORSCROLLBAR, 0, BAR)] {
        memory.brush = brush;
        memory.asked.clear();
        assert_eq!(control_bar(&ctx, &mut memory), colours(&LIGHT));
        assert_eq!(memory.asked, [(TOP, BAR)], "asked once, with its handle");
    }
    memory.asked.clear();
    own_bars(&ctx);
    user::update_window(&ctx, &mut memory, CHILD);
    assert_eq!(memory.asked, [], "the child's own bars asked nobody");
    // A red brush: the track beside the thumb is red, the thumb and the
    // arrows as they were ("bar red scrollbar-control horizontal").
    let red: Vec<&str> = KEPT.lines().skip_while(|l| *l != "bar red scrollbar-control horizontal: state=0 length=150 thick=17 button=17 thumb=17..40").skip(1).take(2).collect();
    assert!(red[0].starts_with("  screen thumb ffffff f0f0f0") && red[0].contains(" 858585 "), "{red:?}");
    assert!(red[1].strip_prefix("  screen track ").unwrap().split_whitespace().all(|c| c == "ff0000"), "{red:?}");
    memory.brush = gdi::dispatch(&ctx, &mut memory, &ImportName::ByName("CreateSolidBrush".into()), &[0x0000_00FF]).unwrap().value;
    assert_eq!(control_bar(&ctx, &mut memory), (0xFF_0000, LIGHT.scroll_thumb));
    let arrow = crate::win32::GuestWindow::default().metrics.scroll_arrow();
    assert_eq!(pixel(&ctx, 20 + 1, 120 + 1), LIGHT.scroll_track, "the left arrow's box");
    assert_eq!(pixel(&ctx, 20 + 150 - 2, 120 + 1), LIGHT.scroll_track, "the right arrow's box");
    assert_eq!(pixel(&ctx, 20 + 150 - arrow - 1, 120), 0xFF_0000, "the track's whole thickness, up to the arrow");
    assert_eq!(pixel(&ctx, 20 + 150 - arrow - 1, 120 + 16), 0xFF_0000);
    // (The window's own bars stay as they were: "bar red plain".)
    let (horizontal, _, _) = own_bars(&ctx);
    assert_eq!(horizontal.unwrap(), colours(&LIGHT));
}

/// What a round of the probe had set COLOR_3DFACE and COLOR_3DHILIGHT to
/// (SetSysColors): the DC's text and background colour come from them.
fn face_and_highlight(round: &str) -> (&'static str, &'static str) {
    match round {
        "default" | "scrollbar=112233" | "window=445566" | "restored" => ("f0f0f0", "ffffff"),
        "3dface=223344" => ("223344", "ffffff"),
        "3dhilight=334455" => ("f0f0f0", "334455"),
        "all-four" => ("223344", "334455"),
        "classic-c0c0c0" | "classic-window-eeeeee" => ("c0c0c0", "ffffff"),
        "classic-hilight-dddddd" => ("c0c0c0", "dddddd"),
        other => panic!("round {other}"),
    }
}

#[test]
fn def_window_proc_answers_wm_ctlcolorscrollbar_as_windows_32_and_64_bit() {
    let ctx = windows(0, DEF_PROC);
    let mut memory = Parent::default();
    let gdi_call = |memory: &mut Parent, name: &str, args: &[u32]| gdi::dispatch(&ctx, memory, &ImportName::ByName(name.into()), args).unwrap_or_else(|| panic!("{name} not handled")).value;
    let (face, highlight) = (gfx::rgb_to_colorref(gdi::sys_color(15)), gfx::rgb_to_colorref(gdi::sys_color(20)));
    assert_ne!(face, highlight);
    let (mut bits, mut replayed, mut brushes) = (0, [0, 0], Vec::new());
    for line in KEPT.lines() {
        if let Some(build) = line.strip_prefix("scroll2252 ") {
            bits = build.split('-').next().unwrap().parse().unwrap();
            continue;
        }
        let Some(asked) = line.strip_prefix("ctlcolor ") else { continue };
        let round = asked.split(" DefWindowProc").next().unwrap();
        let control = match field(line, "ctl") {
            "scrollbar" => BAR,
            "edit" => CHILD,
            "none" => 0,
            other => panic!("{other}"),
        };
        // The probe's DC: TRANSPARENT, background 030201, text 060504,
        // brush origin 7,9, an 8 x 2 bitmap.
        let hdc = gdi_call(&mut memory, "CreateCompatibleDC", &[0]);
        let bitmap = gdi_call(&mut memory, "CreateBitmap", &[8, 2, 1, 32, 0]);
        gdi_call(&mut memory, "SelectObject", &[hdc, bitmap]);
        gdi_call(&mut memory, "SetBkMode", &[hdc, 1]);
        gdi_call(&mut memory, "SetBkColor", &[hdc, 0x03_0201]);
        gdi_call(&mut memory, "SetTextColor", &[hdc, 0x06_0504]);
        gdi_call(&mut memory, "SetBrushOrgEx", &[hdc, 7, 9, 0]);
        // (DefWindowProcA and W are one here.)
        let brush = user::def_window_proc(&ctx, &mut memory, TOP, user::WM_CTLCOLORSCROLLBAR, hdc, control);
        brushes.push(brush);
        // Not a system brush: a pattern brush, whose LOGBRUSH says
        // BS_PATTERN and colour 0.
        assert_eq!(field(line, "brush"), "other", "{line}");
        assert!(!(gdi::SYSBRUSH_BASE..gdi::SYSBRUSH_BASE + 31 * 4).contains(&brush), "{line}");
        assert!(matches!(ctx.shared.borrow().gdi.objects.get(&brush), Some(gdi::GdiObject::Brush(gdi::Brush::Pattern(_)))), "{line}");
        let size = gdi_call(&mut memory, "GetObjectA", &[brush, 12, 0x50_0000]);
        // (A LOGBRUSH is 12 bytes in a 32-bit program, as this one; 16
        // in a 64-bit one.)
        assert_eq!(field(line, "getobject"), if bits == 32 { "12" } else { "16" }, "{line}");
        assert_eq!(size, 12, "{line}");
        assert_eq!(memory.memory.read_u32(0x50_0000).unwrap().to_string(), field(line, "style"), "{line}");
        assert_eq!(memory.memory.read_u32(0x50_0004), Some(u32::from_str_radix(field(line, "color"), 16).unwrap()), "{line}");
        // The DC: its mode and brush origin left, its text colour
        // COLOR_3DFACE, its background colour COLOR_3DHILIGHT.
        let attrs = ctx.shared.borrow().gdi.dcs[&hdc].attrs.clone();
        assert_eq!(attrs.bk_mode.to_string(), field(line, "mode"), "{line}");
        assert_eq!(format!("{},{}", attrs.brush_org.0, attrs.brush_org.1), field(line, "org"), "{line}");
        let (windows_face, windows_highlight) = face_and_highlight(round);
        assert_eq!((field(line, "text"), field(line, "bk")), (windows_face, windows_highlight), "{line}");
        assert_eq!((attrs.text_color, attrs.bk_color), (face, highlight), "{line}");
        // What the brush fills in that DC from the origin 0,0: the
        // checkerboard of the two, the text colour first.
        gdi_call(&mut memory, "SetBrushOrgEx", &[hdc, 0, 0, 0]);
        for (i, edge) in [0, 0, 8, 2].into_iter().enumerate() {
            memory.memory.write_u32(0x50_0100 + i as u32 * 4, edge).unwrap();
        }
        crate::win32::dispatch_with_memory(&ctx, &mut memory, "USER32.dll", &ImportName::ByName("FillRect".into()), &[hdc, 0x50_0100, brush], 0).unwrap();
        for y in 0..2 {
            for (x, windows) in field(line, &format!("row{y}")).split(',').enumerate() {
                let expected = if windows == windows_face {
                    face
                } else {
                    assert_eq!(windows, windows_highlight, "{line}");
                    highlight
                };
                assert_eq!(gdi_call(&mut memory, "GetPixel", &[hdc, x as u32, y]), expected, "{x},{y}: {line}");
            }
        }
        gdi_call(&mut memory, "DeleteDC", &[hdc]);
        gdi_call(&mut memory, "DeleteObject", &[bitmap]);
        replayed[usize::from(bits == 64)] += 1;
    }
    assert_eq!(replayed, [5, 14], "32-bit and 64-bit lines");
    // One brush, the process's.
    assert!(brushes.iter().all(|b| *b == brushes[0]));
}

#[test]
fn the_scroll_bars_system_colour_is_windows_light_one() {
    let mut replayed = 0;
    for line in KEPT.lines() {
        let Some(colour) = line.strip_prefix("syscolor ") else { continue };
        let (index, value) = colour.split_once(' ').unwrap();
        assert_eq!(gdi::sys_color(index.parse().unwrap()), u32::from_str_radix(value, 16).unwrap(), "{line}");
        replayed += 1;
    }
    assert_eq!(replayed, 4);
}
