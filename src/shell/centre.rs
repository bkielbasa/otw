//! The notification centre (#499): the panel the bell by the clock opens
//! (or Win+N), on the notification area's shared panel (`panel`), so it
//! places, takes the keys, closes and speaks as every panel does.
//!
//! It lists the notices that came (`notice::Board`), newest first,
//! grouped by sender; each group can be collapsed and cleared, each notice
//! used (a click, Enter), cleared (its ×, Delete) or answered with its
//! buttons; "Clear all" clears the list. Below: do not disturb's switch
//! (saying why it is on when it came on by itself) and the way to the
//! Notifications page of Settings. A list taller than the screen scrolls
//! (the wheel, or the keyboard moving to what is out of sight).
//!
//! The centre changes nothing itself: what the user asks becomes an
//! [`Outcome`] for the shell. Layout and keys are functions of a
//! [`View`] of the board; drawing is last.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::banner;
use super::icons;
use super::notice::{self, App, Notice};
use super::panel::{self, Focus, Item, KeyAct, Point, Role, Scale, TEXT};
use super::{Key, Mods};
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::Painter;

// Sizes at 100 %.
pub const WIDTH: i32 = 384;
const PAD: i32 = 12;
const HEADER_H: i32 = 40;
const GROUP_H: i32 = 32;
const ROW_PAD: i32 = 8;
const LINE: i32 = 18;
const CLOSE: i32 = 24;
const BUTTON_H: i32 = 28;
const GAP: i32 = 8;
const FOOTER_H: i32 = 104;
const ICON: i32 = 16;
/// How far one notch of the wheel scrolls.
const WHEEL: i32 = 48;

/// The centre's parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Id {
    ClearAll,
    /// Group `n`'s heading: collapses and opens it.
    Group(u16),
    /// Group `n`'s "clear".
    ClearGroup(u16),
    /// A notice: using it.
    Notice(u64),
    /// Its ×.
    Clear(u64),
    /// Its `n`th button.
    Choice(u64, u8),
    /// Do not disturb's switch.
    Dnd,
    /// The Notifications page of Settings.
    Settings,
    /// Text (the title, "no notifications"): read, never focused.
    Text(u8),
}

/// What the user asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    Close,
    /// Use notice `id`.
    Click(u64),
    /// Its button `n`.
    Choose(u64, usize),
    Clear(u64),
    ClearApp(String),
    ClearAll,
    /// Turn do not disturb on or off.
    Dnd(bool),
    /// Open the Notifications page of Settings.
    Settings,
}

/// The board as the centre shows it.
#[derive(Clone, Debug, Default)]
pub struct View {
    pub groups: Vec<(App, Vec<Notice>)>,
    /// Do not disturb is on (by hand: the switch; by itself: said why).
    pub dnd: bool,
    /// Its state in words ("Off", "On until 07:00").
    pub dnd_words: String,
    /// Now (Unix seconds), for how long ago each came.
    pub now: i64,
}

impl View {
    pub fn of(board: &notice::Board, dnd: bool, dnd_words: String, now: i64) -> Self {
        let groups = board.groups().into_iter().map(|(app, list)| (app, list.into_iter().cloned().collect())).collect();
        Self { groups, dnd, dnd_words, now }
    }

    pub fn count(&self) -> usize {
        self.groups.iter().map(|(_, list)| list.len()).sum()
    }
}

/// The open centre.
#[derive(Clone, Debug)]
pub struct Centre {
    /// The bell (it stays right-aligned to it).
    pub anchor: Rect,
    pub screen: (i32, i32),
    pub taskbar: i32,
    pub scale: Scale,
    pub rect: Rect,
    pub focus: Focus<Id>,
    pub hot: Option<Id>,
    /// The senders whose groups are collapsed.
    pub collapsed: Vec<String>,
    /// How far the list is scrolled.
    pub scroll: i32,
}

impl Centre {
    /// Open for the bell `anchor`; `keyboard`: the first part has the
    /// focus, shown.
    pub fn open(view: &View, anchor: Rect, screen: (i32, i32), taskbar: i32, scale: Scale, keyboard: bool) -> Self {
        let mut centre = Self { anchor, screen, taskbar, scale, rect: Rect::sized(0, 0, 1, 1), focus: Focus::default(), hot: None, collapsed: Vec::new(), scroll: 0 };
        centre.place(view);
        if keyboard {
            centre.focus = Focus::first(&centre.all_items(view));
        }
        centre
    }

    /// Put the panel where its size goes (after the list changed).
    pub fn place(&mut self, view: &View) {
        let width = self.scale.px(WIDTH);
        let (_, list_h) = self.list_layout(view, Rect::sized(0, 0, width, i32::MAX / 4), 0);
        let s = self.scale;
        let height = s.px(HEADER_H) + list_h + s.px(FOOTER_H);
        self.rect = panel::place(self.anchor, (width, height), self.screen, self.taskbar, s);
        self.scroll = self.scroll.clamp(0, self.max_scroll(view));
        let items = self.all_items(view);
        self.focus.settle(&items);
        self.hot = self.hot.filter(|h| items.iter().any(|i| i.id == *h));
    }

    /// Where the list is shown (between the heading and the footer).
    pub fn list_rect(&self) -> Rect {
        let s = self.scale;
        Rect::new(self.rect.left, self.rect.top + s.px(HEADER_H), self.rect.right, (self.rect.bottom - s.px(FOOTER_H)).max(self.rect.top + s.px(HEADER_H)))
    }

    fn max_scroll(&self, view: &View) -> i32 {
        let (_, list_h) = self.list_layout(view, Rect::sized(0, 0, self.rect.width(), i32::MAX / 4), 0);
        (list_h - self.list_rect().height()).max(0)
    }

    /// The list's parts, laid out from `area`'s top, scrolled by `scroll`,
    /// and the height they take.
    fn list_layout(&self, view: &View, area: Rect, scroll: i32) -> (Vec<Item<Id>>, i32) {
        let s = self.scale;
        let (left, right) = (area.left + s.px(PAD), area.right - s.px(PAD));
        let top = area.top - scroll;
        let mut y = top;
        let mut items = Vec::new();
        if view.groups.is_empty() {
            items.push(Item::new(Id::Text(1), Rect::sized(left, y + s.px(8), right - left, s.px(LINE)), Role::Text, "No new notifications", ""));
            return (items, s.px(8 + LINE + 16));
        }
        for (g, (app, list)) in view.groups.iter().enumerate() {
            let g = g as u16;
            let collapsed = self.collapsed.contains(&app.id);
            let close = s.px(CLOSE);
            let head = Rect::sized(left, y, right - left - close - s.px(4), s.px(GROUP_H));
            let count = list.len();
            let state = format!("{count} {}, {}", if count == 1 { "notification" } else { "notifications" }, if collapsed { "collapsed" } else { "expanded" });
            items.push(Item::new(Id::Group(g), head, Role::Button, app.name.clone(), state));
            items.push(Item::new(Id::ClearGroup(g), Rect::sized(right - close, y + (s.px(GROUP_H) - close) / 2, close, close), Role::Button, format!("Clear {} notifications", app.name), ""));
            y += s.px(GROUP_H);
            if collapsed {
                continue;
            }
            for n in list {
                let h = row_height(n, right - left, s);
                let row = Rect::sized(left, y, right - left, h);
                let (title, text) = n.lines();
                let mut name = title.to_owned();
                if !text.is_empty() {
                    name.push_str(". ");
                    name.push_str(text);
                }
                items.push(Item::new(Id::Notice(n.id), row, Role::Button, name, notice::age(n.arrived, view.now)));
                items.push(Item::new(Id::Clear(n.id), Rect::sized(row.right - s.px(ROW_PAD / 2) - close, row.top + s.px(ROW_PAD / 2), close, close), Role::Button, "Clear", ""));
                if !n.choices.is_empty() {
                    let (text_left, width) = row_text(row, s);
                    let count = n.choices.len() as i32;
                    let gap = s.px(GAP);
                    let w = (width - gap * (count - 1)) / count;
                    let bt = row.bottom - s.px(ROW_PAD) - s.px(BUTTON_H);
                    for (i, c) in n.choices.iter().enumerate() {
                        items.push(Item::new(Id::Choice(n.id, i as u8), Rect::sized(text_left + i as i32 * (w + gap), bt, w, s.px(BUTTON_H)), Role::Button, c.label.clone(), ""));
                    }
                }
                y += h + s.px(4);
            }
            y += s.px(4);
        }
        (items, y - top + s.px(4))
    }

    /// All the parts, those scrolled out of sight too (the keyboard goes
    /// through them all; the list scrolls to the one it is on).
    pub fn all_items(&self, view: &View) -> Vec<Item<Id>> {
        let s = self.scale;
        let r = self.rect;
        let (left, right) = (r.left + s.px(PAD), r.right - s.px(PAD));
        let mut items = Vec::new();
        let header = Rect::new(left, r.top, right, r.top + s.px(HEADER_H));
        let title_w = panel::width("Notifications", true, 16, s);
        items.push(Item::new(Id::Text(0), Rect::sized(left, header.top, title_w, header.height()), Role::Text, "Notifications", format!("{}", view.count())));
        if view.count() > 0 {
            let w = panel::link_width("Clear all", s);
            items.push(Item::new(Id::ClearAll, Rect::sized(right - w, header.top + (header.height() - s.px(28)) / 2, w, s.px(28)), Role::Link, "Clear all", ""));
        }
        let (list, _) = self.list_layout(view, self.list_rect(), self.scroll);
        items.extend(list);
        let footer = Rect::new(r.left, r.bottom - s.px(FOOTER_H), r.right, r.bottom);
        let dnd = Rect::sized(left, footer.top + s.px(8), right - left, s.px(32));
        items.push(Item::new(Id::Dnd, dnd, Role::Switch, "Do not disturb", view.dnd_words.clone()));
        let w = panel::link_width("Notification settings", s);
        items.push(Item::new(Id::Settings, Rect::sized(left, dnd.bottom + s.px(LINE + 6), w, s.px(28)), Role::Link, "Notification settings", ""));
        items
    }

    /// The parts in sight (those of the list scrolled out are left out).
    pub fn items(&self, view: &View) -> Vec<Item<Id>> {
        let list = self.list_rect();
        self.all_items(view).into_iter().filter(|i| !in_list(i.id) || (i.rect.top >= list.top && i.rect.bottom <= list.bottom)).collect()
    }

    /// Scroll so that the focused part is in sight.
    fn show_focus(&mut self, view: &View) {
        let Some(item) = self.focus.item(&self.all_items(view)).cloned() else { return };
        if !in_list(item.id) {
            return;
        }
        let list = self.list_rect();
        if item.rect.top < list.top {
            self.scroll -= list.top - item.rect.top;
        } else if item.rect.bottom > list.bottom {
            self.scroll += item.rect.bottom - list.bottom;
        }
        self.scroll = self.scroll.clamp(0, self.max_scroll(view));
    }

    // ── Behaviour ────────────────────────────────────────────────────────

    pub fn activate(&mut self, view: &View, id: Id) -> Outcome {
        match id {
            Id::ClearAll => Outcome::ClearAll,
            Id::Group(g) => {
                let Some((app, _)) = view.groups.get(g as usize) else { return Outcome::Nothing };
                if let Some(at) = self.collapsed.iter().position(|a| *a == app.id) {
                    self.collapsed.remove(at);
                } else {
                    self.collapsed.push(app.id.clone());
                }
                self.place(view);
                Outcome::Redraw
            }
            Id::ClearGroup(g) => view.groups.get(g as usize).map_or(Outcome::Nothing, |(app, _)| Outcome::ClearApp(app.id.clone())),
            Id::Notice(n) => Outcome::Click(n),
            Id::Clear(n) => Outcome::Clear(n),
            Id::Choice(n, i) => Outcome::Choose(n, i as usize),
            Id::Dnd => Outcome::Dnd(!view.dnd),
            Id::Settings => Outcome::Settings,
            Id::Text(_) => Outcome::Nothing,
        }
    }

    /// A press of the left button at (x, y).
    pub fn press(&mut self, view: &View, x: i32, y: i32) -> Outcome {
        let items = self.items(view);
        // A button or × on a notice before the notice itself.
        let id = items.iter().find(|i| i.role.focusable() && i.rect.contains(x, y) && !matches!(i.id, Id::Notice(_))).or_else(|| items.iter().find(|i| i.role.focusable() && i.rect.contains(x, y))).map(|i| i.id);
        let Some(id) = id else { return Outcome::Nothing };
        self.focus = Focus { id: Some(id), ring: false };
        self.activate(view, id)
    }

    /// The pointer at (x, y). Whether what is under it changed.
    pub fn hover(&mut self, view: &View, x: i32, y: i32) -> bool {
        let items = self.items(view);
        let hot = if self.rect.contains(x, y) {
            items.iter().find(|i| i.role.focusable() && i.rect.contains(x, y) && !matches!(i.id, Id::Notice(_))).or_else(|| items.iter().find(|i| i.role.focusable() && i.rect.contains(x, y))).map(|i| i.id)
        } else {
            None
        };
        core::mem::replace(&mut self.hot, hot) != hot
    }

    /// The wheel over the list. Whether it scrolled.
    pub fn wheel(&mut self, view: &View, x: i32, y: i32, lines: i32) -> bool {
        if !self.rect.contains(x, y) {
            return false;
        }
        let before = self.scroll;
        self.scroll = (self.scroll - lines * self.scale.px(WHEEL)).clamp(0, self.max_scroll(view));
        before != self.scroll
    }

    /// A key (the centre has the keyboard): as every panel, and Delete
    /// clears the notice the focus is on.
    pub fn key(&mut self, view: &View, key: Key, mods: Mods) -> Outcome {
        let items = self.all_items(view);
        if key == Key::Delete {
            return match self.focus.id {
                Some(Id::Notice(n) | Id::Clear(n) | Id::Choice(n, _)) => {
                    self.focus_after(&items, n);
                    Outcome::Clear(n)
                }
                Some(Id::Group(g) | Id::ClearGroup(g)) => self.activate(view, Id::ClearGroup(g)),
                _ => Outcome::Nothing,
            };
        }
        let outcome = match panel::key(&items, &mut self.focus, key, mods) {
            KeyAct::Nothing => Outcome::Nothing,
            KeyAct::Moved => Outcome::Redraw,
            KeyAct::Close => Outcome::Close,
            KeyAct::Back => Outcome::Nothing,
            KeyAct::Activate(id) => {
                if let Id::Clear(n) = id {
                    self.focus_after(&items, n);
                }
                self.activate(view, id)
            }
            KeyAct::Step(..) | KeyAct::Set(..) => Outcome::Nothing,
        };
        self.show_focus(view);
        outcome
    }

    /// Notice `n` is being cleared with the keyboard: the focus goes to
    /// the notice after it (before it, if it was the last), as in a list
    /// one deletes from; with none left, where the centre puts it.
    fn focus_after(&mut self, items: &[Item<Id>], n: u64) {
        let notices: Vec<u64> = items.iter().filter_map(|i| if let Id::Notice(id) = i.id { Some(id) } else { None }).collect();
        let Some(at) = notices.iter().position(|&id| id == n) else { return };
        let next = notices.get(at + 1).or_else(|| at.checked_sub(1).and_then(|before| notices.get(before)));
        if let Some(&next) = next {
            self.focus.id = Some(Id::Notice(next));
        }
    }

    /// What a screen reader says for the part with the keyboard.
    pub fn spoken(&self, view: &View) -> Option<String> {
        let items = self.all_items(view);
        self.focus.item(&items).map(panel::describe)
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    pub fn paint(&self, p: &mut Painter<'_>, view: &View) {
        let s = self.scale;
        panel::frame(p, self.rect, s);
        let items = self.items(view);
        let list = self.list_rect();
        p.hline(self.rect.left + 1, self.rect.right - 1, list.top, theme::border());
        p.hline(self.rect.left + 1, self.rect.right - 1, list.bottom, theme::border());
        // A notice the list's edge cuts (a screenshot's is tall, #504) is
        // drawn cut there, its buttons with it, rather than left a gap.
        let cut_ids: Vec<u64> = self
            .all_items(view)
            .iter()
            .filter(|i| i.rect.bottom > list.top + 1 && i.rect.top < list.bottom && !(i.rect.top >= list.top && i.rect.bottom <= list.bottom))
            .filter_map(|i| if let Id::Notice(id) = i.id { Some(id) } else { None })
            .collect();
        let cut_off = |id: Id| matches!(id, Id::Notice(n) | Id::Clear(n) | Id::Choice(n, _) if cut_ids.contains(&n));
        let whole: Vec<Item<Id>> = items.iter().filter(|i| !cut_off(i.id)).cloned().collect();
        self.paint_parts(p, view, &whole);
        if !cut_ids.is_empty() {
            let cut: Vec<Item<Id>> = self.all_items(view).into_iter().filter(|i| cut_off(i.id)).collect();
            let inside = Rect::new(list.left, list.top + 1, list.right, list.bottom).offset(p.ox, p.oy);
            let clip = p.clip.intersect_rect(&inside);
            let saved = core::mem::replace(&mut p.clip, clip);
            self.paint_parts(p, view, &cut);
            p.clip = saved;
        }
        if let Some(item) = self.focus.ring.then(|| self.focus.item(&items)).flatten() {
            panel::ring(p, item.rect, s);
        }
    }

    /// Paint `items`: the faces, then the buttons and ×s over them.
    fn paint_parts(&self, p: &mut Painter<'_>, view: &View, items: &[Item<Id>]) {
        let s = self.scale;
        let notices: Vec<&Notice> = view.groups.iter().flat_map(|(_, l)| l.iter()).collect();
        for item in items {
            let r = item.rect;
            let hot = self.hot == Some(item.id);
            match item.id {
                Id::Text(0) => {
                    let h = crate::win32::user::face_height(s.text(16), true);
                    panel::text(p, r.left, r.top + (r.height() - h) / 2, "Notifications", theme::text(), true, 16, s);
                }
                Id::Text(_) => {
                    panel::text(p, r.left, r.top, &item.name, theme::text_secondary(), false, TEXT, s);
                }
                Id::ClearAll | Id::Settings => panel::link(p, r, &item.name, hot, s),
                Id::Group(g) => {
                    if hot {
                        theme::rounded(p, r, s.px(4), theme::menu_hot());
                    }
                    let Some((app, list)) = view.groups.get(g as usize) else { continue };
                    let icon = list.first().and_then(|n| n.icon.clone()).map_or_else(|| icons::Picture::Art(list.first().map_or(icons::Art::Program, |n| n.glyph)), icons::Picture::Bitmap);
                    icon.draw(p, r.left + s.px(4), r.top + (r.height() - s.px(ICON)) / 2, s.px(ICON));
                    let label = format!("{} ({})", app.name, list.len());
                    let left = r.left + s.px(4 + ICON + 8);
                    let chevron_w = s.px(24);
                    panel::text_in(p, r, left, &panel::fit(&label, r.right - chevron_w - left, true, TEXT, s), theme::text(), true, s);
                    let collapsed = self.collapsed.contains(&app.id);
                    panel::chevron(p, Rect::new(r.right - chevron_w, r.top, r.right, r.bottom), if collapsed { Point::Right } else { Point::Down }, theme::text(), s);
                }
                Id::ClearGroup(_) => banner::paint_close(p, r, hot, s),
                // (Over the notice's face, below.)
                Id::Clear(_) | Id::Choice(..) => {}
                Id::Notice(id) => {
                    let Some(n) = notices.iter().find(|n| n.id == id) else { continue };
                    let face = if hot { theme::menu_hot() } else { theme::raised() };
                    theme::rounded_box(p, r, s.px(6), face, theme::border());
                    let (left, width) = row_text(r, s);
                    let close_w = s.px(CLOSE + ROW_PAD / 2);
                    let mut y = r.top + s.px(ROW_PAD);
                    let (title, _) = n.lines();
                    panel::text(p, left, y, &panel::fit(title, width - close_w, true, TEXT, s), theme::text(), true, TEXT, s);
                    y += s.px(LINE);
                    for line in row_lines(n, width, s) {
                        panel::text(p, left, y, &line, theme::text_secondary(), false, TEXT, s);
                        y += s.px(LINE);
                    }
                    panel::text(p, left, y, &item.state, theme::text_secondary(), false, TEXT, s);
                    // A screenshot's thumbnail, under the time (#504).
                    if let (Some(picture), Some((w, h))) = (&n.picture, banner::picture_size(n, width, s)) {
                        banner::draw_picture(p, picture, Rect::sized(left, y + s.px(LINE) + s.px(GAP) / 2, w, h));
                    }
                }
                Id::Dnd => {
                    panel::text_in(p, r, r.left, "Do not disturb", theme::text(), false, s);
                    panel::switch(p, r, view.dnd, true, if view.dnd { "On" } else { "Off" }, s);
                    // Why, when it came on by itself.
                    if !matches!(item.state.as_str(), "On" | "Off") {
                        panel::text(p, r.left, r.bottom, &panel::fit(&item.state, r.width(), false, TEXT, s), theme::text_secondary(), false, TEXT, s);
                    }
                }
            }
        }
        // The buttons and ×s of a notice are drawn over its face.
        for item in items.iter().filter(|i| matches!(i.id, Id::Clear(_) | Id::Choice(..))) {
            let hot = self.hot == Some(item.id);
            match item.id {
                Id::Clear(_) => banner::paint_close(p, item.rect, hot, s),
                _ => {
                    panel::face(p, item.rect, false, hot, s);
                    let w = panel::width(&item.name, false, TEXT, s);
                    panel::text_in(p, item.rect, item.rect.left + (item.rect.width() - w) / 2, &item.name, theme::text(), false, s);
                }
            }
        }
    }
}

/// Whether a part is in the scrolling list.
fn in_list(id: Id) -> bool {
    matches!(id, Id::Group(_) | Id::ClearGroup(_) | Id::Notice(_) | Id::Clear(_) | Id::Choice(..) | Id::Text(1))
}

fn row_text(row: Rect, scale: Scale) -> (i32, i32) {
    let left = row.left + scale.px(ROW_PAD);
    (left, row.right - scale.px(ROW_PAD) - left)
}

/// A notice's text in the list: three lines at most.
fn row_lines(n: &Notice, width: i32, scale: Scale) -> Vec<String> {
    let (_, text) = n.lines();
    let mut lines = Vec::new();
    for paragraph in text.split('\n').filter(|p| !p.is_empty()) {
        lines.extend(panel::wrap(paragraph, width, TEXT, scale));
    }
    if lines.len() > 3 {
        lines.truncate(3);
        let last = lines.pop().unwrap_or_default();
        lines.push(panel::fit(&format!("{last}\u{2026}"), width, false, TEXT, scale));
    }
    lines
}

/// A notice's row height: title, text, when it came, buttons.
fn row_height(n: &Notice, width: i32, scale: Scale) -> i32 {
    let s = scale;
    let (_, text_w) = row_text(Rect::sized(0, 0, width, 1), s);
    let lines = row_lines(n, text_w, s).len() as i32;
    let buttons = if n.choices.is_empty() { 0 } else { s.px(GAP + BUTTON_H) };
    let picture = banner::picture_size(n, text_w, s).map_or(0, |(_, h)| h + s.px(GAP));
    s.px(ROW_PAD) + s.px(LINE) * (2 + lines) + picture + buttons + s.px(ROW_PAD)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::shell::notice::{Action, Board, Route};

    const SCREEN: (i32, i32) = (1024, 768);

    fn bell() -> Rect {
        Rect::sized(SCREEN.0 - 30, SCREEN.1 - 25, 16, 16)
    }

    fn board() -> Board {
        let mut board = Board::default();
        board.post(Notice::new(App::program("TRAYW.EXE"), "Download done", "file.zip is ready").arrived(1000), Route::Centre);
        board.post(Notice::new(App::bluetooth(), "Keyboard connected", "").arrived(1100), Route::Centre);
        board.post(Notice::new(App::program("TRAYW.EXE"), "Sign in", "To TrainWiFi").choice("Sign in", Action::Nothing).arrived(1200), Route::Centre);
        board
    }

    fn view(board: &Board) -> View {
        View::of(board, false, "Off".into(), 1260)
    }

    fn ids(items: &[Item<Id>]) -> Vec<Id> {
        items.iter().filter(|i| i.role.focusable()).map(|i| i.id).collect()
    }

    #[test]
    fn the_centre_lists_notices_by_sender_newest_first_with_clear_all_and_do_not_disturb() {
        let board = board();
        let v = view(&board);
        let centre = Centre::open(&v, bell(), SCREEN, 34, Scale(100), false);
        let items = centre.items(&v);
        // TRAYW first (it has the newest), its two newest first; then
        // Bluetooth.
        assert_eq!(ids(&items), [Id::ClearAll, Id::Group(0), Id::ClearGroup(0), Id::Notice(3), Id::Clear(3), Id::Choice(3, 0), Id::Notice(1), Id::Clear(1), Id::Group(1), Id::ClearGroup(1), Id::Notice(2), Id::Clear(2), Id::Dnd, Id::Settings]);
        let says = |id: Id| panel::describe(items.iter().find(|i| i.id == id).unwrap());
        assert_eq!(says(Id::Group(0)), "TRAYW, button, 2 notifications, expanded");
        assert_eq!(says(Id::Notice(3)), "Sign in. To TrainWiFi, button, 1 min ago");
        assert_eq!(says(Id::ClearGroup(1)), "Clear Bluetooth notifications, button");
        assert_eq!(says(Id::Dnd), "Do not disturb, switch, Off");
        // Placed as every panel: above the taskbar, right-aligned to the
        // bell.
        assert_eq!(centre.rect.bottom, SCREEN.1 - 34 - 8);
        assert_eq!(centre.rect.right, (bell().right + 8).min(SCREEN.0 - 8));
    }

    #[test]
    fn clicks_and_keys_ask_for_what_the_user_wants() {
        let board = board();
        let v = view(&board);
        let mut centre = Centre::open(&v, bell(), SCREEN, 34, Scale(100), true);
        let rect = |c: &Centre, id: Id| c.items(&v).into_iter().find(|i| i.id == id).unwrap().rect;
        let mid = |r: Rect| (r.left + r.width() / 2, r.top + r.height() / 2);
        let (x, y) = mid(rect(&centre, Id::Clear(1)));
        assert_eq!(centre.press(&v, x, y), Outcome::Clear(1), "the × before the notice under it");
        let (x, y) = mid(rect(&centre, Id::Choice(3, 0)));
        assert_eq!(centre.press(&v, x, y), Outcome::Choose(3, 0));
        let r = rect(&centre, Id::Notice(1));
        assert_eq!(centre.press(&v, r.left + 4, r.top + 4), Outcome::Click(1));
        let (x, y) = mid(rect(&centre, Id::ClearAll));
        assert_eq!(centre.press(&v, x, y), Outcome::ClearAll);
        let (x, y) = mid(rect(&centre, Id::Dnd));
        assert_eq!(centre.press(&v, x, y), Outcome::Dnd(true));
        let (x, y) = mid(rect(&centre, Id::Settings));
        assert_eq!(centre.press(&v, x, y), Outcome::Settings);
        // The keyboard: opened by it, the focus is on Clear all; Tab goes
        // on; Enter uses; Delete clears; Esc closes.
        let mut centre = Centre::open(&v, bell(), SCREEN, 34, Scale(100), true);
        assert_eq!(centre.focus.id, Some(Id::ClearAll));
        for _ in 0..3 {
            centre.key(&v, Key::Tab, Mods::default());
        }
        assert_eq!(centre.focus.id, Some(Id::Notice(3)));
        assert_eq!(centre.spoken(&v).as_deref(), Some("Sign in. To TrainWiFi, button, 1 min ago"));
        assert_eq!(centre.key(&v, Key::Enter, Mods::default()), Outcome::Click(3));
        assert_eq!(centre.key(&v, Key::Delete, Mods::default()), Outcome::Clear(3));
        assert_eq!(centre.key(&v, Key::Escape, Mods::default()), Outcome::Close);
        centre.focus.id = Some(Id::Group(1));
        assert_eq!(centre.key(&v, Key::Delete, Mods::default()), Outcome::ClearApp(notice::BLUETOOTH.into()));
    }

    #[test]
    fn after_a_notice_is_cleared_by_the_keyboard_the_focus_goes_to_the_next() {
        // (In a VM the focus went back to Clear all, the top, after each
        // Delete: clearing a list meant finding one's place again.)
        let mut board = board();
        let v = view(&board);
        let mut centre = Centre::open(&v, bell(), SCREEN, 34, Scale(100), true);
        centre.focus.id = Some(Id::Notice(3));
        assert_eq!(centre.key(&v, Key::Delete, Mods::default()), Outcome::Clear(3));
        board.clear(3);
        let v = view(&board);
        centre.place(&v);
        assert_eq!(centre.focus.id, Some(Id::Notice(1)), "the next notice");
        // The last one: the one before it. Its × with Enter does the same.
        centre.focus.id = Some(Id::Clear(2));
        assert_eq!(centre.key(&v, Key::Enter, Mods::default()), Outcome::Clear(2));
        board.clear(2);
        let v = view(&board);
        centre.place(&v);
        assert_eq!(centre.focus.id, Some(Id::Notice(1)), "the one before");
        // None left: where the centre puts the focus, not lost.
        assert_eq!(centre.key(&v, Key::Delete, Mods::default()), Outcome::Clear(1));
        board.clear(1);
        let v = view(&board);
        centre.place(&v);
        assert!(centre.focus.id.is_some());
    }

    #[test]
    fn a_group_collapses_and_opens() {
        let board = board();
        let v = view(&board);
        let mut centre = Centre::open(&v, bell(), SCREEN, 34, Scale(100), false);
        let tall = centre.rect.height();
        assert_eq!(centre.activate(&v, Id::Group(0)), Outcome::Redraw);
        assert!(!ids(&centre.items(&v)).contains(&Id::Notice(3)));
        assert!(centre.rect.height() < tall, "it shrinks");
        let says = panel::describe(centre.items(&v).iter().find(|i| i.id == Id::Group(0)).unwrap());
        assert_eq!(says, "TRAYW, button, 2 notifications, collapsed");
        centre.activate(&v, Id::Group(0));
        assert!(ids(&centre.items(&v)).contains(&Id::Notice(3)));
        assert_eq!(centre.rect.height(), tall);
    }

    #[test]
    fn empty_it_says_so() {
        let board = Board::default();
        let v = view(&board);
        let centre = Centre::open(&v, bell(), SCREEN, 34, Scale(100), true);
        assert_eq!(ids(&centre.items(&v)), [Id::Dnd, Id::Settings]);
        assert!(centre.items(&v).iter().any(|i| i.name == "No new notifications"));
        assert_eq!(centre.focus.id, Some(Id::Dnd));
    }

    #[test]
    fn a_long_list_scrolls_to_the_focus_and_with_the_wheel_at_every_scale() {
        let mut board = Board::default();
        for i in 0..18 {
            board.post(Notice::new(App::program(&format!("p{}.exe", i % 4)), &format!("N{i}"), "Some text here"), Route::Centre);
        }
        let v = view(&board);
        for scale in [Scale(100), Scale(150), Scale(200)] {
            for screen in [(800, 600), (1024, 768), (1920, 1080)] {
                let anchor = Rect::sized(screen.0 - 30, screen.1 - 25, 16, 16);
                let mut centre = Centre::open(&v, anchor, screen, 34, scale, true);
                let m = scale.px(panel::MARGIN);
                assert!(centre.rect.top >= m && centre.rect.bottom == screen.1 - 34 - m && centre.rect.right <= screen.0 - m, "{scale:?} {screen:?} {:?}", centre.rect);
                let list = centre.list_rect();
                for item in centre.items(&v).iter().filter(|i| in_list(i.id)) {
                    assert!(item.rect.top >= list.top && item.rect.bottom <= list.bottom, "{scale:?} {screen:?}: in sight");
                }
                // The keyboard reaches the last notice: the list scrolls
                // to it.
                let total = ids(&centre.all_items(&v)).len();
                for _ in 0..total - 3 {
                    centre.key(&v, Key::Tab, Mods::default());
                }
                let focused = centre.focus.id.unwrap();
                assert!(in_list(focused), "{scale:?} {screen:?}: {focused:?}");
                assert!(ids(&centre.items(&v)).contains(&focused), "{scale:?} {screen:?}: the focused part is in sight");
                // The wheel scrolls back up, and no further than the top.
                let (x, y) = (list.left + 20, list.top + 20);
                while centre.wheel(&v, x, y, 3) {}
                assert_eq!(centre.scroll, 0);
            }
        }
    }

    #[test]
    fn a_notice_the_lists_edge_cuts_is_drawn_cut_there_its_buttons_with_it() {
        // (In a VM four screenshots' notices filled the list: the fourth,
        // cut by its bottom, showed only its × over an empty gap.)
        let mut board = Board::default();
        let picture = crate::win32::icon::IconImage { width: 300, height: 200, pixels: vec![Some(0x00FF00); 300 * 200] };
        for i in 0..6 {
            let n = Notice::new(App::screenshots(), "Screenshot copied and saved", "Pictures\\Screenshots\\a.png").picture(picture.clone()).choice("Copy", Action::Nothing).choice("Save as...", Action::Nothing);
            board.post(n.arrived(1000 + i), Route::Centre);
        }
        let v = view(&board);
        let centre = Centre::open(&v, bell(), SCREEN, 34, Scale(100), false);
        let list = centre.list_rect();
        let all = centre.all_items(&v);
        let cut = all.iter().find(|i| matches!(i.id, Id::Notice(_)) && i.rect.top < list.bottom && i.rect.bottom > list.bottom).expect("a notice the bottom cuts").clone();
        let Id::Notice(id) = cut.id else { unreachable!() };
        // Its × fits; it is not drawn alone.
        let shown = centre.items(&v);
        assert!(shown.iter().any(|i| i.id == Id::Clear(id)) && !shown.iter().any(|i| i.id == cut.id));
        let mut surface = crate::win32::gfx::Surface::new(SCREEN.0, SCREEN.1, 32);
        let clip = crate::win32::gfx::Region::from_rect(surface.bounds());
        centre.paint(&mut Painter { surface: &mut surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() }, &v);
        let at = |x: i32, y: i32| surface.pixels[(y * SCREEN.0 + x) as usize] & 0xFFFFFF;
        // Its face is drawn where it is in sight (its title's row is the
        // face's colour or text, not the empty panel's): the left edge of
        // the face is its border.
        let face_y = cut.rect.top + 2;
        assert!(face_y < list.bottom);
        let empty = at(centre.rect.left + 2, face_y);
        assert_ne!(at(cut.rect.left + cut.rect.width() / 2, face_y), empty, "the cut notice's face");
        // Its thumbnail, where in sight, is drawn; nothing of it below the
        // list.
        let green = (0..SCREEN.1).filter(|&y| (list.left..list.right).any(|x| at(x, y) == 0x00FF00)).collect::<Vec<_>>();
        assert!(green.iter().all(|&y| y < list.bottom), "nothing drawn under the list");
        // (Its title, text and time over it.)
        let pic_top = cut.rect.top + ROW_PAD + 4 * LINE;
        if pic_top + 4 < list.bottom {
            assert!(green.iter().any(|&y| y >= pic_top && y < list.bottom), "the cut notice's picture in sight");
        }
    }
}
