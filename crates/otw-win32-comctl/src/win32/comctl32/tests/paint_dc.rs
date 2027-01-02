//! WM_PAINT with a DC in wParam to every built-in control (#1925).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::gfx::{Rect, Region};
use crate::win32::user::PaintDc;

/// The built-in controls' procedures, at addresses of their own.
const CONTROL_PROCS: [&str; 20] = [
    "OTW_ButtonProc",
    "OTW_StaticProc",
    "OTW_ListBoxProc",
    "OTW_ComboBoxProc",
    "OTW_ScrollBarProc",
    "OTW_TabProc",
    "OTW_ToolbarProc",
    "OTW_StatusProc",
    "OTW_RebarProc",
    "OTW_PagerProc",
    "OTW_ProgressProc",
    "OTW_TrackbarProc",
    "OTW_SysLinkProc",
    "OTW_ComboBoxExProc",
    "OTW_RichEditProc",
    "OTW_TooltipProc",
    "OTW_TooltipSubclassProc",
    "OTW_MenuProc",
    "OTW_MDIClientProc",
    "OTW_ColorPanelProc",
];

/// A program's window (`PARENT`, 400 x 300) of a context that knows
/// every built-in control's procedure.
fn program(ptr_size: u32) -> (ApiContext, Program) {
    let names = PROCS.iter().map(|&(va, name)| (va, name.to_string())).chain(CONTROL_PROCS.iter().enumerate().map(|(n, name)| (0x7000_0400 + 4 * n as u32, name.to_string())));
    let names: Vec<(u32, String)> = names.collect();
    let ctx = ApiContext {
        builtin: std::rc::Rc::new(names.iter().map(|(va, name)| (name.clone(), *va)).collect()),
        procs: std::rc::Rc::new(names.iter().cloned().collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().x64 = ptr_size == 8;
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: PARENT, wndproc: PARENT_PROC, width: 400, height: 300, visible: true, class: "Program".into(), ..Default::default() });
    ctx.shared.borrow_mut().gui.active_hwnd = PARENT;
    (ctx, Program::new(ptr_size))
}

const RED: u32 = 0xFF_0000;
const MAGENTA: u32 = 0xFF_00FF;

/// What one control did with WM_PAINT(DC): the DC's pixels that are no
/// longer red, whether its update region was kept, its pixels on the
/// screen that are no longer magenta, and whether the DC's picture is
/// WM_PRINTCLIENT's.
#[derive(Debug, PartialEq, Eq)]
struct Painted {
    ink: usize,
    update_kept: bool,
    validated: bool,
    screen: usize,
    as_printed: bool,
}

fn paint(ctx: &ApiContext, program: &mut Program, hwnd: u32) -> Painted {
    let gdi = |program: &mut Program, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(ctx, program, "GDI32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).unwrap().value;
    let (width, height) = user::client_size(ctx.shared.borrow().gui.window(hwnd).unwrap());
    let red_dc = |program: &mut Program| {
        let dc = gdi(program, "CreateCompatibleDC", &[0]);
        let bitmap = gdi(program, "CreateBitmap", &[width as u32, height as u32, 1, 32, 0]);
        gdi(program, "SelectObject", &[dc, bitmap]);
        let red = gdi(program, "CreateSolidBrush", &[0x0000FF]);
        gdi(program, "SelectObject", &[dc, red]);
        gdi(program, "PatBlt", &[dc, 0, 0, width as u32, height as u32, 0x00F0_0021]);
        (dc, bitmap)
    };
    let pixels = |bitmap: u32| {
        let shared = ctx.shared.borrow();
        let surface = shared.gdi.bitmap_surface(bitmap).unwrap();
        (0..height).flat_map(|y| (0..width).map(move |x| (x, y))).map(|(x, y)| surface.get(x, y).unwrap() & 0xFF_FFFF).collect::<Vec<u32>>()
    };
    // Its pixels on the screen magenta, a part of it invalid.
    let on_screen = |fill: bool| {
        let mut shared = ctx.shared.borrow_mut();
        let shared = &mut *shared;
        let (top, ox, oy, _) = user::dc_geometry(&shared.gui, hwnd, true).unwrap();
        user::ensure_surface(shared, top);
        let surface = shared.gdi.surfaces.get_mut(&top).unwrap();
        let mut changed = 0;
        for y in oy..oy + height {
            for x in ox..ox + width {
                if fill {
                    surface.put(x, y, MAGENTA);
                } else if surface.get(x, y).map(|p| p & 0xFF_FFFF) != Some(MAGENTA) {
                    changed += 1;
                }
            }
        }
        changed
    };
    on_screen(true);
    let left = Region::from_rect(Rect::new(0, 0, 10, 10));
    ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().update = left.clone();
    let (dc, bitmap) = red_dc(program);
    send(ctx, program, hwnd, 0x000F, dc, 0);
    let painted = pixels(bitmap);
    let update = ctx.shared.borrow().gui.window(hwnd).unwrap().update.clone();
    let screen = on_screen(false);
    let (printed_dc, printed) = red_dc(program);
    send(ctx, program, hwnd, 0x0318, printed_dc, 0x4);
    Painted {
        ink: painted.iter().filter(|&&p| p != RED).count(),
        update_kept: update == left,
        validated: update.is_empty(),
        screen,
        as_printed: pixels(printed) == painted,
    }
}

/// #1925, as Windows (`scripts/windows-oracle/paint1925.c`, run
/// 51588562362: Server 2025 and 2022, x86 and x64, common controls 5
/// and 6 alike): WM_PAINT with a DC in wParam, as the Delphi VCL paints
/// a double-buffered control (BeginPaint, WM_PAINT with its memory DC,
/// that DC copied to the window). The buttons, statics, edits, list
/// boxes, combo boxes and their lists, scroll bars, list and tree views,
/// headers, tabs, toolbars, status bars, rebars, progress bars,
/// trackbars, up-downs, month calendars and date pickers draw into the
/// DC the picture WM_PRINTCLIENT gives and leave the window as it was:
/// its update region and its pixels on the screen. SysLink, ComboBoxEx32
/// and RichEdit20W ignore the DC and paint the window, validating it;
/// RICHEDIT50W draws nothing anywhere and leaves it invalid; a hidden
/// drop-down list draws nothing. In a 32-bit and a 64-bit program.
#[test]
fn wm_paint_with_a_dc_draws_into_it_as_windows_controls_do() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Want {
        /// Into the DC (pixels drawn: at least this many), the window
        /// left alone.
        Into(usize),
        /// The window painted, validated; the DC untouched.
        Window,
        /// Nothing anywhere, the window left invalid.
        Nothing,
    }
    use Want::*;
    // (class, style, text, what it does; for `Into`, the pixels it
    // draws at least: its whole client area where Windows' fills it.)
    let cases: [(&str, u32, &str, Want); 30] = [
        ("Button", 0x0, "Push", Into(7200)),
        ("Button", 0x3, "Check", Into(7200)),
        ("Button", 0x9, "Radio", Into(7200)),
        ("Button", 0x7, "Group", Into(100)),
        ("Static", 0x0, "Static text", Into(7200)),
        ("Edit", 0x80, "Edit text", Into(100)),
        ("Edit", 0x44, "Edit text", Into(100)),
        ("ListBox", 0x0020_0001, "", Into(1000)),
        ("ComboBox", 0x3, "", Into(1000)),
        ("ComboBox", 0x2, "", Into(1000)),
        ("ComboBox", 0x1, "", Into(1)),
        ("ScrollBar", 0x0, "", Into(1000)),
        ("ScrollBar", 0x1, "", Into(1000)),
        ("SysListView32", 0x1, "", Into(1000)),
        ("SysTreeView32", 0x7, "", Into(1000)),
        ("SysHeader32", 0x2, "", Into(1000)),
        ("SysTabControl32", 0x0, "", Into(1000)),
        ("ToolbarWindow32", 0x1044, "", Into(0)),
        ("msctls_statusbar32", 0xC, "Status text", Into(100)),
        ("ReBarWindow32", 0x40C, "", Into(0)),
        ("SysPager", 0x0, "", Into(1000)),
        ("msctls_progress32", 0x0, "", Into(1000)),
        ("msctls_trackbar32", 0x1, "", Into(1000)),
        ("msctls_updown32", 0x0, "", Into(100)),
        ("SysMonthCal32", 0x0, "", Into(1000)),
        ("SysDateTimePick32", 0x0, "", Into(1000)),
        ("SysLink", 0x0, "Go <a>there</a> now", Window),
        ("ComboBoxEx32", 0x3, "", Window),
        ("RichEdit20W", 0x4, "Rich text", Window),
        ("RICHEDIT50W", 0x4, "Rich text", Nothing),
    ];
    for ptr in [4u32, 8] {
        for &(class, style, title, want) in &cases {
            let (ctx, mut program) = program(ptr);
            let size = if class == "SysMonthCal32" { (240, 180) } else { (120, 60) };
            let params = user::CreateParams { class: class.into(), title: title.into(), style: 0x5000_0000 | style, parent: PARENT, x: 10, y: 20, width: size.0, height: size.1, ..Default::default() };
            let hwnd = user::create_window(&ctx, &mut program, params);
            assert_ne!(hwnd, 0, "{class}");
            let name = ctx.procs.get(&ctx.shared.borrow().gui.window(hwnd).unwrap().wndproc).cloned().unwrap_or_default();
            let seen = paint(&ctx, &mut program, hwnd);
            let what = format!("{ptr} {class} {style:#x} ({name}): {seen:?}");
            match want {
                Into(ink) => {
                    assert!(matches!(user::paint_dc(&name, class), PaintDc::Into | PaintDc::Own), "{what}");
                    assert!(seen.ink >= ink, "{what}: drawn into the DC");
                    assert!(seen.update_kept && seen.screen == 0, "{what}: the window left as it was");
                    assert!(seen.as_printed, "{what}: WM_PRINTCLIENT's picture");
                }
                Window => {
                    assert_eq!(user::paint_dc(&name, class), PaintDc::Window, "{what}");
                    assert!(seen.ink == 0 && seen.validated, "{what}: the window painted, the DC untouched");
                }
                Nothing => {
                    assert_eq!(user::paint_dc(&name, class), PaintDc::Nothing, "{what}");
                    assert!(seen.ink == 0 && seen.update_kept && seen.screen == 0, "{what}: nothing drawn");
                }
            }
            // A combo box's list: the simple one's draws into the DC, a
            // hidden drop-down's draws nothing.
            if class == "ComboBox" {
                let list = ctx.shared.borrow().gui.windows.iter().find(|w| w.control.combo_of == hwnd && w.class.eq_ignore_ascii_case("ComboLBox")).map(|w| (w.hwnd, w.visible));
                let (list, visible) = list.unwrap_or_else(|| panic!("{what}: its list"));
                let seen = paint(&ctx, &mut program, list);
                assert_eq!(visible, style & 0x3 == 1, "{what}");
                if visible {
                    assert!(seen.ink > 0 && seen.update_kept && seen.screen == 0 && seen.as_printed, "{ptr} the simple combo box's list: {seen:?}");
                } else {
                    assert!(seen.ink == 0 && seen.update_kept, "{ptr} a hidden drop-down list: {seen:?}");
                }
            }
        }
    }
}
