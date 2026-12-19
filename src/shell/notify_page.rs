//! The Notifications page of the Settings window (#499): notices at all,
//! do not disturb (by hand, at set hours, while a program is full screen,
//! while the screen is duplicated), how long cards stay ("show
//! notifications for"), and, for each sender that ever sent one and for
//! OTW's own, whether its notices come, as cards, with a sound, and
//! through do not disturb.
//!
//! The keyboard goes through the page as through a panel (`panel`: Tab,
//! the arrows, Space and Enter; Left and Right change a time), and a
//! screen reader hears each part's name, role and state. The page changes
//! nothing itself: each change is an [`Outcome`] the shell keeps
//! (`notifications`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::{self, Draw};

use super::form::{self, BUTTON_H, SWITCH_H, SWITCH_W};
use super::icons::{self, Builtin};
use super::notice::{App, AppPrefs, Prefs};
use super::panel::{self, Focus, Item, KeyAct, Role};
use super::{fit, settings::Section, Key, Mods};
use crate::win32::clock::format::ClockFormat;
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::Painter;

/// "Show notifications for", in seconds (Windows' choices).
pub const DURATIONS: [u64; 6] = [5, 7, 15, 30, 60, 300];
/// A set hour moves by this many minutes.
pub const STEP: u16 = 30;

const ROW: i32 = 22;
const APP_ROW: i32 = 34;
const CHIP_W: i32 = 64;
const TIME_W: i32 = 72;
const ARROW_W: i32 = 22;

/// The page's parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Id {
    All,
    Dnd,
    Scheduled,
    /// The start (false) or end (true) of the set hours: Left and Right
    /// change it, its arrows too.
    Time(bool),
    /// An arrow by a time: (end?, later?).
    Arrow(bool, bool),
    FullScreen,
    Duplicating,
    Duration(u8),
    /// Sender `n`'s switch.
    AppOn(u16),
    AppBanners(u16),
    AppSound(u16),
    AppPriority(u16),
}

/// What the user changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    Close,
    Prefs(Prefs),
    App(App, AppPrefs),
}

pub struct Page {
    pub rect: Rect,
    pub prefs: Prefs,
    pub apps: Vec<(App, AppPrefs)>,
    pub format: ClockFormat,
    pub focus: Focus<Id>,
    /// The first sender in sight.
    pub first: usize,
}

impl Page {
    pub fn new(rect: Rect, prefs: Prefs, apps: Vec<(App, AppPrefs)>, format: ClockFormat) -> Self {
        Self { rect, prefs, apps, format, focus: Focus::default(), first: 0 }
    }

    fn left(&self) -> i32 {
        self.rect.left + 18
    }

    fn right(&self) -> i32 {
        self.rect.right - 18
    }

    fn top(&self) -> i32 {
        self.rect.top + 14
    }

    /// A minute of the day as the user writes the time.
    pub fn time(&self, minute: u16) -> String {
        self.format.time(i32::from(minute / 60), i32::from(minute % 60))
    }

    /// Where the senders' list starts (its heading).
    fn apps_top(&self) -> i32 {
        self.top() + 44 + 5 * (ROW + 10) + 30 + BUTTON_H + 20
    }

    /// How many senders' rows fit.
    pub fn visible_rows(&self) -> usize {
        ((self.rect.bottom - 10 - (self.apps_top() + 24)) / APP_ROW).max(0) as usize
    }

    /// Every part, the senders out of sight too.
    pub fn all_items(&self) -> Vec<Item<Id>> {
        let (left, right) = (self.left(), self.right());
        let mut items = Vec::new();
        let on = |b: bool| if b { "On" } else { "Off" };
        let p = &self.prefs;
        let mut y = self.top() + 44;
        let switch = |items: &mut Vec<Item<Id>>, id: Id, y: i32, label: &str, state: bool, enabled: bool| {
            items.push(Item::new(id, form::switch_rect(left, y, label), Role::Switch, label, on(state)).disabled(!enabled));
        };
        switch(&mut items, Id::All, y, "Notifications from programs and OTW", p.on, true);
        y += ROW + 10;
        switch(&mut items, Id::Dnd, y, "Do not disturb", p.dnd, p.on);
        y += ROW + 10;
        let label = "Turn on by itself from";
        switch(&mut items, Id::Scheduled, y, label, p.scheduled, p.on);
        let mut x = left + SWITCH_W + 10 + glyphs::width(label) + 10;
        for end in [false, true] {
            let minute = if end { p.hours.to } else { p.hours.from };
            items.push(Item::new(Id::Arrow(end, false), Rect::sized(x, y - 1, ARROW_W, BUTTON_H - 1), Role::Button, if end { "End earlier" } else { "Start earlier" }, "").disabled(!p.on || !p.scheduled));
            x += ARROW_W + 2;
            let mut time = Item::new(Id::Time(end), Rect::sized(x, y - 1, TIME_W, BUTTON_H - 1), Role::Slider, if end { "Until" } else { "From" }, self.time(minute)).disabled(!p.on || !p.scheduled);
            time.tab_stop = true;
            items.push(time);
            x += TIME_W + 2;
            items.push(Item::new(Id::Arrow(end, true), Rect::sized(x, y - 1, ARROW_W, BUTTON_H - 1), Role::Button, if end { "End later" } else { "Start later" }, "").disabled(!p.on || !p.scheduled));
            x += ARROW_W + 12;
            if !end {
                x += glyphs::width("to") + 10;
            }
        }
        y += ROW + 10;
        switch(&mut items, Id::FullScreen, y, "Turn on by itself while a program is full screen", p.full_screen, p.on);
        y += ROW + 10;
        switch(&mut items, Id::Duplicating, y, "Turn on by itself while the screen is duplicated", p.duplicating, p.on);
        y += ROW + 10 + 26;
        let mut x = left;
        for (i, seconds) in DURATIONS.iter().enumerate() {
            let label = duration_text(*seconds);
            let w = glyphs::width(&label) + 20;
            let chosen = p.seconds == *seconds;
            let mut item = Item::new(Id::Duration(i as u8), Rect::sized(x, y, w, BUTTON_H), Role::Toggle, format!("Show notifications for {label}"), if chosen { "chosen" } else { "" });
            item.tab_stop = chosen || (!DURATIONS.contains(&p.seconds) && i == 0);
            items.push(item);
            x += w + 6;
        }
        let list_top = self.apps_top() + 24;
        for (i, (app, prefs)) in self.apps.iter().enumerate() {
            let row_y = list_top + (i as i32 - self.first as i32) * APP_ROW;
            let i = i as u16;
            let enabled = p.on && prefs.enabled;
            let mut chip_x = right - 3 * (CHIP_W + 6) + 6;
            let switch_x = chip_x - 24 - SWITCH_W - 10 - glyphs::width("Off");
            items.push(Item::new(Id::AppOn(i), Rect::sized(switch_x, row_y + (APP_ROW - 4 - SWITCH_H) / 2, SWITCH_W + 10 + glyphs::width("Off"), SWITCH_H), Role::Switch, app.name.clone(), on(prefs.enabled)).disabled(!p.on));
            for (id, name, state) in [(Id::AppBanners(i), "Cards", prefs.banners), (Id::AppSound(i), "Sound", prefs.sound), (Id::AppPriority(i), "Priority", prefs.priority)] {
                let words = format!("{name} for {}", app.name);
                items.push(Item::new(id, Rect::sized(chip_x, row_y + (APP_ROW - 4 - BUTTON_H) / 2, CHIP_W, BUTTON_H), Role::Toggle, words, on(state)).disabled(!enabled));
                chip_x += CHIP_W + 6;
            }
        }
        items
    }

    /// The parts in sight.
    pub fn items(&self) -> Vec<Item<Id>> {
        let (top, bottom) = (self.apps_top() + 24, self.apps_top() + 24 + self.visible_rows() as i32 * APP_ROW);
        self.all_items().into_iter().filter(|i| !is_app(i.id) || (i.rect.top >= top && i.rect.bottom <= bottom)).collect()
    }

    /// Scroll the senders so the focused one is in sight.
    fn show_focus(&mut self) {
        let row = match self.focus.id {
            Some(Id::AppOn(i) | Id::AppBanners(i) | Id::AppSound(i) | Id::AppPriority(i)) => i as usize,
            _ => return,
        };
        let rows = self.visible_rows().max(1);
        if row < self.first {
            self.first = row;
        } else if row >= self.first + rows {
            self.first = row + 1 - rows;
        }
    }

    pub fn wheel(&mut self, lines: i32) {
        let max = self.apps.len().saturating_sub(self.visible_rows());
        self.first = (self.first as i32 - lines).clamp(0, max as i32) as usize;
    }

    // ── Behaviour ────────────────────────────────────────────────────────

    fn move_time(&mut self, end: bool, steps: i32) -> Outcome {
        let hours = &mut self.prefs.hours;
        let minute = if end { &mut hours.to } else { &mut hours.from };
        *minute = ((i32::from(*minute) + steps * i32::from(STEP)).rem_euclid(1440)) as u16;
        Outcome::Prefs(self.prefs)
    }

    pub fn activate(&mut self, id: Id) -> Outcome {
        let p = &mut self.prefs;
        match id {
            Id::All => p.on = !p.on,
            Id::Dnd => p.dnd = !p.dnd,
            Id::Scheduled => p.scheduled = !p.scheduled,
            Id::FullScreen => p.full_screen = !p.full_screen,
            Id::Duplicating => p.duplicating = !p.duplicating,
            Id::Duration(i) => p.seconds = DURATIONS[i as usize % DURATIONS.len()],
            Id::Time(_) => return Outcome::Nothing,
            Id::Arrow(end, later) => return self.move_time(end, if later { 1 } else { -1 }),
            Id::AppOn(i) | Id::AppBanners(i) | Id::AppSound(i) | Id::AppPriority(i) => {
                let Some((app, prefs)) = self.apps.get_mut(i as usize) else { return Outcome::Nothing };
                match id {
                    Id::AppOn(_) => prefs.enabled = !prefs.enabled,
                    Id::AppBanners(_) => prefs.banners = !prefs.banners,
                    Id::AppSound(_) => prefs.sound = !prefs.sound,
                    _ => prefs.priority = !prefs.priority,
                }
                return Outcome::App(app.clone(), *prefs);
            }
        }
        Outcome::Prefs(self.prefs)
    }

    pub fn click(&mut self, x: i32, y: i32) -> Outcome {
        let items = self.items();
        let Some(item) = items.iter().find(|i| i.role.focusable() && i.rect.contains(x, y)) else {
            return Outcome::Nothing;
        };
        self.focus = Focus { id: Some(item.id), ring: false };
        if !item.enabled {
            return Outcome::Redraw;
        }
        self.activate(item.id)
    }

    pub fn key(&mut self, key: Key, mods: Mods) -> Outcome {
        let items = self.all_items();
        let outcome = match panel::key(&items, &mut self.focus, key, mods) {
            KeyAct::Nothing => Outcome::Nothing,
            KeyAct::Moved => Outcome::Redraw,
            KeyAct::Close => Outcome::Close,
            KeyAct::Back => Outcome::Nothing,
            KeyAct::Activate(id) => self.activate(id),
            KeyAct::Step(Id::Time(end), steps) => self.move_time(end, steps.signum()),
            KeyAct::Set(..) | KeyAct::Step(..) => Outcome::Nothing,
        };
        self.show_focus();
        outcome
    }

    /// What a screen reader says for the part with the keyboard.
    pub fn spoken(&self) -> Option<String> {
        self.focus.item(&self.all_items()).map(panel::describe)
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    pub fn paint(&self, p: &mut Painter<'_>) {
        let r = self.rect;
        p.fill(r, theme::surface());
        let (left, top, width) = (self.left(), self.top(), self.right() - self.left());
        p.utext(left, top, Section::Notifications.title(), theme::text(), true);
        p.utext(left, top + 18, &fit(Section::Notifications.summary(), width), theme::text_dim(), false);
        let items = self.items();
        for item in &items {
            let on = item.state == "On";
            match item.id {
                Id::All | Id::Dnd | Id::Scheduled | Id::FullScreen | Id::Duplicating => form::switch(p, item.rect, on, item.enabled, &item.name),
                Id::AppOn(_) => form::switch(p, item.rect, on, item.enabled, &item.state),
                Id::Time(_) => {
                    theme::rounded_box(p, item.rect, 3, theme::well(), theme::border());
                    let w = glyphs::width(&item.state);
                    let colour = if item.enabled { theme::text() } else { theme::text_disabled() };
                    p.utext(item.rect.left + (item.rect.width() - w) / 2, item.rect.top + (item.rect.height() - 13) / 2, &item.state, colour, false);
                }
                Id::Arrow(_, later) => form::button(p, item.rect, if later { "+" } else { "-" }, false, item.enabled),
                Id::Duration(i) => form::choice(p, item.rect, &duration_text(DURATIONS[i as usize]), item.state == "chosen", item.enabled),
                Id::AppBanners(_) | Id::AppSound(_) | Id::AppPriority(_) => {
                    let label = item.name.split(" for ").next().unwrap_or_default();
                    form::choice(p, item.rect, label, on, item.enabled);
                }
            }
        }
        // "to" between the two times.
        if let (Some(from), Some(_)) = (items.iter().find(|i| i.id == Id::Arrow(false, true)), items.iter().find(|i| i.id == Id::Arrow(true, false))) {
            p.utext(from.rect.right + 12, from.rect.top + (from.rect.height() - 13) / 2, "to", theme::text(), false);
        }
        if let Some(first) = items.iter().find(|i| i.id == Id::Duration(0)) {
            p.utext(left, first.rect.top - 20, "Show notifications for", theme::text(), false);
        }
        let heading = self.apps_top();
        p.utext(left, heading, "Notifications from these senders", theme::text(), true);
        for (i, (app, _)) in self.apps.iter().enumerate().skip(self.first).take(self.visible_rows()) {
            let row = Rect::sized(left, heading + 24 + (i - self.first) as i32 * APP_ROW, width, APP_ROW - 4);
            theme::rounded_box(p, row, 4, theme::well(), theme::border());
            let glyph = if app.own() { if app.id == super::notice::BLUETOOTH { Builtin::Bluetooth } else { Builtin::Update } } else { Builtin::Program };
            icons::draw(p, &icons::builtin(glyph), row.left + 8, row.top + (row.height() - 16) / 2, 16, false);
            let name_w = items.iter().find(|it| it.id == Id::AppOn(i as u16)).map_or(width, |it| it.rect.left - row.left - 44);
            p.utext(row.left + 32, row.top + (row.height() - 13) / 2, &fit(&app.name, name_w), theme::text(), false);
        }
        let hidden = self.apps.len().saturating_sub(self.first + self.visible_rows());
        if hidden > 0 {
            p.utext(left, heading + 24 + self.visible_rows() as i32 * APP_ROW, &fit(&format!("and {hidden} more (the wheel or the keyboard scrolls)"), width), theme::text_dim(), false);
        }
        if let Some(item) = self.focus.ring.then(|| self.focus.item(&items)).flatten() {
            panel::ring(p, item.rect, panel::Scale::NORMAL);
        }
    }
}

fn is_app(id: Id) -> bool {
    matches!(id, Id::AppOn(_) | Id::AppBanners(_) | Id::AppSound(_) | Id::AppPriority(_))
}

/// "5 seconds", "1 minute".
pub fn duration_text(seconds: u64) -> String {
    match seconds {
        s if s % 60 == 0 && s >= 60 => {
            let m = s / 60;
            format!("{m} {}", if m == 1 { "minute" } else { "minutes" })
        }
        s => format!("{s} seconds"),
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn page(apps: usize) -> Page {
        let list = (0..apps).map(|i| (App::program(&format!("p{i}.exe")), AppPrefs::default())).collect();
        Page::new(Rect::sized(200, 100, 620, 500), Prefs::default(), list, ClockFormat::default())
    }

    fn mid(r: Rect) -> (i32, i32) {
        (r.left + r.width() / 2, r.top + r.height() / 2)
    }

    fn rect(page: &Page, id: Id) -> Rect {
        page.items().into_iter().find(|i| i.id == id).unwrap_or_else(|| panic!("{id:?}")).rect
    }

    #[test]
    fn the_switches_change_the_choices_and_set_hours_move_by_half_hours() {
        let mut page = page(2);
        let (x, y) = mid(rect(&page, Id::Dnd));
        assert!(matches!(page.click(x, y), Outcome::Prefs(p) if p.dnd));
        // The hours are off until set hours are switched on.
        let (x, y) = mid(rect(&page, Id::Arrow(false, true)));
        assert_eq!(page.click(x, y), Outcome::Redraw);
        let (sx, sy) = mid(rect(&page, Id::Scheduled));
        assert!(matches!(page.click(sx, sy), Outcome::Prefs(p) if p.scheduled));
        assert!(matches!(page.click(x, y), Outcome::Prefs(p) if p.hours.from == 22 * 60 + 30));
        // Left and Right on a time change it; round midnight.
        page.focus = Focus { id: Some(Id::Time(true)), ring: true };
        for _ in 0..15 {
            page.key(Key::Left, Mods::default());
        }
        assert_eq!(page.prefs.hours.to, 23 * 60 + 30);
        assert_eq!(page.time(page.prefs.hours.to), "23:30");
        // How long cards stay.
        let (x, y) = mid(rect(&page, Id::Duration(3)));
        assert!(matches!(page.click(x, y), Outcome::Prefs(p) if p.seconds == 30));
        // Notices off: the rest is off too, and says so.
        let (x, y) = mid(rect(&page, Id::All));
        page.click(x, y);
        let dnd = page.items().into_iter().find(|i| i.id == Id::Dnd).unwrap();
        assert_eq!(panel::describe(&dnd), "Do not disturb, switch, On, unavailable");
    }

    #[test]
    fn each_sender_has_its_switch_and_choices_in_words() {
        let mut page = page(2);
        let (x, y) = mid(rect(&page, Id::AppBanners(1)));
        assert_eq!(page.click(x, y), Outcome::App(App::program("p1.exe"), AppPrefs { banners: false, ..AppPrefs::default() }));
        let item = page.items().into_iter().find(|i| i.id == Id::AppBanners(1)).unwrap();
        assert_eq!(panel::describe(&item), "Cards for p1, toggle button, Off");
        let (x, y) = mid(rect(&page, Id::AppOn(0)));
        assert_eq!(page.click(x, y), Outcome::App(App::program("p0.exe"), AppPrefs { enabled: false, ..AppPrefs::default() }));
        let sound = page.items().into_iter().find(|i| i.id == Id::AppSound(0)).unwrap();
        assert!(!sound.enabled, "a sender turned off: its choices wait");
        let (x, y) = mid(rect(&page, Id::AppPriority(1)));
        assert!(matches!(page.click(x, y), Outcome::App(_, p) if p.priority));
    }

    #[test]
    fn the_keyboard_reaches_every_part_and_the_senders_scroll_to_it() {
        let mut page = page(30);
        assert!(page.visible_rows() < 30);
        let total = page.all_items().iter().filter(|i| i.stops()).count();
        page.focus = Focus::first(&page.all_items());
        assert_eq!(page.spoken().as_deref(), Some("Notifications from programs and OTW, switch, On"));
        for _ in 0..total - 1 {
            page.key(Key::Tab, Mods::default());
        }
        assert_eq!(page.focus.id, Some(Id::AppPriority(29)));
        assert!(page.items().iter().any(|i| i.id == Id::AppPriority(29)), "scrolled into sight");
        assert_eq!(page.key(Key::Char(' '), Mods::default()), Outcome::App(App::program("p29.exe"), AppPrefs { priority: true, ..AppPrefs::default() }));
        page.wheel(100);
        assert_eq!(page.first, 0);
        assert_eq!(page.key(Key::Escape, Mods::default()), Outcome::Close);
        // Every part of the page is inside it.
        for item in page.items() {
            assert!(page.rect.contains(item.rect.left, item.rect.top) && item.rect.right <= page.rect.right && item.rect.bottom <= page.rect.bottom, "{item:?}");
        }
    }

    #[test]
    fn durations_are_written_out() {
        assert_eq!(duration_text(5), "5 seconds");
        assert_eq!(duration_text(60), "1 minute");
        assert_eq!(duration_text(300), "5 minutes");
    }
}
