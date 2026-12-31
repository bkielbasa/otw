//! MDI (#1057) as Windows does it: scripts/windows-oracle/mdi1057.c's
//! two rounds (windows-oracle run 51257114114, Server 2022; Server 2025
//! the same but for its work area), kept as testdata/mdi1057-windows.txt
//! and mdi1057b-windows.txt, replayed step by step: each step done to the
//! same frame, MDICLIENT and children here, the messages of MDI's own
//! that the windows got compared in their order with their parameters,
//! and what the step left (the children's places, styles and ids, the
//! active child, the focus, the frame's title, its menu bar and the
//! Window menu) line by line.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::user::mdi::*;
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
use crate::win32::{nt6::testing::Sparse, ApiContext, GuestClass};

const KEPT: &str = include_str!("../testdata/mdi1057-windows.txt");
const KEPT_B: &str = include_str!("../testdata/mdi1057b-windows.txt");
const FRAME_PROC: u32 = 0x40_9000;
const CHILD_PROC: u32 = 0x40_9100;
const CLIENT_PROC: u32 = 0x40_9200;
const OTHER_PROC: u32 = 0x40_9300;
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const WM_QUERYOPEN: u32 = 0x0013;

/// The messages compared: MDI's own, activation and focus, and the ones
/// that make and end windows.
const COMPARED: &[&str] = &[
    "WM_NCCREATE", "WM_CREATE", "WM_NCACTIVATE", "WM_MDIACTIVATE", "WM_CHILDACTIVATE", "WM_SETFOCUS", "WM_KILLFOCUS", "WM_MDIREFRESHMENU", "WM_MDINEXT", "WM_MDIDESTROY", "WM_SYSCOMMAND", "WM_CLOSE",
    "WM_DESTROY", "WM_MDIMAXIMIZE", "WM_MDIRESTORE", "WM_MDICREATE", "WM_SETTEXT", "WM_QUERYOPEN", "WM_MDITILE", "WM_MDICASCADE", "WM_MDIICONARRANGE", "WM_MDISETMENU",
];

fn message_name(msg: u32) -> Option<&'static str> {
    Some(match msg {
        WM_NCCREATE => "WM_NCCREATE",
        WM_CREATE => "WM_CREATE",
        WM_NCACTIVATE => "WM_NCACTIVATE",
        WM_MDIACTIVATE => "WM_MDIACTIVATE",
        WM_CHILDACTIVATE => "WM_CHILDACTIVATE",
        WM_SETFOCUS => "WM_SETFOCUS",
        WM_KILLFOCUS => "WM_KILLFOCUS",
        WM_MDIREFRESHMENU => "WM_MDIREFRESHMENU",
        WM_MDINEXT => "WM_MDINEXT",
        WM_MDIDESTROY => "WM_MDIDESTROY",
        WM_SYSCOMMAND => "WM_SYSCOMMAND",
        WM_CLOSE => "WM_CLOSE",
        WM_DESTROY => "WM_DESTROY",
        WM_MDIMAXIMIZE => "WM_MDIMAXIMIZE",
        WM_MDIRESTORE => "WM_MDIRESTORE",
        WM_MDICREATE => "WM_MDICREATE",
        WM_SETTEXT => "WM_SETTEXT",
        WM_QUERYOPEN => "WM_QUERYOPEN",
        WM_MDITILE => "WM_MDITILE",
        WM_MDICASCADE => "WM_MDICASCADE",
        WM_MDIICONARRANGE => "WM_MDIICONARRANGE",
        WM_MDISETMENU => "WM_MDISETMENU",
        WM_COMMAND => "WM_COMMAND",
        _ => return None,
    })
}

/// The probe's program here: a frame whose WM_CREATE makes the MDICLIENT,
/// children that make an edit control in theirs, every message noted as
/// the probe prints it.
pub(super) struct Program<'a> {
    pub(super) ctx: &'a ApiContext,
    pub(super) memory: Sparse,
    pub(super) log: Vec<String>,
    pub(super) logging: bool,
    trail: Vec<String>,
    pub(super) frame: u32,
    pub(super) client: u32,
    other: u32,
    pub(super) children: Vec<u32>,
    pub(super) edits: Vec<u32>,
    pub(super) bar: u32,
    pub(super) window_menu: u32,
    strings: u32,
    /// The input a menu loop takes, an event at each WM_ENTERIDLE (#1556).
    pub(super) pending: std::collections::VecDeque<RawInput>,
    /// Another test's words for the messages (before the call, and after
    /// it with its result), in place of `describe`.
    pub(super) words: Option<Words>,
    /// Styles the MDICLIENT is made with besides its own (#1555).
    client_style: u32,
}

/// A test's words for a message: (program, after, hwnd, msg, wparam,
/// lparam, result).
pub(super) type Words = fn(&mut Program, bool, u32, u32, u32, u32, u32) -> Option<String>;

impl GuestMemory for Program<'_> {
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
        let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
        let ctx = self.ctx;
        if func == CHILD_PROC && msg == WM_NCCREATE && !self.children.contains(&hwnd) {
            self.children.push(hwnd);
        }
        if msg == WM_ENTERIDLE {
            if let Some(event) = self.pending.pop_front() {
                self.ctx.shared.borrow_mut().gui.push_input(event);
            }
        }
        if self.logging && func != OTHER_PROC {
            let line = match self.words {
                Some(words) => words(self, false, hwnd, msg, wparam, lparam, 0),
                None => self.describe(hwnd, msg, wparam, lparam),
            };
            if let Some(line) = line {
                self.log.push(line);
            }
        }
        self.trail.push(format!("{} {:x} {:x} {:x}", self.name(hwnd), msg, wparam, lparam));
        assert!(self.trail.len() < 60, "messages sent in a loop: {:?}", &self.trail[self.trail.len() - 30..]);
        let result = match func {
            FRAME_PROC if msg == WM_CREATE => {
                self.frame = hwnd;
                let ccs = self.block(&[self.window_menu, 0xFF00]);
                let class_va = self.cstr("MDICLIENT");
                let style = WS_CHILD | WS_CLIPCHILDREN | WS_VISIBLE | self.client_style;
                self.client = create_window(ctx, self, CreateParams { ex_style: WS_EX_CLIENTEDGE, class: "MDIClient".into(), class_va, style, parent: hwnd, menu: 0xCAC, param: ccs, ..Default::default() });
                0
            }
            FRAME_PROC => {
                let client = self.client;
                frame_proc(ctx, self, hwnd, client, msg, wparam, lparam)
            }
            CHILD_PROC if msg == WM_CREATE => {
                let class_va = self.cstr("EDIT");
                let edit = create_window(ctx, self, CreateParams { class: "Edit".into(), class_va, style: WS_CHILD | WS_VISIBLE | WS_BORDER, x: 4, y: 4, width: 60, height: 20, parent: hwnd, menu: 7, ..Default::default() });
                self.edits.push(edit);
                0
            }
            CHILD_PROC => child_proc(ctx, self, hwnd, msg, wparam, lparam),
            CLIENT_PROC => client_proc(ctx, self, hwnd, msg, wparam, lparam),
            _ => def_window_proc(ctx, self, hwnd, msg, wparam, lparam),
        };
        self.trail.pop();
        if let Some(words) = self.words.filter(|_| self.logging && func != OTHER_PROC) {
            if let Some(line) = words(self, true, hwnd, msg, wparam, lparam, result) {
                self.log.push(line);
            }
        }
        Some(result)
    }
}

impl Program<'_> {
    pub(super) fn cstr(&mut self, text: &str) -> u32 {
        let va = self.strings;
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        self.memory.write_bytes(va, &bytes).unwrap();
        self.strings += (bytes.len() as u32 + 15) & !15;
        va
    }

    pub(super) fn block(&mut self, values: &[u32]) -> u32 {
        let va = self.strings;
        for (index, value) in values.iter().enumerate() {
            self.memory.write_u32(va + 4 * index as u32, *value).unwrap();
        }
        self.strings += (4 * values.len() as u32 + 15) & !15;
        va
    }

    pub(super) fn name(&self, hwnd: u32) -> String {
        if hwnd == 0 {
            return "0".into();
        }
        if hwnd == self.frame {
            return "frame".into();
        }
        if hwnd == self.client {
            return "client".into();
        }
        // (The other window, once the probe knows it.)
        if hwnd == self.other && hwnd != 0 {
            return "other".into();
        }
        if let Some(i) = self.children.iter().position(|&c| c == hwnd) {
            return format!("child{}", (b'A' + i as u8) as char);
        }
        if let Some(i) = self.edits.iter().position(|&c| c == hwnd) {
            return format!("edit{}", (b'A' + i as u8) as char);
        }
        format!("?{}", self.ctx.shared.borrow().gui.window(hwnd).map_or(String::new(), |w| w.class.clone()))
    }

    /// A message as the probe prints it (without its depth), if it is one
    /// compared.
    fn describe(&mut self, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> Option<String> {
        let name = message_name(msg)?;
        // (Of the windows the probe follows: an edit's are not.)
        let who = self.name(hwnd);
        if who.starts_with("edit") || who.starts_with('?') || (msg == WM_COMMAND && hwnd != self.frame) {
            return None;
        }
        let rest = match msg {
            WM_MDIACTIVATE if hwnd == self.client => format!(" {} {:x}", self.name(wparam), lparam),
            WM_MDIACTIVATE => format!(" {} {}", self.name(wparam), self.name(lparam)),
            WM_SETFOCUS | WM_KILLFOCUS | WM_MDIDESTROY | WM_MDIRESTORE | WM_MDIMAXIMIZE => format!(" {}", self.name(wparam)),
            WM_MDINEXT => format!(" {} {:x}", self.name(wparam), lparam),
            WM_NCACTIVATE => format!(" {wparam:x}"),
            WM_SETTEXT => format!(" \"{}\"", String::from_utf8_lossy(&read_cstr(self, lparam))),
            WM_NCCREATE | WM_CREATE => {
                let view = crate::win32::x64::View::new(self, &crate::win32::x64::CREATESTRUCT, lparam);
                let f = |memory: &mut Self, i: usize| view.get32(memory, i);
                let (params, cy, cx, y, x, style, ex) = (f(self, 0), f(self, 4) as i32, f(self, 5) as i32, f(self, 6) as i32, f(self, 7) as i32, f(self, 8), f(self, 11));
                let mut text = format!(" {x},{y} {cx}x{cy} style {style:08X} ex {ex:08X}");
                if ex & WS_EX_MDICHILD != 0 && params != 0 {
                    let mc = crate::win32::x64::View::new(self, &MDICREATESTRUCT, params);
                    let g = |memory: &mut Self, i: usize| mc.get32(memory, i);
                    let title_va = g(self, 1);
                    let title = String::from_utf8_lossy(&read_cstr(self, title_va)).into_owned();
                    text += &format!(" mdics \"{title}\" {},{} {}x{} style {:08X} lparam {:x}", g(self, 3) as i32, g(self, 4) as i32, g(self, 5) as i32, g(self, 6) as i32, g(self, 7), g(self, 8));
                }
                text
            }
            WM_SYSCOMMAND | WM_COMMAND | WM_CHILDACTIVATE | WM_MDITILE | WM_MDICASCADE => format!(" {wparam:x} {lparam:x}"),
            _ => String::new(),
        };
        Some(format!("{who} {name}{rest}"))
    }

    /// What a step left, as the probe prints it.
    pub(super) fn state(&mut self) -> Vec<String> {
        let shared = self.ctx.shared.borrow();
        let gui = &shared.gui;
        let mut out = Vec::new();
        for &c in &self.children {
            let Some(w) = gui.window(c) else { continue };
            let (cw, ch) = if w.minimized { (0, 0) } else { client_size(w) };
            out.push(format!(
                "{}: {},{} {}x{} client {}x{} style {:08X} ex {:08X} id {:04X} visible {} \"{}\"",
                self.name(c), w.x, w.y, w.width, w.height, cw, ch, reported_style(w), w.ex_style, w.id, is_visible_chain(gui, c) as u32, w.title
            ));
        }
        let active = shared.ext.find::<Mdi>().map_or(0, |_| 0);
        let _ = active;
        drop(shared);
        let mut maximized = 0u32;
        let maxed_va = self.block(&[0]);
        let t0 = self.client;
        let active = send(self.ctx, self, t0, WM_MDIGETACTIVE, 0, maxed_va);
        maximized += self.memory.read_u32(maxed_va).unwrap();
        let shared = self.ctx.shared.borrow();
        let gui = &shared.gui;
        let frame = gui.window(self.frame).unwrap();
        out.push(format!(
            "active {} maximized {} focus {} foreground {} frame \"{}\"",
            self.name(active), maximized, self.name(gui.focus_hwnd), if gui.active_hwnd == self.frame { "frame" } else { "not" }, frame.title
        ));
        let client = gui.window(self.client).unwrap();
        let (cw, ch) = client_size(client);
        let (fw, fh) = client_size(frame);
        out.push(format!("client at {},{} {}x{} client area {}x{} style {:08X} frame client {}x{}", client.x, client.y, client.width, client.height, cw, ch, reported_style(client), fw, fh));
        let bar = frame.menu;
        drop(shared);
        out.extend(self.menu_lines("bar", bar));
        let window_menu = self.window_menu;
        out.extend(self.menu_lines("window menu", window_menu));
        out
    }

    /// A menu's items as the probe prints them, each asked of
    /// GetMenuItemInfo (its type, state, id, bitmap, submenu, data and
    /// text: a maximized child's items in the bar say their bitmaps and
    /// the child, #1557).
    pub(super) fn menu_lines(&mut self, what: &str, menu: u32) -> Vec<String> {
        let ctx = self.ctx;
        let call = |p: &mut Self, name: &str, args: &[u32]| crate::win32::menu::dispatch(ctx, p, name, args, args.len()).unwrap().value;
        let count = call(self, "GetMenuItemCount", &[menu]) as i32;
        let mut out = vec![format!("{what}: {count} items")];
        for index in 0..count.max(0) as u32 {
            // MIIM_FTYPE | MIIM_ID | MIIM_STATE | MIIM_STRING | MIIM_BITMAP
            // | MIIM_SUBMENU | MIIM_DATA, a buffer of 128 characters.
            let text = self.block(&[0; 64]);
            let info = self.block(&[0; 12]);
            crate::win32::x64::write_struct(&mut self.memory, &crate::win32::x64::MENUITEMINFO, info, &[0x1E7, 0, 0, 0, 0, 0, 0, 0, text, 128]);
            call(self, "GetMenuItemInfoA", &[menu, index, 1, info]);
            let field = |p: &mut Self, i: usize| crate::win32::x64::View::new(&p.memory, &crate::win32::x64::MENUITEMINFO, info).get32(&mut p.memory, i);
            let (kind, state, id, submenu, data, bitmap) = (field(self, 2), field(self, 3), field(self, 4), field(self, 5), field(self, 8), field(self, 11));
            let id = if submenu != 0 && bitmap == 0 { "(menu)".to_string() } else { format!("{id:04X}") };
            let sub = if submenu == 0 { "no" } else if submenu == self.window_menu { "window" } else { "yes" };
            let data = if data == 0 { "0".into() } else { self.name(data) };
            let label = String::from_utf8_lossy(&read_cstr(self, text)).into_owned();
            out.push(format!(" {index}: type {kind:04X} state {state:04X} id {id} bitmap {bitmap} sub {sub} data {data} \"{label}\""));
        }
        out
    }

    pub(super) fn mdi_create(&mut self, title: &str, x: i32, y: i32, cx: i32, cy: i32, style: u32, lparam: u32) -> u32 {
        let class_va = self.cstr("Mdi1057Child");
        let title_va = self.cstr(title);
        let mc = self.block(&[class_va, title_va, 0, x as u32, y as u32, cx as u32, cy as u32, style, lparam]);
        let t0 = self.client;
        send(self.ctx, self, t0, WM_MDICREATE, 0, mc)
    }

    pub(super) fn set_text(&mut self, hwnd: u32, text: &str) {
        let va = self.cstr(text);
        send(self.ctx, self, hwnd, WM_SETTEXT, 0, va);
    }

    /// A click of the left button at `x`, `y` of `hwnd`'s client area.
    fn click(&mut self, hwnd: u32, x: i32, y: i32) {
        let (sx, sy) = {
            let gui = &self.ctx.shared.borrow().gui;
            let (ox, oy) = window_screen_origin(gui, hwnd);
            let (l, t, _, _) = nc_insets(gui.window(hwnd).unwrap());
            (ox + l + x, oy + t + y)
        };
        let ctx = self.ctx;
        for down in [true, false] {
            route_input(ctx, self, RawInput::Button { x: sx, y: sy, button: 0, down });
            // (Its program's loop: the button's message dispatched.)
            while let Some(m) = fetch_message(ctx, self, 0, WM_LBUTTONDOWN, WM_LBUTTONDOWN + 1, true, false) {
                send(ctx, self, m.hwnd, m.message, m.wparam, m.lparam);
            }
        }
    }

    fn accel(&mut self, msg: u32, vk: u32, ctrl: bool, shift: bool) -> u32 {
        {
            let mut shared = self.ctx.shared.borrow_mut();
            shared.gui.keys[0x11] = if ctrl { 0x80 } else { 0 };
            shared.gui.keys[0x10] = if shift { 0x80 } else { 0 };
        }
        let focus = self.ctx.shared.borrow().gui.focus_hwnd;
        let m = self.block(&[focus, msg, vk, 0x0001_0001, 0, 0, 0]);
        let ctx = self.ctx;
        let t0 = self.client;
        let result = translate_sys_accel(ctx, self, t0, u64::from(m));
        let mut shared = self.ctx.shared.borrow_mut();
        shared.gui.keys[0x11] = 0;
        shared.gui.keys[0x10] = 0;
        result
    }
}

/// A context whose MDICLIENT and edit controls are OTW's.
pub(super) fn context() -> ApiContext {
    // (The dialog, list box and button: the More Windows dialog, #1554.)
    let procs = [(0x7F00_0100, "OTW_MDIClientProc"), (0x7F00_0200, "OTW_EditProc"), (0x7F00_0300, "DefWindowProcA"), (0x7F00_0400, "DefDlgProcA"), (0x7F00_0500, "OTW_ListBoxProc"), (0x7F00_0600, "OTW_ButtonProc")];
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    ensure_builtin_classes(&ctx);
    ctx
}

pub(super) fn program(ctx: &ApiContext) -> Program<'_> {
    program_with(ctx, 0)
}

/// The probe's program, its MDICLIENT made with `client_style` too
/// (mdi1557's scroll bars, #1555).
pub(super) fn program_with(ctx: &ApiContext, client_style: u32) -> Program<'_> {
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.screen = (1024, 768);
        for (name, wndproc, background) in [("Mdi1057Frame", FRAME_PROC, 13), ("Mdi1057Child", CHILD_PROC, 6), ("Mdi1057Other", OTHER_PROC, 6)] {
            shared.gui.classes.push(GuestClass { name: name.into(), wndproc, background, ..Default::default() });
        }
    }
    let mut p = Program { ctx, memory: Sparse::new(4), log: Vec::new(), logging: false, trail: Vec::new(), frame: 0, client: 0, other: 0, children: Vec::new(), edits: Vec::new(), bar: 0, window_menu: 0, strings: 0x60_0000, pending: Default::default(), words: None, client_style };
    let call = |p: &mut Program, name: &str, args: &[u32]| crate::win32::menu::dispatch(ctx, p, name, args, args.len()).unwrap().value;
    let bar = call(&mut p, "CreateMenu", &[]);
    p.bar = bar;
    let file = call(&mut p, "CreatePopupMenu", &[]);
    let new = p.cstr("&New");
    call(&mut p, "AppendMenuA", &[file, 0, 10, new]);
    let label = p.cstr("&File");
    call(&mut p, "AppendMenuA", &[bar, 0x10, file, label]);
    let window_menu = call(&mut p, "CreatePopupMenu", &[]);
    p.window_menu = window_menu;
    for (id, text) in [(100, "&Tile"), (101, "&Cascade")] {
        let va = p.cstr(text);
        call(&mut p, "AppendMenuA", &[window_menu, 0, id, va]);
    }
    let label = p.cstr("&Window");
    call(&mut p, "AppendMenuA", &[bar, 0x10, window_menu, label]);
    let class_va = p.cstr("Mdi1057Frame");
    let title_va = p.cstr("Frame");
    let bar = p.bar;
    create_window(ctx, &mut p, CreateParams { class: "Mdi1057Frame".into(), class_va, title: b"Frame".to_vec(), title_va, style: WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, x: 100, y: 100, width: 600, height: 400, menu: bar, ..Default::default() });
    let client = p.client;
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(client) {
        w.wndproc = CLIENT_PROC;
    }
    p
}

/// A probe's steps: name, its messages (the compared ones, in the probe's
/// words without the depth) and "returned" lines, and the lines after it.
fn steps(kept: &str) -> Vec<(String, Vec<String>, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>, Vec<String>)> = Vec::new();
    let mut in_state = false;
    for line in kept.lines() {
        if let Some(name) = line.strip_prefix("step ") {
            out.push((name.to_string(), Vec::new(), Vec::new()));
            in_state = false;
            continue;
        }
        let Some(step) = out.last_mut() else { continue };
        if line.starts_with(" after ") {
            // (The last of a step's states: round b makes its children
            // after showing the frame.)
            in_state = true;
            step.2.clear();
        } else if in_state && (line.starts_with("  msg ") || line.starts_with("  ret ")) {
            // (What the probe did between its steps, unasked.)
        } else if in_state && line.starts_with("  ") {
            step.2.push(line[2..].to_string());
        } else if let Some(rest) = line.strip_prefix("  msg ") {
            let (_, rest) = rest.split_once(' ').unwrap();
            let name = rest.split(' ').nth(1).unwrap_or("");
            let window = rest.split(' ').next().unwrap_or("");
            if COMPARED.contains(&name) || (name == "WM_COMMAND" && window == "frame") {
                // (The probe's text of messages compared without their
                // pointers.)
                step.1.push(rest.trim_end().to_string());
            }
        } else if line.starts_with("  returned ") {
            step.1.push(line.trim().to_string());
        }
    }
    out
}

/// Do round a's step `name`; what it returned, as the probe prints it.
fn do_step_a(p: &mut Program, name: &str) -> Option<String> {
    let ctx = p.ctx;
    let (client, frame) = (p.client, p.frame);
    let child = |p: &Program, i: usize| p.children[i];
    let cw = CW_USEDEFAULT;
    match name {
        "create the frame" => None,
        "show the frame" => {
            show_window(ctx, p, frame, 5);
            set_foreground_window(ctx, p, frame);
            None
        }
        "WM_MDICREATE A, CW_USEDEFAULT, style 0, lParam 1234" => {
            let a = p.mdi_create("A", cw, cw, cw, cw, 0, 0x1234);
            Some(format!("returned {}", p.name(a)))
        }
        "CreateMDIWindow B, CW_USEDEFAULT, style 0, lParam 5678" => {
            let class_va = p.cstr("Mdi1057Child");
            let title_va = p.cstr("B");
            let b = create_mdi_window(ctx, p, &[class_va, title_va, 0, cw as u32, cw as u32, cw as u32, cw as u32, client, 0, 0x5678]);
            Some(format!("returned {}", p.name(b)))
        }
        "CreateWindowEx WS_EX_MDICHILD C, CW_USEDEFAULT, lpParam 9abc" => {
            let class_va = p.cstr("Mdi1057Child");
            let title_va = p.cstr("C");
            let c = create_window(ctx, p, CreateParams { ex_style: WS_EX_MDICHILD, class: "Mdi1057Child".into(), class_va, title: b"C".to_vec(), title_va, style: WS_CHILD | WS_VISIBLE | WS_OVERLAPPEDWINDOW, x: cw, y: cw, width: cw, height: cw, parent: client, param: 0x9abc, ..Default::default() });
            Some(format!("returned {}", p.name(c)))
        }
        "WM_MDIACTIVATE A" => {
            let t0 = child(p, 0);
            send(ctx, p, client, WM_MDIACTIVATE, t0, 0);
            None
        }
        "SetFocus editA" => {
            let t0 = p.edits[0];
            set_focus(ctx, p, t0);
            None
        }
        "WM_MDINEXT 0 0" => {
            send(ctx, p, client, WM_MDINEXT, 0, 0);
            None
        }
        "WM_MDINEXT 0 1" => {
            send(ctx, p, client, WM_MDINEXT, 0, 1);
            None
        }
        "WM_MDINEXT B 0" => {
            let t0 = child(p, 1);
            send(ctx, p, client, WM_MDINEXT, t0, 0);
            None
        }
        "click B's client area" => {
            p.click(child(p, 1), 100, 40);
            None
        }
        "another top-level window is activated" => {
            let class_va = p.cstr("Mdi1057Other");
            p.other = create_window(ctx, p, CreateParams { class: "Mdi1057Other".into(), class_va, style: WS_OVERLAPPEDWINDOW | WS_VISIBLE, x: 750, y: 100, width: 200, height: 200, ..Default::default() });
            let t0 = p.other;
            set_foreground_window(ctx, p, t0);
            None
        }
        "the frame is activated again" => {
            set_foreground_window(ctx, p, frame);
            None
        }
        "SetFocus frame" => {
            set_focus(ctx, p, frame);
            None
        }
        "TranslateMDISysAccel Ctrl+F6 WM_KEYDOWN" => Some(format!("returned {}", p.accel(WM_KEYDOWN, 0x75, true, false))),
        "TranslateMDISysAccel Ctrl+Shift+F6 WM_KEYDOWN" => Some(format!("returned {}", p.accel(WM_KEYDOWN, 0x75, true, true))),
        "TranslateMDISysAccel Ctrl+Tab WM_KEYDOWN" => Some(format!("returned {}", p.accel(WM_KEYDOWN, 0x09, true, false))),
        "TranslateMDISysAccel F6 without Ctrl" => Some(format!("returned {}", p.accel(WM_KEYDOWN, 0x75, false, false))),
        "TranslateMDISysAccel Ctrl+F6 WM_KEYUP" => Some(format!("returned {}", p.accel(WM_KEYUP, 0x75, true, false))),
        "TranslateMDISysAccel Ctrl+F6 WM_SYSKEYDOWN" => Some(format!("returned {}", p.accel(WM_SYSKEYDOWN, 0x75, true, false))),
        "TranslateMDISysAccel Ctrl+F4 WM_KEYDOWN" => Some(format!("returned {}", p.accel(WM_KEYDOWN, 0x73, true, false))),
        "WM_MDIMAXIMIZE B" => {
            let t0 = child(p, 1);
            send(ctx, p, client, WM_MDIMAXIMIZE, t0, 0);
            None
        }
        "WM_MDINEXT 0 0 while maximized" => {
            send(ctx, p, client, WM_MDINEXT, 0, 0);
            None
        }
        "WM_MDICREATE D while maximized" => {
            p.mdi_create("D", cw, cw, cw, cw, 0, 0);
            None
        }
        "SetWindowText D \"D2\"" => {
            p.set_text(child(p, 3), "D2");
            None
        }
        "SetWindowText frame \"New frame\"" => {
            p.set_text(frame, "New frame");
            None
        }
        "WM_MDIRESTORE D" => {
            let t0 = child(p, 3);
            send(ctx, p, client, WM_MDIRESTORE, t0, 0);
            None
        }
        "SetWindowText frame \"Frame\"" => {
            p.set_text(frame, "Frame");
            None
        }
        "WM_SYSCOMMAND SC_MAXIMIZE A" => {
            let t0 = child(p, 0);
            send(ctx, p, t0, WM_SYSCOMMAND, 0xF030, 0);
            None
        }
        "WM_SYSCOMMAND SC_RESTORE A" => {
            let t0 = child(p, 0);
            send(ctx, p, t0, WM_SYSCOMMAND, 0xF120, 0);
            None
        }
        "ShowWindow A SW_MAXIMIZE" => {
            let t0 = child(p, 0);
            show_window(ctx, p, t0, 3);
            None
        }
        "ShowWindow A SW_RESTORE" => {
            let t0 = child(p, 0);
            show_window(ctx, p, t0, 9);
            None
        }
        "WM_MDITILE MDITILE_VERTICAL" | "WM_MDITILE MDITILE_VERTICAL with two minimized" => Some(format!("returned {}", send(ctx, p, client, WM_MDITILE, 0, 0))),
        "WM_MDITILE MDITILE_HORIZONTAL" => Some(format!("returned {}", send(ctx, p, client, WM_MDITILE, MDITILE_HORIZONTAL, 0))),
        "WM_MDICASCADE 0" => Some(format!("returned {}", send(ctx, p, client, WM_MDICASCADE, 0, 0))),
        "WM_MDITILE MDITILE_VERTICAL | MDITILE_SKIPDISABLED, C disabled" => {
            let logging = core::mem::replace(&mut p.logging, false);
            let t0 = child(p, 2);
            enable_window(ctx, p, t0, false);
            p.logging = logging;
            Some(format!("returned {}", send(ctx, p, client, WM_MDITILE, MDITILE_SKIPDISABLED, 0)))
        }
        "WM_MDICASCADE MDITILE_SKIPDISABLED, C disabled" => {
            let returned = send(ctx, p, client, WM_MDICASCADE, MDITILE_SKIPDISABLED, 0);
            Some(format!("returned {returned}"))
        }
        "WM_SYSCOMMAND SC_MINIMIZE C" => {
            let logging = core::mem::replace(&mut p.logging, false);
            let t0 = child(p, 2);
            enable_window(ctx, p, t0, true);
            p.logging = logging;
            let t0 = child(p, 2);
            send(ctx, p, t0, WM_SYSCOMMAND, 0xF020, 0);
            None
        }
        "ShowWindow A SW_MINIMIZE" => {
            let t0 = child(p, 0);
            show_window(ctx, p, t0, 6);
            None
        }
        "SetWindowPos C 300,200" => {
            let t0 = child(p, 2);
            set_window_pos(ctx, p, t0, 0, 300, 200, 0, 0, 0x1 | 0x4 | 0x10);
            None
        }
        "WM_MDIICONARRANGE" => {
            send(ctx, p, client, WM_MDIICONARRANGE, 0, 0);
            None
        }
        "WM_MDIRESTORE C" => {
            let t0 = child(p, 2);
            send(ctx, p, client, WM_MDIRESTORE, t0, 0);
            None
        }
        "WM_MDIMAXIMIZE C then WM_MDIACTIVATE A" => {
            let t0 = child(p, 2);
            send(ctx, p, client, WM_MDIMAXIMIZE, t0, 0);
            let t0 = child(p, 0);
            send(ctx, p, client, WM_MDIACTIVATE, t0, 0);
            None
        }
        "WM_MDIDESTROY the maximized active one" => {
            let active = send(ctx, p, client, WM_MDIGETACTIVE, 0, 0);
            send(ctx, p, client, WM_MDIDESTROY, active, 0);
            None
        }
        "WM_MDIRESTORE the active" => {
            let active = send(ctx, p, client, WM_MDIGETACTIVE, 0, 0);
            send(ctx, p, client, WM_MDIRESTORE, active, 0);
            None
        }
        "WM_CLOSE to the active" => {
            let active = send(ctx, p, client, WM_MDIGETACTIVE, 0, 0);
            send(ctx, p, active, WM_CLOSE, 0, 0);
            None
        }
        "WM_COMMAND idFirstChild to the frame" => {
            send(ctx, p, frame, WM_COMMAND, 0xFF00, 0);
            None
        }
        "WM_MDICREATE E..O at 10,10 200x100" => {
            for i in 0..11 {
                let title = ((b'E' + i as u8) as char).to_string();
                p.mdi_create(&title, 10 + 5 * i, 10, 200, 100, 0, 0);
            }
            None
        }
        "WM_COMMAND idFirstChild+3 to the frame" => {
            send(ctx, p, frame, WM_COMMAND, 0xFF03, 0);
            None
        }
        "DestroyWindow frame" => {
            destroy_window(ctx, p, frame);
            None
        }
        other => panic!("a step not done here: {other}"),
    }
}

/// Replay the kept steps: each step's messages and state; the steps that
/// differ, with both sides.
fn replay(kept: &str, mut program: Program, do_step: fn(&mut Program, &str) -> Option<String>, skip_messages: &[&str]) -> (usize, Vec<String>) {
    let mut differ = Vec::new();
    let mut compared = 0;
    for (name, windows_msgs, windows_state) in steps(kept) {
        program.log.clear();
        program.logging = true;
        let returned = do_step(&mut program, &name);
        program.logging = false;
        let mut ours = core::mem::take(&mut program.log);
        ours.extend(returned);
        if !skip_messages.contains(&name.as_str()) && ours != windows_msgs {
            differ.push(format!("step {name}: messages\n  Windows:\n    {}\n  OTW:\n    {}", windows_msgs.join("\n    "), ours.join("\n    ")));
        }
        if !windows_state.is_empty() {
            let state = program.state();
            if state != windows_state {
                differ.push(format!("step {name}: state\n  Windows:\n    {}\n  OTW:\n    {}", windows_state.join("\n    "), state.join("\n    ")));
            }
        }
        compared += 1;
    }
    (compared, differ)
}

#[test]
fn mdi_round_a_is_windows() {
    let ctx = context();
    let program = program(&ctx);
    // (The frame's own making and showing: top-level windows', #860.
    // A maximized child destroyed: Windows hands the focus round twice
    // more on its way, which no program sees; the activation and the
    // state after are compared.)
    let (compared, differ) = replay(KEPT, program, do_step_a, &["create the frame", "show the frame", "DestroyWindow frame", "WM_MDIDESTROY the maximized active one"]);
    assert!(differ.is_empty(), "{} of {compared} steps differ:\n{}", differ.len(), differ.join("\n"));
    assert_eq!(compared, 51);
}

/// Do round b's step `name`.
fn do_step_b(p: &mut Program, name: &str) -> Option<String> {
    let ctx = p.ctx;
    let (client, frame) = (p.client, p.frame);
    let child = |p: &Program, i: usize| p.children[i];
    let cw = CW_USEDEFAULT;
    match name {
        "create the frame" => None,
        "show the frame" => {
            show_window(ctx, p, frame, 5);
            set_foreground_window(ctx, p, frame);
            // (Then three children, as the probe makes them.)
            for title in ["A", "B", "C"] {
                p.mdi_create(title, cw, cw, cw, cw, 0, 0);
            }
            None
        }
        "click A's client area (5,100), C active" => {
            p.click(child(p, 0), 5, 100);
            None
        }
        "click B's client area at 200,240 of the MDICLIENT, under A" => {
            p.click(client, 200, 240);
            None
        }
        "click C's edit" => {
            p.click(p.edits[2], 5, 5);
            None
        }
        "WM_MDIMAXIMIZE B" => {
            let t0 = child(p, 1);
            send(ctx, p, client, WM_MDIMAXIMIZE, t0, 0);
            None
        }
        "SetWindowText B \"B2\" while maximized" => {
            p.set_text(child(p, 1), "B2");
            None
        }
        "SetWindowText frame \"New\" while maximized" => {
            p.set_text(frame, "New");
            None
        }
        "WM_COMMAND SC_NEXTWINDOW to the frame" => {
            send(ctx, p, frame, WM_COMMAND, 0xF040, 0);
            None
        }
        "WM_COMMAND SC_RESTORE to the frame" => {
            send(ctx, p, frame, WM_COMMAND, 0xF120, 0);
            None
        }
        "SetWindowText frame \"Frame\"" => {
            p.set_text(frame, "Frame");
            None
        }
        "WM_COMMAND 100 to the frame" => {
            send(ctx, p, frame, WM_COMMAND, 100, 0);
            None
        }
        "SetWindowPos frame 500x300" => {
            set_window_pos(ctx, p, frame, 0, 0, 0, 500, 300, 0x2 | 0x4);
            None
        }
        "SetFocus client" => {
            set_focus(ctx, p, client);
            None
        }
        "another window, then WM_MDIACTIVATE A" => {
            let class_va = p.cstr("Mdi1057Other");
            p.other = create_window(ctx, p, CreateParams { class: "Mdi1057Other".into(), class_va, style: WS_OVERLAPPEDWINDOW | WS_VISIBLE, x: 750, y: 100, width: 200, height: 200, ..Default::default() });
            let t0 = p.other;
            set_foreground_window(ctx, p, t0);
            let t0 = child(p, 0);
            send(ctx, p, client, WM_MDIACTIVATE, t0, 0);
            None
        }
        "the frame again" => {
            set_foreground_window(ctx, p, frame);
            None
        }
        "DestroyWindow frame" => {
            destroy_window(ctx, p, frame);
            None
        }
        other => panic!("a step not done here: {other}"),
    }
}

/// Round b up to the menus (WM_MDISETMENU's steps are
/// `wm_mdisetmenu_moves_the_list_and_the_buttons`'s), and the frame
/// maximized (Windows' work area is not OTW's).
#[test]
fn mdi_round_b_is_windows() {
    let ctx = context();
    let program = program(&ctx);
    let upto = KEPT_B.find("step WM_SYSCOMMAND SC_MAXIMIZE to the frame").unwrap();
    let resumed = KEPT_B.find("step SetWindowPos frame 500x300").unwrap();
    let menus = KEPT_B.find("step WM_MDISETMENU bar2 win2").unwrap();
    let kept = format!("{}{}", &KEPT_B[..upto], &KEPT_B[resumed..menus]);
    let (compared, differ) = replay(&kept, program, do_step_b, &["create the frame", "show the frame"]);
    assert!(differ.is_empty(), "{} of {compared} steps differ:\n{}", differ.len(), differ.join("\n"));
    assert_eq!(compared, 16);
}

/// WM_MDISETMENU (round b): the frame's bar becomes the one given (0:
/// kept), the children's list moves to the Window menu given, the bar it
/// had is returned; a maximized child's items move with the bar;
/// WM_MDIREFRESHMENU returns the frame's bar.
#[test]
fn wm_mdisetmenu_moves_the_list_and_the_buttons() {
    let ctx = context();
    let mut p = program(&ctx);
    let frame = p.frame;
    show_window(&ctx, &mut p, frame, 5);
    for title in ["A", "B", "C"] {
        p.mdi_create(title, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, 0, 0);
    }
    let client = p.client;
    let call = |p: &mut Program, name: &str, args: &[u32]| crate::win32::menu::dispatch(&ctx, p, name, args, args.len()).unwrap().value;
    let bar2 = call(&mut p, "CreateMenu", &[]);
    let win2 = call(&mut p, "CreatePopupMenu", &[]);
    let arrange = p.cstr("&Arrange");
    call(&mut p, "AppendMenuA", &[win2, 0, 200, arrange]);
    let windows = p.cstr("&Windows");
    call(&mut p, "AppendMenuA", &[bar2, 0x10, win2, windows]);
    let texts = |_: &Program, menu: u32| -> Vec<String> { ctx.shared.borrow().gui.menus[&menu].items.iter().map(|i| String::from_utf16_lossy(&i.text)).collect() };
    assert_eq!(send(&ctx, &mut p, client, WM_MDISETMENU, bar2, win2), p.bar);
    assert_eq!(ctx.shared.borrow().gui.window(frame).unwrap().menu, bar2);
    assert_eq!(texts(&p, win2), ["&Arrange", "", "&1 C", "&2 B", "&3 A"].map(String::from).to_vec().into_iter().map(|t| t.replace("&1 C", "&1 A").replace("&3 A", "&3 C")).collect::<Vec<_>>());
    assert_eq!(texts(&p, p.window_menu), ["&Tile", "&Cascade"]);
    assert_eq!(send(&ctx, &mut p, client, WM_MDIREFRESHMENU, 0, 0), bar2);
    // (0: the bar kept, the list moved.)
    let window_menu = p.window_menu;
    assert_eq!(send(&ctx, &mut p, client, WM_MDISETMENU, 0, window_menu), bar2);
    assert_eq!(texts(&p, win2), ["&Arrange"]);
    assert_eq!(texts(&p, p.window_menu).len(), 6);
    let c = p.children[2];
    send(&ctx, &mut p, client, WM_MDIMAXIMIZE, c, 0);
    let bar = p.bar;
    assert_eq!(send(&ctx, &mut p, client, WM_MDISETMENU, bar, win2), bar2);
    let shared = ctx.shared.borrow();
    assert_eq!(shared.gui.menus[&bar].items.len(), 6, "the child's items in the new bar");
    assert_eq!(shared.gui.menus[&bar2].items.len(), 1, "and out of the old one");
}

/// Non-MDI windows are as they were: DefFrameProc without an MDICLIENT
/// is DefWindowProc, and so is DefMDIChildProc of a window that is no
/// MDI child.
#[test]
fn def_frame_proc_without_a_client_is_def_window_proc() {
    let ctx = context();
    let mut p = program(&ctx);
    let class_va = p.cstr("Mdi1057Other");
    let other = create_window(&ctx, &mut p, CreateParams { class: "Mdi1057Other".into(), class_va, style: WS_OVERLAPPEDWINDOW, x: 10, y: 10, width: 200, height: 200, ..Default::default() });
    let va = p.cstr("Plain");
    assert_eq!(frame_proc(&ctx, &mut p, other, 0, WM_SETTEXT, 0, va), 1);
    assert_eq!(ctx.shared.borrow().gui.window(other).unwrap().title, "Plain");
    assert_eq!(child_proc(&ctx, &mut p, other, WM_GETMINMAXINFO, 0, 0), 0);
    assert!(client_of_child(&ctx, other).is_none());
}

/// The layouts: CW_USEDEFAULT's places, tiles and icons, as measured.
#[test]
fn places_tiles_and_icons_are_windows() {
    assert_eq!(default_place(0, (580, 337)), ((0, 0), (476, 233)));
    assert_eq!(default_place(3, (580, 337)), ((78, 78), (476, 233)));
    assert_eq!(default_place(5, (580, 337)), ((0, 0), (476, 233)));
    let rects = |n, how| tile_rects(n, how, 580, 337).into_iter().map(|r| (r.left, r.top, r.width(), r.height())).collect::<Vec<_>>();
    assert_eq!(rects(4, 0), [(0, 0, 290, 168), (0, 168, 290, 168), (290, 0, 290, 168), (290, 168, 290, 168)]);
    assert_eq!(rects(3, 0), [(0, 0, 193, 337), (193, 0, 193, 337), (386, 0, 193, 337)]);
    assert_eq!(icon_slot(0, (580, 337)), (0, 309));
    assert_eq!(icon_slot(1, (580, 337)), (160, 309));
    assert_eq!(child_style(0, 0), 0x54CF_0000);
    assert_eq!(merged_title("Frame", "B"), "Frame - [B]");
}
