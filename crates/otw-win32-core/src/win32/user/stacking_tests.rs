//! Tests of the desktop's Z order across processes as the USER32 calls
//! answer it (#1846): EnumWindows, GetWindow, GetTopWindow,
//! WindowFromPoint, and the program brought to the front.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::message_tests::Sparse;
use super::screen_tests::{another_process, end_process, process_with_window};

fn call(ctx: &ApiContext, name: &str, args: &[u32]) -> u32 {
    let pid = ctx.shared.borrow().pid;
    let mut memory = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
    dispatch(ctx, &mut memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap()
}

/// A program with top-level windows at `places` (x, y; 100 by 100), the
/// last on top, told to the desktop's order as its next look for messages
/// does.
fn program(class: &str, places: &[(i32, i32)]) -> (ApiContext, Vec<u32>) {
    let (ctx, first) = process_with_window(class, WS_POPUP | WS_VISIBLE, 0, "");
    let mut hwnds = vec![first];
    let pid = ctx.shared.borrow().pid;
    let mut memory = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
    for _ in 1..places.len() {
        hwnds.push(create_window(&ctx, &mut memory, CreateParams { class: class.into(), style: WS_POPUP | WS_VISIBLE, width: 10, height: 10, ..CreateParams::default() }));
    }
    for (&hwnd, &(x, y)) in hwnds.iter().zip(places) {
        let mut shared = ctx.shared.borrow_mut();
        let window = shared.gui.window_mut(hwnd).unwrap();
        (window.x, window.y, window.width, window.height) = (x, y, 100, 100);
    }
    call(&ctx, "PeekMessageA", &[0x7000, 0, 0, 0, 0]);
    (ctx, hwnds)
}

fn pid(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().pid
}

/// EnumWindows and GetWindow go through every process's top-level windows
/// in the desktop's Z order: the front program's first, each program's in
/// its own order; GetTopWindow(NULL) is the top one. A topmost window of
/// the program behind is over the front program's.
#[test]
fn enum_windows_and_get_window_follow_the_desktops_z_order_across_processes() {
    let (a, ours) = program("OTW_Stack_A", &[(0, 0), (20, 20)]);
    let (a1, a2) = (ours[0], ours[1]);
    let (b, theirs) = program("OTW_Stack_B", &[(50, 50)]);
    let b1 = theirs[0];
    let asker = another_process();
    assert_eq!(crate::win32::zorder::enum_windows(&asker), [b1, a2, a1], "B came last: in front");
    crate::win32::kobj::with(|k| k.set_foreground(pid(&a), a2));
    assert_eq!(crate::win32::zorder::enum_windows(&asker), [a2, a1, b1], "given the foreground: A in front");
    assert_eq!(crate::win32::zorder::enum_windows(&b), [a2, a1, b1], "its own windows among them");
    const GW_HWNDFIRST: u32 = 0;
    const GW_HWNDLAST: u32 = 1;
    const GW_HWNDNEXT: u32 = 2;
    const GW_HWNDPREV: u32 = 3;
    assert_eq!(call(&asker, "GetWindow", &[b1, GW_HWNDFIRST]), a2);
    assert_eq!(call(&asker, "GetWindow", &[a2, GW_HWNDLAST]), b1);
    assert_eq!(call(&asker, "GetWindow", &[a1, GW_HWNDNEXT]), b1, "below it, another process's");
    assert_eq!(call(&asker, "GetWindow", &[b1, GW_HWNDPREV]), a1);
    assert_eq!(call(&asker, "GetWindow", &[b1, GW_HWNDNEXT]), 0, "the bottom");
    assert_eq!(call(&b, "GetWindow", &[b1, GW_HWNDPREV]), a1, "from its own window too");
    assert_eq!(call(&a, "GetWindow", &[a1, GW_HWNDNEXT]), b1);
    assert_eq!(call(&asker, "GetTopWindow", &[0]), a2);
    // B's window made topmost: over A's.
    call(&b, "SetWindowPos", &[b1, u32::MAX, 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0010]);
    assert_eq!(crate::win32::zorder::enum_windows(&asker), [b1, a2, a1]);
    assert_eq!(call(&a, "GetTopWindow", &[0]), b1);
    // A minimized window goes to the bottom.
    a.shared.borrow_mut().gui.window_mut(a2).unwrap().minimized = true;
    assert_eq!(crate::win32::zorder::enum_windows(&a), [b1, a1, a2]);
    for ctx in [&a, &b, &asker] {
        end_process(ctx);
    }
    assert!(crate::win32::zorder::enum_windows(&another_process()).is_empty(), "gone with their processes");
}

/// WindowFromPoint finds another process's window over this one's (the
/// top-level window: its children are that process's to know).
#[test]
fn window_from_point_finds_another_processs_window_over_ours() {
    let (a, ours) = program("OTW_Point_A", &[(0, 0)]);
    let (b, theirs) = program("OTW_Point_B", &[(50, 50)]);
    let (a1, b1) = (ours[0], theirs[0]);
    assert_eq!(call(&a, "WindowFromPoint", &[60, 60]), b1, "B is in front");
    assert_eq!(call(&a, "WindowFromPoint", &[10, 10]), a1);
    crate::win32::kobj::with(|k| k.set_foreground(pid(&a), a1));
    assert_eq!(call(&a, "WindowFromPoint", &[60, 60]), a1);
    assert_eq!(call(&a, "WindowFromPoint", &[120, 120]), b1);
    assert_eq!(call(&b, "WindowFromPoint", &[60, 60]), a1);
    end_process(&a);
    end_process(&b);
}

/// SetWindowPos(HWND_TOP or HWND_TOPMOST) and BringWindowToTop of a window
/// on show bring its program to the front, if it may take the foreground
/// (SetWindowPos' documentation); SWP_NOZORDER, or another program having
/// the foreground, leaves the order.
#[test]
fn a_window_brought_to_the_top_brings_its_program_to_the_front_if_it_may() {
    const KEEP: u32 = 0x0001 | 0x0002 | 0x0010;
    let (a, ours) = program("OTW_Raise_A", &[(0, 0)]);
    let (b, theirs) = program("OTW_Raise_B", &[(50, 50)]);
    let (a1, b1) = (ours[0], theirs[0]);
    let front = || crate::win32::kobj::with(|k| k.stack.programs().last().copied());
    assert_eq!(front(), Some(pid(&b)));
    call(&a, "SetWindowPos", &[a1, 0, 0, 0, 0, 0, KEEP | 0x0004]);
    assert_eq!(front(), Some(pid(&b)), "SWP_NOZORDER");
    // (Nobody has the foreground: A may take it.)
    call(&a, "BringWindowToTop", &[a1]);
    assert_eq!(front(), Some(pid(&a)));
    crate::win32::kobj::with(|k| k.set_foreground(pid(&b), b1));
    assert_eq!(front(), Some(pid(&b)));
    call(&a, "SetWindowPos", &[a1, 0, 0, 0, 0, 0, KEEP]);
    assert_eq!(front(), Some(pid(&b)), "B has the foreground: A may not");
    call(&b, "SetWindowPos", &[b1, 0, 0, 0, 0, 0, KEEP]);
    assert_eq!(front(), Some(pid(&b)));
    end_process(&a);
    end_process(&b);
}
