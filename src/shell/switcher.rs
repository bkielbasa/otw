//! Alt+Tab (#841): switching between the windows the taskbar lists.
//!
//! Holding Alt and pressing Tab shows the windows in the order they were
//! last used, the one in use first and the one used before it picked: so
//! Alt+Tab pressed and let go at once goes back to the previous window,
//! and again comes back. While Alt is held Tab goes on to the next window
//! (Shift+Tab, back; the arrow keys, Home and End move too), Esc gives it
//! up, and letting Alt go brings the window picked to the front (a
//! minimized one is brought back, as its taskbar button would).
//!
//! The desktop routes the keys (`keymap::AltTab` on bare metal says which
//! are the switcher's) and tells the shell which windows there are
//! ([`Shell::observe_tasks`], each time it lists them for the taskbar);
//! [`State`] keeps the order and what is picked.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::icons::{self, Builtin};
use super::panel::{self, Scale};
use super::{Focus, Key, Shell, Task};
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::Painter;

/// A window the switcher lists: the shell's folder window, or a
/// program's (its process and window).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    Explorer,
    Window(u32, u32),
}

/// A window as the switcher shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub entry: Entry,
    pub label: String,
    /// The program's file name, for its icon (empty: the folder window).
    pub program: String,
    pub minimized: bool,
}

/// The windows in the order they were last used, and what is picked while
/// the switcher shows.
#[derive(Clone, Debug, Default)]
pub struct State {
    /// The most recently used first.
    order: Vec<Entry>,
    /// The windows as the desktop last listed them.
    items: Vec<Item>,
    /// The window in use is the first of `order` (not the desktop, or a
    /// window the taskbar does not list).
    front_first: bool,
    /// Showing: which of `order` is picked.
    picked: Option<usize>,
}

impl State {
    /// The windows there are now, and the one in use (None: the desktop,
    /// a menu). The one in use becomes the most recently used; new ones
    /// come after those used before, closed ones go; one minimized since
    /// the last look goes behind the others (as Windows puts a window the
    /// user minimized at the bottom: Alt+Tab then goes to the window used
    /// before it, not back to the one put away). While the switcher shows
    /// the order stays (what is picked stays the same window).
    pub fn observe(&mut self, items: Vec<Item>, front: Option<Entry>) {
        let picked = self.picked.and_then(|at| self.order.get(at).copied());
        let put_away: Vec<Entry> = items.iter().filter(|i| i.minimized && self.items.iter().any(|was| was.entry == i.entry && !was.minimized)).map(|i| i.entry).collect();
        self.order.retain(|e| items.iter().any(|i| i.entry == *e));
        for item in &items {
            if !self.order.contains(&item.entry) {
                self.order.push(item.entry);
            }
        }
        self.items = items;
        if self.picked.is_some() {
            // (The one picked was closed: the one that took its place.)
            self.picked = match picked.and_then(|p| self.order.iter().position(|e| *e == p)) {
                Some(at) => Some(at),
                None if self.order.is_empty() => None,
                None => Some(self.picked.unwrap_or(0).min(self.order.len() - 1)),
            };
            return;
        }
        for entry in put_away {
            self.order.retain(|e| *e != entry);
            self.order.push(entry);
        }
        let front = front.filter(|f| self.order.contains(f));
        if let Some(front) = front {
            self.order.retain(|e| *e != front);
            self.order.insert(0, front);
        }
        self.front_first = front.is_some();
    }

    /// The windows in the order shown (the most recently used first).
    pub fn shown(&self) -> Vec<&Item> {
        self.order.iter().filter_map(|e| self.items.iter().find(|i| i.entry == *e)).collect()
    }

    /// Which of [`shown`](Self::shown) is picked, while the switcher shows.
    pub fn picked(&self) -> Option<usize> {
        self.picked
    }

    pub fn is_open(&self) -> bool {
        self.picked.is_some()
    }

    /// Alt+Tab (`back`: Alt+Shift+Tab). The first shows the switcher with
    /// the window used before the one in use picked (the last one, going
    /// back; the most recently used one when none is in use); the next
    /// ones go on, round. Whether the switcher shows (false: no windows).
    pub fn tab(&mut self, back: bool) -> bool {
        let count = self.order.len();
        if count == 0 {
            self.picked = None;
            return false;
        }
        self.picked = Some(match self.picked {
            Some(at) if back => (at + count - 1) % count,
            Some(at) => (at + 1) % count,
            None if back => count - 1,
            None if self.front_first => 1 % count,
            None => 0,
        });
        true
    }

    /// An arrow key, Home or End while the switcher shows, the windows
    /// laid out `columns` to a row. Whether what is picked changed.
    pub fn go(&mut self, key: Key, columns: usize) -> bool {
        let (Some(at), count) = (self.picked, self.order.len()) else { return false };
        let columns = columns.max(1);
        let to = match key {
            Key::Right => (at + 1) % count,
            Key::Left => (at + count - 1) % count,
            Key::Down if at + columns < count => at + columns,
            Key::Up if at >= columns => at - columns,
            Key::Home => 0,
            Key::End => count - 1,
            _ => at,
        };
        self.picked = Some(to);
        to != at
    }

    /// Alt was let go: the switcher goes, and the window picked is the
    /// one to bring to the front.
    pub fn commit(&mut self) -> Option<Entry> {
        self.picked.take().and_then(|at| self.order.get(at).copied())
    }

    /// Esc: the switcher goes, nothing changes. Whether it was showing.
    pub fn cancel(&mut self) -> bool {
        self.picked.take().is_some()
    }
}

// ── How it looks ─────────────────────────────────────────────────────────

const CELL_W: i32 = 132;
const CELL_H: i32 = 86;
const PAD: i32 = 12;
const ICON: i32 = 32;
/// The line under the cells: the picked window's whole title.
const TITLE_H: i32 = 26;
/// Room kept free left and right of the switcher.
const MARGIN: i32 = 24;

/// How many windows fit side by side on a screen this wide.
pub fn columns(count: usize, screen_width: i32, s: Scale) -> usize {
    let fit = ((screen_width - 2 * MARGIN - 2 * s.px(PAD)) / s.px(CELL_W)).max(1) as usize;
    count.clamp(1, fit)
}

/// Where the switcher is: in the middle of the screen, above the taskbar.
pub fn rect(count: usize, screen: (i32, i32), taskbar: i32, s: Scale) -> Rect {
    let columns = columns(count, screen.0, s);
    let rows = count.max(1).div_ceil(columns) as i32;
    let (w, h) = (columns as i32 * s.px(CELL_W) + 2 * s.px(PAD), rows * s.px(CELL_H) + 2 * s.px(PAD) + s.px(TITLE_H));
    Rect::sized((screen.0 - w) / 2, ((screen.1 - taskbar - h) / 2).max(0), w, h)
}

/// The cell of window `index` in the switcher at `rect`.
pub fn cell(rect: Rect, index: usize, columns: usize, s: Scale) -> Rect {
    let (column, row) = ((index % columns) as i32, (index / columns) as i32);
    Rect::sized(rect.left + s.px(PAD) + column * s.px(CELL_W), rect.top + s.px(PAD) + row * s.px(CELL_H), s.px(CELL_W), s.px(CELL_H))
}

// ── The shell's part ─────────────────────────────────────────────────────

impl Shell {
    /// The desktop lists the programs' windows for the taskbar: the
    /// switcher follows which there are and which is in use.
    pub fn observe_tasks(&mut self, tasks: &[Task]) {
        let mut items = Vec::with_capacity(tasks.len() + 1);
        if let Some(e) = &self.explorer {
            let label = self.volume.as_ref().map(|v| v.title(&e.path)).unwrap_or_default();
            items.push(Item { entry: Entry::Explorer, label, program: String::new(), minimized: e.minimized });
        }
        items.extend(tasks.iter().map(|t| Item { entry: Entry::Window(t.window.0, t.window.1), label: t.label.clone(), program: t.program.clone(), minimized: t.minimized }));
        let front = match self.focus {
            Focus::Explorer => self.explorer.as_ref().filter(|e| !e.minimized).map(|_| Entry::Explorer),
            // Each program has a window in use of its own; the front
            // program's (the last) is the one in use on the screen.
            Focus::Program => tasks.iter().rev().find(|t| t.active && !t.minimized).map(|t| Entry::Window(t.window.0, t.window.1)),
            _ => None,
        };
        self.switcher.observe(items, front);
    }

    /// Whether Alt+Tab is the switcher's now: not on the log-on, lock,
    /// power and elevation screens, nor while a screenshot is taken or a
    /// shortcut is recorded (they take every key).
    pub fn switcher_allowed(&self) -> bool {
        self.power.is_none() && self.elevation.is_none() && self.login.is_none() && !self.recording_hotkey() && !self.capturing()
    }

    /// The switcher shows.
    pub fn switcher_open(&self) -> bool {
        self.switcher.is_open()
    }

    /// Alt+Tab, or Alt+Shift+Tab (`back`): the switcher shows, or goes on
    /// to the next window. Whether the screen changed.
    pub fn switcher_tab(&mut self, back: bool) -> bool {
        let was = self.switcher.picked();
        self.switcher.tab(back);
        was != self.switcher.picked()
    }

    /// A key while the switcher shows (the arrows, Home, End). Whether
    /// the screen changed.
    pub fn switcher_key(&mut self, key: Key) -> bool {
        let columns = columns(self.switcher.shown().len(), self.screen.0, self.panel_scale());
        self.switcher.go(key, columns)
    }

    /// Esc: the switcher goes. Whether the screen changed.
    pub fn switcher_cancel(&mut self) -> bool {
        self.switcher.cancel()
    }

    /// Alt was let go: the switcher goes and the window picked is the one
    /// in use. The folder window comes to the front here; a program's
    /// window (its process and window) is the desktop's to bring to the
    /// front, as for a click on its taskbar button.
    pub fn switcher_commit(&mut self) -> Option<(u32, u32)> {
        match self.switcher.commit()? {
            Entry::Explorer => {
                if let Some(explorer) = self.explorer.as_mut() {
                    explorer.minimized = false;
                    self.focus_explorer();
                }
                None
            }
            Entry::Window(pid, hwnd) => {
                self.focus_program();
                Some((pid, hwnd))
            }
        }
    }

    /// What a screen reader says while the switcher shows.
    pub fn switcher_spoken(&self) -> Option<String> {
        let at = self.switcher.picked()?;
        let shown = self.switcher.shown();
        Some(format!("{}, {} of {}", shown.get(at)?.label, at + 1, shown.len()))
    }

    pub(super) fn paint_switcher(&self, p: &mut Painter<'_>) {
        let Some(picked) = self.switcher.picked() else { return };
        let s = self.panel_scale();
        let shown = self.switcher.shown();
        let columns = columns(shown.len(), self.screen.0, s);
        let rect = rect(shown.len(), self.screen, super::TASKBAR_HEIGHT, s);
        panel::frame(p, rect, s);
        for (index, item) in shown.iter().enumerate() {
            let cell = cell(rect, index, columns, s).inflate(-s.px(3), -s.px(3));
            let on = index == picked;
            if on {
                // (Not colour alone: a bar under it, and its title bold.)
                theme::rounded(p, cell, s.px(6), theme::SELECTION);
                let mid = cell.left + cell.width() / 2;
                p.fill(Rect::new(mid - s.px(12), cell.bottom - s.px(4), mid + s.px(12), cell.bottom - s.px(2)), panel::ON_TEXT);
            }
            let icon = match item.entry {
                Entry::Explorer => icons::builtin(Builtin::Folder),
                Entry::Window(..) if item.program.is_empty() => icons::builtin(Builtin::Program),
                Entry::Window(..) => self.program_icon_sized(&item.program, ICON),
            };
            icons::draw(p, &icon, cell.left + (cell.width() - s.px(ICON)) / 2, cell.top + s.px(10), s.px(ICON), false);
            let room = cell.width() - s.px(12);
            let label = panel::fit(&item.label, room, on, panel::TEXT, s);
            let width = panel::width(&label, on, panel::TEXT, s);
            panel::text(p, cell.left + (cell.width() - width) / 2, cell.top + s.px(10 + ICON + 8), &label, if on { panel::ON_TEXT } else { panel::DIM }, on, panel::TEXT, s);
        }
        // The picked window's whole title, under the cells.
        if let Some(item) = shown.get(picked) {
            let line = Rect::new(rect.left + s.px(PAD), rect.bottom - s.px(PAD) - s.px(TITLE_H) + s.px(4), rect.right - s.px(PAD), rect.bottom - s.px(PAD) + s.px(4));
            let label = panel::fit(&item.label, line.width(), false, panel::TEXT, s);
            let width = panel::width(&label, false, panel::TEXT, s);
            panel::text_in(p, line, line.left + (line.width() - width) / 2, &label, theme::TEXT, false, s);
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn item(hwnd: u32) -> Item {
        Item { entry: Entry::Window(7, hwnd), label: format!("Window {hwnd}"), program: "X.EXE".into(), minimized: false }
    }

    fn windows(state: &State) -> Vec<u32> {
        state.shown().iter().map(|i| if let Entry::Window(_, hwnd) = i.entry { hwnd } else { 0 }).collect()
    }

    #[test]
    fn the_windows_are_listed_most_recently_used_first() {
        let mut s = State::default();
        // Three windows, 3 in use: it is first, the others as listed.
        s.observe(vec![item(1), item(2), item(3)], Some(Entry::Window(7, 3)));
        assert_eq!(windows(&s), [3, 1, 2]);
        // 2 comes into use, then 1: each to the front, the rest in order.
        s.observe(vec![item(1), item(2), item(3)], Some(Entry::Window(7, 2)));
        s.observe(vec![item(1), item(2), item(3)], Some(Entry::Window(7, 1)));
        assert_eq!(windows(&s), [1, 2, 3]);
        // Nothing in use (the desktop): the order stays.
        s.observe(vec![item(1), item(2), item(3)], None);
        assert_eq!(windows(&s), [1, 2, 3]);
        // A window closed goes; a new one not in use comes last, one in
        // use first; the shell's folder window is one of them.
        s.observe(vec![item(1), item(3), item(4)], None);
        assert_eq!(windows(&s), [1, 3, 4]);
        s.observe(vec![Item { entry: Entry::Explorer, label: "C:".into(), program: String::new(), minimized: false }, item(1), item(3), item(4)], Some(Entry::Explorer));
        assert_eq!(s.shown()[0].entry, Entry::Explorer);
        assert_eq!(windows(&s), [0, 1, 3, 4]);
        // Titles follow the windows.
        let mut renamed = item(3);
        renamed.label = "Renamed".into();
        s.observe(vec![item(1), renamed, item(4)], Some(Entry::Window(7, 1)));
        assert_eq!(s.shown().iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["Window 1", "Renamed", "Window 4"]);
    }

    #[test]
    fn a_window_minimized_goes_behind_the_others() {
        let mut s = State::default();
        s.observe(vec![item(1), item(2), item(3)], Some(Entry::Window(7, 1)));
        assert_eq!(windows(&s), [1, 2, 3]);
        // 1, in use, is minimized: nothing is in use, and it is last.
        let minimized = |hwnd| Item { minimized: true, ..item(hwnd) };
        s.observe(vec![minimized(1), item(2), item(3)], None);
        assert_eq!(windows(&s), [2, 3, 1]);
        // It stays where it is while it stays minimized.
        s.observe(vec![minimized(1), item(2), item(3)], Some(Entry::Window(7, 3)));
        assert_eq!(windows(&s), [3, 2, 1]);
        // Alt+Tab from the desktop picks the most recently used one, 3.
        s.observe(vec![minimized(1), item(2), item(3)], None);
        s.tab(false);
        assert_eq!(s.commit(), Some(Entry::Window(7, 3)));
        // Brought back and in use: first again.
        s.observe(vec![item(1), item(2), item(3)], Some(Entry::Window(7, 1)));
        assert_eq!(windows(&s), [1, 3, 2]);
        // A window that starts minimized is where a new one is: last.
        s.observe(vec![item(1), item(2), item(3), minimized(4)], Some(Entry::Window(7, 1)));
        assert_eq!(windows(&s), [1, 3, 2, 4]);
    }

    #[test]
    fn alt_tab_picks_the_previous_window_and_tab_goes_on_round() {
        let mut s = State::default();
        s.observe(vec![item(1), item(2), item(3)], Some(Entry::Window(7, 1)));
        assert!(!s.is_open());
        // Alt+Tab: the window used before the one in use.
        assert!(s.tab(false));
        assert_eq!(s.picked(), Some(1));
        // Let go at once: that window.
        assert_eq!(s.commit(), Some(Entry::Window(7, 2)));
        assert!(!s.is_open());
        // It is in use now; Alt+Tab again goes back to the first.
        s.observe(vec![item(1), item(2), item(3)], Some(Entry::Window(7, 2)));
        s.tab(false);
        assert_eq!(s.commit(), Some(Entry::Window(7, 1)));
        // Tab goes on, round; Shift+Tab back, round.
        s.observe(vec![item(1), item(2), item(3)], Some(Entry::Window(7, 1)));
        assert_eq!(windows(&s), [1, 2, 3]);
        let picks: Vec<_> = (0..4).map(|_| (s.tab(false), s.picked()).1).collect();
        assert_eq!(picks, [Some(1), Some(2), Some(0), Some(1)]);
        let picks: Vec<_> = (0..3).map(|_| (s.tab(true), s.picked()).1).collect();
        assert_eq!(picks, [Some(0), Some(2), Some(1)]);
        // Esc: gone, nothing picked.
        assert!(s.cancel());
        assert!(!s.cancel());
        assert_eq!(s.commit(), None);
        // Alt+Shift+Tab first: the last window.
        s.tab(true);
        assert_eq!(s.picked(), Some(2));
        s.cancel();
        // No window in use (the desktop has the keyboard): the most
        // recently used one is picked first.
        s.observe(vec![item(1), item(2), item(3)], None);
        s.tab(false);
        assert_eq!(s.commit(), Some(Entry::Window(7, 1)));
        // One window, in use: it is all there is to pick.
        let mut one = State::default();
        one.observe(vec![item(9)], Some(Entry::Window(7, 9)));
        assert!(one.tab(false));
        assert_eq!(one.commit(), Some(Entry::Window(7, 9)));
        // None: nothing shows.
        let mut none = State::default();
        assert!(!none.tab(false));
        assert!(!none.is_open());
    }

    #[test]
    fn while_it_shows_the_order_stays_and_the_pick_follows_its_window() {
        let mut s = State::default();
        s.observe(vec![item(1), item(2), item(3)], Some(Entry::Window(7, 1)));
        s.tab(false);
        s.tab(false);
        assert_eq!(s.picked(), Some(2));
        // A program brings its window up meanwhile: not reordered.
        s.observe(vec![item(1), item(2), item(3)], Some(Entry::Window(7, 3)));
        assert_eq!(windows(&s), [1, 2, 3]);
        // A window before the picked one closes: the pick is the same window.
        s.observe(vec![item(1), item(3)], Some(Entry::Window(7, 1)));
        assert_eq!((windows(&s), s.picked()), (vec![1, 3], Some(1)));
        // The picked one closes: the one in its place (the last here).
        s.observe(vec![item(1)], Some(Entry::Window(7, 1)));
        assert_eq!(s.picked(), Some(0));
        // All close: it goes.
        s.observe(Vec::new(), None);
        assert!(!s.is_open());
    }

    #[test]
    fn the_arrow_keys_move_in_the_grid() {
        let mut s = State::default();
        s.observe((1..=5).map(item).collect(), Some(Entry::Window(7, 1)));
        assert!(!s.go(Key::Right, 3), "not showing");
        s.tab(false);
        // Three to a row: 0 1 2 / 3 4.
        assert!(s.go(Key::Down, 3));
        assert_eq!(s.picked(), Some(4));
        assert!(!s.go(Key::Down, 3), "no row below");
        assert!(s.go(Key::Right, 3));
        assert_eq!(s.picked(), Some(0), "round");
        assert!(s.go(Key::Left, 3));
        assert_eq!(s.picked(), Some(4));
        assert!(s.go(Key::Up, 3));
        assert_eq!(s.picked(), Some(1));
        assert!(!s.go(Key::Up, 3));
        assert!(s.go(Key::End, 3) && s.picked() == Some(4));
        assert!(s.go(Key::Home, 3) && s.picked() == Some(0));
        assert!(!s.go(Key::Char('x'), 3));
    }

    #[test]
    fn the_switcher_is_in_the_middle_and_wraps_when_the_screen_is_narrow() {
        let s = Scale::NORMAL;
        assert_eq!((columns(3, 1024, s), columns(0, 1024, s), columns(40, 1024, s)), (3, 1, 7));
        let r = rect(3, (1024, 700), 40, s);
        assert_eq!((r.left + r.right, r.width()), (1024, 3 * CELL_W + 2 * PAD));
        assert!(r.top > 0 && r.bottom < 700 - 40);
        // Ten windows on a screen 640 wide: four to a row, three rows.
        assert_eq!(columns(10, 640, s), 4);
        let r = rect(10, (640, 480), 40, s);
        assert_eq!(r.height(), 3 * CELL_H + 2 * PAD + TITLE_H);
        let (first, fifth) = (cell(r, 0, 4, s), cell(r, 4, 4, s));
        assert_eq!((fifth.left, fifth.top), (first.left, first.bottom));
        assert_eq!(cell(r, 3, 4, s).right, r.right - PAD);
    }
}
