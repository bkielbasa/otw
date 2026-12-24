//! Tests of the desktop's Z order (#1846).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

fn shown(hwnd: u32) -> Entry {
    Entry { hwnd, visible: true, activatable: true, rect: (0, 0, 100, 100), ..Default::default() }
}

fn hwnds(stack: &Stack) -> Vec<u32> {
    stack.order().into_iter().map(|(_, e)| e.hwnd).collect()
}

/// Two programs' windows: each program's together, the front program's
/// first; a program raised (given the foreground, a window brought to the
/// top) comes over the other; a new one comes in at the front.
#[test]
fn the_programs_windows_are_stacked_program_by_program_the_front_ones_first() {
    let (a, b, c) = kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false), k.new_pid(1, false)));
    let mut stack = Stack::default();
    stack.publish(a, vec![shown(0xA1), shown(0xA2)]);
    stack.publish(b, vec![shown(0xB1)]);
    assert_eq!(stack.programs(), [a, b]);
    assert_eq!(hwnds(&stack), [0xB1, 0xA2, 0xA1], "the top first, each program's own order kept");
    let changes = stack.changes;
    stack.raise(a);
    assert_eq!(hwnds(&stack), [0xA2, 0xA1, 0xB1]);
    assert!(stack.changes > changes, "the desktop follows the change");
    let changes = stack.changes;
    stack.raise(a);
    assert_eq!(stack.changes, changes, "already in front: no change");
    stack.publish(c, vec![shown(0xC1)]);
    assert_eq!(hwnds(&stack), [0xC1, 0xA2, 0xA1, 0xB1]);
    assert_eq!((stack.program_rank(b), stack.program_rank(c)), (1, 3));
    stack.forget(a);
    assert_eq!(hwnds(&stack), [0xC1, 0xB1]);
    assert_eq!(stack.program_rank(a), 0, "gone: under the rest");
}

/// Topmost windows are above every program's other windows, the front
/// program's topmost first; minimized windows are at the bottom, the last
/// minimized lowest (Windows minimizes to the bottom of the Z order).
#[test]
fn topmost_windows_are_above_the_rest_and_minimized_ones_below() {
    let (a, b) = kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
    let mut stack = Stack::default();
    let topmost = |hwnd| Entry { topmost: true, ..shown(hwnd) };
    stack.publish(a, vec![shown(0xA1), topmost(0xA9)]);
    stack.publish(b, vec![shown(0xB1), shown(0xB2), topmost(0xB9)]);
    assert_eq!(hwnds(&stack), [0xB9, 0xA9, 0xB2, 0xB1, 0xA1], "a back program's topmost window over the front one's others");
    let minimized = |hwnd| Entry { minimized: true, ..shown(hwnd) };
    stack.publish(b, vec![shown(0xB1), minimized(0xB2), topmost(0xB9)]);
    stack.publish(a, vec![minimized(0xA1), topmost(0xA9)]);
    assert_eq!(hwnds(&stack), [0xB9, 0xA9, 0xB1, 0xB2, 0xA1], "the last minimized at the bottom");
    // Told again, still minimized: its place stays.
    stack.publish(b, vec![shown(0xB1), minimized(0xB2), topmost(0xB9)]);
    assert_eq!(hwnds(&stack), [0xB9, 0xA9, 0xB1, 0xB2, 0xA1]);
    // Restored, and minimized again: the bottom now.
    stack.publish(b, vec![shown(0xB1), shown(0xB2), topmost(0xB9)]);
    stack.publish(b, vec![shown(0xB1), minimized(0xB2), topmost(0xB9)]);
    assert_eq!(hwnds(&stack), [0xB9, 0xA9, 0xB1, 0xA1, 0xB2]);
}

/// The kernel's foreground given to a program brings it to the front of
/// the desktop's order; the order has only processes that run.
#[test]
fn the_program_given_the_foreground_comes_to_the_front() {
    let (a, b) = kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
    kobj::with(|k| {
        k.stack.publish(a, vec![shown(0xA1)]);
        k.stack.publish(b, vec![shown(0xB1)]);
    });
    assert_eq!(top_window(), Some((b, 0xB1)));
    kobj::with(|k| k.set_foreground(a, 0xA1));
    assert_eq!(top_window(), Some((a, 0xA1)));
    assert_eq!(kobj::with(|k| k.desktop_order()).iter().map(|&(pid, e)| (pid, e.hwnd)).collect::<Vec<_>>(), [(a, 0xA1), (b, 0xB1)]);
    kobj::with(|k| k.end(a, 0));
    assert_eq!(top_window(), Some((b, 0xB1)), "its windows went with it");
    kobj::with(|k| k.end(b, 0));
    assert_eq!(top_window(), None);
}

/// What can take the activation from a minimized window: the next window
/// of another program that can be activated (on show, enabled, not
/// minimized), never-activated ones too; other programs' topmost windows
/// are above it, not next.
#[test]
fn the_next_window_below_is_another_programs_that_can_be_activated() {
    let (me, a, b) = kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false), k.new_pid(1, false)));
    kobj::with(|k| {
        k.stack.publish(b, vec![shown(0xB1), Entry { activatable: false, ..shown(0xB2) }]);
        k.stack.publish(a, vec![shown(0xA1), Entry { minimized: true, ..shown(0xA2) }, Entry { topmost: true, ..shown(0xA9) }]);
        k.stack.publish(me, vec![shown(0x11)]);
    });
    assert_eq!(next_below(me, 0x11), Some((a, 0xA1)), "not its topmost window, nor its minimized one");
    kobj::with(|k| k.stack.publish(a, vec![Entry { minimized: true, ..shown(0xA1) }]));
    assert_eq!(next_below(me, 0x11), Some((b, 0xB1)), "not a disabled one");
    // Destroyed or hidden with nothing remembered: the top one that was
    // active once (a window never active is passed over).
    assert_eq!(top_activated_but(me), None);
    kobj::with(|k| k.stack.publish(b, vec![Entry { activated: true, ..shown(0xB1) }, shown(0xB3)]));
    assert_eq!(top_activated_but(me), Some((b, 0xB1)), "not B3, never active");
    assert_eq!(top_activated_but(b), None, "not its own");
    for pid in [me, a, b] {
        kobj::with(|k| k.end(pid, 0));
    }
}

/// The desktop draws the windows (back to front, program by program) with
/// the topmost band over the rest, and the pointer goes to the window on
/// top: a topmost one over any other, else the front program's.
#[test]
fn the_desktop_draws_and_hits_the_topmost_band_over_the_rest() {
    let mut windows = vec![(1, 0), (2, 1), (3, 0), (4, 0), (5, 1)];
    draw_order(&mut windows, |&(_, band)| band);
    assert_eq!(windows.iter().map(|w| w.0).collect::<Vec<_>>(), [1, 3, 4, 2, 5]);
    assert_eq!(on_top(&[NORMAL, TOPMOST, NORMAL]), Some(1), "a back program's topmost window");
    assert_eq!(on_top(&[NORMAL, NORMAL]), Some(1), "the front program's");
    assert_eq!(on_top(&[TOPMOST, TOPMOST]), Some(1));
    assert_eq!(on_top(&[]), None);
    // (#1858) A window put at the bottom is under a back program's other
    // window, and drawn under it.
    assert_eq!(on_top(&[NORMAL, BOTTOM]), Some(0));
    let mut windows = vec![(1, NORMAL), (2, BOTTOM), (3, TOPMOST), (4, BOTTOM)];
    draw_order(&mut windows, |&(_, band)| band);
    assert_eq!(windows.iter().map(|w| w.0).collect::<Vec<_>>(), [2, 4, 1, 3]);
}

/// #1858: windows put at the bottom (SetWindowPos(HWND_BOTTOM)) are under
/// every program's other windows, above the minimized ones, the last put
/// there lowest; one put right under another there goes there; one
/// brought up again leaves them.
#[test]
fn windows_put_at_the_bottom_are_under_every_programs_others() {
    let (a, b) = kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
    let mut stack = Stack::default();
    let lowered = |hwnd| Entry { lowered: true, ..shown(hwnd) };
    stack.publish(a, vec![lowered(0xA1), shown(0xA2)]);
    stack.publish(b, vec![Entry { minimized: true, ..shown(0xB3) }, lowered(0xB2), shown(0xB1)]);
    assert_eq!(hwnds(&stack), [0xB1, 0xA2, 0xA1, 0xB2, 0xB3], "the front program's at the bottom under the back one's others");
    stack.to_bottom(0xA1);
    assert_eq!(hwnds(&stack), [0xB1, 0xA2, 0xB2, 0xA1, 0xB3], "put at the bottom again: the lowest");
    stack.lower_under(0xA2, 0xB2);
    stack.publish(a, vec![lowered(0xA2), lowered(0xA1)]);
    assert_eq!(hwnds(&stack), [0xB1, 0xB2, 0xA2, 0xA1, 0xB3], "right under B2");
    stack.publish(a, vec![lowered(0xA1), shown(0xA2)]);
    assert_eq!(hwnds(&stack), [0xB1, 0xA2, 0xB2, 0xA1, 0xB3], "brought up");
    stack.publish(a, vec![shown(0xA2)]);
    stack.publish(a, vec![shown(0xA2), lowered(0xA1)]);
    assert_eq!(hwnds(&stack), [0xB1, 0xA2, 0xB2, 0xA1, 0xB3], "destroyed and made again: put at the bottom anew");
    assert_eq!(stack.find(0xB2), Some((b, lowered(0xB2))));
    assert_eq!(stack.find(0xC1), None);
}

/// #1858: a program goes right under another (its window put under one
/// of the other's), whether that raises it or lowers it.
#[test]
fn a_program_goes_right_under_another() {
    let (a, b, c) = kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false), k.new_pid(1, false)));
    let mut stack = Stack::default();
    for pid in [a, b, c] {
        stack.publish(pid, vec![shown(pid)]);
    }
    let changes = stack.changes;
    stack.place_under(a, c);
    assert_eq!(stack.programs(), [b, a, c]);
    assert!(stack.changes > changes);
    stack.place_under(c, b);
    assert_eq!(stack.programs(), [c, b, a]);
    let changes = stack.changes;
    stack.place_under(c, b);
    stack.place_under(a, 0x7777);
    assert_eq!((stack.programs(), stack.changes), ([c, b, a].as_slice(), changes), "already there, or under no program: no change");
}

/// #1859: another process's window is hit as WindowFromPoint finds it
/// (measured, notes/zorder1858.md): inside its window region, not where
/// a layered WS_EX_TRANSPARENT window lets the mouse through, at its
/// deepest child there on show and enabled (a disabled one passed over).
#[test]
fn another_processs_window_is_hit_in_its_region_and_at_its_child_there() {
    use crate::win32::see_through::{WS_EX_LAYERED, WS_EX_TRANSPARENT};
    use crate::win32::user::{WS_CHILD, WS_POPUP};
    let popup = |hwnd, x, y, width, height| GuestWindow { hwnd, style: WS_POPUP, visible: true, x, y, width, height, ..Default::default() };
    let child = |hwnd, parent, x, y, width, height| GuestWindow { parent, style: WS_CHILD, ..popup(hwnd, x, y, width, height) };
    let mut gui = crate::win32::GuiState::default();
    gui.windows.push(popup(0xB1, 200, 200, 400, 300));
    gui.windows.push(child(0xC1, 0xB1, 250, 150, 100, 40));
    gui.windows.push(child(0xC2, 0xC1, 10, 10, 20, 20));
    gui.windows.push(GuestWindow { visible: false, ..child(0xC3, 0xB1, 0, 0, 50, 50) });
    gui.windows.push(GuestWindow { region: Some(Region::from_rect(Rect::new(0, 0, 100, 100))), ..popup(0xB2, 250, 250, 400, 300) });
    gui.windows.push(GuestWindow { ex_style: WS_EX_LAYERED | WS_EX_TRANSPARENT, ..popup(0xB3, 300, 120, 200, 60) });
    gui.windows.push(GuestWindow { minimized: true, ..popup(0xB4, 0, 0, 50, 50) });
    let hits = hits(&gui);
    assert_eq!(hits.iter().map(|h| h.hwnd).collect::<Vec<_>>(), [0xB1, 0xB2, 0xB3], "those on show");
    let at = |index: usize, x, y| hits[index].at(x, y);
    assert_eq!(at(1, 260, 260), Some(0xB2), "inside its region");
    assert_eq!(at(1, 580, 480), None, "outside it");
    assert_eq!(at(0, 580, 480), Some(0xB1));
    assert_eq!(at(0, 500, 370), Some(0xC1), "its child");
    assert_eq!(at(0, 465, 365), Some(0xC2), "the child's child");
    assert_eq!(at(0, 210, 210), Some(0xB1), "not a hidden child");
    assert_eq!(at(2, 400, 170), None, "layered, WS_EX_TRANSPARENT: the mouse goes through");
    gui.window_mut(0xC1).unwrap().disabled = true;
    assert_eq!(super::hits(&gui)[0].at(500, 370), Some(0xB1), "a disabled child is passed over");
}

/// #1860: a DPI-stretched program's windows are in the desktop's order
/// where the desktop draws them (physical), and another program's
/// WindowFromPoint finds them there; a stretched asker's point is mapped
/// to the screen first.
#[test]
fn a_stretched_programs_windows_are_where_they_are_drawn() {
    crate::win32::dpi::set_system_dpi(120);
    let stretched = crate::win32::ApiContext::default();
    let asker = crate::win32::ApiContext::default();
    let (s, a) = kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
    stretched.shared.borrow_mut().pid = s;
    asker.shared.borrow_mut().pid = a;
    asker.shared.borrow_mut().gui.ext.get_mut::<crate::win32::dpi::ProcessDpi>().set_aware();
    stretched.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: 0x10, visible: true, x: 100, y: 100, width: 200, height: 100, ..Default::default() });
    publish(&stretched);
    assert_eq!(kobj::with(|k| k.stack.find(0x10)).map(|(_, e)| e.rect), Some((125, 125, 250, 125)), "logical (100, 100) 200 x 100 at 125 %");
    assert_eq!(other_at(&asker, 125, 125), 0x10);
    assert_eq!(other_at(&asker, 374, 249), 0x10);
    assert_eq!(other_at(&asker, 124, 125), 0);
    assert_eq!(other_at(&asker, 375, 249), 0);
    // Another stretched program asks in its logical units.
    let other = crate::win32::ApiContext::default();
    other.shared.borrow_mut().pid = kobj::with(|k| k.new_pid(1, false));
    assert_eq!(other_at(&other, 299, 199), 0x10);
    assert_eq!(other_at(&other, 301, 201), 0);
    crate::win32::dpi::set_system_dpi(96);
    for ctx in [&stretched, &asker, &other] {
        let pid = ctx.shared.borrow().pid;
        kobj::with(|k| k.end(pid, 0));
    }
}

/// A process tells its windows (bottom to top, not children, not
/// message-only) once they changed; one that never had a window takes no
/// place among the programs.
#[test]
fn a_process_tells_its_top_level_windows_when_they_change() {
    use crate::win32::user::{HWND_MESSAGE, WS_CHILD, WS_EX_TOPMOST};
    let ctx = crate::win32::ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(1, false));
    ctx.shared.borrow_mut().pid = pid;
    publish(&ctx);
    assert!(!kobj::with(|k| k.stack.programs().contains(&pid)));
    {
        let mut shared = ctx.shared.borrow_mut();
        let windows = &mut shared.gui.windows;
        windows.push(GuestWindow { hwnd: 0x10, visible: true, x: 5, y: 6, width: 70, height: 80, ..Default::default() });
        windows.push(GuestWindow { hwnd: 0x11, parent: 0x10, style: WS_CHILD, visible: true, ..Default::default() });
        windows.push(GuestWindow { hwnd: 0x12, owner: HWND_MESSAGE, ..Default::default() });
        windows.push(GuestWindow { hwnd: 0x13, owner: 0x10, ex_style: WS_EX_TOPMOST, visible: true, disabled: true, ..Default::default() });
    }
    publish(&ctx);
    let order = kobj::with(|k| k.desktop_order());
    assert_eq!(order.iter().map(|&(p, e)| (p, e.hwnd)).collect::<Vec<_>>(), [(pid, 0x13), (pid, 0x10)]);
    assert_eq!(order[0].1, Entry { hwnd: 0x13, owner: 0x10, visible: true, topmost: true, ..Default::default() }, "disabled: not activatable");
    assert_eq!(order[1].1.rect, (5, 6, 70, 80));
    assert!(order[1].1.activatable && !order[1].1.activated);
    ctx.shared.borrow_mut().gui.window_mut(0x10).unwrap().minimized = true;
    publish(&ctx);
    assert!(kobj::with(|k| k.desktop_order())[1].1.minimized);
    kobj::with(|k| k.end(pid, 0));
}
