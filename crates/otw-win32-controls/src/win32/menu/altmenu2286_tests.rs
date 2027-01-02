//! Tests of the menu loop DefWindowProc's SC_KEYMENU starts in a window
//! without a menu bar, and how it ends: by a key, a click, the capture, the
//! foreground (#2286). They replay what Windows gave (windows-oracle
//! altmenu2286.c, `testdata/altmenu2286-windows.txt`).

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
const INPUT: u32 = 0x2_A200;
const TEXT: u32 = 0x2_A300;
const A: u32 = 0x10;
const B: u32 = 0x20;
const UP: u32 = 0x1_0000;
const EXTENDED: u32 = 0x2_0000;

fn api(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &'static str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", crate::kernel::pe::ImportName::named(name), args, 0).map_or(0, |o| o.value)
}

fn name(message: u32) -> Option<&'static str> {
    Some(match message {
        WM_KEYDOWN => "WM_KEYDOWN",
        WM_KEYUP => "WM_KEYUP",
        WM_SYSKEYDOWN => "WM_SYSKEYDOWN",
        WM_SYSKEYUP => "WM_SYSKEYUP",
        WM_CHAR => "WM_CHAR",
        WM_SYSCHAR => "WM_SYSCHAR",
        WM_SYSCOMMAND => "WM_SYSCOMMAND",
        0x0211 => "WM_ENTERMENULOOP",
        0x0212 => "WM_EXITMENULOOP",
        0x0116 => "WM_INITMENU",
        0x0117 => "WM_INITMENUPOPUP",
        0x0125 => "WM_UNINITMENUPOPUP",
        0x011F => "WM_MENUSELECT",
        0x0120 => "WM_MENUCHAR",
        0x0215 => "WM_CAPTURECHANGED",
        0x0213 => "WM_NEXTMENU",
        WM_CANCELMODE => "WM_CANCELMODE",
        WM_ACTIVATE => "WM_ACTIVATE",
        WM_LBUTTONDOWN => "WM_LBUTTONDOWN",
        WM_LBUTTONUP => "WM_LBUTTONUP",
        _ => return None,
    })
}

/// The probe's program: window A, whose messages it prints, and B; the
/// steps of a section still to do.
struct Probe<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    steps: Vec<char>,
    /// What WM_MENUCHAR is answered with (None: DefWindowProc's answer).
    menuchar: Option<u32>,
    /// Whether WM_CANCELMODE is kept from DefWindowProc.
    keeps_cancel: bool,
    in_loop: bool,
    lines: Vec<String>,
    /// Each WM_ENTERIDLE: the popup window it names (0: none open), and
    /// whether the desktop gives the program every click then.
    waits: Vec<(u32, bool)>,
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
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        assert_eq!(func, PROGRAM_PROC);
        let ctx = self.ctx;
        let (hwnd, message, wparam, lparam) = (args[0], args[1], args[2], args[3]);
        if hwnd != A {
            return Some(def_window_proc(ctx, self, hwnd, message, wparam, lparam));
        }
        match message {
            0x0211 => self.in_loop = true,
            0x0212 => self.in_loop = false,
            // The probe's timer, handed out while the loop waits.
            0x0121 => {
                self.waits.push((lparam, ctx.shared.borrow().gui.shown.share().in_menu()));
                if ctx.shared.borrow().gui.input.is_empty() {
                    self.step();
                }
                return Some(0);
            }
            _ => {}
        }
        if let Some(name) = name(message) {
            let line = match message {
                0x0116 | 0x0117 | 0x0125 => format!("A: {name} {} {lparam:08x}", self.which(wparam)),
                0x011F | 0x0120 => format!("A: {name} {wparam:08x} {}", self.which(lparam)),
                0x0215 => format!("A: {name} to {}", if lparam == 0 { "none" } else { "other" }),
                0x0213 | WM_ACTIVATE => format!("A: {name} {wparam:x}"),
                _ => format!("A: {name} {wparam:04x} {lparam:08x}"),
            };
            self.lines.push(line);
        }
        match message {
            WM_CANCELMODE if self.keeps_cancel => Some(0),
            0x0120 if self.menuchar.is_some() => self.menuchar,
            WM_SYSCOMMAND if wparam & 0xFFF0 != 0xF100 => Some(0),
            _ => Some(def_window_proc(ctx, self, hwnd, message, wparam, lparam)),
        }
    }
}

impl<'a> Probe<'a> {
    fn new(ctx: &'a ApiContext, ptr_size: u32, steps: &str) -> Self {
        Probe { ctx, memory: Sparse::new(ptr_size), steps: steps.chars().collect(), menuchar: None, keeps_cancel: false, in_loop: false, lines: Vec::new(), waits: Vec::new() }
    }

    /// The probe's name of a menu of A's.
    fn which(&mut self, menu: u32) -> &'static str {
        if menu == 0 {
            return "none";
        }
        let ctx = self.ctx;
        let bar = ctx.shared.borrow().gui.window(A).unwrap().menu;
        if menu == bar {
            return "bar";
        }
        let sys = api(ctx, self, "GetSystemMenu", &[A, 0]);
        if sys != 0 && menu == sys {
            "sys"
        } else if sys != 0 && api(ctx, self, "GetSubMenu", &[menu, 0]) == sys {
            "sysplace"
        } else {
            "other"
        }
    }

    /// `key` (with [`UP`] and [`EXTENDED`]) typed by SendInput.
    fn key(&mut self, key: u32) {
        let ctx = self.ctx;
        let (size, at) = if self.ptr_size() == 8 { (40, INPUT + 8) } else { (28, INPUT + 4) };
        let vk = key & 0xFF;
        let scan = api(ctx, self, "MapVirtualKeyA", &[vk, 0]) as u16;
        self.memory.write_bytes(INPUT, &[0; 40]).unwrap();
        self.memory.write_u32(INPUT, 1).unwrap();
        self.memory.write_bytes(at, &(vk as u16).to_le_bytes()).unwrap();
        self.memory.write_bytes(at + 2, &scan.to_le_bytes()).unwrap();
        self.memory.write_u32(at + 4, u32::from(key & EXTENDED != 0) | if key & UP != 0 { 2 } else { 0 }).unwrap();
        assert_eq!(api(ctx, self, "SendInput", &[1, INPUT, size]), 1);
    }

    fn press(&mut self, key: u32) {
        self.key(key);
        self.key(key | UP);
    }

    fn click(&mut self, x: i32, y: i32) {
        let mut shared = self.ctx.shared.borrow_mut();
        for down in [true, false] {
            shared.gui.push_input(RawInput::Button { x, y, button: 0, down });
        }
    }

    /// The next step of the section; with none left, an Esc as long as the
    /// loop runs. Whether there was one.
    fn step(&mut self) -> bool {
        let ctx = self.ctx;
        if self.steps.is_empty() && !self.in_loop {
            return false;
        }
        let step = if self.steps.is_empty() { 'E' } else { self.steps.remove(0) };
        let press = |vk: u32, name: &str| Some((vk, name.to_string()));
        let key = match step {
            'E' => press(0x1B, "Esc"),
            's' => press(0x20, "Space"),
            'd' => press(0x28 | EXTENDED, "Down"),
            'u' => press(0x26 | EXTENDED, "Up"),
            'l' => press(0x25 | EXTENDED, "Left"),
            'r' => press(0x27 | EXTENDED, "Right"),
            'e' => press(0x0D, "Enter"),
            'f' => press(0x46, "F"),
            'm' => press(0x4D, "M"),
            't' => press(0x09, "Tab"),
            'A' => press(0xA4, "Alt"),
            'T' => press(0x79, "F10"),
            _ => None,
        };
        if let Some((vk, name)) = key {
            self.lines.push(format!("-- {name}"));
            self.press(vk);
            return true;
        }
        let line = match step {
            'F' => {
                self.key(0xA4);
                self.press(0x46);
                self.key(0xA4 | UP);
                "Alt+F".to_string()
            }
            'c' => {
                self.click(300, 300);
                "click in A's client area".to_string()
            }
            'o' => {
                self.click(700, 300);
                "click in B".to_string()
            }
            'g' => format!("SetForegroundWindow B {}", api(ctx, self, "SetForegroundWindow", &[B])),
            'R' => format!("ReleaseCapture {}", api(ctx, self, "ReleaseCapture", &[])),
            'C' => format!("SetCapture A was {}", if api(ctx, self, "SetCapture", &[A]) == 0 { "none" } else { "other" }),
            'x' => {
                api(ctx, self, "PostMessageA", &[A, WM_CANCELMODE, 0, 0]);
                "WM_CANCELMODE posted".to_string()
            }
            'n' => format!("EndMenu {}", api(ctx, self, "EndMenu", &[])),
            // (Not the probe's: as the desktop tells it of another
            // program's window in front.)
            'p' => {
                crate::win32::foreground::set_by_user(0, 0);
                ctx.shared.borrow_mut().gui.pending_deactivate = true;
                "another program".to_string()
            }
            _ => panic!("no step {step}"),
        };
        self.lines.push(format!("-- {line}"));
        // (These give the loop nothing to take, so it would not wait again:
        // the next step now.)
        // After the activation the loop is to end by itself: a posted
        // message makes one that goes on wait again, for an Esc.
        if step == 'g' && self.in_loop {
            api(ctx, self, "PostMessageA", &[A, 0x8000, 0, 0]);
        }
        if matches!(step, 'R' | 'C') && self.in_loop {
            return self.step();
        }
        true
    }

    /// The probe's message loop until nothing waits, then its next step,
    /// until none is left.
    fn run(&mut self) {
        let ctx = self.ctx;
        for _ in 0..200 {
            if let Some(m) = fetch_message(ctx, self, 0, 0, 0, true, false) {
                write_message(ctx, self, MSG, m);
                api(ctx, self, "TranslateMessage", &[MSG]);
                api(ctx, self, "DispatchMessageA", &[MSG]);
            } else if !self.step() {
                return;
            }
        }
        panic!("it never ended: {:?}", self.lines);
    }

    fn text(&mut self, text: &str) -> u32 {
        self.memory.write_bytes(TEXT, &[text.as_bytes(), &[0]].concat()).unwrap();
        TEXT
    }
}

/// The probe's window A of a kind, in front with the focus, and B beside
/// it.
fn windows(kind: &str) -> ApiContext {
    let ctx = ApiContext::default();
    let style = match kind {
        "nosys" => 0x90C0_0000,
        "popup" => 0x9000_0000,
        "popsys" => 0x9008_0000,
        _ => 0x10CF_0000,
    };
    let mut shared = ctx.shared.borrow_mut();
    shared.pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    shared.gui.classes.push(crate::win32::GuestClass { name: "Main".into(), wndproc: PROGRAM_PROC, ..Default::default() });
    for (hwnd, x, width, style) in [(A, 100, 400, style), (B, 600, 300, 0x10CF_0000)] {
        shared.gui.windows.push(GuestWindow { hwnd, class: "Main".into(), wndproc: PROGRAM_PROC, style, visible: true, x, y: 100, width, height: 300, ..Default::default() });
    }
    shared.gui.active_hwnd = A;
    shared.gui.focus_hwnd = A;
    let pid = shared.pid;
    drop(shared);
    crate::win32::foreground::set_by_user(pid, A);
    ctx
}

fn give_menu(probe: &mut Probe, kind: &str) {
    let ctx = probe.ctx;
    let bar = match kind {
        "empty" => api(ctx, probe, "CreateMenu", &[]),
        "bar" => {
            let bar = api(ctx, probe, "CreateMenu", &[]);
            for (title, id, item) in [("Fi&le", 101, "&Open"), ("&Edit", 102, "&Copy")] {
                let popup = api(ctx, probe, "CreatePopupMenu", &[]);
                let text = probe.text(item);
                api(ctx, probe, "AppendMenuA", &[popup, 0, id, text]);
                let text = probe.text(title);
                api(ctx, probe, "AppendMenuA", &[bar, 0x10, popup, text]);
            }
            bar
        }
        _ => return,
    };
    ctx.shared.borrow_mut().gui.window_mut(A).unwrap().menu = bar;
}

/// One section, `KIND START STEPS ANSWER`, replayed with pointers of
/// `ptr_size` bytes.
fn replay(title: &str, ptr_size: u32, keeps_cancel: bool) -> Vec<String> {
    let _keyboard = Keyboard::new();
    let words: Vec<&str> = title.split(' ').collect();
    let ctx = windows(words[0]);
    let answer = u32::from_str_radix(words[3], 16).unwrap();
    let mut probe = Probe::new(&ctx, ptr_size, words[2]);
    probe.menuchar = (answer != u32::MAX).then_some(answer);
    probe.keeps_cancel = keeps_cancel;
    give_menu(&mut probe, words[0]);
    match words[1] {
        "A" => probe.press(0xA4),
        "T" => probe.press(0x79),
        start => {
            probe.key(0xA4);
            probe.press(if start == "F" { 0x46 } else { 0x20 });
            probe.key(0xA4 | UP);
        }
    }
    probe.run();
    assert!(!probe.in_loop, "{title}");
    let gui = &ctx.shared.borrow().gui;
    assert_eq!((gui.capture, gui.menu_loop.is_some()), (0, false), "{title}: nothing left of the loop");
    core::mem::take(&mut probe.lines)
}

/// A line as compared: a button's without its point (the frame's sizes are
/// the theme's). Restore, disabled in a window not maximized, is told as
/// that (0x2083) by OTW and by Windows to a program that does not ask for
/// its window menu meanwhile (ncmouse1600-r1664-windows.txt); this probe's
/// own GetSystemMenu in WM_INITMENU or WM_MENUSELECT got it a menu with
/// Restore enabled.
fn compared(line: &str) -> String {
    if line.starts_with("A: WM_LBUTTON") {
        return line.rsplit_once(' ').unwrap().0.to_string();
    }
    line.replace(" 2083f120 ", " 2080f120 ")
}

fn sections() -> Vec<(&'static str, Vec<&'static str>)> {
    let mut found: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in ORACLE.lines().filter(|l| !l.starts_with("# ")).take_while(|l| *l != "#### keys") {
        if let Some(title) = line.strip_prefix("## ") {
            found.push((title, Vec::new()));
        } else if !line.starts_with("#### ") {
            found.last_mut().unwrap().1.push(line);
        }
    }
    found
}

/// Every section kept, in both pointer widths.
#[test]
fn the_menu_loop_of_a_window_runs_as_on_windows() {
    let sections = sections();
    assert_eq!(sections.len(), 46);
    let begins = |kind: &str| -> Vec<&str> {
        let title = format!("{kind} A E ffffffff");
        let (_, lines) = sections.iter().find(|s| s.0 == title).unwrap();
        lines.iter().take_while(|l| !l.starts_with("-- ")).copied().collect()
    };
    let mut wrong = Vec::new();
    for (title, lines) in &sections {
        let mut windows = if lines[0].starts_with("-- ") { begins(title.split(' ').next().unwrap()) } else { Vec::new() };
        windows.extend(lines);
        let windows: Vec<String> = windows.into_iter().map(compared).collect();
        for ptr_size in [4, 8] {
            let otw: Vec<String> = replay(title, ptr_size, false).iter().map(|l| compared(l)).collect();
            if otw != windows {
                wrong.push(format!("{title}, {ptr_size}:\n  OTW:\n    {}\n  Windows:\n    {}", otw.join("\n    "), windows.join("\n    ")));
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {}\n{}", wrong.len(), 2 * sections.len(), wrong.join("\n"));
}

/// A window that keeps WM_CANCELMODE from DefWindowProc loses the loop all
/// the same when another window takes the foreground: nothing is left
/// taking its keys.
#[test]
fn the_loop_ends_with_the_foreground_though_the_window_keeps_wm_cancelmode() {
    for ptr_size in [4, 8] {
        let lines = replay("over A g ffffffff", ptr_size, true);
        for line in ["A: WM_CANCELMODE 0000 00000000", "A: WM_MENUSELECT ffff0000 none", "A: WM_EXITMENULOOP 0000 00000000", "A: WM_ACTIVATE 0"] {
            assert_eq!(lines.iter().filter(|l| *l == line).count(), 1, "{line}: {lines:?}");
        }
        assert!(!lines.contains(&"-- Esc".to_string()), "no Esc was needed: {lines:?}");
    }
}

/// Another program's window (or the taskbar) takes the foreground: the
/// thread hears it once its message loop runs, so the menu loop ends for
/// it at once, with nothing open and with the window menu open, whether
/// the window hands WM_CANCELMODE on or not. (#2286)
#[test]
fn the_loop_gives_way_to_another_programs_window() {
    for (ptr_size, keeps_cancel, steps) in [(4, false, "p"), (8, false, "dp"), (4, true, "dp"), (8, true, "p")] {
        let _keyboard = Keyboard::new();
        let ctx = windows("over");
        let mut probe = Probe::new(&ctx, ptr_size, steps);
        probe.keeps_cancel = keeps_cancel;
        probe.press(0xA4);
        probe.run();
        assert!(!probe.in_loop, "{:?}", probe.lines);
        let gui = &ctx.shared.borrow().gui;
        assert_eq!((gui.capture, gui.pending_deactivate), (0, false), "the deactivation came after it");
        let at = |line: &str| probe.lines.iter().position(|l| l == line).unwrap_or_else(|| panic!("no {line}: {:?}", probe.lines));
        let order = ["-- another program", "A: WM_CANCELMODE 0000 00000000", "A: WM_MENUSELECT ffff0000 none", "A: WM_EXITMENULOOP 0000 00000000", "A: WM_ACTIVATE 0"].map(at);
        assert!(order.is_sorted(), "{:?}", probe.lines);
        assert!(!probe.lines.contains(&"-- Esc".to_string()), "no Esc was needed: {:?}", probe.lines);
    }
}

/// Only an open menu (or a button held in it) gives the program the
/// desktop's every click: with the window menu's place selected and
/// nothing open, one on the taskbar is the taskbar's.
#[test]
fn the_desktop_keeps_its_clicks_until_a_menu_is_open() {
    let _keyboard = Keyboard::new();
    let ctx = windows("over");
    let mut probe = Probe::new(&ctx, 4, "d");
    probe.press(0xA4);
    probe.run();
    // (Each wait of the loop, WM_ENTERIDLE: the popup open or 0.)
    assert!(probe.waits.iter().any(|w| w.0 == 0) && probe.waits.iter().any(|w| w.0 != 0), "{:x?}", probe.waits);
    assert!(probe.waits.iter().all(|&(popup, in_menu)| in_menu == (popup != 0)), "{:x?}", probe.waits);
    assert!(!ctx.shared.borrow().gui.shown.share().in_menu(), "nor once the loop is over");
}

/// At the end of each section the probe lets Alt go though it is up
/// already (`key(VK_LMENU | UP)`): bit 30, the previous state, is clear
/// (`80380001`, not `c0380001`), as on Windows (#2577).
#[test]
fn alt_let_go_when_it_is_up_already_has_no_previous_state_bit() {
    for ptr_size in [4, 8] {
        let _keyboard = Keyboard::new();
        let ctx = windows("over");
        let mut probe = Probe::new(&ctx, ptr_size, "E");
        probe.press(0xA4);
        probe.run();
        probe.lines.clear();
        probe.key(0xA4 | UP);
        probe.run();
        assert_eq!(probe.lines, ["A: WM_SYSKEYUP 0012 80380001"], "{ptr_size}");
    }
}

/// Esc in the open window menu (`Alt+Space`, or `Alt` then `Space`) tells
/// `WM_MENUSELECT` with the item flags of the window's current `sysplace`:
/// `20100000` (no `MF_HILITE`) in a window with a menu bar when
/// `GetSystemMenu` was first asked in `WM_MENUSELECT` (after `MF_HILITE`
/// went to the shared default wrapper), and `20900000` (with `MF_HILITE`)
/// in windows without one (`over`, `popsys`), with an empty bar (`empty`),
/// or when `GetSystemMenu` was asked before the loop (#2578).
#[test]
fn esc_from_the_window_menu_tells_sysplaces_hilite_state() {
    for ptr_size in [4, 8] {
        for title in ["bar S EE ffffffff", "bar A sE ffffffff"] {
            let lines = replay(title, ptr_size, false);
            assert!(lines.contains(&"A: WM_MENUSELECT 20900000 other".to_string()), "{title} ({ptr_size}): {lines:?}");
            assert!(lines.contains(&"A: WM_MENUSELECT 20100000 sysplace".to_string()), "{title} ({ptr_size}): {lines:?}");
            assert!(!lines.contains(&"A: WM_MENUSELECT 20900000 sysplace".to_string()), "{title} ({ptr_size}): {lines:?}");
        }
        for title in ["over S EE ffffffff", "over A sE ffffffff", "popsys S EE ffffffff", "popsys A sE ffffffff", "empty S EE ffffffff", "empty A sE ffffffff"] {
            let lines = replay(title, ptr_size, false);
            let esc = lines.iter().position(|l| l == "A: WM_UNINITMENUPOPUP sys 20000000").unwrap();
            assert_eq!(lines[esc + 1], "A: WM_MENUSELECT 20900000 sysplace", "{title} ({ptr_size}): {lines:?}");
        }
        let _keyboard = Keyboard::new();
        let ctx = windows("bar");
        let mut probe = Probe::new(&ctx, ptr_size, "EE");
        give_menu(&mut probe, "bar");
        api(&ctx, &mut probe, "GetSystemMenu", &[A, 0]);
        probe.key(0xA4);
        probe.press(0x20);
        probe.key(0xA4 | UP);
        probe.run();
        let esc = probe.lines.iter().position(|l| l == "A: WM_UNINITMENUPOPUP sys 20000000").unwrap();
        assert_eq!(probe.lines[esc + 1], "A: WM_MENUSELECT 20900000 sysplace", "GetSystemMenu beforehand ({ptr_size}): {:?}", probe.lines);
    }
}
