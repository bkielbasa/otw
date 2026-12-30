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
    // (In front, with the foreground or not: these tests are of the
    // order, and a program refused the foreground comes in right under
    // the foreground program, #3081.)
    crate::win32::kobj::with(|k| k.stack.raise(pid));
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

const KEEP: u32 = 0x0001 | 0x0002 | 0x0010;
const HWND_BOTTOM: u32 = 1;

/// #1858 (measured, scripts/windows-oracle/notes/zorder1858.md):
/// SetWindowPos(HWND_BOTTOM) puts a window under every other program's
/// windows, with the foreground or without, and the foreground stays; it
/// stays there while its program comes to the front, until it is brought
/// up; a topmost window put there is topmost no more.
#[test]
fn a_window_put_at_the_bottom_goes_under_every_other_programs_windows() {
    let (a, ours) = program("OTW_Bottom_A", &[(0, 0), (20, 20)]);
    let (b, theirs) = program("OTW_Bottom_B", &[(50, 50), (70, 70)]);
    let ([a1, a2], [b1, b2]) = ([ours[0], ours[1]], [theirs[0], theirs[1]]);
    let asker = another_process();
    let order = || crate::win32::zorder::enum_windows(&asker);
    crate::win32::kobj::with(|k| k.set_foreground(pid(&b), b2));
    assert_eq!(order(), [b2, b1, a2, a1]);
    call(&a, "SetWindowPos", &[a2, HWND_BOTTOM, 0, 0, 0, 0, KEEP]);
    assert_eq!(order(), [b2, b1, a1, a2], "without the foreground (bg-a2-bottom)");
    crate::win32::kobj::with(|k| k.set_foreground(pid(&a), a1));
    assert_eq!(order(), [a1, b2, b1, a2], "its program in front: still at the bottom (fg-a1-activated)");
    call(&a, "SetWindowPos", &[a1, HWND_BOTTOM, 0, 0, 0, 0, KEEP]);
    assert_eq!(order(), [b2, b1, a2, a1], "the foreground window too, the last put there lowest");
    assert_eq!(crate::win32::kobj::with(|k| k.foreground_window()), a1, "and it keeps the foreground");
    call(&a, "SetWindowPos", &[a2, 0, 0, 0, 0, 0, KEEP]);
    assert_eq!(order(), [a2, b2, b1, a1], "brought up");
    call(&b, "SetWindowPos", &[b1, u32::MAX, 0, 0, 0, 0, KEEP]);
    assert_eq!(order(), [b1, a2, b2, a1]);
    call(&b, "SetWindowPos", &[b1, HWND_BOTTOM, 0, 0, 0, 0, KEEP]);
    assert_eq!(order(), [a2, b2, a1, b1], "a topmost one too");
    assert_eq!(b.shared.borrow().gui.window(b1).unwrap().ex_style & WS_EX_TOPMOST, 0, "topmost no more");
    for ctx in [&a, &b, &asker] {
        end_process(ctx);
    }
}

/// #1858 (measured, notes/zorder1858.md): SetWindowPos(hwnd, another
/// process's window) puts it right under that window, without the
/// foreground too: its program goes right under that program (the
/// desktop draws a program's windows together), past one between; under
/// a window put at the bottom it is put at the bottom, right under it.
/// HWND_TOP without the foreground puts it right under the foreground
/// program (bg-a2-top).
#[test]
fn a_window_put_under_another_programs_window_goes_right_under_it() {
    let (a, ours) = program("OTW_Under_A", &[(0, 0), (20, 20)]);
    let (c, cs) = program("OTW_Under_C", &[(40, 40)]);
    let (b, theirs) = program("OTW_Under_B", &[(50, 50), (70, 70)]);
    let ([a1, a2], c1, [b1, b2]) = ([ours[0], ours[1]], cs[0], [theirs[0], theirs[1]]);
    let asker = another_process();
    let order = || crate::win32::zorder::enum_windows(&asker);
    crate::win32::kobj::with(|k| k.set_foreground(pid(&b), b2));
    assert_eq!(order(), [b2, b1, c1, a2, a1]);
    call(&a, "SetWindowPos", &[a1, b2, 0, 0, 0, 0, KEEP]);
    assert_eq!(order(), [b2, b1, a1, a2, c1], "raised past C, on top of its own");
    call(&a, "SetWindowPos", &[a2, c1, 0, 0, 0, 0, KEEP]);
    assert_eq!(order(), [b2, b1, c1, a1, a2], "lowered under C, under its own");
    call(&b, "SetWindowPos", &[b1, HWND_BOTTOM, 0, 0, 0, 0, KEEP]);
    assert_eq!(order(), [b2, c1, a1, a2, b1]);
    call(&a, "SetWindowPos", &[a1, b1, 0, 0, 0, 0, KEEP]);
    assert_eq!(order(), [b2, c1, a2, b1, a1], "right under B1, at the bottom");
    call(&a, "SetWindowPos", &[a2, 0, 0, 0, 0, 0, KEEP]);
    assert_eq!(order(), [b2, a2, c1, b1, a1], "HWND_TOP without the foreground: right under B");
    for ctx in [&a, &b, &c, &asker] {
        end_process(ctx);
    }
}

/// #2516, Firefox's first start with Notepad open (measured,
/// notes/launchfg2516.md: `first`): the program the user starts shows a
/// dialog and takes it away before its main window comes. Notepad has the
/// foreground in between, and the main window still comes up in front.
#[test]
fn a_started_programs_window_after_its_first_dialog_comes_up_in_front() {
    let (notepad, theirs) = program("OTW_First_Notepad", &[(0, 0)]);
    crate::win32::foreground::set_by_user(pid(&notepad), theirs[0]);
    // The launcher starts it: the shell has the foreground.
    crate::win32::foreground::set_by_user(0, 0);
    let (firefox, ours) = program("OTW_First_Firefox", &[(50, 50)]);
    let front = || crate::win32::kobj::with(|k| k.foreground_window());
    assert_eq!(front(), ours[0], "its dialog, in front");
    call(&firefox, "DestroyWindow", &[ours[0]]);
    call(&notepad, "PeekMessageA", &[0x7000, 0, 0, 0, 0]);
    assert_eq!(front(), theirs[0], "back to Notepad, as on Windows");
    let mut memory = Sparse(Default::default(), crate::win32::tid::first_thread(pid(&firefox)));
    let main = create_window(&firefox, &mut memory, CreateParams { class: "OTW_First_Firefox".into(), style: WS_POPUP | WS_VISIBLE, width: 100, height: 100, ..CreateParams::default() });
    assert_eq!(front(), main);
    call(&firefox, "PeekMessageA", &[0x7000, 0, 0, 0, 0]);
    assert_eq!(crate::win32::zorder::enum_windows(&notepad), [main, theirs[0]], "over Notepad");
    end_process(&notepad);
    end_process(&firefox);
}

/// #1859 (measured, notes/zorder1858.md): WindowFromPoint over another
/// process's windows honours their window regions, goes through a
/// layered WS_EX_TRANSPARENT one, and answers the child window there,
/// not a disabled one.
#[test]
fn window_from_point_over_another_process_finds_its_region_see_through_and_child() {
    let (a, ours) = program("OTW_Hit_A", &[(0, 0)]);
    let (b, theirs) = program("OTW_Hit_B", &[(50, 50), (0, 0)]);
    let (a1, [b1, b2]) = (ours[0], [theirs[0], theirs[1]]);
    let mut memory = Sparse(Default::default(), crate::win32::tid::first_thread(pid(&b)));
    let child = create_window(&b, &mut memory, CreateParams { class: "OTW_Hit_B".into(), style: WS_CHILD | WS_VISIBLE, parent: b1, x: 10, y: 10, width: 20, height: 20, ..CreateParams::default() });
    b.shared.borrow_mut().gui.window_mut(b2).unwrap().region = Some(crate::win32::gfx::Region::from_rect(crate::win32::gfx::Rect::new(0, 0, 30, 30)));
    crate::win32::zorder::publish(&b);
    let at = |x: u32, y: u32| call(&a, "WindowFromPoint", &[x, y]);
    assert_eq!(at(10, 10), b2, "inside its region");
    assert_eq!(at(65, 65), child, "outside it: the child window of the one under it");
    assert_eq!(at(90, 90), b1);
    assert_eq!(at(40, 40), a1, "over none of B's");
    b.shared.borrow_mut().gui.window_mut(b2).unwrap().ex_style |= crate::win32::see_through::WS_EX_LAYERED | crate::win32::see_through::WS_EX_TRANSPARENT;
    b.shared.borrow_mut().gui.window_mut(child).unwrap().disabled = true;
    crate::win32::zorder::publish(&b);
    assert_eq!(at(10, 10), a1, "the mouse goes through it");
    assert_eq!(at(65, 65), b1, "not a disabled child");
    end_process(&a);
    end_process(&b);
}
