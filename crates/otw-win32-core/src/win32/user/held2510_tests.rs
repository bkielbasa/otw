//! What a program does with the mouse the desktop gives it while a button
//! pressed on it is held and the pointer is outside its windows, over
//! another program's (#2510; Windows Server 2022 and 2025,
//! scripts/windows-oracle/capture2510.c, runs 52350542925 and 52351052093):
//! its window with the capture gets the moves and the release, and without
//! one no window does. The desktop so needs to know no captures.

#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::capture_tests::{call, context, program, TOP};
use super::*;

/// A point of the screen outside the program's window (100,100, 400 x 300).
const OUTSIDE: (i32, i32) = (700, 500);

fn button(at: (i32, i32), down: bool) -> RawInput {
    RawInput::Button { x: at.0, y: at.1, button: 0, down }
}

/// The mouse messages waiting, taken: window and message.
fn taken(ctx: &ApiContext) -> Vec<(u32, u32)> {
    let queue = core::mem::take(&mut ctx.shared.borrow_mut().gui.queue);
    queue.iter().filter(|m| (WM_MOUSEMOVE..=WM_MOUSEMOVE + 9).contains(&m.message)).map(|m| (m.hwnd, m.message)).collect()
}

#[test]
fn the_window_with_the_capture_gets_the_moves_and_the_release_outside() {
    let ctx = context(0x9000_0000);
    let mut program = program(&ctx);
    call(&mut program, "SetCapture", &[TOP]);
    let (x, y) = OUTSIDE;
    assert!(route_input(&ctx, &mut program, RawInput::Move { x, y }));
    assert!(route_input(&ctx, &mut program, button(OUTSIDE, false)));
    assert_eq!(taken(&ctx), [(TOP, WM_MOUSEMOVE), (TOP, WM_MOUSEMOVE + 2)]);
}

#[test]
fn without_a_capture_no_window_gets_them_and_the_button_is_up() {
    let ctx = context(0x9000_0000);
    let mut program = program(&ctx);
    route_input(&ctx, &mut program, button((300, 350), true));
    assert_eq!(taken(&ctx), [(TOP, WM_MOUSEMOVE + 1)]);
    assert_eq!(key_flags(&ctx.shared.borrow().gui), 1, "MK_LBUTTON");
    let (x, y) = OUTSIDE;
    assert!(!route_input(&ctx, &mut program, RawInput::Move { x, y }));
    assert!(!route_input(&ctx, &mut program, button(OUTSIDE, false)));
    assert_eq!(taken(&ctx), []);
    // (The moves it gets after say the button is up all the same: given to
    // the other program, the release left it down here.)
    assert_eq!(key_flags(&ctx.shared.borrow().gui), 0);
}

/// ReleaseCapture, or the window destroyed, the button still held.
#[test]
fn a_capture_let_go_ends_the_moves_outside() {
    for end in ["ReleaseCapture", "DestroyWindow"] {
        let ctx = context(0x9000_0000);
        let mut program = program(&ctx);
        call(&mut program, "SetCapture", &[TOP]);
        call(&mut program, end, &[TOP]);
        taken(&ctx);
        let (x, y) = OUTSIDE;
        assert!(!route_input(&ctx, &mut program, RawInput::Move { x, y }), "{end}");
        assert_eq!(taken(&ctx), [], "{end}");
    }
}
