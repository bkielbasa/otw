//! What WM_SETREDRAW does to the WS_VISIBLE bit of a window of each
//! control class (#2303): `scripts/windows-oracle/vis2303.c controls`
//! replayed against Windows' lines (`testdata/vis2303-controls-windows.txt`
//! without a manifest, `vis2303v6-controls-windows.txt` with comctl32
//! version 6's; Server 2025 and 2022, x64 and x86 alike, run 51862200690).
//! DefWindowProc takes the bit on FALSE and gives it on TRUE, a hidden
//! window's too; a list box, a combo box (ComboBoxEx32 too), a list view,
//! a tree view, a tab control and a rebar keep the message to themselves
//! and the bit as it is, and so do version 6's toolbar and header.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const V5: &str = include_str!("../../testdata/vis2303-controls-windows.txt");
const V6: &str = include_str!("../../testdata/vis2303v6-controls-windows.txt");

const WM_SETREDRAW: u32 = user::WM_SETREDRAW;

/// The probe's classes OTW has no control for.
const MISSING: [&str; 4] = ["SysAnimate32", "SysIPAddress32", "SysPager", "msctls_hotkey32"];

/// The probe's ` WHEN bit/IsWindowVisible`.
fn bits(ctx: &ApiContext, hwnd: u32, when: &str) -> String {
    let shared = ctx.shared.borrow();
    let style = shared.gui.window(hwnd).map_or(0, user::full_style);
    format!(" {when} {}/{}", u32::from(style & 0x1000_0000 != 0), u32::from(user::is_window_visible(&shared.gui, hwnd)))
}

/// The probe's line for `class`: made with WS_VISIBLE, WM_SETREDRAW
/// FALSE, TRUE, hidden by ShowWindow, TRUE, FALSE.
fn line(ptr_size: u32, v6: bool, class: &str) -> String {
    // (Every window procedure of OTW's reachable, so that each class is
    // its own control's.)
    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, name)| (0x7000_0000 + 4 * i as u32, *name)).collect();
    let ctx = ApiContext {
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        ..ApiContext::default()
    };
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = ptr_size == 8;
        shared.gui.screen = (1024, 768);
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: PARENT, wndproc: PARENT_PROC, width: 400, height: 300, visible: true, class: "Program".into(), ..Default::default() });
        shared.gui.active_hwnd = PARENT;
        shared.uxtheme.themed = v6;
    }
    let mut program = Program::new(ptr_size);
    let params = user::CreateParams { class: class.into(), style: 0x5000_0000, parent: PARENT, x: 10, y: 10, width: 100, height: 60, ..Default::default() };
    let hwnd = user::create_window(&ctx, &mut program, params);
    let mut out = format!("  {class}:");
    if hwnd == 0 {
        return out + " not made";
    }
    out += &bits(&ctx, hwnd, "made");
    send(&ctx, &mut program, hwnd, WM_SETREDRAW, 0, 0);
    out += &bits(&ctx, hwnd, "off");
    send(&ctx, &mut program, hwnd, WM_SETREDRAW, 1, 0);
    out += &bits(&ctx, hwnd, "on");
    user::show_window(&ctx, &mut program, hwnd, 0);
    out += &bits(&ctx, hwnd, "hidden");
    send(&ctx, &mut program, hwnd, WM_SETREDRAW, 1, 0);
    out += &bits(&ctx, hwnd, "on");
    send(&ctx, &mut program, hwnd, WM_SETREDRAW, 0, 0);
    out += &bits(&ctx, hwnd, "off");
    out
}

#[test]
fn wm_setredraw_takes_and_gives_ws_visible_for_the_classes_windows_does_it_for() {
    for (oracle, v6) in [(V5, false), (V6, true)] {
        let (mut kept, mut apart, mut missing) = (0, Vec::new(), Vec::new());
        for windows in oracle.lines().filter(|l| l.starts_with("  ")) {
            let class = windows.trim_start().split(':').next().unwrap();
            // (The probe's own class is a program's: `user`'s tests.
            // Version 5 makes no SysLink; OTW has the one class.)
            if class == "vis2303" || windows.ends_with(" not made") {
                continue;
            }
            for ptr_size in [4, 8] {
                let otw = line(ptr_size, v6, class);
                if otw.ends_with(" not made") {
                    if ptr_size == 4 {
                        missing.push(class);
                    }
                } else if otw != windows {
                    apart.push(format!("{ptr_size}: Windows {windows}\n   OTW {otw}"));
                }
            }
            kept += u32::from(windows.contains(" off 1/1 "));
        }
        assert!(apart.is_empty(), "v6 {v6}:\n{}", apart.join("\n"));
        // LISTBOX, COMBOBOX, SysListView32, SysTreeView32, SysTabControl32,
        // ReBarWindow32, ComboBoxEx32; version 6's ToolbarWindow32 and
        // SysHeader32 too.
        assert_eq!(kept, if v6 { 9 } else { 7 });
        assert_eq!(missing, MISSING, "v6 {v6}");
    }
}

#[test]
fn a_list_view_with_redraw_off_stays_visible_to_the_program() {
    // What a program that fills a list between WM_SETREDRAW FALSE and
    // TRUE sees meanwhile.
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        assert_eq!(send(&ctx, &mut program, list, WM_SETREDRAW, 0, 0), 0);
        fill(&ctx, &mut program, list, &[("Name", 100)], &["one", "two"]);
        let shared = ctx.shared.borrow();
        assert!(user::is_window_visible(&shared.gui, list), "{ptr_size}");
        assert_eq!(shared.gui.window(list).map(user::full_style).unwrap() & 0x1000_0000, 0x1000_0000);
    }
}
