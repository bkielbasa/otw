//! Tests of the key state a program reads when it is not the one typed
//! to, replaying what Windows gave (windows-oracle keys2088.c, #2088).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::GuestWindow;
use super::keyboard_tests::Keyboard;
use super::windowpos_tests::{PROGRAM_PROC, Program};

const ORACLE: &str = include_str!("testdata/keys2088-windows.txt");

/// A program's main window 0x10 with the focus.
fn program() -> (ApiContext, Program) {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.classes.push(crate::win32::GuestClass { name: "Main".into(), ..Default::default() });
        shared.gui.windows.push(GuestWindow { hwnd: 0x10, class: "Main".into(), wndproc: PROGRAM_PROC, visible: true, width: 400, height: 300, ..Default::default() });
        shared.gui.active_hwnd = 0x10;
        shared.gui.focus_hwnd = 0x10;
    }
    (ctx, Program::default())
}

fn call(ctx: &ApiContext, program: &mut Program, name: &str, args: &[u32]) -> u32 {
    dispatch(ctx, program, &ImportName::ByName(name.into()), args, 0).unwrap().value
}

/// keys2088.c's second process (C: a window it showed without taking the
/// foreground, never a key for it): each of its reads, GetKeyState's
/// value and GetKeyboardState's byte of Ctrl, the left Ctrl, Shift, K and
/// the left button, is the keyboard's as SendInput left it, read at once
/// (no message), toggle bits too. (Caps Lock's toggle is the session's
/// lights, `set_lock_toggles`, not replayed here.)
#[test]
fn a_program_not_in_front_reads_the_keyboard_in_get_key_state_as_on_windows() {
    let _keyboard = Keyboard::new();
    let (ctx, mut program) = program();
    crate::win32::foreground::set_by_user(0, 0);
    let read: [(usize, u32); 5] = [(0, 0x11), (1, 0xA2), (2, 0x10), (3, 0x4B), (5, 0x01)];
    let mut reads = 0;
    for line in ORACLE.lines() {
        if let Some(sent) = line.strip_prefix("-- SendInput left button ") {
            crate::win32::keystate::held::buttons(u8::from(sent.starts_with("down")));
        } else if let Some(sent) = line.strip_prefix("-- SendInput ") {
            let words: Vec<&str> = sent.split(' ').collect();
            crate::win32::keystate::held::pressed(u32::from_str_radix(words[0], 16).unwrap(), words[1] == "down:");
        } else if let Some(rest) = line.strip_prefix("R C ") {
            let parts: Vec<&str> = rest.split(" | ").collect();
            let column = |part: &str, skip: usize| -> Vec<u32> { part.split(' ').skip(skip).collect::<Vec<_>>().chunks(2).map(|c| u32::from_str_radix(c[1], 16).unwrap()).collect() };
            let (ks, kb) = (column(parts[0], 2), column(parts[1], 1));
            call(&ctx, &mut program, "GetKeyboardState", &[0x2000]);
            let bytes = program.memory().read_bytes(0x2000, 256).unwrap();
            for (at, vk) in read {
                let state = call(&ctx, &mut program, "GetKeyState", &[vk]) & 0xFFFF;
                assert_eq!((state, u32::from(bytes[vk as usize])), (ks[at], kb[at]), "vk {vk:#x}: {line}");
            }
            reads += 1;
        }
    }
    assert!(reads > 20, "{reads}");
}

/// keys2088.c's B: K went down for its window, then A took the foreground
/// and Ctrl went down for A. B, its K-down not taken yet, read K and Ctrl
/// up (its own state); once it took the K-down, the keyboard's: both down.
#[test]
fn a_program_not_in_front_reads_its_own_keys_until_its_key_input_is_taken() {
    let _keyboard = Keyboard::new();
    let (ctx, mut program) = program();
    let key_down = |ctx: &ApiContext, program: &mut Program, vk: u32| call(ctx, program, "GetKeyState", &[vk]) & 0x8000 != 0;
    crate::win32::keystate::held::pressed(0x4B, true);
    ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk: 0x4B, down: true, ch: None, origin: None, given: None });
    deactivate_program(&ctx, &mut program);
    crate::win32::foreground::set_by_user(0, 0);
    crate::win32::keystate::held::pressed(0xA2, true);
    assert_eq!((key_down(&ctx, &mut program, 0x4B), key_down(&ctx, &mut program, 0x11)), (false, false), "B r: k 0000, ctrl 0001");
    while fetch_message(&ctx, &mut program, 0, 0, 0, true, false).is_some() {}
    assert_eq!((key_down(&ctx, &mut program, 0x4B), key_down(&ctx, &mut program, 0x11)), (true, true), "B p: k FF81, ctrl FF80");
    // Its GetKeyboardState too.
    call(&ctx, &mut program, "GetKeyboardState", &[0x2000]);
    let bytes = program.memory().read_bytes(0x2000, 256).unwrap();
    assert_eq!((bytes[0x4B] & 0x80, bytes[0x11] & 0x80), (0x80, 0x80));
}

/// The program in front reads its keys as of the messages it took
/// (keys2088.c's A: Ctrl down, not taken, is up for GetKeyState), and
/// GetAsyncKeyState the keyboard's, its pressed bit to the first caller.
#[test]
fn the_program_in_front_reads_the_messages_taken_and_the_keyboard_async() {
    let _keyboard = Keyboard::new();
    let (ctx, mut program) = program();
    activate(&ctx, &mut program, 0x10, 1);
    assert_eq!(crate::win32::foreground::current().pid, ctx.shared.borrow().pid);
    crate::win32::keystate::held::pressed(0xA2, true);
    ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk: 0xA2, down: true, ch: None, origin: None, given: None });
    assert_eq!(call(&ctx, &mut program, "GetKeyState", &[0x11]) & 0x8000, 0, "A r: ctrl 0000");
    assert_eq!(call(&ctx, &mut program, "GetAsyncKeyState", &[0x11]), 0xFFFF_8001, "A r: async ctrl 8001");
    assert_eq!(call(&ctx, &mut program, "GetAsyncKeyState", &[0x11]), 0xFFFF_8000);
    while fetch_message(&ctx, &mut program, 0, 0, 0, true, false).is_some() {}
    assert_eq!(call(&ctx, &mut program, "GetKeyState", &[0x11]) & 0xFFFF, 0xFF81, "A p: ctrl FF81");
}

/// The headless runner's script: a `k` queues a key's press and release
/// at once; the keyboard has them as the program takes each from its
/// input, so a program not in front reads the key down between them.
#[test]
fn the_scripts_keys_are_the_keyboards_as_the_program_takes_them() {
    let _keyboard = Keyboard::new();
    let (ctx, _program) = program();
    crate::win32::keystate::held::fed_by_script();
    for down in [true, false] {
        ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk: 0x11, down, ch: None, origin: None, given: None });
    }
    let ctrl = || crate::win32::keystate::held::now().map(|held| held.keys[0x11] & 0x80);
    assert_eq!(ctrl(), None, "queued, not delivered");
    assert!(take_input(&ctx).is_some());
    assert_eq!(ctrl(), Some(0x80), "the press delivered");
    assert!(take_input(&ctx).is_some());
    assert_eq!(ctrl(), Some(0), "the release delivered");
}
