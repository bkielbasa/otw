//! The notification area's overflow (#500): programs' icons the user has
//! not chosen to keep on the taskbar wait behind the ^ button, in a small
//! grid it opens, as on Windows.
//!
//! - **Where icons go:** a program's icon goes behind ^ the first time it
//!   shows, unless the user moved it to the taskbar (by dragging it out
//!   of the grid, or with its switch in Settings → Taskbar); dragging one
//!   from the taskbar onto ^ or into the grid hides it again. The choice
//!   is kept per program (`notify_settings`), so it survives restarts and
//!   the program's updates. The system's icons always show. With "Always
//!   show all icons on the taskbar" every icon shows and there is no ^.
//! - **The grid:** a square-ish grid of the hidden icons above ^ (five
//!   wide at most). Each icon there works as on the taskbar: the same
//!   clicks, double clicks, moves, tips and messages for its program;
//!   right-clicking one closes the grid (its program's menu comes), as
//!   does a program's menu opening or a click anywhere else.
//! - **Keyboard and screen readers:** Win+B puts the keyboard on ^ first;
//!   Enter or Space opens the grid with the keyboard in it; the arrows
//!   move in the grid; Enter or Space is the icon's `NIN_KEYSELECT`, the
//!   menu key or Shift+F10 its `WM_CONTEXTMENU`; Esc goes back to ^. ^ is
//!   "Show hidden icons, button, collapsed/expanded"; each icon is named
//!   by its tip.
//! - **Calling attention:** an icon behind ^ that shows a balloon lights
//!   ^ up once, for a moment, never over and over.
//! - **The first time** an icon goes behind ^, a hint above it says where
//!   it went and how to bring it back, once per user.
//! - **Where the icons are** (`Shell::program_icon_rects`, for
//!   `Shell_NotifyIconGetRect`): an icon behind ^ is at ^, or at its cell
//!   while the grid is open, as Windows answers.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::{self, Draw};

use std::time::{Duration, Instant};

use super::notify_settings::{Identity, Store};
use super::panel::{self, Focus, Item, KeyAct, Role, Scale};
use super::tray::TrayIcon;
use super::{icons, settings, Button, ClickTarget, Key, Mods, PointerOutcome, Shell, TrayEvent, taskbar_height};
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::Painter;

/// A cell of the grid, at 100 %.
pub const CELL: i32 = 32;
/// The grid's border, at 100 %.
pub const PAD: i32 = 6;
/// The widest the grid gets.
pub const MAX_COLUMNS: usize = 5;
/// How far a pressed icon moves before it is being dragged
/// (`SM_CXDRAG`).
pub const DRAG: i32 = 4;
/// How long ^ lights up for an icon calling attention.
pub const FLASH: Duration = Duration::from_millis(1600);
/// How long the first-run hint shows, unless dismissed.
pub const HINT: Duration = Duration::from_secs(30);
/// ^'s hover target (`Shell::hover_target`).
pub const HOVER: usize = usize::MAX - 19;
/// ^'s tip and name.
pub const NAME: &str = "Show hidden icons";
/// The first-run hint's lines.
pub const HINT_TEXT: [&str; 2] = ["Some icons are hidden here. Select ^ to see them,", "or drag one onto the taskbar to keep it there."];

/// The grid's columns for `count` icons: square-ish, five at most.
pub fn columns(count: usize) -> usize {
    let mut columns = 1;
    while columns * columns < count {
        columns += 1;
    }
    columns.min(MAX_COLUMNS)
}

/// The grid for `count` icons (one empty cell for none: a place to drop
/// into) above ^ (`chevron`), centred on it and never off the screen,
/// with each cell, row by row.
pub fn grid(count: usize, chevron: Rect, screen: (i32, i32), taskbar: i32, scale: Scale) -> (Rect, Vec<Rect>) {
    let count = count.max(1);
    let columns = columns(count);
    let rows = count.div_ceil(columns);
    let (cell, pad, margin) = (scale.px(CELL), scale.px(PAD), scale.px(panel::MARGIN));
    let (w, h) = (columns as i32 * cell + 2 * pad, rows as i32 * cell + 2 * pad);
    let left = (chevron.left + chevron.width() / 2 - w / 2).clamp(margin, (screen.0 - margin - w).max(margin));
    let bottom = screen.1 - taskbar - margin;
    let rect = Rect::new(left, bottom - h, left + w, bottom);
    let cells = (0..count).map(|i| Rect::sized(rect.left + pad + (i % columns) as i32 * cell, rect.top + pad + (i / columns) as i32 * cell, cell, cell)).collect();
    (rect, cells)
}

/// The overflow's state, in the shell.
#[derive(Debug, Default)]
pub struct State {
    /// Per program icon (`Shell::tray`'s order): it shows on the taskbar.
    pub on_bar: Vec<bool>,
    /// Per program icon: its kept choice's key (None: an icon nothing
    /// tells apart, always on the taskbar).
    pub keys: Vec<Option<String>>,
    /// "Always show all icons on the taskbar".
    pub show_all: bool,
    /// The grid, when open.
    pub open: Option<Open>,
    /// A program's icon pressed with the left button: dragged once it
    /// moves `DRAG` pixels.
    pub press: Option<Moving>,
    /// A program's icon being dragged.
    pub drag: Option<Moving>,
    /// ^ lit up for an icon calling attention, since.
    pub flash: Option<Instant>,
    /// The first-run hint, shown since.
    pub hint: Option<Instant>,
    /// Where the icons are changed since the desktop last published it.
    pub moved: bool,
}

/// The open grid.
#[derive(Clone, Debug, Default)]
pub struct Open {
    /// The icon with the keyboard (by its index in `Shell::tray`).
    pub focus: Focus<usize>,
    /// Opened by the keyboard (Esc goes back to ^).
    pub keyboard: bool,
}

/// An icon pressed or dragged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moving {
    pub index: usize,
    /// Its kept choice's key (it is the same icon while that is).
    pub key: String,
    /// It was in the grid (else on the taskbar).
    pub in_grid: bool,
    /// Where it was pressed, then where it is.
    pub at: (i32, i32),
    /// The grid opened for the drag (it closes again after).
    pub opened: bool,
}

impl Shell {
    fn notify_store(&self) -> Store {
        Store::new(&self.user_key())
    }

    // ── Where each icon goes ─────────────────────────────────────────────

    /// The programs' icons changed (or the user's choices did): which go
    /// on the taskbar. An icon seen for the first time is kept, behind ^;
    /// the first time one is behind ^, the hint shows.
    pub(super) fn refresh_tray_places(&mut self) {
        let store = self.notify_store();
        let show_all = store.show_all();
        let mut settings = store.load();
        let mut wrote = false;
        let (mut on_bar, mut keys) = (Vec::new(), Vec::new());
        for item in &self.tray {
            let Some(who) = Identity::new(&item.exe, item.id, item.guid) else {
                on_bar.push(true);
                keys.push(None);
                continue;
            };
            let setting = match settings.iter().find(|s| s.matches(&who)) {
                Some(s) => s.clone(),
                None => {
                    let s = store.remember(&who, &item.tip);
                    wrote = true;
                    settings.push(s.clone());
                    s
                }
            };
            on_bar.push(show_all || setting.promoted);
            keys.push(Some(setting.key));
        }
        if wrote {
            crate::win32::registry::flush();
        }
        let o = &mut self.overflow;
        if o.on_bar != on_bar || o.show_all != show_all {
            o.moved = true;
        }
        o.on_bar = on_bar;
        o.show_all = show_all;
        // A press or drag of an icon that went (or is another now) ends.
        let same = |m: &Moving| keys.get(m.index).and_then(|k| k.as_deref()) == Some(m.key.as_str());
        if o.press.as_ref().is_some_and(|m| !same(m)) {
            o.press = None;
        }
        if o.drag.as_ref().is_some_and(|m| !same(m)) {
            o.drag = None;
        }
        o.keys = keys;
        if self.overflowed().is_empty() && self.overflow.drag.is_none() {
            self.close_overflow();
        }
        if !show_all && self.overflow.hint.is_none() && self.login.is_none() && !self.overflowed().is_empty() && !store.hint_shown() {
            self.overflow.hint = Some(crate::shell::now());
            store.set_hint_shown();
        }
        self.refresh_taskbar_page();
    }

    /// "Always show all icons on the taskbar", and the icons the user
    /// keeps there (for where a new icon goes, #599).
    pub(super) fn kept_icons(&self) -> (bool, Vec<super::notify_settings::Setting>) {
        let store = self.notify_store();
        (store.show_all(), store.load().into_iter().filter(|s| s.promoted).collect())
    }

    /// Whether program icon `index` shows on the taskbar.
    pub(super) fn on_bar(&self, index: usize) -> bool {
        self.overflow.on_bar.get(index).copied().unwrap_or(true)
    }

    /// The program icons behind ^, in order.
    pub(super) fn overflowed(&self) -> Vec<usize> {
        (0..self.tray.len()).filter(|&i| !self.on_bar(i)).collect()
    }

    /// How many program icons are on the taskbar.
    pub(super) fn bar_count(&self) -> usize {
        (0..self.tray.len()).filter(|&i| self.on_bar(i)).count()
    }

    /// Whether ^ shows: icons are behind it, or one is being dragged from
    /// the taskbar (to drop on it).
    pub(super) fn chevron_shown(&self) -> bool {
        self.login.is_none() && (!self.overflowed().is_empty() || self.overflow.drag.as_ref().is_some_and(|d| !d.in_grid))
    }

    /// ^'s slots at the left of the notification area (0 or 1).
    pub(super) fn chevron_slots(&self) -> i32 {
        i32::from(self.chevron_shown())
    }

    /// Where ^ is, when it shows: first in the notification area.
    pub(super) fn chevron_rect(&self) -> Option<Rect> {
        self.chevron_shown().then(|| self.tray_slot_rect(0))
    }

    /// The taskbar's slot `slot` for programs' icons (after ^ and the
    /// system's own).
    pub(super) fn bar_rect(&self, slot: usize) -> Rect {
        self.tray_slot_rect(slot as i32 + self.chevron_slots() + self.own_tray_icons())
    }

    /// Program icon `index`'s slot on the taskbar, if it is there.
    fn bar_slot(&self, index: usize) -> Option<usize> {
        self.on_bar(index).then(|| (0..index).filter(|&i| self.on_bar(i)).count())
    }

    /// Where program icon `index` is: on the taskbar; in the grid while
    /// it is open; else at ^ (what `Shell_NotifyIconGetRect` says).
    pub(super) fn program_icon_rect(&self, index: usize) -> Rect {
        if let Some(slot) = self.bar_slot(index) {
            return self.bar_rect(slot);
        }
        if let Some((_, cells)) = self.overflow_grid() {
            if let Some((_, rect)) = cells.into_iter().find(|(i, _)| *i == index) {
                return rect;
            }
        }
        self.chevron_rect().unwrap_or_else(|| self.bar_rect(0))
    }

    /// The program icon shown at (x, y): on the taskbar, or in the open
    /// grid.
    pub(super) fn program_icon_at(&self, x: i32, y: i32) -> Option<usize> {
        if let Some((rect, cells)) = self.overflow_grid() {
            if rect.contains(x, y) {
                return cells.into_iter().find(|(_, r)| r.contains(x, y)).map(|(i, _)| i);
            }
        }
        (0..self.tray.len()).find(|&i| self.on_bar(i) && self.bar_rect(self.bar_slot(i).unwrap_or(0)).contains(x, y))
    }

    /// The open grid: where it is, and each icon's cell.
    pub(super) fn overflow_grid(&self) -> Option<(Rect, Vec<(usize, Rect)>)> {
        self.overflow.open.as_ref()?;
        let chevron = self.chevron_rect()?;
        let items = self.overflowed();
        let (rect, cells) = grid(items.len(), chevron, self.screen, taskbar_height(), self.panel_scale());
        Some((rect, items.into_iter().zip(cells).collect()))
    }

    // ── Opening and closing ──────────────────────────────────────────────

    /// Whether the grid is open.
    pub fn overflow_open(&self) -> bool {
        self.overflow.open.is_some()
    }

    /// Open the grid (`keyboard`: with the keyboard in it, on its first
    /// icon). Only one of the notification area's panels is ever open.
    pub(super) fn open_overflow(&mut self, keyboard: bool) {
        self.close_panel(false);
        self.close_centre();
        self.menu = None;
        self.tray_focus = None;
        self.overflow.hint = None;
        let mut open = Open { focus: Focus::default(), keyboard };
        if keyboard {
            open.focus = Focus { id: self.overflowed().first().copied(), ring: true };
        }
        self.overflow.open = Some(open);
        self.overflow.moved = true;
    }

    /// Close the grid: whether it was open.
    pub(super) fn close_overflow(&mut self) -> bool {
        let was = self.overflow.open.take().is_some();
        self.overflow.moved |= was;
        was
    }

    /// A program's menu came up (a notification-area icon's, most
    /// likely): the grid closes, as it does on Windows when its icon's
    /// program takes the focus. Whether the screen changed.
    pub fn program_menu_shown(&mut self) -> bool {
        self.overflow.drag.is_none() && self.close_overflow()
    }

    /// Where the icons are changed since the last call (the desktop
    /// publishes them again for `Shell_NotifyIconGetRect`).
    pub fn take_program_icons_moved(&mut self) -> bool {
        core::mem::take(&mut self.overflow.moved)
    }

    // ── The user's choices ───────────────────────────────────────────────

    /// The icon of kept choice `key` goes on the taskbar (`promoted`) or
    /// behind ^ (by a drag, or its switch in Settings).
    pub(super) fn promote_key(&mut self, key: &str, promoted: bool) {
        let exe = (0..self.tray.len()).find(|&i| self.overflow.keys.get(i).and_then(|k| k.as_deref()) == Some(key)).map(|i| self.tray[i].exe.clone());
        self.notify_store().set_promoted(key, promoted, exe.as_deref());
        self.refresh_tray_places();
    }

    /// "Always show all icons on the taskbar".
    pub(super) fn set_show_all_icons(&mut self, all: bool) {
        self.notify_store().set_show_all(all);
        self.refresh_tray_places();
    }

    /// NIM_SETFOCUS on an icon behind ^: the grid opens with the keyboard
    /// on it.
    pub(super) fn focus_overflowed(&mut self, index: usize) {
        self.open_overflow(true);
        if let Some(open) = &mut self.overflow.open {
            open.focus = Focus { id: Some(index), ring: true };
        }
    }

    // ── The pointer ──────────────────────────────────────────────────────

    /// A press on program icon `index` (on the taskbar or, `in_grid`, in
    /// the grid): for its program; the left button's may become a drag.
    pub(super) fn program_icon_down(&mut self, index: usize, button: Button, x: i32, y: i32, in_grid: bool) -> PointerOutcome {
        self.tray_press = Some((index, button));
        self.tray_popup_clicked = Some(index);
        let key = self.overflow.keys.get(index).cloned().flatten();
        self.overflow.press = match (button, key) {
            (Button::Left, Some(key)) if !self.overflow.show_all => Some(Moving { index, key, in_grid, at: (x, y), opened: false }),
            _ => None,
        };
        let event = if button == Button::Left && self.double_click(ClickTarget::Tray(index)) { TrayEvent::DoubleClick(button) } else { TrayEvent::Down(button) };
        PointerOutcome::Tray(index, event)
    }

    /// A press with ^ shown: Some when the grid or ^ took it. A press
    /// elsewhere closes the grid and goes on to what is there.
    pub(super) fn overflow_down(&mut self, x: i32, y: i32, button: Button) -> Option<PointerOutcome> {
        self.overflow.hint = None;
        if let Some((rect, cells)) = self.overflow_grid() {
            if rect.contains(x, y) {
                if let Some(&(index, _)) = cells.iter().find(|(_, r)| r.contains(x, y)) {
                    return Some(self.program_icon_down(index, button, x, y, true));
                }
                return Some(PointerOutcome::Handled);
            }
            let on_chevron = self.chevron_rect().is_some_and(|r| r.contains(x, y));
            self.close_overflow();
            return on_chevron.then_some(PointerOutcome::Handled);
        }
        if self.chevron_rect().is_some_and(|r| r.contains(x, y)) {
            if button == Button::Left {
                self.open_overflow(false);
            } else {
                // Its right button: the page where icons are chosen.
                self.open_settings(settings::Section::Taskbar);
            }
            return Some(PointerOutcome::Handled);
        }
        None
    }

    /// The pointer moved with an icon pressed or dragged: whether it took
    /// the move (the screen changed).
    pub(super) fn overflow_move(&mut self, x: i32, y: i32) -> bool {
        if let Some(drag) = &mut self.overflow.drag {
            drag.at = (x, y);
            self.hover = None;
            return true;
        }
        let Some(press) = self.overflow.press.clone() else { return false };
        if (x - press.at.0).abs() <= DRAG && (y - press.at.1).abs() <= DRAG {
            return false;
        }
        // Dragged: its program hears no button up (and no click); the
        // pointer's popup over it closes.
        self.overflow.press = None;
        self.tray_press = None;
        self.tray_popup_clicked = None;
        // (No tip follows it: what it was over is not what is there.)
        self.hover = None;
        if let Some(index) = self.tray_popup.take() {
            if self.tray.get(index).is_some_and(|t| t.own_tip) {
                self.push_tray_event(index, TrayEvent::PopupClose, (x, y));
            }
        }
        let opened = !press.in_grid && self.overflow.open.is_none();
        self.overflow.drag = Some(Moving { at: (x, y), opened, ..press });
        if opened {
            self.open_overflow(false);
        }
        self.overflow.moved = true;
        true
    }

    /// Where a drag at (x, y) would put its icon: Some(true) on the
    /// taskbar, Some(false) behind ^, None back where it was.
    fn drop_target(&self, drag: &Moving, (x, y): (i32, i32)) -> Option<bool> {
        let into_grid = self.overflow_grid().is_some_and(|(r, _)| r.contains(x, y)) || self.chevron_rect().is_some_and(|r| r.contains(x, y));
        let onto_taskbar = y >= self.screen.1 - taskbar_height();
        if into_grid {
            (!drag.in_grid).then_some(false)
        } else if onto_taskbar {
            drag.in_grid.then_some(true)
        } else {
            None
        }
    }

    /// A button let go with an icon dragged: dropped (Some: the shell's).
    /// The right button let go on an icon in the grid closes it after its
    /// program hears it (its menu comes).
    pub(super) fn overflow_up(&mut self, x: i32, y: i32, button: Button) -> Option<PointerOutcome> {
        self.overflow.press = None;
        if let Some(drag) = self.overflow.drag.take() {
            self.tray_press = None;
            if button != Button::Left {
                self.overflow.drag = Some(drag);
                return Some(PointerOutcome::Handled);
            }
            let target = self.drop_target(&drag, (x, y));
            if let Some(promoted) = target {
                self.promote_key(&drag.key, promoted);
            }
            if target.is_some() || drag.opened {
                self.close_overflow();
            }
            self.overflow.moved = true;
            return Some(PointerOutcome::Handled);
        }
        if button == Button::Right && self.tray_press.is_some_and(|(_, b)| b == Button::Right) && self.overflow_grid().is_some_and(|(r, _)| r.contains(x, y)) {
            self.close_overflow();
        }
        None
    }

    // ── The keyboard ─────────────────────────────────────────────────────

    /// A key with the grid open (it has the keyboard), or an icon being
    /// dragged (Esc puts it back).
    pub(super) fn overflow_key(&mut self, key: Key, mods: Mods) -> bool {
        if self.overflow.drag.is_some() {
            if key == Key::Escape {
                let drag = self.overflow.drag.take().expect("dragged");
                if drag.opened {
                    self.close_overflow();
                }
                self.overflow.moved = true;
            }
            return true;
        }
        let Some((_, cells)) = self.overflow_grid() else { return false };
        let items: Vec<Item<usize>> = cells.iter().map(|&(i, r)| Item::new(i, r, Role::Button, self.icon_name(i), "")).collect();
        let keyboard = self.overflow.open.as_ref().is_some_and(|o| o.keyboard);
        let mut focus = self.overflow.open.as_ref().map(|o| o.focus).unwrap_or_default();
        let focused = focus.item(&items).map(|item| (item.id, item.rect));
        let center = |r: Rect| (r.left + r.width() / 2, r.top + r.height() / 2);
        // The menu key or Shift+F10: the icon's WM_CONTEXTMENU.
        if key == Key::Apps || (key == Key::F10 && mods.shift) {
            if let Some((index, rect)) = focused {
                self.close_overflow();
                self.tray_focus = None;
                self.push_tray_event(index, TrayEvent::ContextKey, center(rect));
            }
            return true;
        }
        let act = panel::key(&items, &mut focus, key, mods);
        if let Some(open) = &mut self.overflow.open {
            open.focus = focus;
        }
        match act {
            KeyAct::Close | KeyAct::Back => {
                self.close_overflow();
                self.tray_focus = keyboard.then_some(TrayIcon::Chevron);
            }
            // Enter or Space: NIN_KEYSELECT, and the keyboard is its
            // program's.
            KeyAct::Activate(index) => {
                let at = items.iter().find(|i| i.id == index).map(|i| center(i.rect)).unwrap_or_default();
                self.close_overflow();
                self.tray_focus = None;
                self.push_tray_event(index, TrayEvent::KeySelect, at);
            }
            KeyAct::Moved | KeyAct::Step(..) | KeyAct::Set(..) | KeyAct::Nothing => {}
        }
        true
    }

    /// What an icon is called: its tip's first line.
    pub(super) fn icon_name(&self, index: usize) -> String {
        let tip = self.tray.get(index).map(|t| t.tip.lines().next().unwrap_or("").trim().to_owned()).unwrap_or_default();
        if tip.is_empty() {
            "Notification area icon".to_owned()
        } else {
            tip
        }
    }

    /// What a screen reader says for the grid's icon with the keyboard.
    pub(super) fn overflow_spoken(&self) -> Option<String> {
        let open = self.overflow.open.as_ref()?;
        Some(match open.focus.id {
            Some(index) => {
                let tip = self.tray_tip(TrayIcon::Program(index)).replace('\n', ", ");
                if tip.is_empty() {
                    "Notification area icon".to_owned()
                } else {
                    format!("{tip}, notification area icon")
                }
            }
            None => format!("{NAME}, expanded"),
        })
    }

    /// ^ as a screen reader names it.
    pub(super) fn chevron_spoken(&self) -> String {
        format!("{NAME}, button, {}", if self.overflow_open() { "expanded" } else { "collapsed" })
    }

    /// The grid's icon with the keyboard, its ring shown: its tip and
    /// cell.
    pub(super) fn overflow_focused(&self) -> Option<(String, Rect)> {
        let open = self.overflow.open.as_ref().filter(|o| o.focus.ring)?;
        let index = open.focus.id?;
        let (_, cells) = self.overflow_grid()?;
        let rect = cells.into_iter().find(|(i, _)| *i == index)?.1;
        Some((self.tray_tip(TrayIcon::Program(index)), rect))
    }

    /// Where a tip goes above: the hovered icon's cell in the grid, else
    /// the taskbar (`taskbar_top`).
    pub(super) fn tip_top(&self, taskbar_top: i32) -> i32 {
        let (x, y) = match self.hover {
            Some(at) => at,
            None => return taskbar_top,
        };
        match self.overflow_grid() {
            Some((rect, cells)) if rect.contains(x, y) => cells.into_iter().find(|(_, r)| r.contains(x, y)).map_or(taskbar_top, |(_, r)| r.top),
            _ => taskbar_top,
        }
    }

    // ── Calling attention, the hint, time ────────────────────────────────

    /// Program icon `index` calls for attention (its balloon): behind ^,
    /// ^ lights up once (not again while it is lit).
    pub fn program_icon_attention(&mut self, index: usize) {
        if index < self.tray.len() && !self.on_bar(index) && self.overflow.flash.is_none() && !self.overflow_open() {
            self.overflow.flash = Some(crate::shell::now());
        }
    }

    /// Time passed: ^'s light and the hint go out. Whether the screen
    /// changed.
    pub(super) fn tick_overflow(&mut self, now: Instant) -> bool {
        let mut changed = false;
        if self.overflow.flash.is_some_and(|since| now.duration_since(since) >= FLASH) {
            self.overflow.flash = None;
            changed = true;
        }
        // (The hint waits while a program's notice is up there: its time
        // starts once the notice went.)
        if self.overflow.hint.is_some() && self.notice_up() {
            self.overflow.hint = Some(now);
        } else if self.overflow.hint.is_some_and(|since| now.duration_since(since) >= HINT) {
            self.overflow.hint = None;
            changed = true;
        }
        changed
    }

    /// A program's notice shows (over where the hint goes), or the
    /// notification centre is open there.
    fn notice_up(&self) -> bool {
        !self.notify.board.banners.is_empty() || self.notify.centre.is_some()
    }

    /// Where the hint is: above ^ (not under a program's notice: it waits
    /// for it to go).
    pub(super) fn hint_rect(&self) -> Option<Rect> {
        self.overflow.hint?;
        if self.notice_up() {
            return None;
        }
        let chevron = self.chevron_rect()?;
        let width = HINT_TEXT.iter().map(|l| glyphs::width(l)).max().unwrap_or(0) + 24;
        let height = 16 * HINT_TEXT.len() as i32 + 14;
        let left = (chevron.left + chevron.width() / 2 - 24).clamp(4, (self.screen.0 - width - 4).max(4));
        Some(Rect::sized(left, self.screen.1 - taskbar_height() - 10 - height, width, height))
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    /// ^ on the taskbar: lit while the grid is open or an icon calls.
    pub(super) fn paint_chevron(&self, p: &mut Painter<'_>) {
        let Some(rect) = self.chevron_rect() else { return };
        let s = self.bar_scale();
        let back = rect.inflate(s.px(3), s.px(3));
        if self.overflow.flash.is_some() {
            theme::rounded(p, back, s.px(4), theme::taskbar_flash());
        } else if self.overflow_open() || self.hover_target() == Some(HOVER) {
            theme::rounded(p, back, s.px(4), theme::taskbar_active());
        }
        // An upward chevron, its arms 5 pixels long, 2 thick (at 100 %;
        // each pixel a square of the scale's).
        let (cx, cy) = (rect.left + rect.width() / 2, rect.top + rect.height() / 2 - s.px(2));
        let color = if self.overflow.flash.is_some() { theme::taskbar_flash_line() } else { theme::text() };
        let dot = |p: &mut Painter<'_>, dx: i32, dy: i32| p.fill(Rect::new(cx + s.px(dx), cy + s.px(dy), cx + s.px(dx + 1), cy + s.px(dy + 1)), color);
        for i in 0..=5 {
            for t in 0..2 {
                dot(p, -i, i + t);
                dot(p, i, i + t);
            }
        }
    }

    /// The program icons on the taskbar (not one being dragged from it).
    pub(super) fn paint_bar_icons(&self, p: &mut Painter<'_>) {
        let dragged = self.overflow.drag.as_ref().filter(|d| !d.in_grid).map(|d| d.index);
        for index in (0..self.tray.len()).filter(|&i| self.on_bar(i) && Some(i) != dragged) {
            let rect = self.program_icon_rect(index);
            self.paint_program_icon(p, index, rect.left, rect.top, rect.width());
        }
    }

    fn paint_program_icon(&self, p: &mut Painter<'_>, index: usize, x: i32, y: i32, size: i32) {
        match self.tray.get(index).and_then(|t| Some((t.icon.as_ref()?, t.planes.as_deref()))) {
            Some((icon, planes)) => icons::draw_with_planes(p, icon, planes, x, y, size),
            None => icons::show(p, icons::Art::Program, x, y, size),
        }
    }

    /// The grid, when open: its icons (the one under the pointer lit, a
    /// dragged one's cell empty), lit as a whole when a drag would drop
    /// its icon in it.
    pub(super) fn paint_overflow(&self, p: &mut Painter<'_>) {
        let Some((rect, cells)) = self.overflow_grid() else { return };
        let scale = self.panel_scale();
        panel::frame(p, rect, scale);
        let dragging_in = self.overflow.drag.as_ref().is_some_and(|d| self.drop_target(d, d.at) == Some(false));
        if dragging_in {
            theme::rounded_box(p, rect, scale.px(8), theme::surface(), theme::accent());
        }
        let dragged = self.overflow.drag.as_ref().filter(|d| d.in_grid).map(|d| d.index);
        let hovered = self.hover.and_then(|(x, y)| self.program_icon_at(x, y));
        let size = scale.px(16);
        for (index, cell) in cells {
            if Some(index) == dragged {
                p.outline(cell.inflate(-scale.px(4), -scale.px(4)), theme::border());
                continue;
            }
            if Some(index) == hovered && self.overflow.drag.is_none() {
                theme::rounded(p, cell.inflate(-scale.px(2), -scale.px(2)), scale.px(4), theme::menu_hot());
            }
            self.paint_program_icon(p, index, cell.left + (cell.width() - size) / 2, cell.top + (cell.height() - size) / 2, size);
        }
    }

    /// Over everything else: the icon being dragged, under the pointer,
    /// and the first-run hint.
    /// Whether something of it is over the screen above the taskbar: its
    /// grid, an icon dragged, the first-run hint.
    pub(super) fn overflow_above(&self) -> bool {
        self.overflow.open.is_some() || self.overflow.drag.is_some() || self.overflow.hint.is_some()
    }

    pub(super) fn paint_overflow_over(&self, p: &mut Painter<'_>) {
        if let Some(drag) = &self.overflow.drag {
            self.paint_program_icon(p, drag.index, drag.at.0 - 8, drag.at.1 - 8, 16);
            // Where it would go: the taskbar's notification area lit.
            if self.drop_target(drag, drag.at) == Some(true) {
                p.outline(self.tray_rect(), theme::accent());
            }
        }
        if let Some(rect) = self.hint_rect() {
            theme::rounded_box(p, rect, 6, theme::raised(), theme::accent());
            for (n, line) in HINT_TEXT.iter().enumerate() {
                p.utext(rect.left + 12, rect.top + 7 + 16 * n as i32, line, theme::text(), false);
            }
            // Pointing down at ^.
            if let Some(chevron) = self.chevron_rect() {
                let cx = chevron.left + chevron.width() / 2;
                for i in 0..5 {
                    p.fill(Rect::sized(cx - 4 + i, rect.bottom + i, 9 - 2 * i, 1), theme::accent());
                }
            }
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

    #[test]
    fn the_grid_is_square_ish_and_five_wide_at_most() {
        let shape = |n: usize| (columns(n), n.max(1).div_ceil(columns(n)));
        assert_eq!(shape(0), (1, 1));
        assert_eq!(shape(1), (1, 1));
        assert_eq!(shape(2), (2, 1));
        assert_eq!(shape(4), (2, 2));
        assert_eq!(shape(5), (3, 2));
        assert_eq!(shape(9), (3, 3));
        assert_eq!(shape(10), (4, 3));
        assert_eq!(shape(30), (5, 6));
    }

    #[test]
    fn the_grid_sits_above_the_button_and_stays_on_the_screen() {
        let screen = (1024, 700);
        let chevron = Rect::sized(800, 680, 16, 16);
        let (rect, cells) = grid(5, chevron, screen, 40, Scale::NORMAL);
        // Three wide, two high, above the taskbar, centred on ^.
        assert_eq!((rect.width(), rect.height()), (3 * CELL + 2 * PAD, 2 * CELL + 2 * PAD));
        assert_eq!(rect.bottom, 700 - 40 - panel::MARGIN);
        assert_eq!(rect.left + rect.width() / 2, 808);
        assert_eq!(cells.len(), 5);
        assert_eq!(cells[3], Rect::sized(rect.left + PAD, rect.top + PAD + CELL, CELL, CELL), "row by row");
        assert!(cells.iter().all(|c| rect.contains(c.left, c.top) && rect.contains(c.right - 1, c.bottom - 1)));
        // At the screen's edge it is moved onto it; at 150 % it grows.
        let (rect, _) = grid(25, Rect::sized(1010, 680, 16, 16), screen, 40, Scale::NORMAL);
        assert_eq!(rect.right, 1024 - panel::MARGIN);
        let (big, cells) = grid(1, chevron, screen, 40, Scale(150));
        assert_eq!(cells[0].width(), 48);
        assert_eq!(big.width(), 48 + 2 * 9);
    }
}
