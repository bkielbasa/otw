//! The Date and time page of the Settings window: the time now, setting
//! it (by hand, or from a time server), the time zone with its daylight
//! saving, and how the clock is written (24 or 12 hours, the date's
//! order).
//!
//! The clock and the zone are the computer's: they change only once an
//! administrator agreed ("Change settings"). How the clock is written is
//! the user's own. The page changes nothing itself: it gives [`Outcome`]s
//! for the shell. Layout and behaviour are plain functions of its state;
//! drawing is last.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::form::{self, BUTTON_H, FIELD_H, SWITCH_H};
use super::{bytes, fit, with_clip, Edit, Key, Mods};
use crate::win32::clock::format::{ClockFormat, ORDERS};
use crate::win32::clock::{sntp, zone, SystemTime, Zone};
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::Painter;

const ROW: i32 = 20;
const AUTOMATIC: &str = "Set the time automatically";
const DAYLIGHT: &str = "Adjust for daylight saving time";

/// What a click or key asks the shell to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    /// Ask for an administrator's rights.
    Unlock,
    /// Set the clock to this local time (Unix microseconds as if local
    /// were UTC).
    SetTime(i64),
    /// Make this the machine's zone.
    SetZone(Zone),
    SetAutomatic(bool),
    SyncNow,
    /// The user's clock format.
    SetFormat(ClockFormat),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Unlock,
    Automatic,
    SyncNow,
    Date,
    Time,
    Set,
    Zone(usize),
    Daylight,
    Hours(bool),
    Order(usize),
}

/// The two text fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Date,
    Time,
}

pub struct Page {
    pub rect: Rect,
    /// An administrator agreed: the clock and the zone can change.
    pub unlocked: bool,
    pub zones: Vec<Zone>,
    pub zone: Zone,
    pub scroll: usize,
    pub automatic: bool,
    pub status: sntp::Status,
    pub server: String,
    pub format: ClockFormat,
    /// The local time shown (the shell updates it).
    pub now: SystemTime,
    pub date: Edit,
    pub time: Edit,
    pub focus: Option<Field>,
    /// What the last change did, and whether it failed.
    pub message: Option<(String, bool)>,
}

/// A date typed as yyyy-mm-dd, dd/mm/yyyy or mm/dd/yyyy (as the format
/// orders it), and a time as hh:mm or hh:mm:ss (with AM or PM).
pub fn parse(date: &str, time: &str, format: &ClockFormat) -> Option<SystemTime> {
    let numbers = |text: &str, separators: &[char]| -> Option<Vec<u16>> { text.split(separators).map(|p| p.trim().parse::<u16>().ok()).collect() };
    let date = date.trim();
    let (year, month, day) = if date.contains('-') {
        let d = numbers(date, &['-'])?;
        (*d.first()?, *d.get(1)?, *d.get(2)?)
    } else {
        let d = numbers(date, &['/', '.'])?;
        let (a, b, y) = (*d.first()?, *d.get(1)?, *d.get(2)?);
        match format.order {
            crate::win32::clock::format::DateOrder::MonthDayYear => (y, a, b),
            _ => (y, b, a),
        }
    };
    let time = time.trim().to_ascii_uppercase();
    let (time, half) = match (time.strip_suffix("AM"), time.strip_suffix("PM")) {
        (Some(t), _) => (t.trim().to_string(), Some(false)),
        (_, Some(t)) => (t.trim().to_string(), Some(true)),
        _ => (time.clone(), None),
    };
    let t = numbers(&time, &[':'])?;
    let mut hour = *t.first()?;
    if let Some(pm) = half {
        if hour == 0 || hour > 12 {
            return None;
        }
        hour = hour % 12 + if pm { 12 } else { 0 };
    }
    let fields = SystemTime { year, month, weekday: 0, day, hour, minute: *t.get(1)?, second: t.get(2).copied().unwrap_or(0), millis: 0 };
    fields.to_us().map(SystemTime::of_us)
}

impl Page {
    pub fn new(rect: Rect, unlocked: bool, zone: Zone, automatic: bool, format: ClockFormat) -> Self {
        let zones = zone::zones();
        let mut page = Self {
            rect,
            unlocked,
            zones,
            zone,
            scroll: 0,
            automatic,
            status: sntp::Status::default(),
            server: sntp::DEFAULT_SERVER.into(),
            format,
            now: SystemTime::default(),
            date: Edit::default(),
            time: Edit::default(),
            focus: None,
            message: None,
        };
        page.scroll_to_zone();
        page
    }

    /// The local time now (each second): the fields follow while nobody
    /// types in them.
    pub fn show_time(&mut self, now: SystemTime) -> bool {
        let changed = (now.hour, now.minute, now.second, now.day) != (self.now.hour, self.now.minute, self.now.second, self.now.day);
        self.now = now;
        if self.focus.is_none() {
            self.date = Edit::new(&self.format.short_date(now.day as i32, now.month as i32, now.year as i32), true);
            self.time = Edit::new(&self.format.time_seconds(now.hour as i32, now.minute as i32, now.second as i32), true);
        }
        changed
    }

    fn scroll_to_zone(&mut self) {
        if let Some(index) = self.zones.iter().position(|z| z.key == self.zone.key) {
            let visible = self.visible_rows();
            if index < self.scroll || index >= self.scroll + visible {
                self.scroll = index.saturating_sub(visible / 2).min(self.zones.len().saturating_sub(visible));
            }
        }
    }

    // ── Layout ───────────────────────────────────────────────────────────

    fn left(&self) -> i32 {
        self.rect.left + 18
    }

    fn top(&self) -> i32 {
        self.rect.top + 14
    }

    /// The width of a column (the page has two).
    fn column(&self) -> i32 {
        ((self.rect.width() - 54) / 2).max(200)
    }

    fn right_left(&self) -> i32 {
        self.left() + self.column() + 18
    }

    pub fn unlock_rect(&self) -> Rect {
        Rect::sized(self.rect.right - 18 - 150, self.top(), 150, BUTTON_H)
    }

    fn automatic_top(&self) -> i32 {
        self.top() + 112
    }

    pub fn automatic_rect(&self) -> Rect {
        form::switch_rect(self.left(), self.automatic_top(), AUTOMATIC)
    }

    pub fn sync_rect(&self) -> Rect {
        Rect::sized(self.left(), self.automatic_top() + SWITCH_H + 30, 90, BUTTON_H)
    }

    fn manual_top(&self) -> i32 {
        self.sync_rect().bottom + 34
    }

    pub fn date_rect(&self) -> Rect {
        Rect::sized(self.left(), self.manual_top(), 104, FIELD_H)
    }

    pub fn time_rect(&self) -> Rect {
        Rect::sized(self.date_rect().right + 8, self.manual_top(), 96, FIELD_H)
    }

    pub fn set_rect(&self) -> Rect {
        Rect::sized(self.time_rect().right + 8, self.manual_top(), 60, BUTTON_H)
    }

    fn format_top(&self) -> i32 {
        self.date_rect().bottom + 48
    }

    pub fn hours_rect(&self, twelve: bool) -> Rect {
        Rect::sized(self.left() + if twelve { 92 } else { 0 }, self.format_top(), 86, BUTTON_H)
    }

    pub fn order_rect(&self, index: usize) -> Rect {
        Rect::sized(self.left() + index as i32 * 92, self.format_top() + BUTTON_H + 34, 86, BUTTON_H)
    }

    /// The list of zones.
    pub fn list_rect(&self) -> Rect {
        let top = self.top() + 70;
        Rect::new(self.right_left(), top, self.rect.right - 18, (self.rect.bottom - 54).max(top + ROW))
    }

    pub fn daylight_rect(&self) -> Rect {
        form::switch_rect(self.right_left(), self.list_rect().bottom + 14, DAYLIGHT)
    }

    pub fn visible_rows(&self) -> usize {
        (self.list_rect().height() / ROW).max(1) as usize
    }

    pub fn zone_rect(&self, index: usize) -> Option<Rect> {
        let row = index.checked_sub(self.scroll)?;
        if row >= self.visible_rows() || index >= self.zones.len() {
            return None;
        }
        let list = self.list_rect();
        Some(Rect::sized(list.left, list.top + row as i32 * ROW, list.width(), ROW))
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        if !self.unlocked && self.unlock_rect().contains(x, y) {
            return Some(Hit::Unlock);
        }
        let candidates = [
            (self.automatic_rect(), Hit::Automatic),
            (self.sync_rect(), Hit::SyncNow),
            (self.date_rect(), Hit::Date),
            (self.time_rect(), Hit::Time),
            (self.set_rect(), Hit::Set),
            (self.daylight_rect(), Hit::Daylight),
            (self.hours_rect(false), Hit::Hours(false)),
            (self.hours_rect(true), Hit::Hours(true)),
        ];
        if let Some(&(_, hit)) = candidates.iter().find(|(r, _)| r.contains(x, y)) {
            return Some(hit);
        }
        if let Some(index) = (0..ORDERS.len()).find(|&i| self.order_rect(i).contains(x, y)) {
            return Some(Hit::Order(index));
        }
        (self.scroll..self.zones.len()).find(|&i| self.zone_rect(i).is_some_and(|r| r.contains(x, y))).map(Hit::Zone)
    }

    /// Whether the time can be set by hand now.
    fn manual(&self) -> bool {
        self.unlocked && !self.automatic
    }

    // ── Behaviour ────────────────────────────────────────────────────────

    pub fn wheel(&mut self, lines: i32) {
        let max = self.zones.len().saturating_sub(self.visible_rows()) as i32;
        self.scroll = (self.scroll as i32 - lines * 3).clamp(0, max.max(0)) as usize;
    }

    /// Set: the fields read as a date and time.
    pub fn submit(&mut self) -> Outcome {
        if !self.manual() {
            return Outcome::Nothing;
        }
        match parse(&self.date.text, &self.time.text, &self.format) {
            Some(at) => {
                self.focus = None;
                Outcome::SetTime(at.to_us().expect("a date"))
            }
            None => {
                self.message = Some(("That is not a date and time. Type them as shown.".into(), true));
                Outcome::Redraw
            }
        }
    }

    pub fn click(&mut self, x: i32, y: i32) -> Outcome {
        let Some(hit) = self.hit(x, y) else {
            return Outcome::Nothing;
        };
        // The computer's settings wait for an administrator.
        let machine = matches!(hit, Hit::Automatic | Hit::SyncNow | Hit::Date | Hit::Time | Hit::Set | Hit::Zone(_) | Hit::Daylight);
        if machine && !self.unlocked {
            return Outcome::Unlock;
        }
        match hit {
            Hit::Unlock => Outcome::Unlock,
            Hit::Automatic => Outcome::SetAutomatic(!self.automatic),
            Hit::SyncNow => Outcome::SyncNow,
            Hit::Date | Hit::Time if self.automatic => Outcome::Nothing,
            Hit::Date => {
                self.focus = Some(Field::Date);
                Outcome::Redraw
            }
            Hit::Time => {
                self.focus = Some(Field::Time);
                Outcome::Redraw
            }
            Hit::Set => self.submit(),
            Hit::Zone(index) => {
                let mut zone = self.zones[index].clone();
                zone.daylight_disabled = self.zone.daylight_disabled;
                if zone == self.zone {
                    return Outcome::Nothing;
                }
                Outcome::SetZone(zone)
            }
            Hit::Daylight => {
                if !self.zone.tzi.has_daylight() {
                    return Outcome::Nothing;
                }
                let mut zone = self.zone.clone();
                zone.daylight_disabled = !zone.daylight_disabled;
                Outcome::SetZone(zone)
            }
            Hit::Hours(twelve) => self.with_format(|f| f.twelve_hour = twelve),
            Hit::Order(index) => self.with_format(|f| f.order = ORDERS[index]),
        }
    }

    fn with_format(&self, change: impl FnOnce(&mut ClockFormat)) -> Outcome {
        let mut format = self.format;
        change(&mut format);
        if format == self.format {
            Outcome::Nothing
        } else {
            Outcome::SetFormat(format)
        }
    }

    pub fn key(&mut self, key: Key, mods: Mods) -> Outcome {
        let Some(focus) = self.focus else {
            return Outcome::Nothing;
        };
        match key {
            Key::Escape => {
                self.focus = None;
                let now = self.now;
                self.show_time(now);
                Outcome::Redraw
            }
            Key::Tab => {
                self.focus = Some(if focus == Field::Date { Field::Time } else { Field::Date });
                Outcome::Redraw
            }
            Key::Enter => self.submit(),
            key => {
                let edit = if focus == Field::Date { &mut self.date } else { &mut self.time };
                if edit.key(key, mods) {
                    self.message = None;
                    Outcome::Redraw
                } else {
                    Outcome::Nothing
                }
            }
        }
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    pub fn paint(&self, p: &mut Painter<'_>) {
        let r = self.rect;
        p.fill(r, theme::SURFACE);
        let (left, top) = (self.left(), self.top());
        let column = self.column();
        p.text(left, top, b"Date and time", theme::TEXT, true);
        p.text(left, top + 18, &fit("The clock, the time zone, and how the time is written.", r.right - 18 - left - 160), theme::TEXT_DIM, false);
        if !self.unlocked {
            form::unlock_button(p, self.unlock_rect());
        }
        // The time now.
        let now = self.now;
        let time = self.format.time_seconds(now.hour as i32, now.minute as i32, now.second as i32);
        p.text(left, top + 50, &bytes(&time), theme::TEXT, true);
        let date = self.format.long_date(now.weekday as usize, now.day as i32, (now.month as usize).saturating_sub(1), now.year as i32);
        p.text(left, top + 68, &fit(&date, column), theme::TEXT, false);
        p.text(left, top + 86, &fit(&self.zone.display, column), theme::TEXT_DIM, false);
        // From the network.
        form::switch(p, self.automatic_rect(), self.automatic, self.unlocked, AUTOMATIC);
        let status = &self.status;
        let (line, failed) = match (&status.last, &status.error) {
            (_, Some(why)) if self.automatic => (format!("Not set: {why}"), true),
            (Some((at, server, _)), _) => {
                let local = SystemTime::of_us(zone::to_local_us(&self.zone, at * 1_000_000));
                (format!("Last set at {} from {server}", self.format.time(local.hour as i32, local.minute as i32)), false)
            }
            _ if self.automatic => (format!("From {} when the network is up", self.server), false),
            _ => ("The time is set by hand.".into(), false),
        };
        form::note(p, left, self.automatic_top() + SWITCH_H + 8, column, &line, failed);
        form::button(p, self.sync_rect(), "Sync now", false, self.unlocked);
        // By hand.
        p.text(left, self.manual_top() - 20, b"Set the date and time", theme::TEXT, true);
        let manual = self.manual();
        form::field(p, self.date_rect(), &self.date, self.focus == Some(Field::Date), manual);
        form::field(p, self.time_rect(), &self.time, self.focus == Some(Field::Time), manual);
        form::button(p, self.set_rect(), "Set", true, manual);
        if let Some((message, failed)) = &self.message {
            form::note(p, left, self.date_rect().bottom + 8, column, message, *failed);
        }
        // How it is written.
        p.text(left, self.format_top() - 20, b"Clock", theme::TEXT, true);
        form::choice(p, self.hours_rect(false), "24-hour", !self.format.twelve_hour, true);
        form::choice(p, self.hours_rect(true), "12-hour", self.format.twelve_hour, true);
        p.text(left, self.order_rect(0).top - 20, b"Date format", theme::TEXT, true);
        for (index, order) in ORDERS.iter().enumerate() {
            form::choice(p, self.order_rect(index), order.example(), self.format.order == *order, true);
        }
        // The zone.
        let right = self.right_left();
        p.text(right, top + 50, b"Time zone", theme::TEXT, true);
        let list = self.list_rect();
        p.fill(list, theme::WELL);
        theme::outline(p, list, theme::BORDER);
        with_clip(p, list, |p| {
            for index in self.scroll..self.zones.len() {
                let Some(row) = self.zone_rect(index) else { break };
                let zone = &self.zones[index];
                let chosen = zone.key == self.zone.key;
                if chosen {
                    p.fill(row, if self.unlocked { theme::SELECTION } else { theme::SELECTION_INACTIVE });
                }
                let colour = if self.unlocked || chosen { theme::TEXT } else { theme::TEXT_DIM };
                p.text(row.left + 6, row.top + (ROW - 13) / 2, &fit(&zone.display, row.width() - 12), colour, chosen);
            }
        });
        let has = self.zone.tzi.has_daylight();
        form::switch(p, self.daylight_rect(), has && !self.zone.daylight_disabled, self.unlocked && has, DAYLIGHT);
    }
}

// ── The shell's side ─────────────────────────────────────────────────────

use super::{settings::Section, Pending, Shell};
use crate::win32::clock;

impl Shell {
    /// The Date and time page, as the computer is now; open to changes
    /// when the shell has an administrator's rights already.
    pub(super) fn show_datetime(&mut self) {
        let token = self.acting_token();
        let rights = token.elevated || token.is_legacy();
        let (zone, automatic, format) = (zone::current(), sntp::enabled(), self.clock_format());
        let window = self.settings.as_mut().expect("open");
        let content = window.content_rect();
        let page = window.datetime.get_or_insert_with(|| Page::new(content, rights, zone.clone(), automatic, format));
        page.unlocked |= rights;
        if page.zone.key != zone.key {
            page.zone = zone;
            page.scroll_to_zone();
        } else {
            page.zone = zone;
        }
        page.automatic = automatic;
        page.format = format;
        page.status = sntp::status();
        page.server = sntp::server();
        page.show_time(clock::local_now());
    }

    pub(super) fn datetime_page(&mut self) -> Option<&mut Page> {
        self.settings.as_mut()?.datetime.as_mut()
    }

    /// An administrator agreed: the page takes changes.
    pub(super) fn unlock_datetime(&mut self) {
        self.show_section(Section::DateTime, false);
        if let Some(page) = self.datetime_page() {
            page.unlocked = true;
        }
    }

    fn datetime_said(&mut self, message: String, failed: bool) {
        self.show_datetime();
        if let Some(page) = self.datetime_page() {
            page.message = Some((message, failed));
        }
    }

    /// What the Date and time page asked for.
    pub(super) fn datetime_outcome(&mut self, outcome: Outcome) {
        let unlocked = self.settings.as_ref().and_then(|w| w.datetime.as_ref()).is_some_and(|p| p.unlocked);
        match outcome {
            Outcome::Nothing | Outcome::Redraw => {}
            Outcome::Unlock => self.elevate_then(Pending::DateTime, "Date and time", "OTW Date and Time"),
            // The computer's: only with the page open to changes.
            Outcome::SetTime(_) | Outcome::SetZone(_) | Outcome::SetAutomatic(_) | Outcome::SyncNow if !unlocked => {}
            Outcome::SetTime(local) => {
                let utc = zone::to_utc_us(&zone::current(), local);
                let set = clock::set_now_us(utc);
                let message = if set { "The clock was set." } else { "The clock could not be set." };
                self.datetime_said(message.into(), !set);
            }
            Outcome::SetZone(zone) => {
                zone::save(&zone);
                let message = if zone.observes_daylight() || !zone.tzi.has_daylight() {
                    format!("The time zone is {}.", zone.display)
                } else {
                    "The clock stays on standard time all year.".to_string()
                };
                self.datetime_said(message, false);
            }
            Outcome::SetAutomatic(on) => {
                sntp::set_enabled(on);
                let message = if on { format!("The clock is set from {}.", sntp::server()) } else { "The clock is set by hand.".to_string() };
                self.datetime_said(message, false);
            }
            Outcome::SyncNow => {
                sntp::request_now();
                self.datetime_said(format!("Asking {} for the time...", sntp::server()), false);
            }
            Outcome::SetFormat(format) => {
                format.save(&self.user.clone().unwrap_or_else(crate::win32::security::Token::legacy).hkcu().join("\\"));
                self.show_datetime();
            }
        }
    }

    /// Each moment: the page's clock goes on (and the last attempt at the
    /// time server shows). Whether it needs painting again.
    pub(super) fn tick_datetime(&mut self) -> bool {
        if self.settings.as_ref().is_none_or(|w| w.section != Section::DateTime) {
            return false;
        }
        let status = sntp::status();
        let now = clock::local_now();
        let Some(page) = self.datetime_page() else {
            return false;
        };
        let news = page.status != status;
        page.status = status;
        page.show_time(now) || news
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::clock::format::DateOrder;

    fn page(unlocked: bool) -> Page {
        let mut page = Page::new(Rect::new(203, 33, 837, 557), unlocked, zone::utc(), false, ClockFormat::default());
        page.show_time(SystemTime { year: 2026, month: 11, weekday: 1, day: 30, hour: 9, minute: 5, second: 0, millis: 0 });
        page
    }

    fn center(r: Rect) -> (i32, i32) {
        (r.left + r.width() / 2, r.top + r.height() / 2)
    }

    #[test]
    fn dates_and_times_are_read_as_the_format_writes_them() {
        let dmy = ClockFormat::default();
        let mdy = ClockFormat { twelve_hour: true, order: DateOrder::MonthDayYear };
        let at = |y, m, d, h, min, s| SystemTime::of_us(SystemTime { year: y, month: m, weekday: 0, day: d, hour: h, minute: min, second: s, millis: 0 }.to_us().unwrap());
        assert_eq!(parse("03/04/2026", "14:05", &dmy), Some(at(2026, 4, 3, 14, 5, 0)));
        assert_eq!(parse("03/04/2026", "2:05:09 PM", &mdy), Some(at(2026, 3, 4, 14, 5, 9)));
        assert_eq!(parse("2026-12-31", "23:59:59", &mdy), Some(at(2026, 12, 31, 23, 59, 59)));
        assert_eq!(parse("2026-12-31", "12:00 AM", &mdy), Some(at(2026, 12, 31, 0, 0, 0)));
        assert_eq!(parse("31/02/2026", "10:00", &dmy), None, "no such day");
        assert_eq!(parse("2026-01-01", "25:00", &dmy), None);
        assert_eq!(parse("2026-01-01", "13:00 PM", &dmy), None);
        assert_eq!(parse("yesterday", "10:00", &dmy), None);
    }

    #[test]
    fn the_computers_settings_wait_for_an_administrator() {
        let mut page = page(false);
        for rect in [page.automatic_rect(), page.sync_rect(), page.set_rect(), page.zone_rect(page.scroll).unwrap()] {
            assert_eq!(page.click(center(rect).0, center(rect).1), Outcome::Unlock);
        }
        let (x, y) = center(page.unlock_rect());
        assert_eq!(page.click(x, y), Outcome::Unlock);
        // The user's own clock format needs nobody.
        let (x, y) = center(page.hours_rect(true));
        assert_eq!(page.click(x, y), Outcome::SetFormat(ClockFormat { twelve_hour: true, ..ClockFormat::default() }));
        page.unlocked = true;
        assert_eq!(page.hit(x, y), Some(Hit::Hours(true)));
        let (x, y) = center(page.unlock_rect());
        assert_ne!(page.hit(x, y), Some(Hit::Unlock), "no button once open");
    }

    #[test]
    fn the_time_is_typed_and_set() {
        let mut page = page(true);
        assert_eq!(page.date.text, "30/11/2026");
        assert_eq!(page.time.text, "09:05:00");
        let (x, y) = center(page.time_rect());
        assert_eq!(page.click(x, y), Outcome::Redraw);
        for ch in "10:30".chars() {
            page.key(Key::Char(ch), Mods::default());
        }
        // The fields stay as typed while the clock goes on.
        page.show_time(SystemTime { second: 1, ..page.now });
        assert_eq!(page.time.text, "10:30");
        let expected = SystemTime { year: 2026, month: 11, weekday: 0, day: 30, hour: 10, minute: 30, second: 0, millis: 0 }.to_us().unwrap();
        assert_eq!(page.key(Key::Enter, Mods::default()), Outcome::SetTime(expected));
        assert!(page.focus.is_none());
        // Nonsense is refused, with the reason.
        page.focus = Some(Field::Date);
        page.date = Edit::new("soon", false);
        assert_eq!(page.submit(), Outcome::Redraw);
        assert!(page.message.as_ref().unwrap().1);
        // While the clock is set from the network, not by hand.
        page.automatic = true;
        assert_eq!(page.submit(), Outcome::Nothing);
        let (x, y) = center(page.date_rect());
        assert_eq!(page.click(x, y), Outcome::Nothing);
        let (x, y) = center(page.automatic_rect());
        assert_eq!(page.click(x, y), Outcome::SetAutomatic(false));
    }

    #[test]
    fn a_zone_is_chosen_from_the_list_and_daylight_saving_turned_off() {
        let mut page = page(true);
        let utc_row = page.zones.iter().position(|z| z.key == "UTC").unwrap();
        assert!(page.zone_rect(utc_row).is_some(), "the zone in use is in view");
        let berlin = page.zones.iter().position(|z| z.key == "W. Europe Standard Time").unwrap();
        while page.zone_rect(berlin).is_none() {
            page.wheel(-1);
        }
        let (x, y) = center(page.zone_rect(berlin).unwrap());
        let Outcome::SetZone(zone) = page.click(x, y) else { panic!("a zone") };
        assert_eq!(zone.key, "W. Europe Standard Time");
        page.zone = zone;
        let (x, y) = center(page.daylight_rect());
        let Outcome::SetZone(zone) = page.click(x, y) else { panic!("the same zone") };
        assert!(zone.daylight_disabled && zone.key == "W. Europe Standard Time");
        // A zone without daylight saving has nothing to turn off.
        page.zone = zone::utc();
        assert_eq!(page.click(x, y), Outcome::Nothing);
        page.wheel(100);
        assert_eq!(page.scroll, 0);
        page.wheel(-100);
        assert_eq!(page.scroll, page.zones.len() - page.visible_rows());
    }

    #[test]
    fn the_page_fits_the_window() {
        let page = page(false);
        assert!(page.order_rect(2).right <= page.list_rect().left, "the columns do not overlap");
        assert!(page.daylight_rect().bottom <= page.rect.bottom);
        assert!(page.order_rect(0).bottom < page.rect.bottom);
        let mut surface = crate::win32::gfx::Surface::new(840, 560, 24);
        let clip = crate::win32::gfx::Region::from_rect(surface.bounds());
        let mut p = Painter { surface: &mut surface, clip, ox: 0, oy: 0 };
        page.paint(&mut p);
        assert_eq!(surface.get(page.unlock_rect().left + 40, page.unlock_rect().top + 3), Some(theme::ACCENT_STRONG));
    }
}
