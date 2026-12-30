//! A key whose press closed the only window of the program typed to
//! (the N of Alt+N in a "save the changes?" box): its release, and the
//! modifier's, as Windows gave them (windows-oracle keys3007.c, #3007).
//! No key stays down for the window the program makes next, nor for the
//! program behind it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::GuestWindow;
use crate::win32::keystate::held;
use super::keyboard2077_tests::{program, typed};
use super::keyboard_tests::Keyboard;
use super::windowpos_tests::{PROGRAM_PROC, Program};

const ORACLE: &str = include_str!("testdata/keys3007-windows.txt");

type Message = (u32, u32, u32);

/// One sequence of keys3007.c on Windows (Server 2025 and 2022 alike).
#[derive(Default)]
struct Section {
    /// The keys typed over A, which closes on the last one's press.
    downs: Vec<(u32, bool)>,
    /// Their releases.
    ups: Vec<(u32, bool)>,
    /// X pressed and let go over A2.
    x: Vec<(u32, bool)>,
    /// The key messages A got, the window that got the releases (B, or
    /// A2 when it was made under the keys) and A2 for X.
    a: Vec<Message>,
    released: Vec<(String, Message)>,
    a2: Vec<Message>,
    /// GetKeyState's Ctrl, Shift, Alt and N for thread T: A closed, the
    /// keys let go, X typed.
    t: Vec<[bool; 4]>,
}

fn section(title: &str) -> Section {
    let mut lines = ORACLE.lines().skip_while(|l| *l != title);
    assert!(lines.next().is_some(), "no section {title:?}");
    let mut section = Section::default();
    for line in lines.take_while(|l| !l.starts_with("## ")) {
        let words: Vec<&str> = line.split(' ').collect();
        let hex = |at: usize| u32::from_str_radix(words[at], 16).unwrap();
        if line.starts_with("-- SendInput ") {
            let key = (hex(2), words[3] == "down:");
            match key {
                (0x58, _) => section.x.push(key),
                (_, true) => section.downs.push(key),
                (_, false) => section.ups.push(key),
            }
        } else if line.starts_with("T: ") {
            let at = words.iter().position(|w| *w == "keys").unwrap();
            section.t.push([2, 4, 6, 8].map(|i| words[at + i] == "1"));
        } else {
            let message = match words[1] {
                "WM_KEYDOWN" => WM_KEYDOWN,
                "WM_KEYUP" => WM_KEYUP,
                "WM_SYSKEYDOWN" => WM_SYSKEYDOWN,
                "WM_SYSKEYUP" => WM_SYSKEYUP,
                other => panic!("{other}"),
            };
            let message = (message, hex(2), hex(3));
            match (words[0], section.ups.is_empty(), section.x.is_empty()) {
                ("A:", true, _) => section.a.push(message),
                (who, false, true) => section.released.push((who.trim_end_matches(':').into(), message)),
                ("A2:", false, false) => section.a2.push(message),
                _ => panic!("{line}"),
            }
        }
    }
    assert!(section.t.len() == 3 && section.a.len() == section.downs.len() && section.released.len() == section.ups.len() && section.a2.len() == 2, "{title}");
    section
}

const TITLES: [&str; 6] =
    ["## Alt+N closes A", "## Ctrl+N closes A", "## Shift+N closes A", "## Alt alone closes A", "## Ctrl alone closes A", "## Alt+N closes A, A2 made under the keys"];

/// GetKeyState's Ctrl, Shift, Alt and N.
fn keys(ctx: &ApiContext, program: &mut Program) -> [bool; 4] {
    [0x11, 0x10, 0x12, 0x4E].map(|vk| dispatch(ctx, program, &ImportName::ByName("GetKeyState".into()), &[vk], 0).unwrap().value & 0x8000 != 0)
}

/// The program's next window, A2, made and activated.
fn second_window(ctx: &ApiContext, program: &mut Program) {
    ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: 0x20, class: "Main".into(), wndproc: PROGRAM_PROC, visible: true, width: 300, height: 200, ..Default::default() });
    activate(ctx, program, 0x20, 1);
    ctx.shared.borrow_mut().gui.focus_hwnd = 0x20;
}

/// The program typed to (thread T of the probe): A closes on the press,
/// and what T reads and A2 gets is what Windows gave. `told`: a desktop
/// tells of the keyboard and the releases go to the program behind, which
/// took the foreground; else the program is alone, the foreground stays
/// its own and the releases come to it with no window to take them.
fn typed_to(title: &str, told: bool) {
    let _keyboard = Keyboard::new();
    let windows = section(title);
    let under = title.ends_with("under the keys");
    let (ctx, mut program) = program();
    activate(&ctx, &mut program, 0x10, 1);
    let type_keys = |ctx: &ApiContext, program: &mut Program, keys: &[(u32, bool)], here: bool| {
        for &(vk, down) in keys.iter().filter(|_| told) {
            held::pressed(vk, down);
        }
        if here { typed(ctx, program, keys).0 } else { Vec::new() }
    };
    assert_eq!(type_keys(&ctx, &mut program, &windows.downs, true), windows.a, "{title}: A's");
    destroy_window(&ctx, &mut program, 0x10);
    if told {
        crate::win32::foreground::set_by_user(0, 0);
    }
    assert_eq!(keys(&ctx, &mut program), windows.t[0], "{title}: A closed, the keys held");
    if under {
        second_window(&ctx, &mut program);
    }
    let seen = type_keys(&ctx, &mut program, &windows.ups, under || !told);
    let a2s: Vec<Message> = windows.released.iter().filter(|(who, _)| who == "A2").map(|&(_, m)| m).collect();
    assert_eq!(seen, a2s, "{title}: the releases");
    assert_eq!(keys(&ctx, &mut program), windows.t[1], "{title}: the keys let go");
    assert_eq!(windows.t[1], [false; 4]);
    if !under {
        second_window(&ctx, &mut program);
        assert_eq!(keys(&ctx, &mut program), [false; 4], "{title}: A2 made");
    }
    assert_eq!(type_keys(&ctx, &mut program, &windows.x, true), windows.a2, "{title}: X is a plain key for A2");
    assert_eq!(keys(&ctx, &mut program), windows.t[2], "{title}: X typed");
    let shared = ctx.shared.borrow();
    let down: Vec<usize> = (0..256).filter(|&vk| shared.gui.keys[vk] & 0x80 != 0 || shared.gui.async_keys[vk] & 0x80 != 0).collect();
    assert_eq!(down, [] as [usize; 0], "{title}: no key left down");
}

#[test]
fn a_program_whose_window_closed_on_a_keys_press_has_no_key_down_for_its_next_window() {
    for title in TITLES {
        typed_to(title, true);
        typed_to(title, false);
    }
    // What it settles: with no window the thread reads the keyboard's
    // keys; the window made under them gets N's release as a system key
    // and Alt's as a plain one.
    assert_eq!(section(TITLES[0]).t, [[false, false, true, true], [false; 4], [false; 4]]);
    assert_eq!(section(TITLES[5]).released, [("A2".to_string(), (WM_SYSKEYUP, 0x4E, 0xE031_0001)), ("A2".to_string(), (WM_KEYUP, 0x12, 0xC038_0001))]);
}

/// The releases were made messages for A already (a PeekMessage that
/// looked for another message) when it closed: they go with the window,
/// and the keys are up all the same.
#[test]
fn releases_that_went_with_the_closed_window_let_the_keys_go() {
    for (modifier, generic) in [(0xA4, 0x12), (0xA5, 0x12), (0xA2, 0x11), (0xA3, 0x11), (0xA0, 0x10), (0xA1, 0x10), (0x5B, 0x5B)] {
        let _keyboard = Keyboard::new();
        let (ctx, mut program) = program();
        typed(&ctx, &mut program, &[(modifier, true), (0x4E, true)]);
        for vk in [0x4E, modifier] {
            let event = RawInput::Key { vk, down: false, ch: None, origin: None, given: None };
            assert!(route_input(&ctx, &mut program, event));
        }
        let state = |vk: usize| ctx.shared.borrow().gui.keys[vk] & 0x80 != 0;
        assert!(state(generic as usize) && state(modifier as usize) && state(0x4E), "{modifier:#x}: down until the messages are taken");
        destroy_window(&ctx, &mut program, 0x10);
        assert!(!ctx.shared.borrow().gui.queue.iter().any(|m| (WM_KEYDOWN..=WM_SYSKEYUP).contains(&m.message)), "{modifier:#x}: no window gets them");
        assert!(!state(generic as usize) && !state(modifier as usize) && !state(0x4E), "{modifier:#x}: let go");
        second_window(&ctx, &mut program);
        let (seen, _) = typed(&ctx, &mut program, &[(0x58, true), (0x58, false)]);
        assert_eq!(seen, [(WM_KEYDOWN, 0x58, 0x002D_0001), (WM_KEYUP, 0x58, 0xC02D_0001)], "{modifier:#x}: X is a plain key");
    }
}

/// The program behind (B of the probe): activated as A closes, with the
/// keyboard's keys, it gets the releases as Windows gave them. Alt let go
/// alone is WM_SYSKEYUP and opens no menu bar: B never saw it go down.
#[test]
fn the_program_behind_gets_the_releases_of_the_keys_that_closed_the_one_in_front() {
    for title in &TITLES[..5] {
        let _keyboard = Keyboard::new();
        let windows = section(title);
        let (ctx, mut program) = program();
        deactivate_program(&ctx, &mut program);
        crate::win32::foreground::set_by_user(0, 0);
        for &(vk, down) in &windows.downs {
            held::pressed(vk, down);
        }
        activate(&ctx, &mut program, 0x10, 1);
        for &(vk, down) in &windows.ups {
            held::pressed(vk, down);
        }
        let (seen, menu) = typed(&ctx, &mut program, &windows.ups);
        let bs: Vec<Message> = windows.released.iter().map(|&(_, m)| m).collect();
        assert!(windows.released.iter().all(|(who, _)| who == "B"));
        assert_eq!(seen, bs, "{title}");
        assert!(!menu, "{title}: no SC_KEYMENU");
        assert_eq!(keys(&ctx, &mut program), [false; 4], "{title}");
    }
    assert_eq!(section(TITLES[0]).released[1].1, (WM_KEYUP, 0x12, 0xC038_0001), "Alt after Alt+N: a plain key");
    assert_eq!(section(TITLES[3]).released[0].1, (WM_SYSKEYUP, 0x12, 0xC038_0001), "Alt alone: a system key");
}

/// Alt+Tab on the desktop: the program in front got Alt's press; Tab is
/// the desktop's, which lets Alt go for the program with a key between
/// (`shell::launcher::keys_for_program`: 0xE8 down and up, then Alt up),
/// and Alt's real release brings the other program to the front. Alt is
/// down for neither, no menu bar opens, and the first program has no key
/// down when it comes back.
#[test]
fn an_app_switch_under_alt_leaves_alt_down_for_neither_program() {
    let _keyboard = Keyboard::new();
    let (ctx, mut program) = program();
    activate(&ctx, &mut program, 0x10, 1);
    held::pressed(0xA4, true);
    typed(&ctx, &mut program, &[(0xA4, true)]);
    assert_eq!(keys(&ctx, &mut program), [false, false, true, false]);
    held::pressed(0x09, true);
    let (seen, menu) = typed(&ctx, &mut program, &[(0xE8, true), (0xE8, false), (0x12, false)]);
    assert_eq!(seen.last().map(|m| (m.0, m.1)), Some((WM_KEYUP, 0x12)), "a key went down under Alt: no menu key");
    assert!(!menu);
    assert_eq!(keys(&ctx, &mut program), [false; 4], "let go for it, though Alt is still held");
    held::pressed(0x09, false);
    held::pressed(0xA4, false);
    // The program picked takes the foreground: no key is down for it.
    deactivate_program(&ctx, &mut program);
    crate::win32::foreground::set_by_user(0, 0);
    let mut picked = crate::win32::GuiState::default();
    assert!(held::foreground_taken(&mut picked, 1));
    assert!(picked.keys.iter().chain(picked.async_keys.iter()).all(|state| state & 0x80 == 0));
    // And back, Alt held again for the switch and let go.
    held::pressed(0xA4, true);
    held::pressed(0x09, true);
    held::pressed(0x09, false);
    held::pressed(0xA4, false);
    activate(&ctx, &mut program, 0x10, 1);
    assert_eq!(keys(&ctx, &mut program), [false; 4]);
    let (seen, _) = typed(&ctx, &mut program, &[(0x58, true), (0x58, false)]);
    assert_eq!(seen, [(WM_KEYDOWN, 0x58, 0x002D_0001), (WM_KEYUP, 0x58, 0xC02D_0001)]);
}

/// Alt's release reaches a program that never got Alt's press and was
/// not handed the foreground first (its keys were not made the
/// keyboard's): whether a key went down under Alt is still the
/// keyboard's to say, so after Alt+N it is WM_KEYUP, and no menu bar
/// opens either way.
#[test]
fn alt_let_go_for_a_program_that_never_saw_it_pressed_opens_no_menu_bar() {
    for (title, alt_up) in [(TITLES[0], WM_KEYUP), (TITLES[3], WM_SYSKEYUP)] {
        let _keyboard = Keyboard::new();
        let windows = section(title);
        let (ctx, mut program) = program();
        for &(vk, down) in windows.downs.iter().chain(&windows.ups) {
            held::pressed(vk, down);
        }
        let (seen, menu) = typed(&ctx, &mut program, &windows.ups);
        let last = seen.last().unwrap();
        assert_eq!((last.0, last.1), (alt_up, 0x12), "{title}");
        assert!(!menu, "{title}: no SC_KEYMENU");
        assert_eq!(keys(&ctx, &mut program), [false; 4], "{title}");
    }
}
