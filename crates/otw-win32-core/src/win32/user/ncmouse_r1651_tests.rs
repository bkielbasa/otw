//! The probe's round r1651 (#1651; run 51331086673, Server 2025 kept,
//! Server 2022 the same but for the order of the activation messages
//! as the thread's window goes): a menu's owner destroyed while the menu
//! is up, each line naming the window it went to. The menu ends inside
//! DestroyWindow, first thing: WM_CAPTURECHANGED, WM_UNINITMENUPOPUP of
//! each popup open (the innermost first), the closing WM_MENUSELECT and
//! WM_EXITMENULOOP, then the window is hidden, hands the activation on
//! and hears WM_DESTROY. Replayed step by step; the probe's posted
//! WM_APP, timer and WM_COMMAND come here at the owner's WM_ENTERIDLE
//! once the input is taken (OTW's menu loop does not dispatch posted
//! messages, #1664), as the message they are (WM_TIMER and WM_COMMAND
//! sent), so that DestroyWindow is called from inside the menu loop as
//! on Windows. The owner's thread ending is not replayed (#1663).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const KEPT_R1651: &str = include_str!("../testdata/ncmouse1600-r1651-windows.txt");
const TPM_RETURNCMD: u32 = 0x100;
const TPM_NONOTIFY: u32 = 0x80;
/// Where the probe's TPMPARAMS is.
const PARAMS: u32 = 0x61_0000;
const WM_TIMER: u32 = 0x0113;
const VK_F10: u32 = 0x79;

/// What destroys `Probe::doomed` (`Probe::trigger`).
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum Trigger {
    None = 0,
    /// The helper's posted WM_APP 1 ("app").
    Posted,
    /// The timer 1651 ("timer"): WM_TIMER to the owner.
    Timer,
    /// The helper's posted WM_COMMAND 1651 ("command").
    Command,
    /// The owner's WM_ENTERIDLE ("idle").
    Idle,
    /// The owner's WM_INITMENUPOPUP ("initpopup").
    InitPopup,
    /// The owner's WM_MENUSELECT of Alpha ("select").
    Select,
}

fn call(p: &mut Probe, name: &str, args: &[u32]) -> u32 {
    let ctx = p.ctx;
    crate::win32::menu::dispatch(ctx, p, name, args, args.len()).unwrap().value
}

/// The probe's names of the messages only this round logs.
pub(super) fn msg_name(m: u32) -> Option<&'static str> {
    Some(match m {
        WM_DESTROY => "WM_DESTROY",
        WM_NCDESTROY => "WM_NCDESTROY",
        WM_SHOWWINDOW => "WM_SHOWWINDOW",
        WM_WINDOWPOSCHANGING => "WM_WINDOWPOSCHANGING",
        WM_WINDOWPOSCHANGED => "WM_WINDOWPOSCHANGED",
        WM_ACTIVATE => "WM_ACTIVATE",
        WM_NCACTIVATE => "WM_NCACTIVATE",
        WM_PARENTNOTIFY => "WM_PARENTNOTIFY",
        WM_TIMER => "WM_TIMER",
        WM_SETFOCUS => "WM_SETFOCUS",
        WM_KILLFOCUS => "WM_KILLFOCUS",
        _ => return None,
    })
}

/// The probe's `win_name`.
pub(super) fn win_name(p: &Probe, hwnd: u32) -> &'static str {
    match hwnd {
        0 => "0",
        h if h == p.win => "win",
        h if h == p.w2 => "w2",
        h if h == p.w2c => "w2c",
        h if h == p.wo => "wo",
        _ => "other",
    }
}

/// The rest of a line as this round's `log_msg` prints it, for the
/// messages it prints its own way.
pub(super) fn rest(p: &mut Probe, msg: u32, wparam: u32, lparam: u32) -> Option<String> {
    Some(match msg {
        WM_DESTROY | WM_NCDESTROY => String::new(),
        WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED => {
            let view = crate::win32::x64::View::new(&p.memory, &crate::win32::x64::WINDOWPOS, lparam);
            format!(" {:x}", view.get32(&mut p.memory, 6))
        }
        WM_ACTIVATE | WM_PARENTNOTIFY => format!(" {wparam:x} {}", win_name(p, lparam)),
        WM_NCACTIVATE | WM_TIMER => format!(" {wparam:x}"),
        WM_SETFOCUS | WM_KILLFOCUS => format!(" {}", win_name(p, wparam)),
        WM_CAPTURECHANGED => format!(" {}", win_name(p, lparam)),
        _ => return None,
    })
}

/// The probe's `destroy_now`.
fn destroy_now(p: &mut Probe, why: &str) {
    let ctx = p.ctx;
    let doomed = p.doomed;
    p.lines.push(format!("{why} {} destroy {}", p.depth, win_name(p, doomed)));
    p.depth += 1;
    let ok = destroy_window(ctx, p, doomed);
    p.depth -= 1;
    p.lines.push(format!("{why} destroyed {} {}", ok as u32, !is_window(ctx, doomed) as u32));
}

/// The step's trigger done, then the keys typed after it.
fn fire(p: &mut Probe, hwnd: u32, trigger: Trigger) {
    let ctx = p.ctx;
    p.trigger = Trigger::None as u32;
    match trigger {
        Trigger::Posted => destroy_now(p, "app"),
        Trigger::Timer => {
            send(ctx, p, hwnd, WM_TIMER, 1651, 0);
        }
        Trigger::Command => {
            send(ctx, p, hwnd, WM_COMMAND, 1651, 0);
        }
        Trigger::Idle => destroy_now(p, "idle"),
        Trigger::InitPopup => destroy_now(p, "initpopup"),
        Trigger::Select => destroy_now(p, "select"),
        Trigger::None => {}
    }
    for event in core::mem::take(&mut p.after_keys) {
        ctx.shared.borrow_mut().gui.push_input(event);
    }
}

/// The probe's window procedure's round r1651 part: Some(answer) for a
/// message it answers itself.
pub(super) fn message(p: &mut Probe, hwnd: u32, msg: u32, wparam: u32) -> Option<u32> {
    let trigger = match p.trigger {
        1 => Trigger::Posted,
        2 => Trigger::Timer,
        3 => Trigger::Command,
        4 => Trigger::Idle,
        5 => Trigger::InitPopup,
        6 => Trigger::Select,
        _ => Trigger::None,
    };
    let idle = msg == WM_ENTERIDLE && p.ctx.shared.borrow().gui.input.is_empty();
    match msg {
        WM_TIMER if wparam == 1651 => {
            destroy_now(p, "timer");
            Some(0)
        }
        WM_COMMAND if wparam == 1651 => {
            destroy_now(p, "command");
            Some(0)
        }
        _ if idle && matches!(trigger, Trigger::Posted | Trigger::Timer | Trigger::Command) => {
            fire(p, hwnd, trigger);
            None
        }
        _ if idle && trigger == Trigger::Idle => {
            fire(p, hwnd, trigger);
            Some(0)
        }
        WM_INITMENUPOPUP if trigger == Trigger::InitPopup => {
            fire(p, hwnd, trigger);
            Some(0)
        }
        WM_MENUSELECT if trigger == Trigger::Select && wparam & 0xFFFF == 201 => {
            fire(p, hwnd, trigger);
            Some(0)
        }
        _ => None,
    }
}

/// The probe's `make_w2`: w2 (with the bar File: Open, More > Deep; Go),
/// shown.
fn make_w2(p: &mut Probe, with_bar: bool) {
    let ctx = p.ctx;
    let mut bar = 0;
    (p.bar2, p.file2, p.more2) = (0, 0, 0);
    if with_bar {
        bar = call(p, "CreateMenu", &[]);
        let file = call(p, "CreatePopupMenu", &[]);
        let more = call(p, "CreatePopupMenu", &[]);
        let deep = p.cstr("&Deep");
        call(p, "AppendMenuA", &[more, 0, 303, deep]);
        let open = p.cstr("&Open");
        call(p, "AppendMenuA", &[file, 0, 301, open]);
        let label = p.cstr("&More");
        call(p, "AppendMenuA", &[file, 0x10, more, label]);
        let label = p.cstr("&File");
        call(p, "AppendMenuA", &[bar, 0x10, file, label]);
        let label = p.cstr("&Go");
        call(p, "AppendMenuA", &[bar, 0, 302, label]);
        (p.bar2, p.file2, p.more2) = (bar, file, more);
    }
    let class_va = p.cstr("ncmouse1600");
    let title_va = p.cstr("W2");
    let w2 = create_window(ctx, p, CreateParams { class: "ncmouse1600".into(), class_va, title: b"W2".to_vec(), title_va, style: WS_OVERLAPPEDWINDOW, x: 560, y: 100, width: 300, height: 200, menu: bar, ..Default::default() });
    p.w2 = w2;
    crate::win32::menu::sys_menu(ctx, w2);
    show_window(ctx, p, w2, 5);
}

/// The probe's `step_done`: what is left of the step's windows gone.
fn step_done(p: &mut Probe) {
    let ctx = p.ctx;
    p.logging = false;
    p.trigger = 0;
    p.after_keys.clear();
    for hwnd in [p.wo, p.w2c, p.w2] {
        if hwnd != 0 && is_window(ctx, hwnd) {
            destroy_window(ctx, p, hwnd);
        }
    }
    deliver(p, Vec::new());
    (p.w2, p.w2c, p.wo, p.doomed) = (0, 0, 0, 0);
}

/// A popup tracked (the probe's `tracked_how`), `how` 0 TrackPopupMenu,
/// 4 TrackPopupMenuEx with TPMPARAMS of cbSize `size`.
fn tracked(p: &mut Probe, menu: u32, flags: u32, owner: u32, how: u32, size: u32) {
    let ctx = p.ctx;
    let (x, y) = parts(p).client;
    p.logging = true;
    p.depth = 1;
    ctx.shared.borrow_mut().last_error = 42;
    let (name, r) = if how == 0 {
        ("TrackPopupMenu", call(p, "TrackPopupMenu", &[menu, flags, x as u32, y as u32, 0, owner, 0]))
    } else {
        p.memory.write_bytes(PARAMS, &[0; 64]).unwrap();
        p.memory.write_u32(PARAMS, size).unwrap();
        ("TrackPopupMenuEx", call(p, "TrackPopupMenuEx", &[menu, flags, x as u32, y as u32, owner, PARAMS]))
    };
    let error = ctx.shared.borrow().last_error;
    p.depth = 0;
    p.lines.push(format!("{name} returned {} error {error}", r as i32));
    let after = core::mem::take(&mut p.after_keys);
    deliver(p, after);
    let win = p.win;
    let same = call(p, "GetSystemMenu", &[win, 0]) == crate::win32::menu::sys_menu(ctx, win);
    p.lines.push(format!("owner alive {} sys same {}", is_window(ctx, owner) as u32, same as u32));
    p.logging = false;
}

/// A popup step: its owner (w2, win, w2c a child of w2, wo owned by
/// w2), what is destroyed, how, the flags, the keys before.
fn popup_step(p: &mut Probe, part: &str) -> Vec<String> {
    let ctx = p.ctx;
    make_w2(p, false);
    let w2 = p.w2;
    let inst_va = p.cstr("ncmouse1600");
    if part.contains("owned by w2c") {
        let title_va = p.cstr("C");
        p.w2c = create_window(ctx, p, CreateParams { class: "ncmouse1600".into(), class_va: inst_va, title: b"C".to_vec(), title_va, style: WS_CHILD | WS_VISIBLE, x: 10, y: 10, width: 100, height: 80, parent: w2, menu: 7, ..Default::default() });
    } else if part.contains("owned by wo") {
        let title_va = p.cstr("WO");
        let wo = create_window(ctx, p, CreateParams { class: "ncmouse1600".into(), class_va: inst_va, title: b"WO".to_vec(), title_va, style: WS_OVERLAPPEDWINDOW, x: 600, y: 150, width: 200, height: 150, parent: w2, ..Default::default() });
        show_window(ctx, p, wo, 5);
        p.wo = wo;
    }
    let owner = if part.contains("owned by win") {
        p.win
    } else if p.w2c != 0 {
        p.w2c
    } else if p.wo != 0 {
        p.wo
    } else {
        w2
    };
    p.doomed = if part.contains("w2c destroyed") { p.w2c } else { w2 };
    begin(p, false);
    if part.contains("w2 active") || p.w2c != 0 || p.wo != 0 {
        let front = if owner == p.w2c { w2 } else { owner };
        set_foreground_window(ctx, p, front);
        deliver(p, Vec::new());
    }
    p.lines.clear();
    let (trigger, before) = if part.ends_with("timer") {
        (Trigger::Timer, Vec::new())
    } else if part.ends_with("WM_ENTERIDLE") {
        (Trigger::Idle, Vec::new())
    } else if part.ends_with("WM_INITMENUPOPUP") {
        (Trigger::InitPopup, Vec::new())
    } else if part.ends_with("WM_MENUSELECT of Alpha") {
        (Trigger::Select, keys(&[VK_DOWN]))
    } else if part.ends_with("WM_COMMAND posted") {
        (Trigger::Command, Vec::new())
    } else if part.contains("submenu open") {
        (Trigger::Posted, keys(&[VK_DOWN, VK_DOWN, VK_RIGHT]))
    } else {
        (Trigger::Posted, Vec::new())
    };
    for event in before {
        ctx.shared.borrow_mut().gui.push_input(event);
    }
    p.trigger = trigger as u32;
    p.after_keys = keys(&[VK_ESCAPE]);
    let flags = if part.contains("TPM_NONOTIFY") {
        TPM_NONOTIFY
    } else if part.contains("TPM_RETURNCMD") {
        TPM_RETURNCMD
    } else {
        0
    };
    let menu = if part.contains("system menu") { crate::win32::menu::sys_menu(ctx, w2) } else { p.ctx_menu };
    tracked(p, menu, flags, owner, 0, 0);
    let lines = core::mem::take(&mut p.lines);
    step_done(p);
    lines
}

/// A step of w2's bar (or its system menu): by F10, File clicked (then
/// More's submenu opened), Alt+Space, the icon; the points named as the
/// kept ones.
fn bar_step(p: &mut Probe, part: &str) -> Vec<String> {
    let ctx = p.ctx;
    make_w2(p, !part.starts_with("no bar"));
    let w2 = p.w2;
    p.doomed = w2;
    begin(p, false);
    set_foreground_window(ctx, p, w2);
    deliver(p, Vec::new());
    ctx.shared.borrow_mut().gui.last_click = (0, 0, 0, 0, 0);
    let (item0, icon) = {
        let shared = ctx.shared.borrow();
        let w = shared.gui.window(w2).unwrap();
        let r = crate::win32::menu::sys_icon_rect(w);
        let icon = (w.x + (r.left + r.right) / 2, w.y + (r.top + r.bottom) / 2);
        let item0 = crate::win32::menu::bar_rects(&shared, w2).first().map_or((0, 0), |r| ((r.left + r.right) / 2, (r.top + r.bottom) / 2));
        (item0, icon)
    };
    let (events, press, release, alt_space) = if part.contains("F10") {
        (keys(&[VK_F10]), (0, 0), None, false)
    } else if part.contains("File clicked") {
        let mut events = press_release(item0.0, item0.1);
        if part.contains("submenu open") {
            events.extend(keys(&[VK_DOWN, VK_DOWN, VK_RIGHT]));
        }
        (events, item0, None, false)
    } else if part.contains("Alt+Space") {
        (Vec::new(), (0, 0), Some((0x20, 0)), true)
    } else {
        (press_release(icon.0, icon.1), icon, None, false)
    };
    p.trigger = if part.ends_with("timer") {
        Trigger::Timer
    } else if part.ends_with("WM_ENTERIDLE") {
        Trigger::Idle
    } else {
        Trigger::Posted
    } as u32;
    p.after_keys = keys(&[VK_ESCAPE, VK_ESCAPE]);
    p.lines.clear();
    p.logging = true;
    if alt_space {
        // (Alt+Space as TranslateMessage makes it: WM_SYSCHAR to the
        // focus.)
        let focus = ctx.shared.borrow().gui.focus_hwnd;
        send(ctx, p, focus, WM_SYSCHAR, 0x20, 0x2000_0001);
        deliver(p, Vec::new());
    } else {
        deliver(p, events);
    }
    p.logging = false;
    let lines = name_points(p, press, release);
    step_done(p);
    lines
}

/// The step's lines, the points of its frame messages named as the kept
/// ones (the press "P", another "R"), then the window's place.
fn name_points(p: &mut Probe, press: (i32, i32), release: Option<(i32, i32)>) -> Vec<String> {
    let (press, release) = (hex(press.0, press.1), release.map(|(x, y)| hex(x, y)));
    let mut lines: Vec<String> = core::mem::take(&mut p.lines)
        .into_iter()
        .map(|line| {
            let words: Vec<&str> = line.split(' ').collect();
            let points = words.len() == 6 && ["WM_NCLBUTTONDOWN", "WM_SYSCOMMAND"].contains(&words[3]);
            if !points {
                return line;
            }
            let point = words[5];
            let named = if point == "0" {
                "0"
            } else if point == press {
                "P"
            } else if release.as_deref() == Some(point) {
                "R"
            } else {
                point
            };
            format!("{} {named}", words[..5].join(" "))
        })
        .collect();
    let (x, y, w, h, zoomed, iconic) = p.ctx.shared.borrow().gui.window(p.win).map(|w| (w.x, w.y, w.width, w.height, w.maximized, w.minimized)).unwrap();
    lines.push(normal(&format!("after: {},{},{},{} zoomed {} iconic {}", x, y, x + w, y + h, zoomed as u32, iconic as u32)));
    lines
}

/// Do a step of the round; OTW's lines.
fn do_step(p: &mut Probe, name: &str) -> Vec<String> {
    let part = name.split_once(": ").unwrap().1;
    p.eat = false;
    if part.contains("popup") || part.contains("system menu tracked") {
        return popup_step(p, part);
    }
    if part.contains("bar") {
        return bar_step(p, part);
    }
    begin(p, false);
    p.lines.clear();
    let (menu, win) = (p.ctx_menu, p.win);
    p.after_keys = keys(&[VK_ESCAPE]);
    if let Some(size) = part.strip_prefix("Ex cbSize ").and_then(|s| s.split(',').next()) {
        tracked(p, menu, 0, win, 4, size.parse().unwrap());
    } else {
        // (After the thread's end: a menu tracked again, Escape.)
        for event in core::mem::take(&mut p.after_keys) {
            p.ctx.shared.borrow_mut().gui.push_input(event);
        }
        tracked(p, menu, 0, win, 0, 0);
    }
    p.after_keys.clear();
    core::mem::take(&mut p.lines)
}

fn round(p: &mut Probe) {
    p.round = true;
    p.r1639 = true;
    p.r1651 = true;
    let ctx_menu = call(p, "CreatePopupMenu", &[]);
    let ctx_sub = call(p, "CreatePopupMenu", &[]);
    let gamma = p.cstr("&Gamma");
    call(p, "AppendMenuA", &[ctx_sub, 0, 203, gamma]);
    let alpha = p.cstr("&Alpha");
    call(p, "AppendMenuA", &[ctx_menu, 0, 201, alpha]);
    let beta = p.cstr("&Beta");
    call(p, "AppendMenuA", &[ctx_menu, 0x10, ctx_sub, beta]);
    (p.ctx_menu, p.ctx_sub) = (ctx_menu, ctx_sub);
}

/// Round r1651 replayed: the owner of a popup tracked, of a bar's
/// popups, of the bar alone or of the system menu destroyed while it is
/// up ends the menu inside DestroyWindow before anything else it does;
/// a child owner's parent destroyed ends it with nothing sent; a window
/// that is not the owner destroyed leaves it up. TrackPopupMenuEx
/// refuses a TPMPARAMS of any size but 20.
#[test]
fn round_r1651_a_menus_owner_destroyed_ends_it_first() {
    let ctx = context();
    let mut p = probe(&ctx);
    round(&mut p);
    let all: Vec<Step> = kept_steps(KEPT_R1651).into_iter().filter(|s| s.name.starts_with("1651: ") && !s.name.contains("the thread's popup")).collect();
    let mut differ = Vec::new();
    // (A top-level window's WM_WINDOWPOSCHANGED as it is hidden carries
    // a flag no header names, 0x20000000, on Windows; left out.)
    let compared = |lines: &[String]| lines.iter().map(|l| l.replace("WM_WINDOWPOSCHANGED 20001897", "WM_WINDOWPOSCHANGED 1897")).collect::<Vec<_>>();
    for step in &all {
        let (ours, theirs) = (compared(&do_step(&mut p, &step.name)), compared(&step.lines));
        if ours != theirs {
            differ.push(format!("step {}:\n  Windows:\n    {}\n  OTW:\n    {}", step.name, theirs.join("\n    "), ours.join("\n    ")));
        }
    }
    assert!(differ.is_empty(), "{} of {} steps differ:\n{}", differ.len(), all.len(), differ.join("\n"));
    assert_eq!(all.len(), 35);
}
