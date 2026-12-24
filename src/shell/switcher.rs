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
//! More of it (#854): a click on a window's cell switches to it, and a
//! click anywhere else puts the switcher away and goes where it landed;
//! Ctrl+Alt+Tab shows the switcher to stay, with the keys let go (Tab and
//! the arrows move, Enter or a click picks, Esc puts it away); Alt+Esc
//! and Alt+Shift+Esc go to the next and the previous window at once,
//! with no switcher; it is drawn a moment after Alt+Tab, so pressing and
//! letting go at once does not flash it; more windows than fit scroll by
//! rows; and where the desktop has them each window shows as a small
//! picture of itself.
//!
//! Each window shows as itself (#870): by its own icon (the one it set
//! with WM_SETICON, or its class's; else its program's file's), and in
//! its picture what it shows on the screen, a video's layer too; a
//! minimized window by what it last showed; the shell's folder window by
//! a picture the shell draws of it.
//!
//! The desktop routes the keys (`keymap::AltTab` on bare metal says which
//! are the switcher's) and tells the shell which windows there are
//! ([`Shell::observe_tasks`], each time it lists them for the taskbar);
//! [`State`] keeps the order and what is picked.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::icons::{self, Bitmap, Builtin};
use super::panel::{self, Scale};
use super::{Focus, Key, Shell, Task};
use crate::win32::gfx::{Rect, Rgb};
use std::time::{Duration, Instant};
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
    /// The program's whole path (`Task::path`).
    pub path: String,
    /// The window's own icon, small and large (`Task::icon`).
    pub icon: Option<(Bitmap, Bitmap)>,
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
    /// Ctrl+Alt+Tab's: it stays with the keys let go.
    sticky: bool,
    /// When it is to be drawn: a moment after it was asked for, so a
    /// quick Alt+Tab does not flash it.
    draw_at: Option<Instant>,
    /// It is drawn (the moment passed, or more was asked of it).
    drawn: bool,
    /// The first row of windows shown, when there are more than fit.
    first_row: usize,
    /// The window Alt+Esc went to and the one it went from, while the
    /// desktop still says that one is in use (and for how many more
    /// looks that is waited for): a window of the same program is in use
    /// a moment after it is asked.
    going_to: Option<(Entry, Option<Entry>, u8)>,
    /// The desktop gives pictures of the windows (bare metal): the cells
    /// are laid out for them.
    pictured: bool,
    /// The windows' pictures, as the desktop last drew them.
    pictures: Vec<(Entry, Picture)>,
}

/// How long after Alt+Tab the switcher is drawn.
pub const DRAW_DELAY: Duration = Duration::from_millis(150);

/// A window's picture: its surface scaled down, 0x00RRGGBB a pixel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<Rgb>,
}

impl Picture {
    /// A window's surface (`width` by `height`) scaled down to fit in
    /// `room`, its shape kept (one that fits is not made larger). Each
    /// pixel is the average of a few of the surface's spread over its
    /// part of it (sixteen at most): enough to tell a window by, and as
    /// many reads for a window of any size.
    pub fn of(pixels: &[Rgb], width: i32, height: i32, room: (i32, i32)) -> Option<Picture> {
        if width <= 0 || height <= 0 || pixels.len() < width as usize * height as usize {
            return None;
        }
        Picture::sampled(width, height, room, |x, y| pixels[(y * width + x) as usize])
    }

    /// The same of a window `width` by `height` whose pixel at (x, y) is
    /// `at(x, y)`: a window with a layer over its surface (a video's
    /// frame, #870) is what both show.
    pub fn sampled(width: i32, height: i32, room: (i32, i32), at: impl Fn(i32, i32) -> Rgb) -> Option<Picture> {
        if width <= 0 || height <= 0 || room.0 <= 0 || room.1 <= 0 {
            return None;
        }
        let (w, h) = if width <= room.0 && height <= room.1 {
            (width, height)
        } else if i64::from(width) * i64::from(room.1) >= i64::from(height) * i64::from(room.0) {
            (room.0, ((i64::from(height) * i64::from(room.0)) / i64::from(width)).max(1) as i32)
        } else {
            (((i64::from(width) * i64::from(room.1)) / i64::from(height)).max(1) as i32, room.1)
        };
        // (Up to four across and down of each pixel's part.)
        let spread = |at: i32, of: i32, size: i32| {
            let (from, to) = (at * size / of, ((at + 1) * size / of).max(at * size / of + 1));
            let count = (to - from).min(4);
            (0..count).map(move |i| from + (to - from) * (2 * i + 1) / (2 * count))
        };
        let mut out = Vec::with_capacity(w as usize * h as usize);
        for y in 0..h {
            for x in 0..w {
                let (mut sum, mut count) = ([0u32; 3], 0u32);
                for sy in spread(y, h, height) {
                    for sx in spread(x, w, width) {
                        let rgb = at(sx, sy);
                        sum[0] += rgb >> 16 & 0xFF;
                        sum[1] += rgb >> 8 & 0xFF;
                        sum[2] += rgb & 0xFF;
                        count += 1;
                    }
                }
                out.push((sum[0] / count) << 16 | (sum[1] / count) << 8 | sum[2] / count);
            }
        }
        Some(Picture { width: w, height: h, pixels: out })
    }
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
        self.pictures.retain(|(e, _)| self.order.contains(e));
        // (Alt+Esc's window is the one in use while the desktop still
        // has the one it went from.)
        let front = match self.going_to {
            Some((to, from, looks)) if front == from && front != Some(to) && looks > 0 && self.order.contains(&to) => {
                self.going_to = Some((to, from, looks - 1));
                Some(to)
            }
            _ => {
                self.going_to = None;
                front
            }
        };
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
            self.close();
            return false;
        }
        // (Asked to go on: drawn at once.)
        self.drawn |= self.picked.is_some();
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
        self.drawn = true;
        to != at
    }

    /// The window at `index` of [`shown`](Self::shown) is the one picked
    /// (a click on its cell). Whether there is one.
    pub fn pick(&mut self, index: usize) -> bool {
        let there = self.picked.is_some() && index < self.order.len();
        if there {
            self.picked = Some(index);
        }
        there
    }

    /// The switcher was asked for at `now`: it is drawn [`DRAW_DELAY`]
    /// later ([`due`](Self::due)), unless more is asked of it first.
    pub fn wait(&mut self, now: Instant) {
        if self.picked.is_some() && !self.drawn && self.draw_at.is_none() {
            self.draw_at = Some(now + DRAW_DELAY);
        }
    }

    /// Whether the switcher is to be drawn from `now` on and was not
    /// before (the screen changes).
    pub fn due(&mut self, now: Instant) -> bool {
        let due = self.picked.is_some() && !self.drawn && self.draw_at.is_some_and(|at| now >= at);
        self.drawn |= due;
        due
    }

    /// Drawn now, whatever the time (and in the tests).
    pub fn reveal(&mut self) {
        self.drawn = self.picked.is_some();
    }

    /// The switcher shows and is drawn.
    pub fn is_drawn(&self) -> bool {
        self.picked.is_some() && self.drawn
    }

    /// Ctrl+Alt+Tab: it stays with the keys let go, drawn at once.
    pub fn stay(&mut self) {
        if self.picked.is_some() {
            self.sticky = true;
            self.drawn = true;
        }
    }

    pub fn stays(&self) -> bool {
        self.sticky
    }

    /// The first row of windows shown.
    pub fn first_row(&self) -> usize {
        self.first_row
    }

    /// With `rows` rows of `columns` windows showing: the rows scroll so
    /// the window picked is one of them, no further than that.
    pub fn follow(&mut self, rows: usize, columns: usize) {
        let (rows, columns) = (rows.max(1), columns.max(1));
        let total = self.order.len().max(1).div_ceil(columns);
        if let Some(at) = self.picked {
            let row = at / columns;
            if row < self.first_row {
                self.first_row = row;
            } else if row >= self.first_row + rows {
                self.first_row = row + 1 - rows;
            }
        }
        self.first_row = self.first_row.min(total.saturating_sub(rows));
    }

    /// Alt+Esc (`back`: Alt+Shift+Esc): the window to go to at once, no
    /// switcher shown. Forward is the window used before the one in use,
    /// which goes behind all the others (so Alt+Esc again goes on to the
    /// one after it, round all of them, as Windows sends the window to
    /// the bottom); back is the one used longest ago. Minimized windows
    /// are passed over (Windows goes to their taskbar buttons without
    /// bringing them back: here Alt+Tab is how to get one back). None:
    /// no other window to go to, or the switcher shows.
    pub fn cycle(&mut self, back: bool) -> Option<Entry> {
        if self.picked.is_some() {
            return None;
        }
        let front = self.order.first().copied().filter(|_| self.front_first);
        let usable = |e: &&Entry| Some(**e) != front && self.items.iter().any(|i| i.entry == **e && !i.minimized);
        let next = if back { self.order.iter().rev().find(usable) } else { self.order.iter().find(usable) };
        let next = *next?;
        if let (Some(front), false) = (front, back) {
            self.order.retain(|e| *e != front);
            self.order.push(front);
        }
        self.order.retain(|e| *e != next);
        self.order.insert(0, next);
        self.front_first = true;
        self.going_to = Some((next, front, 30));
        Some(next)
    }

    /// The desktop gives pictures of the windows.
    pub fn set_pictured(&mut self, pictured: bool) {
        self.pictured = pictured;
    }

    pub fn pictured(&self) -> bool {
        self.pictured
    }

    /// The windows' pictures as the desktop drew them now (the ones it
    /// drew: not a minimized window, nor the shell's own). A minimized
    /// window keeps the picture it had, what it last showed (#870), and
    /// the folder window the one the shell drew of it.
    pub fn set_pictures(&mut self, mut pictures: Vec<(Entry, Picture)>) {
        for (entry, picture) in core::mem::take(&mut self.pictures) {
            let kept = entry == Entry::Explorer || self.items.iter().any(|i| i.entry == entry && i.minimized);
            if kept && !pictures.iter().any(|(e, _)| *e == entry) {
                pictures.push((entry, picture));
            }
        }
        self.pictures = pictures;
    }

    /// The minimized windows it has no picture of, while it shows with
    /// pictures: the desktop makes one of what each last showed.
    pub fn pictures_wanted(&self) -> Vec<Entry> {
        if !self.is_open() || !self.pictured {
            return Vec::new();
        }
        self.items.iter().filter(|i| i.minimized && self.picture(i.entry).is_none()).map(|i| i.entry).collect()
    }

    pub fn picture(&self, entry: Entry) -> Option<&Picture> {
        self.pictures.iter().find(|(e, _)| *e == entry).map(|(_, p)| p)
    }

    fn close(&mut self) -> Option<usize> {
        self.sticky = false;
        self.drawn = false;
        self.draw_at = None;
        self.first_row = 0;
        self.pictures.clear();
        self.picked.take()
    }

    /// Alt was let go: the switcher goes, and the window picked is the
    /// one to bring to the front.
    pub fn commit(&mut self) -> Option<Entry> {
        self.close().and_then(|at| self.order.get(at).copied())
    }

    /// Esc: the switcher goes, nothing changes. Whether it was showing.
    pub fn cancel(&mut self) -> bool {
        self.close().is_some()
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

/// A cell with the window's picture: the picture's room, then its icon
/// and title on a line.
const PICTURE_W: i32 = 160;
const PICTURE_H: i32 = 90;
const PICTURE_CELL_W: i32 = PICTURE_W + 16;
const PICTURE_CELL_H: i32 = PICTURE_H + 44;
const SMALL_ICON: i32 = 16;

/// The room a window's picture has in its cell.
pub fn picture_room(s: Scale) -> (i32, i32) {
    (s.px(PICTURE_W), s.px(PICTURE_H))
}

/// Where the switcher is and how its cells lie: in the middle of the
/// screen, above the taskbar, as many windows side by side as fit and as
/// many rows as fit; with more windows the rows scroll (`first_row` is
/// the first one shown).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub rect: Rect,
    pub columns: usize,
    /// The rows shown, and all there are.
    pub rows: usize,
    pub total_rows: usize,
    pub first_row: usize,
    pub count: usize,
    cell: (i32, i32),
    pad: i32,
}

/// The switcher's layout for `count` windows on `screen` (`pictured`:
/// the cells have the windows' pictures).
pub fn layout(count: usize, first_row: usize, pictured: bool, screen: (i32, i32), taskbar: i32, s: Scale) -> Layout {
    let cell = if pictured { (s.px(PICTURE_CELL_W), s.px(PICTURE_CELL_H)) } else { (s.px(CELL_W), s.px(CELL_H)) };
    let pad = s.px(PAD);
    let columns = count.clamp(1, ((screen.0 - 2 * MARGIN - 2 * pad) / cell.0).max(1) as usize);
    let total_rows = count.max(1).div_ceil(columns);
    let rows = total_rows.min(((screen.1 - taskbar - 2 * MARGIN - 2 * pad - s.px(TITLE_H)) / cell.1).max(1) as usize);
    let (w, h) = (columns as i32 * cell.0 + 2 * pad, rows as i32 * cell.1 + 2 * pad + s.px(TITLE_H));
    let rect = Rect::sized((screen.0 - w) / 2, ((screen.1 - taskbar - h) / 2).max(0), w, h);
    Layout { rect, columns, rows, total_rows, first_row: first_row.min(total_rows - rows), count, cell, pad }
}

impl Layout {
    /// The cell of window `index`; None while its row is scrolled away.
    pub fn cell(&self, index: usize) -> Option<Rect> {
        let (column, row) = (index % self.columns, index / self.columns);
        if index >= self.count || row < self.first_row || row >= self.first_row + self.rows {
            return None;
        }
        Some(Rect::sized(self.rect.left + self.pad + column as i32 * self.cell.0, self.rect.top + self.pad + (row - self.first_row) as i32 * self.cell.1, self.cell.0, self.cell.1))
    }

    /// The window whose cell is at (x, y).
    pub fn hit(&self, x: i32, y: i32) -> Option<usize> {
        (self.first_row * self.columns..self.count).take(self.rows * self.columns).find(|&index| self.cell(index).is_some_and(|c| c.contains(x, y)))
    }

    /// With rows scrolled away: where the bar that says so is, and the
    /// part of it that stands for the rows shown.
    pub fn scroll_bar(&self, s: Scale) -> Option<(Rect, Rect)> {
        if self.total_rows <= self.rows {
            return None;
        }
        let (top, height) = (self.rect.top + self.pad, self.rows as i32 * self.cell.1);
        let track = Rect::sized(self.rect.right - self.pad / 2 - s.px(2), top, s.px(4), height);
        let (from, to) = (height * self.first_row as i32 / self.total_rows as i32, height * (self.first_row + self.rows) as i32 / self.total_rows as i32);
        Some((track, Rect::new(track.left, top + from, track.right, top + to)))
    }
}

/// How many windows fit side by side on a screen this wide.
pub fn columns(count: usize, screen_width: i32, s: Scale) -> usize {
    let fit = ((screen_width - 2 * MARGIN - 2 * s.px(PAD)) / s.px(CELL_W)).max(1) as usize;
    count.clamp(1, fit)
}

/// Where the switcher is (its cells without pictures).
pub fn rect(count: usize, screen: (i32, i32), taskbar: i32, s: Scale) -> Rect {
    layout(count, 0, false, screen, taskbar, s).rect
}

/// What a press of a mouse button does while the switcher shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    /// On a window's cell: the switcher goes and that window is the one
    /// in use (a program's, by its process and window, is the desktop's
    /// to bring to the front; None: the shell's own, done).
    Window(Option<(u32, u32)>),
    /// On the switcher, on no window: nothing.
    Inside,
    /// Anywhere else: the switcher goes, and the press is whoever's it
    /// lands on.
    Outside,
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
            items.push(Item { entry: Entry::Explorer, label, program: String::new(), path: String::new(), icon: None, minimized: e.minimized });
        }
        items.extend(tasks.iter().map(|t| Item { entry: Entry::Window(t.window.0, t.window.1), label: t.label.clone(), program: t.program.clone(), path: t.path.clone(), icon: t.icon.clone(), minimized: t.minimized }));
        let front = match self.focus {
            Focus::Explorer => self.explorer.as_ref().filter(|e| !e.minimized).map(|_| Entry::Explorer),
            // Each program has a window in use of its own; the front
            // program's (the last) is the one in use on the screen.
            Focus::Program => tasks.iter().rev().find(|t| t.active && !t.minimized).map(|t| Entry::Window(t.window.0, t.window.1)),
            _ => None,
        };
        self.switcher.observe(items, front);
        self.switcher_follow();
        // The taskbar's buttons keep their order, and the keyboard's
        // Win+N knows the windows (#1797).
        self.dock_observe(tasks);
    }

    /// The switcher's layout on this screen.
    pub fn switcher_layout(&self) -> Layout {
        layout(self.switcher.shown().len(), self.switcher.first_row(), self.switcher.pictured(), self.screen, super::taskbar_height(), self.panel_scale())
    }

    /// The rows scroll to the window picked.
    fn switcher_follow(&mut self) {
        let layout = self.switcher_layout();
        self.switcher.follow(layout.rows, layout.columns);
    }

    /// The desktop gives pictures of the windows while the switcher
    /// shows (`switcher_picture_room`, `set_switcher_pictures`).
    pub fn set_switcher_pictured(&mut self, pictured: bool) {
        self.switcher.set_pictured(pictured);
    }

    /// While the switcher shows where pictures are given: the room each
    /// window's picture has (`switcher::Picture::of`).
    pub fn switcher_picture_room(&self) -> Option<(i32, i32)> {
        (self.switcher.is_open() && self.switcher.pictured()).then(|| picture_room(self.panel_scale()))
    }

    /// The pictures of the programs' windows (each by its process and
    /// window) as the desktop drew them now. A minimized window keeps
    /// the one it had; the folder window's is drawn here, once each time
    /// the switcher shows (#870).
    pub fn set_switcher_pictures(&mut self, pictures: Vec<((u32, u32), Picture)>) {
        self.switcher.set_pictures(pictures.into_iter().map(|((pid, hwnd), picture)| (Entry::Window(pid, hwnd), picture)).collect());
        if self.switcher.is_open() && self.switcher.pictured() && self.switcher.picture(Entry::Explorer).is_none() {
            if let Some(picture) = self.explorer_picture(picture_room(self.panel_scale())) {
                self.switcher.pictures.push((Entry::Explorer, picture));
            }
        }
    }

    /// The minimized programs' windows (each by its process and window)
    /// the switcher has no picture of, while it shows with pictures: the
    /// desktop makes one of what each last showed, from its surface.
    pub fn switcher_pictures_wanted(&self) -> Vec<(u32, u32)> {
        self.switcher.pictures_wanted().into_iter().filter_map(|e| if let Entry::Window(pid, hwnd) = e { Some((pid, hwnd)) } else { None }).collect()
    }

    /// The folder window as it looks (minimized: as it would), scaled
    /// down to fit in `room`: the shell draws its own windows, so the
    /// desktop has no surface of it to make its picture from.
    fn explorer_picture(&self, room: (i32, i32)) -> Option<Picture> {
        let rect = self.explorer.as_ref()?.rect.intersect(&Rect::new(0, 0, self.screen.0, self.screen.1));
        if rect.width() <= 0 || rect.height() <= 0 {
            return None;
        }
        let mut surface = crate::win32::gfx::Surface::new(self.screen.0, self.screen.1, 24);
        let mut p = Painter { surface: &mut surface, clip: crate::win32::gfx::Region::from_rect(rect), ox: 0, oy: 0, mirror: None, zoom: Default::default() };
        self.paint_explorer_window(&mut p, true);
        let width = surface.width;
        Picture::sampled(rect.width(), rect.height(), room, |x, y| surface.pixels[((rect.top + y) * width + rect.left + x) as usize] & 0xFF_FFFF)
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
        let (was, drawn) = (self.switcher.picked(), self.switcher.is_drawn());
        self.switcher.tab(back);
        // (Drawn a moment later, `switcher_due`: a quick Alt+Tab does
        // not flash it.)
        self.switcher.wait(crate::shell::now());
        self.switcher_follow();
        was != self.switcher.picked() || drawn != self.switcher.is_drawn()
    }

    /// The moment after Alt+Tab passed: the switcher is drawn. Whether
    /// the screen changed (`tick`).
    pub(super) fn switcher_due(&mut self) -> bool {
        self.switcher.due(crate::shell::now())
    }

    /// The switcher is drawn (the tests do not wait for it).
    pub fn switcher_drawn(&self) -> bool {
        self.switcher.is_drawn()
    }

    /// Ctrl+Alt+Tab: the switcher stays with the keys let go, until
    /// Enter or a click picks or Esc puts it away. Whether the screen
    /// changed.
    pub fn switcher_stay(&mut self) -> bool {
        let drawn = self.switcher.is_drawn();
        self.switcher.stay();
        drawn != self.switcher.is_drawn()
    }

    /// Alt+Esc (`back`: Alt+Shift+Esc): the next window at once, no
    /// switcher. Whether there was one to go to, and for a program's
    /// window its process and window, the desktop's to bring to the
    /// front (the folder window comes to the front here).
    pub fn switcher_cycle(&mut self, back: bool) -> (bool, Option<(u32, u32)>) {
        match self.switcher.cycle(back) {
            Some(entry) => (true, self.switcher_go(entry)),
            None => (false, None),
        }
    }

    /// A mouse button pressed at (x, y) while the switcher shows (`left`:
    /// the left one): on a window's cell it is switched to; elsewhere on
    /// the switcher nothing; anywhere else the switcher goes and the
    /// press goes on (also while the switcher is not drawn yet).
    pub fn switcher_click(&mut self, x: i32, y: i32, left: bool) -> Click {
        let layout = self.switcher_layout();
        if !self.switcher.is_drawn() || !layout.rect.contains(x, y) {
            self.switcher.cancel();
            return Click::Outside;
        }
        // (Its release is the shell's too.)
        self.captured = true;
        match layout.hit(x, y).filter(|_| left) {
            Some(index) => {
                self.switcher.pick(index);
                Click::Window(self.switcher_commit())
            }
            None => Click::Inside,
        }
    }

    /// The wheel while the switcher is drawn: on to the next window
    /// (towards the user), or back.
    pub(super) fn switcher_wheel(&mut self, lines: i32) -> bool {
        if !self.switcher.is_drawn() || lines == 0 {
            return false;
        }
        for _ in 0..lines.unsigned_abs().min(8) {
            self.switcher.tab(lines > 0);
        }
        self.switcher_follow();
        true
    }

    /// A key while the switcher shows (the arrows, Home, End). Whether
    /// the screen changed.
    pub fn switcher_key(&mut self, key: Key) -> bool {
        let (columns, drawn) = (self.switcher_layout().columns, self.switcher.is_drawn());
        let changed = self.switcher.go(key, columns);
        self.switcher_follow();
        changed || drawn != self.switcher.is_drawn()
    }

    /// Esc: the switcher goes. Whether the screen changed.
    pub fn switcher_cancel(&mut self) -> bool {
        let drawn = self.switcher.is_drawn();
        self.switcher.cancel() && drawn
    }

    /// Alt was let go: the switcher goes and the window picked is the one
    /// in use. The folder window comes to the front here; a program's
    /// window (its process and window) is the desktop's to bring to the
    /// front, as for a click on its taskbar button.
    pub fn switcher_commit(&mut self) -> Option<(u32, u32)> {
        let entry = self.switcher.commit()?;
        self.switcher_go(entry)
    }

    fn switcher_go(&mut self, entry: Entry) -> Option<(u32, u32)> {
        match entry {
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
        let Some(picked) = self.switcher.picked().filter(|_| self.switcher.is_drawn()) else { return };
        let s = self.panel_scale();
        let shown = self.switcher.shown();
        let layout = self.switcher_layout();
        let rect = layout.rect;
        let pictured = self.switcher.pictured();
        panel::frame(p, rect, s);
        for (index, item) in shown.iter().enumerate() {
            // (A row scrolled away is not drawn.)
            let Some(cell) = layout.cell(index) else { continue };
            let cell = cell.inflate(-s.px(3), -s.px(3));
            let on = index == picked;
            if on {
                // (Not colour alone: a bar under it, and its title bold.)
                theme::rounded(p, cell, s.px(6), theme::selection());
                let mid = cell.left + cell.width() / 2;
                p.fill(Rect::new(mid - s.px(12), cell.bottom - s.px(4), mid + s.px(12), cell.bottom - s.px(2)), theme::on_accent());
            }
            // The window's own icon; else its program's.
            let icon = |size: i32| match item.entry {
                Entry::Explorer => icons::builtin(Builtin::Folder),
                Entry::Window(..) => self.window_icon(item.icon.as_ref(), &item.program, &item.path, size),
            };
            let color = if on { theme::on_accent() } else { theme::text_secondary() };
            if !pictured {
                icons::draw(p, &icon(ICON), cell.left + (cell.width() - s.px(ICON)) / 2, cell.top + s.px(10), s.px(ICON), false);
                let room = cell.width() - s.px(12);
                let label = panel::fit(&item.label, room, on, panel::TEXT, s);
                let width = panel::width(&label, on, panel::TEXT, s);
                panel::text(p, cell.left + (cell.width() - width) / 2, cell.top + s.px(10 + ICON + 8), &label, color, on, panel::TEXT, s);
                continue;
            }
            // The window as it looks, in the middle of its room (one the
            // desktop has no picture of, a minimized one: its icon); then
            // its icon and title on a line.
            let room = Rect::sized(cell.left + (cell.width() - s.px(PICTURE_W)) / 2, cell.top + s.px(5), s.px(PICTURE_W), s.px(PICTURE_H));
            match self.switcher.picture(item.entry) {
                Some(picture) => {
                    let (left, top) = (room.left + (room.width() - picture.width) / 2, room.top + (room.height() - picture.height) / 2);
                    theme::outline(p, Rect::sized(left - 1, top - 1, picture.width + 2, picture.height + 2), theme::border());
                    for y in 0..picture.height {
                        for x in 0..picture.width {
                            p.pixel(left + x, top + y, picture.pixels[(y * picture.width + x) as usize]);
                        }
                    }
                }
                None => icons::draw(p, &icon(ICON), room.left + (room.width() - s.px(ICON)) / 2, room.top + (room.height() - s.px(ICON)) / 2, s.px(ICON), false),
            }
            let line = room.bottom + s.px(8);
            icons::draw(p, &icon(SMALL_ICON), room.left, line, s.px(SMALL_ICON), false);
            let label = panel::fit(&item.label, room.width() - s.px(SMALL_ICON + 6), on, panel::TEXT, s);
            panel::text(p, room.left + s.px(SMALL_ICON + 6), line + s.px(1), &label, color, on, panel::TEXT, s);
        }
        // More rows than fit: a bar says where these are among them.
        if let Some((track, part)) = layout.scroll_bar(s) {
            p.fill(track, theme::border());
            p.fill(part, theme::text_secondary());
        }
        // The picked window's whole title, under the cells.
        if let Some(item) = shown.get(picked) {
            let line = Rect::new(rect.left + s.px(PAD), rect.bottom - s.px(PAD) - s.px(TITLE_H) + s.px(4), rect.right - s.px(PAD), rect.bottom - s.px(PAD) + s.px(4));
            let label = panel::fit(&item.label, line.width(), false, panel::TEXT, s);
            let width = panel::width(&label, false, panel::TEXT, s);
            panel::text_in(p, line, line.left + (line.width() - width) / 2, &label, theme::text(), false, s);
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
        Item { entry: Entry::Window(7, hwnd), label: format!("Window {hwnd}"), program: "X.EXE".into(), path: String::new(), icon: None, minimized: false }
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
        s.observe(vec![Item { entry: Entry::Explorer, label: "C:".into(), program: String::new(), path: String::new(), icon: None, minimized: false }, item(1), item(3), item(4)], Some(Entry::Explorer));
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

    /// #854: which window's cell a click is on.
    #[test]
    fn a_click_is_on_the_cell_under_it() {
        let s = Scale::NORMAL;
        // Five windows, 640 wide: four to a row, two rows.
        let l = layout(5, 0, false, (640, 480), 40, s);
        assert_eq!((l.columns, l.rows, l.total_rows, l.rect), (4, 2, 2, rect(5, (640, 480), 40, s)));
        for index in 0..5 {
            let c = l.cell(index).unwrap();
            assert_eq!(c, cell(l.rect, index, 4, s));
            assert_eq!((l.hit(c.left, c.top), l.hit(c.right - 1, c.bottom - 1), l.hit(c.left + CELL_W / 2, c.top + CELL_H / 2)), (Some(index), Some(index), Some(index)));
        }
        assert_eq!(l.cell(5), None);
        // The frame round the cells, the place of a sixth window, the
        // title's line and anywhere off the switcher: no window.
        let (first, last) = (l.cell(0).unwrap(), l.cell(4).unwrap());
        assert_eq!(l.hit(first.left - 1, first.top), None);
        assert_eq!(l.hit(first.left, first.top - 1), None);
        assert_eq!(l.hit(last.right, last.top + 4), None, "no sixth window");
        assert_eq!(l.hit(last.left + 4, last.bottom), None, "the title's line");
        assert_eq!((l.hit(0, 0), l.hit(l.rect.right, l.rect.top + 20)), (None, None));
        assert!(l.rect.contains(last.left + 4, last.bottom));
        // Bigger text: the cells are bigger, the hits follow.
        let big = layout(5, 0, false, (1024, 768), 40, Scale(150));
        let c = big.cell(4).unwrap();
        assert_eq!(c.width(), Scale(150).px(CELL_W));
        assert_eq!(big.hit(c.right - 1, c.top), Some(4));
    }

    /// #854: more windows than fit scroll by rows, the picked one always
    /// among those shown; a click finds the windows shown.
    #[test]
    fn more_windows_than_fit_scroll_by_rows() {
        let s = Scale::NORMAL;
        // Fourteen on 640 by 480: four to a row, three rows of four fit.
        let l = layout(14, 0, false, (640, 480), 40, s);
        assert_eq!((l.columns, l.rows, l.total_rows, l.first_row), (4, 3, 4, 0));
        assert_eq!(l.rect.height(), 3 * CELL_H + 2 * PAD + TITLE_H);
        assert!(l.rect.top >= 0 && l.rect.bottom <= 480 - 40);
        assert!(l.cell(11).is_some() && l.cell(12).is_none());
        let (track, part) = l.scroll_bar(s).unwrap();
        assert!(track.left >= l.cell(3).unwrap().right && track.right <= l.rect.right);
        assert_eq!((part.top, part.bottom), (track.top, track.top + track.height() * 3 / 4));
        // Scrolled a row: the second row is the first shown, and a click
        // where window 0 was is on window 4.
        let scrolled = layout(14, 1, false, (640, 480), 40, s);
        assert_eq!(scrolled.rect, l.rect);
        assert_eq!(scrolled.cell(4), l.cell(0));
        assert_eq!((scrolled.cell(0), scrolled.cell(3)), (None, None));
        let c = scrolled.cell(13).unwrap();
        assert_eq!((scrolled.hit(c.left + 2, c.top + 2), scrolled.hit(c.right + 2, c.top + 2)), (Some(13), None));
        let first = l.cell(0).unwrap();
        assert_eq!(scrolled.hit(first.left + 2, first.top + 2), Some(4));
        assert_eq!(scrolled.scroll_bar(s).unwrap().1.bottom, track.bottom);
        // (Scrolled past the end: no further than the last row.)
        assert_eq!(layout(14, 9, false, (640, 480), 40, s).first_row, 1);
        assert_eq!(layout(3, 2, false, (640, 480), 40, s).first_row, 0);
        assert_eq!(layout(3, 0, false, (640, 480), 40, s).scroll_bar(s), None);

        // The rows follow the window picked, no further than they must.
        let mut state = State::default();
        state.observe((1..=14).map(item).collect(), Some(Entry::Window(7, 1)));
        state.tab(false);
        state.follow(3, 4);
        assert_eq!((state.picked(), state.first_row()), (Some(1), 0));
        state.go(Key::End, 4);
        state.follow(3, 4);
        assert_eq!((state.picked(), state.first_row()), (Some(13), 1));
        state.go(Key::Up, 4);
        state.follow(3, 4);
        assert_eq!((state.picked(), state.first_row()), (Some(9), 1), "still shown: not scrolled");
        state.go(Key::Home, 4);
        state.follow(3, 4);
        assert_eq!(state.first_row(), 0);
        // Tab round from the last to the first, and back.
        state.tab(true);
        state.follow(3, 4);
        assert_eq!((state.picked(), state.first_row()), (Some(13), 1));
        state.tab(false);
        state.follow(3, 4);
        assert_eq!((state.picked(), state.first_row()), (Some(0), 0));
        // Windows close while it is scrolled: the rows left are shown.
        state.go(Key::End, 4);
        state.follow(3, 4);
        state.observe((1..=5).map(item).collect(), Some(Entry::Window(7, 1)));
        state.follow(3, 4);
        assert_eq!((state.picked(), state.first_row()), (Some(4), 0));
        // Put away: the next one starts at the top.
        state.go(Key::End, 4);
        state.cancel();
        assert_eq!(state.first_row(), 0);
    }

    /// #854: Alt+Esc goes round all the windows, Alt+Shift+Esc back
    /// round, with no switcher; minimized windows are passed over.
    #[test]
    fn alt_esc_goes_round_the_windows() {
        let front = |hwnd| Some(Entry::Window(7, hwnd));
        let mut s = State::default();
        s.observe(vec![item(1), item(2), item(3)], front(1));
        // The one used before; the one that was in use goes behind.
        assert_eq!(s.cycle(false), front(2));
        assert!(!s.is_open());
        assert_eq!(windows(&s), [2, 3, 1]);
        // (The desktop lists the windows before the program made its
        // window the one in use: the order stays.)
        s.observe(vec![item(1), item(2), item(3)], front(1));
        assert_eq!(windows(&s), [2, 3, 1]);
        s.observe(vec![item(1), item(2), item(3)], front(2));
        assert_eq!(s.cycle(false), front(3));
        s.observe(vec![item(1), item(2), item(3)], front(3));
        assert_eq!(s.cycle(false), front(1));
        s.observe(vec![item(1), item(2), item(3)], front(1));
        assert_eq!(windows(&s), [1, 2, 3], "round all three");
        // Back: the one used longest ago, round the other way.
        assert_eq!(s.cycle(true), front(3));
        s.observe(vec![item(1), item(2), item(3)], front(3));
        assert_eq!(windows(&s), [3, 1, 2]);
        assert_eq!(s.cycle(true), front(2));
        s.observe(vec![item(1), item(2), item(3)], front(2));
        assert_eq!(s.cycle(true), front(1));
        s.observe(vec![item(1), item(2), item(3)], front(1));
        assert_eq!(windows(&s), [1, 2, 3]);
        // The user clicked another window meanwhile: that one is in use.
        assert_eq!(s.cycle(false), front(2));
        s.observe(vec![item(1), item(2), item(3)], front(2));
        s.observe(vec![item(1), item(2), item(3)], front(3));
        assert_eq!(windows(&s), [3, 2, 1]);
        // A minimized window is passed over, either way.
        let minimized = |hwnd| Item { minimized: true, ..item(hwnd) };
        s.observe(vec![item(1), minimized(2), item(3)], front(3));
        assert_eq!(windows(&s), [3, 1, 2]);
        assert_eq!(s.cycle(true), front(1));
        s.observe(vec![item(1), minimized(2), item(3)], front(1));
        assert_eq!(s.cycle(false), front(3));
        // From the desktop (no window in use): the most recently used.
        let mut s = State::default();
        s.observe(vec![item(1), item(2)], None);
        assert_eq!(s.cycle(false), front(1));
        // One window in use, none, only minimized ones, or the switcher
        // showing: nowhere to go.
        let mut one = State::default();
        one.observe(vec![item(1)], front(1));
        assert_eq!(one.cycle(false), None);
        assert_eq!(State::default().cycle(false), None);
        one.observe(vec![item(1), minimized(2)], front(1));
        assert_eq!((one.cycle(false), one.cycle(true)), (None, None));
        s.tab(false);
        assert_eq!(s.cycle(false), None);
    }

    /// #854: the switcher is drawn a moment after Alt+Tab, at once when
    /// more is asked of it, and Ctrl+Alt+Tab's at once, to stay.
    #[test]
    fn it_is_drawn_a_moment_later_unless_more_is_asked_of_it() {
        let now = crate::shell::now();
        let mut s = State::default();
        s.observe(vec![item(1), item(2), item(3)], Some(Entry::Window(7, 1)));
        s.wait(now);
        assert!(!s.due(now + DRAW_DELAY), "not showing");
        s.tab(false);
        s.wait(now);
        assert!(s.is_open() && !s.is_drawn());
        assert!(!s.due(now) && !s.due(now + DRAW_DELAY - Duration::from_millis(1)));
        // Alt let go before that: it never was drawn, the window is
        // switched to all the same.
        assert_eq!(s.commit(), Some(Entry::Window(7, 2)));
        assert!(!s.due(now + DRAW_DELAY));
        // Held: drawn once the moment passed.
        s.tab(false);
        s.wait(now);
        assert!(s.due(now + DRAW_DELAY) && s.is_drawn());
        assert!(!s.due(now + DRAW_DELAY * 2), "once");
        s.cancel();
        assert!(!s.is_drawn());
        // Tab again, or an arrow, before the moment passed: at once.
        s.tab(false);
        s.wait(now);
        s.tab(false);
        assert!(s.is_drawn());
        s.cancel();
        s.tab(false);
        s.wait(now);
        s.go(Key::Right, 3);
        assert!(s.is_drawn());
        s.cancel();
        // (A later wait does not put the moment off.)
        s.tab(false);
        s.wait(now);
        s.wait(now + DRAW_DELAY);
        assert!(s.due(now + DRAW_DELAY));
        s.cancel();
        // Ctrl+Alt+Tab: at once, and it stays until it is put away.
        s.stay();
        assert!(!s.stays(), "not showing");
        s.tab(false);
        s.stay();
        assert!(s.is_drawn() && s.stays());
        s.commit();
        assert!(!s.stays() && !s.is_drawn());
        // A click picks the window under it.
        s.tab(false);
        assert!(s.pick(2) && !s.pick(3));
        assert_eq!(s.commit(), Some(Entry::Window(7, 3)));
        assert!(!s.pick(0), "not showing");
    }

    /// #870: a minimized window is not drawn, so the desktop gives no
    /// picture of it: it keeps the one it had, what it last showed; one
    /// minimized before the switcher showed is asked for (the desktop
    /// makes it of the window's surface); the folder window's, which the
    /// shell draws, is kept too.
    #[test]
    fn a_minimized_window_keeps_the_picture_it_had() {
        let picture = |color: Rgb| Picture { width: 2, height: 1, pixels: vec![color; 2] };
        let minimized = |hwnd: u32| Item { minimized: true, ..item(hwnd) };
        let folder = || Item { entry: Entry::Explorer, label: "C:".into(), program: String::new(), path: String::new(), icon: None, minimized: false };
        let window = |hwnd: u32| Entry::Window(7, hwnd);
        let mut s = State::default();
        s.set_pictured(true);
        s.observe(vec![folder(), item(1), item(2), minimized(3)], Some(window(1)));
        assert!(s.pictures_wanted().is_empty(), "not showing");
        s.tab(false);
        // The desktop draws 1 and 2; 3, minimized, is asked for.
        assert_eq!(s.pictures_wanted(), [window(3)]);
        s.set_pictures(vec![(window(1), picture(1)), (window(2), picture(2)), (window(3), picture(3)), (Entry::Explorer, picture(9))]);
        assert!(s.pictures_wanted().is_empty(), "it has one now");
        // The next frames: only the windows drawn. 3's and the folder
        // window's stay, the others' are as now drawn.
        s.set_pictures(vec![(window(1), picture(0x11)), (window(2), picture(0x22))]);
        assert_eq!([1, 2, 3].map(|h| s.picture(window(h)).map(|p| p.pixels[0])), [Some(0x11), Some(0x22), Some(3)]);
        assert_eq!(s.picture(Entry::Explorer), Some(&picture(9)));
        // 2 is minimized while the switcher shows: what it last showed.
        s.observe(vec![folder(), item(1), minimized(2), minimized(3)], Some(window(1)));
        s.set_pictures(vec![(window(1), picture(0x111))]);
        assert_eq!([1, 2, 3].map(|h| s.picture(window(h)).map(|p| p.pixels[0])), [Some(0x111), Some(0x22), Some(3)]);
        assert!(s.pictures_wanted().is_empty());
        // A window not drawn that is not minimized (hidden behind a
        // screen, its program busy) has none; one closed goes.
        s.set_pictures(Vec::new());
        assert_eq!(s.picture(window(1)), None);
        s.observe(vec![folder(), item(1), minimized(2)], Some(window(1)));
        assert_eq!(s.picture(window(3)), None);
        assert!(s.picture(window(2)).is_some());
        // Brought back: drawn again, its picture the desktop's.
        s.observe(vec![folder(), item(1), item(2)], Some(window(1)));
        s.set_pictures(vec![(window(2), picture(0x222))]);
        assert_eq!(s.picture(window(2)), Some(&picture(0x222)));
        s.set_pictures(Vec::new());
        assert_eq!(s.picture(window(2)), None);
        // Put away: none kept; and without pictures none is asked for.
        s.observe(vec![folder(), item(1), minimized(2)], Some(window(1)));
        s.set_pictures(vec![(window(2), picture(5))]);
        s.cancel();
        assert_eq!((s.picture(window(2)), s.picture(Entry::Explorer)), (None, None));
        s.set_pictured(false);
        s.tab(false);
        assert!(s.pictures_wanted().is_empty());
    }

    /// #870: a window's picture is of what it shows, which need not all
    /// be in one surface (a video's frame is a layer over it): each
    /// pixel is asked for.
    #[test]
    fn a_picture_is_made_of_what_the_window_shows_at_each_point() {
        // 400 by 200: grey, a video (green) over its right half.
        let at = |x: i32, _: i32| if x >= 200 { 0x00C000 } else { 0x808080 };
        let p = Picture::sampled(400, 200, (160, 90), at).unwrap();
        assert_eq!((p.width, p.height), (160, 80));
        assert_eq!((p.pixels[79], p.pixels[80], p.pixels[159 + 79 * 160]), (0x808080, 0x00C000, 0x00C000));
        // The same as of a surface with those pixels.
        let pixels: Vec<Rgb> = (0..200).flat_map(|y| (0..400).map(move |x| at(x, y))).collect();
        assert_eq!(Picture::of(&pixels, 400, 200, (160, 90)).unwrap(), p);
        assert_eq!(Picture::sampled(0, 200, (160, 90), at), None);
        assert_eq!(Picture::sampled(400, 200, (0, 90), at), None);
    }

    /// #854: a window's picture is its surface scaled down to fit, its
    /// shape kept, each pixel an average of its part of the surface.
    #[test]
    fn a_windows_picture_is_its_surface_scaled_down() {
        // 400 by 200, the left half red and the right half blue, in room
        // for 160 by 90: 160 by 80.
        let pixels: Vec<Rgb> = (0..200).flat_map(|_| (0..400).map(|x| if x < 200 { 0xFF0000 } else { 0x0000FF })).collect();
        let p = Picture::of(&pixels, 400, 200, (160, 90)).unwrap();
        assert_eq!((p.width, p.height, p.pixels.len()), (160, 80, 160 * 80));
        assert_eq!((p.pixels[0], p.pixels[79], p.pixels[80], p.pixels[159 + 79 * 160]), (0xFF0000, 0xFF0000, 0x0000FF, 0x0000FF));
        // Tall: the height is the room's.
        let p = Picture::of(&pixels[..100 * 200], 100, 200, (160, 90)).unwrap();
        assert_eq!((p.width, p.height), (45, 90));
        // One that fits is as it is (alpha, if it has any, dropped).
        let small = [0xFF10_2030, 0x0040_5060, 0x0070_8090, 0x00A0_B0C0];
        assert_eq!(Picture::of(&small, 2, 2, (160, 90)).unwrap(), Picture { width: 2, height: 2, pixels: vec![0x102030, 0x405060, 0x708090, 0xA0B0C0] });
        // Stripes one pixel wide, black and white, scaled to a fifth:
        // grey, not one or the other.
        let stripes: Vec<Rgb> = (0..50).flat_map(|_| (0..500).map(|x| if x % 2 == 0 { 0 } else { 0xFFFFFF })).collect();
        let p = Picture::of(&stripes, 500, 50, (100, 90)).unwrap();
        assert_eq!((p.width, p.height), (100, 10));
        assert!(p.pixels.iter().all(|&c| c != 0 && c != 0xFFFFFF && c >> 16 == c & 0xFF), "{:#x}", p.pixels[0]);
        // Nothing to scale.
        assert_eq!((Picture::of(&[], 0, 0, (160, 90)), Picture::of(&small, 2, 2, (0, 90)), Picture::of(&small, 4, 4, (160, 90))), (None, None, None));
        // With pictures the cells are bigger: room for each and a line
        // for its icon and title.
        let s = Scale::NORMAL;
        assert_eq!(picture_room(s), (PICTURE_W, PICTURE_H));
        let l = layout(3, 0, true, (1024, 700), 40, s);
        let c = l.cell(1).unwrap();
        assert_eq!((c.width(), c.height(), l.rect.width()), (PICTURE_CELL_W, PICTURE_CELL_H, 3 * PICTURE_CELL_W + 2 * PAD));
        assert_eq!(l.rect.left + l.rect.right, 1024);
        assert_eq!(layout(40, 0, true, (1024, 700), 40, s).columns, 5);
    }
}
