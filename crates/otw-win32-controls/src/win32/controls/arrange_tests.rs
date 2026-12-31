//! TileWindows, CascadeWindows, ArrangeIconicWindows, TileChildWindows
//! and CascadeChildWindows (#1558) as Windows does them:
//! scripts/windows-oracle/mdi1057.c round d (windows-oracle run
//! 51291064131, Server 2022; Server 2025 the same but for handles and its
//! work area), kept as testdata/mdi1057d-windows.txt and replayed step by
//! step: what each call returned and where each window was after it (an
//! MDICLIENT's children as `mdi_tests` prints them; top-level windows'
//! places and states).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::user::mdi::*;
use super::mdi_tests::{context, program, Program};
mod user_test_env {
    #![allow(unused_imports)]
    pub use crate::kernel::pe::ImportName;
    pub use crate::win32::gdi::{read_rect, sys_color, DcTarget, SYSBRUSH_BASE};
    pub use crate::win32::gfx::{Rect, Region, Rgb, Surface, Target};
    pub use crate::win32::user::*;
    pub use crate::win32::{caret, read_cstr, ApiContext, ApiOutcome, GuestClass, GuestHook, GuestMemory, GuestMessage, GuestTimer, GuestWindow, GuiState, RawInput, SharedState};
}
#[allow(unused_imports)]
use user_test_env::*;

const KEPT: &str = include_str!("../testdata/mdi1057d-windows.txt");
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;

/// The kept steps: name, "returned" lines and the state after.
fn steps(kept: &str) -> Vec<(String, Vec<String>, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>, Vec<String>)> = Vec::new();
    let mut in_state = false;
    for line in kept.lines() {
        if let Some(name) = line.strip_prefix("step ") {
            out.push((name.to_string(), Vec::new(), Vec::new()));
            in_state = false;
            continue;
        }
        let Some(step) = out.last_mut() else { continue };
        if line.starts_with(" after ") {
            in_state = true;
            step.2.clear();
        } else if in_state && !line.starts_with("  msg ") && !line.starts_with("  ret ") && line.starts_with("  ") {
            step.2.push(top_line(&line[2..]));
        } else if !in_state && line.starts_with("  returned ") {
            step.1.push(line.trim().to_string());
        }
    }
    out
}

/// A top-level window's state line compared: its place (a minimized
/// one's left out: Windows hides it at -32000) and its states, not its
/// styles; the z-order line left out (`cascading_in_the_z_order_stacks_them`).
fn top_line(line: &str) -> String {
    if !line.starts_with('T') || !line.contains(" style ") {
        return line.to_string();
    }
    let (place, rest) = line.split_once(" style ").unwrap();
    let states = rest.split_once(" visible ").map_or("", |(_, s)| s);
    let place = if states.contains("iconic 1") { place.split_once(':').unwrap().0.to_string() + ": -" } else { place.to_string() };
    format!("{place} visible {states}")
}

/// What the probe's program has here besides `mdi_tests`' frame: its
/// top-level windows.
struct Tops(Vec<u32>);

fn tops_state(p: &Program, tops: &Tops) -> Vec<String> {
    let shared = p.ctx.shared.borrow();
    let mut out = Vec::new();
    for (i, &h) in tops.0.iter().enumerate() {
        let w = shared.gui.window(h).unwrap();
        let line = format!("T{}: {},{} {}x{} style 0 visible {} iconic {} zoomed {}", i + 1, w.x, w.y, w.width, w.height, w.visible as u32, w.minimized as u32, w.maximized as u32);
        out.push(top_line(&line));
    }
    out
}

/// TileWindows or CascadeWindows by its export, the rectangle and the
/// list in the program's memory.
fn call(p: &mut Program, name: &str, parent: u32, how: u32, rect: Option<[i32; 4]>, kids: &[u32]) -> String {
    let ctx = p.ctx;
    let rect_va = rect.map_or(0, |r| p.block(&r.map(|v| v as u32)));
    let kids_va = if kids.is_empty() { 0 } else { p.block(kids) };
    let value = crate::win32::user::arrange::dispatch(ctx, p, name, &[parent, how, rect_va, kids.len() as u32, kids_va]).unwrap();
    format!("returned {value}")
}

/// The runner's work area: its 1024 x 768 screen less a taskbar of 40.
fn windows_work_area(ctx: &ApiContext) {
    ctx.shared.borrow_mut().gui.ext.get_mut::<KeptParameters>().work_area = Some(Rect::new(0, 0, 1024, 728));
}

fn make_tops(p: &mut Program) -> Tops {
    let ctx = p.ctx;
    let class_va = p.cstr("Mdi1057Other");
    let visible = WS_OVERLAPPEDWINDOW | WS_VISIBLE;
    let specs: [(u32, u32, usize, i32); 11] = [
        (visible, 0, 0, 40),
        (visible, 0, 0, 60),
        (0x10C8_0000, 0, 0, 80),
        (WS_OVERLAPPEDWINDOW, 0, 0, 100),
        (visible, 0, 0, 120),
        (visible, 0, 1, 140),
        (visible, 0x8, 0, 160),
        (visible, 0, 0, 180),
        (visible, 0x80, 0, 200),
        (0x9080_0000, 0, 0, 220),
        (visible, 0, 0, 240),
    ];
    let mut tops = Vec::new();
    for (style, ex_style, owner, at) in specs {
        let parent = if owner == 1 { tops[0] } else { 0 };
        tops.push(create_window(ctx, p, CreateParams { class: "Mdi1057Other".into(), class_va, style, ex_style, x: at, y: at, width: 300, height: 200, parent, ..Default::default() }));
    }
    show_window(ctx, p, tops[4], 6);
    enable_window(ctx, p, tops[7], false);
    show_window(ctx, p, tops[10], 3);
    set_foreground_window(ctx, p, tops[0]);
    Tops(tops)
}

/// Do the step; what it returned.
fn do_step(p: &mut Program, tops: &mut Tops, name: &str) -> Option<String> {
    let ctx = p.ctx;
    let (client, frame) = (p.client, p.frame);
    let child = |p: &Program, i: usize| p.children[i];
    let cw = CW_USEDEFAULT;
    let rect = Some([10, 20, 310, 220]);
    let boxed = Some([0, 0, 600, 400]);
    let all = tops.0.clone();
    Some(match name {
        "create the frame" => return None,
        "show the frame" => {
            show_window(ctx, p, frame, 5);
            set_foreground_window(ctx, p, frame);
            for title in ["A", "B", "C", "D"] {
                p.mdi_create(title, cw, cw, cw, cw, 0, 0);
            }
            return None;
        }
        "TileWindows client MDITILE_VERTICAL" => call(p, "TileWindows", client, 0, None, &[]),
        "TileWindows client MDITILE_HORIZONTAL" => call(p, "TileWindows", client, 1, None, &[]),
        "TileWindows client MDITILE_VERTICAL rect 10,20,310,220" => call(p, "TileWindows", client, 0, rect, &[]),
        "TileWindows client MDITILE_VERTICAL kids D B" => {
            let kids = [child(p, 3), child(p, 1)];
            call(p, "TileWindows", client, 0, None, &kids)
        }
        "CascadeWindows client 0" => call(p, "CascadeWindows", client, 0, None, &[]),
        "CascadeWindows client MDITILE_ZORDER" => call(p, "CascadeWindows", client, 4, None, &[]),
        "CascadeWindows client 0 rect 10,20,310,220 kids D B" => {
            let kids = [child(p, 3), child(p, 1)];
            call(p, "CascadeWindows", client, 0, rect, &kids)
        }
        "WM_MDIMAXIMIZE B, then TileWindows client MDITILE_VERTICAL" => {
            let b = child(p, 1);
            send(ctx, p, client, WM_MDIMAXIMIZE, b, 0);
            call(p, "TileWindows", client, 0, None, &[])
        }
        "WM_MDIMAXIMIZE B, then CascadeWindows client 0" => {
            let b = child(p, 1);
            send(ctx, p, client, WM_MDIMAXIMIZE, b, 0);
            call(p, "CascadeWindows", client, 0, None, &[])
        }
        "ShowWindow A SW_MINIMIZE, C disabled, TileWindows client VERTICAL|SKIPDISABLED" => {
            let (a, c) = (child(p, 0), child(p, 2));
            show_window(ctx, p, a, 6);
            enable_window(ctx, p, c, false);
            call(p, "TileWindows", client, 2, None, &[])
        }
        "CascadeWindows client SKIPDISABLED" => call(p, "CascadeWindows", client, 2, None, &[]),
        "SetWindowPos A 300,100, ArrangeIconicWindows client" => {
            // (The probe enabled C again after the step before.)
            let c = child(p, 2);
            enable_window(ctx, p, c, true);
            let a = child(p, 0);
            set_window_pos(ctx, p, a, 0, 300, 100, 0, 0, 0x1 | 0x4 | 0x10);
            format!("returned {}", crate::win32::user::arrange::dispatch(ctx, p, "ArrangeIconicWindows", &[client]).unwrap())
        }
        "ArrangeIconicWindows client, no icon moved" => format!("returned {}", crate::win32::user::arrange::dispatch(ctx, p, "ArrangeIconicWindows", &[client]).unwrap()),
        "TileChildWindows client MDITILE_HORIZONTAL" => format!("returned {}", crate::win32::user::arrange::dispatch(ctx, p, "TileChildWindows", &[client, 1]).unwrap()),
        "CascadeChildWindows client 0" => format!("returned {}", crate::win32::user::arrange::dispatch(ctx, p, "CascadeChildWindows", &[client, 0]).unwrap()),
        "ShowWindow A SW_RESTORE" => {
            let a = child(p, 0);
            show_window(ctx, p, a, 9);
            *tops = make_tops(p);
            return None;
        }
        "TileWindows 0 MDITILE_VERTICAL kids all, no rect" => call(p, "TileWindows", 0, 0, None, &all),
        "TileWindows 0 MDITILE_HORIZONTAL rect 0,0,600,400 kids all" => call(p, "TileWindows", 0, 1, boxed, &all),
        "TileWindows desktop MDITILE_VERTICAL|SKIPDISABLED rect kids all" => call(p, "TileWindows", DESKTOP_HWND, 2, boxed, &all),
        "CascadeWindows 0 0 rect kids all" => call(p, "CascadeWindows", 0, 0, boxed, &all),
        "CascadeWindows 0 MDITILE_ZORDER rect kids all" => call(p, "CascadeWindows", 0, 4, boxed, &all),
        "CascadeWindows 0 MDITILE_SKIPDISABLED no rect kids all" => call(p, "CascadeWindows", 0, 2, None, &all),
        "ArrangeIconicWindows desktop" => format!("returned {}", crate::win32::user::arrange::dispatch(ctx, p, "ArrangeIconicWindows", &[DESKTOP_HWND]).unwrap()),
        other => panic!("a step not done here: {other}"),
    })
}

#[test]
fn arranging_is_windows() {
    let ctx = context();
    windows_work_area(&ctx);
    let mut p = program(&ctx);
    let mut tops = Tops(Vec::new());
    let mut differ = Vec::new();
    let kept = steps(KEPT);
    // (Tiling and cascading every window of the desktop: the runner's
    // own windows among them.)
    let every = |name: &str| name.ends_with("every window");
    let mut compared = 0;
    for (name, windows_returned, windows_state) in kept.iter().filter(|s| !every(&s.0)) {
        let returned: Vec<String> = do_step(&mut p, &mut tops, name).into_iter().collect();
        if &returned != windows_returned {
            differ.push(format!("step {name}: returned Windows {windows_returned:?} OTW {returned:?}"));
        }
        if !windows_state.is_empty() && name != "DestroyWindow frame" {
            let state = if windows_state[0].starts_with("T1:") { tops_state(&p, &tops) } else { p.state() };
            let windows: Vec<String> = windows_state.iter().filter(|l| !l.starts_with("z-order")).cloned().collect();
            if state != windows {
                differ.push(format!("step {name}: state\n  Windows:\n    {}\n  OTW:\n    {}", windows.join("\n    "), state.join("\n    ")));
            }
        }
        compared += 1;
    }
    assert!(differ.is_empty(), "{} of {compared} steps differ:\n{}", differ.len(), differ.join("\n"));
    assert_eq!(compared, 25);
}

/// MDITILE_ZORDER (round d, "CascadeWindows 0 MDITILE_ZORDER"): the
/// windows cascaded from the bottom of the z-order, each brought to the
/// top in turn, so they end in the z-order they had, together on top
/// (below a topmost one).
#[test]
fn cascading_in_the_z_order_stacks_them() {
    let ctx = context();
    let mut p = program(&ctx);
    let tops = make_tops(&mut p);
    let t = |i: usize| tops.0[i - 1];
    let order_before: Vec<u32> = ctx.shared.borrow().gui.windows.iter().rev().map(|w| w.hwnd).filter(|h| [t(1), t(2), t(3), t(6), t(8), t(11)].contains(h)).collect();
    call(&mut p, "CascadeWindows", 0, 4, Some([0, 0, 600, 400]), &tops.0);
    let shared = ctx.shared.borrow();
    let tops_now: Vec<u32> = shared.gui.windows.iter().rev().map(|w| w.hwnd).filter(|h| tops.0.contains(h)).collect();
    let cascaded: Vec<u32> = tops_now.iter().copied().filter(|h| order_before.contains(h)).collect();
    // (T11 was maximized: restored, not placed, so not brought up.)
    let placed: Vec<u32> = order_before.iter().copied().filter(|&h| h != t(11)).collect();
    assert_eq!(cascaded.iter().copied().filter(|&h| h != t(11)).collect::<Vec<_>>(), placed, "the order they had");
    let first_other = tops_now.iter().position(|h| !order_before.contains(h) && *h != t(7)).unwrap();
    assert!(tops_now[..first_other].iter().filter(|&&h| h != t(7)).all(|h| placed.contains(h) || *h == t(11)), "together on top: {tops_now:x?}");
}
