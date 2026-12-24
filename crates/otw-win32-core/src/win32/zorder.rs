//! The desktop's Z order (#1846): one order of every top-level window of
//! every process, as Windows keeps it for the desktop window's children.
//!
//! Each process keeps its own windows' order (`GuiState::windows`, bottom
//! to top) and tells the kernel what it is after a call that can change it
//! ([`publish`]). The kernel keeps the order of the programs, back to
//! front ([`Stack::raise`]: the one given the foreground, or whose window
//! was brought to the top, comes to the front); the desktop stacks the
//! programs it draws in that order (and draws the topmost band above the
//! rest, [`band`]). So the desktop-wide order ([`Stack::order`]) is the
//! one the screen shows:
//!
//! * the topmost windows (WS_EX_TOPMOST) of every program, the front
//!   program's first,
//! * then the other windows, the front program's first, each program's
//!   in its own order,
//! * then the minimized ones, the last minimized at the bottom (Windows
//!   puts a window it minimizes at the bottom of the Z order).
//!
//! A program's windows that are not topmost are together in it: OTW draws
//! a program's windows as a whole. What it answers: the next window when
//! the active one is minimized (`foreground::next_on_minimize`), EnumWindows,
//! GetWindow(GW_HWNDFIRST, GW_HWNDLAST, GW_HWNDNEXT, GW_HWNDPREV),
//! GetTopWindow(NULL) and WindowFromPoint over other processes' windows,
//! and the window the shell's folder window hands the keyboard to.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::win32::kobj::{self, Kernel};
use crate::win32::GuestWindow;

/// A top-level window as the desktop's order has it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub hwnd: u32,
    /// The window that owns it (0: none).
    pub owner: u32,
    pub visible: bool,
    pub minimized: bool,
    pub topmost: bool,
    /// It can be activated in place of another window (on show, enabled,
    /// not WS_EX_NOACTIVATE nor a menu: `user::can_take_activation`).
    pub activatable: bool,
    /// It was active once (`user::was_activated`).
    pub activated: bool,
    /// Where it is on the screen: x, y, width, height.
    pub rect: (i32, i32, i32, i32),
}

impl Entry {
    fn contains(&self, x: i32, y: i32) -> bool {
        let (left, top, width, height) = self.rect;
        x >= left && y >= top && x < left + width && y < top + height
    }
}

/// The kernel's part: the programs' order and each one's windows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stack {
    /// The processes, back to front.
    programs: Vec<u32>,
    /// Each process's top-level windows, bottom to top.
    windows: HashMap<u32, Vec<Entry>>,
    /// When each minimized window was minimized (a count).
    minimized: HashMap<u32, u64>,
    next_minimized: u64,
    /// Counts the changes of the programs' order (the desktop follows it).
    pub changes: u64,
}

impl Stack {
    /// Process `pid` comes to the front.
    pub fn raise(&mut self, pid: u32) {
        if pid == 0 || self.programs.last() == Some(&pid) {
            return;
        }
        self.programs.retain(|&p| p != pid);
        self.programs.push(pid);
        self.changes += 1;
    }

    /// Process `pid`'s top-level windows now, bottom to top. A process
    /// not stacked yet comes in at the front, as a new window does on
    /// Windows.
    pub fn publish(&mut self, pid: u32, windows: Vec<Entry>) {
        if !self.programs.contains(&pid) {
            self.programs.push(pid);
            self.changes += 1;
        }
        let before = self.windows.get(&pid);
        for entry in &windows {
            let was = before.and_then(|list| list.iter().find(|e| e.hwnd == entry.hwnd)).is_some_and(|e| e.minimized);
            if entry.minimized && !was {
                self.next_minimized += 1;
                self.minimized.insert(entry.hwnd, self.next_minimized);
            } else if !entry.minimized {
                self.minimized.remove(&entry.hwnd);
            }
        }
        if let Some(gone) = before.map(|list| list.iter().filter(|e| !windows.iter().any(|w| w.hwnd == e.hwnd)).map(|e| e.hwnd).collect::<Vec<u32>>()) {
            for hwnd in gone {
                self.minimized.remove(&hwnd);
            }
        }
        self.windows.insert(pid, windows);
    }

    /// Process `pid` ended.
    pub fn forget(&mut self, pid: u32) {
        if let Some(list) = self.windows.remove(&pid) {
            for entry in list {
                self.minimized.remove(&entry.hwnd);
            }
        }
        let before = self.programs.len();
        self.programs.retain(|&p| p != pid);
        if self.programs.len() != before {
            self.changes += 1;
        }
    }

    /// The processes, back to front.
    pub fn programs(&self) -> &[u32] {
        &self.programs
    }

    /// Whether process `pid` told its windows.
    pub fn knows(&self, pid: u32) -> bool {
        self.windows.contains_key(&pid)
    }

    /// Where process `pid` is among the programs, back to front (0: not
    /// stacked, under them all).
    pub fn program_rank(&self, pid: u32) -> usize {
        self.programs.iter().position(|&p| p == pid).map_or(0, |at| at + 1)
    }

    /// Every top-level window there is with its process, the top first
    /// (see the module's order).
    pub fn order(&self) -> Vec<(u32, Entry)> {
        let (mut topmost, mut normal, mut minimized) = (Vec::new(), Vec::new(), Vec::new());
        for &pid in self.programs.iter().rev() {
            for &entry in self.windows.get(&pid).into_iter().flatten().rev() {
                if entry.minimized {
                    minimized.push((pid, entry));
                } else if entry.topmost {
                    topmost.push((pid, entry));
                } else {
                    normal.push((pid, entry));
                }
            }
        }
        minimized.sort_by_key(|(_, e)| self.minimized.get(&e.hwnd).copied().unwrap_or(0));
        topmost.extend(normal);
        topmost.extend(minimized);
        topmost
    }
}

impl Kernel {
    /// The desktop's Z order, the top first, of the processes that run.
    pub fn desktop_order(&self) -> Vec<(u32, Entry)> {
        self.stack.order().into_iter().filter(|&(pid, _)| self.running(pid)).collect()
    }
}

/// Whether window `w` is a top-level window the desktop's order has: not a
/// child, not message-only.
pub fn stacked(w: &GuestWindow) -> bool {
    (w.parent == 0 || w.style & crate::win32::user::WS_CHILD == 0) && w.owner != crate::win32::user::HWND_MESSAGE
}

/// The band a window is drawn in: 1 topmost (above every program's other
/// windows), 0 the rest.
pub fn band(w: &GuestWindow) -> u8 {
    u8::from(w.ex_style & crate::win32::user::WS_EX_TOPMOST != 0)
}

/// This process's top-level windows as the desktop's order has them,
/// bottom to top.
pub fn entries(gui: &crate::win32::GuiState) -> Vec<Entry> {
    gui.windows
        .iter()
        .filter(|w| stacked(w))
        .map(|w| Entry {
            hwnd: w.hwnd,
            owner: w.owner,
            visible: w.visible,
            minimized: w.minimized,
            topmost: band(w) == 1,
            activatable: crate::win32::user::can_take_activation(w, 0),
            activated: crate::win32::user::was_activated(w),
            rect: (w.x, w.y, w.width, w.height),
        })
        .collect()
}

/// Tell the kernel this process's windows' order when it changed.
pub fn publish(ctx: &crate::win32::ApiContext) {
    let (pid, list) = {
        let shared = ctx.shared.borrow();
        let list = entries(&shared.gui);
        // (A process that never had a window takes no place among the
        // programs.)
        if list == shared.gui.stacked {
            return;
        }
        (shared.pid, list)
    };
    kobj::with(|k| k.stack.publish(pid, list.clone()));
    ctx.shared.borrow_mut().gui.stacked = list;
}

/// The desktop's Z order now, the top first, this process's windows as
/// they are.
pub fn order(ctx: &crate::win32::ApiContext) -> Vec<(u32, Entry)> {
    publish(ctx);
    kobj::with(|k| k.desktop_order())
}

/// Process `pid` comes to the front (the desktop stacks it so).
pub fn raise(pid: u32) {
    kobj::with(|k| k.stack.raise(pid));
}

/// The window on top of the desktop's order that can be activated (on
/// show, enabled, not minimized), with its process: what the shell's
/// folder window hands the keyboard to when it is minimized over the
/// programs' windows (#1846).
pub fn top_window() -> Option<(u32, u32)> {
    kobj::with(|k| k.desktop_order()).into_iter().find(|(_, e)| e.activatable && !e.minimized).map(|(pid, e)| (pid, e.hwnd))
}

/// The top window in the desktop's order of another process than `me` that
/// can be activated and was active once: what `me`'s window destroyed or
/// hidden hands on to when nothing it remembers is left (destroyed or
/// hidden, Windows passes over windows never active: measured,
/// notes/sendmsg-1812.md).
pub fn top_activated_but(me: u32) -> Option<(u32, u32)> {
    kobj::with(|k| k.desktop_order()).into_iter().find(|&(pid, e)| pid != me && e.activatable && e.activated && !e.minimized).map(|(pid, e)| (pid, e.hwnd))
}

/// Which window of another process than `me` gets the activation when
/// `me`'s active window `hwnd` is minimized and `me` has none left to
/// take it: the next in the desktop's order that can be activated,
/// windows never activated too (measured, notes/sendmsg-1812.md:
/// other-minimize). Other programs' topmost windows are above it, not
/// next, unless it was topmost itself.
pub fn next_below(me: u32, hwnd: u32) -> Option<(u32, u32)> {
    let order = kobj::with(|k| k.desktop_order());
    let topmost = order.iter().any(|(pid, e)| *pid == me && e.hwnd == hwnd && e.topmost);
    order.into_iter().find(|&(pid, e)| pid != me && e.activatable && !e.minimized && (topmost || !e.topmost)).map(|(pid, e)| (pid, e.hwnd))
}

/// Of the windows the desktop has at a point (`hits`: each program's,
/// back to front, with whether it is topmost), the one on top: a topmost
/// window over any other, else the front program's (`None`: no hits).
pub fn on_top(hits: &[bool]) -> Option<usize> {
    let best = hits.iter().copied().max()?;
    hits.iter().rposition(|&topmost| topmost == best)
}

/// The windows the desktop draws (each one's band, back to front by
/// program) put in the desktop's order: the topmost band over the rest,
/// otherwise as they were.
pub fn draw_order<T>(windows: &mut [T], band: impl Fn(&T) -> u8) {
    windows.sort_by_key(|w| band(w));
}

/// `WindowFromPoint`'s answer when another process's window is over this
/// one's at (x, y): that top-level window (0: this process's, or none,
/// is on top there).
pub fn other_at(ctx: &crate::win32::ApiContext, x: i32, y: i32) -> u32 {
    let me = ctx.shared.borrow().pid;
    order(ctx).into_iter().find(|(_, e)| e.visible && !e.minimized && e.contains(x, y)).filter(|&(pid, _)| pid != me).map_or(0, |(_, e)| e.hwnd)
}

/// The top-level windows of the desktop for EnumWindows, the top first:
/// every process's (this one's not message-only; hidden ones too).
pub fn enum_windows(ctx: &crate::win32::ApiContext) -> Vec<u32> {
    order(ctx).into_iter().map(|(_, e)| e.hwnd).collect()
}

/// GetWindow's siblings of top-level window `hwnd` (of this process or
/// another), bottom to top; `None` when the desktop's order does not have
/// it.
pub fn siblings(ctx: &crate::win32::ApiContext, hwnd: u32) -> Option<(Vec<u32>, Entry)> {
    let order = order(ctx);
    let entry = order.iter().find(|(_, e)| e.hwnd == hwnd).map(|&(_, e)| e)?;
    Some((order.into_iter().rev().map(|(_, e)| e.hwnd).collect(), entry))
}

#[cfg(test)]
#[path = "zorder_tests.rs"]
mod tests;
