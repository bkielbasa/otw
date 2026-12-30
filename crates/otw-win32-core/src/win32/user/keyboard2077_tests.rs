//! Tests of the key messages Alt, F10 and Ctrl make, replaying what
//! Windows gave (windows-oracle keys2058.c's round 2077, #2077).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::GuestWindow;
use super::keyboard_tests::Keyboard;
use super::windowpos_tests::{PROGRAM_PROC, Program};

const ORACLE: &str = include_str!("testdata/keys2058-windows.txt");

/// One section of keys2058.c's output on Windows (Server 2025's; 2022's
/// the same): the keys SendInput typed, as `(virtual key, down)`, and the
/// key messages window A got, as `(message, wParam, lParam)`, and whether
/// a WM_SYSCOMMAND SC_KEYMENU came of a key's release (not of a
/// WM_SYSCHAR: the test types no characters).
struct Section {
    keys: Vec<(u32, bool)>,
    messages: Vec<(u32, u32, u32)>,
    menu_by_release: bool,
}

fn section(title: &str) -> Section {
    let mut lines = ORACLE.lines().skip_while(|l| *l != title);
    assert!(lines.next().is_some(), "no section {title:?}");
    let mut section = Section { keys: Vec::new(), messages: Vec::new(), menu_by_release: false };
    let mut chars = false;
    for line in lines.take_while(|l| !l.starts_with("## ")) {
        if let Some(sent) = line.strip_prefix("-- SendInput ") {
            let words: Vec<&str> = sent.split(' ').collect();
            let vk = u32::from_str_radix(words[0], 16).unwrap();
            section.keys.push((vk, words.contains(&"down:")));
            continue;
        }
        let Some(rest) = line.strip_prefix("A: ") else { continue };
        let words: Vec<&str> = rest.split(' ').collect();
        let number = |at: usize| u32::from_str_radix(words[at], 16).unwrap();
        let message = match words[0] {
            "WM_KEYDOWN" => WM_KEYDOWN,
            "WM_KEYUP" => WM_KEYUP,
            "WM_SYSKEYDOWN" => WM_SYSKEYDOWN,
            "WM_SYSKEYUP" => WM_SYSKEYUP,
            "WM_SYSCHAR" | "WM_CHAR" => {
                chars = true;
                continue;
            }
            "WM_SYSCOMMAND" => {
                section.menu_by_release |= number(1) == 0xF100 && !chars;
                continue;
            }
            _ => continue,
        };
        section.messages.push((message, number(1), number(2)));
    }
    section
}

/// A program's main window 0x10 with the focus, its procedure handing
/// every message to DefWindowProc.
pub(super) fn program() -> (ApiContext, Program) {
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

/// `keys` from the keyboard: the key messages the program took, and
/// whether DefWindowProc sent it SC_KEYMENU.
pub(super) fn typed(ctx: &ApiContext, program: &mut Program, keys: &[(u32, bool)]) -> (Vec<(u32, u32, u32)>, bool) {
    for &(vk, down) in keys {
        ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk, down, ch: None, origin: None, given: None });
    }
    let mut seen = Vec::new();
    while let Some(m) = fetch_message(ctx, program, 0, 0, 0, true, false) {
        if matches!(m.message, WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP) {
            seen.push((m.message, m.wparam, m.lparam));
        }
        if m.message != WM_SYSCOMMAND {
            def_window_proc(ctx, program, m.hwnd, m.message, m.wparam, m.lparam);
        }
    }
    let menu = program.sent.iter().any(|&(_, message, wparam, _)| message == WM_SYSCOMMAND && wparam == 0xF100);
    (seen, menu)
}

/// Alt pressed and let go alone, Alt with F4, a letter, Ctrl, Ctrl then
/// Alt, the right Alt, F10, Shift then Alt: each key message (system key
/// or not, its context code and transition bits, its scan code and
/// extended bit) as Windows gives it, and the menu bar's SC_KEYMENU
/// after Alt or F10 alone only.
#[test]
fn alt_f10_and_ctrl_sequences_give_the_key_messages_windows_gives() {
    let titles = [
        "## Alt alone",
        "## Alt+F4",
        "## Alt+X",
        "## Alt+X, Alt let go first",
        "## Ctrl+Alt+Q",
        "## Right Alt+Q",
        "## Right Alt alone",
        "## F10",
        "## Alt, Ctrl, K",
        "## Alt, Ctrl",
        "## Shift, Alt",
    ];
    for title in titles {
        let windows = section(title);
        assert!(!windows.keys.is_empty() && windows.messages.len() == windows.keys.len(), "{title}: {:x?}", windows.messages);
        let (ctx, mut program) = program();
        let (seen, menu) = typed(&ctx, &mut program, &windows.keys);
        assert_eq!(seen, windows.messages, "{title}");
        assert_eq!(menu, windows.menu_by_release, "{title}: SC_KEYMENU");
    }
    // What it settles (Windows Server 2025 and 2022 alike).
    assert_eq!(section("## Alt alone").messages, [(WM_SYSKEYDOWN, 0x12, 0x2038_0001), (WM_SYSKEYUP, 0x12, 0xC038_0001)]);
    assert_eq!(section("## Alt+F4").messages.last(), Some(&(WM_KEYUP, 0x12, 0xC038_0001)));
    assert_eq!(section("## Ctrl+Alt+Q").messages[1], (WM_KEYDOWN, 0x12, 0x2038_0001), "Alt under Ctrl: no system key");
    assert_eq!(section("## Alt, Ctrl").messages[2], (WM_SYSKEYUP, 0x11, 0xE01D_0001), "Ctrl let go under Alt: a system key");
}

/// keys2058.c's first round: window A had Ctrl and Shift down, another
/// thread's window B took the foreground, Ctrl and Shift came up and Alt
/// and F4 went down for B (closing it), and A was activated: with its
/// GetKeyState the keyboard's (Alt down, Ctrl and Shift up), so the F4
/// let go is WM_SYSKEYUP and Alt's release WM_KEYUP, as Windows gave A.
/// No key-up came for Ctrl and Shift.
#[test]
fn a_window_handed_the_foreground_has_the_keyboards_keys_before_its_wm_activate() {
    let _keyboard = Keyboard::new();
    let (ctx, mut program) = program();
    let key_state = |ctx: &ApiContext, program: &mut Program, vk: u32| dispatch(ctx, program, &ImportName::ByName("GetKeyState".into()), &[vk], 0).unwrap().value & 0x8000 != 0;
    for (vk, down) in [(0xA2, true), (0xA0, true)] {
        crate::win32::keystate::held::pressed(vk, down);
    }
    let (seen, _) = typed(&ctx, &mut program, &[(0xA2, true), (0xA0, true)]);
    assert_eq!(seen.len(), 2);
    // B in front: A inactive; B gets the keys.
    deactivate_program(&ctx, &mut program);
    crate::win32::foreground::set_by_user(0, 0);
    for (vk, down) in [(0xA0, false), (0xA2, false), (0xA4, true), (0x73, true)] {
        crate::win32::keystate::held::pressed(vk, down);
    }
    // Not the foreground: the keyboard's already, with no message (Ctrl
    // and Shift up while B is in front, keys2058.c's "B in front" line
    // on; #2088).
    let keys: Vec<bool> = [0x11, 0x10, 0x12].iter().map(|&vk| key_state(&ctx, &mut program, vk)).collect();
    assert_eq!(keys, [false, false, true]);
    // B closed: A activated.
    activate(&ctx, &mut program, 0x10, 1);
    let keys: Vec<bool> = [0x11, 0x10, 0x12].iter().map(|&vk| key_state(&ctx, &mut program, vk)).collect();
    assert_eq!(keys, [false, false, true], "A's keys ctrl 0 shift 0 alt 1, as Windows gave");
    // F4 and Alt up: what Windows gave A, Ctrl and Shift never let go.
    let ups = [(0x73, false), (0xA4, false)];
    for (vk, down) in ups {
        crate::win32::keystate::held::pressed(vk, down);
    }
    let (seen, menu) = typed(&ctx, &mut program, &ups);
    let windows = section("## F4 and Alt up");
    assert_eq!(seen, windows.messages);
    assert_eq!(seen, [(WM_SYSKEYUP, 0x73, 0xE03E_0001), (WM_KEYUP, 0x12, 0xC038_0001)]);
    assert!(!menu, "no menu bar");
    // Activated again while it has the foreground: nothing changes.
    crate::win32::keystate::held::pressed(0xA2, true);
    activate(&ctx, &mut program, 0x10, 1);
    assert!(!key_state(&ctx, &mut program, 0x11));
}

/// A program activated while nothing tells of the keyboard (the headless
/// runner, unit tests that do not) keeps the keys it was routed.
#[test]
fn without_the_keyboard_told_a_window_handed_the_foreground_keeps_its_own_keys() {
    let _keyboard = Keyboard::new();
    let (ctx, mut program) = program();
    typed(&ctx, &mut program, &[(0xA2, true)]);
    deactivate_program(&ctx, &mut program);
    crate::win32::foreground::set_by_user(0, 0);
    activate(&ctx, &mut program, 0x10, 1);
    assert_eq!(ctx.shared.borrow().gui.keys[0x11] & 0x80, 0x80);
}
