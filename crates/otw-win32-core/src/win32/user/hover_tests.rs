//! Tests of themed client edges, TrackMouseEvent and hovering.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::GuestWindow;
use super::windowpos_tests::DefProgram;
use super::minimize_tests::framed_window;

#[test]
fn a_themed_programs_client_edges_are_the_themes_field_border_and_show_the_focus() {
    // #480: a program using comctl32 6 draws edit boxes' (and lists')
    // client edges in the theme: a light outline, the accent while the
    // control has the focus; others keep the classic grey line.
    use crate::win32::theme as look;
    for themed in [false, true] {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        ctx.shared.borrow_mut().uxtheme.themed = themed;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, visible: true, width: 200, height: 100, ..Default::default() });
        for (hwnd, y) in [(0x30, 10), (0x31, 40)] {
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
                hwnd,
                parent: 0x20,
                class: "Edit".into(),
                style: WS_CHILD | WS_VISIBLE,
                ex_style: WS_EX_CLIENTEDGE,
                x: 10,
                y,
                width: 100,
                height: 20,
                visible: true,
                ..Default::default()
            });
        }
        focus_window(&ctx, &mut memory, 0x30);
        assert_eq!(ctx.shared.borrow().gui.window(0x30).unwrap().nc_dirty, themed, "drawn again to show the focus");
        for hwnd in [0x30, 0x31] {
            paint_nc(&mut ctx.shared.borrow_mut(), hwnd);
        }
        let top = |ctx: &ApiContext, x: i32, y: i32| ctx.shared.borrow().gdi.surfaces.get(&0x20).unwrap().get(x, y);
        if themed {
            assert_eq!(top(&ctx, 50, 10), Some(crate::win32::theme::accent()), "focused");
            assert_eq!(top(&ctx, 50, 40), Some(look::LINE), "not focused");
            assert_eq!(top(&ctx, 50, 41), Some(look::FIELD), "the inner line");
            // The focus moves: both frames are drawn again.
            ctx.shared.borrow_mut().gui.window_mut(0x30).unwrap().nc_dirty = false;
            focus_window(&ctx, &mut memory, 0x31);
            assert!(ctx.shared.borrow().gui.window(0x30).unwrap().nc_dirty);
            assert!(ctx.shared.borrow().gui.window(0x31).unwrap().nc_dirty);
            for hwnd in [0x30, 0x31] {
                paint_nc(&mut ctx.shared.borrow_mut(), hwnd);
            }
            assert_eq!(top(&ctx, 50, 10), Some(look::LINE));
            assert_eq!(top(&ctx, 50, 40), Some(crate::win32::theme::accent()));
            ctx.shared.borrow_mut().gui.window_mut(0x30).unwrap().disabled = true;
            paint_nc(&mut ctx.shared.borrow_mut(), 0x30);
            assert_eq!(top(&ctx, 50, 10), Some(look::LINE_DISABLED));
        } else {
            assert_eq!(top(&ctx, 50, 10), Some(0x7A7A7A), "classic, focused or not");
            assert_eq!(top(&ctx, 50, 40), Some(0x7A7A7A));
        }
    }
}

/// #729: RealChildWindowFromPoint skips hidden children (not disabled or
/// WS_EX_TRANSPARENT ones, #2710), ChildWindowFromPoint does not, and
/// ChildWindowFromPointEx does what its flags say. Notepad++ keeps
/// hidden dialogs and editors at (0, 0) of its main window and gives a
/// toolbar tip's text only when RealChildWindowFromPoint finds its
/// rebar under the pointer.
#[test]
fn real_child_window_from_point_skips_hidden_children() {
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x40, visible: true, width: 400, height: 300, ..Default::default() });
        for (hwnd, visible, disabled, ex_style, width) in [(0x41, true, false, 0, 400), (0x42, false, false, 0, 200), (0x43, true, true, crate::win32::see_through::WS_EX_TRANSPARENT, 100)] {
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd, parent: 0x40, style: WS_CHILD | if visible { WS_VISIBLE } else { 0 }, visible, disabled, ex_style, width, height: 30, ..Default::default() });
        }
    }
    let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, memory, "USER32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).map(|o| o.value);
    assert_eq!(call(&mut memory, "ChildWindowFromPoint", &[0x40, 10, 10]), Some(0x43), "the topmost, whatever it is");
    assert_eq!(call(&mut memory, "RealChildWindowFromPoint", &[0x40, 10, 10]), Some(0x43), "neither disabled nor transparent matters");
    assert_eq!(call(&mut memory, "RealChildWindowFromPoint", &[0x40, 150, 10]), Some(0x41), "the hidden one skipped");
    assert_eq!(call(&mut memory, "RealChildWindowFromPoint", &[0x40, 10, 100]), Some(0x40), "no child there: the parent");
    assert_eq!(call(&mut memory, "RealChildWindowFromPoint", &[0x40, 10, 400]), Some(0), "outside it");
    assert_eq!(call(&mut memory, "ChildWindowFromPointEx", &[0x40, 150, 10, CWP_SKIPDISABLED]), Some(0x42));
    assert_eq!(call(&mut memory, "ChildWindowFromPointEx", &[0x40, 10, 10, CWP_SKIPDISABLED | CWP_SKIPINVISIBLE]), Some(0x41));
}

#[test]
fn track_mouse_event_posts_mouse_leave_once_the_pointer_is_elsewhere() {
    // WinForms' buttons ask TrackMouseEvent(TME_LEAVE) when the pointer
    // comes over them and draw themselves "hot" until WM_MOUSELEAVE:
    // without it a themed button stayed hot after the pointer left
    // (#480).
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    for hwnd in [0x30, 0x31] {
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, visible: true, width: 50, height: 20, ..Default::default() });
    }
    let track = |memory: &mut crate::win32::nt6::testing::Sparse, flags: u32, hwnd: u32| {
        memory.write_u32(0x100, 16).unwrap();
        memory.write_u32(0x104, flags).unwrap();
        memory.write_u32(0x108, hwnd).unwrap();
        track_mouse_event(&ctx, memory, 0x100)
    };
    assert_eq!(track(&mut memory, 2, 0x30), 1);
    let leaves = |ctx: &ApiContext| ctx.shared.borrow().gui.queue.iter().filter(|m| m.message == WM_MOUSELEAVE).map(|m| m.hwnd).collect::<Vec<_>>();
    mouse_left(&mut ctx.shared.borrow_mut().gui, 0x30, true);
    assert_eq!(leaves(&ctx), [], "still over it");
    // TME_QUERY.
    assert_eq!(track(&mut memory, 0x4000_0000, 0), 1);
    assert_eq!((memory.read_u32(0x104), memory.read_u32(0x108)), (Some(2), Some(0x30)));
    mouse_left(&mut ctx.shared.borrow_mut().gui, 0x31, true);
    assert_eq!(leaves(&ctx), [0x30], "left for another window");
    mouse_left(&mut ctx.shared.borrow_mut().gui, 0x20, true);
    assert_eq!(leaves(&ctx), [0x30], "once");
    // Over its frame counts as leaving; TME_CANCEL stops the watch.
    track(&mut memory, 2, 0x31);
    mouse_left(&mut ctx.shared.borrow_mut().gui, 0x31, false);
    assert_eq!(leaves(&ctx), [0x30, 0x31]);
    track(&mut memory, 2, 0x30);
    track(&mut memory, 0x8000_0002, 0x30);
    mouse_left(&mut ctx.shared.borrow_mut().gui, 0x31, true);
    assert_eq!(leaves(&ctx), [0x30, 0x31], "cancelled");
    assert_eq!(track(&mut memory, 2, 0x99), 0, "no such window");
}

/// The messages of `kinds` waiting in the program's queue.
pub(super) fn queued(ctx: &ApiContext, kinds: &[u32]) -> Vec<(u32, u32)> {
    ctx.shared.borrow().gui.queue.iter().filter(|m| kinds.contains(&m.message)).map(|m| (m.hwnd, m.message)).collect()
}

/// TrackMouseEvent with a TRACKMOUSEEVENT at 0x100 (32-bit layout).
fn track_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, flags: u32, hwnd: u32, time: u32) -> u32 {
    memory.write_u32(0x100, 16).unwrap();
    memory.write_u32(0x104, flags).unwrap();
    memory.write_u32(0x108, hwnd).unwrap();
    memory.write_u32(0x10C, time).unwrap();
    track_mouse_event(ctx, memory, 0x100)
}

const LEAVES: [u32; 2] = [WM_MOUSELEAVE, WM_NCMOUSELEAVE];

#[test]
fn a_non_client_watch_ends_off_the_frame_with_wm_ncmouseleave() {
    // #699: Firefox draws its caption buttons itself and watches its
    // frame (TME_LEAVE | TME_NONCLIENT): it hears WM_NCMOUSELEAVE once
    // the pointer is off the frame, its own client area included.
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    for hwnd in [0x30, 0x31] {
        ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd, visible: true, width: 50, height: 20, ..Default::default() });
    }
    assert_eq!(track_at(&ctx, &mut memory, 0x12, 0x30, 0), 1);
    mouse_left(&mut ctx.shared.borrow_mut().gui, 0x30, false);
    assert_eq!(queued(&ctx, &LEAVES), [], "still on its frame");
    // TME_QUERY tells the non-client watch.
    assert_eq!(track_at(&ctx, &mut memory, 0x4000_0000, 0, 0), 1);
    assert_eq!((memory.read_u32(0x104), memory.read_u32(0x108)), (Some(0x12), Some(0x30)));
    mouse_left(&mut ctx.shared.borrow_mut().gui, 0x30, true);
    assert_eq!(queued(&ctx, &LEAVES), [(0x30, WM_NCMOUSELEAVE)], "into its client area");
    // Both watches at once: the pointer leaving the program ends both.
    ctx.shared.borrow_mut().gui.queue.clear();
    track_at(&ctx, &mut memory, 0x02, 0x30, 0);
    track_at(&ctx, &mut memory, 0x12, 0x31, 0);
    assert!(pointer_left_program(&mut ctx.shared.borrow_mut().gui));
    assert_eq!(queued(&ctx, &LEAVES), [(0x30, WM_MOUSELEAVE), (0x31, WM_NCMOUSELEAVE)]);
    assert!(!pointer_left_program(&mut ctx.shared.borrow_mut().gui), "once");
    // TME_CANCEL of the non-client watch leaves the client one.
    ctx.shared.borrow_mut().gui.queue.clear();
    ctx.shared.borrow_mut().gui.pointer_over = None;
    track_at(&ctx, &mut memory, 0x02, 0x30, 0);
    track_at(&ctx, &mut memory, 0x12, 0x30, 0);
    track_at(&ctx, &mut memory, 0x8000_0012, 0x30, 0);
    assert!(pointer_left_program(&mut ctx.shared.borrow_mut().gui));
    assert_eq!(queued(&ctx, &LEAVES), [(0x30, WM_MOUSELEAVE)]);
}

#[test]
fn the_pointer_leaving_for_the_shell_or_another_program_ends_the_watch() {
    // #699: the desktop tells a program when the pointer leaves its
    // windows for the taskbar, the desktop or another program's window;
    // the program's watched window gets WM_MOUSELEAVE, as on Windows.
    let ctx = ApiContext::default();
    framed_window(&ctx);
    let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 0 };
    assert!(route_input(&ctx, &mut program, RawInput::Move { x: 400, y: 300 }));
    assert_eq!(ctx.shared.borrow().gui.pointer_over, Some((0x10, HTCLIENT)));
    assert_eq!(track_at(&ctx, &mut program, 0x02, 0x10, 0), 1);
    assert_eq!(queued(&ctx, &LEAVES), [], "the pointer is over it");
    // Moves not yet routed are dropped: they would bring it back.
    ctx.shared.borrow_mut().gui.input.push_back(RawInput::Move { x: 410, y: 300 });
    ctx.shared.borrow_mut().gui.input.push_back(RawInput::Key { vk: 0x41, down: true, ch: None, origin: None, given: None });
    assert!(pointer_left_program(&mut ctx.shared.borrow_mut().gui));
    assert_eq!(queued(&ctx, &LEAVES), [(0x10, WM_MOUSELEAVE)]);
    assert_eq!(ctx.shared.borrow().gui.input, [RawInput::Key { vk: 0x41, down: true, ch: None, origin: None, given: None }]);
    // A WM_MOUSEMOVE the program takes only now asks again: the
    // pointer is elsewhere, so the leave comes at once.
    ctx.shared.borrow_mut().gui.queue.clear();
    ctx.shared.borrow_mut().gui.input.clear();
    assert_eq!(track_at(&ctx, &mut program, 0x02, 0x10, 0), 1);
    assert_eq!(queued(&ctx, &LEAVES), [(0x10, WM_MOUSELEAVE)]);
    assert_eq!(ctx.shared.borrow().gui.mouse_leave, 0, "nothing watched");
    // Back over it: watched again; a move over none of the program's
    // windows (the desktop under it) ends the watch too.
    ctx.shared.borrow_mut().gui.queue.clear();
    assert!(route_input(&ctx, &mut program, RawInput::Move { x: 400, y: 300 }));
    track_at(&ctx, &mut program, 0x02, 0x10, 0);
    assert_eq!(ctx.shared.borrow().gui.mouse_leave, 0x10);
    assert!(!route_input(&ctx, &mut program, RawInput::Move { x: 5, y: 5 }));
    assert_eq!(queued(&ctx, &LEAVES), [(0x10, WM_MOUSELEAVE)]);
}

#[test]
fn a_window_minimized_or_hidden_under_the_pointer_hears_it_left() {
    // #699: Firefox's minimize button stayed drawn under the pointer
    // after the window was restored: the window went from under the
    // pointer without a WM_MOUSELEAVE.
    let ctx = ApiContext::default();
    framed_window(&ctx);
    let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 0 };
    route_input(&ctx, &mut program, RawInput::Move { x: 400, y: 300 });
    track_at(&ctx, &mut program, 0x02, 0x10, 0);
    ctx.shared.borrow_mut().gui.mouse_leave_nc = 0x10;
    show_window(&ctx, &mut program, 0x10, 6);
    assert_eq!(queued(&ctx, &LEAVES), [(0x10, WM_MOUSELEAVE), (0x10, WM_NCMOUSELEAVE)]);
    assert_eq!(ctx.shared.borrow().gui.pointer_over, Some((0, 0)));
    // Hidden: the same.
    ctx.shared.borrow_mut().gui.queue.clear();
    show_window(&ctx, &mut program, 0x10, 9);
    ctx.shared.borrow_mut().gui.pointer_over = None;
    track_at(&ctx, &mut program, 0x02, 0x10, 0);
    show_window(&ctx, &mut program, 0x10, 0);
    assert_eq!(queued(&ctx, &LEAVES), [(0x10, WM_MOUSELEAVE)]);
}

#[test]
fn a_pointer_resting_on_a_tracked_window_brings_wm_mousehover_once() {
    // TME_HOVER: WM_MOUSEHOVER (client coordinates) once the pointer
    // rests for the hover time; a move within the hover rectangle keeps
    // the wait, one past it starts it again; leaving ends it (#699).
    let ctx = ApiContext::default();
    framed_window(&ctx);
    let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 0 };
    route_input(&ctx, &mut program, RawInput::Move { x: 400, y: 300 });
    assert_eq!(track_at(&ctx, &mut program, 0x01, 0x10, 100), 1);
    // (Its WM_MOUSEMOVE taken.)
    ctx.shared.borrow_mut().gui.queue.clear();
    let hover = ctx.shared.borrow().gui.mouse_hover.expect("tracked");
    assert_eq!((hover.hwnd, hover.nonclient, hover.time, hover.at), (0x10, false, 100, (400, 300)));
    let due = hover.due;
    // The thread waiting for messages wakes then.
    assert_eq!(next_timer_due(&ctx.shared.borrow().gui, 0), Some(due));
    assert!(!messages_for(&ctx.shared.borrow().gui, due - 1, 0));
    assert!(messages_for(&ctx.shared.borrow().gui, due, 0));
    let take = |now| take_hover(&mut ctx.shared.borrow_mut().gui, now, 0, MessageFilter::default(), true);
    assert_eq!(take(due - 1), None);
    // A move within the rectangle: the same wait; past it: again.
    let now = due - 50;
    pointer_moved(&mut ctx.shared.borrow_mut().gui, 0x10, HTCLIENT, 402, 301, now);
    assert_eq!(ctx.shared.borrow().gui.mouse_hover.unwrap().due, due);
    pointer_moved(&mut ctx.shared.borrow_mut().gui, 0x10, HTCLIENT, 410, 305, now);
    let due = now + 100;
    assert_eq!(ctx.shared.borrow().gui.mouse_hover.unwrap().due, due);
    let (cx, cy) = client_screen_origin(&ctx.shared.borrow().gui, 0x10);
    let message = take(due).expect("hover");
    assert_eq!((message.hwnd, message.message, message.lparam), (0x10, WM_MOUSEHOVER, make_long(410 - cx, 305 - cy)));
    assert_eq!(take(due + 1000), None, "once");
    // Its non-client area: WM_NCMOUSEHOVER with the hit-test code and
    // the screen point; ended when the pointer goes elsewhere.
    pointer_moved(&mut ctx.shared.borrow_mut().gui, 0x10, HTCAPTION, 420, 45, now);
    // (As `route_input` keeps it.)
    ctx.shared.borrow_mut().gui.cursor = (420, 45);
    track_at(&ctx, &mut program, 0x11, 0x10, 0xFFFF_FFFF);
    let hover = ctx.shared.borrow().gui.mouse_hover.unwrap();
    assert_eq!((hover.nonclient, hover.time, hover.hit), (true, 400, HTCAPTION));
    let message = take(hover.due).expect("hover");
    assert_eq!((message.message, message.wparam, message.lparam), (WM_NCMOUSEHOVER, HTCAPTION as u32, make_long(420, 45)));
    track_at(&ctx, &mut program, 0x11, 0x10, 0xFFFF_FFFF);
    pointer_left_program(&mut ctx.shared.borrow_mut().gui);
    assert_eq!(ctx.shared.borrow().gui.mouse_hover, None);
}

#[test]
fn the_hover_rectangle_and_time_are_the_systems_and_a_program_may_set_them() {
    // #757: SPI_GETMOUSEHOVERWIDTH / HEIGHT / TIME gave 0 (WinForms'
    // ToolStrip times its tooltips by SystemInformation.MouseHoverTime;
    // a timer interval of 0 is an error). Windows' 4 x 4 and 400 ms.
    let ctx = ApiContext::default();
    framed_window(&ctx);
    let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 0 };
    let spi = |program: &mut DefProgram, action: u32, value: u32, data: u32| {
        dispatch(&ctx, &mut program.memory, &ImportName::ByName("SystemParametersInfoA".into()), &[action, value, data, 0], 0).map(|o| o.value)
    };
    for (action, want) in [(0x62, 4), (0x64, 4), (0x66, 400)] {
        program.memory.write_u32(0x2000, 0xAAAA).unwrap();
        assert_eq!(spi(&mut program, action, 0, 0x2000), Some(1));
        assert_eq!(program.memory.read_u32(0x2000), Some(want), "{action:#x}");
    }
    // HOVER_DEFAULT and 0 (as Wine takes it) are the system's time.
    route_input(&ctx, &mut program, RawInput::Move { x: 400, y: 300 });
    for asked in [0xFFFF_FFFF, 0] {
        track_at(&ctx, &mut program, 0x01, 0x10, asked);
        assert_eq!(ctx.shared.borrow().gui.mouse_hover.unwrap().time, 400);
    }
    // A program sets them (SPI_SETMOUSEHOVERTIME, WIDTH: uiParam).
    assert_eq!(spi(&mut program, 0x67, 1000, 0), Some(1));
    assert_eq!(spi(&mut program, 0x63, 20, 0), Some(1));
    spi(&mut program, 0x66, 0, 0x2000);
    assert_eq!(program.memory.read_u32(0x2000), Some(1000));
    track_at(&ctx, &mut program, 0x01, 0x10, 0xFFFF_FFFF);
    let hover = ctx.shared.borrow().gui.mouse_hover.unwrap();
    assert_eq!(hover.time, 1000);
    // Ten pixels across a 20-wide rectangle keep the wait; 2 down of
    // its 4 too, 3 not.
    pointer_moved(&mut ctx.shared.borrow_mut().gui, 0x10, HTCLIENT, hover.at.0 + 10, hover.at.1 + 2, hover.due - 10);
    assert_eq!(ctx.shared.borrow().gui.mouse_hover.unwrap().due, hover.due);
    pointer_moved(&mut ctx.shared.borrow_mut().gui, 0x10, HTCLIENT, hover.at.0, hover.at.1 + 3, hover.due - 10);
    assert_eq!(ctx.shared.borrow().gui.mouse_hover.unwrap().due, hover.due - 10 + 1000);
}
