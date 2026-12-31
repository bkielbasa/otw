//! A dialog's tab-page texture (`EnableThemeDialogTexture`, #2219) against
//! Windows Server 2025's answers: `testdata/tex2219-windows.txt` (comctl32
//! 6) and `tex2219v5-windows.txt` (no manifest), printed by
//! `scripts/windows-oracle/tex2219.c` (run 51825651471). Notepad++'s Find
//! dialog asks for the texture (its tab control covers the client area,
//! its labels and check boxes over it); OTW answered S_OK and did nothing,
//! so the labels and check boxes sat in grey rectangles on the white page.
//!
//! Windows' texture is the theme's tab body (f9f9f9 there, the colour of
//! its tab pane); OTW's is its own look's. Windows' COLOR_BTNFACE is
//! f0f0f0, COLOR_WINDOW ffffff; OTW's are its own.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::*;
use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::uxtheme::look::{look, Class};

const V6: &str = include_str!("../testdata/tex2219-windows.txt");
const V5: &str = include_str!("../testdata/tex2219v5-windows.txt");

const DIALOG: u32 = 0x30;
const STATIC: u32 = 0x31;
const CHECK: u32 = 0x32;
const GROUP: u32 = 0x33;
const EDIT: u32 = 0x35;
/// A popup that is none of the dialog's (the probe's "plain" window and
/// its "not-a-child").
const POPUP: u32 = 0x40;

const WM_CTLCOLORMSGBOX: u32 = 0x0132;
const WM_PRINTCLIENT: u32 = 0x0318;

/// The probe's dialog: its client area at 23, 47 on the screen, its
/// controls where Windows placed them (`place` lines), the popup at 300,
/// 300; the program comctl32 6 (`v6`) or not.
fn dialog(v6: bool) -> ApiContext {
    let ctx = with_controls();
    ctx.shared.borrow_mut().uxtheme.themed = v6;
    let window = |hwnd, parent, class: &str, style, title: &str, (x, y, w, h): (i32, i32, i32, i32), wndproc| crate::win32::GuestWindow {
        hwnd,
        parent,
        class: class.into(),
        style,
        title: title.into(),
        x,
        y,
        width: w,
        height: h,
        visible: true,
        wndproc,
        nc_override: Some((0, 0, 0, 0)),
        ..Default::default()
    };
    let mut shared = ctx.shared.borrow_mut();
    let windows = &mut shared.gui.windows;
    windows.push(crate::win32::GuestWindow { dlg_proc: PROGRAM_PROC, ..window(DIALOG, 0, "#32770", 0x1000_0000, "tex2219", (23, 47, 366, 216), DEF_DLG_PROC) });
    windows.push(window(STATIC, DIALOG, "Static", WS_CHILD, "Find what:", (11, 33, 180, 16), STATIC_PROC));
    windows.push(window(CHECK, DIALOG, "Button", WS_CHILD | 3, "Match case", (11, 55, 180, 16), BUTTON_PROC));
    windows.push(window(GROUP, DIALOG, "Button", WS_CHILD | 7, "Group", (11, 78, 225, 81), BUTTON_PROC));
    windows.push(window(EDIT, DIALOG, "Edit", WS_CHILD | 0x0080_0000, "edit", (255, 65, 90, 20), EDIT_PROC));
    windows.push(window(POPUP, 0, "Static", 0x9000_0000, "o", (300, 300, 30, 30), STATIC_PROC));
    drop(shared);
    ctx
}

fn ux(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "UxTheme.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
}

fn gdi_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    gdi::dispatch(ctx, memory, &ImportName::ByName(name.into()), args).unwrap_or_else(|| panic!("{name} not handled")).value
}

/// The probe's names of the flags.
fn flags_named(name: &str) -> u32 {
    match name {
        "DISABLE" => 1,
        "ENABLE" => 2,
        "USETABTEXTURE" => 4,
        "ENABLETAB" => 6,
        "0" => 0,
        "USEAEROWIZARDTABTEXTURE" => 8,
        "ENABLEAEROWIZARDTAB" => 10,
        "DISABLE|ENABLE" => 3,
        "DISABLE|ENABLETAB" => 7,
        other => panic!("flags {other}"),
    }
}

/// The value after `key=` in a line.
fn field<'a>(line: &'a str, key: &str) -> &'a str {
    let start = line.find(&format!("{key}=")).unwrap_or_else(|| panic!("{key} in {line}")) + key.len() + 1;
    line[start..].split_whitespace().next().unwrap()
}

/// A part's lines (after `== part` up to the next part).
fn part<'a>(oracle: &'a str, name: &str) -> Vec<&'a str> {
    oracle.lines().skip_while(|l| *l != format!("== {name}")).skip(1).take_while(|l| !l.starts_with("== ") && !l.starts_with("exit=")).collect()
}

/// OTW's texture: its look's tab body.
fn texture() -> u32 {
    look(Class::Tab, 10, 1).and_then(|l| l.fill).unwrap()
}

fn sys_brush(index: u32) -> u32 {
    gdi::SYSBRUSH_BASE + index * 4
}

/// A brush as the probe names it: `sysbrush(N)` that system brush, `other`
/// none of them (the texture's).
fn check_brush(ctx: &ApiContext, brush: u32, windows: &str, what: &str) {
    if let Some(index) = windows.strip_prefix("sysbrush(").and_then(|s| s.strip_suffix(')')) {
        assert_eq!(brush, sys_brush(index.parse().unwrap()), "{what}");
    } else {
        assert_eq!(windows, "other", "{what}");
        assert!(!(gdi::SYSBRUSH_BASE..gdi::SYSBRUSH_BASE + 31 * 4).contains(&brush), "{what}: not a system brush");
        let shared = ctx.shared.borrow();
        assert!(matches!(shared.gdi.objects.get(&brush), Some(gdi::GdiObject::Brush(gdi::Brush::Solid(c))) if *c == gfx::rgb_to_colorref(texture())), "{what}: the texture's brush");
    }
}

#[test]
fn enable_and_is_theme_dialog_texture_enabled_answer_as_on_windows() {
    for (oracle, v6) in [(V6, true), (V5, false)] {
        let ctx = dialog(v6);
        let mut memory = Program::default();
        for line in part(oracle, "answers") {
            let words: Vec<&str> = line.split_whitespace().collect();
            let hwnd = match words[0] {
                "dialog" => DIALOG,
                "plain" => POPUP,
                "static" => STATIC,
                "null" => 0,
                "bogus" => 0x1234,
                _ => continue,
            };
            if words[1] == "initial" {
                assert_eq!(ux(&ctx, &mut memory, "IsThemeDialogTextureEnabled", &[hwnd]), field(line, "enabled").parse::<u32>().unwrap(), "v6 {v6}: {line}");
                continue;
            }
            let hr = ux(&ctx, &mut memory, "EnableThemeDialogTexture", &[hwnd, flags_named(words[1])]);
            assert_eq!(hr, u32::from_str_radix(field(line, "hr"), 16).unwrap(), "v6 {v6}: {line}");
            if line.contains("enabled=") {
                assert_eq!(ux(&ctx, &mut memory, "IsThemeDialogTextureEnabled", &[hwnd]), field(line, "enabled").parse::<u32>().unwrap(), "v6 {v6}: {line}");
            }
        }
    }
}

/// The colour WM_ERASEBKGND leaves in a 16 x 16 bitmap that starts black,
/// and the bitmap's DC.
fn erased(ctx: &ApiContext, memory: &mut Program, message: u32) -> (u32, u32, u32) {
    let target = ctx.shared.borrow_mut().gdi.insert(gdi::GdiObject::Bitmap(gdi::Bitmap { surface: gfx::Surface::new(16, 16, 24), dib: None }));
    let hdc = gdi_call(ctx, memory, "CreateCompatibleDC", &[0]);
    gdi_call(ctx, memory, "SelectObject", &[hdc, target]);
    let lparam = if message == WM_PRINTCLIENT { 0x0C } else { 0 };
    let answer = def_dlg_proc(ctx, memory, DIALOG, message, hdc, lparam);
    let colour = ctx.shared.borrow().gdi.bitmap_surface(target).unwrap().get(8, 8).unwrap();
    (answer, colour, hdc)
}

#[test]
fn each_flag_value_draws_the_texture_or_not_as_on_windows() {
    // (Windows' f0f0f0 is no texture; f9f9f9 its tab body, ffffff its
    // Aero wizard's body: OTW's look has the one colour for both.)
    for (oracle, v6) in [(V6, true), (V5, false)] {
        for line in part(oracle, "flags") {
            let ctx = dialog(v6);
            let mut memory = Program::default();
            let name = line.split_whitespace().nth(1).unwrap();
            if name != "never" {
                ux(&ctx, &mut memory, "EnableThemeDialogTexture", &[DIALOG, u32::from_str_radix(name, 16).unwrap()]);
            }
            assert_eq!(ux(&ctx, &mut memory, "IsThemeDialogTextureEnabled", &[DIALOG]), field(line, "enabled").parse::<u32>().unwrap(), "v6 {v6}: {line}");
            // Asked before any erase: the system brush, the DC opaque still.
            let hdc = gdi_call(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
            gdi_call(&ctx, &mut memory, "SetBkMode", &[hdc, 2]);
            let brush = def_dlg_proc(&ctx, &mut memory, DIALOG, WM_CTLCOLORSTATIC, hdc, STATIC);
            check_brush(&ctx, brush, field(line, "static"), line);
            assert_eq!(gdi_call(&ctx, &mut memory, "GetBkMode", &[hdc]), field(line, "mode").parse::<u32>().unwrap(), "v6 {v6}: {line}");
            let (_, colour, _) = erased(&ctx, &mut memory, WM_ERASEBKGND);
            let expected = if field(line, "erase") == "f0f0f0" { gdi::sys_color(15) } else { texture() };
            assert_eq!(colour, expected, "v6 {v6}: {line}");
        }
    }
}

#[test]
fn wm_ctlcolor_answers_and_dc_are_windows_with_the_texture_off_and_on() {
    // The probe asked each message with a DC set to OPAQUE, background
    // 030201, text 060504 and brush origin 7,9; a value Windows left is
    // one of those, any other is the system colour it set.
    for (oracle, v6) in [(V6, true), (V5, false)] {
        let ctx = dialog(v6);
        let mut memory = Program::default();
        for line in part(oracle, "ctlcolor") {
            let words: Vec<&str> = line.split_whitespace().collect();
            if words[0] == "texture" {
                ux(&ctx, &mut memory, "EnableThemeDialogTexture", &[DIALOG, flags_named(words[1])]);
                continue;
            }
            let (message, control, colours) = match words[0] {
                "WM_CTLCOLORDLG" => (WM_CTLCOLORDLG, DIALOG, (18, 15)),
                "WM_CTLCOLORSTATIC" => (WM_CTLCOLORSTATIC, STATIC, (18, 15)),
                "WM_CTLCOLORSTATIC(group)" => (WM_CTLCOLORSTATIC, GROUP, (18, 15)),
                "WM_CTLCOLORBTN" => (WM_CTLCOLORBTN, CHECK, (18, 15)),
                "WM_CTLCOLOREDIT" => (WM_CTLCOLOREDIT, EDIT, (8, 5)),
                "WM_CTLCOLORLISTBOX" => (WM_CTLCOLORLISTBOX, EDIT, (8, 5)),
                "WM_CTLCOLORMSGBOX" => (WM_CTLCOLORMSGBOX, DIALOG, (18, 15)),
                // (#2245: a pattern brush, the text colour COLOR_3DFACE
                // and the background colour COLOR_3DHILIGHT; the texture
                // changes nothing.)
                "WM_CTLCOLORSCROLLBAR" => (user::WM_CTLCOLORSCROLLBAR, EDIT, (15, 20)),
                _ => continue,
            };
            let hdc = gdi_call(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
            gdi_call(&ctx, &mut memory, "SetBkMode", &[hdc, 2]);
            gdi_call(&ctx, &mut memory, "SetBkColor", &[hdc, 0x03_0201]);
            gdi_call(&ctx, &mut memory, "SetTextColor", &[hdc, 0x06_0504]);
            gdi_call(&ctx, &mut memory, "SetBrushOrgEx", &[hdc, 7, 9, 0]);
            let brush = def_dlg_proc(&ctx, &mut memory, DIALOG, message, hdc, control);
            if message == user::WM_CTLCOLORSCROLLBAR {
                assert_eq!((field(line, "brush"), field(line, "style")), ("other", "3"), "{line}");
                assert!(matches!(ctx.shared.borrow().gdi.objects.get(&brush), Some(gdi::GdiObject::Brush(gdi::Brush::Pattern(_)))), "v6 {v6}: {line}");
            } else {
                check_brush(&ctx, brush, field(line, "brush"), line);
            }
            let attrs = ctx.shared.borrow().gdi.dcs[&hdc].attrs.clone();
            assert_eq!(attrs.bk_mode, field(line, "mode").parse::<u32>().unwrap(), "v6 {v6}: {line}");
            let colour = |windows: &str, left: u32, index: u32| if u32::from_str_radix(windows, 16).unwrap() == left { left } else { gfx::rgb_to_colorref(gdi::sys_color(index)) };
            assert_eq!(attrs.bk_color, colour(field(line, "bk"), 0x03_0201, colours.1), "v6 {v6}: {line}");
            assert_eq!(attrs.text_color, colour(field(line, "text"), 0x06_0504, colours.0), "v6 {v6}: {line}");
            let org: Vec<i32> = field(line, "org").split(',').map(|n| n.parse().unwrap()).collect();
            assert_eq!(attrs.brush_org, (org[0], org[1]), "v6 {v6}: {line}");
        }
        // Every control is answered the one brush; a window that is none
        // of the dialog's children and none at all line the brush up with
        // the dialog all the same (the screen's corner for NULL).
        let hdc = gdi_call(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        let a = def_dlg_proc(&ctx, &mut memory, DIALOG, WM_CTLCOLORSTATIC, hdc, STATIC);
        assert_eq!(def_dlg_proc(&ctx, &mut memory, DIALOG, WM_CTLCOLORSTATIC, hdc, CHECK), a);
        assert_eq!(def_dlg_proc(&ctx, &mut memory, DIALOG, WM_CTLCOLORBTN, hdc, CHECK), a);
        assert_eq!(def_dlg_proc(&ctx, &mut memory, DIALOG, WM_CTLCOLORDLG, hdc, DIALOG), a);
        let lines = part(oracle, "ctlcolor");
        for (name, control) in [("not-a-child", POPUP), ("null-control", 0)] {
            let line = lines.iter().rev().find(|l| l.starts_with(name)).unwrap();
            gdi_call(&ctx, &mut memory, "SetBrushOrgEx", &[hdc, 7, 9, 0]);
            assert_eq!(def_dlg_proc(&ctx, &mut memory, DIALOG, WM_CTLCOLORSTATIC, hdc, control), a, "{line}");
            let org: Vec<i32> = field(line, "org").split(',').map(|n| n.parse().unwrap()).collect();
            assert_eq!(ctx.shared.borrow().gdi.dcs[&hdc].attrs.brush_org, (org[0], org[1]), "v6 {v6}: {line}");
        }
    }
}

#[test]
fn erase_and_print_client_fill_the_texture_as_on_windows() {
    for (oracle, v6) in [(V6, true), (V5, false)] {
        let ctx = dialog(v6);
        let mut memory = Program::default();
        for line in part(oracle, "erase") {
            let words: Vec<&str> = line.split_whitespace().collect();
            ux(&ctx, &mut memory, "EnableThemeDialogTexture", &[DIALOG, flags_named(words[1])]);
            let message = if words[0] == "erase" { WM_ERASEBKGND } else { WM_PRINTCLIENT };
            let (answer, colour, _) = erased(&ctx, &mut memory, message);
            assert_eq!(answer, field(line, "ret").parse::<u32>().unwrap(), "v6 {v6}: {line}");
            let expected = match field(line, "c(mid)") {
                "f0f0f0" => gdi::sys_color(15),
                "ff00ff" => 0, // left as it was (black here)
                _ => texture(),
            };
            assert_eq!(colour, expected, "v6 {v6}: {line}");
        }
    }
}

#[test]
fn wm_ctlcolorstatic_answers_the_texture_once_wm_ctlcolordlg_made_it() {
    // The lazy round: a dialog never shown, with ETDT_ENABLETAB.
    let static_answer = |ctx: &ApiContext, memory: &mut Program| {
        let hdc = gdi_call(ctx, memory, "CreateCompatibleDC", &[0]);
        def_dlg_proc(ctx, memory, DIALOG, WM_CTLCOLORSTATIC, hdc, STATIC)
    };
    for line in part(V6, "lazy") {
        let step = line.split_whitespace().nth(1).unwrap();
        let windows = line.rsplit('=').next().unwrap();
        let ctx = dialog(true);
        let mut memory = Program::default();
        let enable = |memory: &mut Program, flags| ux(&ctx, memory, "EnableThemeDialogTexture", &[DIALOG, flags]);
        let answer = match step {
            "a-fresh" => {
                enable(&mut memory, 6);
                static_answer(&ctx, &mut memory)
            }
            "a-after-erase" | "a-disabled" | "a-enabled-again" => {
                enable(&mut memory, 6);
                erased(&ctx, &mut memory, WM_ERASEBKGND);
                if step != "a-after-erase" {
                    enable(&mut memory, 1);
                }
                if step == "a-enabled-again" {
                    enable(&mut memory, 6);
                }
                static_answer(&ctx, &mut memory)
            }
            "b-after-printclient" => {
                enable(&mut memory, 6);
                erased(&ctx, &mut memory, WM_PRINTCLIENT);
                static_answer(&ctx, &mut memory)
            }
            "d-ctlcolordlg" => {
                enable(&mut memory, 6);
                let hdc = gdi_call(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
                def_dlg_proc(&ctx, &mut memory, DIALOG, WM_CTLCOLORDLG, hdc, DIALOG)
            }
            "d-after-ctlcolordlg" => {
                enable(&mut memory, 6);
                let hdc = gdi_call(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
                def_dlg_proc(&ctx, &mut memory, DIALOG, WM_CTLCOLORDLG, hdc, DIALOG);
                static_answer(&ctx, &mut memory)
            }
            "e-erased-before-enable" => {
                erased(&ctx, &mut memory, WM_ERASEBKGND);
                enable(&mut memory, 6);
                static_answer(&ctx, &mut memory)
            }
            // (A resize and a show: OTW's show erases later, in its paint.)
            _ => continue,
        };
        check_brush(&ctx, answer, windows, line);
    }
}

/// The colour of the dialog's client point x, y on its surface once it
/// and its static, check box and group box have painted, with the
/// texture (ETDT_ENABLETAB) or with none (ETDT_DISABLE).
fn painted(v6: bool, flags: u32) -> impl Fn(i32, i32) -> u32 {
    let ctx = dialog(v6);
    let mut memory = Program::default();
    ux(&ctx, &mut memory, "EnableThemeDialogTexture", &[DIALOG, flags]);
    user::ensure_surface(&mut ctx.shared.borrow_mut(), DIALOG);
    let hdc = crate::win32::dispatch_with_memory(&ctx, &mut memory, "USER32.dll", &ImportName::ByName("GetDC".into()), &[DIALOG], 0).unwrap().value;
    assert_eq!(def_dlg_proc(&ctx, &mut memory, DIALOG, WM_ERASEBKGND, hdc, 0), 1);
    for control in [STATIC, CHECK, GROUP] {
        user::invalidate(&mut ctx.shared.borrow_mut().gui, control, None, true, false);
        if control == STATIC {
            static_proc(&ctx, &mut memory, control, WM_PAINT, 0, 0);
        } else {
            button_proc(&ctx, &mut memory, control, WM_PAINT, 0, 0);
        }
    }
    let surface = ctx.shared.borrow().gdi.surfaces[&DIALOG].clone();
    move |x, y| surface.get(x, y).unwrap()
}

#[test]
fn a_dialogs_static_check_box_and_group_box_paint_on_its_texture() {
    // Notepad++'s Find dialog: Windows paints every point beside the
    // labels the texture with ETDT_ENABLETAB, COLOR_BTNFACE with
    // ETDT_DISABLE (the "pixels no-tab" lines; the probe's points by the
    // "place" lines).
    for (oracle, v6) in [(V6, true), (V5, false)] {
        for (flags, tag) in [(1, "pixels no-tab DISABLE"), (6, "pixels no-tab ENABLETAB")] {
            let at = painted(v6, flags);
            let lines: Vec<&str> = oracle.lines().skip_while(|l| *l != tag).skip(1).take_while(|l| l.starts_with("  ")).collect();
            for name in ["static right", "static top-right", "check right", "group inside", "group label-right", "free bottom-right", "free top-left", "free mid"] {
                let line = lines.iter().find(|l| l.trim_start().starts_with(name)).unwrap_or_else(|| panic!("{tag}: {name}"));
                let point = &line[line.find('(').unwrap() + 1..line.find(')').unwrap()];
                let xy: Vec<i32> = point.split(',').map(|n| n.parse().unwrap()).collect();
                let expected = match field(line, "screen") {
                    "f0f0f0" => gdi::sys_color(15),
                    _ => texture(),
                };
                assert_eq!(at(xy[0], xy[1]), expected, "v6 {v6}: {tag}: {line}");
            }
        }
    }
}

#[test]
fn check_boxes_radio_buttons_and_group_boxes_ask_wm_ctlcolorstatic() {
    // tex2219.c's sends: with comctl32 5 and 6 alike, a check box, a radio
    // button and a group box ask their dialog WM_CTLCOLORSTATIC, a push
    // button WM_CTLCOLORBTN (comctl32 6's ask WM_CTLCOLORDLG as well,
    // through DrawThemeParentBackground, which OTW's do not).
    for oracle in [V6, V5] {
        let lines = part(oracle, "sends");
        let asked = |name: &str| -> Vec<&str> {
            lines
                .iter()
                .skip_while(|l| **l != format!("paint {name} DISABLE"))
                .skip(1)
                .take_while(|l| l.starts_with("  "))
                .filter(|l| !l.ends_with("from id 0"))
                .map(|l| l.split_whitespace().nth(1).unwrap())
                .collect()
        };
        assert_eq!(asked("check"), ["WM_CTLCOLORSTATIC"]);
        assert_eq!(asked("radio"), ["WM_CTLCOLORSTATIC"]);
        assert_eq!(asked("group"), ["WM_CTLCOLORSTATIC"]);
        assert_eq!(asked("push"), ["WM_CTLCOLORBTN"]);
    }
    let ctx = dialog(true);
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x36, parent: DIALOG, class: "Button".into(), style: WS_CHILD | 9, title: "Radio".into(), width: 100, height: 16, visible: true, wndproc: BUTTON_PROC, ..Default::default() });
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x37, parent: DIALOG, class: "Button".into(), style: WS_CHILD, title: "Push".into(), width: 60, height: 20, visible: true, wndproc: BUTTON_PROC, ..Default::default() });
    let mut memory = Program::default();
    for (control, message) in [(CHECK, WM_CTLCOLORSTATIC), (0x36, WM_CTLCOLORSTATIC), (GROUP, WM_CTLCOLORSTATIC), (0x37, WM_CTLCOLORBTN)] {
        memory.sent.clear();
        user::invalidate(&mut ctx.shared.borrow_mut().gui, control, None, true, false);
        button_proc(&ctx, &mut memory, control, WM_PAINT, 0, 0);
        let asked: Vec<(u32, u32)> = memory.sent.iter().filter(|m| (0x0132..=0x0138).contains(&m.1) && m.3 != DIALOG).map(|m| (m.1, m.3)).collect();
        assert_eq!(asked, [(message, control)], "control {control:#x}");
    }
}
