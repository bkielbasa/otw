//! The probe's round r1639 (#1639; run 51320944469, Server 2025 kept,
//! Server 2022 the same but for the last error of the two odd menus):
//! what TrackPopupMenu and TrackPopupMenuEx answer, and the last error
//! (42 before), for each way a popup ends, replayed step by step.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const KEPT_R1639: &str = include_str!("../testdata/ncmouse1600-r1639-windows.txt");
const TPM_RETURNCMD: u32 = 0x100;
const TPM_NONOTIFY: u32 = 0x80;
/// Where the probe's TPMPARAMS is.
const PARAMS: u32 = 0x61_0000;

fn call(p: &mut Probe, name: &str, args: &[u32]) -> u32 {
    let ctx = p.ctx;
    crate::win32::menu::dispatch(ctx, p, name, args, args.len()).unwrap().value
}

/// The round's menus: the tracked popup "&Alpha" (201) and "&Beta" with
/// "&Gamma" (203); "&Delta" (204, grayed) and "&Epsilon" (205); an empty
/// one.
fn round(p: &mut Probe) {
    p.round = true;
    p.r1639 = true;
    let ctx_menu = call(p, "CreatePopupMenu", &[]);
    let ctx_sub = call(p, "CreatePopupMenu", &[]);
    let gamma = p.cstr("&Gamma");
    call(p, "AppendMenuA", &[ctx_sub, 0, 203, gamma]);
    let alpha = p.cstr("&Alpha");
    call(p, "AppendMenuA", &[ctx_menu, 0, 201, alpha]);
    let beta = p.cstr("&Beta");
    call(p, "AppendMenuA", &[ctx_menu, 0x10, ctx_sub, beta]);
    let dis = call(p, "CreatePopupMenu", &[]);
    let delta = p.cstr("&Delta");
    call(p, "AppendMenuA", &[dis, 1, 204, delta]);
    let epsilon = p.cstr("&Epsilon");
    call(p, "AppendMenuA", &[dis, 0, 205, epsilon]);
    let empty = call(p, "CreatePopupMenu", &[]);
    (p.ctx_menu, p.ctx_sub, p.dis, p.empty) = (ctx_menu, ctx_sub, dis, empty);
}

/// The probe's `app_message`: what the helper's WM_APP asked for.
pub(super) fn app_message(p: &mut Probe, hwnd: u32, code: u32) {
    let ctx = p.ctx;
    match code {
        1 => {
            p.lines.push(format!("app {} destroy", p.depth));
            p.depth += 1;
            destroy_window(ctx, p, hwnd);
            p.depth -= 1;
            let gone = !is_window(ctx, hwnd);
            p.lines.push(format!("app destroyed {}", gone as u32));
        }
        2 | 4 => {
            ctx.shared.borrow_mut().last_error = 42;
            let (x, y) = parts(p).client;
            let (menu, win) = (p.ctx_menu, p.win);
            p.depth += 1;
            let r = call(p, "TrackPopupMenu", &[menu, if code == 2 { TPM_RETURNCMD } else { 0 }, (x + 30) as u32, (y + 30) as u32, 0, win, 0]);
            p.depth -= 1;
            let error = ctx.shared.borrow().last_error;
            p.lines.push(format!("app nested returned {} error {error}", r as i32));
        }
        _ => {
            ctx.shared.borrow_mut().last_error = 42;
            let r = call(p, "EndMenu", &[]);
            let error = ctx.shared.borrow().last_error;
            p.lines.push(format!("app EndMenu {r} error {error}"));
        }
    }
}

/// The probe's `tracked_how` (and its bad-argument steps, which print
/// only the answer): `how` 0 TrackPopupMenu, 1 TrackPopupMenuEx without
/// TPMPARAMS, 2 with cbSize 0, 3 with it right.
fn tracked_how(p: &mut Probe, menu: u32, flags: u32, owner: u32, how: u32, events: Vec<RawInput>, alive: bool) {
    let ctx = p.ctx;
    for event in events {
        ctx.shared.borrow_mut().gui.push_input(event);
    }
    let (x, y) = parts(p).client;
    p.memory.write_bytes(PARAMS, &[0; 20]).unwrap();
    p.memory.write_u32(PARAMS, if how == 3 { 20 } else { 0 }).unwrap();
    p.depth = 1;
    ctx.shared.borrow_mut().last_error = 42;
    let (name, r) = if how == 0 {
        ("TrackPopupMenu", call(p, "TrackPopupMenu", &[menu, flags, x as u32, y as u32, 0, owner, 0]))
    } else {
        ("TrackPopupMenuEx", call(p, "TrackPopupMenuEx", &[menu, flags, x as u32, y as u32, owner, if how == 1 { 0 } else { PARAMS }]))
    };
    let error = ctx.shared.borrow().last_error;
    p.depth = 0;
    p.lines.push(format!("{name} returned {} error {error}", r as i32));
    deliver(p, Vec::new());
    if alive {
        let win = p.win;
        let same = call(p, "GetSystemMenu", &[win, 0]) == crate::win32::menu::sys_menu(ctx, win);
        p.lines.push(format!("owner alive {} sys same {}", is_window(ctx, owner) as u32, same as u32));
    }
}

/// Do a step of the round; OTW's lines.
fn do_step(p: &mut Probe, name: &str) -> Vec<String> {
    let ctx = p.ctx;
    p.eat = false;
    begin(p, false);
    let at = parts(p);
    let (wx, wy, ww, wh) = ctx.shared.borrow().gui.window(p.win).map(|w| (w.x, w.y, w.width, w.height)).unwrap();
    let part = name.split_once(": ").unwrap().1;
    let (ctx_menu, win) = (p.ctx_menu, p.win);
    p.lines.clear();
    p.logging = true;
    let mut press = (0, 0);
    // (The flags: the name's but for what happens meanwhile, "flags 0,
    // TrackPopupMenu TPM_RETURNCMD meanwhile" tracks with 0.)
    let head = part.split(", ").filter(|s| !s.contains("meanwhile")).collect::<Vec<_>>().join(", ");
    let flags = if head.contains("TPM_RETURNCMD | TPM_NONOTIFY") {
        TPM_RETURNCMD | TPM_NONOTIFY
    } else if head.contains("TPM_RETURNCMD") {
        TPM_RETURNCMD
    } else if head.contains("TPM_NONOTIFY") {
        TPM_NONOTIFY
    } else {
        0
    };
    let click = |x: i32, y: i32| {
        let mut events = press_release(x, y);
        events.extend(keys(&[VK_ESCAPE, VK_ESCAPE]));
        events
    };
    let tail = part.rsplit(", ").next().unwrap();
    match part {
        // (Bad arguments and odd menus: only the answer is printed.)
        "menu 0" | "menu 0x1234" | "owner 0" | "owner 0x1234" | "owner 0, TPM_RETURNCMD" | "the bar tracked, Escape" | "an empty menu, Escape" | "an empty menu, TPM_RETURNCMD, Escape" => {
            let menu = match part {
                "menu 0" => 0,
                "menu 0x1234" => 0x1234,
                "the bar tracked, Escape" => p.bar,
                _ if part.starts_with("an empty menu") => p.empty,
                _ => ctx_menu,
            };
            let owner = match part {
                "owner 0" | "owner 0, TPM_RETURNCMD" => 0,
                "owner 0x1234" => 0x1234,
                _ => win,
            };
            tracked_how(p, menu, flags, owner, 0, keys(&[VK_ESCAPE]), false);
        }
        _ if part.contains("the owner destroyed meanwhile") => {
            let class_va = p.cstr("ncmouse1600");
            let title_va = p.cstr("W2");
            p.logging = false;
            let w2 = create_window(ctx, p, CreateParams { class: "ncmouse1600".into(), class_va, title: b"W2".to_vec(), title_va, style: WS_OVERLAPPEDWINDOW, x: 560, y: 100, width: 300, height: 200, ..Default::default() });
            show_window(ctx, p, w2, 5);
            set_foreground_window(ctx, p, win);
            deliver(p, Vec::new());
            p.lines.clear();
            p.logging = true;
            p.w2 = w2;
            p.app = 1;
            tracked_how(p, ctx_menu, flags, w2, 0, keys(&[VK_ESCAPE]), true);
            p.w2 = 0;
        }
        _ if part.contains("meanwhile") => {
            p.app = if part.contains("EndMenu") {
                3
            } else if part.contains("TrackPopupMenu TPM_RETURNCMD") {
                2
            } else {
                4
            };
            tracked_how(p, ctx_menu, flags, win, 0, keys(&[VK_ESCAPE, VK_ESCAPE]), true);
        }
        _ if part.contains("grayed Delta") => {
            let menu = p.dis;
            let events = if part.contains("clicked") {
                let mut events = press_release(at.client.0 + 20, at.client.1 + 10);
                events.extend(keys(&[VK_ESCAPE]));
                events
            } else {
                keys(&[VK_DOWN, VK_RETURN, VK_ESCAPE])
            };
            tracked_how(p, menu, flags, win, 0, events, true);
        }
        _ if tail == "Alpha clicked" => tracked_how(p, ctx_menu, flags, win, 0, click(at.client.0 + 20, at.client.1 + 10), true),
        _ if tail == "the client area clicked" => tracked_how(p, ctx_menu, flags, win, 0, click(wx + ww - 40, wy + wh - 40), true),
        _ if tail == "the bar's File clicked" => {
            press = at.item0;
            tracked_how(p, ctx_menu, flags, win, 0, click(at.item0.0, at.item0.1), true);
        }
        _ => {
            let how = if part.starts_with("Ex no params") {
                1
            } else if part.starts_with("Ex cbSize 0") {
                2
            } else if part.starts_with("Ex params") {
                3
            } else {
                0
            };
            let events = match tail {
                "Escape" => keys(&[VK_ESCAPE]),
                "Alpha chosen by Enter" => keys(&[VK_DOWN, VK_RETURN]),
                other => panic!("a step not done here: {other}"),
            };
            tracked_how(p, ctx_menu, flags, win, how, events, true);
        }
    }
    // (What keys a menu that did not open left: the window's.)
    deliver(p, Vec::new());
    p.logging = false;
    p.app = 0;
    finish(p, press, None, false)
}

/// The kept lines of a step as compared: the last error of the bar and
/// of an empty menu tracked left out (Server 2025 says 2, 2022 0).
fn compared(name: &str, lines: Vec<String>) -> Vec<String> {
    let odd = name.contains("the bar tracked") || name.contains("an empty menu");
    lines.into_iter().map(|line| if odd && line.contains(" returned ") { line.split(" error ").next().unwrap().to_string() } else { line }).collect()
}

/// Round r1639 replayed: TrackPopupMenu's and TrackPopupMenuEx's answer
/// and last error for every way a popup ends, each step as Windows.
#[test]
fn round_r1639_track_popup_menu_answers_as_windows() {
    let ctx = context();
    let mut p = probe(&ctx);
    round(&mut p);
    let all: Vec<Step> = kept_steps(KEPT_R1639).into_iter().filter(|s| s.name.starts_with("1639: ")).collect();
    let mut differ = Vec::new();
    for step in &all {
        let ours = compared(&step.name, do_step(&mut p, &step.name));
        let theirs = compared(&step.name, step.lines.clone());
        // (The owner destroyed meanwhile: Windows ends the menu inside
        // DestroyWindow, before WM_DESTROY; OTW's loop sees it gone after,
        // #1651. The answers are compared.)
        let (ours, theirs) = if step.name.contains("the owner destroyed") {
            let keep = |lines: Vec<String>| lines.into_iter().filter(|l| !l.starts_with("msg 2 ")).collect::<Vec<_>>();
            (keep(ours), keep(theirs))
        } else {
            (ours, theirs)
        };
        if ours != theirs {
            differ.push(format!("step {}:\n  Windows:\n    {}\n  OTW:\n    {}", step.name, theirs.join("\n    "), ours.join("\n    ")));
        }
    }
    assert!(differ.is_empty(), "{} of {} steps differ:\n{}", differ.len(), all.len(), differ.join("\n"));
    assert_eq!(all.len(), 36);
}

/// Without TPM_RETURNCMD TrackPopupMenu answers 1 for a menu cancelled
/// (Escape) as for one whose item was chosen; with it the item or 0;
/// the last error 0 (#1639).
#[test]
fn track_popup_menu_answers_one_for_a_cancelled_menu() {
    let ctx = context();
    let mut p = probe(&ctx);
    round(&mut p);
    let (menu, win) = (p.ctx_menu, p.win);
    for (flags, keys_typed, answer) in [(0, &[VK_ESCAPE][..], 1), (TPM_RETURNCMD, &[VK_ESCAPE][..], 0), (0, &[VK_DOWN, VK_RETURN][..], 1), (TPM_RETURNCMD, &[VK_DOWN, VK_RETURN][..], 201), (TPM_NONOTIFY, &[VK_ESCAPE][..], 1)] {
        for event in keys(keys_typed) {
            ctx.shared.borrow_mut().gui.push_input(event);
        }
        ctx.shared.borrow_mut().last_error = 42;
        assert_eq!(call(&mut p, "TrackPopupMenu", &[menu, flags, 300, 300, 0, win, 0]), answer, "flags {flags:x} keys {keys_typed:?}");
        assert_eq!(ctx.shared.borrow().last_error, 0);
        deliver(&mut p, Vec::new());
    }
}

/// Nothing opens, 0 and the error, for a menu that is not there, an
/// owner that is not a window, TPMPARAMS of the wrong size, or a menu
/// already up (#1639).
#[test]
fn track_popup_menu_refuses_what_windows_refuses() {
    let ctx = context();
    let mut p = probe(&ctx);
    round(&mut p);
    let (menu, win) = (p.ctx_menu, p.win);
    p.memory.write_u32(PARAMS, 0).unwrap();
    for (name, args, error) in [
        ("TrackPopupMenu", vec![0, 0, 300, 300, 0, win, 0], 1401),
        ("TrackPopupMenu", vec![0x1234, 0, 300, 300, 0, win, 0], 1401),
        ("TrackPopupMenu", vec![menu, 0, 300, 300, 0, 0, 0], 1400),
        ("TrackPopupMenu", vec![menu, TPM_RETURNCMD, 300, 300, 0, 0x1234, 0], 1400),
        ("TrackPopupMenuEx", vec![menu, 0, 300, 300, win, PARAMS], 87),
    ] {
        ctx.shared.borrow_mut().last_error = 42;
        assert_eq!(call(&mut p, name, &args), 0, "{name} {args:x?}");
        assert_eq!(ctx.shared.borrow().last_error, error, "{name} {args:x?}");
        assert!(!ctx.shared.borrow().gui.windows.iter().any(|w| w.class == "#32768"));
    }
    ctx.shared.borrow_mut().gui.menu_tracking = true;
    assert_eq!(call(&mut p, "TrackPopupMenu", &[menu, 0, 300, 300, 0, win, 0]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 1446);
    ctx.shared.borrow_mut().gui.menu_tracking = false;
}

/// A menu still empty after WM_INITMENUPOPUP opens no loop and answers
/// 0, with or without TPM_RETURNCMD (#1639).
#[test]
fn an_empty_popup_answers_zero() {
    let ctx = context();
    let mut p = probe(&ctx);
    round(&mut p);
    let (menu, win) = (p.empty, p.win);
    for flags in [0, TPM_RETURNCMD] {
        assert_eq!(call(&mut p, "TrackPopupMenu", &[menu, flags, 300, 300, 0, win, 0]), 0);
        assert!(!ctx.shared.borrow().gui.windows.iter().any(|w| w.class == "#32768"));
    }
}

// ── #1640: the system menu's place in the bar ───────────────────────────

/// The probe's `other_menu`: what the menu WM_MENUSELECT names for the
/// system menu's place is.
pub(super) fn other_menu(p: &mut Probe, menu: u32) -> String {
    let count = call(p, "GetMenuItemCount", &[menu]);
    let sub = call(p, "GetSubMenu", &[menu, 0]);
    let id = call(p, "GetMenuItemID", &[menu, 0]);
    let state = call(p, "GetMenuState", &[menu, 0, 0x400]);
    let seen = match p.last_other {
        0 => "first",
        m if m == menu => "same",
        _ => "new",
    };
    p.last_other = menu;
    format!(" [count {count} sub0 {} id0 {id:x} state {state:x} {seen}]", p.menu_name(sub))
}

/// The round's window without a bar (made the first time).
fn w3(p: &mut Probe) -> u32 {
    if p.w3 == 0 {
        let ctx = p.ctx;
        let class_va = p.cstr("ncmouse1600");
        let title_va = p.cstr("W3");
        let w3 = create_window(ctx, p, CreateParams { class: "ncmouse1600".into(), class_va, title: b"W3".to_vec(), title_va, style: WS_OVERLAPPEDWINDOW, x: 560, y: 100, width: 300, height: 200, ..Default::default() });
        crate::win32::menu::sys_menu(ctx, w3);
        show_window(ctx, p, w3, 5);
        p.w3 = w3;
    }
    p.w3
}

/// Do a #1640 step of the round; OTW's lines.
fn do_place_step(p: &mut Probe, name: &str) -> Vec<String> {
    let ctx = p.ctx;
    p.eat = false;
    begin(p, false);
    let at = parts(p);
    let part = name.split_once(": ").unwrap().1;
    let file = |keys_typed: &[u32]| {
        let mut events = press_release(at.item0.0, at.item0.1);
        events.extend(keys(keys_typed));
        events
    };
    let (mut press, mut release) = (at.item0, None);
    let mut alt_space = false;
    let events = match part {
        "File clicked, Right twice, Escape twice" => file(&[VK_RIGHT, VK_RIGHT, VK_ESCAPE, VK_ESCAPE]),
        "File clicked, Left, Escape twice" => file(&[VK_LEFT, VK_ESCAPE, VK_ESCAPE]),
        "F10, Left, Right, Escape" => {
            press = (0, 0);
            keys(&[0x79, VK_LEFT, VK_RIGHT, VK_ESCAPE])
        }
        "Alt+Space, Escape twice" | "no bar, Alt+Space, Escape twice" => {
            press = (0, 0);
            release = Some((0x20, 0));
            alt_space = true;
            keys(&[VK_ESCAPE, VK_ESCAPE])
        }
        "the icon clicked, Escape twice" | "no bar, the icon clicked, Escape twice" => {
            if part.starts_with("no bar") {
                let w3 = w3(p);
                let shared = ctx.shared.borrow();
                let w = shared.gui.window(w3).unwrap();
                let r = crate::win32::menu::sys_icon_rect(w);
                press = (w.x + (r.left + r.right) / 2, w.y + (r.top + r.bottom) / 2);
            } else {
                press = at.icon;
            }
            let mut events = press_release(press.0, press.1);
            events.extend(keys(&[VK_ESCAPE, VK_ESCAPE]));
            events
        }
        other => panic!("a step not done here: {other}"),
    };
    if part.starts_with("no bar") {
        let w3 = w3(p);
        set_foreground_window(ctx, p, w3);
        deliver(p, Vec::new());
        ctx.shared.borrow_mut().gui.last_click = (0, 0, 0, 0, 0);
    }
    p.lines.clear();
    p.logging = true;
    if alt_space {
        // (Alt+Space as TranslateMessage makes it: WM_SYSCHAR to the
        // focus, the Escapes for the loop it starts.)
        for event in events {
            ctx.shared.borrow_mut().gui.push_input(event);
        }
        let focus = ctx.shared.borrow().gui.focus_hwnd;
        send(ctx, p, focus, WM_SYSCHAR, 0x20, 0x2000_0001);
        deliver(p, Vec::new());
    } else {
        deliver(p, events);
    }
    p.logging = false;
    finish(p, press, release, true)
}

/// Round r1639's #1640 steps replayed: WM_MENUSELECT of the system
/// menu's place in the bar (and WM_INITMENU of a window without a bar)
/// names a menu of the window's own, the same one each time, holding
/// the system menu as its one item; GetSystemMenu goes on naming the
/// system menu.
#[test]
fn round_r1639_the_system_menus_place_is_a_menu_of_its_own() {
    let ctx = context();
    let mut p = probe(&ctx);
    round(&mut p);
    let all: Vec<Step> = kept_steps(KEPT_R1639).into_iter().filter(|s| s.name.starts_with("1640: ")).collect();
    let mut differ = Vec::new();
    for step in &all {
        let ours = do_place_step(&mut p, &step.name);
        if ours != step.lines {
            differ.push(format!("step {}:\n  Windows:\n    {}\n  OTW:\n    {}", step.name, step.lines.join("\n    "), ours.join("\n    ")));
        }
    }
    assert!(differ.is_empty(), "{} of {} steps differ:\n{}", differ.len(), all.len(), differ.join("\n"));
    assert_eq!(all.len(), 7);
    let (win, w3) = (p.win, p.w3);
    for hwnd in [win, w3] {
        let sys = crate::win32::menu::sys_menu(&ctx, hwnd);
        assert_eq!(call(&mut p, "GetSystemMenu", &[hwnd, 0]), sys, "GetSystemMenu names the system menu still");
    }
    let place = p.last_other;
    assert_eq!(call(&mut p, "IsMenu", &[place]), 1, "the place's menu lives on");
}
