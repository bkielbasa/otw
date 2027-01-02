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
//! * then the windows put at the bottom (SetWindowPos(HWND_BOTTOM),
//!   [`lowered`], #1858), the last put there at the bottom,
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

use crate::win32::gfx::{Rect, Region};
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
    /// It was put at the bottom (SetWindowPos(HWND_BOTTOM), [`lowered`]):
    /// under every program's other windows.
    pub lowered: bool,
    /// Where it is on the screen: x, y, width, height (physical: a
    /// DPI-stretched program's as the desktop draws it, #1860).
    pub rect: (i32, i32, i32, i32),
}

impl Entry {
    fn contains(&self, x: i32, y: i32) -> bool {
        let (left, top, width, height) = self.rect;
        x >= left && y >= top && x < left + width && y < top + height
    }
}

/// What `WindowFromPoint` needs of another process's top-level window
/// (#1859), in that process's own (logical) units: where it is hit and its
/// child windows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub hwnd: u32,
    /// Its window rectangle and client area on the screen.
    pub rect: Rect,
    pub client: Rect,
    /// Its window region (`SetWindowRgn`), relative to the window.
    pub region: Option<Region>,
    /// Where the mouse goes through it (a layered window, #337).
    pub through: crate::win32::see_through::Through,
    /// Its visible child windows, each one after its parent, siblings
    /// bottom to top.
    pub children: Vec<Node>,
    /// The scale its process is stretched by (#1771): a point of the
    /// screen is mapped to its units.
    pub stretch: Option<u32>,
}

/// A child window of a [`Hit`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub hwnd: u32,
    /// Its parent: the index of another node, or `None` for the top-level
    /// window.
    pub parent: Option<usize>,
    pub rect: Rect,
    pub client: Rect,
    pub region: Option<Region>,
    pub enabled: bool,
}

impl Hit {
    /// The window at screen point (x, y), as WindowFromPoint finds it
    /// (measured, scripts/windows-oracle/notes/zorder1858.md): not outside
    /// its window region nor where the mouse goes through it, the deepest
    /// child there that is on show and enabled (a disabled one is passed
    /// over), else the window itself. `None`: it is not hit there.
    pub fn at(&self, x: i32, y: i32) -> Option<u32> {
        let (x, y) = match self.stretch {
            Some(dpi) => crate::win32::virtualized::point_to_logical((x, y), dpi),
            None => (x, y),
        };
        let r = self.rect;
        if !r.contains(x, y) || self.region.as_ref().is_some_and(|region| !region.contains(x - r.left, y - r.top)) || self.through.at(x - r.left, y - r.top) {
            return None;
        }
        let (mut current, mut client) = (None::<usize>, self.client);
        'down: for _ in 0..32 {
            if !client.contains(x, y) {
                break;
            }
            for (index, node) in self.children.iter().enumerate().rev() {
                let inside = node.rect.contains(x, y) && node.region.as_ref().is_none_or(|region| region.contains(x - node.rect.left, y - node.rect.top));
                if node.parent == current && node.enabled && inside {
                    (current, client) = (Some(index), node.client);
                    continue 'down;
                }
            }
            break;
        }
        Some(current.map_or(self.hwnd, |index| self.children[index].hwnd))
    }
}

/// The kernel's part: the programs' order and each one's windows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stack {
    /// The processes, back to front.
    programs: Vec<u32>,
    /// Each process's top-level windows, bottom to top.
    windows: HashMap<u32, Vec<Entry>>,
    /// Each process's top-level windows on show, as WindowFromPoint hits
    /// them (#1859).
    hits: HashMap<u32, Vec<Hit>>,
    /// When each minimized window was minimized (a count).
    minimized: HashMap<u32, u64>,
    next_minimized: u64,
    /// The windows put at the bottom ([`Entry::lowered`]), the top first.
    lowered: Vec<u32>,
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
                self.lowered.retain(|&h| h != hwnd);
            }
        }
        for entry in &windows {
            let known = self.lowered.contains(&entry.hwnd);
            if entry.lowered && !known {
                self.lowered.push(entry.hwnd);
            } else if !entry.lowered && known {
                self.lowered.retain(|&h| h != entry.hwnd);
            }
        }
        self.windows.insert(pid, windows);
    }

    /// Process `pid`'s top-level windows on show as WindowFromPoint hits
    /// them (#1859).
    pub fn publish_hits(&mut self, pid: u32, hits: Vec<Hit>) {
        self.hits.insert(pid, hits);
    }

    /// How process `pid`'s top-level window `hwnd` is hit, if it told.
    pub fn hit(&self, pid: u32, hwnd: u32) -> Option<&Hit> {
        self.hits.get(&pid)?.iter().find(|h| h.hwnd == hwnd)
    }

    /// Process `pid` ended.
    pub fn forget(&mut self, pid: u32) {
        if let Some(list) = self.windows.remove(&pid) {
            for entry in list {
                self.minimized.remove(&entry.hwnd);
                self.lowered.retain(|&h| h != entry.hwnd);
            }
        }
        self.hits.remove(&pid);
        let before = self.programs.len();
        self.programs.retain(|&p| p != pid);
        if self.programs.len() != before {
            self.changes += 1;
        }
    }

    /// Process `pid` goes right under process `above` among the programs
    /// (#1858).
    pub fn place_under(&mut self, pid: u32, above: u32) {
        if pid == 0 || pid == above || !self.programs.contains(&above) {
            return;
        }
        let before = self.programs.clone();
        self.programs.retain(|&p| p != pid);
        let at = self.programs.iter().position(|&p| p == above).unwrap_or(0);
        self.programs.insert(at, pid);
        if self.programs != before {
            self.changes += 1;
        }
    }

    /// Window `hwnd` (put at the bottom) goes under every other window put
    /// there: SetWindowPos(HWND_BOTTOM) (#1858).
    pub fn to_bottom(&mut self, hwnd: u32) {
        self.lowered.retain(|&h| h != hwnd);
        self.lowered.push(hwnd);
    }

    /// Window `hwnd` (put at the bottom) goes right under `other`, put
    /// there too (#1858).
    pub fn lower_under(&mut self, hwnd: u32, other: u32) {
        self.lowered.retain(|&h| h != hwnd);
        let at = self.lowered.iter().position(|&h| h == other).map_or(self.lowered.len(), |at| at + 1);
        self.lowered.insert(at, hwnd);
    }

    /// The process whose top-level window `hwnd` is, and its entry.
    pub fn find(&self, hwnd: u32) -> Option<(u32, Entry)> {
        self.windows.iter().find_map(|(&pid, list)| list.iter().find(|e| e.hwnd == hwnd).map(|&e| (pid, e)))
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
        let (mut topmost, mut normal, mut lowered, mut minimized) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for &pid in self.programs.iter().rev() {
            for &entry in self.windows.get(&pid).into_iter().flatten().rev() {
                if entry.minimized {
                    minimized.push((pid, entry));
                } else if entry.topmost {
                    topmost.push((pid, entry));
                } else if entry.lowered {
                    lowered.push((pid, entry));
                } else {
                    normal.push((pid, entry));
                }
            }
        }
        minimized.sort_by_key(|(_, e)| self.minimized.get(&e.hwnd).copied().unwrap_or(0));
        lowered.sort_by_key(|(_, e)| self.lowered.iter().position(|&h| h == e.hwnd).unwrap_or(usize::MAX));
        topmost.extend(normal);
        topmost.extend(lowered);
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

/// The bands windows are drawn in, bottom to top: the windows put at the
/// bottom ([`lowered`]), the rest, the topmost ones (above every
/// program's other windows).
pub const BOTTOM: u8 = 0;
pub const NORMAL: u8 = 1;
pub const TOPMOST: u8 = 2;

/// The band a window is drawn in.
pub fn band(w: &GuestWindow) -> u8 {
    if w.ex_style & crate::win32::user::WS_EX_TOPMOST != 0 {
        TOPMOST
    } else if lowered(w) {
        BOTTOM
    } else {
        NORMAL
    }
}

/// The property a top-level window has while it is at the bottom of the
/// desktop's Z order (#1858).
pub const LOWERED_PROP: &str = "otw_lowered";

/// Whether top-level window `w` was put at the bottom of the desktop's Z
/// order, under every program's other windows (SetWindowPos(HWND_BOTTOM),
/// or under such a window), and not brought up since (measured,
/// scripts/windows-oracle/notes/zorder1858.md: it stays there while
/// another window of its program is activated).
pub fn lowered(w: &GuestWindow) -> bool {
    w.props.iter().any(|(name, _)| name == LOWERED_PROP)
}

/// Window `w` is put at the bottom, or (`false`) brought up again.
pub fn set_lowered(w: &mut GuestWindow, lowered: bool) {
    w.props.retain(|(name, _)| name != LOWERED_PROP);
    if lowered {
        w.props.push((LOWERED_PROP.into(), 1));
    }
}

/// This process's top-level windows as the desktop's order has them,
/// bottom to top; their rectangles as the desktop draws them (a
/// DPI-stretched program's physical, #1860).
pub fn entries(gui: &crate::win32::GuiState) -> Vec<Entry> {
    let stretch = crate::win32::virtualized::stretch(gui);
    gui.windows
        .iter()
        .filter(|w| stacked(w))
        .map(|w| Entry {
            hwnd: w.hwnd,
            owner: w.owner,
            visible: w.visible,
            minimized: w.minimized,
            topmost: band(w) == TOPMOST,
            activatable: crate::win32::user::can_take_activation(w, 0),
            activated: crate::win32::user::was_activated(w),
            lowered: band(w) == BOTTOM,
            rect: match stretch {
                Some(dpi) => {
                    let r = crate::win32::virtualized::rect_to_physical(Rect::sized(w.x, w.y, w.width, w.height), dpi);
                    (r.left, r.top, r.width(), r.height())
                }
                None => (w.x, w.y, w.width, w.height),
            },
        })
        .collect()
}

/// This process's top-level windows on show as WindowFromPoint hits
/// them from another process (#1859), with their child windows.
pub fn hits(gui: &crate::win32::GuiState) -> Vec<Hit> {
    use crate::win32::user::{client_size, nc_insets, rtl, WS_CHILD};
    let stretch = crate::win32::virtualized::stretch(gui);
    let mut children: HashMap<u32, Vec<&GuestWindow>> = HashMap::new();
    for w in gui.windows.iter().filter(|w| w.parent != 0 && w.style & WS_CHILD != 0 && w.visible) {
        children.entry(w.parent).or_default().push(w);
    }
    let client_of = |w: &GuestWindow, left: i32, top: i32| {
        let (l, t, _, _) = nc_insets(w);
        let (cw, ch) = client_size(w);
        Rect::sized(left + l, top + t, cw, ch)
    };
    gui.windows
        .iter()
        .filter(|w| stacked(w) && w.visible && !w.minimized)
        .map(|top| {
            let mut nodes: Vec<Node> = Vec::new();
            // (Each parent's children, parents first: a queue of the nodes
            // whose children are still to be added.)
            let mut queue: Vec<(Option<usize>, &GuestWindow, Rect)> = vec![(None, top, client_of(top, top.x, top.y))];
            while let Some((parent, window, client)) = queue.pop() {
                for child in children.get(&window.hwnd).into_iter().flatten() {
                    let rect = Rect::sized(client.left + rtl::child_left(window, child), client.top + child.y, child.width, child.height);
                    let node = Node { hwnd: child.hwnd, parent, rect, client: client_of(child, rect.left, rect.top), region: child.region.clone(), enabled: !child.disabled };
                    queue.push((Some(nodes.len()), child, node.client));
                    nodes.push(node);
                }
                if nodes.len() > 4096 {
                    break;
                }
            }
            Hit {
                hwnd: top.hwnd,
                rect: Rect::sized(top.x, top.y, top.width, top.height),
                client: client_of(top, top.x, top.y),
                region: top.region.clone(),
                through: crate::win32::see_through::mouse_through(top),
                children: nodes,
                stretch,
            }
        })
        .collect()
}

/// Tell the kernel this process's windows' order when it changed.
pub fn publish(ctx: &crate::win32::ApiContext) {
    publish_state(&mut ctx.shared.borrow_mut());
}

/// [`publish`], of the process's state at hand.
pub fn publish_state(shared: &mut crate::win32::SharedState) {
    let list = entries(&shared.gui);
    let hits = hits(&shared.gui);
    // (A process that never had a window takes no place among the
    // programs.)
    if list == shared.gui.stacked && hits == shared.gui.stacked_hits {
        return;
    }
    let pid = shared.pid;
    kobj::with(|k| {
        k.stack.publish(pid, list.clone());
        k.stack.publish_hits(pid, hits.clone());
    });
    shared.gui.stacked = list;
    shared.gui.stacked_hits = hits;
}

/// Where SetWindowPos puts top-level window `hwnd` of process `me` when
/// its hWndInsertAfter is `other`, another process's top-level window
/// (#1858). Windows puts it right under `other`, with the foreground or
/// without (measured, scripts/windows-oracle/notes/zorder1858.md). The
/// desktop draws a program's windows together, so its program goes right
/// under `other`'s; it is on top of its program's windows when `other`'s
/// program was in front, at the bottom of them when behind. Under a
/// window put at the bottom it is put at the bottom too, right under it.
/// `None`: `other` is not another process's window the order has.
pub fn under_other(me: u32, hwnd: u32, other: u32) -> Option<Under> {
    kobj::with(|k| {
        let (pid, entry) = k.stack.find(other).filter(|&(pid, _)| pid != me && k.running(pid))?;
        if entry.lowered {
            k.stack.lower_under(hwnd, other);
            return Some(Under::Lowered);
        }
        if entry.topmost {
            return Some(Under::Top);
        }
        let in_front = k.stack.program_rank(pid) > k.stack.program_rank(me);
        k.stack.place_under(me, pid);
        Some(if in_front { Under::Top } else { Under::Bottom })
    })
}

/// [`under_other`]'s answer: where the window goes among its program's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Under {
    Top,
    Bottom,
    /// At the bottom of them, put at the bottom of the desktop's order.
    Lowered,
}

/// SetWindowPos(HWND_BOTTOM) of top-level window `hwnd`: under every
/// window put at the bottom before.
pub fn to_bottom(hwnd: u32) {
    kobj::with(|k| k.stack.to_bottom(hwnd));
}

/// SetWindowPos(hwnd, `other`) of top-level window `hwnd` when `other`,
/// of its own process, is put at the bottom: right under it there.
pub fn lower_under(hwnd: u32, other: u32) {
    kobj::with(|k| k.stack.lower_under(hwnd, other));
}

/// Process `pid`'s window on show was activated and refused the
/// foreground: Windows puts it right under the foreground window
/// (measured, notes/fgpass3081.md: `[ S M1 X ]`, `[ X M2 CONSOLE ]`), so
/// its program goes right under the foreground program, wherever it was:
/// a program not stacked yet comes in at the front, and lay over the
/// window the keys went to (#3081).
pub fn refused_under_foreground(pid: u32) {
    kobj::with(|k| {
        let fg = k.foreground.pid;
        if fg != 0 && fg != pid && k.running(fg) {
            k.stack.place_under(pid, fg);
        }
    });
}

/// SetWindowPos(HWND_TOP) or BringWindowToTop of process `pid`'s window
/// on show when `pid` may not take the foreground: Windows puts it right
/// under the foreground window (measured, notes/zorder1858.md:
/// bg-a2-top), so its program goes right under the foreground program,
/// if that raises it.
pub fn raise_under_foreground(pid: u32) {
    kobj::with(|k| {
        let fg = k.foreground.pid;
        if fg != 0 && fg != pid && k.running(fg) && k.stack.program_rank(fg) > k.stack.program_rank(pid) + 1 {
            k.stack.place_under(pid, fg);
        }
    });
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

/// The top window in the desktop's Z order that can be activated and is
/// owned by `owner` (directly or through a chain of owned windows): the
/// modal dialog over a disabled window (#3082).
pub fn foreign_modal_popup(owner: u32) -> Option<(u32, u32)> {
    if owner == 0 {
        return None;
    }
    let order = kobj::with(|k| k.desktop_order());
    order.iter().copied().find_map(|(pid, entry)| {
        if !entry.visible || entry.minimized || !entry.activatable || entry.owner == 0 {
            return None;
        }
        let mut cur = entry.owner;
        for _ in 0..16 {
            if cur == owner {
                return Some((pid, entry.hwnd));
            }
            cur = match order.iter().find(|(_, e)| e.hwnd == cur) {
                Some((_, e)) if e.owner != 0 => e.owner,
                _ => break,
            };
        }
        None
    })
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
/// back to front, with its [`band`]), the one on top: one of a higher
/// band over any other, else the front program's (`None`: no hits).
pub fn on_top(hits: &[u8]) -> Option<usize> {
    let best = hits.iter().copied().max()?;
    hits.iter().rposition(|&band| band == best)
}

/// The windows the desktop draws (each one's band, back to front by
/// program) put in the desktop's order: the topmost band over the rest,
/// otherwise as they were.
pub fn draw_order<T>(windows: &mut [T], band: impl Fn(&T) -> u8) {
    windows.sort_by_key(|w| band(w));
}

/// `WindowFromPoint`'s answer when another process's window is over this
/// one's at (x, y) (this process's units): that window, as it is hit
/// there ([`Hit::at`]: its window region, a layered window the mouse goes
/// through, the child window there, #1859; a DPI-stretched program's
/// where it is drawn, #1860). 0: this process's, or none, is on top there.
pub fn other_at(ctx: &crate::win32::ApiContext, x: i32, y: i32) -> u32 {
    let (me, stretch) = {
        let shared = ctx.shared.borrow();
        (shared.pid, crate::win32::virtualized::stretch(&shared.gui))
    };
    let (x, y) = match stretch {
        Some(dpi) => crate::win32::virtualized::point_to_physical((x, y), dpi),
        None => (x, y),
    };
    let order = order(ctx);
    kobj::with(|k| {
        for (pid, e) in order.iter().filter(|(_, e)| e.visible && !e.minimized && e.contains(x, y)) {
            let hit = match k.stack.hit(*pid, e.hwnd) {
                Some(hit) => hit.at(x, y),
                None => Some(e.hwnd),
            };
            if let Some(hwnd) = hit {
                return if *pid == me { 0 } else { hwnd };
            }
        }
        0
    })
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
