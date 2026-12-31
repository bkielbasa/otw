//! The keyboard of MDI's menus (#1556) as Windows does it:
//! scripts/windows-oracle/mdi1057.c round c (windows-oracle run
//! 51291064131, Server 2022; Server 2025 the same but for handles and its
//! work area), kept as testdata/mdi1057c-windows.txt and replayed step by
//! step. The keys each step typed are its "key" lines: the first given to
//! the focused window as Windows' TranslateMessage gives it (WM_SYSCHAR,
//! or F10's WM_SYSKEYDOWN and WM_SYSKEYUP), the rest to the menu loop one
//! at each WM_ENTERIDLE. The menu loop's messages (who gets
//! WM_ENTERMENULOOP, WM_INITMENU, WM_INITMENUPOPUP and WM_EXITMENULOOP,
//! WM_NEXTMENU with its answer, WM_MENUCHAR, the commands) are compared in
//! their order, then what the step left.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::user::mdi::*;
use super::mdi_tests::{context, program, Program};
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
use crate::win32::unicode::WM_MENUCHAR;
use crate::win32::x64::{Layout, View, F};

const KEPT: &str = include_str!("../testdata/mdi1057c-windows.txt");
const MDINEXTMENU: Layout = Layout::new(&[F::P, F::P, F::P]);

fn message_name(msg: u32) -> Option<&'static str> {
    Some(match msg {
        WM_ENTERMENULOOP => "WM_ENTERMENULOOP",
        WM_EXITMENULOOP => "WM_EXITMENULOOP",
        WM_INITMENU => "WM_INITMENU",
        WM_INITMENUPOPUP => "WM_INITMENUPOPUP",
        WM_NEXTMENU => "WM_NEXTMENU",
        WM_SYSCOMMAND => "WM_SYSCOMMAND",
        WM_MENUCHAR => "WM_MENUCHAR",
        WM_COMMAND => "WM_COMMAND",
        WM_SYSCHAR => "WM_SYSCHAR",
        _ => return None,
    })
}

const COMPARED: &[&str] = &["WM_ENTERMENULOOP", "WM_EXITMENULOOP", "WM_INITMENU", "WM_INITMENUPOPUP", "WM_NEXTMENU", "WM_SYSCOMMAND", "WM_MENUCHAR", "WM_COMMAND", "WM_SYSCHAR"];

fn sys_of(p: &Program, hwnd: u32) -> u32 {
    p.ctx.shared.borrow().gui.window(hwnd).and_then(|w| w.props.iter().find(|(k, _)| k == "otw_sysmenu").map(|(_, v)| *v)).unwrap_or(0)
}

/// A menu as the probe names it.
fn menu_name(p: &Program, menu: u32) -> String {
    if menu == 0 {
        return "0".into();
    }
    if menu == p.bar {
        return "bar".into();
    }
    if menu == p.window_menu {
        return "window".into();
    }
    let file = p.ctx.shared.borrow().gui.menus.get(&p.bar).and_then(|m| m.items.iter().find(|i| String::from_utf16_lossy(&i.text) == "&File").map(|i| i.submenu));
    if file == Some(menu) {
        return "file".into();
    }
    if menu == sys_of(p, p.frame) {
        return "framesys".into();
    }
    if let Some(i) = p.children.iter().position(|&c| sys_of(p, c) == menu) {
        return format!("sys{}", (b'A' + i as u8) as char);
    }
    // (Another menu: its item count and its first item's id, as the
    // probe says; "?menu1/FFFFFFFF" for the menu of one item holding the
    // system menu a window without a bar is told of, #1640.)
    let shared = p.ctx.shared.borrow();
    match shared.gui.menus.get(&menu) {
        Some(m) => {
            let id = m.items.first().map_or(u32::MAX, |i| if i.flags & 0x10 != 0 { u32::MAX } else { i.id });
            format!("?menu{}/{id:X}", m.items.len())
        }
        None => "?menu".into(),
    }
}

/// The probe's words for the messages compared.
fn words(p: &mut Program, after: bool, hwnd: u32, msg: u32, wparam: u32, lparam: u32, result: u32) -> Option<String> {
    let name = message_name(msg)?;
    let who = p.name(hwnd);
    if who.starts_with("edit") || who.starts_with('?') || (msg == WM_COMMAND && hwnd != p.frame) {
        return None;
    }
    if after {
        return match msg {
            WM_NEXTMENU => {
                let view = View::new(&p.memory, &MDINEXTMENU, lparam);
                let (menu, next) = (view.get32(p, 1), view.get32(p, 2));
                Some(format!("ret {who} WM_NEXTMENU {result:x} next {} {}", menu_name(p, menu), p.name(next)))
            }
            WM_MENUCHAR => Some(format!("ret {who} WM_MENUCHAR {result:x}")),
            _ => None,
        };
    }
    let rest = match msg {
        WM_INITMENU => format!(" {}", menu_name(p, wparam)),
        WM_INITMENUPOPUP => format!(" {} {} {}", menu_name(p, wparam), lparam & 0xFFFF, lparam >> 16),
        WM_MENUCHAR => format!(" {:04X} {:04X} {}", wparam & 0xFFFF, wparam >> 16, menu_name(p, lparam)),
        WM_NEXTMENU => {
            let view = View::new(&p.memory, &MDINEXTMENU, lparam);
            let menu_in = view.get32(p, 0);
            format!(" {wparam:x} in {}", menu_name(p, menu_in))
        }
        _ => format!(" {wparam:x} {lparam:x}"),
    };
    Some(format!("{who} {name}{rest}"))
}

struct Step {
    name: String,
    keys: Vec<String>,
    lines: Vec<String>,
    state: Vec<String>,
}

/// The kept steps: their keys, the lines compared and the state after.
/// A step that begins with what the one before posted (DefFrameProc's
/// WM_MENUCHAR posts SC_KEYMENU) has that loop left out: its lines start
/// at its own first key's WM_SYSCHAR.
fn steps(kept: &str) -> Vec<Step> {
    let mut out: Vec<Step> = Vec::new();
    let (mut in_state, mut skipping) = (false, false);
    for line in kept.lines() {
        if let Some(name) = line.strip_prefix("step ") {
            out.push(Step { name: name.to_string(), keys: Vec::new(), lines: Vec::new(), state: Vec::new() });
            in_state = false;
            skipping = false;
            continue;
        }
        let Some(step) = out.last_mut() else { continue };
        if line.starts_with(" after ") {
            in_state = true;
            step.state.clear();
            continue;
        }
        if in_state {
            if !(line.starts_with("  msg ") || line.starts_with("  ret ") || line.starts_with("  bar item ")) && line.starts_with("  ") {
                step.state.push(line[2..].to_string());
            }
            continue;
        }
        if let Some(key) = line.strip_prefix("  key ") {
            if step.keys.is_empty() && step.lines.first().is_some_and(|l| l.contains("WM_SYSCOMMAND f100")) {
                step.lines.clear();
                skipping = true;
            }
            step.keys.push(key.to_string());
            continue;
        }
        let (ret, rest) = if let Some(rest) = line.strip_prefix("  msg ") {
            (false, rest)
        } else if let Some(rest) = line.strip_prefix("  ret ") {
            (true, rest)
        } else {
            if line.starts_with("  WM_MENUCHAR to ") || line.starts_with("  WM_NEXTMENU to ") {
                step.lines.push(line.trim().to_string());
            }
            continue;
        };
        let rest = rest.split_once(' ').map_or("", |(_, r)| r).trim_end();
        let who = rest.split(' ').next().unwrap_or("");
        let name = rest.split(' ').nth(1).unwrap_or("");
        if skipping {
            skipping = !(name == "WM_SYSCHAR" && !ret);
            if skipping {
                continue;
            }
        }
        if !COMPARED.contains(&name) || (name == "WM_COMMAND" && who != "frame") {
            continue;
        }
        if ret {
            if name == "WM_NEXTMENU" || name == "WM_MENUCHAR" {
                step.lines.push(format!("ret {rest}"));
            }
        } else {
            step.lines.push(rest.to_string());
        }
    }
    for step in &mut out {
        // (The probe's own list of the system menus: `sys_menus_are_windows`.)
        if let Some(at) = step.state.iter().position(|l| l.starts_with("framesys:")) {
            step.state.truncate(at);
        }
        // (WM_MENUCHAR and WM_NEXTMENU sent by the probe: their answers.)
        if step.name.starts_with("WM_MENUCHAR and WM_NEXTMENU") {
            step.lines.retain(|l| l.starts_with("WM_MENUCHAR to ") || l.starts_with("WM_NEXTMENU to "));
        }
    }
    out
}

fn key_event(name: &str) -> (u32, Option<u32>) {
    match name {
        "Left" => (0x25, None),
        "Right" => (0x27, None),
        "Up" => (0x26, None),
        "Down" => (0x28, None),
        "Escape" => (0x1B, None),
        "Enter" => (0x0D, None),
        "F10" => (0x79, None),
        letter => {
            let c = letter.chars().next().unwrap();
            (c as u32, Some(c.to_ascii_lowercase() as u32))
        }
    }
}

/// The keys after the first: the menu loop's, one at each idle.
fn queue_keys(p: &mut Program, keys: &[String]) {
    for key in keys {
        let (vk, ch) = key_event(key);
        p.pending.push_back(RawInput::Key { vk, down: true, ch, origin: None, given: None });
        p.pending.push_back(RawInput::Key { vk, down: false, ch: None, origin: None, given: None });
    }
}

/// Type `keys`: the first to the focused window, the rest to the menu
/// loop it starts.
fn type_keys(p: &mut Program, keys: &[String]) {
    let ctx = p.ctx;
    queue_keys(p, &keys[1..]);
    let focus = ctx.shared.borrow().gui.focus_hwnd;
    match keys[0].as_str() {
        "Alt+-" => {
            send(ctx, p, focus, WM_SYSCHAR, 0x2D, 0x2000_0001);
        }
        "Alt+Space" => {
            send(ctx, p, focus, WM_SYSCHAR, 0x20, 0x2000_0001);
        }
        "F10" => {
            send(ctx, p, focus, WM_SYSKEYDOWN, 0x79, 1);
            send(ctx, p, focus, WM_SYSKEYUP, 0x79, 0xC000_0001);
        }
        other => panic!("a first key not typed here: {other}"),
    }
}

/// The program's loop: what was posted, dispatched.
fn pump(p: &mut Program) {
    let ctx = p.ctx;
    for _ in 0..100 {
        let Some(m) = fetch_message(ctx, p, 0, 0, 0, true, false) else { break };
        send(ctx, p, m.hwnd, m.message, m.wparam, m.lparam);
    }
}

/// What was posted, taken off the queue unseen: (window, message, wParam,
/// lParam).
fn posted(p: &mut Program) -> Vec<(String, u32, u32, u32)> {
    let ctx = p.ctx;
    let mut out = Vec::new();
    for _ in 0..100 {
        let Some(m) = fetch_message(ctx, p, 0, 0, 0, true, false) else { break };
        if m.message == WM_SYSCOMMAND || m.message == WM_COMMAND {
            out.push((p.name(m.hwnd), m.message, m.wparam, m.lparam));
        }
    }
    out
}

/// The probe's WM_MENUCHAR and WM_NEXTMENU sent to the frame and the
/// active child: its lines.
fn direct(p: &mut Program) -> Vec<String> {
    let ctx = p.ctx;
    let (client, frame) = (p.client, p.frame);
    let active = send(ctx, p, client, WM_MDIGETACTIVE, 0, 0);
    let file = ctx.shared.borrow().gui.menus.get(&p.bar).and_then(|m| m.items.iter().find(|i| String::from_utf16_lossy(&i.text) == "&File").map(|i| i.submenu)).unwrap();
    let sys_c = sys_of(p, p.children[2]);
    let framesys = sys_of(p, frame);
    let (bar, window) = (p.bar, p.window_menu);
    let mut out = Vec::new();
    for (to, h, ch, flags, menu) in [("frame", frame, '-', 0, bar), ("frame", frame, '-', 0x10, file), ("frame", frame, 'x', 0, bar), ("frame", frame, ' ', 0, bar), ("child", active, '-', 0, bar), ("child", active, '-', 0x2010, sys_c)] {
        let r = send(ctx, p, h, WM_MENUCHAR, ch as u32 | flags << 16, menu);
        out.push(format!("WM_MENUCHAR to {to} '{ch}' {flags:04X} {}: {r:08x}", menu_name(p, menu)));
    }
    for menu_in in [bar, framesys, sys_c, file, window] {
        for (to, h, vk) in [("frame", frame, 0x25), ("frame", frame, 0x27), ("child", active, 0x25), ("child", active, 0x27)] {
            let block = p.block(&[menu_in, 0, 0]);
            let r = send(ctx, p, h, WM_NEXTMENU, vk, block);
            let view = View::new(&p.memory, &MDINEXTMENU, block);
            let (menu, next) = (view.get32(p, 1), view.get32(p, 2));
            out.push(format!("WM_NEXTMENU to {to} {} in {}: {r:x} next {} {}", if vk == 0x25 { "Left" } else { "Right" }, menu_name(p, menu_in), menu_name(p, menu), p.name(next)));
        }
    }
    out
}

/// A click on the frame's bar item `index` (its middle), with `keys` for
/// the menu loop it starts.
fn click_bar(p: &mut Program, index: usize, keys: &[String]) {
    let ctx = p.ctx;
    let rect = crate::win32::menu::bar_rects(&ctx.shared.borrow(), p.frame)[index];
    let (x, y) = ((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2);
    queue_keys(p, keys);
    route_input(ctx, p, RawInput::Button { x, y, button: 0, down: true });
    ctx.shared.borrow_mut().gui.push_input(RawInput::Button { x, y, button: 0, down: false });
}

/// Do the step; the lines it printed of its own.
fn do_step(p: &mut Program, step: &Step) -> Vec<String> {
    let ctx = p.ctx;
    let (client, frame) = (p.client, p.frame);
    let cw = CW_USEDEFAULT;
    let mut out = Vec::new();
    match step.name.as_str() {
        "create the frame" => {}
        "show the frame" => {
            show_window(ctx, p, frame, 5);
            set_foreground_window(ctx, p, frame);
            for title in ["A", "B", "C"] {
                p.mdi_create(title, cw, cw, cw, cw, 0, 0);
            }
            // (The probe asks for each system menu.)
            for w in [frame].into_iter().chain(p.children.clone()) {
                crate::win32::menu::sys_menu(ctx, w);
            }
        }
        name if name.starts_with("WM_MENUCHAR and WM_NEXTMENU") => {
            out = direct(p);
            let left = posted(p);
            let (c, keymenu) = ("childC".to_string(), (WM_SYSCOMMAND, 0xF100, 0x2D));
            let expected: Vec<(String, u32, u32, u32)> = if name.ends_with("not maximized") { vec![c.clone(), c, "frame".into(), "frame".into()] } else { vec!["frame".into(), "frame".into()] }.into_iter().map(|w| (w, keymenu.0, keymenu.1, keymenu.2)).collect();
            assert_eq!(left, expected, "{name}: what was posted (the next step's first messages on Windows)");
        }
        "SetFocus editC, then Alt+-" => {
            let edit = p.edits[2];
            set_focus(ctx, p, edit);
        }
        "WM_MDIMAXIMIZE C" => {
            let c = p.children[2];
            send(ctx, p, client, WM_MDIMAXIMIZE, c, 0);
        }
        "click the maximized child's restore button in the frame's bar" => {
            let n = ctx.shared.borrow().gui.menus[&p.bar].items.len();
            click_bar(p, n - 2, &[]);
        }
        "WM_MDIMAXIMIZE C, click its system menu in the bar, Escape x2" => {
            let c = p.children[2];
            send(ctx, p, client, WM_MDIMAXIMIZE, c, 0);
            click_bar(p, 0, &step.keys);
        }
        "DestroyWindow frame" => {
            destroy_window(ctx, p, frame);
        }
        _ if !step.keys.is_empty() => type_keys(p, &step.keys),
        other => panic!("a step not done here: {other}"),
    }
    pump(p);
    p.pending.clear();
    ctx.shared.borrow_mut().gui.input.clear();
    out
}

#[test]
fn mdi_keyboard_is_windows() {
    let ctx = context();
    let mut p = program(&ctx);
    p.words = Some(words);
    let mut differ = Vec::new();
    let skip = ["create the frame", "show the frame", "DestroyWindow frame"];
    let all = steps(KEPT);
    for step in &all {
        p.log.clear();
        p.logging = true;
        let own = do_step(&mut p, step);
        p.logging = false;
        let mut ours = core::mem::take(&mut p.log);
        if step.name.starts_with("WM_MENUCHAR and WM_NEXTMENU") {
            ours = own;
        }
        if !skip.contains(&step.name.as_str()) && ours != step.lines {
            differ.push(format!("step {}: messages\n  Windows:\n    {}\n  OTW:\n    {}", step.name, step.lines.join("\n    "), ours.join("\n    ")));
        }
        if !step.state.is_empty() && step.name != "DestroyWindow frame" {
            let state = p.state();
            if state != step.state {
                differ.push(format!("step {}: state\n  Windows:\n    {}\n  OTW:\n    {}", step.name, step.state.join("\n    "), state.join("\n    ")));
            }
        }
    }
    assert!(differ.is_empty(), "{} of {} steps differ:\n{}", differ.len(), all.len(), differ.join("\n"));
    assert_eq!(all.len(), 19);
}

/// An MDI child's system menu (mdi1057 round c, "sysC: 9 items"): the
/// window's own, Close with Ctrl+F4, then Next (SC_NEXTWINDOW,
/// Ctrl+F6) after a separator; a top-level window's as before.
#[test]
fn sys_menus_are_windows() {
    let kept: Vec<&str> = KEPT.lines().collect();
    let texts = |from: &str| -> Vec<(String, String)> {
        let at = kept.iter().position(|l| l.trim_start().starts_with(from)).unwrap();
        let n: usize = kept[at].split(": ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
        kept[at + 1..=at + n].iter().map(|l| (l.split(" id ").nth(1).unwrap()[..4].to_string(), l.rsplit_once(" \"").unwrap().1.trim_end_matches('"').to_string())).collect()
    };
    let ctx = context();
    let mut p = program(&ctx);
    let frame = p.frame;
    show_window(&ctx, &mut p, frame, 5);
    p.mdi_create("A", CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, 0, 0);
    let ours = |hwnd: u32| -> Vec<(String, String)> {
        let menu = crate::win32::menu::sys_menu(&ctx, hwnd);
        ctx.shared.borrow().gui.menus[&menu].items.iter().map(|i| (format!("{:04X}", i.id), String::from_utf16_lossy(&i.text))).collect()
    };
    assert_eq!(ours(p.children[0]), texts("sysC:"));
    assert_eq!(ours(frame), texts("framesys:"));
}

/// A plain window's menu bar is as it was: the keys that walk off its
/// ends ask it WM_NEXTMENU, and DefWindowProc's answer (none) keeps the
/// walk in its own ring; its commands are WM_COMMAND, or WM_SYSCOMMAND
/// from SC_SIZE on.
#[test]
fn a_plain_window_answers_no_next_menu() {
    let ctx = context();
    let mut p = program(&ctx);
    let frame = p.frame;
    show_window(&ctx, &mut p, frame, 5);
    let block = p.block(&[p.bar, 0, 0]);
    assert_eq!(def_window_proc(&ctx, &mut p, frame, WM_NEXTMENU, 0x25, block), 0);
    let view = View::new(&p.memory, &MDINEXTMENU, block);
    assert_eq!((view.get32(&mut p, 1), view.get32(&mut p, 2)), (0, 0));
}
