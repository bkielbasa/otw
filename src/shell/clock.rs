//! The clock: what the taskbar shows of it, the user's choices for it,
//! the other clocks (a city or zone each, with its own daylight saving),
//! and the calendar in the clock's panel (Win+Alt+D, or a click on the
//! clock): a month as a grid of weeks with today marked, zooming out to
//! months and years, moving by mouse, wheel and keys, and counting the
//! days to a date or across a range.
//!
//! The panel itself (placing, focus, speaking) is `panel`'s; its pages are
//! `quick`'s. Everything here is a function of the calendar's state, the
//! date and the user's choices; drawing is last. The calendar's maths
//! (weeks, the month grid, spans) is `win32::clock::calendar`'s.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::fold;
use super::panel::{self, Focus, Item, Point, Role, TEXT};
use super::quick::{Id, Outcome, Quick, View};
use super::settings::Section;
use super::{Key, Mods};
use crate::win32::clock::calendar::{self, Date, Weeks, GRID_ROWS};
use crate::win32::clock::format::{self, ClockFormat};
use crate::win32::clock::{holidays, zone, SystemTime, Zone};
use crate::win32::gfx::{Rect, Rgb};
use crate::win32::registry;
use crate::win32::theme;
use crate::win32::user::{face_height, Painter};

// ── The user's choices ───────────────────────────────────────────────────

/// Other clocks the panel and the tip show, at most.
pub const MAX_CLOCKS: usize = 3;
/// Under the user's key: the other clocks, `1` to `3`, each with `Enable`,
/// `DisplayName` and `TzRegKeyName`, as Windows keeps its own.
pub const ADDITIONAL: &str = "Control Panel\\TimeDate\\AdditionalClocks";
/// Under the user's key: `ShowSecondsInSystemClock`, as Windows keeps it.
pub const ADVANCED: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced";
/// Under the user's key: OTW's own (`ShowDate`, `WeekNumbers`, `Holidays`,
/// `HolidayRegion`).
pub const SAVED: &str = "Software\\OTW\\Clock";

const REG_SZ: u32 = 1;
const REG_DWORD: u32 = 4;

/// A clock for another place: what it is called and its zone's key name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OtherClock {
    pub name: String,
    pub zone: String,
}

/// How the user likes the clock beyond its format (`ClockFormat`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prefs {
    /// The taskbar's clock shows the seconds (and changes every second).
    pub seconds: bool,
    /// The taskbar's clock shows the date.
    pub date: bool,
    /// The calendar shows the weeks' numbers.
    pub week_numbers: bool,
    pub clocks: Vec<OtherClock>,
    /// The calendar marks public holidays (off until the user turns it on).
    pub holidays: bool,
    /// Whose (a code of `holidays::REGIONS`); None: the user's time zone's
    /// country's ([`holiday_region`]).
    pub holiday_region: Option<String>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self { seconds: false, date: true, week_numbers: false, clocks: Vec::new(), holidays: false, holiday_region: None }
    }
}

impl Prefs {
    /// The region whose holidays the calendar marks: None while they are
    /// off, or when no region is chosen and the time zone's country has
    /// no rules.
    pub fn holidays_shown(&self, zone: &Zone) -> Option<String> {
        self.holidays.then(|| holiday_region(self, zone)).flatten()
    }
}

/// The region holidays are shown for: the user's choice, else their time
/// zone's country's (the user's own region, #22, is not kept yet).
pub fn holiday_region(prefs: &Prefs, zone: &Zone) -> Option<String> {
    let chosen = prefs.holiday_region.as_deref().and_then(holidays::region).map(|r| r.code);
    chosen.or_else(|| zone::country(zone).and_then(holidays::region_of_country)).map(str::to_owned)
}

static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

thread_local! {
    static CACHE: std::cell::RefCell<Option<(u64, String, std::path::PathBuf, Prefs)>> = const { std::cell::RefCell::new(None) };
}

fn dword(path: &str, value: &str) -> Option<u32> {
    let (_, data) = registry::query(path, value)?;
    Some(u32::from_le_bytes(data.get(..4)?.try_into().ok()?))
}

fn text(path: &str, value: &str) -> Option<String> {
    registry::query(path, value).map(|(_, data)| String::from_utf8_lossy(&data).trim_end_matches('\0').to_string())
}

impl Prefs {
    /// The user's (`hkcu`: their `HKEY_USERS\<SID>`). Clocks whose zone OTW
    /// does not know, or that are turned off, are left out.
    pub fn load(hkcu: &str) -> Self {
        let saved = format!("{hkcu}\\{SAVED}");
        let mut clocks = Vec::new();
        for n in 1..=MAX_CLOCKS {
            let key = format!("{hkcu}\\{ADDITIONAL}\\{n}");
            if dword(&key, "Enable").unwrap_or(0) == 0 {
                continue;
            }
            let Some(zone) = text(&key, "TzRegKeyName").and_then(|k| zone::find(&k)) else { continue };
            let name = text(&key, "DisplayName").filter(|n| !n.trim().is_empty()).unwrap_or_else(|| place_of(&zone));
            clocks.push(OtherClock { name, zone: zone.key });
        }
        Self {
            seconds: dword(&format!("{hkcu}\\{ADVANCED}"), "ShowSecondsInSystemClock").unwrap_or(0) != 0,
            date: dword(&saved, "ShowDate").unwrap_or(1) != 0,
            week_numbers: dword(&saved, "WeekNumbers").unwrap_or(0) != 0,
            clocks,
            holidays: dword(&saved, "Holidays").unwrap_or(0) != 0,
            holiday_region: text(&saved, "HolidayRegion").filter(|r| holidays::region(r).is_some()),
        }
    }

    /// The user's, as `load` reads it, kept while it does not change (the
    /// taskbar asks every moment whether its clock changed).
    pub fn of_user(hkcu: &str) -> Self {
        let generation = GENERATION.load(std::sync::atomic::Ordering::SeqCst);
        let drive = crate::win32::crt::drive_root();
        let cached = CACHE.with(|c| c.borrow().as_ref().filter(|(g, h, d, _)| *g == generation && h == hkcu && *d == drive).map(|e| e.3.clone()));
        if let Some(prefs) = cached {
            return prefs;
        }
        let prefs = Self::load(hkcu);
        CACHE.with(|c| *c.borrow_mut() = Some((generation, hkcu.to_string(), drive, prefs.clone())));
        prefs
    }

    pub fn save(&self, hkcu: &str) {
        GENERATION.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let saved = format!("{hkcu}\\{SAVED}");
        let flag = |path: &str, name: &str, on: bool| registry::set(path, name, REG_DWORD, &u32::from(on).to_le_bytes());
        flag(&format!("{hkcu}\\{ADVANCED}"), "ShowSecondsInSystemClock", self.seconds);
        flag(&saved, "ShowDate", self.date);
        flag(&saved, "WeekNumbers", self.week_numbers);
        flag(&saved, "Holidays", self.holidays);
        match &self.holiday_region {
            Some(region) => registry::set(&saved, "HolidayRegion", REG_SZ, region.as_bytes()),
            None => registry::delete_value(&saved, "HolidayRegion"),
        }
        for n in 1..=MAX_CLOCKS {
            let key = format!("{hkcu}\\{ADDITIONAL}\\{n}");
            match self.clocks.get(n - 1) {
                Some(clock) => {
                    flag(&key, "Enable", true);
                    registry::set(&key, "DisplayName", REG_SZ, clock.name.as_bytes());
                    registry::set(&key, "TzRegKeyName", REG_SZ, clock.zone.as_bytes());
                }
                None => registry::delete_key(&key),
            }
        }
        registry::flush();
    }
}

/// A zone's first place: "Dublin" for "(UTC+00:00) Dublin, Edinburgh,
/// Lisbon, London".
pub fn place_of(zone: &Zone) -> String {
    places(&zone.display).into_iter().next().unwrap_or_else(|| zone.key.clone())
}

/// The places a zone's display name lists, after its offset.
fn places(display: &str) -> Vec<String> {
    let rest = display.split_once(") ").map_or(display, |(_, rest)| rest);
    rest.split(", ").map(str::trim).filter(|p| !p.is_empty()).map(str::to_owned).collect()
}

/// The offset a zone's display name starts with ("UTC+01:00"; "UTC+00:00"
/// for "(UTC) ...").
pub fn zone_offset(display: &str) -> String {
    let offset = display.strip_prefix('(').and_then(|d| d.split_once(')')).map_or("UTC", |(o, _)| o);
    if offset == "UTC" { "UTC+00:00".to_owned() } else { offset.to_owned() }
}

/// A place to pick for another clock: its name, its zone's key, and the
/// zone's offset from UTC as its display name gives it ("UTC+01:00").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub name: String,
    pub zone: String,
    pub offset: String,
}

/// The places the zones name that `filter` finds (in the place's name,
/// the zone's name or its offset; without case or accents, `fold`; all
/// when it is empty): those whose name starts with it first, then those
/// whose name has it, then the rest of their zones, each by name; with
/// accents before without. A place whose history is not its zone's main
/// city's (Almaty under Tashkent's key) is its own zone ("Asia/Almaty"),
/// so its clock converts its past dates by its own rules.
pub fn find_places(filter: &str) -> Vec<Place> {
    let filter = filter.trim();
    let found = |texts: &[&str]| filter.is_empty() || texts.iter().any(|t| fold::contains(t, filter).is_some());
    let own = zone::places();
    let mut all: Vec<Place> = Vec::new();
    for zone in zone::zones() {
        let offset = zone_offset(&zone.display);
        for name in places(&zone.display) {
            // Named by a place of its own: that one.
            let has_own = own.iter().any(|p| zone::windows_key(p) == zone.key && place_of(p) == name);
            if !has_own && found(&[&name, &zone.key, &zone.display]) {
                all.push(Place { name, zone: zone.key.clone(), offset: offset.clone() });
            }
        }
        for place in own.iter().filter(|p| zone::windows_key(p) == zone.key) {
            let name = place_of(place);
            if found(&[&name, &place.key, &zone.key, &zone.display]) {
                all.push(Place { name, zone: place.key.clone(), offset: zone_offset(&place.display) });
            }
        }
    }
    let rank = |p: &Place| {
        let start = fold::starts_with(&p.name, filter);
        let within = fold::contains(&p.name, filter);
        (start.is_none(), within.is_none(), start.or(within), crate::win32::collate::sort_key(&p.name))
    };
    all.sort_by(|a, b| rank(a).cmp(&rank(b)).then(a.zone.cmp(&b.zone)));
    all
}

// ── The taskbar's clock ──────────────────────────────────────────────────

/// A line of the taskbar's clock, in pixels (13-pixel text and a gap).
pub const TASKBAR_LINE: i32 = 14;

/// What the taskbar's clock shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskbarClock {
    /// "14:05", "2:05 PM" or with seconds "14:05:09".
    pub time: String,
    /// The date, when the user shows it: under the time ("17/12/2026", the
    /// user's short date) on a taskbar tall enough for two lines, else
    /// beside it ("Thu 17 Dec").
    pub date: Option<String>,
    pub two_lines: bool,
}

/// The taskbar's clock at local time `local`, on a taskbar `height` pixels
/// inside.
pub fn taskbar_clock(local: &SystemTime, format: &ClockFormat, prefs: &Prefs, height: i32) -> TaskbarClock {
    let (hour, minute, second) = (local.hour as i32, local.minute as i32, local.second as i32);
    let time = if prefs.seconds { format.time_seconds(hour, minute, second) } else { format.time(hour, minute) };
    let two_lines = prefs.date && height >= 2 * TASKBAR_LINE;
    let date = prefs.date.then(|| {
        if two_lines {
            format.short_date(local.day as i32, local.month as i32, local.year as i32)
        } else {
            format.taskbar_date(local.weekday as usize, local.day as i32, (local.month as usize).saturating_sub(1), local.year as i32)
        }
    });
    TaskbarClock { time, date, two_lines }
}

/// What the taskbar's clock shows changes when this does: the local
/// minute (or second, with seconds shown), counted from 1970. A jump of
/// the clock (set by hand or by a time server, or after sleep), a change
/// of zone and a daylight saving change all change the local time, so the
/// clock is repainted at once, not when the minute's number next differs.
pub fn clock_key(local_us: i64, prefs: &Prefs) -> i64 {
    local_us.div_euclid(if prefs.seconds { 1_000_000 } else { 60_000_000 })
}

// ── Other clocks ─────────────────────────────────────────────────────────

/// Another clock as the panel shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OtherLine {
    /// "London".
    pub name: String,
    /// "15:42", or "06:42 tomorrow" when its date is not ours.
    pub time: String,
    /// "1 hour behind".
    pub offset: String,
}

impl OtherLine {
    /// For the tip and a screen reader: "London: 15:42, 1 hour behind".
    pub fn sentence(&self) -> String {
        format!("{}: {}, {}", self.name, self.time, self.offset)
    }
}

/// "1 hour ahead", "5 hours 30 minutes behind", "same time" (`minutes`
/// the other clock is ahead).
pub fn offset_words(minutes: i64) -> String {
    if minutes == 0 {
        return "same time".into();
    }
    let (hours, rest) = (minutes.abs() / 60, minutes.abs() % 60);
    let mut words = Vec::new();
    if hours > 0 {
        words.push(count(hours, "hour"));
    }
    if rest > 0 {
        words.push(count(rest, "minute"));
    }
    format!("{} {}", words.join(" "), if minutes > 0 { "ahead" } else { "behind" })
}

/// `clock` at `utc_us`, against our own zone `own`: each zone with its own
/// daylight saving.
pub fn other_line(clock: &OtherClock, utc_us: i64, own: &Zone, format: &ClockFormat) -> Option<OtherLine> {
    let there_zone = zone::find(&clock.zone)?;
    let there = zone::to_local_us(&there_zone, utc_us);
    let here = zone::to_local_us(own, utc_us);
    let t = SystemTime::of_us(there);
    let mut time = format.time(t.hour as i32, t.minute as i32);
    let day = there.div_euclid(86_400_000_000) - here.div_euclid(86_400_000_000);
    match day {
        1 => time.push_str(" tomorrow"),
        -1 => time.push_str(" yesterday"),
        _ => {}
    }
    Some(OtherLine { name: clock.name.clone(), time, offset: offset_words((there - here).div_euclid(60_000_000)) })
}

/// The taskbar clock's tip: the full date, then each other clock.
pub fn tip(local: &SystemTime, format: &ClockFormat, others: &[OtherLine]) -> String {
    let mut tip = format.long_date(local.weekday as usize, local.day as i32, (local.month as usize).saturating_sub(1), local.year as i32);
    for other in others {
        tip.push('\n');
        tip.push_str(&other.sentence());
    }
    tip
}

// ── Words for distances ──────────────────────────────────────────────────

/// "1 day", "3 days".
fn count(n: i64, unit: &str) -> String {
    if n == 1 { format!("1 {unit}") } else { format!("{n} {unit}s") }
}

/// "6 weeks, 3 days" (or "6 weeks").
fn weeks_and_days(days: i64) -> String {
    let (weeks, rest) = (days / 7, days % 7);
    if rest == 0 { count(weeks, "week") } else { format!("{}, {}", count(weeks, "week"), count(rest, "day")) }
}

/// "1 year, 2 months, 3 days", leaving out what is none.
fn years_months_days((years, months, days): (i64, i64, i64)) -> String {
    let parts: Vec<String> = [(years, "year"), (months, "month"), (days, "day")].iter().filter(|(n, _)| *n > 0).map(|&(n, unit)| count(n, unit)).collect();
    parts.join(", ")
}

/// How far `date` is from `today`: "Today", "Tomorrow", "in 7 days",
/// "3 weeks ago", "in 45 days (6 weeks, 3 days)", "in 400 days (1 year,
/// 1 month, 4 days)".
pub fn distance(today: Date, date: Date) -> String {
    let n = calendar::days_between(today, date);
    let a = n.abs();
    let words = match a {
        0 => return "Today".into(),
        1 => return if n > 0 { "Tomorrow" } else { "Yesterday" }.into(),
        _ if a < 14 => count(a, "day"),
        _ if a < 60 && a % 7 == 0 => count(a / 7, "week"),
        _ if a < 60 => format!("{} ({})", count(a, "day"), weeks_and_days(a)),
        _ => format!("{} ({})", count(a, "day"), years_months_days(calendar::span(today, date))),
    };
    if n > 0 { format!("in {words}") } else { format!("{words} ago") }
}

/// A range from `a` to `b`, both days counted: "11 days (1 week, 4
/// days), counting both".
pub fn range_words(a: Date, b: Date) -> String {
    let n = calendar::days_between(a, b).abs() + 1;
    if n < 7 {
        format!("{}, counting both", count(n, "day"))
    } else {
        format!("{} ({}), counting both", count(n, "day"), weeks_and_days(n))
    }
}

/// "Tomorrow" as said mid-sentence: "tomorrow".
fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |c| c.to_lowercase().chain(chars).collect())
}

// ── The calendar's state ─────────────────────────────────────────────────

/// What the calendar shows: a month's days, a year's months, or a
/// decade's years.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zoom {
    Days,
    Months,
    Years,
}

/// The clock panel's parts (ids of its items, in `quick::Id::Clock`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The time, large.
    Time,
    /// The full date.
    Date,
    /// Another clock, `n`th.
    Other(u8),
    /// The month's (year's, decade's) name: zooms out.
    Title,
    Prev,
    Next,
    /// A column's weekday name.
    Weekday(u8),
    /// A row's week number.
    Week(u8),
    /// A day, by days since 1970.
    Day(i64),
    /// A month, by `year * 12 + month - 1`.
    Month(i64),
    Year(i64),
    /// The lines about the date chosen.
    Info(u8),
    Today,
}

/// The calendar: what it shows, and the date chosen (and the range's
/// other end, when one is being chosen).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Calendar {
    pub zoom: Zoom,
    /// The month shown (its first day); in months, its year; in years,
    /// its decade.
    pub shown: Date,
    /// The date chosen: the keyboard moves it, and the panel counts to it.
    pub cursor: Date,
    /// The other end of a range (Shift+click, Shift+arrows).
    pub anchor: Option<Date>,
    pub today: Date,
}

impl Calendar {
    pub fn new(today: Date) -> Self {
        Self { zoom: Zoom::Days, shown: today.first_of_month(), cursor: today, anchor: None, today }
    }

    /// The date changed (midnight, or the clock was set): if the calendar
    /// was on today, it goes along.
    pub fn see_today(&mut self, today: Date) {
        if today == self.today {
            return;
        }
        let was_on_today = self.cursor == self.today && self.anchor.is_none() && self.shown == self.today.first_of_month() && self.zoom == Zoom::Days;
        self.today = today;
        if was_on_today {
            self.cursor = today;
            self.shown = today.first_of_month();
        }
    }

    /// The range chosen, earlier end first, when there is one.
    pub fn range(&self) -> Option<(Date, Date)> {
        let anchor = self.anchor.filter(|a| *a != self.cursor)?;
        Some(if anchor < self.cursor { (anchor, self.cursor) } else { (self.cursor, anchor) })
    }

    fn decade(&self) -> i64 {
        self.shown.year - self.shown.year.rem_euclid(10)
    }

    /// Show the month (year, decade) `n` on.
    pub fn page(&mut self, n: i64) {
        self.shown = match self.zoom {
            Zoom::Days => self.shown.add_months(n).first_of_month(),
            Zoom::Months => self.shown.add_years(n).first_of_month(),
            Zoom::Years => self.shown.add_years(n * 10).first_of_month(),
        };
    }

    /// Whether there is anything before (`n` < 0) or after what is shown.
    pub fn can_page(&self, n: i64) -> bool {
        let (first, last) = match self.zoom {
            Zoom::Days => (self.shown.first_of_month(), self.shown.last_of_month()),
            Zoom::Months => (Date { month: 1, day: 1, ..self.shown }, Date { month: 12, day: 31, ..self.shown }),
            Zoom::Years => {
                let decade = self.decade();
                (Date { year: decade.max(calendar::MIN_YEAR), month: 1, day: 1 }, Date { year: (decade + 9).min(calendar::MAX_YEAR), month: 12, day: 31 })
            }
        };
        if n < 0 { first > Date::MIN } else { last < Date::MAX }
    }

    /// Choose `date` (`extend`: the range from where the choice was).
    pub fn choose(&mut self, date: Date, extend: bool) {
        if extend {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
        }
        self.cursor = date;
        self.show_cursor();
    }

    /// Show what holds the date chosen.
    fn show_cursor(&mut self) {
        match self.zoom {
            Zoom::Days => self.shown = self.cursor.first_of_month(),
            Zoom::Months | Zoom::Years => self.shown = Date { day: 1, ..self.cursor },
        }
    }

    /// Back to today's month, today chosen.
    pub fn go_today(&mut self) {
        self.zoom = Zoom::Days;
        self.anchor = None;
        self.cursor = self.today;
        self.show_cursor();
    }

    /// The title: zoom out to the months, then the years.
    pub fn zoom_out(&mut self) {
        self.zoom = match self.zoom {
            Zoom::Days => Zoom::Months,
            _ => Zoom::Years,
        };
        self.show_cursor();
    }

    /// A month or a year picked: zoom in to it, the date chosen moved there
    /// (the same day of the month, or the last when it has fewer).
    pub fn zoom_in(&mut self, part: Part) {
        let cursor = self.cursor;
        let (zoom, date) = match part {
            Part::Month(index) => (Zoom::Days, Date { year: index.div_euclid(12), month: index.rem_euclid(12) + 1, day: 1 }),
            Part::Year(year) => (Zoom::Months, Date { year, month: cursor.month, day: 1 }),
            _ => return,
        };
        let date = Date::new(date.year, date.month, 1).unwrap_or(if date.year < calendar::MIN_YEAR { Date::MIN } else { Date::MAX });
        self.zoom = zoom;
        self.anchor = None;
        self.cursor = Date { day: cursor.day.min(date.last_of_month().day), ..date };
        self.show_cursor();
    }

    /// The title's words: "December 2026", "2026", "2020 - 2029".
    pub fn title(&self) -> String {
        match self.zoom {
            Zoom::Days => format!("{} {}", format::month_name(self.shown.month), self.shown.year),
            Zoom::Months => self.shown.year.to_string(),
            Zoom::Years => format!("{} \u{2013} {}", self.decade(), self.decade() + 9),
        }
    }

    /// The cell that takes the keyboard in the grid (Tab stops there): the
    /// date chosen when shown, else today when shown, else the first.
    pub fn stop(&self) -> Part {
        match self.zoom {
            Zoom::Days => {
                let date = if self.cursor.same_month(self.shown) {
                    self.cursor
                } else if self.today.same_month(self.shown) {
                    self.today
                } else {
                    self.shown
                };
                Part::Day(date.days())
            }
            Zoom::Months => Part::Month(self.shown.year * 12 + if self.cursor.year == self.shown.year { self.cursor.month - 1 } else { 0 }),
            Zoom::Years => Part::Year(if self.cursor.year / 10 == self.decade() / 10 { self.cursor.year } else { self.decade() }),
        }
    }

    /// The cell showing the date chosen, in this zoom.
    pub fn cursor_part(&self) -> Part {
        match self.zoom {
            Zoom::Days => Part::Day(self.cursor.days()),
            Zoom::Months => Part::Month(self.cursor.year * 12 + self.cursor.month - 1),
            Zoom::Years => Part::Year(self.cursor.year),
        }
    }

    /// A key on a cell of the grid (`at`): the date it moves to, or None
    /// when it is no key of the grid's.
    pub fn moved(&self, at: Part, key: Key, mods: Mods, weeks: Weeks) -> Option<Date> {
        match (self.zoom, at) {
            (Zoom::Days, Part::Day(days)) => {
                let at = Date::from_days(days);
                Some(match key {
                    Key::Left => at.add_days(-1),
                    Key::Right => at.add_days(1),
                    Key::Up => at.add_days(-7),
                    Key::Down => at.add_days(7),
                    Key::Home => weeks.start(at),
                    Key::End => weeks.end(at),
                    Key::PageUp if mods.ctrl => at.add_years(-1),
                    Key::PageDown if mods.ctrl => at.add_years(1),
                    Key::PageUp => at.add_months(-1),
                    Key::PageDown => at.add_months(1),
                    _ => return None,
                })
            }
            (Zoom::Months, Part::Month(index)) => {
                let at = Date { year: index.div_euclid(12), month: index.rem_euclid(12) + 1, day: self.cursor.day.min(28) };
                let at = Date { day: self.cursor.day.min(at.last_of_month().day), ..at };
                Some(match key {
                    Key::Left => at.add_months(-1),
                    Key::Right => at.add_months(1),
                    Key::Up => at.add_months(-4),
                    Key::Down => at.add_months(4),
                    Key::Home => at.add_months(-((at.month - 1) % 4)),
                    Key::End => at.add_months(3 - (at.month - 1) % 4),
                    Key::PageUp => at.add_years(-1),
                    Key::PageDown => at.add_years(1),
                    _ => return None,
                })
            }
            (Zoom::Years, Part::Year(year)) => {
                let at = Date { year, ..self.cursor };
                let at = Date { day: at.day.min(Date { day: 1, ..at }.last_of_month().day), ..at };
                let column = (year - self.decade() + 1).rem_euclid(4);
                Some(match key {
                    Key::Left => at.add_years(-1),
                    Key::Right => at.add_years(1),
                    Key::Up => at.add_years(-4),
                    Key::Down => at.add_years(4),
                    Key::Home => at.add_years(-column),
                    Key::End => at.add_years(3 - column),
                    Key::PageUp => at.add_years(-10),
                    Key::PageDown => at.add_years(10),
                    _ => return None,
                })
            }
            _ => None,
        }
    }

    /// The two lines about the date chosen: the date in full (with its
    /// week), and how far it is from today; or, for a range, its ends and
    /// how many days it holds.
    pub fn info(&self, format: &ClockFormat, week_numbers: bool) -> [String; 2] {
        if let Some((a, b)) = self.range() {
            let short = |d: Date| format.short_date(d.day as i32, d.month as i32, d.year as i32);
            return [format!("{} \u{2013} {}", short(a), short(b)), range_words(a, b)];
        }
        let c = self.cursor;
        let mut date = format.long_date(c.weekday() as usize, c.day as i32, (c.month - 1) as usize, c.year as i32);
        if week_numbers {
            date.push_str(&format!(", week {}", format.weeks().number(c).1));
        }
        [date, distance(self.today, c)]
    }
}

// ── The panel's clock page ───────────────────────────────────────────────

/// The clock page's text, made by the shell from the clock and the user's
/// choices.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClockText {
    /// "14:05:09".
    pub time: String,
    /// "Thursday, 17 December 2026".
    pub date: String,
    pub today: Date,
    pub format: ClockFormat,
    pub week_numbers: bool,
    pub others: Vec<OtherLine>,
    /// The region whose public holidays the calendar marks, if any.
    pub holidays: Option<String>,
}

// Sizes at 100 %.
/// The clock page's width.
pub const WIDTH: i32 = 336;
const CELL_H: i32 = 30;
const HEADER_H: i32 = 32;
const WEEKDAYS_H: i32 = 20;
const LINE_H: i32 = 18;
const BUTTON_H: i32 = 28;
const TIME_SIZE: i32 = 32;
const DATE_SIZE: i32 = 16;
const TITLE_SIZE: i32 = 16;

// A day of another month is the palette's `faint`, a weekend day's
// number its `weekend` (and a public holiday's mark, under its number),
// behind the weekend's days `weekend_face`, behind a range's days
// `selection`.

fn clock(part: Part) -> Id {
    Id::Clock(part)
}

impl Quick {
    /// The clock page laid out from `left` to `right`, from `y`: the time,
    /// the date, the other clocks, the calendar, what is chosen, Today and
    /// the way to the settings. Returns the bottom.
    pub(super) fn clock_layout(&self, items: &mut Vec<Item<Id>>, left: i32, right: i32, mut y: i32) -> i32 {
        let s = self.scale;
        let text = &self.snap.clock;
        let cal = &self.calendar;
        let width = right - left;
        // The time and the date.
        let height = face_height(s.text(TIME_SIZE), true);
        items.push(Item::new(clock(Part::Time), Rect::sized(left, y, panel::width(&text.time, true, TIME_SIZE, s).max(1), height), Role::Text, text.time.clone(), ""));
        y += height + s.px(4);
        let height = face_height(s.text(DATE_SIZE), false);
        items.push(Item::new(clock(Part::Date), Rect::sized(left, y, width, height), Role::Text, text.date.clone(), ""));
        y += height + s.px(8);
        for (n, other) in text.others.iter().enumerate().take(MAX_CLOCKS) {
            items.push(Item::new(clock(Part::Other(n as u8)), Rect::sized(left, y, width, s.px(LINE_H)), Role::Text, other.name.clone(), format!("{}, {}", other.time, other.offset)));
            y += s.px(LINE_H);
        }
        y += s.px(10);
        // The header: the title (zooms out), the arrows.
        let button = s.px(HEADER_H);
        let title = cal.title();
        let title_role = if cal.zoom == Zoom::Years { Role::Text } else { Role::Button };
        let title_state = match cal.zoom {
            Zoom::Days => "show the months",
            Zoom::Months => "show the years",
            Zoom::Years => "",
        };
        let title_w = panel::width(&title, true, TITLE_SIZE, s) + s.px(16);
        items.push(Item::new(clock(Part::Title), Rect::sized(left, y, title_w.min(width - 2 * button - s.px(8)), button), title_role, title.clone(), title_state));
        let (prev, next) = match cal.zoom {
            Zoom::Days => ("Previous month", "Next month"),
            Zoom::Months => ("Previous year", "Next year"),
            Zoom::Years => ("Previous decade", "Next decade"),
        };
        items.push(Item::new(clock(Part::Prev), Rect::sized(right - 2 * button - s.px(4), y, button, button), Role::Button, prev, "").disabled(!cal.can_page(-1)));
        items.push(Item::new(clock(Part::Next), Rect::sized(right - button, y, button, button), Role::Button, next, "").disabled(!cal.can_page(1)));
        y += button + s.px(4);
        // The grid.
        let grid_h = s.px(WEEKDAYS_H) + GRID_ROWS as i32 * s.px(CELL_H);
        let stop = cal.stop();
        let cell = |items: &mut Vec<Item<Id>>, part: Part, rect: Rect, name: String, state: String| {
            let mut item = Item::new(clock(part), rect, Role::Cell, name, state);
            item.tab_stop = part == stop;
            items.push(item);
        };
        match cal.zoom {
            Zoom::Days => {
                let weeks = text.format.weeks();
                let columns = 7 + i32::from(text.week_numbers);
                let cell_w = width / columns;
                let grid_left = left + (width - columns * cell_w) / 2 + if text.week_numbers { cell_w } else { 0 };
                if text.week_numbers {
                    items.push(Item::new(clock(Part::Weekday(7)), Rect::sized(grid_left - cell_w, y, cell_w, s.px(WEEKDAYS_H)), Role::Text, "Wk", "Week"));
                }
                for (column, weekday) in calendar::weekday_order(weeks.first_day).iter().enumerate() {
                    let r = Rect::sized(grid_left + column as i32 * cell_w, y, cell_w, s.px(WEEKDAYS_H));
                    items.push(Item::new(clock(Part::Weekday(*weekday)), r, Role::Text, format::day_abbrev(*weekday as usize), format::day_name(*weekday as usize)));
                }
                let top = y + s.px(WEEKDAYS_H);
                let days = calendar::month_grid(cal.shown.year, cal.shown.month, weeks.first_day);
                for row in 0..GRID_ROWS {
                    let row_top = top + row as i32 * s.px(CELL_H);
                    if text.week_numbers {
                        if let Some(first) = days[row * 7..row * 7 + 7].iter().flatten().next() {
                            let week = weeks.number(*first).1;
                            items.push(Item::new(clock(Part::Week(row as u8)), Rect::sized(grid_left - cell_w, row_top, cell_w, s.px(CELL_H)), Role::Text, week.to_string(), format!("Week {week}")));
                        }
                    }
                    for column in 0..7 {
                        let Some(date) = days[row * 7 + column] else { continue };
                        let r = Rect::sized(grid_left + column as i32 * cell_w, row_top, cell_w, s.px(CELL_H));
                        cell(items, Part::Day(date.days()), r, self.day_name(date), self.day_state(date));
                    }
                }
            }
            Zoom::Months | Zoom::Years => {
                let (cell_w, cell_h) = (width / 4, grid_h / 3);
                for index in 0..12 {
                    let r = Rect::sized(left + (index % 4) * cell_w, y + (index / 4) * cell_h, cell_w, cell_h);
                    if cal.zoom == Zoom::Months {
                        let month = index as i64 + 1;
                        let name = format!("{} {}", format::month_name(month), cal.shown.year);
                        cell(items, Part::Month(cal.shown.year * 12 + month - 1), r, name, String::new());
                    } else {
                        let year = cal.decade() - 1 + index as i64;
                        if (calendar::MIN_YEAR..=calendar::MAX_YEAR).contains(&year) {
                            cell(items, Part::Year(year), r, year.to_string(), String::new());
                        }
                    }
                }
            }
        }
        y += grid_h + s.px(8);
        // What is chosen.
        let mut info = cal.info(&text.format, text.week_numbers);
        if let (None, Some(holiday)) = (cal.range(), self.holiday(cal.cursor)) {
            info[0] = format!("{}, {holiday}", info[0]);
        }
        for (n, line) in info.into_iter().enumerate() {
            items.push(Item::new(clock(Part::Info(n as u8)), Rect::sized(left, y, width, s.px(LINE_H)), Role::Text, line, ""));
            y += s.px(LINE_H);
        }
        y += s.px(6);
        // Today, and the settings.
        let today_w = panel::width("Today", false, TEXT, s) + s.px(24);
        items.push(Item::new(clock(Part::Today), Rect::sized(left, y, today_w, s.px(BUTTON_H)), Role::Button, "Today", "show today"));
        let label = "Date and time settings";
        let link_w = panel::link_width(label, s);
        items.push(Item::new(Id::Link(Section::DateTime), Rect::sized(right - link_w, y, link_w, s.px(BUTTON_H)), Role::Link, label, ""));
        y + s.px(BUTTON_H)
    }

    /// A day's name, as a screen reader says it: "Thursday, 24 December
    /// 2026", with its holiday: "Friday, 25 December 2026, Christmas Day".
    fn day_name(&self, date: Date) -> String {
        let mut name = self.snap.clock.format.long_date(date.weekday() as usize, date.day as i32, (date.month - 1) as usize, date.year as i32);
        if let Some(holiday) = self.holiday(date) {
            name.push_str(", ");
            name.push_str(&holiday);
        }
        name
    }

    /// The public holiday on `date`, when the calendar marks them.
    fn holiday(&self, date: Date) -> Option<String> {
        holidays::on(self.snap.clock.holidays.as_deref()?, date)
    }

    /// A day's state in words: today, chosen (how far from today), in the
    /// range chosen.
    fn day_state(&self, date: Date) -> String {
        let cal = &self.calendar;
        let mut words = Vec::new();
        if date == cal.today {
            words.push("today".to_owned());
        }
        if date == cal.cursor {
            match cal.range() {
                Some((a, b)) => words.push(format!("range of {}", range_words(a, b))),
                None if date != cal.today => words.push(lower_first(&distance(cal.today, date))),
                None => {}
            }
        } else if cal.range().is_some_and(|(a, b)| a <= date && date <= b) {
            words.push("in the range".to_owned());
        }
        words.join(", ")
    }

    /// The keyboard opened the clock's panel: the focus on today.
    pub(super) fn focus_today(&mut self) {
        self.focus = Focus { id: Some(clock(self.calendar.cursor_part())), ring: true };
    }

    /// A key on the clock's page, when it is the calendar's: on a cell,
    /// the arrows, Home and End, Page Up and Down move the date chosen
    /// (with Shift, the range), Enter and Space zoom in; anywhere else,
    /// Page Up and Down change the month.
    pub(super) fn clock_key(&mut self, key: Key, mods: Mods) -> Option<Outcome> {
        let items = self.items();
        self.focus.settle(&items);
        let focused = self.focus.item(&items).map(|i| i.id);
        let weeks = self.snap.clock.format.weeks();
        match focused {
            Some(Id::Clock(part @ (Part::Day(_) | Part::Month(_) | Part::Year(_)))) => {
                let arrow = matches!(key, Key::Left | Key::Right | Key::Up | Key::Down);
                if arrow && !self.focus.ring {
                    // The first key after a click shows where the focus is.
                    self.focus.ring = true;
                    return Some(Outcome::Redraw);
                }
                if matches!(key, Key::Enter | Key::Char(' ')) {
                    self.focus.ring = true;
                    return Some(self.clock_activate(part, mods));
                }
                let to = self.calendar.moved(part, key, mods, weeks)?;
                self.calendar.choose(to, mods.shift);
                self.focus = Focus { id: Some(clock(self.calendar.cursor_part())), ring: true };
                Some(Outcome::Redraw)
            }
            _ => match key {
                Key::PageUp | Key::PageDown => {
                    self.calendar.page(if key == Key::PageUp { -1 } else { 1 });
                    Some(Outcome::Redraw)
                }
                _ => None,
            },
        }
    }

    /// The focus moved by the panel's own keys (Tab, the arrows between
    /// items) onto a day: that day is chosen.
    pub(super) fn clock_follow_focus(&mut self) {
        if let Some(Id::Clock(Part::Day(days))) = self.focus.id {
            let date = Date::from_days(days);
            if date != self.calendar.cursor {
                self.calendar.choose(date, false);
            }
        }
    }

    /// Using a part of the clock's page (a click, Enter, Space).
    pub(super) fn clock_activate(&mut self, part: Part, mods: Mods) -> Outcome {
        let cal = &mut self.calendar;
        match part {
            Part::Title if cal.zoom != Zoom::Years => {
                cal.zoom_out();
                if self.calendar.zoom == Zoom::Years {
                    // The title is no button now: the keyboard goes to the
                    // years.
                    let ring = self.focus.ring;
                    self.focus = Focus { id: Some(clock(self.calendar.cursor_part())), ring };
                }
            }
            Part::Prev if cal.can_page(-1) => cal.page(-1),
            Part::Next if cal.can_page(1) => cal.page(1),
            Part::Today => cal.go_today(),
            Part::Day(days) => cal.choose(Date::from_days(days), mods.shift),
            Part::Month(_) | Part::Year(_) => {
                cal.zoom_in(part);
                let ring = self.focus.ring;
                self.focus = Focus { id: Some(clock(self.calendar.cursor_part())), ring };
            }
            _ => return Outcome::Nothing,
        }
        Outcome::Redraw
    }

    /// The wheel on the clock's page: the month (year, decade) before or
    /// after. Whether it took it.
    pub fn wheel(&mut self, x: i32, y: i32, lines: i32) -> bool {
        if self.view == View::Network && self.rect.contains(x, y) {
            return self.net_wheel(lines);
        }
        if self.view != View::Clock || !self.rect.contains(x, y) || lines == 0 {
            return false;
        }
        let n = if lines > 0 { -1 } else { 1 };
        if self.calendar.can_page(n) {
            self.calendar.page(n);
        }
        true
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    pub(super) fn paint_clock_part(&self, p: &mut Painter<'_>, item: &Item<Id>, part: Part) {
        let s = self.scale;
        let r = item.rect;
        let hot = self.hot == Some(item.id);
        let text = &self.snap.clock;
        let cal = &self.calendar;
        let centred = |p: &mut Painter<'_>, label: &str, color: Rgb, bold: bool, size: i32| {
            let w = panel::width(label, bold, size, s);
            let h = face_height(s.text(size), bold);
            panel::text(p, r.left + (r.width() - w) / 2, r.top + (r.height() - h) / 2, label, color, bold, size, s);
        };
        match part {
            Part::Time => {
                panel::text(p, r.left, r.top, &item.name, theme::text(), true, TIME_SIZE, s);
            }
            Part::Date => {
                panel::text(p, r.left, r.top, &panel::fit(&item.name, r.width(), false, DATE_SIZE, s), theme::text(), false, DATE_SIZE, s);
            }
            Part::Other(n) => {
                let Some(other) = text.others.get(n as usize) else { return };
                let name_w = r.width() * 2 / 5;
                panel::text_in(p, r, r.left, &panel::fit(&other.name, name_w - s.px(8), false, TEXT, s), theme::text(), false, s);
                let time_w = panel::width(&other.time, true, TEXT, s);
                panel::text_in(p, r, r.left + name_w, &other.time, theme::text(), true, s);
                let room = r.right - (r.left + name_w + time_w + s.px(8));
                panel::text_in(p, r, r.left + name_w + time_w + s.px(8), &panel::fit(&other.offset, room, false, TEXT, s), theme::text_secondary(), false, s);
            }
            Part::Title => {
                if hot && item.role == Role::Button {
                    theme::rounded(p, r, s.px(6), theme::menu_hot());
                }
                let h = face_height(s.text(TITLE_SIZE), true);
                panel::text(p, r.left + s.px(8), r.top + (r.height() - h) / 2, &item.name, theme::text(), true, TITLE_SIZE, s);
            }
            Part::Prev | Part::Next => {
                if hot && item.enabled {
                    theme::rounded(p, r, s.px(6), theme::menu_hot());
                }
                let color = if item.enabled { theme::text() } else { theme::text_disabled() };
                panel::chevron(p, r, if part == Part::Prev { Point::Left } else { Point::Right }, color, s);
            }
            Part::Weekday(weekday) => {
                let color = if weekday < 7 && calendar::is_weekend(weekday) { theme::weekend() } else { theme::text_secondary() };
                centred(p, &item.name, color, false, TEXT);
            }
            Part::Week(_) => centred(p, &item.name, theme::faint(), false, TEXT),
            Part::Day(days) => {
                let date = Date::from_days(days);
                let weekend = calendar::is_weekend(date.weekday());
                if weekend {
                    p.fill(r, theme::weekend_face());
                }
                let in_range = cal.range().is_some_and(|(a, b)| a <= date && date <= b);
                if in_range {
                    p.fill(Rect::new(r.left, r.top + s.px(2), r.right, r.bottom - s.px(2)), theme::selection());
                }
                let inner = Rect::new(r.left + s.px(2), r.top + s.px(1), r.right - s.px(2), r.bottom - s.px(1));
                if hot {
                    theme::rounded(p, inner, s.px(6), theme::menu_hot());
                }
                let today = date == cal.today;
                let holiday = date.same_month(cal.shown) && self.holiday(date).is_some();
                if holiday && !today {
                    // A public holiday: a bar under its number (told by its
                    // shape too, not its colour alone).
                    let (w, h) = (s.px(12), s.px(2).max(2));
                    p.fill(Rect::sized(r.left + (r.width() - w) / 2, inner.bottom - s.px(5) - h, w, h), theme::weekend());
                }
                if today {
                    // Today: a filled circle, its number bold and white
                    // (told by its shape, not its colour alone).
                    let d = inner.height().min(inner.width());
                    let circle = Rect::sized(r.left + (r.width() - d) / 2, r.top + (r.height() - d) / 2, d, d);
                    theme::rounded(p, circle, d / 2, theme::accent_strong());
                }
                if date == cal.cursor && !today {
                    // The date chosen: a square outline.
                    let width = s.px(2).max(2);
                    for n in 0..width {
                        p.outline(Rect::new(inner.left + n, inner.top + n, inner.right - n, inner.bottom - n), theme::accent());
                    }
                }
                let color = if today {
                    theme::on_accent()
                } else if in_range {
                    theme::text()
                } else if !date.same_month(cal.shown) {
                    theme::faint()
                } else if weekend || holiday {
                    theme::weekend()
                } else {
                    theme::text()
                };
                centred(p, &date.day.to_string(), color, today || date == cal.cursor, TEXT);
            }
            Part::Month(index) | Part::Year(index) => {
                let inner = Rect::new(r.left + s.px(3), r.top + s.px(3), r.right - s.px(3), r.bottom - s.px(3));
                let (label, now, chosen, inside) = if let Part::Month(_) = part {
                    let month = index.rem_euclid(12) + 1;
                    let year = index.div_euclid(12);
                    (format::month_abbrev(month).to_owned(), cal.today.year == year && cal.today.month == month, cal.cursor.year == year && cal.cursor.month == month, true)
                } else {
                    (index.to_string(), cal.today.year == index, cal.cursor.year == index, index / 10 == cal.decade() / 10)
                };
                if now {
                    theme::rounded(p, inner, inner.height() / 2, theme::accent_strong());
                } else if hot {
                    theme::rounded(p, inner, s.px(6), theme::menu_hot());
                }
                if chosen && !now {
                    let width = s.px(2).max(2);
                    for n in 0..width {
                        p.outline(Rect::new(inner.left + n, inner.top + n, inner.right - n, inner.bottom - n), theme::accent());
                    }
                }
                let color = if now { theme::on_accent() } else if inside { theme::text() } else { theme::faint() };
                centred(p, &label, color, now || chosen, TEXT);
            }
            Part::Info(n) => {
                let color = if n == 0 { theme::text() } else { theme::text_secondary() };
                panel::text_in(p, r, r.left, &panel::fit(&item.name, r.width(), false, TEXT, s), color, false, s);
            }
            Part::Today => {
                panel::face(p, r, false, hot, s);
                centred(p, "Today", theme::text(), false, TEXT);
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::clock::format::DateOrder;
    use crate::win32::clock::zone::find;

    fn d(year: i64, month: i64, day: i64) -> Date {
        Date::new(year, month, day).unwrap()
    }

    /// The clock page's text on Thursday 17 December 2026, with three other
    /// clocks.
    pub(crate) fn clock_text() -> ClockText {
        let other = |name: &str, time: &str, offset: &str| OtherLine { name: name.into(), time: time.into(), offset: offset.into() };
        ClockText {
            time: "14:05:09".into(),
            date: "Thursday, 17 December 2026".into(),
            today: d(2026, 12, 17),
            format: ClockFormat::default(),
            week_numbers: false,
            others: vec![other("London", "13:05", "1 hour behind"), other("New York", "08:05", "6 hours behind"), other("Tokyo", "22:05", "8 hours ahead")],
            holidays: None,
        }
    }

    const SCREEN: (i32, i32) = (1024, 768);
    const TASKBAR: i32 = 28;

    fn open_with(text: ClockText, scale: panel::Scale, keyboard: bool) -> Quick {
        let snap = super::super::quick::Snapshot { clock: text, ..Default::default() };
        let anchor = Rect::sized(SCREEN.0 - 110, SCREEN.1 - 25, 100, 22);
        Quick::open(View::Clock, anchor, SCREEN, TASKBAR, scale, snap, Vec::new(), keyboard)
    }

    fn open(keyboard: bool) -> Quick {
        open_with(clock_text(), panel::Scale::NORMAL, keyboard)
    }

    fn press(quick: &mut Quick, key: Key) -> Outcome {
        quick.key(key, Mods::default(), crate::shell::now())
    }

    fn shifted(quick: &mut Quick, key: Key) -> Outcome {
        quick.key(key, Mods { shift: true, ..Mods::default() }, crate::shell::now())
    }

    fn item(quick: &Quick, part: Part) -> Item<Id> {
        quick.items().into_iter().find(|i| i.id == Id::Clock(part)).unwrap_or_else(|| panic!("{part:?} shown"))
    }

    fn click(quick: &mut Quick, part: Part, mods: Mods) -> Outcome {
        let r = item(quick, part).rect;
        quick.press_with(r.left + r.width() / 2, r.top + r.height() / 2, mods, crate::shell::now())
    }

    fn day(year: i64, month: i64, day: i64) -> Part {
        Part::Day(d(year, month, day).days())
    }

    fn info(quick: &Quick) -> [String; 2] {
        [item(quick, Part::Info(0)).name, item(quick, Part::Info(1)).name]
    }

    #[test]
    fn the_panel_shows_the_time_the_other_clocks_and_the_month_with_today_focused() {
        let quick = open(true);
        assert_eq!(quick.focus, Focus { id: Some(Id::Clock(day(2026, 12, 17))), ring: true }, "opened by Win+Alt+D: on today");
        assert_eq!(quick.spoken().as_deref(), Some("Thursday, 17 December 2026, today"));
        let items = quick.items();
        let others: Vec<String> = items.iter().filter(|i| matches!(i.id, Id::Clock(Part::Other(_)))).map(panel::describe).collect();
        assert_eq!(others, ["London, text, 13:05, 1 hour behind", "New York, text, 08:05, 6 hours behind", "Tokyo, text, 22:05, 8 hours ahead"]);
        assert_eq!(item(&quick, Part::Title).name, "December 2026");
        // Weeks from Monday (the date is written day first), Monday 30
        // November to Sunday 10 January.
        let names: Vec<String> = items.iter().filter(|i| matches!(i.id, Id::Clock(Part::Weekday(_)))).map(|i| i.name.clone()).collect();
        assert_eq!(names, ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]);
        let days: Vec<i64> = items.iter().filter_map(|i| if let Id::Clock(Part::Day(n)) = i.id { Some(n) } else { None }).collect();
        assert_eq!(days.len(), 42);
        assert_eq!((Date::from_days(days[0]), Date::from_days(days[41])), (d(2026, 11, 30), d(2027, 1, 10)));
        assert_eq!(info(&quick), ["Thursday, 17 December 2026".to_owned(), "Today".to_owned()]);
        // Tab: the header, the grid once (on today), Today, the settings.
        let mut quick = quick;
        let mut order = Vec::new();
        for _ in 0..6 {
            press(&mut quick, Key::Tab);
            order.push(quick.focus.id.unwrap());
        }
        assert_eq!(order, [Id::Clock(Part::Today), Id::Link(Section::DateTime), Id::Clock(Part::Title), Id::Clock(Part::Prev), Id::Clock(Part::Next), Id::Clock(day(2026, 12, 17))]);
        // A US format: weeks from Sunday.
        let us = ClockText { format: ClockFormat { order: format::DateOrder::MonthDayYear, ..ClockFormat::default() }, ..clock_text() };
        let quick = open_with(us, panel::Scale::NORMAL, false);
        let first = quick.items().into_iter().find(|i| matches!(i.id, Id::Clock(Part::Weekday(_)))).unwrap();
        assert_eq!(first.name, "Su");
        assert_eq!(quick.items().into_iter().find(|i| matches!(i.id, Id::Clock(Part::Day(_)))).unwrap().id, Id::Clock(day(2026, 11, 29)));
    }

    #[test]
    fn the_keys_move_the_day_change_the_month_and_count_a_range() {
        let mut quick = open(true);
        assert_eq!(press(&mut quick, Key::Right), Outcome::Redraw);
        assert_eq!(quick.spoken().as_deref(), Some("Friday, 18 December 2026, tomorrow"));
        assert_eq!(info(&quick)[1], "Tomorrow");
        press(&mut quick, Key::Down);
        assert_eq!(quick.spoken().as_deref(), Some("Friday, 25 December 2026, in 8 days"));
        // On into January: the month follows.
        press(&mut quick, Key::Down);
        press(&mut quick, Key::Down);
        assert_eq!(quick.focus.id, Some(Id::Clock(day(2027, 1, 8))));
        assert_eq!(item(&quick, Part::Title).name, "January 2027");
        assert_eq!(item(&quick, day(2027, 1, 8)).state, "in 22 days (3 weeks, 1 day)");
        // Page Up: the same day a month back; Home and End: the week's ends.
        press(&mut quick, Key::PageUp);
        assert_eq!((quick.calendar.cursor, item(&quick, Part::Title).name), (d(2026, 12, 8), "December 2026".to_owned()));
        press(&mut quick, Key::Home);
        assert_eq!(quick.calendar.cursor, d(2026, 12, 7));
        press(&mut quick, Key::End);
        assert_eq!(quick.calendar.cursor, d(2026, 12, 13));
        // Shift and the arrows: a range, counted.
        shifted(&mut quick, Key::Down);
        shifted(&mut quick, Key::Right);
        assert_eq!(quick.calendar.range(), Some((d(2026, 12, 13), d(2026, 12, 21))));
        assert_eq!(info(&quick), ["13/12/2026 \u{2013} 21/12/2026".to_owned(), "9 days (1 week, 2 days), counting both".to_owned()]);
        assert_eq!(quick.spoken().as_deref(), Some("Monday, 21 December 2026, range of 9 days (1 week, 2 days), counting both"));
        assert_eq!(item(&quick, day(2026, 12, 17)).state, "today, in the range");
        // Tab to Today, and Enter: back to today, the range gone.
        press(&mut quick, Key::Tab);
        assert_eq!(quick.focus.id, Some(Id::Clock(Part::Today)));
        assert_eq!(press(&mut quick, Key::Enter), Outcome::Redraw);
        assert_eq!((quick.calendar.cursor, quick.calendar.range()), (d(2026, 12, 17), None));
        // Page Down away from the grid: the month changes, the date chosen
        // stays; Tab into the grid lands on the month's first.
        press(&mut quick, Key::PageDown);
        assert_eq!(item(&quick, Part::Title).name, "January 2027");
        quick.focus.id = Some(Id::Clock(Part::Next));
        press(&mut quick, Key::Tab);
        assert_eq!(quick.focus.id, Some(Id::Clock(day(2027, 1, 1))));
        assert_eq!(quick.calendar.cursor, d(2027, 1, 1), "the day the keyboard is on is the one chosen");
        // Esc closes from the grid.
        assert_eq!(press(&mut quick, Key::Escape), Outcome::Close);
    }

    #[test]
    fn the_title_zooms_out_to_months_and_years_and_a_pick_zooms_back_in() {
        let mut quick = open(true);
        quick.focus.id = Some(Id::Clock(Part::Title));
        assert_eq!(quick.spoken().as_deref(), Some("December 2026, button, show the months"));
        press(&mut quick, Key::Enter);
        assert_eq!(item(&quick, Part::Title).name, "2026");
        assert_eq!(quick.items().iter().filter(|i| matches!(i.id, Id::Clock(Part::Month(_)))).count(), 12);
        press(&mut quick, Key::Enter);
        assert_eq!(item(&quick, Part::Title).name, "2020 \u{2013} 2029");
        assert_eq!(item(&quick, Part::Title).role, Role::Text, "no further out");
        assert_eq!(item(&quick, Part::Prev).name, "Previous decade");
        // The keyboard goes to the years, on 2026; on to 2027 and in.
        assert_eq!(quick.focus, Focus { id: Some(Id::Clock(Part::Year(2026))), ring: true });
        press(&mut quick, Key::Right);
        press(&mut quick, Key::Enter);
        assert_eq!((quick.calendar.zoom, item(&quick, Part::Title).name), (Zoom::Months, "2027".to_owned()));
        assert_eq!(quick.focus.id, Some(Id::Clock(Part::Month(2027 * 12 + 11))));
        press(&mut quick, Key::Left);
        press(&mut quick, Key::Char(' '));
        assert_eq!(item(&quick, Part::Title).name, "November 2027");
        assert_eq!(quick.focus, Focus { id: Some(Id::Clock(day(2027, 11, 17))), ring: true });
        // By the mouse: the title, a month.
        let mut quick = open(false);
        click(&mut quick, Part::Title, Mods::default());
        assert_eq!(quick.calendar.zoom, Zoom::Months);
        click(&mut quick, Part::Month(2026 * 12 + 2), Mods::default());
        assert_eq!((item(&quick, Part::Title).name, quick.calendar.cursor), ("March 2026".to_owned(), d(2026, 3, 17)));
        assert!(!quick.focus.ring, "no ring after a click");
    }

    #[test]
    fn the_mouse_and_wheel_change_the_month_pick_days_and_ranges() {
        let mut quick = open(false);
        assert_eq!(click(&mut quick, Part::Next, Mods::default()), Outcome::Redraw);
        assert_eq!(item(&quick, Part::Title).name, "January 2027");
        assert_eq!(quick.calendar.cursor, d(2026, 12, 17), "the date chosen stays");
        click(&mut quick, day(2027, 1, 24), Mods::default());
        assert_eq!(info(&quick), ["Sunday, 24 January 2027".to_owned(), "in 38 days (5 weeks, 3 days)".to_owned()]);
        click(&mut quick, day(2027, 2, 3), Mods { shift: true, ..Mods::default() });
        assert_eq!(quick.calendar.range(), Some((d(2027, 1, 24), d(2027, 2, 3))));
        assert_eq!(item(&quick, Part::Title).name, "February 2027", "a day of the next month shows its month");
        // The wheel: up, the month before; down, the month after.
        let r = quick.rect;
        assert!(quick.wheel(r.left + 20, r.bottom - 100, 1));
        assert_eq!(item(&quick, Part::Title).name, "January 2027");
        quick.wheel(r.left + 20, r.bottom - 100, -1);
        quick.wheel(r.left + 20, r.bottom - 100, -1);
        assert_eq!(item(&quick, Part::Title).name, "March 2027");
        assert!(!quick.wheel(r.left - 5, r.top, 1), "not outside the panel");
        click(&mut quick, Part::Today, Mods::default());
        assert_eq!((item(&quick, Part::Title).name, quick.calendar.cursor), ("December 2026".to_owned(), d(2026, 12, 17)));
        // Hovering a day marks it.
        let r = item(&quick, day(2026, 12, 3)).rect;
        assert!(quick.hover(r.left + 3, r.top + 3));
        assert_eq!(quick.hot, Some(Id::Clock(day(2026, 12, 3))));
    }

    #[test]
    fn week_numbers_show_in_a_column_of_their_own() {
        let quick = open_with(ClockText { week_numbers: true, ..clock_text() }, panel::Scale::NORMAL, false);
        let weeks: Vec<String> = quick.items().iter().filter(|i| matches!(i.id, Id::Clock(Part::Week(_)))).map(|i| i.name.clone()).collect();
        assert_eq!(weeks, ["49", "50", "51", "52", "53", "1"], "ISO: 2026 has 53 weeks");
        assert!(item(&quick, Part::Week(0)).rect.right <= item(&quick, day(2026, 11, 30)).rect.left);
        assert_eq!(info(&quick)[0], "Thursday, 17 December 2026, week 51");
        let us = ClockText { week_numbers: true, format: ClockFormat { order: format::DateOrder::MonthDayYear, ..ClockFormat::default() }, ..clock_text() };
        let quick = open_with(us, panel::Scale::NORMAL, false);
        let weeks: Vec<String> = quick.items().iter().filter(|i| matches!(i.id, Id::Clock(Part::Week(_)))).map(|i| i.name.clone()).collect();
        assert_eq!(weeks, ["49", "50", "51", "52", "1", "2"], "US: the week of 1 January is week 1");
    }

    #[test]
    fn the_panel_fits_at_100_and_150_percent_with_three_clocks_and_week_numbers() {
        for scale in [panel::Scale(100), panel::Scale(125), panel::Scale(150)] {
            let quick = open_with(ClockText { week_numbers: true, ..clock_text() }, scale, true);
            let r = quick.rect;
            assert!(r.top >= 0 && r.bottom <= SCREEN.1 - TASKBAR, "{scale:?}: {r:?}");
            let items = quick.items();
            assert_eq!(items.iter().filter(|i| matches!(i.id, Id::Clock(Part::Day(_)))).count(), 42, "{scale:?}: nothing cut off");
            assert!(items.iter().any(|i| i.id == Id::Link(Section::DateTime)), "{scale:?}");
            for item in &items {
                assert!(r.left <= item.rect.left && item.rect.right <= r.right && item.rect.bottom <= r.bottom, "{scale:?}: {:?}", item.id);
            }
            // The words fit their lines.
            for part in [Part::Info(0), Part::Info(1)] {
                let i = item(&quick, part);
                assert!(panel::width(&i.name, false, TEXT, scale) <= i.rect.width(), "{scale:?}: {}", i.name);
            }
        }
        assert_eq!(open(false).rect.width(), WIDTH);
        assert_eq!(open_with(clock_text(), panel::Scale(150), false).rect.width(), WIDTH * 3 / 2);
    }

    #[test]
    fn today_is_marked_by_a_circle_and_the_date_chosen_by_a_square() {
        let mut quick = open(false);
        click(&mut quick, day(2026, 12, 9), Mods::default());
        let mut surface = crate::win32::gfx::Surface::new(SCREEN.0, SCREEN.1, 24);
        let mut p = Painter { surface: &mut surface, clip: crate::win32::gfx::Region::from_rect(Rect::sized(0, 0, SCREEN.0, SCREEN.1)), ox: 0, oy: 0, mirror: None, zoom: Default::default() };
        quick.paint(&mut p);
        let today = item(&quick, day(2026, 12, 17)).rect;
        let (cx, cy) = (today.left + today.width() / 2, today.top + today.height() / 2);
        assert_eq!(surface.get(cx - 11, cy), Some(theme::accent_strong()), "inside the circle");
        assert_ne!(surface.get(today.left + 3, today.top + 2), Some(theme::accent_strong()), "not its corners: a circle");
        let chosen = item(&quick, day(2026, 12, 9)).rect;
        assert_eq!(surface.get(chosen.left + 2, chosen.top + chosen.height() / 2), Some(theme::accent()), "the chosen day's square");
        assert_eq!(surface.get(chosen.left + 2, chosen.top + 2), Some(theme::accent()), "with corners");
        let saturday = item(&quick, day(2026, 12, 12)).rect;
        assert_eq!(surface.get(saturday.left + 1, saturday.top + 1), Some(theme::weekend_face()), "the weekend told apart");
    }

    #[test]
    fn public_holidays_are_marked_named_and_spoken_when_turned_on() {
        // Off (as by default): Christmas is a day like the others.
        let mut quick = open(false);
        assert_eq!(item(&quick, day(2026, 12, 25)).name, "Friday, 25 December 2026");
        // On, for England and Wales: Christmas, Boxing Day (a Saturday)
        // and its substitute on Monday 28th.
        let text = ClockText { holidays: Some("GB-EAW".into()), ..clock_text() };
        quick = open_with(text, panel::Scale::NORMAL, false);
        assert_eq!(item(&quick, day(2026, 12, 25)).name, "Friday, 25 December 2026, Christmas Day");
        assert_eq!(item(&quick, day(2026, 12, 28)).name, "Monday, 28 December 2026, Boxing Day (substitute day)");
        assert_eq!(item(&quick, day(2026, 12, 24)).name, "Thursday, 24 December 2026");
        // Spoken with its state, and in the chosen day's line.
        click(&mut quick, day(2026, 12, 25), Mods::default());
        assert_eq!(info(&quick)[0], "Friday, 25 December 2026, Christmas Day");
        let mut surface = crate::win32::gfx::Surface::new(SCREEN.0, SCREEN.1, 24);
        let mut p = Painter { surface: &mut surface, clip: crate::win32::gfx::Region::from_rect(Rect::sized(0, 0, SCREEN.0, SCREEN.1)), ox: 0, oy: 0, mirror: None, zoom: Default::default() };
        quick.paint(&mut p);
        // A bar under the number: a shape, not only a colour.
        let bar = |r: Rect| (r.top..r.bottom).any(|y| surface.get(r.left + r.width() / 2, y) == Some(theme::weekend()) && surface.get(r.left + r.width() / 2 - 3, y) == Some(theme::weekend()));
        assert!(bar(item(&quick, day(2026, 12, 28)).rect), "Monday 28th marked");
        assert!(!bar(item(&quick, day(2026, 12, 22)).rect), "a working day is not");
        // The keyboard says it.
        let mut quick = open_with(ClockText { holidays: Some("GB-EAW".into()), ..clock_text() }, panel::Scale::NORMAL, true);
        for _ in 0..8 {
            press(&mut quick, Key::Right);
        }
        assert_eq!(quick.spoken().as_deref(), Some("Friday, 25 December 2026, Christmas Day, in 8 days"));
        // The region: the user's choice, else the time zone's country's.
        let warsaw = find("Central European Standard Time").unwrap();
        let mut prefs = Prefs::default();
        assert_eq!(prefs.holidays_shown(&warsaw), None, "off by default");
        prefs.holidays = true;
        assert_eq!(prefs.holidays_shown(&warsaw).as_deref(), Some("PL"));
        assert_eq!(prefs.holidays_shown(&find("GMT Standard Time").unwrap()).as_deref(), Some("GB-EAW"));
        assert_eq!(prefs.holidays_shown(&find("Tokyo Standard Time").unwrap()).as_deref(), Some("JP"));
        assert_eq!(prefs.holidays_shown(&find("E. South America Standard Time").unwrap()), None, "no rules for Brazil");
        assert_eq!(prefs.holidays_shown(&zone::utc()), None);
        prefs.holiday_region = Some("US".into());
        assert_eq!(prefs.holidays_shown(&warsaw).as_deref(), Some("US"));
    }

    #[test]
    fn the_calendars_colours_are_readable() {
        // Both looks (#552).
        for mode in [theme::Mode::Dark, theme::Mode::Light] {
            theme::set_mode(mode);
            calendar_colours_are_readable();
        }
    }

    fn calendar_colours_are_readable() {
        for bg in [theme::surface(), theme::weekend_face()] {
            assert!(panel::contrast(theme::weekend(), bg) >= 4.5, "{bg:06x}");
            assert!(panel::contrast(theme::text_secondary(), bg) >= 4.5, "{bg:06x}");
        }
        // In a range every number is white.
        for bg in [theme::surface(), theme::weekend_face(), theme::selection(), theme::menu_hot()] {
            assert!(panel::contrast(theme::text(), bg) >= 4.5, "{bg:06x}");
        }
        // The other months' days: faint, but readable.
        assert!(panel::contrast(theme::faint(), theme::surface()) >= 3.0);
        assert!(panel::contrast(theme::faint(), theme::surface()) < panel::contrast(theme::text(), theme::surface()));
        // The chosen day's square against the panel.
        assert!(panel::contrast(theme::accent(), theme::surface()) >= 3.0);
    }

    #[test]
    fn a_new_day_moves_the_panel_on_today() {
        let mut quick = open(true);
        let mut snap = quick.snap.clone();
        snap.clock.today = d(2026, 12, 18);
        assert!(quick.show(snap, crate::shell::now()));
        assert_eq!(quick.calendar.cursor, d(2026, 12, 18));
        assert_eq!(item(&quick, day(2026, 12, 18)).state, "today");
    }

    fn at(year: u16, month: u16, day: u16, hour: u16, minute: u16, second: u16) -> i64 {
        SystemTime { year, month, weekday: 0, day, hour, minute, second, millis: 0 }.to_us().unwrap()
    }

    #[test]
    fn the_taskbar_shows_the_time_and_date_in_the_users_format_on_one_line_or_two() {
        let local = SystemTime::of_us(at(2026, 12, 17, 14, 5, 9));
        let h24 = ClockFormat::default();
        let prefs = Prefs::default();
        // The taskbar as it is (22 pixels inside): one line, the date beside.
        assert_eq!(taskbar_clock(&local, &h24, &prefs, 22), TaskbarClock { time: "14:05".into(), date: Some("Thu 17 Dec".into()), two_lines: false });
        // Tall enough: the time over the short date, in the user's order.
        assert_eq!(taskbar_clock(&local, &h24, &prefs, 34), TaskbarClock { time: "14:05".into(), date: Some("17/12/2026".into()), two_lines: true });
        let us = ClockFormat { twelve_hour: true, order: DateOrder::MonthDayYear, ..ClockFormat::default() };
        assert_eq!(taskbar_clock(&local, &us, &prefs, 34).date.as_deref(), Some("12/17/2026"));
        assert_eq!(taskbar_clock(&local, &us, &prefs, 34).time, "2:05 PM");
        // Seconds, and no date.
        let prefs = Prefs { seconds: true, date: false, ..Prefs::default() };
        assert_eq!(taskbar_clock(&local, &h24, &prefs, 34), TaskbarClock { time: "14:05:09".into(), date: None, two_lines: false });
    }

    /// The taskbar's clock with a fake clock: what it shows, and whether it
    /// is to be painted again, at each moment.
    fn shown(utc: i64, zone: &Zone, prefs: &Prefs) -> (i64, String) {
        let local = zone::to_local_us(zone, utc);
        (clock_key(local, prefs), taskbar_clock(&SystemTime::of_us(local), &ClockFormat::default(), prefs, 22).time)
    }

    #[test]
    fn the_taskbar_clock_changes_on_the_minute_and_at_once_when_the_time_or_zone_jumps() {
        let prefs = Prefs::default();
        let london = find("GMT Standard Time").unwrap();
        // On the minute exactly, not before.
        let t = at(2026, 12, 17, 14, 5, 0);
        assert_eq!(shown(t - 1, &london, &prefs).0 + 1, shown(t, &london, &prefs).0);
        assert_eq!(shown(t, &london, &prefs).0, shown(t + 59_999_999, &london, &prefs).0);
        // With seconds, every second.
        let seconds = Prefs { seconds: true, ..Prefs::default() };
        assert_ne!(shown(t, &london, &seconds).0, shown(t + 1_000_000, &london, &seconds).0);
        assert_eq!(shown(t + 1_000_000, &london, &seconds).1, "14:05:01");
        // Set by hand an hour on (the minute's number the same): at once.
        let (before, after) = (shown(t, &london, &prefs), shown(t + 3_600_000_000, &london, &prefs));
        assert_ne!(before.0, after.0);
        assert_eq!((before.1.as_str(), after.1.as_str()), ("14:05", "15:05"));
        // Back by a day after a wrong time server, or a sleep of a day: at
        // once too.
        assert_ne!(shown(t, &london, &prefs).0, shown(t + 86_400_000_000, &london, &prefs).0);
        // Another zone an hour off: at once.
        let paris = find("Romance Standard Time").unwrap();
        assert_ne!(shown(t, &london, &prefs), shown(t, &paris, &prefs));
        assert_eq!(shown(t, &paris, &prefs).1, "15:05");
        // A daylight saving change: 00:59 UTC is 00:59 in London on the
        // last Sunday of March 2027 (the 28th); a minute later it is 02:00.
        let spring = at(2027, 3, 28, 0, 59, 0);
        assert_eq!(shown(spring, &london, &prefs).1, "00:59");
        assert_eq!(shown(spring + 60_000_000, &london, &prefs).1, "02:00");
        assert_eq!(shown(spring + 60_000_000, &london, &prefs).0, shown(spring, &london, &prefs).0 + 61);
        // And back in October: 00:59 UTC is 01:59 summer time; a minute
        // on, 01:00 again: a different moment, painted again.
        let autumn = at(2027, 10, 31, 0, 59, 0);
        assert_eq!(shown(autumn, &london, &prefs).1, "01:59");
        assert_eq!(shown(autumn + 60_000_000, &london, &prefs).1, "01:00");
        assert_ne!(shown(autumn, &london, &prefs).0, shown(autumn + 60_000_000, &london, &prefs).0);
    }

    #[test]
    fn other_clocks_say_their_time_and_offset_each_with_its_own_daylight_saving() {
        let warsaw = find("Central European Standard Time").unwrap();
        let f = ClockFormat::default();
        let london = OtherClock { name: "London".into(), zone: "GMT Standard Time".into() };
        let new_york = OtherClock { name: "New York".into(), zone: "Eastern Standard Time".into() };
        let sydney = OtherClock { name: "Sydney".into(), zone: "AUS Eastern Standard Time".into() };
        let delhi = OtherClock { name: "Delhi".into(), zone: "India Standard Time".into() };
        let t = at(2026, 12, 17, 14, 42, 0);
        let line = |c: &OtherClock, t: i64| other_line(c, t, &warsaw, &f).unwrap();
        assert_eq!(line(&london, t), OtherLine { name: "London".into(), time: "14:42".into(), offset: "1 hour behind".into() });
        assert_eq!(line(&london, t).sentence(), "London: 14:42, 1 hour behind");
        assert_eq!(line(&new_york, t).offset, "6 hours behind");
        assert_eq!(line(&delhi, t).offset, "4 hours 30 minutes ahead");
        // Sydney is in its summer (11 hours ahead of UTC): past midnight
        // there.
        assert_eq!(line(&sydney, t), OtherLine { name: "Sydney".into(), time: "01:42 tomorrow".into(), offset: "10 hours ahead".into() });
        // In March the US is on summer time from the 8th, Europe only from
        // the 29th: New York is 5 hours behind for those three weeks.
        assert_eq!(line(&new_york, at(2026, 3, 16, 12, 0, 0)).offset, "5 hours behind");
        assert_eq!(line(&new_york, at(2026, 4, 16, 12, 0, 0)).offset, "6 hours behind");
        // In July Sydney is on standard time, Warsaw on summer time.
        assert_eq!(line(&sydney, at(2026, 7, 1, 12, 0, 0)).offset, "8 hours ahead");
        // Early in the morning here, it is still yesterday in New York.
        assert_eq!(line(&new_york, at(2026, 12, 17, 0, 30, 0)).time, "19:30 yesterday");
        // Almaty, a place with a history of its own (#602): 5 hours ahead
        // of Warsaw's winter in December 2023 (UTC+6), 4 since March 2024.
        let almaty = OtherClock { name: "Almaty".into(), zone: "Asia/Almaty".into() };
        assert_eq!(line(&almaty, at(2023, 12, 17, 12, 0, 0)).offset, "5 hours ahead");
        assert_eq!(line(&almaty, t).offset, "4 hours ahead");
        // A zone OTW does not know: no line.
        assert_eq!(other_line(&OtherClock { name: "Atlantis".into(), zone: "Atlantis Time".into() }, t, &warsaw, &f), None);
        assert_eq!(offset_words(0), "same time");
        assert_eq!(offset_words(-45), "45 minutes behind");
        assert_eq!(offset_words(345), "5 hours 45 minutes ahead");
        // The tip: the date, then each clock.
        let local = SystemTime::of_us(zone::to_local_us(&warsaw, t));
        assert_eq!(tip(&local, &f, &[line(&london, t)]), "Thursday, 17 December 2026\nLondon: 14:42, 1 hour behind");
    }

    #[test]
    fn the_clocks_and_choices_are_kept_where_windows_keeps_them() {
        let root = crate::win32::crt::TestDir::drive("clockprefs").kept();
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        let hkcu = "HKEY_USERS\\S-1-5-21-1-2-3-1001";
        assert_eq!(Prefs::load(hkcu), Prefs::default());
        let prefs = Prefs {
            seconds: true,
            date: false,
            week_numbers: true,
            clocks: vec![OtherClock { name: "London".into(), zone: "GMT Standard Time".into() }, OtherClock { name: "Tokyo".into(), zone: "Tokyo Standard Time".into() }],
            holidays: true,
            holiday_region: Some("DE-BY".into()),
        };
        prefs.save(hkcu);
        assert_eq!(Prefs::load(hkcu), prefs);
        assert_eq!(Prefs::of_user(hkcu), prefs);
        assert_eq!(dword(&format!("{hkcu}\\{ADVANCED}"), "ShowSecondsInSystemClock"), Some(1));
        assert_eq!(text(&format!("{hkcu}\\{ADDITIONAL}\\2"), "TzRegKeyName").as_deref(), Some("Tokyo Standard Time"));
        assert_eq!(text(&format!("{hkcu}\\{SAVED}"), "HolidayRegion").as_deref(), Some("DE-BY"));
        // One clock fewer: its key goes; no region chosen: its value goes.
        let fewer = Prefs { clocks: prefs.clocks[..1].to_vec(), holiday_region: None, ..prefs.clone() };
        fewer.save(hkcu);
        assert_eq!(Prefs::of_user(hkcu), fewer, "the cache follows a change");
        assert!(!registry::key_exists(&format!("{hkcu}\\{ADDITIONAL}\\2")));
        // A clock Windows wrote with no name: its zone's first place; one
        // turned off, or of a zone OTW lacks, is left out.
        let key = format!("{hkcu}\\{ADDITIONAL}\\2");
        registry::set(&key, "Enable", REG_DWORD, &1u32.to_le_bytes());
        registry::set(&key, "TzRegKeyName", REG_SZ, b"Tokyo Standard Time\0");
        let key3 = format!("{hkcu}\\{ADDITIONAL}\\3");
        registry::set(&key3, "Enable", REG_DWORD, &1u32.to_le_bytes());
        registry::set(&key3, "TzRegKeyName", REG_SZ, b"Mars Standard Time");
        assert_eq!(Prefs::load(hkcu).clocks[1], OtherClock { name: "Tokyo".into(), zone: "Tokyo Standard Time".into() });
        assert_eq!(Prefs::load(hkcu).clocks.len(), 2);
        registry::set(&key, "Enable", REG_DWORD, &0u32.to_le_bytes());
        assert_eq!(Prefs::load(hkcu).clocks.len(), 1);
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn places_come_from_the_zones_names_and_are_found_by_any_part() {
        let all = find_places("");
        assert!(all.len() > 100, "{}", all.len());
        // By name as Explorer sorts (#697): "Port Moresby", "Port of Spain",
        // "Port-au-Prince", "Porto-Novo".
        assert!(all.windows(2).all(|w| crate::win32::collate::compare(&w[0].name, &w[1].name).is_le()));
        let port: Vec<&str> = all.iter().map(|p| p.name.as_str()).filter(|n| n.starts_with("Port")).collect();
        assert_eq!(port, ["Port Moresby", "Port of Spain", "Port-au-Prince", "Porto Velho", "Porto-Novo"]);
        let london = find_places("lond");
        assert_eq!(london[0], Place { name: "London".into(), zone: "GMT Standard Time".into(), offset: "UTC+00:00".into() });
        let names: Vec<&str> = london.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["London", "Canaries", "Dublin", "Faroes", "Guernsey", "Isle of Man", "Jersey", "Lisbon", "Madeira"], "then the others of its zone");
        // Lisbon, on Central European time in 1992-1996, and Madeira, which
        // the zone's name leaves out, are zones of their own (#602).
        assert_eq!(london.iter().filter(|p| p.zone != "GMT Standard Time").map(|p| p.zone.as_str()).collect::<Vec<_>>(), ["Atlantic/Canary", "Atlantic/Faeroe", "Europe/Lisbon", "Atlantic/Madeira"]);
        let tokyo = find_places("tokyo");
        assert_eq!((tokyo[0].name.as_str(), tokyo[0].offset.as_str()), ("Tokyo", "UTC+09:00"), "the place named first, then its zone's others");
        assert_eq!(zone_offset("(UTC) Coordinated Universal Time"), "UTC+00:00");
        assert_eq!(zone_offset("(UTC+05:30) Chennai, Kolkata, Mumbai, New Delhi"), "UTC+05:30");
        assert_eq!(tokyo.len(), 4, "Dili, Jayapura and Palau share its zone");
        assert!(find_places("UTC+05:30").iter().any(|p| p.name == "Kolkata"));
        assert!(find_places("eastern standard").iter().any(|p| p.name == "New York"));
        // Places whose zone OTW once lacked.
        for (place, key) in [("Casablanca", "Morocco Standard Time"), ("Amman", "Jordan Standard Time"), ("Hong Kong", "China Standard Time"), ("Kamchatka", "Russia Time Zone 11"), ("Chatham Islands", "Chatham Islands Standard Time")] {
            assert!(find_places(place).iter().any(|p| p.name == place && find(&p.zone).is_some_and(|z| zone::windows_key(&z) == key)), "{place}");
        }
        // A place whose history is not its zone's main city's is a zone of
        // its own (#602): Almaty was UTC+6 until 2024, under Tashkent's key.
        let almaty = find_places("almaty");
        assert_eq!(almaty[0], Place { name: "Almaty".into(), zone: "Asia/Almaty".into(), offset: "UTC+05:00".into() });
        assert!(find_places("west asia").iter().any(|p| p.zone == "Asia/Almaty"), "found by its key too");
        assert_eq!(find_places("Hong Kong")[0].zone, "Asia/Hong_Kong");
        assert_eq!(find_places("Tashkent")[0].zone, "West Asia Standard Time");
        assert_eq!(all.iter().filter(|p| p.name == "Oral").count(), 1, "named once, by its own zone");
        assert!(find_places("UTC").iter().any(|p| p.name == "Coordinated Universal Time" && p.zone == "UTC"));
        assert!(find_places("zzzz").is_empty());
        // #690: without case for all of Unicode, and without accents (the
        // zones' names are written without them).
        assert_eq!(find_places("Bogotá")[0].name, "Bogota");
        assert_eq!(find_places("SÃO TOMÉ")[0].name, "Sao Tome");
        assert_eq!(find_places("asunción")[0].name, "Asuncion");
        assert_eq!(place_of(&find("GMT Standard Time").unwrap()), "London");
    }

    #[test]
    fn distances_are_said_in_days_weeks_and_longer_spans() {
        let today = d(2026, 12, 17);
        assert_eq!(distance(today, today), "Today");
        assert_eq!(distance(today, d(2026, 12, 18)), "Tomorrow");
        assert_eq!(distance(today, d(2026, 12, 16)), "Yesterday");
        assert_eq!(distance(today, d(2026, 12, 24)), "in 7 days");
        assert_eq!(distance(today, d(2026, 11, 26)), "3 weeks ago");
        assert_eq!(distance(today, d(2027, 1, 31)), "in 45 days (6 weeks, 3 days)");
        assert_eq!(distance(today, d(2028, 1, 21)), "in 400 days (1 year, 1 month, 4 days)");
        assert_eq!(distance(today, d(2025, 12, 17)), "365 days (1 year) ago");
        assert_eq!(distance(today, d(2027, 2, 17)), "in 62 days (2 months)");
        assert_eq!(range_words(d(2026, 12, 24), d(2027, 1, 3)), "11 days (1 week, 4 days), counting both");
        assert_eq!(range_words(d(2027, 1, 3), d(2026, 12, 24)), "11 days (1 week, 4 days), counting both");
        assert_eq!(range_words(d(2026, 12, 24), d(2026, 12, 26)), "3 days, counting both");
        assert_eq!(range_words(d(2026, 12, 1), d(2026, 12, 14)), "14 days (2 weeks), counting both");
    }

    #[test]
    fn the_calendar_pages_zooms_and_keeps_to_the_dates_there_are() {
        let mut cal = Calendar::new(d(2026, 12, 17));
        assert_eq!((cal.title(), cal.stop()), ("December 2026".to_owned(), Part::Day(d(2026, 12, 17).days())));
        cal.page(1);
        assert_eq!(cal.title(), "January 2027");
        assert_eq!(cal.stop(), Part::Day(d(2027, 1, 1).days()), "neither chosen nor today shown: the first");
        cal.page(-2);
        assert_eq!(cal.stop(), Part::Day(d(2026, 11, 1).days()));
        cal.zoom_out();
        assert_eq!((cal.zoom, cal.title()), (Zoom::Months, "2026".to_owned()));
        assert_eq!(cal.stop(), Part::Month(2026 * 12 + 11), "the chosen date's month");
        cal.zoom_out();
        assert_eq!((cal.zoom, cal.title()), (Zoom::Years, "2020 \u{2013} 2029".to_owned()));
        cal.page(1);
        assert_eq!(cal.title(), "2030 \u{2013} 2039");
        cal.zoom_in(Part::Year(2031));
        assert_eq!((cal.zoom, cal.shown.year, cal.cursor), (Zoom::Months, 2031, d(2031, 12, 17)));
        cal.zoom_in(Part::Month(2031 * 12 + 1));
        assert_eq!((cal.zoom, cal.shown, cal.cursor), (Zoom::Days, d(2031, 2, 1), d(2031, 2, 17)));
        // A day the month lacks: its last.
        cal.cursor = d(2031, 1, 31);
        cal.zoom_in(Part::Month(2031 * 12 + 1));
        assert_eq!(cal.cursor, d(2031, 2, 28));
        cal.go_today();
        assert_eq!((cal.zoom, cal.shown, cal.cursor, cal.anchor), (Zoom::Days, d(2026, 12, 1), d(2026, 12, 17), None));
        // At the ends of time: no further.
        cal.choose(Date::MIN, false);
        assert!(!cal.can_page(-1) && cal.can_page(1));
        cal.page(-1);
        assert_eq!(cal.shown, Date::MIN);
        cal.choose(Date::MAX, false);
        assert!(!cal.can_page(1));
        cal.zoom_out();
        cal.zoom_out();
        assert_eq!(cal.title(), "30820 \u{2013} 30829");
        assert!(!cal.can_page(1) && cal.can_page(-1));
        // A new day: the calendar on today goes along; one looking
        // elsewhere stays.
        let mut cal = Calendar::new(d(2026, 12, 31));
        cal.see_today(d(2027, 1, 1));
        assert_eq!((cal.cursor, cal.shown), (d(2027, 1, 1), d(2027, 1, 1)));
        cal.choose(d(2027, 3, 5), false);
        cal.see_today(d(2027, 1, 2));
        assert_eq!((cal.today, cal.cursor), (d(2027, 1, 2), d(2027, 3, 5)));
    }

    #[test]
    fn keys_move_the_date_by_days_weeks_and_months_and_shift_makes_a_range() {
        let mut cal = Calendar::new(d(2026, 12, 17));
        let none = Mods::default();
        let shift = Mods { shift: true, ..Mods::default() };
        let ctrl = Mods { ctrl: true, ..Mods::default() };
        let here = |cal: &Calendar| cal.cursor_part();
        let mv = |cal: &Calendar, key, mods| cal.moved(cal.cursor_part(), key, mods, Weeks::ISO).unwrap();
        assert_eq!(mv(&cal, Key::Right, none), d(2026, 12, 18));
        assert_eq!(mv(&cal, Key::Left, none), d(2026, 12, 16));
        assert_eq!(mv(&cal, Key::Down, none), d(2026, 12, 24));
        assert_eq!(mv(&cal, Key::Up, none), d(2026, 12, 10));
        assert_eq!(mv(&cal, Key::Home, none), d(2026, 12, 14), "Monday");
        assert_eq!(mv(&cal, Key::End, none), d(2026, 12, 20), "Sunday");
        assert_eq!(cal.moved(here(&cal), Key::Home, none, Weeks::US).unwrap(), d(2026, 12, 13), "from Sunday");
        assert_eq!(mv(&cal, Key::PageDown, none), d(2027, 1, 17));
        assert_eq!(mv(&cal, Key::PageUp, ctrl), d(2025, 12, 17));
        assert_eq!(cal.moved(here(&cal), Key::Char('x'), none, Weeks::ISO), None);
        // Into the next month: it is shown.
        cal.choose(d(2026, 12, 31), false);
        cal.choose(mv(&cal, Key::Right, none), false);
        assert_eq!((cal.cursor, cal.shown), (d(2027, 1, 1), d(2027, 1, 1)));
        // Shift: a range from where it was.
        cal.choose(mv(&cal, Key::Down, shift), true);
        cal.choose(mv(&cal, Key::Right, shift), true);
        assert_eq!(cal.range(), Some((d(2027, 1, 1), d(2027, 1, 9))));
        assert_eq!(cal.info(&ClockFormat::default(), false), ["01/01/2027 \u{2013} 09/01/2027".to_owned(), "9 days (1 week, 2 days), counting both".to_owned()]);
        // Without Shift, the range goes.
        cal.choose(mv(&cal, Key::Left, none), false);
        assert_eq!(cal.range(), None);
        assert_eq!(cal.info(&ClockFormat::default(), true), ["Friday, 8 January 2027, week 1".to_owned(), "in 22 days (3 weeks, 1 day)".to_owned()]);
        // Months: a row of four; years: Page by a decade.
        cal.zoom_out();
        assert_eq!(mv(&cal, Key::Down, none), d(2027, 5, 8));
        assert_eq!(mv(&cal, Key::End, none), d(2027, 4, 8));
        assert_eq!(mv(&cal, Key::PageDown, none), d(2028, 1, 8));
        cal.zoom_out();
        assert_eq!(mv(&cal, Key::Right, none), d(2028, 1, 8));
        assert_eq!(mv(&cal, Key::PageUp, none), d(2017, 1, 8));
        // The cells run 2019 to 2030, four a row: 2027 starts the last.
        assert_eq!(mv(&cal, Key::Home, none), d(2027, 1, 8));
        assert_eq!(mv(&cal, Key::End, none), d(2030, 1, 8));
        // A leap day moved a year: 28 February.
        let mut cal = Calendar::new(d(2024, 2, 29));
        cal.zoom = Zoom::Years;
        assert_eq!(mv(&cal, Key::Right, none), d(2025, 2, 28));
    }
}
