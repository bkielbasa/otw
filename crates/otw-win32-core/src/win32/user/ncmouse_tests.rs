//! A click on each part of a window's frame goes out as WM_SYSCOMMAND
//! (#1600), as Windows does it: scripts/windows-oracle/ncmouse1600.c
//! (windows-oracle run 51301121610, Server 2025; Server 2022 the same
//! but for its work area), kept as testdata/ncmouse1600-windows.txt and
//! replayed step by step. The probe's window (WS_OVERLAPPEDWINDOW at
//! 100,100, 400 x 300, a bar of "&File" and "&Go") is clicked, dragged
//! and double-clicked at each part, then Escape is typed twice (ending a
//! menu loop); once passing everything to DefWindowProc, once eating
//! WM_SYSCOMMAND. Its window procedure is the probe's again: the same
//! lines for the same messages. Screen points are compared as the press
//! ("P") and the release ("R"), since OTW's frame is its own (#883).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::{nt6::testing::Sparse, ApiContext, GuestClass};

const KEPT: &str = include_str!("../testdata/ncmouse1600-windows.txt");
const PROC: u32 = 0x40_9000;
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const WM_UNINITMENUPOPUP: u32 = 0x0125;
const WM_CONTEXTMENU: u32 = 0x007B;

/// The probe's program.
struct Probe<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    win: u32,
    bar: u32,
    lines: Vec<String>,
    logging: bool,
    depth: u32,
    /// Its `eat`: WM_SYSCOMMAND answered 0 without DefWindowProc.
    eat: bool,
    /// Its `trick` (1: SC_MOVE | HTCAPTION sent from WM_LBUTTONDOWN) and
    /// `trick_nc` (2: WM_NCLBUTTONDOWN HTCAPTION sent), both lParam 0.
    trick: u32,
    strings: u32,
}

fn msg_name(m: u32) -> Option<&'static str> {
    Some(match m {
        WM_NCLBUTTONDOWN => "WM_NCLBUTTONDOWN",
        0x00A2 => "WM_NCLBUTTONUP",
        0x00A3 => "WM_NCLBUTTONDBLCLK",
        WM_LBUTTONDOWN => "WM_LBUTTONDOWN",
        WM_LBUTTONUP => "WM_LBUTTONUP",
        0x0203 => "WM_LBUTTONDBLCLK",
        WM_SYSCOMMAND => "WM_SYSCOMMAND",
        WM_ENTERMENULOOP => "WM_ENTERMENULOOP",
        WM_EXITMENULOOP => "WM_EXITMENULOOP",
        WM_INITMENU => "WM_INITMENU",
        WM_INITMENUPOPUP => "WM_INITMENUPOPUP",
        WM_ENTERSIZEMOVE => "WM_ENTERSIZEMOVE",
        WM_EXITSIZEMOVE => "WM_EXITSIZEMOVE",
        WM_CLOSE => "WM_CLOSE",
        WM_CAPTURECHANGED => "WM_CAPTURECHANGED",
        WM_MOVING => "WM_MOVING",
        WM_SIZING => "WM_SIZING",
        WM_CONTEXTMENU => "WM_CONTEXTMENU",
        WM_UNINITMENUPOPUP => "WM_UNINITMENUPOPUP",
        WM_CANCELMODE => "WM_CANCELMODE",
        _ => return None,
    })
}

impl Probe<'_> {
    fn menu_name(&self, menu: u32) -> &'static str {
        let sys = self.ctx.shared.borrow().gui.window(self.win).and_then(|w| w.props.iter().find(|(k, _)| k == "otw_sysmenu").map(|(_, v)| *v)).unwrap_or(0);
        match menu {
            0 => "0",
            m if m == self.bar => "bar",
            m if m == sys => "sys",
            _ => "other",
        }
    }

    /// The probe's `log_msg` (without the (+x,+y) of a point).
    fn log(&mut self, msg: u32, wparam: u32, lparam: u32) {
        let Some(name) = msg_name(msg).filter(|_| self.logging) else { return };
        let rest = match msg {
            WM_INITMENU | WM_UNINITMENUPOPUP => format!(" {}", self.menu_name(wparam)),
            WM_INITMENUPOPUP => format!(" {} {} {}", self.menu_name(wparam), lparam & 0xFFFF, lparam >> 16),
            WM_MOVING | WM_SIZING => {
                let r = crate::win32::gdi::read_rect(&mut self.memory, lparam).unwrap_or_default();
                format!(" {wparam:x} {},{},{},{}", r.left, r.top, r.right, r.bottom)
            }
            WM_CAPTURECHANGED => format!(" {}", if lparam == self.win { "win" } else if lparam != 0 { "other" } else { "0" }),
            _ => format!(" {wparam:x} {lparam:x}"),
        };
        self.lines.push(format!("msg {} {name}{rest}", self.depth));
    }

    fn cstr(&mut self, text: &str) -> u32 {
        let va = self.strings;
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        self.memory.write_bytes(va, &bytes).unwrap();
        self.strings += (bytes.len() as u32 + 15) & !15;
        va
    }
}

impl GuestMemory for Probe<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        assert_eq!(func, PROC);
        let ctx = self.ctx;
        let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
        self.log(msg, wparam, lparam);
        if msg == WM_CLOSE {
            return Some(0);
        }
        let result = if msg == WM_SYSCOMMAND && self.eat {
            0
        } else if msg == WM_LBUTTONDOWN && self.trick != 0 {
            crate::win32::dispatch_with_memory(ctx, self, "USER32.dll", ImportName::named("ReleaseCapture"), &[], 0);
            self.depth += 1;
            if self.trick == 1 {
                send(ctx, self, hwnd, WM_SYSCOMMAND, 0xF010 | HTCAPTION as u32, 0);
            } else {
                send(ctx, self, hwnd, WM_NCLBUTTONDOWN, HTCAPTION as u32, 0);
            }
            self.depth -= 1;
            0
        } else {
            self.depth += 1;
            let r = def_window_proc(ctx, self, hwnd, msg, wparam, lparam);
            self.depth -= 1;
            r
        };
        if self.logging && msg == WM_SYSCOMMAND {
            self.lines.push(format!("ret {} WM_SYSCOMMAND {result:x}", self.depth));
        }
        Some(result)
    }
}

fn context() -> ApiContext {
    let ctx = ApiContext::default();
    ensure_builtin_classes(&ctx);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.screen = (1024, 768);
        shared.gui.classes.push(GuestClass { name: "ncmouse1600".into(), wndproc: PROC, background: 6, ..Default::default() });
    }
    ctx
}

fn probe(ctx: &ApiContext) -> Probe<'_> {
    let mut p = Probe { ctx, memory: Sparse::new(4), win: 0, bar: 0, lines: Vec::new(), logging: false, depth: 0, eat: false, trick: 0, strings: 0x60_0000 };
    let call = |p: &mut Probe, name: &str, args: &[u32]| crate::win32::menu::dispatch(ctx, p, name, args, args.len()).unwrap().value;
    let bar = call(&mut p, "CreateMenu", &[]);
    p.bar = bar;
    let file = call(&mut p, "CreatePopupMenu", &[]);
    let open = p.cstr("&Open");
    call(&mut p, "AppendMenuA", &[file, 0, 101, open]);
    let label = p.cstr("&File");
    call(&mut p, "AppendMenuA", &[bar, 0x10, file, label]);
    let label = p.cstr("&Go");
    call(&mut p, "AppendMenuA", &[bar, 0, 102, label]);
    let class_va = p.cstr("ncmouse1600");
    let title_va = p.cstr("N");
    p.win = create_window(ctx, &mut p, CreateParams { class: "ncmouse1600".into(), class_va, title: b"N".to_vec(), title_va, style: WS_OVERLAPPEDWINDOW, x: 100, y: 100, width: 400, height: 300, menu: bar, ..Default::default() });
    let win = p.win;
    crate::win32::menu::sys_menu(ctx, win);
    show_window(ctx, &mut p, win, 5);
    set_foreground_window(ctx, &mut p, win);
    p
}

/// A kept step: its name and lines (points as "P" and "R").
struct Step {
    name: String,
    lines: Vec<String>,
}

/// A point of a line, "lParam (+x,+y)": the hex lParam.
fn point_of(line: &str) -> Option<&str> {
    let at = line.find(" (")?;
    line[..at].rsplit(' ').next()
}

fn kept_steps() -> Vec<Step> {
    let mut out: Vec<Step> = Vec::new();
    let (mut press, mut release) = (None::<String>, None::<String>);
    for line in KEPT.lines() {
        if let Some(name) = line.strip_prefix("step ") {
            out.push(Step { name: name.to_string(), lines: Vec::new() });
            (press, release) = (None, None);
            continue;
        }
        let Some(step) = out.last_mut() else { continue };
        let Some(rest) = line.strip_prefix("  ") else { continue };
        if rest.starts_with("rect ") || rest.starts_with("SendMessage returned") {
            continue;
        }
        let mut text = rest.to_string();
        if let Some(point) = point_of(rest) {
            if point == "0" {
            } else if press.is_none() && rest.contains("WM_NCLBUTTONDOWN") {
                press = Some(point.to_string());
            } else if press.as_deref() != Some(point) && release.is_none() {
                release = Some(point.to_string());
            }
            let name = if point == "0" {
                "0"
            } else if press.as_deref() == Some(point) {
                "P"
            } else {
                "R"
            };
            let head = rest[..rest.find(" (").unwrap()].rsplit_once(' ').unwrap().0;
            text = format!("{head} {name}");
        }
        step.lines.push(normal(&text));
    }
    out
}

/// A line as both sides are compared: a client point left out, a
/// maximized or minimized window's rectangle left out (the work area's
/// and the icon's place are OTW's own).
fn normal(line: &str) -> String {
    for name in ["WM_LBUTTONUP", "WM_LBUTTONDOWN"] {
        if let Some(at) = line.find(name) {
            let tail: Vec<&str> = line[at..].split(' ').collect();
            return format!("{}{} {}", &line[..at], tail[0], tail.get(1).unwrap_or(&""));
        }
    }
    if let Some(rest) = line.strip_prefix("after: ") {
        if !rest.ends_with("zoomed 0 iconic 0") {
            return format!("after: {}", rest.split_once(' ').unwrap().1);
        }
    }
    line.to_string()
}

/// The parts the probe pressed, on OTW's frame (screen).
struct Parts {
    item0: (i32, i32),
    icon: (i32, i32),
    caption: (i32, i32),
    right: (i32, i32),
    corner: (i32, i32),
    min: (i32, i32),
    max: (i32, i32),
    close: (i32, i32),
    client: (i32, i32),
}

fn parts(p: &Probe) -> Parts {
    let shared = p.ctx.shared.borrow();
    let item = crate::win32::menu::bar_rects(&shared, p.win)[0];
    let w = shared.gui.window(p.win).unwrap();
    let mid = |r: Rect| ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    let (close, max, min) = caption_buttons(w);
    let (wx, wy) = (w.x, w.y);
    let at = |r: Option<Rect>| {
        let (x, y) = mid(r.unwrap());
        (wx + x, wy + y)
    };
    let icon = at(Some(crate::win32::menu::sys_icon_rect(w)));
    let (cw, ch) = client_size(w);
    let (l, t, _, _) = nc_insets(w);
    Parts {
        item0: mid(item),
        icon,
        caption: (wx + w.width / 2 - 40, icon.1),
        right: (wx + w.width - 2, wy + w.height / 2),
        corner: (wx + w.width - 2, wy + w.height - 2),
        min: at(min),
        max: at(max),
        close: at(close),
        client: (wx + l + cw / 2, wy + t + ch / 2),
    }
}

fn hex(x: i32, y: i32) -> String {
    format!("{:x}", make_long(x, y))
}

/// What the probe's input became on OTW: each event routed, the messages
/// it posted dispatched, the loops it started taking the rest.
fn deliver(p: &mut Probe, events: Vec<RawInput>) {
    let ctx = p.ctx;
    for event in events {
        ctx.shared.borrow_mut().gui.push_input(event);
    }
    loop {
        while let Some(m) = fetch_message(ctx, p, 0, 0, 0, true, false) {
            send(ctx, p, m.hwnd, m.message, m.wparam, m.lparam);
        }
        let Some(event) = crate::win32::user::take_input(ctx) else { break };
        route_input(ctx, p, event);
    }
}

fn escape_twice() -> Vec<RawInput> {
    let key = |down| RawInput::Key { vk: 0x1B, down, ch: None, origin: None, given: None };
    vec![key(true), key(false), key(true), key(false)]
}

fn click(at: (i32, i32), double: bool) -> Vec<RawInput> {
    let (x, y) = at;
    let button = |down| RawInput::Button { x, y, button: 0, down };
    let mut events = vec![RawInput::Move { x, y }, button(true), button(false)];
    if double {
        events.extend([button(true), button(false)]);
    }
    events.extend(escape_twice());
    events
}

fn drag(at: (i32, i32), dx: i32, dy: i32) -> Vec<RawInput> {
    let (x, y) = at;
    let mut events = vec![RawInput::Move { x, y }, RawInput::Button { x, y, button: 0, down: true }, RawInput::Move { x: x + dx / 2, y: y + dy / 2 }, RawInput::Move { x: x + dx, y: y + dy }, RawInput::Button { x: x + dx, y: y + dy, button: 0, down: false }];
    events.extend(escape_twice().into_iter().take(2));
    events
}

/// The window back where each step begins (maximized for a "maximized"
/// step), the foreground.
fn begin(p: &mut Probe, maximized: bool) {
    let ctx = p.ctx;
    let win = p.win;
    let (zoomed, iconic) = ctx.shared.borrow().gui.window(win).map(|w| (w.maximized, w.minimized)).unwrap();
    if zoomed || iconic {
        show_window(ctx, p, win, 9);
    }
    set_window_pos(ctx, p, win, 0, 100, 100, 400, 300, 0x14);
    if maximized {
        show_window(ctx, p, win, 3);
    }
    set_foreground_window(ctx, p, win);
    deliver(p, Vec::new());
    ctx.shared.borrow_mut().gui.last_click = (0, 0, 0, 0, 0);
}

/// Do the step; OTW's lines, points named as the kept ones.
fn do_step(p: &mut Probe, name: &str) -> Vec<String> {
    let ctx = p.ctx;
    let (pass, part) = name.split_once(": ").unwrap_or(("", name));
    p.eat = pass == "eaten";
    begin(p, part.starts_with("maximized, "));
    let at = parts(p);
    let part = part.trim_start_matches("maximized, ");
    let mut sent = None;
    let (events, press, release) = match part {
        "menu bar item 0" => (click(at.item0, false), at.item0, None),
        "system menu icon" => (click(at.icon, false), at.icon, None),
        "system menu icon double-clicked" => (click(at.icon, true), at.icon, None),
        "caption dragged +30,+20" => (drag(at.caption, 30, 20), at.caption, Some((at.caption.0 + 30, at.caption.1 + 20))),
        "caption clicked" => (click(at.caption, false), at.caption, None),
        "caption double-clicked" => (click(at.caption, true), at.caption, None),
        "right edge dragged +30" => (drag(at.right, 30, 0), at.right, Some((at.right.0 + 30, at.right.1))),
        "bottom-right corner dragged +30,+20" => (drag(at.corner, 30, 20), at.corner, Some((at.corner.0 + 30, at.corner.1 + 20))),
        "minimize button" => (click(at.min, false), at.min, None),
        "maximize button" | "restore button" => (click(at.max, false), at.max, None),
        "close button" => (click(at.close, false), at.close, None),
        _ if name.starts_with("client pressed: ") => {
            p.trick = if name.contains("SC_MOVE") { 1 } else { 2 };
            (drag(at.client, 30, 20), at.client, None)
        }
        _ if name.starts_with("sent ") => {
            let wparam = u32::from_str_radix(name.split_once("(F").unwrap().1.get(..3).unwrap(), 16).unwrap() | 0xF000;
            let lparam = if name.ends_with("item 0") { make_long(at.item0.0, at.item0.1) } else { 0 };
            sent = Some((wparam, lparam));
            (escape_twice(), (0, 0), None)
        }
        other => panic!("a step not done here: {other}"),
    };
    p.lines.clear();
    p.logging = true;
    if let Some((wparam, lparam)) = sent {
        for event in events {
            ctx.shared.borrow_mut().gui.push_input(event);
        }
        p.depth = 1;
        let win = p.win;
        send(ctx, p, win, WM_SYSCOMMAND, wparam, lparam);
        p.depth = 0;
        deliver(p, Vec::new());
    } else {
        deliver(p, events);
    }
    p.logging = false;
    p.trick = 0;
    let (x, y, w, h, zoomed, iconic) = ctx.shared.borrow().gui.window(p.win).map(|w| (w.x, w.y, w.width, w.height, w.maximized, w.minimized)).unwrap();
    let (press, release) = (hex(press.0, press.1), release.map(|(x, y)| hex(x, y)));
    let mut lines: Vec<String> = core::mem::take(&mut p.lines)
        .into_iter()
        .map(|line| {
            let words: Vec<&str> = line.split(' ').collect();
            let points = words.get(2).is_some_and(|n| ["WM_NCLBUTTONDOWN", "WM_NCLBUTTONUP", "WM_NCLBUTTONDBLCLK", "WM_SYSCOMMAND", "WM_CONTEXTMENU"].contains(n)) && words.len() == 5;
            if !points {
                return normal(&line);
            }
            let point = words[4];
            let named = if point == "0" {
                "0"
            } else if point == press {
                "P"
            } else if release.as_deref() == Some(point) {
                "R"
            } else {
                point
            };
            format!("{} {named}", words[..4].join(" "))
        })
        .collect();
    lines.push(normal(&format!("after: {},{},{},{} zoomed {} iconic {}", x, y, x + w, y + h, zoomed as u32, iconic as u32)));
    lines
}

/// The steps of SC_MOUSEMENU sent by the program with the button up,
/// which on Windows enter the menu loop and leave it at once
/// (WM_ENTERMENULOOP, WM_EXITMENULOOP twice, no WM_INITMENU): OTW opens
/// the menu or nothing (#1617).
///
/// And a caption pressed and let go without a move, where Windows only
/// says WM_CAPTURECHANGED and OTW's move loop begins at once (#1616).
fn left_out(name: &str) -> bool {
    name.starts_with("sent SC_MOUSEMENU") || name == "passed: caption clicked" || name == "passed: caption double-clicked"
}

/// A line compared: not WM_UNINITMENUPOPUP, which OTW does not send
/// (#1615).
fn compared(line: &String) -> bool {
    !line.contains("WM_UNINITMENUPOPUP")
}

#[test]
fn frame_clicks_are_windows() {
    let ctx = context();
    let mut p = probe(&ctx);
    let all = kept_steps();
    let mut differ = Vec::new();
    for step in &all {
        if left_out(&step.name) {
            continue;
        }
        let ours: Vec<String> = do_step(&mut p, &step.name).into_iter().filter(compared).collect();
        let kept: Vec<String> = step.lines.iter().filter(|l| compared(l)).cloned().collect();
        if ours != kept {
            differ.push(format!("step {}:\n  Windows:\n    {}\n  OTW:\n    {}", step.name, kept.join("\n    "), ours.join("\n    ")));
        }
    }
    assert!(differ.is_empty(), "{} of {} steps differ:\n{}", differ.len(), all.len(), differ.join("\n"));
    assert_eq!(all.len(), 38);
}

/// A window that eats WM_SYSCOMMAND gets no menu, no move or size loop,
/// is not closed, minimized or maximized, whatever part is pressed.
#[test]
fn a_window_that_eats_syscommand_gets_nothing_started() {
    let ctx = context();
    let mut p = probe(&ctx);
    for part in ["menu bar item 0", "system menu icon", "caption dragged +30,+20", "right edge dragged +30", "minimize button", "maximize button", "close button", "caption double-clicked"] {
        let lines = do_step(&mut p, &format!("eaten: {part}"));
        for started in ["WM_ENTERMENULOOP", "WM_INITMENU", "WM_ENTERSIZEMOVE", "WM_CLOSE", "WM_MOVING", "WM_SIZING"] {
            assert!(!lines.iter().any(|l| l.contains(started)), "{part}: {started} in {lines:?}");
        }
        assert_eq!(lines.last().unwrap(), "after: 100,100,500,400 zoomed 0 iconic 0", "{part}");
    }
}

/// The custom title bar: SendMessage(WM_SYSCOMMAND, SC_MOVE | HTCAPTION,
/// 0) from WM_LBUTTONDOWN starts the move loop at the pointer, and the
/// window goes only as far as the pointer then.
#[test]
fn sc_move_sent_with_lparam_0_moves_by_the_pointer() {
    let ctx = context();
    let mut p = probe(&ctx);
    let lines = do_step(&mut p, "client pressed: SC_MOVE | HTCAPTION sent, lParam 0, dragged +30,+20");
    assert!(lines.contains(&"msg 2 WM_ENTERSIZEMOVE 0 0".to_string()), "{lines:?}");
    assert_eq!(lines.last().unwrap(), "after: 130,120,530,420 zoomed 0 iconic 0");
}
