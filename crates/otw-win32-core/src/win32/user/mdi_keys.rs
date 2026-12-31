//! The keyboard of MDI's menus (#1556): Alt+- opens the active child's
//! system menu, Alt+Space the frame's, and the arrow keys go from one to
//! the other and the frame's menu bar.
//!
//! What each part does is Windows' (Server 2022 and 2025, windows-oracle
//! run 51291064131 of scripts/windows-oracle/mdi1057.c round c, kept as
//! testdata/mdi1057c-windows.txt and replayed by `mdi_keys_tests`):
//!
//! - Alt+- in a child (or in a window in it): DefMDIChildProc's
//!   WM_SYSCHAR '-' sends the child WM_SYSCOMMAND SC_KEYMENU '-', whose
//!   menu loop is the child's own (WM_ENTERMENULOOP and WM_INITMENU to
//!   it) with its system menu open under its icon; a maximized child's is
//!   the frame's, with the bar's first item, the child's system menu,
//!   open. Alt+Space goes up from the child to the MDICLIENT and the frame
//!   as WM_SYSCHAR, and the frame's DefWindowProc opens its own system
//!   menu (DefFrameProc: in its bar's ring).
//! - WM_NEXTMENU, which the menu loop sends its owner at an end of the
//!   ring: DefMDIChildProc answers Left with the frame's system menu and
//!   Right with the frame's bar, both the frame's (1, whatever the menu
//!   it comes from); DefFrameProc, while the active child is not
//!   maximized, answers Left from its bar and Right from its system menu
//!   with the child's system menu (1), anything else 0. So the ring is
//!   the frame's system menu, the child's, the bar's items, and round;
//!   with a maximized child its system menu is the bar's first item and
//!   the ring the frame's alone.
//! - WM_MENUCHAR '-': DefFrameProc returns MNC_EXECUTE of item 0 (the
//!   child's system menu in the bar) while the active child is maximized;
//!   else it posts the active child WM_SYSCOMMAND SC_KEYMENU '-' and
//!   returns MNC_CLOSE. DefMDIChildProc posts it to the frame and returns
//!   MNC_CLOSE. Other characters: 0.
//! - A command chosen in the frame's bar from a maximized child's system
//!   menu or buttons is WM_COMMAND to the frame (posted), which
//!   DefFrameProc sends the child as WM_SYSCOMMAND; one chosen in a
//!   child's own system menu is WM_SYSCOMMAND posted to the child.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::mdi::*;
use super::*;
use crate::win32::dlls::registry::{menu, KeyStart};
use crate::win32::x64::{Layout, View, F};

const SC_KEYMENU: u32 = 0xF100;
/// WM_MENUCHAR's answers: MNC_CLOSE, MNC_EXECUTE (in the high word).
pub const MNC_CLOSE: u32 = 0x1_0000;
pub const MNC_EXECUTE: u32 = 0x2_0000;
const VK_LEFT: u32 = 0x25;
const VK_RIGHT: u32 = 0x27;
const MINUS: u32 = b'-' as u32;
const SPACE: u32 = b' ' as u32;
/// MDINEXTMENU: hmenuIn, hmenuNext, hwndNext.
const MDINEXTMENU: Layout = Layout::new(&[F::P, F::P, F::P]);

fn maximized(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.maximized)
}

fn bar_of(ctx: &ApiContext, hwnd: u32) -> u32 {
    ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.menu)
}

/// The MDI child `hwnd` is, or is in.
pub fn enclosing_child(ctx: &ApiContext, hwnd: u32) -> Option<u32> {
    let mut at = hwnd;
    for _ in 0..64 {
        if client_of_child(ctx, at).is_some() {
            return Some(at);
        }
        let shared = ctx.shared.borrow();
        let w = shared.gui.window(at)?;
        if w.style & WS_CHILD == 0 {
            return None;
        }
        at = w.parent;
    }
    None
}

/// Alt+- of `child`: its system menu, in the frame's bar while it is
/// maximized there, else its own.
pub fn key_minus(ctx: &ApiContext, memory: &mut dyn GuestMemory, child: u32) {
    let Some(client) = client_of_child(ctx, child) else { return };
    let Some((frame, _)) = frame_and_active(ctx, client) else { return };
    let in_bar = maximized(ctx, child) && merged_child(&ctx.shared.borrow(), frame) == Some(child);
    if in_bar {
        menu().key_menu_from(ctx, &mut *memory, frame, KeyStart::Item(0));
    } else {
        menu().key_menu_from(ctx, &mut *memory, child, KeyStart::System);
    }
}

/// Write WM_NEXTMENU's answer into its MDINEXTMENU, whole: the menu
/// loop's is OTW's, but a 64-bit program's may be above 4 GiB (#2028).
fn answer_next(memory: &mut dyn GuestMemory, block: u64, menu: u32, hwnd: u32) -> u32 {
    if block == 0 {
        return 0;
    }
    let menu_in = View::new_at(memory, &MDINEXTMENU, block).get32(memory, 0);
    crate::win32::x64::write_struct_at(memory, &MDINEXTMENU, block, &[menu_in, menu, hwnd]);
    1
}

/// WM_NEXTMENU's MDINEXTMENU as the 64-bit program's DefFrameProc or
/// DefMDIChildProc gave it, whole (`x64::relayed_params`, #2028).
fn next_menu_block(ctx: &ApiContext, msg: u32, wparam: u32, lparam: u32) -> u64 {
    crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1
}

/// DefMDIChildProc's part: what it answers, None for DefWindowProc's.
pub fn child_message(ctx: &ApiContext, memory: &mut dyn GuestMemory, child: u32, client: u32, msg: u32, wparam: u32, lparam: u32) -> Option<u32> {
    let frame = frame_and_active(ctx, client)?.0;
    match msg {
        WM_SYSCHAR if wparam == MINUS => {
            send(ctx, memory, child, WM_SYSCOMMAND, SC_KEYMENU, MINUS);
            Some(0)
        }
        // (Alt+Space is the frame's: up by way of the MDICLIENT.)
        WM_SYSCHAR if wparam == SPACE => {
            send(ctx, memory, client, WM_SYSCHAR, wparam, lparam);
            Some(0)
        }
        WM_SYSCOMMAND if wparam & 0xFFF0 == SC_KEYMENU && lparam == MINUS => {
            key_minus(ctx, memory, child);
            Some(0)
        }
        crate::win32::unicode::WM_MENUCHAR if wparam & 0xFFFF == MINUS => {
            post(ctx, frame, WM_SYSCOMMAND, SC_KEYMENU, MINUS);
            Some(MNC_CLOSE)
        }
        WM_NEXTMENU if wparam == VK_LEFT => {
            let menu = menu().sys_menu(ctx, frame);
            Some(answer_next(memory, next_menu_block(ctx, msg, wparam, lparam), menu, frame))
        }
        WM_NEXTMENU if wparam == VK_RIGHT => Some(answer_next(memory, next_menu_block(ctx, msg, wparam, lparam), bar_of(ctx, frame), frame)),
        _ => None,
    }
}

/// The MDICLIENT's part: Alt+Space on up to the frame.
pub fn client_message(ctx: &ApiContext, memory: &mut dyn GuestMemory, client: u32, msg: u32, wparam: u32, lparam: u32) -> Option<u32> {
    if msg != WM_SYSCHAR || wparam != SPACE {
        return None;
    }
    let frame = frame_and_active(ctx, client)?.0;
    send(ctx, memory, frame, WM_SYSCHAR, wparam, lparam);
    Some(0)
}

/// DefFrameProc's part: what it answers, None for DefWindowProc's.
pub fn frame_message(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, client: u32, msg: u32, wparam: u32, lparam: u32) -> Option<u32> {
    let active = frame_and_active(ctx, client)?.1;
    let active = (active != 0 && ctx.shared.borrow().gui.window(active).is_some()).then_some(active);
    match msg {
        WM_SYSCOMMAND if wparam & 0xFFF0 == SC_KEYMENU && lparam == SPACE => {
            menu().key_menu_from(ctx, &mut *memory, frame, KeyStart::System);
            Some(0)
        }
        crate::win32::unicode::WM_MENUCHAR if wparam & 0xFFFF == MINUS => {
            let child = active?;
            if maximized(ctx, child) {
                Some(MNC_EXECUTE)
            } else {
                post(ctx, child, WM_SYSCOMMAND, SC_KEYMENU, MINUS);
                Some(MNC_CLOSE)
            }
        }
        WM_NEXTMENU => {
            let child = active.filter(|&c| !maximized(ctx, c) && ctx.shared.borrow().gui.window(c).is_some_and(|w| w.style & WS_SYSMENU != 0))?;
            let block = next_menu_block(ctx, msg, wparam, lparam);
            if block == 0 {
                return Some(0);
            }
            let menu_in = View::new_at(memory, &MDINEXTMENU, block).get32(memory, 0);
            let from = if wparam == VK_LEFT { bar_of(ctx, frame) } else if wparam == VK_RIGHT { menu().sys_menu(ctx, frame) } else { 0 };
            if from != 0 && menu_in == from {
                let menu = menu().sys_menu(ctx, child);
                Some(answer_next(memory, block, menu, child))
            } else {
                Some(0)
            }
        }
        _ => None,
    }
}
