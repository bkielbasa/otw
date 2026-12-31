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
use crate::kernel::pe::ImportName;
use crate::win32::{nt6::testing::Sparse, ApiContext, GuestClass};

const KEPT: &str = include_str!("../testdata/ncmouse1600-windows.txt");
/// The probe's round r1615 (#1615, #1616, #1617; run 51315190811,
/// Server 2025, Server 2022 the same): menus closing, with WM_MENUSELECT,
/// WM_COMMAND and WM_UNINITMENUPOPUP's lParam logged too; the caption
/// pressed and moved a little or held; SC_MOUSEMENU sent with the
/// button held or up.
const KEPT_R1615: &str = include_str!("../testdata/ncmouse1600-r1615-windows.txt");
const PROC: u32 = 0x40_9000;
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const WM_UNINITMENUPOPUP: u32 = 0x0125;
const WM_CONTEXTMENU: u32 = 0x007B;
const WM_NCMOUSEMOVE: u32 = 0x00A0;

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
    /// Round r1615: its logging and menus (File's popup, its submenu
    /// More, the tracked popup and its submenu Beta).
    round: bool,
    file: u32,
    sub: u32,
    ctx_menu: u32,
    ctx_sub: u32,
    /// Its `press_wp` (WM_SYSCOMMAND sent from WM_LBUTTONDOWN, lParam
    /// `press_lp`) and `hover_wp` (from WM_NCMOUSEMOVE over the bar), once.
    press_wp: u32,
    press_lp: u32,
    hover_wp: u32,
    /// A press held: the milliseconds the button stays down (a host is
    /// attached meanwhile and the clock passes), then the input that
    /// follows.
    hold: Option<(u64, Vec<RawInput>)>,
    /// Round r1639: its menus (Delta grayed and Epsilon; an empty one),
    /// its second window, and what the helper's WM_APP asks for while a
    /// menu is up (1 the owner destroyed, 2 and 4 a second
    /// TrackPopupMenu, 3 EndMenu), done here at the owner's next
    /// WM_ENTERIDLE.
    r1639: bool,
    dis: u32,
    empty: u32,
    w2: u32,
    app: u32,
    /// Round r1639's window without a bar, and the menu WM_MENUSELECT
    /// last named for the system menu's place ("other", #1640).
    w3: u32,
    last_other: u32,
    /// Round r1651 (#1651): each line names its window; DestroyWindow of
    /// `doomed` done at the step's `trigger` (`r1651::Trigger`), then
    /// `after_keys` typed; the step's other windows and w2's menus.
    r1651: bool,
    doomed: u32,
    trigger: u32,
    after_keys: Vec<RawInput>,
    w2c: u32,
    wo: u32,
    bar2: u32,
    file2: u32,
    more2: u32,
    /// The thread the probe runs on (round r1651's thread steps make a
    /// second one), and that thread's window.
    thread: u32,
    wt: u32,
    /// Round r1664 (#1664): its own window procedure, hook, helper.
    r1664: Option<r1664::State>,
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
        WM_MENUSELECT => "WM_MENUSELECT",
        WM_COMMAND => "WM_COMMAND",
        _ => return None,
    })
}

impl Probe<'_> {
    fn menu_name(&self, menu: u32) -> &'static str {
        let sys_of = |hwnd: u32| self.ctx.shared.borrow().gui.window(hwnd).and_then(|w| w.props.iter().find(|(k, _)| k == "otw_sysmenu").map(|(_, v)| *v)).unwrap_or(0);
        let (sys, sys3) = (sys_of(self.win), if self.w3 != 0 { sys_of(self.w3) } else { 0 });
        match menu {
            0 => "0",
            m if m == self.bar => "bar",
            m if m == sys => "sys",
            m if self.r1639 && m == sys3 => "sys3",
            m if self.round && m == self.file => "file",
            m if self.round && m == self.sub => "sub",
            m if self.round && m == self.ctx_menu => "ctx",
            m if self.round && m == self.ctx_sub => "ctxsub",
            m if self.r1639 && m == self.dis => "dis",
            m if self.r1639 && m == self.empty => "empty",
            m if self.r1651 && m != 0 && m == self.bar2 => "bar2",
            m if self.r1651 && m != 0 && m == self.file2 => "file2",
            m if self.r1651 && m != 0 && m == self.more2 => "more2",
            m if self.r1651 && self.w2 != 0 && m == sys_of(self.w2) => "sys2",
            _ => "other",
        }
    }

    /// The probe's `log_msg` (without the (+x,+y) of a point).
    fn log(&mut self, hwnd: u32, msg: u32, wparam: u32, lparam: u32) {
        let name = msg_name(msg).or_else(|| if self.r1651 { r1651::msg_name(msg) } else { None });
        let Some(name) = name.filter(|_| self.logging) else { return };
        if !self.round && (msg == WM_MENUSELECT || msg == WM_COMMAND) {
            return;
        }
        if self.r1651 {
            let window = r1651::win_name(self, hwnd);
            if let Some(rest) = r1651::rest(self, msg, wparam, lparam) {
                self.lines.push(format!("msg {} {window} {name}{rest}", self.depth));
                return;
            }
        }
        let rest = match msg {
            WM_UNINITMENUPOPUP if self.round => format!(" {} {lparam:x}", self.menu_name(wparam)),
            WM_MENUSELECT if self.r1639 && lparam != 0 && self.menu_name(lparam) == "other" => format!(" {:x} {:x} other{}", wparam & 0xFFFF, wparam >> 16, r1639::other_menu(self, lparam)),
            WM_MENUSELECT => format!(" {:x} {:x} {}", wparam & 0xFFFF, wparam >> 16, self.menu_name(lparam)),
            WM_INITMENU | WM_UNINITMENUPOPUP => format!(" {}", self.menu_name(wparam)),
            WM_INITMENUPOPUP => format!(" {} {} {}", self.menu_name(wparam), lparam & 0xFFFF, lparam >> 16),
            WM_MOVING | WM_SIZING => {
                let r = crate::win32::gdi::read_rect(&mut self.memory, lparam).unwrap_or_default();
                format!(" {wparam:x} {},{},{},{}", r.left, r.top, r.right, r.bottom)
            }
            WM_CAPTURECHANGED => format!(" {}", if lparam == self.win { "win" } else if lparam != 0 { "other" } else { "0" }),
            _ => format!(" {wparam:x} {lparam:x}"),
        };
        let window = if self.r1651 { format!("{} ", r1651::win_name(self, hwnd)) } else { String::new() };
        self.lines.push(format!("msg {} {window}{name}{rest}", self.depth));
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
    fn has_host(&self) -> bool {
        self.hold.is_some() || r1664::helper_busy(self)
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
    /// A held press: 10 ms go by each time a loop waits, then the input
    /// after the hold comes.
    fn pump(&mut self, block: bool) {
        if self.r1664.is_some() {
            return r1664::pump(self, block);
        }
        let Some((left, _)) = self.hold.as_mut() else { return };
        let step = (*left).min(10);
        crate::win32::clock::pass(step);
        *left -= step;
        if *left == 0 {
            let (_, rest) = self.hold.take().unwrap();
            for event in rest {
                self.ctx.shared.borrow_mut().gui.push_input(event);
            }
        }
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        if self.r1664.is_some() {
            return Some(r1664::call(self, func, args));
        }
        assert_eq!(func, PROC);
        let ctx = self.ctx;
        let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
        self.log(hwnd, msg, wparam, lparam);
        if self.r1651 {
            if let Some(result) = r1651::message(self, hwnd, msg, wparam) {
                return Some(result);
            }
        }
        // (The helper's WM_APP, posted once the menu is up and idle, is
        // handed out by the menu loop, #1664; the keys typed after it
        // come then.)
        if self.r1639 && !self.r1651 && msg == WM_ENTERIDLE && self.app != 0 {
            let code = core::mem::take(&mut self.app);
            post(ctx, hwnd, 0x8000, code, 0);
        }
        if self.r1639 && !self.r1651 && msg == 0x8000 {
            r1639::app_message(self, hwnd, wparam);
            for event in core::mem::take(&mut self.after_keys) {
                ctx.shared.borrow_mut().gui.push_input(event);
            }
            return Some(0);
        }
        if self.r1639 && !self.r1651 && msg == WM_DESTROY && self.logging {
            let name = if hwnd == self.w2 { "w2" } else { "other" };
            self.lines.push(format!("msg {} WM_DESTROY {name}", self.depth));
        }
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
        } else if msg == WM_LBUTTONDOWN && self.press_wp != 0 {
            let (w, l) = (core::mem::take(&mut self.press_wp), self.press_lp);
            self.depth += 1;
            send(ctx, self, hwnd, WM_SYSCOMMAND, w, l);
            self.depth -= 1;
            0
        } else if msg == WM_NCMOUSEMOVE && self.hover_wp != 0 && wparam == HTMENU as u32 {
            let w = core::mem::take(&mut self.hover_wp);
            if self.logging {
                let held = ctx.shared.borrow().gui.keys[0x01] & 0x80 != 0;
                self.lines.push(format!("hover {} WM_NCMOUSEMOVE HTMENU, button {}", self.depth, if held { "held" } else { "up" }));
            }
            self.depth += 1;
            send(ctx, self, hwnd, WM_SYSCOMMAND, w, lparam);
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
    // The probe's time is the test's own: the helper's script, the held
    // presses and the timers they race go by the clock's passing alone,
    // not by how long the host kept the thread off the CPU (#2108).
    crate::win32::clock::hold_uptime();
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
    let mut p = Probe { ctx, memory: Sparse::new(4), win: 0, bar: 0, lines: Vec::new(), logging: false, depth: 0, eat: false, trick: 0, strings: 0x60_0000, round: false, file: 0, sub: 0, ctx_menu: 0, ctx_sub: 0, press_wp: 0, press_lp: 0, hover_wp: 0, hold: None, r1639: false, dis: 0, empty: 0, w2: 0, app: 0, w3: 0, last_other: 0, r1651: false, doomed: 0, trigger: 0, after_keys: Vec::new(), w2c: 0, wo: 0, bar2: 0, file2: 0, more2: 0, thread: 1, wt: 0, r1664: None };
    let call = |p: &mut Probe, name: &str, args: &[u32]| crate::win32::menu::dispatch(ctx, p, name, args, args.len()).unwrap().value;
    let bar = call(&mut p, "CreateMenu", &[]);
    p.bar = bar;
    let file = call(&mut p, "CreatePopupMenu", &[]);
    p.file = file;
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

/// The steps of a kept output.
fn kept_steps(kept: &str) -> Vec<Step> {
    let mut out: Vec<Step> = Vec::new();
    let (mut press, mut release) = (None::<String>, None::<String>);
    for line in kept.lines() {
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
            // (The probe's "item 0" of this round was a point of the
            // client area, +54,+60 from the window's corner: found before
            // the window was put back where the step begins.)
            let (wx, wy) = ctx.shared.borrow().gui.window(p.win).map(|w| (w.x, w.y)).unwrap();
            let point = name.ends_with("item 0").then_some((wx + 54, wy + 60));
            let lparam = point.map_or(0, |(x, y)| make_long(x, y));
            sent = Some((wparam, lparam));
            (escape_twice(), (0, 0), point)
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
    finish(p, press, release, true)
}

/// The lines the step logged, its points named as the kept ones (the
/// press "P", the release or other point "R"), then the window's place
/// (`after`).
fn finish(p: &mut Probe, press: (i32, i32), release: Option<(i32, i32)>, after: bool) -> Vec<String> {
    let ctx = p.ctx;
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
    if after {
        lines.push(normal(&format!("after: {},{},{},{} zoomed {} iconic {}", x, y, x + w, y + h, zoomed as u32, iconic as u32)));
    }
    lines
}

#[test]
fn frame_clicks_are_windows() {
    let ctx = context();
    let mut p = probe(&ctx);
    let all = kept_steps(KEPT);
    let mut differ = Vec::new();
    for step in &all {
        let ours = do_step(&mut p, &step.name);
        if ours != step.lines {
            differ.push(format!("step {}:\n  Windows:\n    {}\n  OTW:\n    {}", step.name, step.lines.join("\n    "), ours.join("\n    ")));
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

/// The first click on an inactive window's minimize button both
/// activates it and minimizes it (Windows eats no first click on a
/// caption button), and a click that does not move on the frame's edge
/// leaves the window's size alone (#1862: what looked like lost clicks in
/// a VM was QEMU's PS/2 queue, 16 bytes, holding back all of a jump of
/// the pointer past four packets of 127 until the next button event).
#[test]
fn the_first_click_on_an_inactive_windows_minimize_button_minimizes_it() {
    let ctx = context();
    let mut p = probe(&ctx);
    begin(&mut p, false);
    let at = parts(&p);
    // Still, on the right edge: nothing changes.
    deliver(&mut p, click(at.right, false));
    assert_eq!(finish(&mut p, at.right, None, true).last().unwrap(), "after: 100,100,500,400 zoomed 0 iconic 0");
    deactivate_program(&ctx, &mut p);
    deliver(&mut p, Vec::new());
    assert_eq!(ctx.shared.borrow().gui.active_hwnd, 0, "another program has the foreground");
    p.lines.clear();
    p.logging = true;
    deliver(&mut p, click(at.min, false));
    p.logging = false;
    let lines = finish(&mut p, at.min, None, true);
    assert!(lines.iter().any(|l| l.contains("WM_SYSCOMMAND f020")), "{lines:?}");
    assert!(lines.last().unwrap().ends_with("iconic 1"), "{lines:?}");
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

// ── Round r1615 (#1615, #1616, #1617) ───────────────────────────────────

/// The round's menus: File gets "&More" with "&Deep" (103) under it; the
/// tracked popup is "&Alpha" (201) and "&Beta" with "&Gamma" (203).
fn round(p: &mut Probe) {
    let ctx = p.ctx;
    p.round = true;
    let call = |p: &mut Probe, name: &str, args: &[u32]| crate::win32::menu::dispatch(ctx, p, name, args, args.len()).unwrap().value;
    let sub = call(p, "CreatePopupMenu", &[]);
    let deep = p.cstr("&Deep");
    call(p, "AppendMenuA", &[sub, 0, 103, deep]);
    let more = p.cstr("&More");
    let file = p.file;
    call(p, "AppendMenuA", &[file, 0x10, sub, more]);
    let ctx_menu = call(p, "CreatePopupMenu", &[]);
    let ctx_sub = call(p, "CreatePopupMenu", &[]);
    let gamma = p.cstr("&Gamma");
    call(p, "AppendMenuA", &[ctx_sub, 0, 203, gamma]);
    let alpha = p.cstr("&Alpha");
    call(p, "AppendMenuA", &[ctx_menu, 0, 201, alpha]);
    let beta = p.cstr("&Beta");
    call(p, "AppendMenuA", &[ctx_menu, 0x10, ctx_sub, beta]);
    (p.sub, p.ctx_menu, p.ctx_sub) = (sub, ctx_menu, ctx_sub);
}

const VK_RETURN: u32 = 0x0D;
const VK_MENU: u32 = 0x12;
const VK_ESCAPE: u32 = 0x1B;
const VK_LEFT: u32 = 0x25;
const VK_RIGHT: u32 = 0x27;
const VK_DOWN: u32 = 0x28;

fn keys(vks: &[u32]) -> Vec<RawInput> {
    vks.iter().flat_map(|&vk| [true, false].map(|down| RawInput::Key { vk, down, ch: None, origin: None, given: None })).collect()
}

fn press_release(x: i32, y: i32) -> Vec<RawInput> {
    vec![RawInput::Move { x, y }, RawInput::Button { x, y, button: 0, down: true }, RawInput::Button { x, y, button: 0, down: false }]
}

/// "+1,+0, +2,+0" as moves.
fn moves_of(text: &str) -> Vec<(i32, i32)> {
    text.split(", ").map(|pair| pair.split_once(',').map(|(x, y)| (x.parse().unwrap(), y.parse().unwrap())).unwrap()).collect()
}

/// Do a step of the round; OTW's lines.
fn do_round_step(p: &mut Probe, name: &str) -> Vec<String> {
    let ctx = p.ctx;
    p.eat = false;
    begin(p, false);
    let at = parts(p);
    let item = crate::win32::menu::bar_rects(&ctx.shared.borrow(), p.win)[0];
    let (wx, wy, ww, wh) = ctx.shared.borrow().gui.window(p.win).map(|w| (w.x, w.y, w.width, w.height)).unwrap();
    let part = name.split_once(": ").unwrap().1;
    let file = || press_release(at.item0.0, at.item0.1);
    let with = |mut a: Vec<RawInput>, b: Vec<RawInput>| {
        a.extend(b);
        a
    };
    let (mut press, mut release) = (at.item0, None);
    let mut tracked = None;
    let mut sent = None;
    let mut hold = None;
    let events = match part {
        "File clicked, Escape twice" => with(file(), keys(&[VK_ESCAPE, VK_ESCAPE])),
        // (Open: the popup's first item, just under the bar's.)
        "File clicked, Open clicked" => with(with(file(), press_release(item.left + 20, item.bottom + 10)), keys(&[VK_ESCAPE])),
        "File clicked, More opened by keys, Escape three times" => with(file(), keys(&[VK_DOWN, VK_DOWN, VK_RIGHT, VK_ESCAPE, VK_ESCAPE, VK_ESCAPE])),
        "File clicked, More opened by keys, Left, Escape twice" => with(file(), keys(&[VK_DOWN, VK_DOWN, VK_RIGHT, VK_LEFT, VK_ESCAPE, VK_ESCAPE])),
        "File clicked, More opened by keys, Alt" => with(file(), keys(&[VK_DOWN, VK_DOWN, VK_RIGHT, VK_MENU])),
        "File clicked, More opened by keys, Deep chosen by Enter" => with(file(), keys(&[VK_DOWN, VK_DOWN, VK_RIGHT, VK_RETURN])),
        "File clicked, Right three times, Escape three times" => with(file(), keys(&[VK_RIGHT, VK_RIGHT, VK_RIGHT, VK_ESCAPE, VK_ESCAPE, VK_ESCAPE])),
        "File clicked, then the client area clicked" => with(with(file(), press_release(wx + ww - 40, wy + wh - 40)), keys(&[VK_ESCAPE])),
        "TrackPopupMenu, the caption clicked" => {
            tracked = Some(0);
            press = (wx + 60, wy + 15);
            with(press_release(press.0, press.1), keys(&[VK_ESCAPE]))
        }
        t if t.starts_with("TrackPopupMenu") => {
            let flags = if t.contains("TPM_RETURNCMD") { 0x100 } else if t.contains("TPM_NONOTIFY") { 0x80 } else { 0 };
            tracked = Some(flags);
            match t.split_once(", ").unwrap().1 {
                "Escape" => keys(&[VK_ESCAPE]),
                "Beta opened by keys, Escape twice" => keys(&[VK_DOWN, VK_DOWN, VK_RIGHT, VK_ESCAPE, VK_ESCAPE]),
                "Beta opened by keys, Gamma chosen by Enter" => keys(&[VK_DOWN, VK_DOWN, VK_RIGHT, VK_RETURN]),
                "Alpha chosen by Enter" => keys(&[VK_DOWN, VK_RETURN]),
                other => panic!("a step not done here: {other}"),
            }
        }
        c if c.starts_with("caption ") => {
            let rest = &c["caption ".len()..];
            let (held, moved) = match rest.strip_prefix("held ") {
                Some(held) => {
                    let (ms, moved) = held.split_once(" ms").unwrap();
                    (Some(ms.parse::<u64>().unwrap()), moved.strip_prefix(", moved ").map(moves_of).unwrap_or_default())
                }
                None => (None, moves_of(rest.strip_prefix("moved ").unwrap())),
            };
            let (x, y) = at.caption;
            press = at.caption;
            let mut after: Vec<RawInput> = moved.iter().map(|&(dx, dy)| RawInput::Move { x: x + dx, y: y + dy }).collect();
            let (ux, uy) = moved.last().map_or((x, y), |&(dx, dy)| (x + dx, y + dy));
            after.push(RawInput::Button { x: ux, y: uy, button: 0, down: false });
            let start = vec![RawInput::Move { x, y }, RawInput::Button { x, y, button: 0, down: true }];
            match held {
                // (The probe's press lasts 150 ms more: the helper's
                // pause after it.)
                Some(ms) => {
                    hold = Some((ms + 150, after));
                    start
                }
                None => with(start, after),
            }
        }
        c if c.starts_with("client pressed: ") => {
            let wparam = u32::from_str_radix(&c["client pressed: F".len()..][..3], 16).unwrap() | 0xF000;
            p.press_wp = wparam;
            release = c.ends_with("item 0").then_some(at.item0);
            p.press_lp = release.map_or(0, |(x, y)| make_long(x, y));
            press = at.client;
            let (x, y) = at.client;
            with(vec![RawInput::Move { x, y }, RawInput::Button { x, y, button: 0, down: true }, RawInput::Button { x, y, button: 0, down: false }], keys(&[VK_ESCAPE, VK_ESCAPE]))
        }
        c if c.starts_with("bar hovered, ") => {
            p.hover_wp = u32::from_str_radix(&c[c.find(": F").unwrap() + 3..][..3], 16).unwrap() | 0xF000;
            release = Some(at.item0);
            press = at.client;
            let (x, y) = at.client;
            let (ix, iy) = at.item0;
            let mut events = vec![RawInput::Move { x, y }];
            if c.contains("button held") {
                events.extend([RawInput::Button { x, y, button: 0, down: true }, RawInput::Move { x: ix, y: iy }, RawInput::Button { x: ix, y: iy, button: 0, down: false }]);
            } else {
                events.push(RawInput::Move { x: ix, y: iy });
            }
            with(events, keys(&[VK_ESCAPE, VK_ESCAPE]))
        }
        c if c.starts_with("button up, ") => {
            let wparam = u32::from_str_radix(&c[c.find(": F").unwrap() + 3..][..3], 16).unwrap() | 0xF000;
            let pointer = if c.contains("in the client") { at.client } else if c.contains("on item 0") { at.item0 } else { at.icon };
            ctx.shared.borrow_mut().gui.cursor = pointer;
            press = (0, 0);
            release = c.ends_with("item 0").then_some(at.item0);
            sent = Some((wparam, release.map_or(0, |(x, y)| make_long(x, y))));
            keys(&[VK_ESCAPE, VK_ESCAPE])
        }
        other => panic!("a step not done here: {other}"),
    };
    p.lines.clear();
    p.logging = true;
    let win = p.win;
    if tracked.is_some() || sent.is_some() {
        for event in events {
            ctx.shared.borrow_mut().gui.push_input(event);
        }
        p.depth = 1;
        if let Some(flags) = tracked {
            let (x, y) = at.client;
            let menu = p.ctx_menu;
            let answer = crate::win32::menu::dispatch(ctx, p, "TrackPopupMenu", &[menu, flags, x as u32, y as u32, 0, win, 0], 7).unwrap().value;
            p.lines.push(format!("TrackPopupMenu returned {}", answer as i32));
        } else if let Some((wparam, lparam)) = sent {
            send(ctx, p, win, WM_SYSCOMMAND, wparam, lparam);
        }
        p.depth = 0;
        deliver(p, Vec::new());
    } else {
        p.hold = hold;
        deliver(p, events);
        assert!(p.hold.is_none(), "{name}: the hold not over");
    }
    p.logging = false;
    (p.press_wp, p.hover_wp) = (0, 0);
    finish(p, press, release, tracked.is_none())
}

/// Round r1615 replayed: menus closing (#1615), the caption pressed and
/// moved a little or held (#1616), SC_MOUSEMENU sent with the button
/// held or up (#1617), each step as Windows.
#[test]
fn round_r1615_is_windows() {
    let ctx = context();
    let mut p = probe(&ctx);
    round(&mut p);
    let all = kept_steps(KEPT_R1615);
    let mut differ = Vec::new();
    for step in &all {
        let ours = do_round_step(&mut p, &step.name);
        if ours != step.lines {
            differ.push(format!("step {}:\n  Windows:\n    {}\n  OTW:\n    {}", step.name, step.lines.join("\n    "), ours.join("\n    ")));
        }
    }
    assert!(differ.is_empty(), "{} of {} steps differ:\n{}", differ.len(), all.len(), differ.join("\n"));
    assert_eq!(all.len(), 59);
}

#[path = "ncmouse_r1639_tests.rs"]
mod r1639;
#[path = "ncmouse_r1651_tests.rs"]
mod r1651;
#[path = "ncmouse_r1664_tests.rs"]
mod r1664;
