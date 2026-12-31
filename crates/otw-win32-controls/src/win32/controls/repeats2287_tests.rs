//! Tests of a key-down's repeat count and previous-state bit, a key-up's
//! previous-state bit, Alt's messages as PM_NOREMOVE shows them and
//! GetAsyncKeyState after SendInput (#2287, #2577). They replay what
//! Windows gave (windows-oracle altmenu2286.c, parts `keys` and `more`,
//! `testdata/altmenu2286-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

struct Keyboard;
impl Keyboard {
    fn new() -> Self {
        crate::win32::keystate::held::forget();
        Keyboard
    }
}
impl Drop for Keyboard {
    fn drop(&mut self) {
        crate::win32::keystate::held::forget();
    }
}
const PROGRAM_PROC: u32 = 0x40_9000;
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
use crate::win32::nt6::testing::Sparse;
use crate::win32::GuestWindow;

const ORACLE: &str = include_str!("../testdata/altmenu2286-windows.txt");
const MSG: u32 = 0x2_A000;
const SEEN: u32 = 0x2_A080;
const INPUT: u32 = 0x2_A200;
const WINDOW: u32 = 0x10;
const EDIT: u32 = 0x12;
const UP: u32 = 0x1_0000;
const EXTENDED: u32 = 0x2_0000;
const UNICODE: u32 = 0x4_0000;
const ALT: u32 = 0xA4;
const CTRL: u32 = 0xA2;
const A: u32 = 0x41;

fn api(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &'static str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", crate::kernel::pe::ImportName::named(name), args, 0).map_or(0, |o| o.value)
}

/// The probe's window with the keyboard, and an EDIT in it.
fn window() -> ApiContext {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        shared.gui.classes.push(crate::win32::GuestClass { name: "Main".into(), ..Default::default() });
        shared.gui.windows.push(GuestWindow { hwnd: WINDOW, class: "Main".into(), wndproc: PROGRAM_PROC, style: 0x10CF_0000, visible: true, x: 100, y: 100, width: 400, height: 300, ..Default::default() });
        shared.gui.windows.push(GuestWindow { hwnd: EDIT, parent: WINDOW, class: "EDIT".into(), style: WS_CHILD | WS_VISIBLE, visible: true, width: 200, height: 20, ..Default::default() });
        shared.gui.active_hwnd = WINDOW;
        shared.gui.focus_hwnd = WINDOW;
    }
    let pid = ctx.shared.borrow().pid;
    crate::win32::foreground::set_by_user(pid, WINDOW);
    ctx
}

/// `key` (with [`UP`], [`EXTENDED`] and [`UNICODE`]) typed by SendInput.
fn send_key(ctx: &ApiContext, memory: &mut Sparse, key: u32) {
    let (size, at) = if memory.ptr_size() == 8 { (40, INPUT + 8) } else { (28, INPUT + 4) };
    let up = if key & UP != 0 { 2 } else { 0 };
    let (vk, scan, flags) = if key & UNICODE != 0 { (0, key as u16, 4 | up) } else { (key as u16, api(ctx, memory, "MapVirtualKeyA", &[key & 0xFF, 0]) as u16, u32::from(key & EXTENDED != 0) | up) };
    memory.write_bytes(INPUT, &[0; 40]).unwrap();
    memory.write_u32(INPUT, 1).unwrap();
    memory.write_bytes(at, &vk.to_le_bytes()).unwrap();
    memory.write_bytes(at + 2, &scan.to_le_bytes()).unwrap();
    memory.write_u32(at + 4, flags).unwrap();
    assert_eq!(api(ctx, memory, "SendInput", &[1, INPUT, size]), 1);
}

fn name(message: u32) -> &'static str {
    match message {
        WM_KEYDOWN => "WM_KEYDOWN",
        WM_KEYUP => "WM_KEYUP",
        WM_SYSKEYDOWN => "WM_SYSKEYDOWN",
        WM_SYSKEYUP => "WM_SYSKEYUP",
        WM_CHAR => "WM_CHAR",
        WM_SYSCHAR => "WM_SYSCHAR",
        _ => "other",
    }
}

fn message(memory: &mut Sparse, at: u32) -> (u32, u32, u32) {
    let step = if memory.ptr_size() == 8 { 8 } else { 4 };
    (memory.read_u32(at + step).unwrap(), memory.read_u32(at + 2 * step).unwrap(), memory.read_u32(at + 3 * step).unwrap())
}

/// The probe's `take`: each key and character message seen by PM_NOREMOVE,
/// then taken and translated, with GetAsyncKeyState of `vk`.
fn take(ctx: &ApiContext, memory: &mut Sparse, vk: u32) -> Vec<String> {
    let mut lines = Vec::new();
    while api(ctx, memory, "PeekMessageA", &[SEEN, 0, 0x100, 0x109, 0]) != 0 {
        assert_eq!(api(ctx, memory, "PeekMessageA", &[MSG, 0, 0x100, 0x109, 1]), 1);
        let (seen, taken) = (message(memory, SEEN), message(memory, MSG));
        let held = api(ctx, memory, "GetAsyncKeyState", &[vk]) & 0x8000;
        lines.push(format!("K: seen {} {:04x} {:08x} taken {} {:04x} {:08x} as {held:04X}", name(seen.0), seen.1, seen.2, name(taken.0), taken.1, taken.2));
        api(ctx, memory, "TranslateMessage", &[MSG]);
        assert!(lines.len() < 100);
    }
    lines
}

fn section(title: &str) -> Vec<&'static str> {
    let lines = ORACLE.lines().skip_while(|l| l.strip_prefix("## ") != Some(title)).skip(1);
    lines.take_while(|l| !l.starts_with('#')).collect()
}

/// Every key section kept: what was typed (all of it before the window
/// takes a message), and the key GetAsyncKeyState is asked of.
#[test]
fn key_messages_are_seen_taken_and_counted_as_on_windows() {
    let same = |c: char| UNICODE | c as u32;
    let sections: [(&str, &[u32], u32); 16] = [
        ("peek Alt", &[ALT, ALT | UP], 0x12),
        ("peek Alt+F", &[ALT, 0x46, 0x46 | UP, ALT | UP], 0x12),
        ("peek right Alt", &[0xA5 | EXTENDED, 0xA5 | EXTENDED | UP], 0x12),
        ("peek Ctrl+Alt", &[CTRL, ALT, ALT | UP, CTRL | UP], 0x12),
        ("peek Alt Ctrl", &[ALT, CTRL, CTRL | UP, ALT | UP], 0x12),
        ("repeat A A A", &[A, A, A, A | UP], A),
        ("repeat A up A up", &[A, A | UP, A, A | UP], A),
        ("repeat A B A", &[A, 0x42, A, A | UP, 0x42 | UP], A),
        ("repeat Alt A A", &[ALT, A, A, A | UP, ALT | UP], A),
        ("repeat Alt Alt", &[ALT, ALT, ALT | UP], 0x12),
        ("repeat left right Ctrl", &[CTRL, 0xA3 | EXTENDED, CTRL | UP, 0xA3 | EXTENDED | UP], 0x11),
        ("repeat Enter keypad Enter", &[0x0D, 0x0D | EXTENDED, 0x0D | UP], 0x0D),
        ("repeat unicode a a", &[same('a'), same('a'), same('a') | UP], 0xE7),
        ("repeat unicode a b", &[same('a'), same('b'), same('a') | UP], 0xE7),
        ("repeat unicode a up a up", &[same('a'), same('a') | UP, same('a'), same('a') | UP], 0xE7),
        ("repeat A up up", &[A, A | UP, A | UP], A),
    ];
    for ptr_size in [4, 8] {
        for (title, keys, vk) in sections {
            let _keyboard = Keyboard::new();
            let ctx = window();
            let mut memory = Sparse::new(ptr_size);
            for &key in keys {
                send_key(&ctx, &mut memory, key);
            }
            assert_eq!(take(&ctx, &mut memory, vk), section(title), "{title}, {ptr_size}");
        }
    }
}

/// `repeat A, seen, A` (#2577): an unread repeat seen by PM_NOREMOVE
/// keeps the first press's clear bit 30 (`001e0002`); once taken, the
/// next press while still held has bit 30 set (`401e0001`), and two more
/// unread repeats merge with bit 30 kept set (`401e0002`).
#[test]
fn repeats_seen_and_taken_keep_or_set_the_previous_state_bit_as_on_windows() {
    let windows = section("repeat A, seen, A");
    for ptr_size in [4, 8] {
        let _keyboard = Keyboard::new();
        let ctx = window();
        let mut memory = Sparse::new(ptr_size);
        let mut lines = Vec::new();
        send_key(&ctx, &mut memory, A);
        assert_eq!(api(&ctx, &mut memory, "PeekMessageA", &[SEEN, 0, 0, 0, 0]), 1);
        send_key(&ctx, &mut memory, A);
        lines.extend(take(&ctx, &mut memory, A));
        lines.push("-- then A again".to_string());
        send_key(&ctx, &mut memory, A);
        lines.extend(take(&ctx, &mut memory, A));
        lines.push("-- then A A".to_string());
        send_key(&ctx, &mut memory, A);
        send_key(&ctx, &mut memory, A);
        lines.extend(take(&ctx, &mut memory, A));
        send_key(&ctx, &mut memory, A | UP);
        lines.extend(take(&ctx, &mut memory, A));
        assert_eq!(lines, windows, "{ptr_size}");
    }
}

/// The messages `keys` make for the window, taken once all were typed.
fn taken(keys: &[RawInput]) -> Vec<(u32, u32, u32)> {
    let _keyboard = Keyboard::new();
    let ctx = window();
    let mut memory = Sparse::new(4);
    for &key in keys {
        ctx.shared.borrow_mut().gui.push_input(key);
    }
    drain(&ctx, &mut memory)
}

fn drain(ctx: &ApiContext, memory: &mut Sparse) -> Vec<(u32, u32, u32)> {
    let mut messages = Vec::new();
    while api(ctx, memory, "PeekMessageA", &[MSG, 0, 0x100, 0x109, 1]) != 0 {
        messages.push(message(memory, MSG));
        api(ctx, memory, "TranslateMessage", &[MSG]);
    }
    messages
}

/// A key as the keyboard gives it: with the character it types.
fn typed(vk: u32, ch: char) -> RawInput {
    RawInput::Key { vk, down: true, ch: Some(ch as u32), origin: None, given: None }
}

fn up(vk: u32) -> RawInput {
    RawInput::Key { vk, down: false, ch: None, origin: None, given: None }
}

/// Only what Windows merges is merged, and no key is lost: the counts of
/// each key's messages add up to the presses.
#[test]
fn keys_of_the_keyboard_are_merged_only_when_the_same_key_repeats() {
    let count = |messages: &[(u32, u32, u32)], ch: char| -> u32 { messages.iter().filter(|m| m.0 == WM_CHAR && m.1 == ch as u32).map(|m| m.2 & 0xFFFF).sum() };
    // Held while the program was busy.
    let held = taken(&[typed(A, 'a'), typed(A, 'a'), typed(A, 'a'), typed(A, 'a'), up(A)]);
    assert_eq!(held, [(WM_KEYDOWN, A, 0x001E_0004), (WM_CHAR, 0x61, 0x001E_0004), (WM_KEYUP, A, 0xC01E_0001)]);
    // Typed fast: "aa", "aba", and two keys rolled over each other.
    let twice = taken(&[typed(A, 'a'), up(A), typed(A, 'a'), up(A)]);
    assert_eq!((twice.len(), count(&twice, 'a')), (6, 2));
    let rolled = taken(&[typed(A, 'a'), typed(0x42, 'b'), typed(A, 'a'), up(A), up(0x42)]);
    assert_eq!((rolled.len(), count(&rolled, 'a'), count(&rolled, 'b')), (8, 2, 1));
    assert_eq!(rolled[4..6], [(WM_KEYDOWN, A, 0x401E_0001), (WM_CHAR, 0x61, 0x401E_0001)]);
    // The same key typing another character (Caps Lock's light went on).
    let other = taken(&[typed(A, 'a'), typed(A, 'A'), up(A)]);
    assert_eq!((other.len(), count(&other, 'a'), count(&other, 'A')), (5, 1, 1));
    assert_eq!(other[2..4], [(WM_KEYDOWN, A, 0x401E_0001), (WM_CHAR, 0x41, 0x401E_0001)]);
    // The Enters: the keypad's is extended.
    let enter = |extended| RawInput::Key { vk: 0x0D, down: true, ch: Some(13), origin: None, given: Some((0x1C, extended)) };
    assert_eq!(taken(&[enter(false), enter(true)]).len(), 4);
    // The two Ctrls.
    let ctrl = |vk| RawInput::Key { vk, down: true, ch: None, origin: None, given: None };
    assert_eq!(taken(&[ctrl(0xA2), ctrl(0xA3)]), [(WM_KEYDOWN, 0x11, 0x001D_0001), (WM_KEYDOWN, 0x11, 0x411D_0001)]);
}

/// PM_NOREMOVE showed the key-down, the pointer moved, a message was
/// posted: the key's repeat is counted in it all the same; once it is
/// taken the next is a message of its own, with bit 30 set (#2577).
#[test]
fn a_repeat_is_counted_until_the_key_down_is_taken() {
    let _keyboard = Keyboard::new();
    let ctx = window();
    let mut memory = Sparse::new(4);
    let push = |event| ctx.shared.borrow_mut().gui.push_input(event);
    push(typed(A, 'a'));
    assert_eq!(api(&ctx, &mut memory, "PeekMessageA", &[SEEN, 0, 0, 0, 0]), 1);
    assert_eq!(message(&mut memory, SEEN), (WM_KEYDOWN, A, 0x001E_0001));
    push(typed(A, 'a'));
    // (The window has the capture: its procedure here answers HTNOWHERE to
    // WM_NCHITTEST, which gets no mouse message, #2710.)
    ctx.shared.borrow_mut().gui.capture = WINDOW;
    push(RawInput::Move { x: 150, y: 200 });
    api(&ctx, &mut memory, "PostMessageA", &[WINDOW, 0x8000, 0, 0]);
    push(typed(A, 'a'));
    assert_eq!(drain(&ctx, &mut memory), [(WM_KEYDOWN, A, 0x001E_0003), (WM_CHAR, 0x61, 0x001E_0003)]);
    push(typed(A, 'a'));
    push(up(A));
    assert_eq!(drain(&ctx, &mut memory), [(WM_KEYDOWN, A, 0x401E_0001), (WM_CHAR, 0x61, 0x401E_0001), (WM_KEYUP, A, 0xC01E_0001)]);
    // The posted message and the pointer's are still there.
    assert_eq!(api(&ctx, &mut memory, "PeekMessageA", &[MSG, 0, 0x8000, 0x8000, 1]), 1);
    assert_eq!(api(&ctx, &mut memory, "PeekMessageA", &[MSG, 0, 0xA0, 0x200, 1]), 1);
}

/// System keys (`WM_SYSKEYDOWN`, `WM_SYSCHAR`, `WM_SYSKEYUP`), control
/// characters made at translation time (`CTRL_CHAR_LATER`), releases of
/// keys already up and virtual key 0 all carry bit 30 for whether the
/// virtual key was down before the event (#2577).
#[test]
fn system_keys_and_releases_without_a_press_carry_the_previous_state_bit() {
    let _keyboard = Keyboard::new();
    let ctx = window();
    let mut memory = Sparse::new(4);
    let push = |event| ctx.shared.borrow_mut().gui.push_input(event);
    let raw = |vk, down| RawInput::Key { vk, down, ch: None, origin: None, given: None };

    // A release before any press: bit 30 is clear (`0x8000_0000`, not
    // `0xC000_0000`), for an ordinary key and for Alt / F10.
    for (vk, expected) in [(A, (WM_KEYUP, A, 0x801E_0001)), (ALT, (WM_SYSKEYUP, 0x12, 0x8038_0001)), (0x79, (WM_SYSKEYUP, 0x79, 0x8044_0001))] {
        push(raw(vk, false));
        assert_eq!(drain(&ctx, &mut memory), [expected], "vk {vk:#x}");
    }

    // Under Alt: first press of A has bit 30 clear (`201e0001`); once
    // taken, a repeat of A has bit 30 set (`601e0001` = context |
    // previous) on both WM_SYSKEYDOWN and WM_SYSCHAR; two more unread
    // repeats merge with bit 30 kept set (`601e0002`); a second release
    // of A under Alt has bit 30 clear (`a01e0001`).
    push(raw(ALT, true));
    push(typed(A, 'a'));
    assert_eq!(drain(&ctx, &mut memory), [(WM_SYSKEYDOWN, 0x12, 0x2038_0001), (WM_SYSKEYDOWN, A, 0x201E_0001), (WM_SYSCHAR, 0x61, 0x201E_0001)]);
    push(typed(A, 'a'));
    assert_eq!(drain(&ctx, &mut memory), [(WM_SYSKEYDOWN, A, 0x601E_0001), (WM_SYSCHAR, 0x61, 0x601E_0001)]);
    push(typed(A, 'a'));
    push(typed(A, 'a'));
    assert_eq!(drain(&ctx, &mut memory), [(WM_SYSKEYDOWN, A, 0x601E_0002), (WM_SYSCHAR, 0x61, 0x601E_0002)]);
    push(up(A));
    push(up(A));
    push(raw(ALT, false));
    push(raw(ALT, false));
    assert_eq!(
        drain(&ctx, &mut memory),
        [(WM_SYSKEYUP, A, 0xE01E_0001), (WM_SYSKEYUP, A, 0xA01E_0001), (WM_KEYUP, 0x12, 0xC038_0001), (WM_KEYUP, 0x12, 0x8038_0001)]
    );

    // F10 repeated after being taken, and released twice.
    push(raw(0x79, true));
    assert_eq!(drain(&ctx, &mut memory), [(WM_SYSKEYDOWN, 0x79, 0x0044_0001)]);
    push(raw(0x79, true));
    push(raw(0x79, false));
    push(raw(0x79, false));
    assert_eq!(drain(&ctx, &mut memory), [(WM_SYSKEYDOWN, 0x79, 0x4044_0001), (WM_SYSKEYUP, 0x79, 0xC044_0001), (WM_SYSKEYUP, 0x79, 0x8044_0001)]);

    // Ctrl+A from raw script input (`CTRL_CHAR_LATER`): TranslateMessage's
    // WM_CHAR 0x01 carries bit 30 on the taken repeat too.
    push(raw(0x11, true));
    push(raw(A, true));
    assert_eq!(drain(&ctx, &mut memory), [(WM_KEYDOWN, 0x11, 0x001D_0001), (WM_KEYDOWN, A, 0x001E_0001), (WM_CHAR, 0x01, 0x001E_0001)]);
    push(raw(A, true));
    push(raw(A, false));
    push(raw(0x11, false));
    assert_eq!(
        drain(&ctx, &mut memory),
        [(WM_KEYDOWN, A, 0x401E_0001), (WM_CHAR, 0x01, 0x401E_0001), (WM_KEYUP, A, 0xC01E_0001), (WM_KEYUP, 0x11, 0xC01D_0001)]
    );

    // Virtual key 0 has no state: repeated or let go, bit 30 stays clear.
    let zero = |down| RawInput::Key { vk: 0, down, ch: None, origin: None, given: Some((0, false)) };
    push(zero(true));
    assert_eq!(drain(&ctx, &mut memory), [(WM_KEYDOWN, 0, 0x0000_0001)]);
    push(zero(true));
    push(zero(false));
    assert_eq!(drain(&ctx, &mut memory), [(WM_KEYDOWN, 0, 0x0000_0001), (WM_KEYUP, 0, 0x8000_0001)]);
}

/// GetAsyncKeyState right after each SendInput, before any message is
/// taken; the messages taken later neither press nor toggle the key again.
#[test]
fn get_async_key_state_follows_send_input_at_once() {
    let windows: Vec<&str> = section("async");
    for ptr_size in [4, 8] {
        let _keyboard = Keyboard::new();
        let ctx = window();
        let mut memory = Sparse::new(ptr_size);
        let mut lines = Vec::new();
        let ask = |memory: &mut Sparse, when: &str, vk: u32| format!("async {when}: {vk:02X} {:04X}", api(&ctx, memory, "GetAsyncKeyState", &[vk]) & 0xFFFF);
        lines.push(ask(&mut memory, "before", 0x4B));
        send_key(&ctx, &mut memory, 0x4B);
        lines.push(ask(&mut memory, "K down", 0x4B));
        lines.push(ask(&mut memory, "again", 0x4B));
        send_key(&ctx, &mut memory, 0x4B | UP);
        lines.push(ask(&mut memory, "K up", 0x4B));
        send_key(&ctx, &mut memory, 0x4B);
        send_key(&ctx, &mut memory, 0x4B | UP);
        lines.push(ask(&mut memory, "K pressed", 0x4B));
        send_key(&ctx, &mut memory, ALT);
        lines.push(ask(&mut memory, "left Alt down", 0x12));
        lines.push(ask(&mut memory, "left Alt down", ALT));
        // (The last line: the right Alt, pressed in an earlier section.)
        assert_eq!(lines, windows[..windows.len() - 1], "{ptr_size}");
        assert_eq!(windows[windows.len() - 1], "async left Alt down: A5 0001");
        // The first K's messages: K is up by now, the left Alt down, and
        // GetKeyState follows the messages.
        assert_eq!(api(&ctx, &mut memory, "PeekMessageA", &[MSG, 0, 0x100, 0x109, 1]), 1);
        assert_eq!(message(&mut memory, MSG).1, 0x4B);
        assert_eq!(api(&ctx, &mut memory, "GetAsyncKeyState", &[0x4B]) & 0xFFFF, 0);
        assert_eq!(api(&ctx, &mut memory, "GetAsyncKeyState", &[ALT]) & 0xFFFF, 0x8000);
        assert_ne!(api(&ctx, &mut memory, "GetKeyState", &[0x4B]) & 0x8000, 0);
        drain(&ctx, &mut memory);
        assert_eq!(api(&ctx, &mut memory, "GetAsyncKeyState", &[0x4B]) & 0xFFFF, 0, "taking them pressed nothing again");
        let held = crate::win32::keystate::held::now().unwrap();
        assert_eq!((held.keys[0x4B], held.keys[0xA4], held.keys[0x12]), (0, 0x81, 0x81), "two presses of K, one of Alt");
    }
}

/// A key held by a program's SendInput reads down through every message
/// taken until its release is typed (a game, a drag that looks at Ctrl).
#[test]
fn a_key_held_reads_down_throughout() {
    let _keyboard = Keyboard::new();
    let ctx = window();
    let mut memory = Sparse::new(4);
    for key in [0x57, A, A | UP, 0x57] {
        send_key(&ctx, &mut memory, key);
        assert_ne!(api(&ctx, &mut memory, "GetAsyncKeyState", &[0x57]) & 0x8000, 0);
    }
    while api(&ctx, &mut memory, "PeekMessageA", &[MSG, 0, 0, 0, 1]) != 0 {
        assert_ne!(api(&ctx, &mut memory, "GetAsyncKeyState", &[0x57]) & 0x8000, 0);
    }
    assert_ne!(api(&ctx, &mut memory, "GetAsyncKeyState", &[0x57]) & 0x8000, 0, "held, no message left");
    send_key(&ctx, &mut memory, 0x57 | UP);
    assert_eq!(api(&ctx, &mut memory, "GetAsyncKeyState", &[0x57]) & 0x8000, 0);
}

const BUSY: &str = include_str!("../testdata/bars2012-keys-windows.txt");

/// K typed to a window that took the foreground and has not taken a
/// message since (#2577, `bars2012.c`): the key is up for it, with the
/// toggle bit of before the press, and its first WM_KEYDOWN says so; the
/// repeat of a K held since before says that it was down. Every message
/// with GetKeyState and GetAsyncKeyState as on Windows. (The state before
/// the first message is not Windows' for a K held before that has input
/// waiting too: Windows' thread has its own older one, OTW's the key
/// down.)
#[test]
fn a_key_typed_while_the_new_foreground_window_is_busy_is_new_to_it() {
    use crate::win32::keystate::held;
    const K: u32 = 0x4B;
    for ptr_size in [4, 8] {
        let _keyboard = Keyboard::new();
        let ctx = window();
        let mut memory = Sparse::new(ptr_size);
        let state = |memory: &mut Sparse| format!("K {:04x} async {:04x}", api(&ctx, memory, "GetKeyState", &[K]) & 0xFFFF, api(&ctx, memory, "GetAsyncKeyState", &[K]) & 0x8000);
        let drain = |memory: &mut Sparse, lines: &mut Vec<String>| {
            while api(&ctx, memory, "PeekMessageA", &[MSG, 0, 0x100, 0x109, 1]) != 0 {
                let taken = message(memory, MSG);
                lines.push(format!("  {} {:02x} {:08x}  : {}", name(taken.0), taken.1, taken.2, state(memory)));
                assert!(lines.len() < 100);
            }
        };
        let mut windows = BUSY.lines().filter(|l| !l.starts_with('#')).peekable();
        let mut sections = 0;
        while let Some(title) = windows.next() {
            sections += 1;
            let mut typed = title.strip_prefix("keys before ").unwrap().split(", ").map(|part| part.rsplit(' ').next().unwrap().trim_matches('-'));
            let (before, busy, after) = (typed.next().unwrap(), typed.next().unwrap(), typed.next().unwrap());
            let up = |key: char| if key == 'u' { UP } else { 0 };
            for key in before.chars() {
                held::pressed(K, key == 'd');
            }
            for key in busy.chars() {
                send_key(&ctx, &mut memory, K | up(key));
            }
            assert!(held::foreground_taken(&mut ctx.shared.borrow_mut().gui, 1000 + sections));
            let activated = format!("  WM_ACTIVATE: {}", state(&mut memory));
            let mut lines = Vec::new();
            drain(&mut memory, &mut lines);
            for key in after.chars() {
                send_key(&ctx, &mut memory, K | up(key));
            }
            drain(&mut memory, &mut lines);
            let mut wanted = Vec::new();
            while let Some(line) = windows.next_if(|l| l.starts_with(' ')) {
                wanted.push(line);
            }
            if before.is_empty() || busy.is_empty() {
                assert_eq!(activated, wanted[0], "{title}, {ptr_size}");
            }
            assert_eq!(lines, wanted[2..], "{title}, {ptr_size}");
        }
        assert_eq!(sections, 7);
    }
}

/// An EDIT types and deletes as many characters as the count says; a rich
/// edit goes once.
#[test]
fn an_edit_takes_a_character_as_often_as_its_count() {
    let edit = |text: &[u8], message: u32, wparam: u32, lparam: u32| -> String {
        let ctx = window();
        let mut memory = Sparse::new(4);
        {
            let mut shared = ctx.shared.borrow_mut();
            let w = shared.gui.window_mut(EDIT).unwrap();
            w.style |= 0x44; // ES_MULTILINE | ES_AUTOVSCROLL, as the probe's
            w.text = text.to_vec();
            let at = if message == WM_KEYDOWN { 0 } else { text.len() };
            (w.control.caret, w.control.anchor) = (at, at);
        }
        crate::win32::controls::control_proc(&ctx, &mut memory, "OTW_EditProc", EDIT, message, wparam, lparam);
        let text = ctx.shared.borrow().gui.window(EDIT).unwrap().text.clone();
        String::from_utf8(text).unwrap()
    };
    let more: Vec<&str> = ORACLE.lines().filter(|l| l.starts_with("EDIT ")).collect();
    let mut lines = Vec::new();
    for lparam in [0, 1, 3, 0x001E_0000, 0x001E_0002] {
        lines.push(format!("EDIT WM_CHAR x {lparam:08x}: {}", edit(b"", WM_CHAR, 0x78, lparam)));
    }
    lines.push(format!("EDIT WM_CHAR Enter count 3: {} characters", edit(b"", WM_CHAR, 0x0D, 3).len()));
    lines.push(format!("EDIT Delete count 3: {}", edit(b"123456", WM_KEYDOWN, 0x2E, 3)));
    lines.push(format!("EDIT Backspace count 3: {}", edit(b"123456", WM_CHAR, 0x08, 3)));
    assert_eq!(lines, more);
}
