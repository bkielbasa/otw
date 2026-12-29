//! What `BM_CLICK` and button presses send a button and its parent (#2723),
//! replaying `scripts/windows-oracle/radio2717.c` (run 52462988634,
//! Server 2025 and 2022, x64 and x86).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::*;
use super::*;
use crate::kernel::{
    pe::ImportName,
    syscall::{Args, SystemCalls},
};

const ORACLE: &str = include_str!("testdata/radio2717-2723-windows.txt");
const TOP: u32 = 0x20;
const SUB_PROC: u32 = 0x40_9100;
const BM_GETCHECK: u32 = 0xF0;
const BM_SETCHECK: u32 = 0xF1;
const BM_GETSTATE: u32 = 0xF2;
const BM_SETSTATE: u32 = 0xF3;
const BM_CLICK: u32 = 0xF5;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hook {
    Pass,
    EatDown,
    ReenterOnDown,
    ReenterOnClicked,
}

/// The probe's window and its four subclassed buttons (`101`..`104`).
struct Probe {
    ctx: ApiContext,
    memory: Sparse,
    lines: Vec<String>,
    mouse_params: Vec<(u32, u64, u64)>,
    quiet: bool,
    x64: bool,
    hook: Hook,
}

fn checks(ctx: &ApiContext) -> String {
    let shared = ctx.shared.borrow();
    let check = |hwnd: u32| shared.gui.window(hwnd).map_or(0, |w| w.control.check & 3);
    let focus = shared.gui.focus_hwnd;
    format!("checks={},{},{} focus={}", check(0x101), check(0x102), check(0x104), if focus == 0 { 0 } else { focus - 0x100 + 100 })
}

fn id_of(hwnd: u32) -> u32 {
    if hwnd == 0 { 0 } else { hwnd - 0x100 + 100 }
}

impl GuestMemory for Probe {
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
        if self.x64 { 8 } else { 4 }
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        self.call_guest_wide(func, &wide).map(|v| v as u32)
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        let (hwnd, msg, wparam, lparam) = (args[0] as u32, args[1] as u32, args[2], args[3]);
        match func {
            PROGRAM_PROC => {
                if msg == WM_COMMAND {
                    let w = wparam as u32;
                    assert_eq!(lparam as u32, w & 0xFFFF, "the control's window");
                    if !self.quiet {
                        self.lines.push(format!("tell {} {} {}", id_of(w & 0xFFFF), w >> 16, checks(&self.ctx)));
                    }
                    if self.hook == Hook::ReenterOnClicked && (w >> 16) == BN_CLICKED && (w & 0xFFFF) == 0x103 {
                        self.send(0x103, BM_CLICK, 0, 0);
                        self.send(0x104, BM_CLICK, 0, 0);
                    }
                    return Some(0);
                }
                Some(u64::from(def_window_proc(&self.ctx.clone(), self, hwnd, msg, wparam as u32, lparam as u32)))
            }
            SUB_PROC => {
                let name = match msg {
                    WM_SETFOCUS => Some("SETFOCUS"),
                    WM_KILLFOCUS => Some("KILLFOCUS"),
                    BM_CLICK => Some("CLICK"),
                    BM_SETCHECK => Some("SETCHECK"),
                    BM_SETSTATE => Some("SETSTATE"),
                    WM_LBUTTONDOWN => Some("LBUTTONDOWN"),
                    WM_LBUTTONUP => Some("LBUTTONUP"),
                    _ => None,
                };
                if matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONUP) && !self.quiet {
                    self.mouse_params.push((msg, wparam, lparam));
                }
                if let (Some(name), false) = (name, self.quiet) {
                    let id = id_of(hwnd);
                    if matches!(msg, BM_SETCHECK | BM_SETSTATE) {
                        self.lines.push(format!("get {id} {name} {}", wparam as i32));
                    } else {
                        self.lines.push(format!("get {id} {name}"));
                    }
                }
                if msg == WM_LBUTTONDOWN && self.hook == Hook::EatDown {
                    return Some(0);
                }
                if msg == WM_LBUTTONDOWN && self.hook == Hook::ReenterOnDown {
                    self.send(hwnd, BM_CLICK, 0, 0);
                }
                Some(self.user32("CallWindowProcA", &[u64::from(BUTTON_PROC), u64::from(hwnd), u64::from(msg), wparam, lparam]))
            }
            other => panic!("unexpected proc {other:#x}"),
        }
    }
}

impl Probe {
    fn new(themed: bool, x64: bool, kind: u32, notify: u32) -> Self {
        let ctx = with_controls();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = x64;
            shared.uxtheme.themed = themed;
            shared.gui.windows.push(crate::win32::GuestWindow {
                hwnd: TOP,
                wndproc: PROGRAM_PROC,
                visible: true,
                width: 400,
                height: 300,
                ..Default::default()
            });
        }
        let notify = notify * 0x4000;
        let first = WS_GROUP | WS_TABSTOP;
        add_children(
            &ctx,
            TOP,
            &[
                (0x101, "Button", kind | notify | first, "I &accept", 0x101, true),
                (0x102, "Button", kind | notify, "I &decline", 0x102, true),
                (0x103, "Button", notify | first, "&Next", 0x103, true),
                (0x104, "Button", 3 | notify | first, "&Check", 0x104, true),
            ],
        );
        for hwnd in [0x101, 0x102, 0x103, 0x104] {
            ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().wndproc = SUB_PROC;
        }
        Self { ctx, memory: Sparse::default(), lines: Vec::new(), mouse_params: Vec::new(), quiet: true, x64, hook: Hook::Pass }
    }

    fn user32(&mut self, name: &str, args: &[u64]) -> u64 {
        let (ctx, x64) = (self.ctx.clone(), self.x64);
        let outcome = SystemCalls::call(&ctx, self, "USER32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), x64), 0)
            .unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    fn send(&mut self, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
        self.user32("SendMessageW", &[u64::from(hwnd), u64::from(msg), u64::from(wparam), u64::from(lparam)]) as u32
    }

    fn focus(&mut self, hwnd: u32) {
        let ctx = self.ctx.clone();
        set_focus(&ctx, self, hwnd);
    }

    fn dialog(&mut self, message: u32, wparam: u32) {
        let ctx = self.ctx.clone();
        let hwnd = ctx.shared.borrow().gui.focus_hwnd;
        assert!(is_dialog_message(&ctx, self, TOP, GuestMessage { hwnd, message, wparam, lparam: 1 }));
    }

    fn start(&mut self, from: u32) {
        self.quiet = true;
        self.send(0x101, BM_SETDONTCLICK, 1, 0);
        self.send(0x102, BM_SETDONTCLICK, 1, 0);
        self.focus(0x103);
        self.focus(from);
        self.send(0x101, BM_SETDONTCLICK, 0, 0);
        self.send(0x102, BM_SETDONTCLICK, 0, 0);
        for (hwnd, check) in [(0x101, 0), (0x102, 1), (0x104, 0)] {
            self.send(hwnd, BM_SETCHECK, check, 0);
        }
        self.lines.clear();
        self.mouse_params.clear();
        self.quiet = false;
    }

    fn round(&mut self, round: &str) -> Vec<String> {
        let from = match round {
            "alt-a-again" | "space" => 0x101,
            "up" => 0x102,
            _ => 0x103,
        };
        self.start(from);
        match round {
            "alt-a" | "alt-a-again" => self.dialog(WM_SYSCHAR, 'a' as u32),
            "alt-c" => self.dialog(WM_SYSCHAR, 'c' as u32),
            "a" => self.dialog(WM_CHAR, 'a' as u32),
            "up" => self.dialog(WM_KEYDOWN, 0x26),
            "space" => {
                self.dialog(WM_KEYDOWN, 0x20);
                self.dialog(WM_KEYUP, 0x20);
            }
            "click" => {
                self.send(0x101, BM_CLICK, 0, 0);
            }
            "sent-mouse" => {
                self.send(0x101, WM_LBUTTONDOWN, 1, 0x000A_0008);
                self.send(0x101, WM_LBUTTONUP, 0, 0x000A_0008);
            }
            other => panic!("no round {other}"),
        }
        self.quiet = true;
        let state = self.send(0x101, BM_GETSTATE, 0, 0);
        let mut out = std::mem::take(&mut self.lines);
        out.push(format!("end {} state={state}", checks(&self.ctx)));
        out
    }
}

/// Every `alt-a`, `alt-a-again`, `alt-c`, `a`, `up`, `space`, `click` and
/// `sent-mouse` round of `radio2717.c` with the subclass's `get` lines, in
/// 32-bit and 64-bit, with comctl32 6 and user32's own button.
#[test]
fn bm_click_and_button_presses_send_the_messages_windows_measured() {
    let plain = |line: &str| match line.split_once(" state=") {
        Some((head, state)) => format!("{head} state={}", state.parse::<u32>().unwrap() & !512),
        None => line.to_string(),
    };
    for x64 in [false, true] {
        let (mut themed, mut kind, mut notify, mut rounds) = (false, 0, 0, 0);
        let mut lines = ORACLE.lines().filter(|l| !l.starts_with('#')).peekable();
        while let Some(line) = lines.next() {
            let words: Vec<&str> = line.split_whitespace().collect();
            match words[0] {
                "comctl32" => themed = true,
                "no" => themed = false,
                "style" => (kind, notify) = (words[1].parse().unwrap(), words[3].parse().unwrap()),
                "round" => {
                    let mut windows = Vec::new();
                    while let Some(step) = lines.next_if(|l| l.starts_with("  ")) {
                        windows.push(plain(step.trim()));
                    }
                    let mut probe = Probe::new(themed, x64, kind, notify);
                    let got = probe.round(words[1]);
                    assert_eq!(got, windows, "{} themed {themed} style {kind} notify {notify} x64 {x64}", words[1]);
                    assert_eq!(probe.ctx.shared.borrow().gui.capture, 0, "capture released after {}", words[1]);
                    rounds += 1;
                }
                other => panic!("{other}"),
            }
        }
        assert_eq!(rounds, 64);
    }
}

/// `BM_CLICK` sent directly to a push button or an auto check box sends
/// `WM_LBUTTONDOWN(0, 0)` and `WM_LBUTTONUP(0, 0)` and gives it the focus.
#[test]
fn bm_click_presses_a_push_button_and_a_check_box_and_gives_them_the_focus() {
    for x64 in [false, true] {
        let mut probe = Probe::new(true, x64, 9, 1);
        // Push button 103 clicked while radio button 102 has the focus.
        probe.start(0x102);
        assert_eq!(probe.send(0x103, BM_CLICK, 0, 0), 0);
        assert_eq!(
            probe.lines,
            [
                "get 103 CLICK",
                "get 103 LBUTTONDOWN",
                "get 102 KILLFOCUS",
                "tell 102 7 checks=0,1,0 focus=103",
                "get 103 SETFOCUS",
                "tell 103 6 checks=0,1,0 focus=103",
                "get 103 SETSTATE 1",
                "get 103 LBUTTONUP",
                "get 103 SETSTATE 0",
                "tell 103 0 checks=0,1,0 focus=103",
            ],
            "push button x64 {x64}"
        );
        assert_eq!(probe.mouse_params, [(WM_LBUTTONDOWN, 0, 0), (WM_LBUTTONUP, 0, 0)]);
        assert_eq!(probe.send(0x103, BM_GETSTATE, 0, 0), 8);

        // Auto check box 104 clicked twice: takes focus, checks, then unchecks.
        probe.lines.clear();
        probe.mouse_params.clear();
        assert_eq!(probe.send(0x104, BM_CLICK, 0, 0), 0);
        assert_eq!(probe.send(0x104, BM_GETCHECK, 0, 0), 1);
        assert_eq!(probe.send(0x104, BM_CLICK, 0, 0), 0);
        assert_eq!(probe.send(0x104, BM_GETCHECK, 0, 0), 0);
        assert_eq!(
            probe.lines,
            [
                "get 104 CLICK",
                "get 104 LBUTTONDOWN",
                "get 103 KILLFOCUS",
                "tell 103 7 checks=0,1,0 focus=104",
                "get 104 SETFOCUS",
                "tell 104 6 checks=0,1,0 focus=104",
                "get 104 SETSTATE 1",
                "get 104 LBUTTONUP",
                "get 104 SETSTATE 0",
                "get 104 SETCHECK 1",
                "tell 104 0 checks=0,1,1 focus=104",
                "get 104 CLICK",
                "get 104 LBUTTONDOWN",
                "get 104 SETSTATE 1",
                "get 104 LBUTTONUP",
                "get 104 SETSTATE 0",
                "get 104 SETCHECK 0",
                "tell 104 0 checks=0,1,0 focus=104",
            ],
            "auto check box x64 {x64}"
        );
        assert_eq!(probe.mouse_params, [(WM_LBUTTONDOWN, 0, 0), (WM_LBUTTONUP, 0, 0), (WM_LBUTTONDOWN, 0, 0), (WM_LBUTTONUP, 0, 0)]);
        assert_eq!(probe.send(0x104, BM_GETSTATE, 0, 0), 8);
    }
}

/// Because `BM_CLICK` acts by sending `WM_LBUTTONDOWN` and `WM_LBUTTONUP`,
/// a subclass that eats `WM_LBUTTONDOWN` stops both the focus change and
/// the click; re-entering `BM_CLICK` on the same button is ignored while
/// clicking another button from `BN_CLICKED` works; a disabled button does
/// not take the focus, and a group box is clicked too.
#[test]
fn bm_click_acts_through_its_mouse_messages_and_does_not_reenter_itself() {
    let mut probe = Probe::new(true, false, 9, 0);
    probe.start(0x103);
    probe.hook = Hook::EatDown;
    probe.send(0x101, BM_CLICK, 0, 0);
    assert_eq!(probe.lines, ["get 101 CLICK", "get 101 LBUTTONDOWN", "get 101 LBUTTONUP"]);
    assert_eq!(probe.ctx.shared.borrow().gui.focus_hwnd, 0x103);

    // Re-entrant BM_CLICK during WM_LBUTTONDOWN does not click twice.
    probe.hook = Hook::ReenterOnDown;
    probe.start(0x103);
    probe.send(0x101, BM_CLICK, 0, 0);
    let clicks: Vec<_> = probe.lines.iter().filter(|l| l.starts_with("tell 101 0")).collect();
    assert_eq!(clicks.len(), 1, "{:?}", probe.lines);

    // Re-entrant BM_CLICK during BN_CLICKED ignores self (103) and clicks another (104).
    probe.hook = Hook::ReenterOnClicked;
    probe.start(0x101);
    probe.send(0x103, BM_CLICK, 0, 0);
    let tells: Vec<_> = probe.lines.iter().filter(|l| l.starts_with("tell ")).map(String::as_str).collect();
    assert_eq!(tells, ["tell 103 0 checks=0,1,0 focus=103", "tell 104 0 checks=0,1,1 focus=104"]);

    // Disabled button keeps focus where it was; a group box takes it.
    probe.hook = Hook::Pass;
    probe.start(0x103);
    probe.ctx.shared.borrow_mut().gui.window_mut(0x101).unwrap().disabled = true;
    probe.send(0x101, BM_CLICK, 0, 0);
    assert_eq!(probe.ctx.shared.borrow().gui.focus_hwnd, 0x103);
    probe.ctx.shared.borrow_mut().gui.window_mut(0x101).unwrap().disabled = false;

    add_children(&probe.ctx, TOP, &[(0x105, "Button", 7, "Group", 0x105, true)]);
    probe.ctx.shared.borrow_mut().gui.window_mut(0x105).unwrap().wndproc = SUB_PROC;
    probe.start(0x103);
    probe.send(0x105, BM_CLICK, 0, 0);
    assert_eq!(probe.lines.last().map(String::as_str), Some("tell 105 0 checks=0,1,0 focus=105"));
    assert_eq!(probe.ctx.shared.borrow().gui.focus_hwnd, 0x105);
}
