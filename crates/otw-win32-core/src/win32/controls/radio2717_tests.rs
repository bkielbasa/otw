//! What a radio button tells its parent when the keyboard focus reaches it,
//! replaying what Windows gave (windows-oracle radio2717.c, run
//! 52462988634, #2717): Inno Setup's licence page is accepted by Alt+A
//! because the button says it was clicked as it gets the focus.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::*;
use super::*;

const ORACLE: &str = include_str!("testdata/radio2717-windows.txt");
/// The probe's control 101 is window 0x101, and so on.
const TOP: u32 = 0x20;
const BM_GETCHECK: u32 = 0xF0;
const BM_SETCHECK: u32 = 0xF1;
const BM_GETSTATE: u32 = 0xF2;

/// The parent: each WM_COMMAND it gets, as the probe prints it.
struct Parent {
    ctx: ApiContext,
    memory: Sparse,
    told: Vec<String>,
    x64: bool,
}

/// "checks=... focus=...", as the probe prints them.
fn checks(ctx: &ApiContext) -> String {
    let shared = ctx.shared.borrow();
    let check = |hwnd: u32| shared.gui.window(hwnd).map_or(0, |w| w.control.check & 3);
    format!("checks={},{},{} focus={:x}", check(0x101), check(0x102), check(0x104), shared.gui.focus_hwnd)
}

impl GuestMemory for Parent {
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
        assert_eq!(func, PROGRAM_PROC);
        if args[1] == WM_COMMAND {
            assert_eq!(args[3], args[2] & 0xFFFF, "the control's window");
            let line = format!("tell {:x} {} {}", args[2] & 0xFFFF, args[2] >> 16, checks(&self.ctx));
            self.told.push(line);
        }
        Some(0)
    }
}

impl Parent {
    /// The probe's window for `BS_RADIOBUTTON` or `BS_AUTORADIOBUTTON`.
    fn new(themed: bool, x64: bool, kind: u32, notify: u32) -> Self {
        let ctx = with_controls();
        ctx.shared.borrow_mut().uxtheme.themed = themed;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: TOP, wndproc: PROGRAM_PROC, visible: true, width: 400, height: 300, ..Default::default() });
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
        Self { ctx, memory: Sparse::default(), told: Vec::new(), x64 }
    }

    fn send(&mut self, hwnd: u32, message: u32, wparam: u32, lparam: u32) -> u32 {
        let ctx = self.ctx.clone();
        send(&ctx, self, hwnd, message, wparam, lparam)
    }

    fn focus(&mut self, hwnd: u32) {
        let ctx = self.ctx.clone();
        set_focus(&ctx, self, hwnd);
    }

    /// A message of the focused control through IsDialogMessage.
    fn dialog(&mut self, message: u32, wparam: u32) {
        let ctx = self.ctx.clone();
        let hwnd = ctx.shared.borrow().gui.focus_hwnd;
        assert!(is_dialog_message(&ctx, self, TOP, GuestMessage { hwnd, message, wparam, lparam: 1 }));
    }

    /// One round as the probe starts it (102 checked, the focus where the
    /// round has it) and what it printed.
    fn round(&mut self, round: &str) -> Vec<String> {
        let from = match round {
            "focus-away" | "alt-a-again" | "space" => 0x101,
            "up" => 0x102,
            "tab" => 0x104,
            _ => 0x103,
        };
        self.focus(0x103);
        self.focus(from);
        for (hwnd, check) in [(0x101, 0), (0x102, 1), (0x104, 0)] {
            self.send(hwnd, BM_SETCHECK, check, 0);
        }
        self.told.clear();
        match round {
            "focus" => self.focus(0x101),
            "focus-checked" => self.focus(0x102),
            "focus-away" => self.focus(0x103),
            "focus-checkbox" => self.focus(0x104),
            "dontclick" => {
                assert_eq!(self.send(0x101, BM_SETDONTCLICK, 1, 0), 0);
                self.focus(0x101);
                assert_eq!(self.send(0x101, BM_SETDONTCLICK, 0, 0), 0);
            }
            "sent-setfocus" => {
                self.send(0x101, WM_SETFOCUS, 0, 0);
            }
            "alt-a" | "alt-a-again" => self.dialog(WM_SYSCHAR, 'a' as u32),
            "alt-c" => self.dialog(WM_SYSCHAR, 'c' as u32),
            "a" => self.dialog(WM_CHAR, 'a' as u32),
            "up" => self.dialog(WM_KEYDOWN, 0x26),
            "tab" => self.dialog(WM_KEYDOWN, 0x09),
            "space" => {
                self.dialog(WM_KEYDOWN, 0x20);
                self.dialog(WM_KEYUP, 0x20);
            }
            "sent-mouse" => {
                self.send(0x101, WM_LBUTTONDOWN, 1, 0x000A_0008);
                self.send(0x101, WM_LBUTTONUP, 0, 0x000A_0008);
            }
            other => panic!("no round {other}"),
        }
        let mut lines = std::mem::take(&mut self.told);
        assert_eq!(self.send(0x101, BM_GETCHECK, 0, 0), self.ctx.shared.borrow().gui.window(0x101).unwrap().control.check & 3);
        let state = self.send(0x101, BM_GETSTATE, 0, 0);
        lines.push(format!("end {} state={state}", checks(&self.ctx)));
        if round == "sent-setfocus" {
            self.send(0x101, WM_KILLFOCUS, 0, 0);
        }
        lines
    }
}

/// Every round kept, in a 32-bit and a 64-bit program, with comctl32 6's
/// buttons and with user32's own.
#[test]
fn a_radio_button_the_focus_reaches_says_it_was_clicked_as_on_windows() {
    // BST_HOT is where the runner's pointer lay.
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
                    while let Some(told) = lines.next_if(|l| l.starts_with("  ")) {
                        windows.push(plain(told.trim()));
                    }
                    // (Tab in a window that is no dialog: #2722.)
                    if words[1] == "tab" {
                        continue;
                    }
                    let got = Parent::new(themed, x64, kind, notify).round(words[1]);
                    assert_eq!(got, windows, "{} themed {themed} style {kind} notify {notify} x64 {x64}", words[1]);
                    rounds += 1;
                }
                other => panic!("{other}"),
            }
        }
        assert_eq!(rounds, 36);
    }
}

/// Tab goes to the button that is checked and changes nothing, forward
/// and back, though only the first of the group has WS_TABSTOP (the
/// probe's "round tab", its window here a dialog); with none checked it
/// goes to that first one, which says it was clicked.
#[test]
fn tab_goes_to_the_radio_button_that_is_checked() {
    for (x64, kind) in [(false, 4), (true, 4), (false, 9), (true, 9)] {
        let mut dialog = Parent::new(true, x64, kind, 0);
        dialog.send(0x102, BM_SETCHECK, 1, 0);
        dialog.focus(0x104);
        let ctx = dialog.ctx.clone();
        let tab = |dialog: &mut Parent, back: u32| {
            def_dlg_proc(&ctx, dialog, TOP, 0x0028, back, 0);
            ctx.shared.borrow().gui.focus_hwnd
        };
        let forward: Vec<u32> = (0..3).map(|_| tab(&mut dialog, 0)).collect();
        assert_eq!(forward, [0x102, 0x103, 0x104]);
        let back: Vec<u32> = (0..3).map(|_| tab(&mut dialog, 1)).collect();
        assert_eq!(back, [0x103, 0x102, 0x104]);
        assert!(dialog.told.is_empty(), "nothing was clicked: {:?}", dialog.told);
        dialog.send(0x102, BM_SETCHECK, 0, 0);
        assert_eq!(tab(&mut dialog, 0), 0x101);
        assert_eq!(dialog.told, ["tell 101 0 checks=0,0,0 focus=101"]);
    }
}

/// Inno Setup's page (Delphi's TRadioButton, BS_RADIOBUTTON): its form
/// gives the button of the mnemonic the focus and nothing more, and checks
/// it on BN_CLICKED. That unchecks the other, and going back to a button
/// that is checked says nothing.
#[test]
fn a_program_that_only_moves_the_focus_gets_its_radio_button_chosen() {
    let mut page = Parent::new(true, false, 4, 0);
    page.send(0x102, BM_SETCHECK, 1, 0);
    page.focus(0x102);
    assert!(page.told.is_empty(), "checked already");
    page.focus(0x101);
    assert_eq!(page.told, ["tell 101 0 checks=0,1,0 focus=101"]);
    page.told.clear();
    page.send(0x101, BM_SETCHECK, 1, 0);
    page.send(0x102, BM_SETCHECK, 0, 0);
    page.focus(0x103);
    page.focus(0x101);
    assert!(page.told.is_empty());
}
