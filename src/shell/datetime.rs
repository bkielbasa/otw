//! The Date and time page of the Settings window, in two tabs. **Date and
//! time:** the time now, setting it (by hand, or from a time server), the
//! time zone with its daylight saving, and how the clock is written (24 or
//! 12 hours, the date's order). **Calendar and clocks:** what the
//! taskbar's clock shows (the date, the seconds), the calendar's weeks
//! (the day they start on, which is a year's first, their numbers), the
//! public holidays it marks (off by default, and whose), and up to three
//! clocks for other places.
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
use crate::shell::glyphs::{self, Draw};

use super::clock::{find_places, holiday_region, OtherClock, Place, Prefs, MAX_CLOCKS};
use super::form::{self, BUTTON_H, FIELD_H, SWITCH_H};
use super::{fit, with_clip, Edit, Key, Mods};
use crate::win32::clock::calendar::WeekRule;
use crate::win32::clock::holidays::REGIONS;
use crate::win32::clock::format::{self as clock_format, ClockFormat, ORDERS};
use crate::win32::clock::{sntp, zone, SystemTime, Zone};
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::Painter;

const ROW: i32 = 20;
const AUTOMATIC: &str = "Set the time automatically";
const DAYLIGHT: &str = "Adjust for daylight saving time";
const SHOW_DATE: &str = "Show the date";
const SECONDS: &str = "Show seconds";
const WEEK_NUMBERS: &str = "Show week numbers";
const HOLIDAYS: &str = "Show public holidays";
/// Room the tabs take over the page's content.
const TABS_H: i32 = 34;
const CLOCK_ROW: i32 = 32;

/// The page's tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    DateTime,
    Calendar,
}

pub const TABS: [Tab; 2] = [Tab::DateTime, Tab::Calendar];

impl Tab {
    pub fn label(self) -> &'static str {
        match self {
            Self::DateTime => "Date and time",
            Self::Calendar => "Calendar and clocks",
        }
    }
}

/// The first days of the week to choose from (None: the usual one for the
/// user's date format).
pub const FIRST_DAYS: [(Option<u8>, &str); 4] = [(None, "Usual"), (Some(1), "Monday"), (Some(0), "Sunday"), (Some(6), "Saturday")];
/// Which week is a year's first.
pub const WEEK_RULES: [(Option<WeekRule>, &str); 4] = [(None, "Usual"), (Some(WeekRule::FirstFourDays), "ISO 8601"), (Some(WeekRule::FirstDay), "Has 1 Jan"), (Some(WeekRule::FirstFullWeek), "Full week")];

/// Choosing a place for another clock.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Adding {
    /// What is typed to find it.
    pub find: Edit,
    /// The places found.
    pub places: Vec<Place>,
    pub scroll: usize,
}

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
    /// The user's clock choices.
    SetPrefs(Prefs),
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
    Tab(Tab),
    ShowDate,
    Seconds,
    FirstDay(usize),
    WeekRule(usize),
    WeekNumbers,
    Holidays,
    /// A region of `holidays::REGIONS`, whose holidays to show.
    Region(usize),
    /// Another clock's name, to rename it.
    ClockName(usize),
    Remove(usize),
    Add,
    Find,
    /// A place found, to add.
    Place(usize),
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
    pub tab: Tab,
    /// The user's clock choices.
    pub prefs: Prefs,
    /// A place being chosen for another clock.
    pub adding: Option<Adding>,
    /// Another clock being renamed: which, and its name as typed.
    pub naming: Option<(usize, Edit)>,
    /// The first region the list of regions shows.
    pub region_scroll: usize,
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
            tab: Tab::DateTime,
            prefs: Prefs::default(),
            adding: None,
            naming: None,
            region_scroll: 0,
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
        self.rect.top + 14 + TABS_H
    }

    pub fn tab_rect(&self, tab: Tab) -> Rect {
        let i = TABS.iter().position(|&t| t == tab).unwrap_or(0) as i32;
        Rect::sized(self.left() + i * 156, self.rect.top + 56, 150, BUTTON_H)
    }

    /// The width of a column (the page has two).
    fn column(&self) -> i32 {
        ((self.rect.width() - 54) / 2).max(200)
    }

    fn right_left(&self) -> i32 {
        self.left() + self.column() + 18
    }

    pub fn unlock_rect(&self) -> Rect {
        Rect::sized(self.rect.right - 18 - 150, self.rect.top + 14, 150, BUTTON_H)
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
        if let Some(&tab) = TABS.iter().find(|&&t| self.tab_rect(t).contains(x, y)) {
            return Some(Hit::Tab(tab));
        }
        if self.tab == Tab::Calendar {
            return self.calendar_hit(x, y);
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

    /// Where the wheel scrolls a list: the zones, or the places found.
    pub fn scroll_rect(&self) -> Rect {
        match self.tab {
            Tab::DateTime => self.list_rect(),
            Tab::Calendar if self.adding.is_some() => self.places_rect(),
            Tab::Calendar => self.regions_rect(),
        }
    }

    pub fn wheel(&mut self, lines: i32) {
        if self.tab == Tab::Calendar {
            let visible = self.place_rows();
            if let Some(adding) = &mut self.adding {
                let max = adding.places.len().saturating_sub(visible) as i32;
                adding.scroll = (adding.scroll as i32 - lines * 3).clamp(0, max.max(0)) as usize;
            } else {
                let max = REGIONS.len().saturating_sub(self.region_rows()) as i32;
                self.region_scroll = (self.region_scroll as i32 - lines * 3).clamp(0, max.max(0)) as usize;
            }
            return;
        }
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
        let hit = self.hit(x, y);
        // A name being typed is kept when the click is elsewhere.
        if self.naming.is_some() && !matches!(hit, Some(Hit::ClockName(_))) {
            let kept = self.keep_name();
            if kept != Outcome::Nothing {
                return kept;
            }
        }
        let Some(hit) = hit else {
            return Outcome::Nothing;
        };
        if let Hit::Tab(tab) = hit {
            self.tab = tab;
            self.focus = None;
            self.adding = None;
            self.naming = None;
            self.scroll_to_region();
            return Outcome::Redraw;
        }
        if self.tab == Tab::Calendar {
            return self.calendar_click(hit);
        }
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
            _ => Outcome::Nothing,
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

    /// The text box that has the keyboard, and where it is: a clock's
    /// name, the place being found, the date or the time.
    pub fn text_box(&self) -> Option<(&Edit, Rect)> {
        if self.tab == Tab::Calendar {
            if let Some((index, edit)) = &self.naming {
                return Some((edit, self.clock_name_rect(*index)));
            }
            return self.adding.as_ref().map(|a| (&a.find, self.find_rect()));
        }
        match self.focus? {
            Field::Date => Some((&self.date, self.date_rect())),
            Field::Time => Some((&self.time, self.time_rect())),
        }
    }

    pub fn text_box_mut(&mut self) -> Option<&mut Edit> {
        if self.tab == Tab::Calendar {
            if let Some((_, edit)) = &mut self.naming {
                return Some(edit);
            }
            return self.adding.as_mut().map(|a| &mut a.find);
        }
        match self.focus? {
            Field::Date => Some(&mut self.date),
            Field::Time => Some(&mut self.time),
        }
    }

    pub fn key(&mut self, key: Key, mods: Mods) -> Outcome {
        if self.tab == Tab::Calendar {
            return self.calendar_key(key, mods);
        }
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
        p.fill(r, theme::surface());
        let (left, top) = (self.left(), self.top());
        let column = self.column();
        p.utext(left, r.top + 14, "Date and time", theme::text(), true);
        if !self.unlocked && self.tab == Tab::DateTime {
            form::unlock_button(p, self.unlock_rect());
        }
        for tab in TABS {
            form::choice(p, self.tab_rect(tab), tab.label(), self.tab == tab, true);
        }
        let about = match self.tab {
            Tab::DateTime => "The clock, the time zone, and how the time is written.",
            Tab::Calendar => "The taskbar's clock, the calendar's weeks, and clocks for other places.",
        };
        p.utext(left, r.top + 32, &fit(about, r.right - 18 - left - 160), theme::text_dim(), false);
        if self.tab == Tab::Calendar {
            return self.paint_calendar(p);
        }
        // The time now.
        let now = self.now;
        let time = self.format.time_seconds(now.hour as i32, now.minute as i32, now.second as i32);
        p.utext(left, top + 50, &time, theme::text(), true);
        let date = self.format.long_date(now.weekday as usize, now.day as i32, (now.month as usize).saturating_sub(1), now.year as i32);
        p.utext(left, top + 68, &fit(&date, column), theme::text(), false);
        p.utext(left, top + 86, &fit(&self.zone.display, column), theme::text_dim(), false);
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
        p.utext(left, self.manual_top() - 20, "Set the date and time", theme::text(), true);
        let manual = self.manual();
        form::field(p, self.date_rect(), &self.date, self.focus == Some(Field::Date), manual);
        form::field(p, self.time_rect(), &self.time, self.focus == Some(Field::Time), manual);
        form::button(p, self.set_rect(), "Set", true, manual);
        if let Some((message, failed)) = &self.message {
            form::note(p, left, self.date_rect().bottom + 8, column, message, *failed);
        }
        // How it is written.
        p.utext(left, self.format_top() - 20, "Clock", theme::text(), true);
        form::choice(p, self.hours_rect(false), "24-hour", !self.format.twelve_hour, true);
        form::choice(p, self.hours_rect(true), "12-hour", self.format.twelve_hour, true);
        p.utext(left, self.order_rect(0).top - 20, "Date format", theme::text(), true);
        for (index, order) in ORDERS.iter().enumerate() {
            form::choice(p, self.order_rect(index), order.example(), self.format.order == *order, true);
        }
        // The zone.
        let right = self.right_left();
        p.utext(right, top + 50, "Time zone", theme::text(), true);
        let list = self.list_rect();
        p.fill(list, theme::well());
        theme::outline(p, list, theme::border());
        with_clip(p, list, |p| {
            for index in self.scroll..self.zones.len() {
                let Some(row) = self.zone_rect(index) else { break };
                let zone = &self.zones[index];
                let chosen = zone.key == self.zone.key;
                if chosen {
                    p.fill(row, if self.unlocked { theme::selection() } else { theme::selection_inactive() });
                }
                let colour = if self.unlocked || chosen { theme::text() } else { theme::text_dim() };
                p.utext(row.left + 6, row.top + (ROW - 13) / 2, &fit(&zone.display, row.width() - 12), colour, chosen);
            }
        });
        let has = self.zone.tzi.has_daylight();
        form::switch(p, self.daylight_rect(), has && !self.zone.daylight_disabled, self.unlocked && has, DAYLIGHT);
    }
}

// ── Calendar and clocks ──────────────────────────────────────────────────

impl Page {
    /// The top of the Calendar and clocks tab's content.
    fn calendar_top(&self) -> i32 {
        self.top() + 40
    }

    pub fn show_date_rect(&self) -> Rect {
        form::switch_rect(self.left(), self.calendar_top() + 22, SHOW_DATE)
    }

    pub fn seconds_rect(&self) -> Rect {
        form::switch_rect(self.left(), self.calendar_top() + 50, SECONDS)
    }

    /// A choice of four in a row of the left column.
    fn quarter(&self, index: usize, top: i32) -> Rect {
        let width = (self.column() - 18) / 4;
        Rect::sized(self.left() + index as i32 * (width + 6), top, width, BUTTON_H)
    }

    pub fn first_day_rect(&self, index: usize) -> Rect {
        self.quarter(index, self.calendar_top() + 132)
    }

    pub fn week_rule_rect(&self, index: usize) -> Rect {
        self.quarter(index, self.calendar_top() + 184)
    }

    pub fn week_numbers_rect(&self) -> Rect {
        form::switch_rect(self.left(), self.calendar_top() + 222, WEEK_NUMBERS)
    }

    pub fn holidays_rect(&self) -> Rect {
        form::switch_rect(self.left(), self.calendar_top() + 302, HOLIDAYS)
    }

    /// The list of regions whose holidays can be shown.
    pub fn regions_rect(&self) -> Rect {
        let top = self.holidays_rect().bottom + 8;
        Rect::new(self.left(), top, self.left() + self.column(), (self.rect.bottom - 18).max(top + ROW))
    }

    pub fn region_rows(&self) -> usize {
        (self.regions_rect().height() / ROW).max(1) as usize
    }

    pub fn region_rect(&self, index: usize) -> Option<Rect> {
        let row = index.checked_sub(self.region_scroll)?;
        if row >= self.region_rows() || index >= REGIONS.len() {
            return None;
        }
        let list = self.regions_rect();
        Some(Rect::sized(list.left, list.top + row as i32 * ROW, list.width(), ROW))
    }

    /// The region holidays are shown for (chosen, or the time zone's
    /// country's), as an index of `REGIONS`.
    pub fn region(&self) -> Option<usize> {
        let code = holiday_region(&self.prefs, &self.zone)?;
        REGIONS.iter().position(|r| r.code == code)
    }

    /// The list shows the region holidays are shown for.
    fn scroll_to_region(&mut self) {
        if let Some(index) = self.region() {
            let visible = self.region_rows();
            if index < self.region_scroll || index >= self.region_scroll + visible {
                self.region_scroll = index.saturating_sub(visible / 2).min(REGIONS.len().saturating_sub(visible));
            }
        }
    }

    fn clock_top(&self, index: usize) -> i32 {
        self.calendar_top() + 42 + index as i32 * CLOCK_ROW
    }

    pub fn clock_name_rect(&self, index: usize) -> Rect {
        Rect::sized(self.right_left(), self.clock_top(index), 130, FIELD_H)
    }

    pub fn remove_rect(&self, index: usize) -> Rect {
        Rect::sized(self.rect.right - 18 - 70, self.clock_top(index), 70, BUTTON_H)
    }

    pub fn add_rect(&self) -> Rect {
        Rect::sized(self.right_left(), self.clock_top(self.prefs.clocks.len()) + 4, 110, BUTTON_H)
    }

    pub fn find_rect(&self) -> Rect {
        Rect::new(self.right_left(), self.add_rect().bottom + 10, self.rect.right - 18, self.add_rect().bottom + 10 + FIELD_H)
    }

    pub fn places_rect(&self) -> Rect {
        let top = self.find_rect().bottom + 6;
        Rect::new(self.right_left(), top, self.rect.right - 18, (self.rect.bottom - 18).max(top + ROW))
    }

    pub fn place_rows(&self) -> usize {
        (self.places_rect().height() / ROW).max(1) as usize
    }

    pub fn place_rect(&self, index: usize) -> Option<Rect> {
        let adding = self.adding.as_ref()?;
        let row = index.checked_sub(adding.scroll)?;
        if row >= self.place_rows() || index >= adding.places.len() {
            return None;
        }
        let list = self.places_rect();
        Some(Rect::sized(list.left, list.top + row as i32 * ROW, list.width(), ROW))
    }

    fn calendar_hit(&self, x: i32, y: i32) -> Option<Hit> {
        let mut candidates = vec![(self.show_date_rect(), Hit::ShowDate), (self.seconds_rect(), Hit::Seconds), (self.week_numbers_rect(), Hit::WeekNumbers), (self.holidays_rect(), Hit::Holidays)];
        candidates.extend((self.region_scroll..REGIONS.len()).filter_map(|i| Some((self.region_rect(i)?, Hit::Region(i)))));
        candidates.extend((0..FIRST_DAYS.len()).map(|i| (self.first_day_rect(i), Hit::FirstDay(i))));
        candidates.extend((0..WEEK_RULES.len()).map(|i| (self.week_rule_rect(i), Hit::WeekRule(i))));
        for index in 0..self.prefs.clocks.len() {
            candidates.push((self.clock_name_rect(index), Hit::ClockName(index)));
            candidates.push((self.remove_rect(index), Hit::Remove(index)));
        }
        candidates.push((self.add_rect(), Hit::Add));
        if let Some(adding) = &self.adding {
            candidates.push((self.find_rect(), Hit::Find));
            candidates.extend((adding.scroll..adding.places.len()).filter_map(|i| Some((self.place_rect(i)?, Hit::Place(i)))));
        }
        candidates.into_iter().find(|(r, _)| r.contains(x, y)).map(|(_, hit)| hit)
    }

    fn with_prefs(&self, change: impl FnOnce(&mut Prefs)) -> Outcome {
        let mut prefs = self.prefs.clone();
        change(&mut prefs);
        if prefs == self.prefs {
            Outcome::Nothing
        } else {
            Outcome::SetPrefs(prefs)
        }
    }

    /// The name being typed for a clock, kept (an empty one is not).
    fn keep_name(&mut self) -> Outcome {
        let Some((index, edit)) = self.naming.take() else {
            return Outcome::Nothing;
        };
        let name = edit.text.trim().to_owned();
        if name.is_empty() {
            return Outcome::Redraw;
        }
        match self.with_prefs(|p| {
            if let Some(clock) = p.clocks.get_mut(index) {
                clock.name = name;
            }
        }) {
            Outcome::Nothing => Outcome::Redraw,
            outcome => outcome,
        }
    }

    /// A place picked: a clock for it.
    fn add_place(&mut self, index: usize) -> Outcome {
        let Some(place) = self.adding.as_ref().and_then(|a| a.places.get(index)).cloned() else {
            return Outcome::Nothing;
        };
        self.adding = None;
        self.with_prefs(|p| {
            if p.clocks.len() < MAX_CLOCKS {
                p.clocks.push(OtherClock { name: place.name, zone: place.zone });
            }
        })
    }

    fn calendar_click(&mut self, hit: Hit) -> Outcome {
        match hit {
            Hit::ShowDate => self.with_prefs(|p| p.date = !p.date),
            Hit::Seconds => self.with_prefs(|p| p.seconds = !p.seconds),
            Hit::WeekNumbers => self.with_prefs(|p| p.week_numbers = !p.week_numbers),
            Hit::Holidays => self.with_prefs(|p| p.holidays = !p.holidays),
            Hit::Region(index) => self.with_prefs(|p| p.holiday_region = Some(REGIONS[index].code.into())),
            Hit::FirstDay(index) => self.with_format(|f| f.first_day = FIRST_DAYS[index].0),
            Hit::WeekRule(index) => self.with_format(|f| f.week_rule = WEEK_RULES[index].0),
            Hit::ClockName(index) => {
                let name = self.prefs.clocks[index].name.clone();
                self.naming = Some((index, Edit::new(&name, true)));
                self.adding = None;
                Outcome::Redraw
            }
            Hit::Remove(index) => self.with_prefs(|p| {
                p.clocks.remove(index);
            }),
            Hit::Add if self.prefs.clocks.len() < MAX_CLOCKS => {
                self.adding = Some(Adding { places: find_places(""), ..Adding::default() });
                Outcome::Redraw
            }
            Hit::Find => Outcome::Nothing,
            Hit::Place(index) => self.add_place(index),
            _ => Outcome::Nothing,
        }
    }

    fn calendar_key(&mut self, key: Key, mods: Mods) -> Outcome {
        if let Some((_, edit)) = &mut self.naming {
            return match key {
                Key::Enter => self.keep_name(),
                Key::Escape => {
                    self.naming = None;
                    Outcome::Redraw
                }
                key if edit.key(key, mods) => Outcome::Redraw,
                _ => Outcome::Nothing,
            };
        }
        let Some(adding) = &mut self.adding else {
            return Outcome::Nothing;
        };
        match key {
            Key::Escape => {
                self.adding = None;
                Outcome::Redraw
            }
            Key::Enter if !adding.places.is_empty() => self.add_place(0),
            key if adding.find.key(key, mods) => {
                adding.places = find_places(&adding.find.text);
                adding.scroll = 0;
                Outcome::Redraw
            }
            _ => Outcome::Nothing,
        }
    }

    fn paint_calendar(&self, p: &mut Painter<'_>) {
        let left = self.left();
        let top = self.calendar_top();
        let column = self.column();
        // The taskbar's clock.
        p.utext(left, top, "Taskbar clock", theme::text(), true);
        form::switch(p, self.show_date_rect(), self.prefs.date, true, SHOW_DATE);
        form::switch(p, self.seconds_rect(), self.prefs.seconds, true, SECONDS);
        // The calendar's weeks.
        p.utext(left, top + 92, "Calendar", theme::text(), true);
        p.utext(left, top + 114, "First day of the week", theme::text_dim(), false);
        for (index, (day, label)) in FIRST_DAYS.iter().enumerate() {
            form::choice(p, self.first_day_rect(index), label, self.format.first_day == *day, true);
        }
        p.utext(left, top + 166, "Week 1 of the year", theme::text_dim(), false);
        for (index, (rule, label)) in WEEK_RULES.iter().enumerate() {
            form::choice(p, self.week_rule_rect(index), label, self.format.week_rule == *rule, true);
        }
        form::switch(p, self.week_numbers_rect(), self.prefs.week_numbers, true, WEEK_NUMBERS);
        let weeks = self.format.weeks();
        let today = crate::win32::clock::calendar::Date::of_system(&self.now);
        let note = format!(
            "Weeks start on {}; today is in week {}.",
            clock_format::day_name(weeks.first_day as usize),
            weeks.number(today).1
        );
        form::note(p, left, self.week_numbers_rect().bottom + 8, column, &note, false);
        // Public holidays: whose.
        p.utext(left, top + 282, "Public holidays", theme::text(), true);
        form::switch(p, self.holidays_rect(), self.prefs.holidays, true, HOLIDAYS);
        let list = self.regions_rect();
        p.fill(list, theme::well());
        theme::outline(p, list, theme::border());
        let chosen = self.region();
        with_clip(p, list, |p| {
            for index in self.region_scroll..REGIONS.len() {
                let Some(row) = self.region_rect(index) else { break };
                let on = chosen == Some(index);
                if on {
                    p.fill(row, if self.prefs.holidays { theme::selection() } else { theme::selection_inactive() });
                }
                let colour = if self.prefs.holidays || on { theme::text() } else { theme::text_dim() };
                p.utext(row.left + 6, row.top + (ROW - 13) / 2, &fit(REGIONS[index].name, row.width() - 12), colour, on);
            }
        });
        // Other clocks.
        let right = self.right_left();
        p.utext(right, top, "Other clocks", theme::text(), true);
        form::note(p, right, top + 18, self.rect.right - 18 - right, "Up to three, in the clock's panel and its tip.", false);
        for (index, other) in self.prefs.clocks.iter().enumerate() {
            let name = self.clock_name_rect(index);
            match &self.naming {
                Some((at, edit)) if *at == index => form::field(p, name, edit, true, true),
                _ => form::field(p, name, &Edit::new(&other.name, false), false, true),
            }
            let zone = crate::win32::clock::zone::find(&other.zone).map(|z| super::clock::zone_offset(&z.display)).unwrap_or_default();
            let remove = self.remove_rect(index);
            let room = remove.left - 8 - (name.right + 8);
            p.utext(name.right + 8, name.top + 5, &fit(&zone, room), theme::text_dim(), false);
            form::button(p, remove, "Remove", false, true);
        }
        form::button(p, self.add_rect(), "Add a clock", false, self.prefs.clocks.len() < MAX_CLOCKS);
        if let Some(adding) = &self.adding {
            let find = self.find_rect();
            form::field(p, find, &adding.find, true, true);
            if adding.find.text.is_empty() {
                p.utext(find.left + 8, find.top + 5, "Type a city or a time zone", theme::text_dim(), false);
            }
            let list = self.places_rect();
            p.fill(list, theme::well());
            theme::outline(p, list, theme::border());
            with_clip(p, list, |p| {
                for index in adding.scroll..adding.places.len() {
                    let Some(row) = self.place_rect(index) else { break };
                    let place = &adding.places[index];
                    let offset = String::from(&place.offset);
                    let offset_w = glyphs::width(&offset);
                    p.utext(row.left + 6, row.top + (ROW - 13) / 2, &fit(&place.name, row.width() - offset_w - 24), theme::text(), false);
                    p.utext(row.right - 6 - offset_w, row.top + (ROW - 13) / 2, &offset, theme::text_dim(), false);
                }
            });
            if adding.places.is_empty() {
                form::note(p, list.left + 6, list.top + 4, list.width() - 12, "No place or zone by that name.", false);
            }
        }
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
        let (zone, automatic, format, prefs) = (zone::current(), sntp::enabled(), self.clock_format(), self.clock_prefs());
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
        page.prefs = prefs;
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
            Outcome::SetPrefs(prefs) => {
                prefs.save(&self.user.clone().unwrap_or_else(crate::win32::security::Token::legacy).hkcu().join("\\"));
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
        let mdy = ClockFormat { twelve_hour: true, order: DateOrder::MonthDayYear, ..ClockFormat::default() };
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

    fn typed(page: &mut Page, text: &str) -> Outcome {
        let mut last = Outcome::Nothing;
        for ch in text.chars() {
            last = page.key(Key::Char(ch), Mods::default());
        }
        last
    }

    #[test]
    fn the_calendar_tab_sets_the_taskbar_clock_and_the_weeks() {
        let mut page = page(false);
        let (x, y) = center(page.tab_rect(Tab::Calendar));
        assert_eq!(page.click(x, y), Outcome::Redraw);
        assert_eq!(page.tab, Tab::Calendar);
        // The user's own: no administrator needed.
        let (x, y) = center(page.seconds_rect());
        assert_eq!(page.click(x, y), Outcome::SetPrefs(Prefs { seconds: true, ..Prefs::default() }));
        let (x, y) = center(page.show_date_rect());
        assert_eq!(page.click(x, y), Outcome::SetPrefs(Prefs { date: false, ..Prefs::default() }));
        let (x, y) = center(page.week_numbers_rect());
        assert_eq!(page.click(x, y), Outcome::SetPrefs(Prefs { week_numbers: true, ..Prefs::default() }));
        // Weeks from Sunday; the US rule; and back to the usual.
        let (x, y) = center(page.first_day_rect(2));
        assert_eq!(page.click(x, y), Outcome::SetFormat(ClockFormat { first_day: Some(0), ..ClockFormat::default() }));
        let (x, y) = center(page.week_rule_rect(2));
        assert_eq!(page.click(x, y), Outcome::SetFormat(ClockFormat { week_rule: Some(WeekRule::FirstDay), ..ClockFormat::default() }));
        page.format.first_day = Some(6);
        let (x, y) = center(page.first_day_rect(0));
        assert_eq!(page.click(x, y), Outcome::SetFormat(ClockFormat::default()));
        // The first tab's controls are not there.
        let (x, y) = center(page.zone_rect(page.scroll).unwrap_or(page.list_rect()));
        assert!(!matches!(page.click(x, y), Outcome::SetZone(_) | Outcome::Unlock));
        // Back to the first tab.
        let (x, y) = center(page.tab_rect(Tab::DateTime));
        page.click(x, y);
        assert_eq!(page.tab, Tab::DateTime);
    }

    #[test]
    fn other_clocks_are_added_by_place_renamed_and_removed() {
        let mut page = page(false);
        page.tab = Tab::Calendar;
        let (x, y) = center(page.add_rect());
        assert_eq!(page.click(x, y), Outcome::Redraw);
        assert!(page.adding.as_ref().unwrap().places.len() > 100, "every place to begin with");
        assert_eq!(typed(&mut page, "lond"), Outcome::Redraw);
        let places = &page.adding.as_ref().unwrap().places;
        assert_eq!((places.len(), places[0].name.as_str()), (9, "London"), "London first, then its zone's other places");
        let (x, y) = center(page.place_rect(0).unwrap());
        let london = OtherClock { name: "London".into(), zone: "GMT Standard Time".into() };
        assert_eq!(page.click(x, y), Outcome::SetPrefs(Prefs { clocks: vec![london.clone()], ..Prefs::default() }));
        assert!(page.adding.is_none());
        // Enter takes the first found.
        page.prefs.clocks = vec![london.clone()];
        let (x, y) = center(page.add_rect());
        page.click(x, y);
        typed(&mut page, "tokyo");
        let Outcome::SetPrefs(prefs) = page.key(Key::Enter, Mods::default()) else { panic!("added") };
        assert_eq!(prefs.clocks[1], OtherClock { name: "Tokyo".into(), zone: "Tokyo Standard Time".into() });
        // Esc gives up; nothing found says so.
        let (x, y) = center(page.add_rect());
        page.click(x, y);
        typed(&mut page, "zzz");
        assert!(page.adding.as_ref().unwrap().places.is_empty());
        assert_eq!(page.key(Key::Enter, Mods::default()), Outcome::Nothing);
        assert_eq!(page.key(Key::Escape, Mods::default()), Outcome::Redraw);
        assert!(page.adding.is_none());
        // Renamed: click the name, type, Enter.
        page.prefs.clocks = vec![london.clone(), prefs.clocks[1].clone()];
        let (x, y) = center(page.clock_name_rect(0));
        assert_eq!(page.click(x, y), Outcome::Redraw);
        typed(&mut page, "Mum");
        let Outcome::SetPrefs(renamed) = page.key(Key::Enter, Mods::default()) else { panic!("renamed") };
        assert_eq!(renamed.clocks[0], OtherClock { name: "Mum".into(), zone: "GMT Standard Time".into() });
        // A click elsewhere keeps the name typed too; an empty one is not kept.
        let (x, y) = center(page.clock_name_rect(1));
        page.click(x, y);
        typed(&mut page, "Office");
        let (x, y) = center(page.seconds_rect());
        assert!(matches!(page.click(x, y), Outcome::SetPrefs(p) if p.clocks[1].name == "Office"));
        let (x, y) = center(page.clock_name_rect(1));
        page.click(x, y);
        page.key(Key::Backspace, Mods::default());
        assert_eq!(page.key(Key::Enter, Mods::default()), Outcome::Redraw);
        // Removed.
        let (x, y) = center(page.remove_rect(0));
        assert_eq!(page.click(x, y), Outcome::SetPrefs(Prefs { clocks: vec![prefs.clocks[1].clone()], ..Prefs::default() }));
        // Three at most: Add does nothing then.
        page.prefs.clocks = vec![london.clone(), london.clone(), london];
        let (x, y) = center(page.add_rect());
        assert_eq!(page.click(x, y), Outcome::Nothing);
        assert!(page.adding.is_none());
    }

    #[test]
    fn the_calendar_tab_fits_and_its_list_scrolls() {
        let mut page = page(false);
        page.tab = Tab::Calendar;
        page.prefs.clocks = vec![OtherClock { name: "London".into(), zone: "GMT Standard Time".into() }; 2];
        let (x, y) = center(page.add_rect());
        page.click(x, y);
        let r = page.rect;
        for rect in [page.week_rule_rect(3), page.first_day_rect(3), page.week_numbers_rect()] {
            assert!(rect.right <= page.right_left() - 8 && rect.bottom <= r.bottom, "{rect:?}");
        }
        assert!(page.places_rect().bottom <= r.bottom && page.places_rect().height() >= 5 * ROW);
        assert_eq!(page.scroll_rect(), page.places_rect());
        page.wheel(-1);
        assert_eq!(page.adding.as_ref().unwrap().scroll, 3);
        page.wheel(10);
        assert_eq!(page.adding.as_ref().unwrap().scroll, 0);
        let mut surface = crate::win32::gfx::Surface::new(840, 560, 24);
        let clip = crate::win32::gfx::Region::from_rect(surface.bounds());
        let mut p = Painter { surface: &mut surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
        page.paint(&mut p);
        assert_eq!(surface.get(page.tab_rect(Tab::Calendar).left + 3, page.tab_rect(Tab::Calendar).top + 3), Some(theme::selection()), "the tab chosen");
    }

    #[test]
    fn public_holidays_are_turned_on_and_their_region_chosen() {
        let mut page = page(false);
        page.zone = zone::find("Central European Standard Time").unwrap();
        let (x, y) = center(page.tab_rect(Tab::Calendar));
        page.click(x, y);
        // Off by default; the region the time zone's country's (Poland)
        // until one is chosen, and the list shows it.
        assert!(!page.prefs.holidays);
        let poland = REGIONS.iter().position(|r| r.code == "PL").unwrap();
        assert_eq!(page.region(), Some(poland));
        assert!(page.region_rect(poland).is_some(), "scrolled to it");
        let (x, y) = center(page.holidays_rect());
        assert_eq!(page.click(x, y), Outcome::SetPrefs(Prefs { holidays: true, ..Prefs::default() }));
        page.prefs.holidays = true;
        // Another region, by a click on it.
        page.wheel(100);
        assert_eq!(page.region_scroll, 0);
        let (x, y) = center(page.region_rect(1).unwrap());
        assert_eq!(page.click(x, y), Outcome::SetPrefs(Prefs { holidays: true, holiday_region: Some(REGIONS[1].code.into()), ..Prefs::default() }));
        // The wheel over the list scrolls it, to its end and no further.
        assert_eq!(page.scroll_rect(), page.regions_rect());
        page.wheel(-1);
        assert_eq!(page.region_scroll, 3);
        page.wheel(-100);
        assert_eq!(page.region_scroll, REGIONS.len() - page.region_rows());
        // It fits under the weeks, in the left column, at least four rows.
        let r = page.regions_rect();
        assert!(r.top > page.week_numbers_rect().bottom + 24 && r.bottom <= page.rect.bottom && r.right <= page.right_left() - 8, "{r:?}");
        assert!(page.region_rows() >= 4, "{}", page.region_rows());
        let mut surface = crate::win32::gfx::Surface::new(840, 560, 24);
        let clip = crate::win32::gfx::Region::from_rect(surface.bounds());
        let mut p = Painter { surface: &mut surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
        page.prefs.holiday_region = Some(REGIONS[REGIONS.len() - 1].code.into());
        page.paint(&mut p);
        let last = page.region_rect(REGIONS.len() - 1).unwrap();
        assert_eq!(surface.get(last.left + 2, last.top + 2), Some(theme::selection()), "the region chosen");
    }

    #[test]
    fn the_page_fits_the_window() {
        let page = page(false);
        assert!(page.order_rect(2).right <= page.list_rect().left, "the columns do not overlap");
        assert!(page.daylight_rect().bottom <= page.rect.bottom);
        assert!(page.order_rect(0).bottom < page.rect.bottom);
        let mut surface = crate::win32::gfx::Surface::new(840, 560, 24);
        let clip = crate::win32::gfx::Region::from_rect(surface.bounds());
        let mut p = Painter { surface: &mut surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
        page.paint(&mut p);
        assert_eq!(surface.get(page.unlock_rect().left + 40, page.unlock_rect().top + 3), Some(theme::accent_strong()));
    }
}
