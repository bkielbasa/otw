//! Tests of the mouse buttons' and the lock keys' state the program in
//! front reads, replaying what Windows gave (windows-oracle keys2088.c,
//! its first round and round 2097, #2097).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::GuestWindow;
use super::keyboard_tests::Keyboard;
use super::windowpos_tests::{PROGRAM_PROC, Program};

/// The program in front: its main window 0x10 active, with the focus.
fn in_front() -> (ApiContext, Program) {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.classes.push(crate::win32::GuestClass { name: "Main".into(), ..Default::default() });
        shared.gui.windows.push(GuestWindow { hwnd: 0x10, class: "Main".into(), wndproc: PROGRAM_PROC, visible: true, width: 400, height: 300, ..Default::default() });
    }
    let mut program = Program::default();
    activate(&ctx, &mut program, 0x10, 1);
    assert_eq!(crate::win32::foreground::current().pid, ctx.shared.borrow().pid);
    (ctx, program)
}

fn key_state(ctx: &ApiContext, program: &mut Program, vk: u32) -> u32 {
    dispatch(ctx, program, &ImportName::ByName("GetKeyState".into()), &[vk], 0).unwrap().value & 0xFFFF
}

fn async_key_state(ctx: &ApiContext, program: &mut Program, vk: u32) -> u32 {
    dispatch(ctx, program, &ImportName::ByName("GetAsyncKeyState".into()), &[vk], 0).unwrap().value & 0xFFFF
}

fn keyboard_byte(ctx: &ApiContext, program: &mut Program, vk: usize) -> u8 {
    dispatch(ctx, program, &ImportName::ByName("GetKeyboardState".into()), &[0x2000], 0).unwrap();
    program.memory().read_bytes(0x2000, 256).unwrap()[vk]
}

/// Takes every message waiting, as keys2088.c's `p`.
fn take_all(ctx: &ApiContext, program: &mut Program) {
    while fetch_message(ctx, program, 0, 0, 0, true, false).is_some() {}
}

/// A button pressed and let go over the program in front, as the desktop
/// tells of it and gives it the input: GetKeyState is as it was until the
/// button's message is taken (at once and after a PeekMessage
/// PM_NOREMOVE), then down with its toggle flipped; let go, down until
/// the up is taken, then up with the toggle on; GetAsyncKeyState the
/// keyboard's at once, its pressed bit to the first call. keys2088.c,
/// the left button (first round) and the right (round 2097):
/// `R A r ... lbutton 0000 | ... as ... lbutton 8001`, `R A n ... 0000`,
/// `R A p ... FF81` (A.LBD), then `R A r ... FF81`, `R A p ... 0001`.
#[test]
fn the_program_in_front_reads_a_button_as_of_its_message_taken() {
    for (button, vk, flag) in [(0u8, 0x01u32, 1u8), (1, 0x02, 2)] {
        let _keyboard = Keyboard::new();
        let (ctx, mut program) = in_front();
        crate::win32::keystate::held::buttons(0);
        crate::win32::keystate::held::buttons(flag);
        ctx.shared.borrow_mut().gui.push_input(RawInput::Button { x: 100, y: 100, button, down: true });
        assert_eq!(key_state(&ctx, &mut program, vk), 0, "A R: {vk:#x} 0000");
        assert_eq!(async_key_state(&ctx, &mut program, vk), 0x8001, "as 8001");
        let peeked = fetch_message(&ctx, &mut program, 0, 0, 0, false, false).map(|m| m.message);
        assert_eq!(peeked, Some([WM_LBUTTONDOWN, WM_RBUTTONDOWN][button as usize]), "PM_NOREMOVE: its message there");
        assert_eq!((key_state(&ctx, &mut program, vk), keyboard_byte(&ctx, &mut program, vk as usize)), (0, 0), "A N: 0000, kb 00");
        assert_eq!(async_key_state(&ctx, &mut program, vk), 0x8000);
        take_all(&ctx, &mut program);
        assert_eq!((key_state(&ctx, &mut program, vk), keyboard_byte(&ctx, &mut program, vk as usize)), (0xFF81, 0x81), "A P: FF81");
        crate::win32::keystate::held::buttons(0);
        ctx.shared.borrow_mut().gui.push_input(RawInput::Button { x: 100, y: 100, button, down: false });
        assert_eq!(key_state(&ctx, &mut program, vk), 0xFF81, "A R: still down");
        assert_eq!(async_key_state(&ctx, &mut program, vk), 0, "as 0000");
        take_all(&ctx, &mut program);
        assert_eq!(key_state(&ctx, &mut program, vk), 0x0001, "A P: 0001");
    }
}

/// Caps Lock pressed and let go over the program in front (keys2088.c,
/// first round): caps 0000 at once and after PM_NOREMOVE, 0001 once it
/// took the WM_KEYDOWN, whatever the keyboard's lights; a process not in
/// front reads 0001 at once (C). Num Lock and Scroll Lock the same
/// (round 2097: A's num and scroll 0001 after taking theirs).
#[test]
fn the_program_in_front_reads_a_lock_keys_toggle_as_of_its_message_taken() {
    let _keyboard = Keyboard::new();
    let (ctx, mut program) = in_front();
    for vk in [0x14, 0x90, 0x91] {
        for down in [true, false] {
            crate::win32::keystate::held::pressed(vk, down);
            ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk, down, ch: None, origin: None, given: None });
        }
    }
    assert_eq!(key_state(&ctx, &mut program, 0x14), 0, "A r: caps 0000");
    let _ = fetch_message(&ctx, &mut program, 0, 0, 0, false, false);
    assert_eq!((key_state(&ctx, &mut program, 0x14), keyboard_byte(&ctx, &mut program, 0x14)), (0, 0), "A n: caps 0000");
    take_all(&ctx, &mut program);
    for vk in [0x14, 0x90, 0x91] {
        assert_eq!((key_state(&ctx, &mut program, vk), keyboard_byte(&ctx, &mut program, vk as usize)), (0x0001, 0x01), "A p: {vk:#x} 0001");
    }
    // A second program, not in front, reads the keyboard's at once.
    let (other, mut other_program) = (ApiContext::default(), Program::default());
    other.shared.borrow_mut().pid = ctx.shared.borrow().pid + 1;
    crate::win32::keystate::held::pressed(0x14, true);
    crate::win32::keystate::held::pressed(0x14, false);
    assert_eq!(key_state(&other, &mut other_program, 0x14), 0, "C r: caps 0000 (pressed twice)");
    assert_eq!(key_state(&ctx, &mut program, 0x14), 0x0001, "A r: its own, 0001, until it takes the press");
}

/// A button's release made a message (by a PeekMessage that did not take
/// it) ends the held loops of OTW's own as its routing did before
/// (9ca84f039), though GetKeyState still says the button is down.
#[test]
fn a_release_waiting_in_the_queue_ends_a_held_button_for_the_modal_loops() {
    let _keyboard = Keyboard::new();
    let (ctx, mut program) = in_front();
    ctx.shared.borrow_mut().gui.push_input(RawInput::Button { x: 100, y: 100, button: 0, down: true });
    take_all(&ctx, &mut program);
    assert!(!super::rawinput::left_button_up(&ctx.shared.borrow().gui));
    // (Made a message by a PeekMessage for other messages: queued.)
    assert!(route_input(&ctx, &mut program, RawInput::Button { x: 100, y: 100, button: 0, down: false }));
    assert_eq!(key_state(&ctx, &mut program, 0x01), 0xFF81, "not taken yet");
    assert!(super::rawinput::left_button_up(&ctx.shared.borrow().gui), "its release waits");
}

/// A window destroyed with a button's messages still queued: they go
/// with it, and GetKeyState follows them (no button left down).
#[test]
fn a_buttons_messages_gone_with_their_window_still_let_it_go() {
    let _keyboard = Keyboard::new();
    let (ctx, mut program) = in_front();
    ctx.shared.borrow_mut().gui.push_input(RawInput::Button { x: 100, y: 100, button: 0, down: true });
    take_all(&ctx, &mut program);
    assert!(route_input(&ctx, &mut program, RawInput::Button { x: 100, y: 100, button: 0, down: false }));
    assert_eq!(key_state(&ctx, &mut program, 0x01), 0xFF81);
    super::destroy::forget_messages(&mut ctx.shared.borrow_mut().gui, 0x10);
    assert_eq!(key_state(&ctx, &mut program, 0x01), 0x0001);
}
