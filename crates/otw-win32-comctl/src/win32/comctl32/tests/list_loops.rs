//! #1696: a list view's own loops hand out the thread's other messages
//! while they run, as comctl32's do on Windows (ncmouse1600.c round
//! r1696, run 51351884421, the list view steps): its drag detection (an
//! item pressed with either button, or empty space) past the thread's
//! WH_MSGFILTER hook with MSGF_COMMCTRL_BEGINDRAG (0x4200), its marquee
//! with MSGF_COMMCTRL_DRAGSELECT (0x4202). A message posted to the
//! parent goes to the hook and then to the parent, one posted to the
//! thread to the hook alone, in the order they were posted; a timer due
//! comes when no input waits.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::RawInput;

/// The program's WH_MSGFILTER hook.
pub(super) const FILTER_PROC: u32 = 0x40_9900;

/// What a wait of a loop brings next.
pub(super) enum Brought {
    Posted(u32, u32),
    Input(RawInput),
}

/// The next of what the waits bring.
pub(super) fn bring(ctx: &ApiContext, brought: &mut std::collections::VecDeque<Brought>) {
    match brought.pop_front() {
        Some(Brought::Posted(hwnd, message)) => user::post(ctx, hwnd, message, 0, 0),
        Some(Brought::Input(event)) => ctx.shared.borrow_mut().gui.push_input(event),
        None => {}
    }
}

fn api(ctx: &ApiContext, program: &mut Program, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, program, "USER32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value
}

/// A list (icon view, three items) with the program's hook on the
/// thread, a desktop attached; a point of it on the screen.
fn hooked_list() -> (ApiContext, Program, u32) {
    let (ctx, mut program, list) = program_list(4, LVS_ICON);
    fill(&ctx, &mut program, list, &[("Name", 100)], &["one", "two", "three"]);
    program.take();
    program.host = true;
    let thread = program.current_thread();
    api(&ctx, &mut program, "SetWindowsHookExA", &[(-1i32) as u32, FILTER_PROC, 0, thread]);
    (ctx, program, list)
}

fn screen(ctx: &ApiContext, list: u32, (x, y): (i32, i32)) -> (i32, i32) {
    let shared = ctx.shared.borrow();
    let (cx, cy) = user::client_screen_origin(&shared.gui, list);
    (cx + x, cy + y)
}

/// WM_APP+1 posted to the parent, WM_APP+3 to the thread, WM_APP+2 to
/// the parent.
fn posts(ctx: &ApiContext, program: &Program) {
    user::post(ctx, PARENT, 0x8001, 1, 0);
    let thread = program.current_thread();
    ctx.shared.borrow_mut().gui.thread_posted.push_back((thread, crate::win32::GuestMessage { hwnd: 0, message: 0x8003, wparam: 3, lparam: 0 }));
    user::post(ctx, PARENT, 0x8002, 2, 0);
}

const HANDED: [&str; 5] = ["filter 4200 8001", "msg 8001", "filter 4200 8003", "filter 4200 8002", "msg 8002"];

#[test]
fn an_items_drag_detection_hands_out_the_threads_messages_past_the_hook() {
    for (button, down, code) in [(0u8, 0x0201, LVN_BEGINDRAG), (1, 0x0204, LVN_BEGINRDRAG)] {
        let (ctx, mut program, list) = hooked_list();
        let label = item_rects(&ctx, &mut program, list, 0).unwrap().text;
        let (x, y) = (label.left + 3, label.top + 3);
        let (sx, sy) = screen(&ctx, list, (x, y));
        posts(&ctx, &program);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.keys[1 + button as usize] = 0x80;
            shared.gui.push_input(RawInput::Move { x: sx + 2, y: sy });
            shared.gui.push_input(RawInput::Move { x: sx + 20, y: sy + 20 });
        }
        send(&ctx, &mut program, list, down, 1 << button, at(x, y));
        assert_eq!(program.loop_log, HANDED, "button {button}");
        assert!(program.take().iter().any(|s| s.0 == code as i32), "button {button}: dragged");
    }
}

#[test]
fn a_marquee_hands_out_the_threads_messages_and_timers_past_the_hook() {
    let (ctx, mut program, list) = hooked_list();
    let (mut cw, mut ch) = (0, 0);
    if let Some(w) = ctx.shared.borrow().gui.window(list) {
        (cw, ch) = user::client_size(w);
    }
    let (x, y) = (cw - 40, ch - 40);
    let (sx, sy) = screen(&ctx, list, (x, y));
    // (Posted before the press: the drag detection's; the timer, due,
    // and what is posted while the marquee waits: the marquee's.)
    posts(&ctx, &program);
    // (A minute's timer, due now: it comes once.)
    api(&ctx, &mut program, "SetTimer", &[PARENT, 7, 60_000, 0]);
    if let Some(timer) = ctx.shared.borrow_mut().gui.timers.iter_mut().find(|t| t.hwnd == PARENT && t.id == 7) {
        timer.due = 0;
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.keys[1] = 0x80;
        shared.gui.push_input(RawInput::Move { x: sx - 30, y: sy - 30 });
    }
    let brought = [Brought::Posted(PARENT, 0x8005), Brought::Input(RawInput::Button { x: sx - 30, y: sy - 30, button: 0, down: false })];
    program.on_wait = Some((ctx.clone(), brought.into_iter().collect()));
    send(&ctx, &mut program, list, 0x0201, 1, at(x, y));
    program.on_wait = None;
    api(&ctx, &mut program, "KillTimer", &[PARENT, 7]);
    let mut wanted: Vec<&str> = HANDED.to_vec();
    // (The list's own WM_PAINT, its marquee begun, goes past the hook too.)
    wanted.extend(["filter 4202 f", "filter 4202 113", "msg 113", "filter 4202 8005", "msg 8005"]);
    assert_eq!(program.loop_log, wanted);
}
