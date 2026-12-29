//! What `BM_CLICK` and a press do when something comes between (#2723),
//! replaying `scripts/windows-oracle/bmclick2723.c` (runs 52583978931 and
//! 52584541738, Server 2025 and 2022, x64 and x86).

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

const ORACLE: &str = include_str!("testdata/bmclick2723-windows.txt");
/// The messages of a button that are compared: not the ones OTW's button
/// leaves out (it does not tell itself WM_CAPTURECHANGED at the release).
const COMPARED: [&str; 10] = ["GETCHECK", "SETFOCUS", "KILLFOCUS", "LBUTTONDOWN", "LBUTTONUP", "KEYDOWN", "KEYUP", "CLICK", "SETCHECK", "SETSTATE"];

const TOP: u32 = 0x20;
const OTHER_TOP: u32 = 0x21;
const SUB_PROC: u32 = 0x40_9100;
const FIRST: u32 = 0x100;
const EDIT: u32 = FIRST + 1;
const PUSH: u32 = FIRST + 3;
const CHECK: u32 = FIRST + 4;
const GROUP: u32 = FIRST + 5;
const SPLIT: u32 = FIRST + 6;
const AUTO1: u32 = FIRST + 101;
const PLAIN: u32 = FIRST + 102;
const AUTO2: u32 = FIRST + 103;
const BOXED: u32 = FIRST + 104;

const BM_GETCHECK: u32 = 0xF0;
const BM_SETCHECK: u32 = 0xF1;
const BM_GETSTATE: u32 = 0xF2;
const BM_SETSTATE: u32 = 0xF3;
const BM_CLICK: u32 = 0xF5;
const EN_KILLFOCUS: u32 = 0x200;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Act {
    Nothing,
    Release,
    Capture,
    Disable,
    Focus,
    Again,
    Other,
}

struct Probe {
    ctx: ApiContext,
    memory: Sparse,
    lines: Vec<String>,
    quiet: bool,
    x64: bool,
    target: u32,
    eat: u32,
    on_kill: Act,
    on_down: Act,
    on_click: Act,
}

fn id_of(hwnd: u32) -> i32 {
    match hwnd {
        0 => 0,
        TOP => 100,
        h if h > FIRST => (h - FIRST + 100) as i32,
        _ => -1,
    }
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
                if msg == WM_COMMAND && !self.quiet {
                    let (id, code) = (wparam as u32 & 0xFFFF, wparam as u32 >> 16);
                    self.lines.push(format!("tell {} {code}", id_of(id)));
                    if id == EDIT && code == EN_KILLFOCUS {
                        let act = core::mem::replace(&mut self.on_kill, Act::Nothing);
                        self.act(act);
                    }
                    if id == self.target && code == BN_CLICKED {
                        let act = core::mem::replace(&mut self.on_click, Act::Nothing);
                        self.act(act);
                    }
                    return Some(0);
                }
                if msg == 0x4E {
                    self.lines.push(format!("notify {} dropdown", id_of(wparam as u32)));
                    return Some(0);
                }
                Some(u64::from(def_window_proc(&self.ctx.clone(), self, hwnd, msg, wparam as u32, lparam as u32)))
            }
            SUB_PROC => {
                let (name, wparam_told) = match msg {
                    WM_SETFOCUS => ("SETFOCUS", 0),
                    WM_KILLFOCUS => ("KILLFOCUS", 0),
                    WM_LBUTTONDOWN => ("LBUTTONDOWN", wparam),
                    WM_LBUTTONUP => ("LBUTTONUP", wparam),
                    WM_KEYDOWN => ("KEYDOWN", wparam),
                    WM_KEYUP => ("KEYUP", wparam),
                    BM_CLICK => ("CLICK", wparam),
                    BM_GETCHECK => ("GETCHECK", wparam),
                    BM_SETCHECK => ("SETCHECK", wparam),
                    BM_SETSTATE => ("SETSTATE", wparam),
                    _ => ("", 0),
                };
                if !name.is_empty() && !self.quiet {
                    self.lines.push(format!("get {} {name} {wparam_told}", id_of(hwnd)));
                    if msg == self.eat {
                        return Some(0);
                    }
                    if msg == WM_LBUTTONDOWN {
                        let act = core::mem::replace(&mut self.on_down, Act::Nothing);
                        self.act(act);
                    }
                }
                Some(self.user32("CallWindowProcA", &[u64::from(BUTTON_PROC), u64::from(hwnd), u64::from(msg), wparam, lparam]))
            }
            other => panic!("unexpected proc {other:#x}"),
        }
    }
}

impl Probe {
    fn new(themed: bool, x64: bool, target: u32) -> Self {
        let ctx = with_controls();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = x64;
            shared.uxtheme.themed = themed;
            for hwnd in [OTHER_TOP, TOP] {
                shared.gui.windows.push(crate::win32::GuestWindow { hwnd, wndproc: PROGRAM_PROC, visible: true, width: 400, height: 300, ..Default::default() });
            }
        }
        add_children(
            &ctx,
            TOP,
            &[
                (EDIT, "Edit", WS_TABSTOP, "", EDIT, true),
                (PUSH, "Button", WS_GROUP, "text", PUSH, true),
                (CHECK, "Button", 3, "text", CHECK, true),
                (GROUP, "Button", 7, "text", GROUP, true),
                (SPLIT, "Button", 0xC, "text", SPLIT, true),
                (AUTO1, "Button", 9 | WS_GROUP, "text", AUTO1, true),
                (PLAIN, "Button", 4, "text", PLAIN, true),
                (AUTO2, "Button", 9, "text", AUTO2, true),
                (BOXED, "Button", 3, "text", BOXED, true),
            ],
        );
        for hwnd in [PUSH, CHECK, GROUP, SPLIT, AUTO1, PLAIN, AUTO2, BOXED] {
            ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().wndproc = SUB_PROC;
        }
        let mut probe = Self {
            ctx,
            memory: Sparse::default(),
            lines: Vec::new(),
            quiet: true,
            x64,
            target,
            eat: 0,
            on_kill: Act::Nothing,
            on_down: Act::Nothing,
            on_click: Act::Nothing,
        };
        probe.focus(EDIT);
        probe.quiet = false;
        probe
    }

    fn user32(&mut self, name: &str, args: &[u64]) -> u64 {
        let (ctx, x64) = (self.ctx.clone(), self.x64);
        let outcome = SystemCalls::call(&ctx, self, "USER32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), x64), 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    fn send(&mut self, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
        self.user32("SendMessageA", &[hwnd, msg, wparam, lparam].map(u64::from)) as u32
    }

    fn quietly(&mut self, what: impl FnOnce(&mut Self)) {
        let was = core::mem::replace(&mut self.quiet, true);
        what(self);
        self.quiet = was;
    }

    fn focus(&mut self, hwnd: u32) {
        self.user32("SetFocus", &[u64::from(hwnd)]);
    }

    fn enable(&mut self, hwnd: u32, on: bool) {
        self.user32("EnableWindow", &[u64::from(hwnd), u64::from(on)]);
    }

    fn act(&mut self, act: Act) {
        match act {
            Act::Nothing => {}
            Act::Release => {
                self.user32("ReleaseCapture", &[]);
            }
            Act::Capture => {
                self.user32("SetCapture", &[u64::from(TOP)]);
            }
            Act::Disable => self.enable(self.target, false),
            Act::Focus => self.focus(CHECK),
            Act::Again => {
                self.send(self.target, BM_CLICK, 0, 0);
            }
            Act::Other => {
                self.send(CHECK, BM_CLICK, 0, 0);
            }
        }
    }

    /// The focus, the capture, whether the window is active, and the
    /// target's BST_PUSHED, BST_FOCUS and check.
    fn at(&mut self, name: &str) {
        self.quietly(|p| {
            let state = p.send(p.target, BM_GETSTATE, 0, 0) & 0xF;
            let check = p.send(p.target, BM_GETCHECK, 0, 0);
            let line = {
                let shared = p.ctx.shared.borrow();
                let gui = &shared.gui;
                format!("at {name} focus={} capture={} active={} state={state} check={check}", id_of(gui.focus_hwnd), id_of(gui.capture), u32::from(gui.active_hwnd == TOP))
            };
            p.lines.push(line);
        });
    }

    fn split_left(&mut self) {
        let info = crate::win32::SplitInfo { style: 4, ..Default::default() };
        self.ctx.shared.borrow_mut().gui.window_mut(SPLIT).unwrap().control.button.split = Some(info);
    }

    fn round(themed: bool, x64: bool, name: &str) -> Vec<String> {
        const AT: u32 = 0x0005_0005;
        let target = match name {
            "eat-getcheck" => CHECK,
            "group" => GROUP,
            "radio" => AUTO2,
            _ if name.starts_with("split") => SPLIT,
            _ => PUSH,
        };
        let mut p = Probe::new(themed, x64, target);
        let mut click = true;
        match name {
            "plain" | "group" | "split" => {}
            "disabled" => p.quietly(|p| p.enable(PUSH, false)),
            "hidden" => p.ctx.shared.borrow_mut().gui.window_mut(PUSH).unwrap().visible = false,
            "inactive" => {
                p.quietly(|p| {
                    p.user32("SetActiveWindow", &[u64::from(OTHER_TOP)]);
                });
                p.at("before");
            }
            "window-disabled" => {
                // (Its focus stays, as Windows' does.)
                p.ctx.shared.borrow_mut().gui.window_mut(TOP).unwrap().disabled = true;
                p.at("before");
            }
            "held" => {
                p.user32("SetCapture", &[u64::from(TOP)]);
            }
            "pushed" => {
                p.send(PUSH, BM_SETSTATE, 1, 0);
            }
            "kill-release" => p.on_kill = Act::Release,
            "kill-capture" => p.on_kill = Act::Capture,
            "kill-disable" => p.on_kill = Act::Disable,
            "kill-focus" => p.on_kill = Act::Focus,
            "kill-again" => p.on_kill = Act::Again,
            "kill-other" => p.on_kill = Act::Other,
            "eat-down" => p.eat = WM_LBUTTONDOWN,
            "eat-setstate" => p.eat = BM_SETSTATE,
            "eat-getcheck" => p.eat = BM_GETCHECK,
            "down-again" => p.on_down = Act::Again,
            "click-again" => p.on_click = Act::Again,
            "click-other" => p.on_click = Act::Other,
            "radio" => p.quietly(|p| {
                for hwnd in [AUTO1, PLAIN, BOXED] {
                    p.send(hwnd, BM_SETCHECK, 1, 0);
                }
            }),
            "split-left" => p.split_left(),
            _ => click = false,
        }
        match name {
            _ if click => {
                p.send(target, BM_CLICK, 0, 0);
            }
            "split-left-mouse" => {
                p.split_left();
                p.send(SPLIT, WM_LBUTTONDOWN, 1, 0);
                p.at("down");
                p.send(SPLIT, WM_LBUTTONUP, 0, 0);
            }
            "space-up" => {
                p.focus(PUSH);
                p.send(PUSH, WM_KEYUP, 0x20, 1);
            }
            "mouse-up" => {
                p.send(PUSH, BM_SETSTATE, 1, 0);
                p.send(PUSH, WM_LBUTTONUP, 0, AT);
            }
            "mouse-release" | "mouse-leaves" | "mouse-disable" => {
                p.send(PUSH, WM_LBUTTONDOWN, 1, AT);
                match name {
                    "mouse-release" => {
                        p.at("down");
                        p.act(Act::Release);
                        p.at("released");
                    }
                    "mouse-leaves" => {
                        p.focus(EDIT);
                        p.at("left");
                    }
                    _ => {
                        p.act(Act::Disable);
                        p.at("disabled");
                    }
                }
                p.send(PUSH, WM_LBUTTONUP, 0, AT);
            }
            other => panic!("no round {other}"),
        }
        p.at("end");
        p.quiet = true;
        if name == "radio" {
            for hwnd in [AUTO1, PLAIN, AUTO2, BOXED] {
                let check = p.send(hwnd, BM_GETCHECK, 0, 0);
                p.lines.push(format!("check {} {check}", id_of(hwnd)));
            }
        }
        p.lines
    }
}

/// A line as it is compared: of a state only BST_PUSHED, BST_FOCUS and the
/// check; None for what is not.
fn compared(line: &str) -> Option<String> {
    let words: Vec<&str> = line.split_whitespace().collect();
    match words[0] {
        "get" => COMPARED.contains(&words[2]).then(|| line.trim().to_string()),
        "set" => None,
        "at" => Some(
            words
                .iter()
                .map(|w| match w.strip_prefix("state=") {
                    Some(state) => format!("state={}", state.parse::<i32>().unwrap() & 0xF),
                    None => w.to_string(),
                })
                .collect::<Vec<_>>()
                .join(" "),
        ),
        _ => Some(line.trim().to_string()),
    }
}

/// `rounds` as Windows measured them with comctl32 6 (`themed`) or
/// user32's own button, in 32-bit and 64-bit.
fn replay(themed: bool, rounds: &[&str]) {
    let text = ORACLE.split_once(if themed { "comctl32 6\n" } else { "no manifest\n" }).unwrap().1;
    let text = text.split("no manifest\n").next().unwrap();
    for round in rounds {
        let windows: Vec<String> = text.lines().skip_while(|l| l.trim() != format!("round {round}")).skip(1).take_while(|l| !l.starts_with(" round")).filter_map(compared).collect();
        assert!(!windows.is_empty(), "no round {round}");
        for x64 in [false, true] {
            let got: Vec<String> = Probe::round(themed, x64, round).iter().filter_map(|l| compared(l)).collect();
            assert_eq!(got, windows, "{round} themed {themed} x64 {x64}");
        }
    }
}

/// BM_CLICK on a button that is hidden, in an inactive window, pushed
/// already or whose subclass eats a message, and sent again from inside.
#[test]
fn bm_click_clicks_once_as_windows_measured() {
    let rounds = ["plain", "hidden", "inactive", "held", "pushed", "kill-again", "eat-down", "eat-setstate", "down-again", "click-again", "click-other", "radio", "split", "space-up", "mouse-up"];
    for themed in [false, true] {
        replay(themed, &rounds);
    }
}

/// In a disabled window (behind a modal box) the button is clicked and the
/// focus stays where it is.
#[test]
fn bm_click_in_a_disabled_window_moves_no_focus() {
    for themed in [false, true] {
        replay(themed, &["window-disabled"]);
    }
}

/// A group box is clicked and takes the focus as a push button does.
#[test]
fn bm_click_clicks_a_group_box() {
    for themed in [false, true] {
        replay(themed, &["group"]);
    }
}

/// BM_CLICK's (0, 0) on the drop-down part of a split button that has it
/// at the left: clicked, not dropped down as by a press there.
#[test]
fn bm_click_clicks_a_split_button_with_its_part_at_the_left() {
    replay(true, &["split-left", "split-left-mouse"]);
}

/// The new state of an auto check box is worked out from the button's own,
/// not from a subclass's answer to BM_GETCHECK.
#[test]
fn a_check_box_does_not_ask_itself_bm_getcheck() {
    for themed in [false, true] {
        replay(themed, &["eat-getcheck"]);
    }
}

/// A disabled button: comctl32 6's is clicked, user32's own is not.
#[test]
fn bm_click_on_a_disabled_button_as_windows_measured() {
    for themed in [false, true] {
        replay(themed, &["disabled"]);
    }
}

/// The capture gone while the focus moves, or later: the button is not
/// left pushed or holding the mouse (a message box shown by the parent
/// would get no click), and says no BN_CLICKED.
#[test]
fn a_press_that_loses_the_mouse_neither_clicks_nor_stays_pushed() {
    replay(true, &["kill-release", "kill-capture", "kill-disable", "kill-focus", "kill-other"]);
    for themed in [false, true] {
        replay(themed, &["mouse-release", "mouse-leaves", "mouse-disable"]);
    }
}
