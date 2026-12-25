//! Tests of keys, layouts, owned windows and window styles.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::GuestWindow;
use super::windowpos_tests::{PROGRAM_PROC, Program};

/// Every message waiting for the program, in the order it takes them.
pub(super) fn take_all(ctx: &ApiContext, memory: &mut Program) -> Vec<(u32, u32, u32, u32)> {
    let mut taken = Vec::new();
    while let Some(m) = fetch_message(ctx, memory, 0, 0, 0, true, false) {
        taken.push((m.hwnd, m.message, m.wparam, m.lparam));
    }
    taken
}

/// A main window 0x10 of class `class` with a child 0x12 (an editor)
/// that has the focus; both the program's.
fn main_window_with_editor(ctx: &ApiContext, class_style: u32) {
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.classes.push(crate::win32::GuestClass { name: "Main".into(), style: class_style, ..Default::default() });
    shared.gui.windows.push(GuestWindow { hwnd: 0x10, class: "Main".into(), wndproc: PROGRAM_PROC, visible: true, width: 400, height: 300, ..Default::default() });
    shared.gui.windows.push(GuestWindow { hwnd: 0x12, parent: 0x10, class: "Scintilla".into(), style: WS_CHILD, wndproc: PROGRAM_PROC, visible: true, ..Default::default() });
    shared.gui.active_hwnd = 0x10;
    shared.gui.focus_hwnd = 0x12;
}

#[test]
fn alt_f4_on_a_focused_child_closes_its_top_level_window() {
    // #55: Notepad++'s focus is its Scintilla editor, which hands
    // WM_SYSKEYDOWN to DefWindowProc. SC_CLOSE must go to the
    // top-level window (posted, lParam 0), never to the child: a
    // child's WM_CLOSE would destroy the editor under the program.
    let ctx = ApiContext::default();
    let mut program = Program::default();
    main_window_with_editor(&ctx, 0);
    for (vk, down) in [(0x12, true), (0x73, true), (0x73, false), (0x12, false)] {
        ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk, down, ch: None, origin: None, given: None });
    }
    // Alt and F4 down: WM_SYSKEYDOWN, Alt's context bit (29) set and
    // each key's scan code (0x38, 0x3E) in bits 16-23.
    let first = fetch_message(&ctx, &mut program, 0, 0, 0, true, false).unwrap();
    assert_eq!((first.hwnd, first.message, first.wparam, first.lparam), (0x12, WM_SYSKEYDOWN, 0x12, 0x2038_0001));
    def_window_proc(&ctx, &mut program, 0x12, first.message, first.wparam, first.lparam);
    let f4 = fetch_message(&ctx, &mut program, 0, 0, 0, true, false).unwrap();
    assert_eq!((f4.hwnd, f4.message, f4.wparam, f4.lparam), (0x12, WM_SYSKEYDOWN, 0x73, 0x203E_0001));
    def_window_proc(&ctx, &mut program, 0x12, f4.message, f4.wparam, f4.lparam);
    assert!(program.sent.is_empty(), "nothing sent to the editor: {:x?}", program.sent);
    // The program's queue: WM_SYSCOMMAND SC_CLOSE for the main window
    // (posted, so before the keys' releases), then the releases: F4's a
    // system key's, Alt's own WM_KEYUP (a key went down under it; Alt
    // alone comes up as WM_SYSKEYUP), as Windows gives them (keys2058.c,
    // #2077).
    let rest = take_all(&ctx, &mut program);
    assert_eq!(
        rest,
        [(0x10, WM_SYSCOMMAND, SC_CLOSE, 0), (0x12, WM_SYSKEYUP, 0x73, 0xE03E_0001), (0x12, WM_KEYUP, 0x12, 0xC038_0001)]
    );
    // The main window's procedure hands SC_CLOSE on: WM_CLOSE to it.
    def_window_proc(&ctx, &mut program, 0x10, WM_SYSCOMMAND, SC_CLOSE, 0);
    assert_eq!(program.sent, [(0x10, WM_CLOSE, 0, 0)]);
    assert!(is_window(&ctx, 0x12), "the editor is still there");
}

#[test]
fn alt_f4_does_not_close_a_window_whose_class_has_no_close() {
    let ctx = ApiContext::default();
    let mut program = Program::default();
    main_window_with_editor(&ctx, CS_NOCLOSE);
    def_window_proc(&ctx, &mut program, 0x12, WM_SYSKEYDOWN, 0x73, 0x203E_0001);
    assert!(take_all(&ctx, &mut program).is_empty());
    // F10 then F4 (WM_SYSKEYDOWN without Alt's bit): no close either.
    let ctx = ApiContext::default();
    main_window_with_editor(&ctx, 0);
    def_window_proc(&ctx, &mut program, 0x12, WM_SYSKEYDOWN, 0x73, 0x003E_0001);
    assert!(take_all(&ctx, &mut program).is_empty());
    assert!(program.sent.is_empty());
}

/// `keys` from the keyboard, each key message the program takes handed
/// to DefWindowProc (as Firefox's windows do): the key messages and the
/// WM_SYSCOMMANDs it took, with the window each was for.
fn type_keys(ctx: &ApiContext, program: &mut Program, keys: &[(u32, bool)]) -> Vec<(u32, u32, u32)> {
    for &(vk, down) in keys {
        ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk, down, ch: None, origin: None, given: None });
    }
    let mut seen = Vec::new();
    while let Some(m) = fetch_message(ctx, program, 0, 0, 0, true, false) {
        if matches!(m.message, WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP | WM_SYSCOMMAND) {
            seen.push((m.message, m.wparam, m.hwnd));
        }
        if m.message != WM_SYSCOMMAND {
            def_window_proc(ctx, program, m.hwnd, m.message, m.wparam, m.lparam);
        }
    }
    seen
}

/// The key messages and WM_SYSCOMMANDs window A got in the section
/// `title` of keys2058.c's output on Windows (`testdata`), in order.
fn keys2058_section(title: &str) -> Vec<(u32, u32)> {
    const ORACLE: &str = include_str!("testdata/keys2058-windows.txt");
    let mut lines = ORACLE.lines().skip_while(|l| *l != title);
    assert!(lines.next().is_some(), "no section {title:?}");
    lines
        .take_while(|l| !l.starts_with("## "))
        .filter_map(|l| {
            let mut words = l.strip_prefix("A: ")?.split(' ');
            let message = match words.next()? {
                "WM_KEYDOWN" => WM_KEYDOWN,
                "WM_KEYUP" => WM_KEYUP,
                "WM_SYSKEYDOWN" => WM_SYSKEYDOWN,
                "WM_SYSKEYUP" => WM_SYSKEYUP,
                "WM_SYSCOMMAND" => WM_SYSCOMMAND,
                _ => return None,
            };
            Some((message, u32::from_str_radix(words.next()?, 16).ok()?))
        })
        .collect()
}

/// #2058: Ctrl+Shift+Esc over Firefox. Ctrl and Shift go down for it
/// (it has the keyboard), Task Manager takes the Esc and the keyboard,
/// and Ctrl and Shift come up for Task Manager. Alt+F4 closes Task
/// Manager (its Alt and F4 go down for it), the foreground is handed back
/// to Firefox's window (activated as by a click), F4 and Alt come up for
/// it, and a second Alt+F4 must be WM_SYSKEYDOWN with Alt's bit, which
/// DefWindowProc turns into SC_CLOSE for the top-level window. Windows
/// types the program nothing meanwhile (measured: the thread's key state
/// follows the keyboard, and is the keyboard's when its window is
/// activated again, #2077): the desktop tells `keystate::held` of every
/// key, and the window handed the foreground takes the keys held from
/// there. (The desktop still types a key between and the modifiers up
/// when a shortcut's overlay keeps the keyboard and not the foreground,
/// `keys_after_shortcut`.) With neither, Firefox held Ctrl ever after:
/// Ctrl+Alt and a key is an ordinary key (WM_KEYDOWN), and nothing closed.
#[test]
fn a_shell_window_closed_by_alt_f4_leaves_the_program_handed_the_keyboard_its_next_alt_f4() {
    let _keyboard = Keyboard::new();
    // How Task Manager (the markup, the viewer) closed: Alt+F4, Esc (its
    // Esc comes up for the program), its close button (no key).
    let alt_f4: &[(u32, bool)] = &[(0x73, false), (0xA4, false)];
    let close_by = |lifted: &[(u32, bool)], told: bool, closing: &[(u32, bool)]| {
        let ctx = ApiContext::default();
        let mut program = Program::default();
        main_window_with_editor(&ctx, 0);
        crate::win32::keystate::held::forget();
        // The keyboard as the desktop tells of it (`told`): the keys the
        // program got, and those Task Manager did.
        let keyboard = |keys: &[(u32, bool)]| {
            for &(vk, down) in keys.iter().filter(|_| told) {
                crate::win32::keystate::held::pressed(vk, down);
            }
        };
        keyboard(&[(0xA2, true), (0xA0, true)]);
        type_keys(&ctx, &mut program, &[(0xA2, true), (0xA0, true)]);
        type_keys(&ctx, &mut program, lifted);
        // Task Manager in front: Firefox inactive, without the focus.
        deactivate_program(&ctx, &mut program);
        crate::win32::foreground::set_by_user(0, 0);
        assert_eq!(ctx.shared.borrow().gui.focus_hwnd, 0);
        keyboard(&[(0xA0, false), (0xA2, false)]);
        // Closed: the hand-on activates the window that had it.
        let closed_by: Vec<(u32, bool)> = closing.iter().map(|&(vk, _)| (vk, true)).rev().collect();
        keyboard(&closed_by);
        activate(&ctx, &mut program, 0x10, 1);
        assert_eq!(ctx.shared.borrow().gui.active_hwnd, 0x10);
        keyboard(closing);
        let ups = type_keys(&ctx, &mut program, closing);
        assert!(ups.iter().all(|&(message, _, _)| matches!(message, WM_KEYUP | WM_SYSKEYUP)), "{ups:x?}");
        // Alt+F4 again, 3 s later.
        keyboard(&[(0xA4, true), (0x73, true)]);
        (ups, type_keys(&ctx, &mut program, &[(0xA4, true), (0x73, true)]))
    };
    // What Windows gives the window handed the foreground for the second
    // Alt+F4 (measured, keys2058.c: the same on Server 2025 and 2022),
    // to its WM_SYSCOMMAND.
    let windows: Vec<(u32, u32)> = keys2058_section("## Alt+F4 again")
        .into_iter()
        .take_while(|&(message, _)| message != WM_SYSKEYUP && message != WM_KEYUP)
        .collect();
    assert_eq!(windows, [(WM_SYSKEYDOWN, 0x12), (WM_SYSKEYDOWN, 0x73), (WM_SYSCOMMAND, SC_CLOSE)]);
    let lifted: &[(u32, bool)] = &[(0xE8, true), (0xE8, false), (0x11, false), (0x10, false)];
    let focus = |seen: &[(u32, u32, u32)]| seen.first().map_or(0, |&(_, _, hwnd)| hwnd);
    let closings: [&[(u32, bool)]; 3] = [alt_f4, &[(0x1B, false)], &[]];
    // Typed nothing, the keyboard told (as Windows), or the keys typed
    // (an overlay that keeps the keyboard): the same.
    for (lifted, told) in [(&[][..], true), (lifted, false)] {
        for closing in closings {
            let (_, seen) = close_by(lifted, told, closing);
            assert_eq!(seen.iter().map(|&(message, vk, _)| (message, vk)).collect::<Vec<_>>(), windows, "closed by {closing:x?}, told {told}: {seen:x?}");
            assert_ne!(focus(&seen), 0);
            assert_eq!(seen.last().map(|&(_, _, hwnd)| hwnd), Some(0x10), "SC_CLOSE for the top-level window");
        }
    }
    // The F4 and Alt of the Alt+F4 that closed it, let go: what Windows
    // gives the window handed the foreground (Alt held: F4's a system
    // key's; Alt's own release WM_KEYUP).
    let (ups, _) = close_by(&[], true, alt_f4);
    let windows: Vec<(u32, u32)> = keys2058_section("## F4 and Alt up");
    assert_eq!(windows, [(WM_SYSKEYUP, 0x73), (WM_KEYUP, 0x12)]);
    assert_eq!(ups.iter().map(|&(message, vk, _)| (message, vk)).collect::<Vec<_>>(), windows);
    // Neither: Ctrl and Shift never up for it, the bug's Alt+F4 (Alt under
    // Ctrl is no system key either, as on Windows).
    let (_, seen) = close_by(&[], false, alt_f4);
    assert_eq!(seen.iter().map(|&(message, vk, _)| (message, vk)).collect::<Vec<_>>(), [(WM_KEYDOWN, 0x12), (WM_KEYDOWN, 0x73)]);
}

/// The test's keyboard (`keystate::held`), forgotten when it ends however
/// it ends (a test thread may run another test next).
pub(super) struct Keyboard;

impl Keyboard {
    pub(super) fn new() -> Self {
        crate::win32::keystate::held::forget();
        Keyboard
    }
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        crate::win32::keystate::held::forget();
    }
}

#[test]
fn key_messages_carry_the_scan_code_and_ctrl_letters_their_control_character() {
    // #34: Qt looks its key map up by the scan code in lParam and asks
    // GetKeyState(VK_LCONTROL) whether Ctrl is held. Ctrl+S as the
    // keyboard gives it (WM_CHAR 0x13), and an arrow key (extended).
    let ctx = ApiContext::default();
    let mut program = Program::default();
    main_window_with_editor(&ctx, 0);
    for (vk, down, ch) in [(0x11, true, None), (0x53, true, Some(0x13)), (0x53, false, None), (0x11, false, None), (0x25, true, None)] {
        ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk, down, ch, origin: None, given: None });
    }
    let mut seen = Vec::new();
    while let Some(m) = fetch_message(&ctx, &mut program, 0, WM_KEYDOWN, WM_KEYUP, true, false) {
        let lctrl = dispatch(&ctx, &mut program, &ImportName::ByName("GetKeyState".into()), &[0xA2], 0).unwrap().value & 0x8000 != 0;
        seen.push((m.message, m.wparam, m.lparam, lctrl));
    }
    assert_eq!(
        seen,
        [
            (WM_KEYDOWN, 0x11, 0x001D_0001, true),
            (WM_KEYDOWN, 0x53, 0x001F_0001, true),
            (WM_KEYUP, 0x53, 0xC01F_0001, true),
            (WM_KEYUP, 0x11, 0xC01D_0001, false),
            (WM_KEYDOWN, 0x25, 0x014B_0001, false),
        ]
    );
    // The S's character waits for TranslateMessage, with its lParam.
    let chars: Vec<(u32, u32, u32)> = ctx.shared.borrow().gui.pending_chars.iter().map(|m| (m.message, m.wparam, m.lparam)).collect();
    assert_eq!(chars, [(WM_CHAR, 0x13, 0x001F_0001)]);
    // MapVirtualKey agrees with the lParam.
    assert_eq!(key_lparam(0x53) >> 16 & 0xFF, crate::win32::xp_user::scan_of(0x53));
}

/// #134, #135: the Visual C++ redistributable's window is driven by
/// keys alone, Alt+A, Alt+I, Alt+C. A letter typed while Alt is held
/// is a system key: WM_SYSKEYDOWN with Alt's context bit, and its
/// character waits for TranslateMessage as WM_SYSCHAR (what
/// IsDialogMessage looks a mnemonic up by), not WM_CHAR.
#[test]
fn a_letter_typed_under_alt_is_a_system_key_and_its_character_wm_syschar() {
    let ctx = ApiContext::default();
    let mut program = Program::default();
    main_window_with_editor(&ctx, 0);
    for (vk, down, ch) in [(0x12, true, None), (0x41, true, Some('a' as u32)), (0x41, false, None), (0x12, false, None), (0x41, true, Some('a' as u32))] {
        ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk, down, ch, origin: None, given: None });
    }
    let mut seen = Vec::new();
    while let Some(m) = fetch_message(&ctx, &mut program, 0, WM_KEYDOWN, WM_SYSKEYUP, true, false) {
        if !matches!(m.message, WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP) {
            continue;
        }
        seen.push((m.message, m.wparam, m.lparam));
    }
    // Alt, then the letter with Alt's context bit (29) and its scan
    // code; once Alt is up again the letter is an ordinary key.
    assert_eq!(seen.len(), 5, "{seen:x?}");
    assert_eq!(seen[..2], [(WM_SYSKEYDOWN, 0x12, 0x2038_0001), (WM_SYSKEYDOWN, 0x41, 0x201E_0001)]);
    assert_eq!((seen[2].0, seen[2].1), (WM_SYSKEYUP, 0x41));
    assert_eq!(seen[4], (WM_KEYDOWN, 0x41, 0x001E_0001));
    let chars: Vec<(u32, u32, u32)> = ctx.shared.borrow().gui.pending_chars.iter().map(|m| (m.message, m.wparam, m.lparam)).collect();
    assert_eq!(chars, [(WM_SYSCHAR, 'a' as u32, 0x201E_0001), (WM_CHAR, 'a' as u32, 0x001E_0001)]);
}

/// #830: the keyboard's (and SendInput's) left and right Shift, Ctrl
/// and Alt come with their side; the key message has VK_SHIFT,
/// VK_CONTROL or VK_MENU with the side in its lParam (the right
/// Shift's scan code, the extended bit), and GetKeyState and
/// GetAsyncKeyState answer for each side and for the key without one.
#[test]
fn a_right_shift_ctrl_or_alt_is_its_plain_key_in_the_message_and_its_own_in_the_key_states() {
    let ctx = ApiContext::default();
    let mut program = Program::default();
    main_window_with_editor(&ctx, 0);
    for (vk, down) in [(0xA1, true), (0xA3, true), (0xA3, false), (0xA1, false), (0xA5, true), (0xA5, false), (0xA0, true), (0xA0, false)] {
        ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk, down, ch: None, origin: None, given: None });
    }
    let state = |ctx: &ApiContext, program: &mut Program, name: &str, vk: u32| dispatch(ctx, program, &ImportName::ByName(name.into()), &[vk], 0).unwrap().value & 0x8000 != 0;
    let mut seen = Vec::new();
    while let Some(m) = fetch_message(&ctx, &mut program, 0, WM_KEYDOWN, WM_SYSKEYUP, true, false) {
        let held: Vec<u32> = [0x10, 0xA0, 0xA1, 0x11, 0xA2, 0xA3, 0x12, 0xA4, 0xA5].into_iter().filter(|&vk| state(&ctx, &mut program, "GetKeyState", vk)).collect();
        seen.push((m.message, m.wparam, m.lparam, held));
    }
    assert_eq!(
        seen,
        [
            (WM_KEYDOWN, 0x10, 0x0036_0001, vec![0x10, 0xA1]),
            (WM_KEYDOWN, 0x11, 0x011D_0001, vec![0x10, 0xA1, 0x11, 0xA3]),
            (WM_KEYUP, 0x11, 0xC11D_0001, vec![0x10, 0xA1]),
            (WM_KEYUP, 0x10, 0xC036_0001, vec![]),
            (WM_SYSKEYDOWN, 0x12, 0x2138_0001, vec![0x12, 0xA5]),
            (WM_SYSKEYUP, 0x12, 0xC138_0001, vec![]),
            (WM_KEYDOWN, 0x10, 0x002A_0001, vec![0x10, 0xA0]),
            (WM_KEYUP, 0x10, 0xC02A_0001, vec![]),
        ]
    );
    // The keyboard now: the right Ctrl held with the left one.
    for vk in [0xA2, 0xA3] {
        ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk, down: true, ch: None, origin: None, given: None });
    }
    ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk: 0xA2, down: false, ch: None, origin: None, given: None });
    while fetch_message(&ctx, &mut program, 0, WM_KEYDOWN, WM_KEYUP, true, false).is_some() {}
    let held: Vec<u32> = [0x11, 0xA2, 0xA3].into_iter().filter(|&vk| state(&ctx, &mut program, "GetAsyncKeyState", vk)).collect();
    assert_eq!(held, [0x11, 0xA3]);
}

#[test]
fn a_window_that_refuses_a_users_layout_switch_keeps_its_layout_and_its_keys() {
    // #692: the user switches to Polish while the program types in
    // German. The desktop types in Polish at once (it published
    // Polish) and asks; the window procedure returns 0 without
    // DefWindowProc: it refuses. Its layout stays German, the
    // desktop is told so, no WM_INPUTLANGCHANGE comes, and its keys
    // carry German's scan codes (Z: 0x15, #694).
    use crate::win32::kbdapi::{request_flags, WM_INPUTLANGCHANGE, WM_INPUTLANGCHANGEREQUEST};
    use crate::win32::kbdlayout::{GERMAN, POLISH};
    let ctx = ApiContext::default();
    let mut program = Program::default();
    main_window_with_editor(&ctx, 0);
    let flags = request_flags(POLISH.hkl(), false);
    ctx.shared.borrow().gui.shown.set_layout(POLISH.hkl());
    ctx.shared.borrow_mut().gui.push_input(RawInput::Layout { hkl: POLISH.hkl(), flags, from: GERMAN.hkl() });
    let request = fetch_message(&ctx, &mut program, 0, 0, 0, true, false).unwrap();
    assert_eq!((request.hwnd, request.message, request.wparam, request.lparam), (0x12, WM_INPUTLANGCHANGEREQUEST, flags, POLISH.hkl()));
    assert_eq!(ctx.shared.borrow().gui.keyboard_layout, GERMAN.hkl(), "until it answers, the one it had");
    dispatch_message(&ctx, &mut program, request);
    assert_eq!(crate::win32::kbdapi::layout(&ctx), GERMAN.hkl());
    assert_eq!(ctx.shared.borrow().gui.shown.layout(), GERMAN.hkl(), "the desktop types in German again");
    assert!(!program.sent.iter().any(|m| m.1 == WM_INPUTLANGCHANGE));
    ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk: 0x5A, down: true, ch: Some('z' as u32), origin: None, given: None });
    let key = fetch_message(&ctx, &mut program, 0, WM_KEYDOWN, WM_KEYDOWN, true, false).unwrap();
    assert_eq!(key.lparam, 0x0015_0001);
    // Taken (DefWindowProc): Polish, published, WM_INPUTLANGCHANGE to
    // the top-level window.
    ctx.shared.borrow_mut().gui.push_input(RawInput::Layout { hkl: POLISH.hkl(), flags, from: GERMAN.hkl() });
    let request = fetch_message(&ctx, &mut program, 0, 0, 0, true, false).unwrap();
    crate::win32::kbdapi::def_window_proc(&ctx, &mut program, request.hwnd, request.message, request.wparam, request.lparam);
    crate::win32::kbdapi::request_answered(&ctx);
    assert_eq!(ctx.shared.borrow().gui.shown.layout(), POLISH.hkl());
    assert!(program.sent.contains(&(0x10, WM_INPUTLANGCHANGE, 238, POLISH.hkl())));
}

#[test]
fn keys_typed_between_a_switch_and_its_refusal_type_in_the_programs_layout() {
    // #702: the user switches a German program to Polish
    // (Programmers) and types two keys at once; the desktop types them
    // ahead in Polish (scan 0x15: Y, 0x1A: [). The window refuses the
    // request, which comes first in its queue: both keys reach it as
    // German types them (Z and ü), with German's scan codes.
    use crate::win32::kbdapi::{request_flags, WM_INPUTLANGCHANGEREQUEST};
    use crate::win32::kbdlayout::{GERMAN, POLISH};
    use crate::win32::KeyOrigin;
    let ctx = ApiContext::default();
    let mut program = Program::default();
    main_window_with_editor(&ctx, 0);
    ctx.shared.borrow_mut().gui.keyboard_layout = GERMAN.hkl();
    let flags = request_flags(POLISH.hkl(), false);
    let ahead = |scan: u8| Some(KeyOrigin { hkl: POLISH.hkl(), scan, ..KeyOrigin::default() });
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.shown.set_layout(POLISH.hkl());
        shared.gui.push_input(RawInput::Layout { hkl: POLISH.hkl(), flags, from: GERMAN.hkl() });
        shared.gui.push_input(RawInput::Key { vk: 0x59, down: true, ch: Some('y' as u32), origin: ahead(0x15), given: None });
        shared.gui.push_input(RawInput::Key { vk: 0x59, down: false, ch: None, origin: ahead(0x15), given: None });
        shared.gui.push_input(RawInput::Key { vk: 0xDB, down: true, ch: Some('[' as u32), origin: ahead(0x1A), given: None });
    }
    let request = fetch_message(&ctx, &mut program, 0, 0, 0, true, false).unwrap();
    assert_eq!(request.message, WM_INPUTLANGCHANGEREQUEST, "the request comes before the keys");
    dispatch_message(&ctx, &mut program, request);
    assert_eq!(crate::win32::kbdapi::layout(&ctx), GERMAN.hkl(), "refused");
    let first = fetch_message(&ctx, &mut program, 0, WM_KEYDOWN, WM_KEYDOWN, true, false).unwrap();
    assert_eq!((first.wparam, first.lparam >> 16 & 0xFF), (0x5A, 0x15), "German's Z, where German has it");
    let up = fetch_message(&ctx, &mut program, 0, WM_KEYUP, WM_KEYUP, true, false).unwrap();
    assert_eq!((up.wparam, up.lparam >> 16 & 0xFF), (0x5A, 0x15));
    let second = fetch_message(&ctx, &mut program, 0, WM_KEYDOWN, WM_KEYDOWN, true, false).unwrap();
    assert_eq!((second.wparam, second.lparam >> 16 & 0xFF), (0xBA, 0x1A), "German's ü (VK_OEM_1)");
    let chars: Vec<u32> = ctx.shared.borrow().gui.pending_chars.iter().map(|m| m.wparam).collect();
    assert_eq!(chars, vec!['z' as u32, 'ü' as u32]);
    // One that takes the switch types what the desktop typed.
    ctx.shared.borrow_mut().gui.pending_chars.clear();
    crate::win32::kbdapi::activate(&ctx, &mut program, POLISH.hkl(), false);
    ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk: 0x59, down: true, ch: Some('y' as u32), origin: ahead(0x15), given: None });
    let key = fetch_message(&ctx, &mut program, 0, WM_KEYDOWN, WM_KEYDOWN, true, false).unwrap();
    assert_eq!((key.wparam, key.lparam >> 16 & 0xFF), (0x59, 0x15));
    assert_eq!(ctx.shared.borrow().gui.pending_chars.back().map(|m| m.wparam), Some('y' as u32));
}

#[test]
fn a_dead_key_typed_ahead_before_a_refusal_carries_its_accent() {
    // #715: a German program; the user switches to Polish (Programmers)
    // and types scan 0x0D ('=' in Polish, the dead ´ in German) and e
    // at once; the program refuses. As on Windows, where its thread
    // translates both in German: WM_DEADCHAR ´, then WM_CHAR é.
    use crate::win32::kbdapi::{request_flags, VK_PACKET, WM_INPUTLANGCHANGEREQUEST};
    use crate::win32::kbdlayout::{GERMAN, POLISH};
    use crate::win32::KeyOrigin;
    let ctx = ApiContext::default();
    let mut program = Program::default();
    main_window_with_editor(&ctx, 0);
    ctx.shared.borrow_mut().gui.keyboard_layout = GERMAN.hkl();
    let flags = request_flags(POLISH.hkl(), false);
    let ahead = |scan: u8| Some(KeyOrigin { hkl: POLISH.hkl(), scan, ..KeyOrigin::default() });
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.shown.set_layout(POLISH.hkl());
        shared.gui.push_input(RawInput::Layout { hkl: POLISH.hkl(), flags, from: GERMAN.hkl() });
        for (vk, scan, ch) in [(0xBB, 0x0D, '='), (0x45, 0x12, 'e')] {
            shared.gui.push_input(RawInput::Key { vk, down: true, ch: Some(ch as u32), origin: ahead(scan), given: None });
            shared.gui.push_input(RawInput::Key { vk, down: false, ch: None, origin: ahead(scan), given: None });
        }
    }
    let request = fetch_message(&ctx, &mut program, 0, 0, 0, true, false).unwrap();
    assert_eq!(request.message, WM_INPUTLANGCHANGEREQUEST);
    dispatch_message(&ctx, &mut program, request);
    assert_eq!(crate::win32::kbdapi::layout(&ctx), GERMAN.hkl(), "refused");
    let mut keys = Vec::new();
    while let Some(m) = fetch_message(&ctx, &mut program, 0, WM_KEYDOWN, WM_KEYUP, true, false) {
        keys.push((m.message, m.wparam));
    }
    assert_eq!(keys, [(WM_KEYDOWN, 0xDD), (WM_KEYUP, 0xDD), (WM_KEYDOWN, 0x45), (WM_KEYUP, 0x45)], "German's keys");
    let chars: Vec<(u32, u32)> = ctx.shared.borrow().gui.pending_chars.iter().map(|m| (m.message, m.wparam)).collect();
    assert_eq!(chars, [(WM_DEADCHAR, '´' as u32), (WM_CHAR, 'é' as u32)]);
    assert_eq!(ctx.shared.borrow().gui.retyped_dead, 0, "taken");
    // ´ typed ahead, then x after the refusal (the desktop types in
    // German again, and held no accent of its own): ´ and x, both from
    // the one TranslateMessage of x's key.
    ctx.shared.borrow_mut().gui.pending_chars.clear();
    let german = Some(KeyOrigin { hkl: GERMAN.hkl(), scan: 0x2D, ..KeyOrigin::default() });
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.push_input(RawInput::Key { vk: 0xBB, down: true, ch: Some('=' as u32), origin: ahead(0x0D), given: None });
        // The accent of a dead key the desktop held in Polish: gone.
        shared.gui.push_input(RawInput::Key { vk: VK_PACKET, down: true, ch: Some('~' as u32), origin: ahead(0), given: None });
        shared.gui.push_input(RawInput::Key { vk: 0x58, down: true, ch: Some('x' as u32), origin: german, given: None });
    }
    while fetch_message(&ctx, &mut program, 0, WM_KEYDOWN, WM_KEYUP, true, false).is_some() {}
    let chars: Vec<(u32, u32)> = ctx.shared.borrow().gui.pending_chars.iter().map(|m| (m.message, m.wparam)).collect();
    assert_eq!(chars, [(WM_DEADCHAR, '´' as u32), (WM_CHAR, '´' as u32), (WM_CHAR, 'x' as u32)]);
    let mut shared = ctx.shared.borrow_mut();
    let x = shared.gui.pending_chars[1].lparam;
    shared.gui.pending_chars.pop_front();
    shared.gui.posted.clear();
    assert!(post_key_chars(&mut shared.gui, 0x12, Some(x)));
    let posted: Vec<u32> = shared.gui.posted.iter().map(|m| m.wparam).collect();
    assert_eq!(posted, ['´' as u32, 'x' as u32], "in order");
    assert!(shared.gui.pending_chars.is_empty());
}

#[test]
fn get_key_state_answers_as_windows_does_for_each_side() {
    // #34: Qt tests GetKeyState(VK_LCONTROL) & 0x80. Windows gives a
    // held key as the SHORT 0xFF80 (bit 0 when toggled), so both 0x80
    // and 0x8000 are set; the right-hand keys are up when the left
    // ones (the only ones OTW's keyboard gives) are held.
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    ctx.shared.borrow_mut().gui.keys[0x11] = 0x81;
    ctx.shared.borrow_mut().gui.keys[0x12] = 0x80;
    ctx.shared.borrow_mut().gui.async_keys[0x11] = 0x81;
    let mut call = |name: &str, vk: u32| dispatch(&ctx, &mut memory, &ImportName::ByName(name.into()), &[vk], 0).unwrap().value;
    assert_eq!(call("GetKeyState", 0x11), 0xFFFF_FF81);
    assert_eq!(call("GetKeyState", 0xA2), 0xFFFF_FF81, "VK_LCONTROL");
    assert_eq!(call("GetKeyState", 0xA3), 0, "VK_RCONTROL");
    assert_eq!(call("GetKeyState", 0xA4), 0xFFFF_FF80, "VK_LMENU");
    assert_eq!(call("GetKeyState", 0xA5), 0, "VK_RMENU: no AltGr");
    assert_eq!(call("GetKeyState", 0x41), 0);
    assert_eq!(call("GetAsyncKeyState", 0xA2), 0xFFFF_8000);
    assert_eq!(call("GetKeyboardState", 0x2000), 1);
    let keys = memory.read_bytes(0x2000, 256).unwrap();
    assert_eq!((keys[0xA2], keys[0xA3], keys[0xA4], keys[0xA5]), (0x81, 0, 0x80, 0));
}

/// A Qt-like main window 0x10 that disabled itself (WS_DISABLED, as Qt
/// blocks a window under a modal dialog) and the modal dialog 0x20 it
/// owns, active, with the focus on its edit box 0x22.
fn main_window_under_a_modal_dialog(ctx: &ApiContext) {
    let mut shared = ctx.shared.borrow_mut();
    // (Each was active once: the owner before its dialog.)
    let window = |hwnd: u32, class: &str| GuestWindow { hwnd, class: class.into(), wndproc: PROGRAM_PROC, visible: true, width: 300, height: 200, props: vec![(ACTIVATED_PROP.into(), 1)], ..Default::default() };
    shared.gui.windows.push(GuestWindow { disabled: true, ..window(0x10, "Qt653QWindowIcon") });
    shared.gui.windows.push(GuestWindow { owner: 0x10, ..window(0x20, "#32770") });
    shared.gui.windows.push(GuestWindow { parent: 0x20, style: WS_CHILD, ..window(0x22, "Edit") });
    shared.gui.active_hwnd = 0x20;
    shared.gui.focus_hwnd = 0x22;
}

#[test]
fn the_owner_of_a_common_dialog_that_closes_is_activated_and_focused_even_while_disabled() {
    // #136: NotepadNext (Qt 6) disables its window itself while the Save
    // As dialog is up and enables it only after the dialog is gone. The
    // common dialog activates its owner as it closes (Wine's EndDialog:
    // SetForegroundWindow(owner)); activation gives the focus to the
    // window activated even though it is disabled, so Qt sees
    // WM_SETFOCUS, makes it its focus window again, and runs its Ctrl
    // shortcuts for it.
    let ctx = ApiContext::default();
    let mut program = Program::default();
    main_window_under_a_modal_dialog(&ctx);
    // What the file dialog does as it ends (controls.rs).
    destroy_window(&ctx, &mut program, 0x20);
    // The owner is disabled: destroying the dialog activates nothing.
    assert_eq!(ctx.shared.borrow().gui.active_hwnd, 0);
    program.sent.clear();
    activate(&ctx, &mut program, 0x10, 1);
    // (Its WM_WINDOWPOSCHANGING first, #882.)
    assert_eq!(program.sent.remove(0).1, WM_WINDOWPOSCHANGING);
    assert_eq!(
        program.sent,
        [(0x10, WM_ACTIVATEAPP, 1, 0), (0x10, WM_NCACTIVATE, 1, 0), (0x10, WM_ACTIVATE, 1, 0), (0x10, WM_SETFOCUS, 0, 0)]
    );
    let shared = ctx.shared.borrow();
    assert_eq!((shared.gui.active_hwnd, shared.gui.focus_hwnd), (0x10, 0x10));
    drop(shared);
    // SetFocus itself still refuses a disabled window.
    assert_eq!(set_focus(&ctx, &mut program, 0x10), 0x10);
    ctx.shared.borrow_mut().gui.focus_hwnd = 0;
    assert_eq!(set_focus(&ctx, &mut program, 0x10), 0);
    assert_eq!(ctx.shared.borrow().gui.focus_hwnd, 0);
}

#[test]
fn an_active_owned_window_that_goes_passes_the_activation_to_its_owner_if_it_can_take_it() {
    // Wine's WINPOS_ActivateOtherWindow: the owner if it is on show and
    // enabled, else the topmost window that can be activated.
    for destroy in [false, true] {
        let ctx = ApiContext::default();
        let mut program = Program::default();
        main_window_under_a_modal_dialog(&ctx);
        // Another window, above the owner in the z-order.
        ctx.shared.borrow_mut().gui.windows.insert(1, GuestWindow { hwnd: 0x30, wndproc: PROGRAM_PROC, visible: true, ..Default::default() });
        // Enabled again first (as a modal dialog's owner is): the owner.
        ctx.shared.borrow_mut().gui.window_mut(0x10).unwrap().disabled = false;
        if destroy {
            destroy_window(&ctx, &mut program, 0x20);
        } else {
            show_window(&ctx, &mut program, 0x20, 0);
        }
        let shared = ctx.shared.borrow();
        assert_eq!((shared.gui.active_hwnd, shared.gui.focus_hwnd), (0x10, 0x10), "destroyed: {destroy}");
        drop(shared);
        assert!(program.sent.iter().any(|&(hwnd, message, _, _)| (hwnd, message) == (0x10, WM_SETFOCUS)));
        // Still disabled: not the owner, but the next window that can be.
        let ctx = ApiContext::default();
        main_window_under_a_modal_dialog(&ctx);
        // (One that was active once: #1832, a window never active is not
        // given the activation.)
        ctx.shared.borrow_mut().gui.windows.insert(0, GuestWindow { hwnd: 0x30, wndproc: PROGRAM_PROC, visible: true, props: vec![(ACTIVATED_PROP.into(), 1)], ..Default::default() });
        if destroy {
            destroy_window(&ctx, &mut program, 0x20);
        } else {
            show_window(&ctx, &mut program, 0x20, 0);
        }
        assert_eq!(ctx.shared.borrow().gui.active_hwnd, 0x30, "destroyed: {destroy}");
    }
}

#[test]
fn a_window_of_size_zero_is_not_one_the_user_sees() {
    // #135: WiX Burn's message window, CreateWindowExW(WS_EX_TOOLWINDOW,
    // "WixBurnMessageWindow", NULL, WS_POPUP | WS_VISIBLE,
    // CW_USEDEFAULT, 8, 0, 0, ...): on show, but nothing to see; it may
    // not take the foreground (nor the keyboard on the desktop).
    let burn = GuestWindow { hwnd: 0x10, style: 0x8000_0000, ex_style: 0x80, visible: true, ..Default::default() };
    assert!(!shown_to_the_user(&burn));
    assert!(shown_to_the_user(&GuestWindow { width: 485, height: 300, ..burn.clone() }));
    assert!(!shown_to_the_user(&GuestWindow { width: 485, height: 300, visible: false, ..burn }));
}

#[test]
fn set_window_long_gives_back_the_style_get_window_long_gave() {
    // Qt reads the style, sets or clears WS_DISABLED and writes it back;
    // the value SetWindowLong returns has WS_VISIBLE and WS_DISABLED as
    // GetWindowLong has them. (A top-level window keeps
    // WS_CLIPSIBLINGS, which CreateWindowEx gave it: #953.)
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: 0x10, style: 0x04CF_0000, visible: true, ..Default::default() });
    let mut call = |name: &str, args: &[u32]| dispatch(&ctx, &mut memory, &ImportName::ByName(name.into()), args, 0).unwrap().value;
    assert_eq!(call("GetWindowLongA", &[0x10, (-16i32) as u32]), 0x14CF_0000);
    assert_eq!(call("SetWindowLongA", &[0x10, (-16i32) as u32, 0x18CF_0000]), 0x14CF_0000);
    assert_eq!(call("SetWindowLongA", &[0x10, (-16i32) as u32, 0x10CF_0000]), 0x1CCF_0000);
    assert_eq!(call("IsWindowEnabled", &[0x10]), 1);
}

/// A program whose window procedure notes WM_STYLECHANGING and
/// WM_STYLECHANGED (wParam, styleOld, styleNew) and, told of a
/// GWL_STYLE change, adds `added` to styleNew.
struct StyleProgram {
    memory: crate::win32::nt6::testing::Sparse,
    seen: Vec<(u32, i32, u32, u32)>,
    added: u32,
}

impl GuestMemory for StyleProgram {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        assert_eq!(func, PROGRAM_PROC);
        let (msg, wparam, lparam) = (args[1], args[2], args[3]);
        if msg == WM_STYLECHANGING || msg == WM_STYLECHANGED {
            let (old, new) = (self.memory.read_u32(lparam).unwrap(), self.memory.read_u32(lparam + 4).unwrap());
            self.seen.push((msg, wparam as i32, old, new));
            if msg == WM_STYLECHANGING && wparam as i32 == -16 {
                let _ = self.memory.write_u32(lparam + 4, new | self.added);
            }
        }
        Some(0)
    }
}

/// #634: SetWindowLong(GWL_STYLE) sends WM_STYLECHANGING with a
/// STYLESTRUCT (the style as GetWindowLong gives it, and the one
/// asked for), takes the styleNew the window leaves, and sends
/// WM_STYLECHANGED with the old and the one taken; GWL_EXSTYLE the
/// same, WS_EX_TOPMOST not changed by it (Wine's set_window_long); a
/// minimized window stays so. Both layouts (SetWindowLongPtr is
/// served by SetWindowLong for these).
#[test]
fn set_window_long_of_a_style_sends_style_changing_and_changed() {
    for ptr_size in [4, 8] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = ptr_size == 8;
        let mut program = StyleProgram { memory: crate::win32::nt6::testing::Sparse::new(ptr_size), seen: Vec::new(), added: 0x4 };
        ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: 0x10, style: 0x04CF_0000, visible: true, wndproc: PROGRAM_PROC, ..Default::default() });
        let call = |program: &mut StyleProgram, name: &str, args: &[u32]| dispatch(&ctx, program, &ImportName::ByName(name.into()), args, 0).unwrap().value;
        assert_eq!(call(&mut program, "SetWindowLongA", &[0x10, (-16i32) as u32, 0x18CF_0000]), 0x14CF_0000, "{ptr_size}");
        // (WS_CLIPSIBLINGS kept on a top-level window, #953.)
        assert_eq!(program.seen, vec![(WM_STYLECHANGING, -16, 0x14CF_0000, 0x18CF_0000), (WM_STYLECHANGED, -16, 0x14CF_0000, 0x1CCF_0004)], "{ptr_size}");
        assert_eq!(call(&mut program, "GetWindowLongA", &[0x10, (-16i32) as u32]), 0x1CCF_0004, "{ptr_size}: what the window left");
        assert_eq!(call(&mut program, "IsWindowEnabled", &[0x10]), 0);
        program.seen.clear();
        ctx.shared.borrow_mut().gui.window_mut(0x10).unwrap().ex_style = 0x8;
        assert_eq!(call(&mut program, "SetWindowLongA", &[0x10, (-20i32) as u32, 0x200]), 0x8, "{ptr_size}");
        // (WS_EX_WINDOWEDGE for its WS_THICKFRAME, #953.)
        assert_eq!(program.seen, vec![(WM_STYLECHANGING, -20, 0x8, 0x200), (WM_STYLECHANGED, -20, 0x8, 0x308)], "{ptr_size}: WS_EX_TOPMOST stays");
        assert_eq!(call(&mut program, "GetWindowLongA", &[0x10, (-20i32) as u32]), 0x308);
        // Minimized: WS_MINIMIZE kept.
        ctx.shared.borrow_mut().gui.window_mut(0x10).unwrap().minimized = true;
        program.added = 0;
        call(&mut program, "SetWindowLongA", &[0x10, (-16i32) as u32, 0x10CF_0000]);
        assert_eq!(call(&mut program, "GetWindowLongA", &[0x10, (-16i32) as u32]), 0x34CF_0000, "{ptr_size}");
        // No such window: 0, nothing sent.
        program.seen.clear();
        assert_eq!(call(&mut program, "SetWindowLongA", &[0x99, (-16i32) as u32, 0]), 0);
        assert!(program.seen.is_empty());
    }
}
