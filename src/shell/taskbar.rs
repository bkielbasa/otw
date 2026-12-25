//! Settings → Taskbar (#500): where the taskbar's buttons sit (centred,
//! the default, or from the left, #1797), then which programs'
//! notification-area icons show on the taskbar. "Always show all icons
//! on the taskbar" first;
//! then "Other system tray icons", as Windows 11 calls them: every
//! program that ever showed an icon (running or not), each with a switch,
//! On on the taskbar, Off behind ^ (`overflow`, kept by
//! `notify_settings`).
//!
//! Keys: Tab and Shift+Tab go through the alignment and the switches;
//! Space or Enter turns the one with the keyboard (Left and Right pick an
//! alignment); Up and Down are the window's (the sections), as on the
//! other pages.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::Draw;

use super::icons::{self, Art};
use super::notify_settings::{file_name, Store};
use super::panel::{self, Scale};
use super::{fit, Key, Mods, Shell};
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::Painter;

const ROW: i32 = 40;
const SWITCH_W: i32 = 120;
/// The focus of the first row's switch (0 is the alignment, 1 "show
/// all").
const FIRST_ROW: usize = 2;

/// A program's icon, as the page lists it.
#[derive(Clone, Debug)]
pub struct Row {
    /// Its kept choice's key.
    pub key: String,
    /// The program's file name ("TRAYW.EXE").
    pub name: String,
    /// Its tip (now, or when first seen) and where the program is.
    pub detail: String,
    pub promoted: bool,
    /// Its picture, while it runs (with its planes, #2141).
    pub icon: Option<icons::Shown>,
}

/// What the page asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    ShowAll(bool),
    Promote { key: String, on: bool },
    /// The buttons centred (`true`) or from the left (#1797).
    Align(bool),
}

pub struct Page {
    pub rect: Rect,
    /// The taskbar's buttons are centred (else from the left).
    pub centred: bool,
    pub show_all: bool,
    pub rows: Vec<Row>,
    /// What has the keyboard: 0 the alignment, 1 the "show all" switch,
    /// then each row's.
    pub focus: usize,
    /// The first row shown (the list scrolls to keep the focus in view).
    pub scroll: usize,
}

impl Page {
    pub fn new(rect: Rect, centred: bool, show_all: bool, rows: Vec<Row>) -> Self {
        Self { rect, centred, show_all, rows, focus: 0, scroll: 0 }
    }

    /// The page's state again (the focus stays on the same row).
    pub fn replace(&mut self, centred: bool, show_all: bool, rows: Vec<Row>) {
        let focused = self.focus.checked_sub(FIRST_ROW).and_then(|i| self.rows.get(i)).map(|r| r.key.clone());
        self.centred = centred;
        self.show_all = show_all;
        self.rows = rows;
        if let Some(key) = focused {
            self.focus = self.rows.iter().position(|r| r.key == key).map_or(1, |i| i + FIRST_ROW);
        }
        self.focus = self.focus.min(self.rows.len() + 1);
        self.keep_in_view();
    }

    /// The alignment's two halves: centred, then left.
    pub fn alignment_rects(&self) -> (Rect, Rect) {
        let r = Rect::sized(self.rect.right - 18 - SWITCH_W, self.rect.top + 54, SWITCH_W, 24);
        let mid = r.left + r.width() / 2;
        (Rect::new(r.left, r.top, mid, r.bottom), Rect::new(mid, r.top, r.right, r.bottom))
    }

    /// The "Always show all icons on the taskbar" switch.
    pub fn show_all_rect(&self) -> Rect {
        Rect::sized(self.rect.right - 18 - SWITCH_W, self.rect.top + 54 + ROW, SWITCH_W, 24)
    }

    fn first_row_top(&self) -> i32 {
        self.rect.top + 14 + 130 + ROW
    }

    /// How many rows fit.
    pub fn visible(&self) -> usize {
        ((self.rect.bottom - 8 - self.first_row_top()) / ROW).max(1) as usize
    }

    /// Row `index`'s place, if it is in view.
    pub fn row_rect(&self, index: usize) -> Option<Rect> {
        let shown = index.checked_sub(self.scroll).filter(|&n| n < self.visible())?;
        Some(Rect::sized(self.rect.left + 18, self.first_row_top() + shown as i32 * ROW, self.rect.width() - 36, ROW - 4))
    }

    /// Row `index`'s switch, if it is in view.
    pub fn switch_rect(&self, index: usize) -> Option<Rect> {
        let row = self.row_rect(index)?;
        Some(Rect::sized(row.right - SWITCH_W, row.top + (row.height() - 24) / 2, SWITCH_W, 24))
    }

    fn keep_in_view(&mut self) {
        if let Some(row) = self.focus.checked_sub(FIRST_ROW) {
            if row < self.scroll {
                self.scroll = row;
            } else if row >= self.scroll + self.visible() {
                self.scroll = row + 1 - self.visible();
            }
        }
        self.scroll = self.scroll.min(self.rows.len().saturating_sub(self.visible()));
    }

    /// Switch `focus` (0: the alignment, 1: show all) turned.
    fn turn(&self, focus: usize) -> Outcome {
        match focus.checked_sub(FIRST_ROW) {
            None if focus == 0 => Outcome::Align(!self.centred),
            None => Outcome::ShowAll(!self.show_all),
            Some(row) => match self.rows.get(row) {
                // (Every icon shows anyway: the switches wait.)
                Some(r) if !self.show_all => Outcome::Promote { key: r.key.clone(), on: !r.promoted },
                _ => Outcome::Nothing,
            },
        }
    }

    pub fn click(&mut self, x: i32, y: i32) -> Outcome {
        let (centre, left) = self.alignment_rects();
        for (half, centred) in [(centre, true), (left, false)] {
            if half.contains(x, y) {
                self.focus = 0;
                return if centred == self.centred { Outcome::Redraw } else { Outcome::Align(centred) };
            }
        }
        if self.show_all_rect().contains(x, y) {
            self.focus = 1;
            return self.turn(1);
        }
        for index in self.scroll..self.rows.len() {
            if self.row_rect(index).is_some_and(|r| r.contains(x, y)) {
                self.focus = index + FIRST_ROW;
                return if self.switch_rect(index).is_some_and(|r| r.contains(x, y)) { self.turn(index + FIRST_ROW) } else { Outcome::Redraw };
            }
        }
        Outcome::Nothing
    }

    pub fn key(&mut self, key: Key, mods: Mods) -> Outcome {
        let count = self.rows.len() + FIRST_ROW;
        match key {
            Key::Left | Key::Right if self.focus == 0 => {
                let centred = key == Key::Left;
                if centred == self.centred { Outcome::Nothing } else { Outcome::Align(centred) }
            }
            Key::Tab => {
                self.focus = if mods.shift { (self.focus + count - 1) % count } else { (self.focus + 1) % count };
                self.keep_in_view();
                Outcome::Redraw
            }
            Key::Char(' ') | Key::Enter => self.turn(self.focus),
            Key::Home | Key::End => {
                self.focus = if key == Key::Home { 0 } else { count - 1 };
                self.keep_in_view();
                Outcome::Redraw
            }
            _ => Outcome::Nothing,
        }
    }

    /// What a screen reader says for what has the keyboard.
    pub fn spoken(&self) -> String {
        match self.focus.checked_sub(FIRST_ROW).and_then(|i| self.rows.get(i)) {
            None if self.focus == 0 => format!("Taskbar alignment, {}", if self.centred { "Centre" } else { "Left" }),
            None => format!("Always show all icons on the taskbar, switch, {}", on_off(self.show_all)),
            Some(row) => format!("{}, {}, switch, {}{}", row.name, row.detail, on_off(row.promoted || self.show_all), if self.show_all { ", unavailable" } else { "" }),
        }
    }

    pub fn paint(&self, p: &mut Painter<'_>) {
        let r = self.rect;
        p.fill(r, theme::surface());
        let (left, top) = (r.left + 18, r.top + 14);
        let width = r.right - 18 - left;
        p.utext(left, top, "Taskbar", theme::text(), true);
        p.utext(left, top + 18, &fit("Where its buttons sit, and which programs' icons show in the notification area.", width), theme::text_dim(), false);
        // The alignment: two halves, the one chosen lit.
        let (centre, left_half) = self.alignment_rects();
        p.utext(left, centre.top + 5, &fit("Taskbar alignment", centre.left - 10 - left), theme::text(), false);
        let whole = Rect::new(centre.left, centre.top, left_half.right, centre.bottom);
        theme::rounded_box(p, whole, 4, theme::raised(), theme::border());
        for (half, centred, label) in [(centre, true, "Centre"), (left_half, false, "Left")] {
            if centred == self.centred {
                theme::rounded(p, half.inflate(-2, -2), 3, theme::accent_strong());
            }
            let colour = if centred == self.centred { theme::on_accent() } else { theme::text() };
            p.utext(half.left + (half.width() - crate::shell::glyphs::width(label)) / 2, half.top + 5, label, colour, false);
        }
        if self.focus == 0 {
            panel::ring(p, whole, Scale::NORMAL);
        }
        let all = self.show_all_rect();
        p.utext(left, all.top + 5, &fit("Always show all icons on the taskbar", all.left - 10 - left), theme::text(), false);
        panel::switch(p, all, self.show_all, true, on_off(self.show_all), Scale::NORMAL);
        if self.focus == 1 {
            panel::ring(p, all, Scale::NORMAL);
        }
        p.utext(left, top + 84 + ROW, "Other system tray icons", theme::text(), true);
        let note = if self.show_all { "Every icon shows on the taskbar while the switch above is on." } else { "On: the icon shows on the taskbar. Off: it waits behind ^ (show hidden icons)." };
        p.utext(left, top + 102 + ROW, &fit(note, width), theme::text_dim(), false);
        if self.rows.is_empty() {
            p.utext(left, self.first_row_top() + 4, &fit("No program has shown an icon in the notification area yet.", width), theme::text_dim(), false);
            return;
        }
        for (index, row) in self.rows.iter().enumerate() {
            let (Some(rect), Some(switch)) = (self.row_rect(index), self.switch_rect(index)) else { continue };
            let icon = row.icon.clone().map_or(icons::Picture::Art(Art::Program), icons::Picture::of_shown);
            icon.draw(p, rect.left + 4, rect.top + (rect.height() - 16) / 2, 16);
            let text_w = switch.left - 10 - (rect.left + 30);
            let color = if self.show_all { theme::text_dim() } else { theme::text() };
            p.utext(rect.left + 30, rect.top + 2, &fit(&row.name, text_w), color, false);
            p.utext(rect.left + 30, rect.top + 19, &fit(&row.detail, text_w), theme::text_dim(), false);
            panel::switch(p, switch, row.promoted || self.show_all, !self.show_all, on_off(row.promoted || self.show_all), Scale::NORMAL);
            if self.focus == index + FIRST_ROW {
                panel::ring(p, switch, Scale::NORMAL);
            }
        }
        if self.scroll + self.visible() < self.rows.len() {
            let more = format!("{} more (Tab goes on)", self.rows.len() - self.scroll - self.visible());
            p.utext(left, r.bottom - 20, &more, theme::text_dim(), false);
        }
    }
}

fn on_off(on: bool) -> &'static str {
    if on {
        "On"
    } else {
        "Off"
    }
}

impl Shell {
    /// Every program icon ever seen, with its choice, for the page: the
    /// running ones' tips and pictures as they are now.
    fn taskbar_rows(&self) -> Vec<Row> {
        let settings = Store::new(&self.user_key()).load();
        // Programs with more than one icon.
        let shared = |exe: &str| settings.iter().filter(|s| super::notify_settings::normal_path(&s.exe) == super::notify_settings::normal_path(exe)).count() > 1;
        let mut rows: Vec<Row> = settings
            .iter()
            .cloned()
            .map(|s| {
                let running = (0..self.tray.len()).find(|&i| self.overflow.keys.get(i).and_then(|k| k.as_deref()) == Some(s.key.as_str()));
                let tip = running.map(|i| self.tray[i].tip.lines().next().unwrap_or("").to_owned()).filter(|t| !t.is_empty()).unwrap_or(s.tip.clone());
                let detail = if tip.is_empty() { s.exe.clone() } else { format!("{tip} ({})", s.exe) };
                let name = match s.guid {
                    _ if !shared(&s.exe) => file_name(&s.exe).to_owned(),
                    Some(guid) => format!("{}, icon {}", file_name(&s.exe), &super::notify_settings::guid_text(&guid)[1..9]),
                    None => format!("{}, icon {}", file_name(&s.exe), s.id),
                };
                Row { key: s.key, name, detail, promoted: s.promoted, icon: running.and_then(|i| Some(icons::Shown { image: self.tray[i].icon.clone()?, planes: self.tray[i].planes.clone() })) }
            })
            .collect();
        // By name, as Windows lists them; a program with several icons
        // has each named by its number.
        rows.sort_by_cached_key(|r| (crate::win32::collate::sort_key(&r.name), crate::win32::collate::sort_key(&r.detail)));
        rows
    }

    /// The Taskbar page, made when first shown.
    pub(super) fn show_taskbar(&mut self) {
        let (centred, show_all, rows) = (self.taskbar_centred(), self.overflow.show_all, self.taskbar_rows());
        let Some(window) = self.settings.as_mut() else { return };
        match &mut window.taskbar {
            Some(page) => page.replace(centred, show_all, rows),
            None => window.taskbar = Some(Page::new(window.content_rect(), centred, show_all, rows)),
        }
    }

    /// The icons or the choices changed: the page, if open, shows them.
    pub(super) fn refresh_taskbar_page(&mut self) {
        if self.settings.as_ref().is_some_and(|w| w.taskbar.is_some()) {
            self.show_taskbar();
        }
    }

    /// What the Taskbar page asked for.
    pub(super) fn taskbar_outcome(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Nothing | Outcome::Redraw => {}
            Outcome::ShowAll(all) => self.set_show_all_icons(all),
            Outcome::Promote { key, on } => self.promote_key(&key, on),
            Outcome::Align(centred) => {
                self.set_taskbar_centred(centred);
                self.show_taskbar();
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

    fn row(key: &str, promoted: bool) -> Row {
        Row { key: key.into(), name: format!("{key}.EXE"), detail: "Tip (C:\\X.EXE)".into(), promoted, icon: None }
    }

    fn page(count: usize) -> Page {
        Page::new(Rect::sized(200, 50, 600, 400), true, false, (0..count).map(|i| row(&format!("{i}"), i == 1)).collect())
    }

    fn center(r: Rect) -> (i32, i32) {
        (r.left + r.width() / 2, r.top + r.height() / 2)
    }

    #[test]
    fn a_switch_clicked_or_turned_by_the_keyboard_asks_for_its_icon() {
        let mut page = page(3);
        let (x, y) = center(page.switch_rect(0).unwrap());
        assert_eq!(page.click(x, y), Outcome::Promote { key: "0".into(), on: true });
        let (x, y) = center(page.switch_rect(1).unwrap());
        assert_eq!(page.click(x, y), Outcome::Promote { key: "1".into(), on: false });
        assert_eq!(page.focus, 3, "after the alignment and the switch showing all");
        // The keyboard: Tab through the switches, round; Space turns one.
        page.focus = 1;
        assert_eq!(page.spoken(), "Always show all icons on the taskbar, switch, Off");
        assert_eq!(page.key(Key::Char(' '), Mods::default()), Outcome::ShowAll(true));
        page.key(Key::Tab, Mods::default());
        assert_eq!(page.spoken(), "0.EXE, Tip (C:\\X.EXE), switch, Off");
        assert_eq!(page.key(Key::Enter, Mods::default()), Outcome::Promote { key: "0".into(), on: true });
        for _ in 0..3 {
            page.key(Key::Tab, Mods { shift: true, ..Mods::default() });
        }
        assert_eq!(page.focus, 4, "round to the last");
        // With every icon shown, the rows' switches wait.
        let (x, y) = center(page.show_all_rect());
        assert_eq!(page.click(x, y), Outcome::ShowAll(true));
        page.replace(true, true, page.rows.clone());
        let (x, y) = center(page.switch_rect(0).unwrap());
        assert_eq!(page.click(x, y), Outcome::Nothing);
        assert!(page.spoken().ends_with("switch, On, unavailable"));
    }

    #[test]
    fn the_alignment_is_picked_by_its_halves_or_by_the_arrows() {
        let mut page = page(2);
        let (centre, left) = page.alignment_rects();
        assert!(centre.right <= left.left && left.right <= page.rect.right && centre.bottom <= page.show_all_rect().top);
        // The half chosen asks for nothing again; the other one does.
        assert_eq!(page.click(center(centre).0, center(centre).1), Outcome::Redraw);
        assert_eq!(page.click(center(left).0, center(left).1), Outcome::Align(false));
        assert_eq!((page.focus, page.spoken().as_str()), (0, "Taskbar alignment, Centre"));
        assert_eq!(page.key(Key::Right, Mods::default()), Outcome::Align(false));
        assert_eq!(page.key(Key::Char(' '), Mods::default()), Outcome::Align(false));
        page.replace(false, false, page.rows.clone());
        assert_eq!(page.spoken(), "Taskbar alignment, Left");
        assert_eq!(page.key(Key::Right, Mods::default()), Outcome::Nothing);
        assert_eq!(page.key(Key::Left, Mods::default()), Outcome::Align(true));
        // The rows sit below both.
        assert!(page.row_rect(0).unwrap().top > page.show_all_rect().bottom);
    }

    #[test]
    fn a_long_list_scrolls_to_keep_the_focus_in_view_and_keeps_it_on_its_row() {
        let mut page = page(30);
        let visible = page.visible();
        assert!(visible < 30);
        page.key(Key::End, Mods::default());
        assert_eq!(page.focus, 31);
        assert!(page.row_rect(29).is_some() && page.row_rect(0).is_none());
        page.key(Key::Tab, Mods::default());
        assert_eq!((page.focus, page.scroll), (0, 30 - visible), "the alignment at the top keeps the list where it was");
        page.key(Key::Tab, Mods::default());
        page.key(Key::Tab, Mods::default());
        assert!(page.row_rect(0).is_some());
        // The list changes under it: the focus stays on its row.
        page.focus = 4;
        let mut rows = page.rows.clone();
        rows.insert(0, row("new", false));
        page.replace(true, false, rows);
        assert_eq!(page.focus, 5);
    }
}
