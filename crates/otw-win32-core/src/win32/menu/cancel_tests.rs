//! #2368: WM_CANCELMODE with a menu tracked, against Windows' answers to
//! `gui2366.c`'s `cancelmenu` part (testdata/gui2366-windows.txt, run
//! 51925434994): each kept case is made (the probe's action from the
//! owner's WM_ENTERIDLE where the probe did it from a timer) and the
//! owner's messages, the look right after the action and the result
//! compared. A menu the probe had to end itself after ten timer ticks
//! is one nothing cancelled here: its loop ends when no input is left.

use super::*;
use crate::win32::gui2261b_lines::c_hex;
use crate::win32::gui2366_lines::{block, cases};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMenu, MenuItem};

const OWNER: u32 = 0x10;
const OTHER: u32 = 0x20;
const CHILD: u32 = 0x30;
const TOP: u32 = 0x500;
const SUB: u32 = 0x501;
const BAR: u32 = 0x600;
const PROC: u32 = 0x7000_0000;
const MARK: u32 = 0xDEAD_BEEF;

const CANCELMODE: u32 = 0x001F;
const KEYDOWN: u32 = 0x0100;
const INITMENUPOPUP: u32 = 0x0117;
const MENUSELECT: u32 = 0x011F;
const ENTERIDLE: u32 = 0x0121;
const UNINITMENUPOPUP: u32 = 0x0125;
const ENTERMENULOOP: u32 = 0x0211;
const EXITMENULOOP: u32 = 0x0212;
const CAPTURECHANGED: u32 = 0x0215;
const MN_GETHMENU: u32 = 0x01E1;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    PostOwner,
    SendOwner,
    DefOwner,
    SendMenu,
    PostOther,
    PostChild,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum When {
    FirstIdle,
    /// Each of the first four, as the probe's.
    EveryIdle,
    /// Down and Right posted at the first idle; the action once the
    /// submenu is open.
    SubmenuOpen,
}

/// The probe's windows' procedure.
struct Probe<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    lines: Vec<String>,
    action: Action,
    when: When,
    /// The owner keeps WM_CANCELMODE from DefWindowProc.
    keeps: bool,
    idles: u32,
    actions: u32,
    idles_after: u32,
    /// The closing WM_MENUSELECT came from a loop ended from outside.
    cancelled: bool,
}

fn who(hwnd: u32) -> &'static str {
    match hwnd {
        0 => "NULL",
        OWNER => "owner",
        OTHER => "other window",
        CHILD => "child",
        _ => "another",
    }
}

fn menu_name(menu: u32) -> &'static str {
    match menu {
        0 => "NULL",
        TOP => "top",
        SUB => "sub",
        BAR => "bar",
        _ => "other",
    }
}

impl Probe<'_> {
    /// The probe's `cm_look`: the thread's menu windows, the topmost
    /// first, and the capture.
    fn look(&mut self) -> String {
        let ctx = self.ctx;
        let windows: Vec<u32> = ctx.shared.borrow().gui.windows.iter().filter(|w| w.class == "#32768").map(|w| w.hwnd).rev().collect();
        let mut line = format!("right after the action: menu windows of the thread={}", windows.len());
        for hwnd in windows {
            let menu = menu_proc(ctx, self, hwnd, MN_GETHMENU, 0, 0);
            line += &format!(" [MN_GETHMENU={} visible=1]", menu_name(menu));
        }
        let capture = ctx.shared.borrow().gui.capture;
        format!("{line} capture={}", who(capture))
    }

    fn act(&mut self) {
        let ctx = self.ctx;
        self.actions += 1;
        let menu_window = ctx.shared.borrow().gui.open_menus.last().map_or(0, |m| m.1);
        match self.action {
            Action::PostOwner => user::post(ctx, OWNER, CANCELMODE, 0, 0),
            Action::PostOther => user::post(ctx, OTHER, CANCELMODE, 0, 0),
            Action::PostChild => user::post(ctx, CHILD, CANCELMODE, 0, 0),
            Action::SendOwner => {
                send(ctx, self, OWNER, CANCELMODE, 0, 0);
            }
            Action::SendMenu => {
                send(ctx, self, menu_window, CANCELMODE, 0, 0);
            }
            Action::DefOwner => {
                user::def_window_proc(ctx, self, OWNER, CANCELMODE, 0, 0);
            }
        }
        if self.actions == 1 {
            let line = self.look();
            self.lines.push(line);
        }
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
    fn call_guest(&mut self, _func: u32, args: &[u32]) -> Option<u32> {
        let ctx = self.ctx;
        let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
        if hwnd != OWNER {
            if msg == CANCELMODE {
                self.lines.push(format!("{}: WM_CANCELMODE", who(hwnd)));
                return Some(user::def_window_proc(ctx, self, hwnd, msg, wparam, lparam));
            }
            return Some(0);
        }
        match msg {
            ENTERMENULOOP => self.lines.push(format!("owner: WM_ENTERMENULOOP popup={wparam}")),
            EXITMENULOOP => self.lines.push(format!("owner: WM_EXITMENULOOP popup={wparam}")),
            INITMENUPOPUP => self.lines.push(format!("owner: WM_INITMENUPOPUP {}", menu_name(wparam))),
            UNINITMENUPOPUP => self.lines.push(format!("owner: WM_UNINITMENUPOPUP {}", menu_name(wparam))),
            MENUSELECT => {
                if wparam >> 16 == 0xFFFF {
                    self.cancelled = ctx.shared.borrow().gui.menu_loop.is_some_and(|state| state.closed);
                }
                self.lines.push(format!("owner: WM_MENUSELECT item={} flags={} {}", c_hex(wparam & 0xFFFF), c_hex(wparam >> 16), menu_name(lparam)));
            }
            CAPTURECHANGED => self.lines.push(format!("owner: WM_CAPTURECHANGED to={}", who(lparam))),
            CANCELMODE => {
                self.lines.push(format!("owner: WM_CANCELMODE{}", if self.keeps { " (not given to DefWindowProc)" } else { "" }));
                if !self.keeps {
                    return Some(user::def_window_proc(ctx, self, hwnd, msg, wparam, lparam));
                }
            }
            ENTERIDLE => {
                self.idles += 1;
                if self.actions > 0 {
                    self.idles_after += 1;
                }
                let submenu_open = ctx.shared.borrow().gui.open_menus.len() == 2;
                match self.when {
                    When::FirstIdle if self.idles == 1 => self.act(),
                    When::EveryIdle if self.idles < 5 => self.act(),
                    When::SubmenuOpen if self.idles == 1 => {
                        user::post(ctx, OWNER, KEYDOWN, 0x28, 0);
                        user::post(ctx, OWNER, KEYDOWN, 0x27, 0);
                    }
                    When::SubmenuOpen if submenu_open && self.actions == 0 => self.act(),
                    _ => {}
                }
            }
            _ => {}
        }
        Some(0)
    }
}

fn text(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// The probe's windows and menus: the owner (framed, with the menu bar
/// "&File" over the popup, for `bar`), another window of the thread and
/// the owner's child; the popup `top` ("sub" with the submenu, "second")
/// or, under the bar, ("Open").
fn made(bar: bool) -> ApiContext {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        let item = |id: u32, label: &str| MenuItem { id, text: text(label), ..Default::default() };
        let sub = |label: &str, submenu: u32| MenuItem { flags: MF_POPUP, text: text(label), submenu, ..Default::default() };
        if bar {
            shared.gui.menus.insert(BAR, GuestMenu { items: vec![sub("&File", TOP)], popup: false });
            shared.gui.menus.insert(TOP, GuestMenu { items: vec![item(0x88, "Open")], popup: true });
            shared.gui.windows.push(GuestWindow { hwnd: OWNER, class: "gui2366_cm".into(), x: 120, y: 120, width: 300, height: 200, style: 0x00CF_0000, menu: BAR, wndproc: PROC, visible: true, ..Default::default() });
        } else {
            shared.gui.menus.insert(TOP, GuestMenu { items: vec![sub("sub", SUB), item(0x77, "second")], popup: true });
            shared.gui.menus.insert(SUB, GuestMenu { items: vec![item(0x4567, "leaf")], popup: true });
            shared.gui.windows.push(GuestWindow { hwnd: OWNER, class: "gui2366_cm".into(), width: 200, height: 100, style: WS_POPUP, wndproc: PROC, visible: true, ..Default::default() });
        }
        shared.gui.windows.push(GuestWindow { hwnd: OTHER, class: "gui2366_cm".into(), width: 200, height: 100, style: WS_POPUP, wndproc: PROC, visible: true, ..Default::default() });
        shared.gui.windows.push(GuestWindow { hwnd: CHILD, class: "gui2366_cm".into(), parent: OWNER, width: 200, height: 100, style: 0x4000_0000, wndproc: PROC, visible: true, ..Default::default() });
    }
    ctx
}

/// A kept case made: the lines the probe's windows logged, and the
/// result line's parts.
fn replay(case: &str) {
    let action = if case.contains("DefWindowProc(") {
        Action::DefOwner
    } else if case.contains("menu's window") {
        Action::SendMenu
    } else if case.contains("another window") {
        Action::PostOther
    } else if case.contains("owner's child") {
        Action::PostChild
    } else if case.contains("sent to the owner") {
        Action::SendOwner
    } else {
        Action::PostOwner
    };
    let when = if case.contains("every WM_ENTERIDLE") {
        When::EveryIdle
    } else if case.contains("the submenu open") {
        When::SubmenuOpen
    } else {
        When::FirstIdle
    };
    let flags = if case.contains("no TPM_RETURNCMD") {
        0
    } else if case.contains("TPM_NONOTIFY") {
        0x180
    } else {
        0x100
    };
    let bar = case.starts_with("a menu bar's popup");
    let ctx = made(bar);
    let mut probe = Probe { ctx: &ctx, memory: Sparse::new(4), lines: Vec::new(), action, when, keeps: case.contains("which keeps it"), idles: 0, actions: 0, idles_after: 0, cancelled: false };
    ctx.shared.borrow_mut().last_error = MARK;
    let (kept, result) = block("cancelmenu", case);
    let kept: Vec<&str> = kept.into_iter().filter(|line| *line != "still tracked 10 ticks later: EndMenu").collect();
    let ended_by_probe = u32::from(result.contains("ended by the probe=1"));
    if bar {
        key_menu(&ctx, &mut probe, OWNER, u32::from(b'f'));
    } else {
        let answer = track_popup(&ctx, &mut probe, TOP, flags, 100, 100, OWNER);
        let error = ctx.shared.borrow().last_error;
        let start = format!("TrackPopupMenu={answer} err={} ended by the probe={ended_by_probe} ", c_hex(error));
        assert!(result.starts_with(&start), "{case}: {start} / {result}");
        let idles = match probe.idles_after {
            0 => "none",
            1 => "one",
            _ => "more",
        };
        let end = format!(" actions={} idles after the first action={idles}", probe.actions);
        assert!(result.ends_with(&end), "{case}: {end} / {result}");
    }
    assert_eq!(probe.lines, kept, "{case}");
    assert_eq!(u32::from(!probe.cancelled), ended_by_probe, "{case}: cancelled");
    let shared = ctx.shared.borrow();
    assert!(!shared.gui.windows.iter().any(|w| w.class == "#32768") && shared.gui.capture == 0 && shared.gui.menu_loop.is_none() && !shared.gui.menu_tracking, "{case}: afterwards");
}

/// user32's menu test posts WM_CANCELMODE to its window from each
/// WM_ENTERIDLE until the menu is gone, and never left its menu on OTW.
#[test]
fn wm_cancelmode_given_to_defwindowproc_by_the_owner_ends_its_menu() {
    let mut seen = 0;
    for case in cases("cancelmenu") {
        replay(case);
        seen += 1;
    }
    assert_eq!(seen, 15);
}

/// A loop no window owns any more, or another window's: nothing.
#[test]
fn wm_cancelmode_ends_only_the_menu_its_window_owns() {
    let ctx = made(false);
    let mut memory = Sparse::new(4);
    end_for_cancel(&ctx, &mut memory, OWNER);
    ctx.shared.borrow_mut().gui.menu_loop = Some(crate::win32::MenuLoop { owner: OWNER, notify: true, ..Default::default() });
    end_for_cancel(&ctx, &mut memory, CHILD);
    end_for_cancel(&ctx, &mut memory, OTHER);
    assert!(ctx.shared.borrow().gui.menu_loop.is_some_and(|state| !state.closed));
    end_for_cancel(&ctx, &mut memory, OWNER);
    assert!(ctx.shared.borrow().gui.menu_loop.is_some_and(|state| state.closed));
}
