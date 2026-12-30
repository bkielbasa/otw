//! A window with nothing to see (no width or height, or wholly outside its
//! parent) gets no update region and no WM_PAINT (#2899): wxMaxima's panel
//! 20 x 20 with a rich edit at 5,25 in it was sent WM_PAINT and asked for
//! a bitmap of no size. Replays zeropaint2899.c.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("testdata/zeropaint2899-windows.txt");
const TOP: u32 = 0x1_0010;
const PANEL: u32 = 0x1_0020;
const CHILD: u32 = 0x1_0030;
const GRAND: u32 = 0x1_0040;

fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
}

/// The probe's windows with C at `child` in P, all valid.
fn windows(child: [i32; 4], grandchild: bool) -> ApiContext {
    let ctx = ApiContext::default();
    let window = |hwnd, parent, style, [x, y, width, height]: [i32; 4]| GuestWindow { hwnd, parent, x, y, width, height, style: style | WS_VISIBLE, visible: true, ..Default::default() };
    let mut list = vec![window(TOP, 0, WS_POPUP, [50, 50, 384, 261]), window(PANEL, TOP, WS_CHILD, [10, 10, 20, 20]), window(CHILD, PANEL, WS_CHILD, child)];
    if grandchild {
        list.push(window(GRAND, CHILD, WS_CHILD, [0, 0, 5, 5]));
    }
    ctx.shared.borrow_mut().gui.windows.extend(list);
    ctx
}

fn geometry(case: &str) -> ([i32; 4], bool) {
    match case {
        "no height" | "internal paint with no height" => ([5, 5, 10, 0], false),
        "no width" => ([5, 5, 0, 10], false),
        "wholly outside the parent" | "internal paint outside" => ([5, 25, 10, 10], false),
        "partly outside the parent" => ([15, 12, 10, 10], false),
        "inside the parent" => ([5, 5, 10, 10], false),
        "grandchild of a window outside" => ([5, 25, 10, 10], true),
        other => panic!("unknown case {other}"),
    }
}

fn update(ctx: &ApiContext, hwnd: u32) -> String {
    let shared = ctx.shared.borrow();
    let update = &shared.gui.window(hwnd).unwrap().update;
    if update.is_empty() {
        return "none".into();
    }
    let r = update.bounds();
    format!("{} {} {} {}", r.left, r.top, r.right, r.bottom)
}

#[test]
fn the_update_region_and_wm_paint_are_as_on_windows() {
    let mut case = "";
    let mut compared = 0;
    for line in WINDOWS.lines().filter(|l| !l.starts_with('#')) {
        if let Some(name) = line.strip_prefix("case ") {
            case = name.trim_end_matches(':');
            continue;
        }
        // (The WM_SETREDRAW cases have their own test.)
        if case.starts_with("window: ") {
            continue;
        }
        let (child, grandchild) = geometry(case);
        let ctx = windows(child, grandchild);
        let mut memory = Sparse::new(4);
        // (The case's own window: G where there is one.)
        let target = if grandchild { GRAND } else { CHILD };
        if line.starts_with("  RDW_INTERNALPAINT") {
            // RDW_INTERNALPAINT asks for WM_PAINT whatever there is to see.
            call(&ctx, &mut memory, "RedrawWindow", &[target, 0, 0, 0x2]);
            assert!(line.contains("C paint 1"), "{case}");
            assert_eq!(next_paint(&mut ctx.shared.borrow_mut(), 0, 0), Some(CHILD), "{case}");
        } else {
            call(&ctx, &mut memory, "InvalidateRect", &[target, 0, 1]);
            if let Some(expected) = line.strip_prefix("  invalidated update: ") {
                let got: String = [("top", TOP), ("P", PANEL), ("C", CHILD), ("G", GRAND)]
                    .iter()
                    .filter(|(name, _)| *name != "G" || grandchild)
                    .map(|&(name, hwnd)| format!("{name} {};", update(&ctx, hwnd)))
                    .collect::<Vec<_>>()
                    .join(" ");
                assert_eq!(got, expected, "{case}");
            } else {
                assert!(line.contains("C paint 0"), "{case}");
                assert_eq!(next_paint(&mut ctx.shared.borrow_mut(), 0, 0), None, "{case}");
            }
        }
        compared += 1;
    }
    assert_eq!(compared, 11);
}

/// The probe's WM_SETREDRAW steps: what C was left and sent.
fn redraw_steps(case: &str) -> (String, bool) {
    let ctx = windows([5, 5, 10, 10], false);
    let mut memory = Sparse::new(4);
    let set_redraw = |memory: &mut Sparse, on: u32| call(&ctx, memory, "DefWindowProcW", &[CHILD, redraw::WM_SETREDRAW, on, 0]);
    call(&ctx, &mut memory, "InvalidateRect", &[CHILD, 0, 1]);
    if case.ends_with("moved outside, off and on, redraw") {
        let mut shared = ctx.shared.borrow_mut();
        let child = shared.gui.window_mut(CHILD).unwrap();
        (child.y, child.height) = (25, 0);
    }
    set_redraw(&mut memory, 0);
    if !case.ends_with("then off") {
        set_redraw(&mut memory, 1);
    }
    if case.ends_with("redraw") {
        // RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN.
        call(&ctx, &mut memory, "RedrawWindow", &[CHILD, 0, 0, 0x85]);
    }
    let left = update(&ctx, CHILD);
    let painted = next_paint(&mut ctx.shared.borrow_mut(), 0, 0) == Some(CHILD);
    (left, painted)
}

#[test]
fn turning_redraw_off_drops_what_was_to_be_painted() {
    let mut case = "";
    let mut compared = 0;
    for line in WINDOWS.lines() {
        if let Some(name) = line.strip_prefix("case window: ") {
            case = name.trim_end_matches(':');
        } else if line.starts_with("case ") {
            case = "";
        } else if !case.is_empty() {
            let (left, painted) = redraw_steps(case);
            if line.starts_with("  then update:") {
                assert!(line.ends_with(&format!("C {left};")), "{case}: {left}");
            } else {
                assert_eq!(line.contains("C paint 1"), painted, "{case}");
            }
            compared += 1;
        }
    }
    assert_eq!(compared, 6);
}

#[test]
fn a_redraw_of_every_child_leaves_out_those_with_nothing_to_see() {
    let ctx = windows([5, 25, 10, 10], true);
    let mut memory = Sparse::new(4);
    // RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN.
    call(&ctx, &mut memory, "RedrawWindow", &[TOP, 0, 0, 0x485]);
    assert_eq!(update(&ctx, TOP), "0 0 384 261");
    assert_eq!(update(&ctx, PANEL), "0 0 20 20");
    assert_eq!(update(&ctx, CHILD), "none");
    assert_eq!(update(&ctx, GRAND), "none");
}

#[test]
fn a_pending_update_stays_when_the_window_is_moved_out_of_sight() {
    let ctx = windows([5, 5, 10, 10], false);
    let mut memory = Sparse::new(4);
    call(&ctx, &mut memory, "InvalidateRect", &[CHILD, 0, 1]);
    ctx.shared.borrow_mut().gui.window_mut(CHILD).unwrap().y = 25;
    call(&ctx, &mut memory, "InvalidateRect", &[CHILD, 0, 1]);
    assert_eq!(next_paint(&mut ctx.shared.borrow_mut(), 0, 0), Some(CHILD), "Windows sends it still (zeropaint2899.c)");
}
