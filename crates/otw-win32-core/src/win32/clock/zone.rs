//! Time zones as Windows describes them: a bias from UTC and, for zones
//! with daylight saving time, the yearly rules of when it starts and ends
//! (`TIME_ZONE_INFORMATION`, the `TZI` value of the registry's time zone
//! database), with a rule of its own for each year whose rules were
//! different (the `Dynamic DST` key: the US before 2007, Mexico before
//! 2023, Egypt, Morocco, Kazakhstan's move in 2024...).
//!
//! The zones and their rules are `zones_data`, generated from the IANA
//! time zone database and Unicode CLDR by `scripts/gen-timezones.py`.
//!
//! The machine's zone is kept where Windows keeps it,
//! `HKLM\SYSTEM\CurrentControlSet\Control\TimeZoneInformation`, and the
//! zones it can be set to under `HKLM\SOFTWARE\Microsoft\Windows NT\
//! CurrentVersion\Time Zones` (which programs such as Qt enumerate).
//!
//! A rule is a SYSTEMTIME with year 0: the `day`th (1-4, 5 the last)
//! `weekday` of `month`, at a local time of day: daylight time starts at
//! that time of standard time, and ends at that time of daylight time.
//! A year whose standard offset changed is, as on Windows, a "daylight"
//! period from 1 January to the change (or from the change to the end of
//! the year) at the old offset.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::zones_data as data;
use super::{civil_from_days, days_from_civil, days_in_month, SystemTime};
use crate::win32::registry;

pub const KEY: &str = r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\TimeZoneInformation";
pub const DATABASE: &str = r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Time Zones";

const REG_SZ: u32 = 1;
const REG_BINARY: u32 = 3;
const REG_DWORD: u32 = 4;

/// TIME_ZONE_INFORMATION's numbers (the registry's 44-byte TZI).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tzi {
    /// Minutes: UTC = local time + bias.
    pub bias: i32,
    pub standard_bias: i32,
    pub daylight_bias: i32,
    /// When daylight time ends (month 0: never).
    pub standard: SystemTime,
    /// When daylight time starts.
    pub daylight: SystemTime,
}

impl Tzi {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(44);
        out.extend_from_slice(&self.bias.to_le_bytes());
        out.extend_from_slice(&self.standard_bias.to_le_bytes());
        out.extend_from_slice(&self.daylight_bias.to_le_bytes());
        out.extend_from_slice(&self.standard.to_bytes());
        out.extend_from_slice(&self.daylight.to_bytes());
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 44 {
            return None;
        }
        let long = |at: usize| i32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        Some(Self {
            bias: long(0),
            standard_bias: long(4),
            daylight_bias: long(8),
            standard: SystemTime::from_bytes(&bytes[12..28]),
            daylight: SystemTime::from_bytes(&bytes[28..44]),
        })
    }

    /// Whether the zone has daylight saving time at all.
    pub fn has_daylight(&self) -> bool {
        self.standard.month != 0 && self.daylight.month != 0 && self.daylight_bias != self.standard_bias
    }
}

/// A time zone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Zone {
    /// Its name in the database (`TimeZoneKeyName`), e.g. "Pacific Standard Time".
    pub key: String,
    /// "(UTC-08:00) Los Angeles".
    pub display: String,
    pub standard_name: String,
    pub daylight_name: String,
    /// The rule (for a zone of the database: its latest).
    pub tzi: Tzi,
    /// "Adjust for daylight saving time automatically" is off.
    pub daylight_disabled: bool,
    /// The zone of the database (an index of `zones_data::ZONES`) whose
    /// rule for each year is used instead of `tzi`: None for a zone a
    /// program described with a TIME_ZONE_INFORMATION alone, which has
    /// the one rule for every year.
    pub dynamic: Option<usize>,
}

impl Zone {
    /// Whether this zone, as set, moves its clocks for daylight saving
    /// (by its latest rule).
    pub fn observes_daylight(&self) -> bool {
        self.tzi.has_daylight() && !self.daylight_disabled
    }

    /// The zone with the rule of `year` as its rule (what Windows gives
    /// for that year: GetTimeZoneInformationForYear).
    pub fn in_year(&self, year: i64) -> Zone {
        Zone { tzi: tzi_for_year(self, year), ..self.clone() }
    }
}

/// A rule's date from the table (see `zones_data`).
fn unpack(packed: u32) -> SystemTime {
    let field = |shift: u32, bits: u32| ((packed >> shift) & ((1 << bits) - 1)) as u16;
    if packed == 0 {
        return SystemTime::default();
    }
    let (month, weekday, week, minutes) = (field(0, 4), field(4, 3), field(7, 3), field(10, 11));
    let (hour, minute, second, millis) = if field(21, 1) != 0 { (23, 59, 59, 999) } else { (minutes / 60, minutes % 60, 0, 0) };
    SystemTime { year: 0, month, weekday, day: week, hour, minute, second, millis }
}

fn rule(index: u16) -> Tzi {
    let (bias, daylight_bias, standard, daylight) = data::RULES[index as usize];
    Tzi { bias: bias.into(), standard_bias: 0, daylight_bias: daylight_bias.into(), standard: unpack(standard), daylight: unpack(daylight) }
}

/// A zone of the table: (from year, rule) for each year its rule
/// changed, the first for every year before it, the last for every year
/// after. Indexes past `zones_data::ZONES` are its `PLACES`.
fn years(index: usize) -> &'static [(u16, u16)] {
    match index.checked_sub(data::ZONES.len()) {
        Some(place) => data::PLACES[place].5,
        None => data::ZONES[index].4,
    }
}

/// The rule of a zone of the database in `year`.
fn rule_in(index: usize, year: i64) -> Tzi {
    let years = years(index);
    let at = years.partition_point(|&(from, _)| from as i64 <= year).max(1);
    rule(years[at - 1].1)
}

/// The rule `zone` keeps in `year`.
pub fn tzi_for_year(zone: &Zone, year: i64) -> Tzi {
    match zone.dynamic {
        Some(index) => rule_in(index, year),
        None => zone.tzi,
    }
}

/// The years a zone of the database has rules of their own for, from
/// `floor` on, as the registry's `Dynamic DST` key lists them: (first
/// year, last year, the rule of each year from the first to the last).
/// None when its rule has not changed since `floor`.
pub fn dynamic_years(zone: &Zone, floor: i64) -> Option<(i64, i64, Vec<Tzi>)> {
    let index = zone.dynamic?;
    let years = years(index);
    let (first, last) = (floor.max(years[0].0 as i64), years[years.len() - 1].0 as i64);
    if years.len() < 2 || last <= first {
        return None;
    }
    Some((first, last, (first..=last).map(|year| rule_in(index, year)).collect()))
}

/// The standard name of a zone (Windows': mostly its key).
fn standard_name(key: &str) -> String {
    if key == "UTC" { "Coordinated Universal Time".into() } else { key.into() }
}

fn daylight_name(key: &str) -> String {
    if key == "UTC" { standard_name(key) } else { key.replace("Standard", "Daylight") }
}

fn of_index(index: usize) -> Zone {
    if let Some(place) = index.checked_sub(data::ZONES.len()) {
        return of_place(place);
    }
    let (key, display, _, _, years) = data::ZONES[index];
    Zone {
        key: key.into(),
        display: display.into(),
        standard_name: standard_name(key),
        daylight_name: daylight_name(key),
        tzi: rule(years[years.len() - 1].1),
        daylight_disabled: false,
        dynamic: Some(index),
    }
}

/// A place whose history is not its Windows key's main city's (Almaty,
/// at UTC+6 until 2024 under Tashkent's key): a zone OTW alone has, named
/// by its IANA zone ("Asia/Almaty"), with the key's standard and daylight
/// names. Windows converts such a place's past dates by the main city's
/// rules; OTW's clocks for other places convert them by its own.
fn of_place(place: usize) -> Zone {
    let (iana, _, display, _, key, years) = data::PLACES[place];
    let key = data::ZONES[key as usize].0;
    Zone {
        key: iana.into(),
        display: display.into(),
        standard_name: standard_name(key),
        daylight_name: daylight_name(key),
        tzi: rule(years[years.len() - 1].1),
        daylight_disabled: false,
        dynamic: Some(data::ZONES.len() + place),
    }
}

/// The IANA zone a zone of the table was made from ("America/Los_Angeles").
pub fn iana_name(zone: &Zone) -> Option<&'static str> {
    zone.dynamic.map(|index| match index.checked_sub(data::ZONES.len()) {
        Some(place) => data::PLACES[place].0,
        None => data::ZONES[index].2,
    })
}

/// The Windows key a zone of the table is (for a place of its own: the
/// key that covers it, "West Asia Standard Time" for Almaty).
pub fn windows_key(zone: &Zone) -> &str {
    match zone.dynamic.and_then(|index| index.checked_sub(data::ZONES.len())) {
        Some(place) => data::ZONES[data::PLACES[place].4 as usize].0,
        None => &zone.key,
    }
}

/// The country (ISO 3166 code, "KZ") a zone of the table's city is in:
/// none for a zone of no country (UTC, "UTC-11").
pub fn country(zone: &Zone) -> Option<&'static str> {
    let index = zone.dynamic?;
    let country = match index.checked_sub(data::ZONES.len()) {
        Some(place) => data::PLACES[place].3,
        None => data::ZONES[index].3,
    };
    (!country.is_empty()).then_some(country)
}

/// The places with a history of their own, by IANA name.
pub fn places() -> Vec<Zone> {
    (0..data::PLACES.len()).map(of_place).collect()
}

/// Every zone Windows has, west to east.
pub fn zones() -> Vec<Zone> {
    (0..data::ZONES.len()).map(of_index).collect()
}

fn index_of(key: &str) -> Option<usize> {
    data::ZONES.iter().position(|e| e.0.eq_ignore_ascii_case(key))
}

/// A zone by its key name (any case), or by an IANA name: a place with
/// a history of its own ("Asia/Almaty"), or a key's main city
/// ("Asia/Tashkent").
pub fn find(key: &str) -> Option<Zone> {
    let place = || data::PLACES.iter().position(|e| e.0.eq_ignore_ascii_case(key)).map(|i| data::ZONES.len() + i);
    let main = || data::ZONES.iter().position(|e| e.2.eq_ignore_ascii_case(key));
    index_of(key).or_else(place).or_else(main).map(of_index)
}

pub fn utc() -> Zone {
    find("UTC").expect("UTC is known")
}

// ── Daylight saving ──────────────────────────────────────────────────────

/// When `rule` falls in `year`, as local Unix seconds (in the time the
/// rule is written in), or None for no rule.
pub fn transition(year: i64, rule: &SystemTime) -> Option<i64> {
    if rule.month == 0 || rule.month > 12 {
        return None;
    }
    let month = rule.month as i64;
    let time = rule.hour as i64 * 3600 + rule.minute as i64 * 60 + rule.second as i64;
    if rule.year != 0 {
        // An absolute date, that year only.
        if rule.year as i64 != year {
            return None;
        }
        return Some(days_from_civil(year, month, rule.day as i64) * 86_400 + time);
    }
    let first = days_from_civil(year, month, 1);
    let first_weekday = super::weekday(first);
    let offset = (rule.weekday as i64 - first_weekday).rem_euclid(7);
    let mut day = 1 + offset + 7 * (rule.day.clamp(1, 5) as i64 - 1);
    while day > days_in_month(year, month) {
        day -= 7;
    }
    Some((first + day - 1) * 86_400 + time + i64::from(rule.millis >= 500))
}

/// When daylight time starts and ends by `tzi` in `year` (UTC Unix seconds).
fn period(tzi: &Tzi, year: i64) -> Option<(i64, i64)> {
    if !tzi.has_daylight() {
        return None;
    }
    // It starts at a time of standard time and ends at one of daylight time.
    let start = transition(year, &tzi.daylight)? + (tzi.bias + tzi.standard_bias) as i64 * 60;
    let end = transition(year, &tzi.standard)? + (tzi.bias + tzi.daylight_bias) as i64 * 60;
    Some((start, end))
}

/// When daylight time starts and ends in `year` (UTC Unix seconds).
pub fn daylight_period(zone: &Zone, year: i64) -> Option<(i64, i64)> {
    if zone.daylight_disabled {
        return None;
    }
    period(&tzi_for_year(zone, year), year)
}

/// The rule in force at `utc_secs` (that of the year as the zone's
/// standard time sees it), and whether daylight time is.
fn state(zone: &Zone, utc_secs: i64) -> (Tzi, bool) {
    let year_by = |bias: i32| civil_from_days((utc_secs - bias as i64 * 60).div_euclid(86_400)).0;
    let year = year_by(tzi_for_year(zone, year_by(zone.tzi.bias)).bias);
    let tzi = tzi_for_year(zone, year);
    let daylight = match period(&tzi, year) {
        _ if zone.daylight_disabled => false,
        None => false,
        Some((start, end)) if start < end => (start..end).contains(&utc_secs),
        // The southern hemisphere: daylight time spans the new year.
        Some((start, end)) => utc_secs >= start || utc_secs < end,
    };
    (tzi, daylight)
}

/// Whether daylight time is in force at `utc_secs`.
pub fn is_daylight(zone: &Zone, utc_secs: i64) -> bool {
    state(zone, utc_secs).1
}

/// Minutes to add to local time for UTC at `utc_secs` (bias and the
/// standard or daylight bias).
pub fn bias_at(zone: &Zone, utc_secs: i64) -> i32 {
    let (tzi, daylight) = state(zone, utc_secs);
    tzi.bias + if daylight { tzi.daylight_bias } else { tzi.standard_bias }
}

/// Local time (Unix microseconds as if local were UTC) of a UTC time.
pub fn to_local_us(zone: &Zone, utc_us: i64) -> i64 {
    utc_us - bias_at(zone, utc_us.div_euclid(1_000_000)) as i64 * 60_000_000
}

/// UTC of a local time. A time that happens twice (when the clocks go
/// back) is taken as the first; one that never happens (when they go
/// forward) as if standard time went on.
pub fn to_utc_us(zone: &Zone, local_us: i64) -> i64 {
    let year = civil_from_days(local_us.div_euclid(86_400_000_000)).0;
    let tzi = tzi_for_year(zone, year);
    let standard = tzi.bias + tzi.standard_bias;
    for bias in [tzi.bias + tzi.daylight_bias, standard] {
        let utc = local_us + bias as i64 * 60_000_000;
        if bias_at(zone, utc.div_euclid(1_000_000)) == bias {
            return utc;
        }
    }
    local_us + standard as i64 * 60_000_000
}

/// TIME_ZONE_ID_UNKNOWN 0 (no daylight saving that year), _STANDARD 1,
/// _DAYLIGHT 2.
pub fn zone_id(zone: &Zone, utc_secs: i64) -> u32 {
    let (tzi, daylight) = state(zone, utc_secs);
    if zone.daylight_disabled || !tzi.has_daylight() {
        0
    } else if daylight {
        2
    } else {
        1
    }
}

// ── The registry ─────────────────────────────────────────────────────────

fn text(path: &str, value: &str) -> Option<String> {
    registry::query(path, value).filter(|(kind, _)| matches!(kind, 1 | 2)).map(|(_, data)| String::from_utf8_lossy(&data).into_owned())
}

fn dword(path: &str, value: &str) -> Option<u32> {
    registry::query(path, value).and_then(|(_, data)| data.get(..4).map(|b| u32::from_le_bytes(b.try_into().unwrap())))
}

/// The machine's zone, as the registry has it (UTC when it has none).
pub fn load() -> Zone {
    let Some(bias) = dword(KEY, "Bias") else {
        return utc();
    };
    let start = |name: &str| registry::query(KEY, name).map(|(_, d)| SystemTime::from_bytes(&d)).unwrap_or_default();
    let tzi = Tzi {
        bias: bias as i32,
        standard_bias: dword(KEY, "StandardBias").unwrap_or(0) as i32,
        daylight_bias: dword(KEY, "DaylightBias").unwrap_or(0) as i32,
        standard: start("StandardStart"),
        daylight: start("DaylightStart"),
    };
    let key = text(KEY, "TimeZoneKeyName").unwrap_or_default();
    let known = find(&key);
    Zone {
        display: known.as_ref().map(|z| z.display.clone()).unwrap_or_else(|| key.clone()),
        standard_name: text(KEY, "StandardName").unwrap_or_default(),
        daylight_name: text(KEY, "DaylightName").unwrap_or_default(),
        key,
        tzi,
        daylight_disabled: dword(KEY, "DynamicDaylightTimeDisabled").is_some_and(|v| v != 0),
        // A zone of the database keeps each year's rule.
        dynamic: known.and_then(|z| z.dynamic),
    }
}

/// The year it is now, in UTC.
pub fn this_year() -> i64 {
    civil_from_days(super::now_secs().div_euclid(86_400)).0
}

/// Make `zone` the machine's (with this year's rule, as Windows keeps it).
pub fn save(zone: &Zone) {
    let now = super::now_secs();
    let tzi = &tzi_for_year(zone, this_year());
    let dw = |name: &str, value: i32| registry::set(KEY, name, REG_DWORD, &value.to_le_bytes());
    dw("Bias", tzi.bias);
    dw("StandardBias", tzi.standard_bias);
    dw("DaylightBias", tzi.daylight_bias);
    dw("ActiveTimeBias", bias_at(zone, now));
    dw("DynamicDaylightTimeDisabled", i32::from(zone.daylight_disabled));
    // The CMOS clock keeps UTC.
    dw("RealTimeIsUniversal", 1);
    registry::set(KEY, "StandardStart", REG_BINARY, &tzi.standard.to_bytes());
    registry::set(KEY, "DaylightStart", REG_BINARY, &tzi.daylight.to_bytes());
    registry::set(KEY, "StandardName", REG_SZ, zone.standard_name.as_bytes());
    registry::set(KEY, "DaylightName", REG_SZ, zone.daylight_name.as_bytes());
    registry::set(KEY, "TimeZoneKeyName", REG_SZ, zone.key.as_bytes());
    registry::flush();
    if current_test_drive().is_none() {
        LAST_BIAS_100NS.store(bias_at(zone, now) as i64 * 60 * 10_000_000, std::sync::atomic::Ordering::Relaxed);
    }
    forget();
}

/// The first year the registry's `Dynamic DST` keys list (the US's rule
/// of 2007 is the first change most programs ask about); earlier years
/// take that year's rule, as on Windows. The functions here know every
/// year from 1970.
pub const DYNAMIC_FLOOR: i64 = 2006;

/// The database of zones in the registry, for programs that list them
/// and read their rules (Qt reads `Dynamic DST`): written again when OTW
/// brings newer data (zones no longer known stay).
pub fn ensure_database() {
    let version = format!("{} {}", data::TZ_VERSION, data::CLDR_VERSION);
    if text(DATABASE, "OtwTzVersion").as_deref() == Some(version.as_str()) {
        return;
    }
    for zone in zones() {
        let path = format!("{DATABASE}\\{}", zone.key);
        registry::set(&path, "Display", REG_SZ, zone.display.as_bytes());
        registry::set(&path, "Std", REG_SZ, zone.standard_name.as_bytes());
        registry::set(&path, "Dlt", REG_SZ, zone.daylight_name.as_bytes());
        registry::set(&path, "TZI", REG_BINARY, &zone.tzi.to_bytes());
        if let Some((first, last, rules)) = dynamic_years(&zone, DYNAMIC_FLOOR) {
            let path = format!("{path}\\Dynamic DST");
            registry::set(&path, "FirstEntry", REG_DWORD, &(first as u32).to_le_bytes());
            registry::set(&path, "LastEntry", REG_DWORD, &(last as u32).to_le_bytes());
            for (year, tzi) in (first..=last).zip(rules) {
                registry::set(&path, &year.to_string(), REG_BINARY, &tzi.to_bytes());
            }
        }
    }
    registry::set(DATABASE, "OtwTzVersion", REG_SZ, version.as_bytes());
}

// The zone read from the registry is kept a moment: programs ask for the
// local time often.
static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
/// The machine's current `TimeZoneBias` in 100 ns units, kept lock-free
/// for bare-metal timer ticks (`KUSER_SHARED_DATA.TimeZoneBias`, #2922).
static LAST_BIAS_100NS: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

thread_local! {
    static CACHE: std::cell::RefCell<Option<(u64, i64, std::path::PathBuf, Zone)>> = const { std::cell::RefCell::new(None) };
    static BIAS_CACHE: std::cell::RefCell<Option<(u64, i64, Option<std::path::PathBuf>, Zone, i64, i32)>> =
        const { std::cell::RefCell::new(None) };
}

fn current_test_drive() -> Option<std::path::PathBuf> {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return crate::win32::crt::TEST_DRIVE.with(|d| d.borrow().clone());
    }
    None
}

fn same_test_drive(cached: &Option<std::path::PathBuf>) -> bool {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return crate::win32::crt::TEST_DRIVE.with(|d| &*d.borrow() == cached);
    }
    cached.is_none()
}

/// The machine's last observed `TimeZoneBias` in 100 ns units (lock-free,
/// allocation-free; for timer interrupt handlers).
pub fn cached_bias_100ns() -> i64 {
    LAST_BIAS_100NS.load(std::sync::atomic::Ordering::Relaxed)
}

/// The zone changed: read it again.
pub fn forget() {
    GENERATION.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

/// The machine's zone.
pub fn current() -> Zone {
    let generation = GENERATION.load(std::sync::atomic::Ordering::SeqCst);
    let now = super::now_secs();
    let drive = crate::win32::crt::drive_root();
    let cached = CACHE.with(|c| {
        c.borrow().as_ref().filter(|(g, at, d, _)| *g == generation && (now - *at).abs() < 2 && *d == drive).map(|(_, _, _, z)| z.clone())
    });
    if let Some(zone) = cached {
        return zone;
    }
    let zone = load();
    if current_test_drive().is_none() {
        LAST_BIAS_100NS.store(bias_at(&zone, now) as i64 * 60 * 10_000_000, std::sync::atomic::Ordering::Relaxed);
    }
    CACHE.with(|c| *c.borrow_mut() = Some((generation, now, drive, zone.clone())));
    zone
}

/// Minutes to add to local time for UTC in the machine's zone at `utc_secs`,
/// reading neither the environment nor the heap while cached (#2922).
pub fn current_bias_at(utc_secs: i64) -> i32 {
    let generation = GENERATION.load(std::sync::atomic::Ordering::SeqCst);
    let hit = BIAS_CACHE.with(|c| {
        let mut borrow = c.borrow_mut();
        let entry = borrow
            .as_mut()
            .filter(|(g, loaded_at, test_drive, ..)| *g == generation && (utc_secs - *loaded_at).abs() < 2 && same_test_drive(test_drive))?;
        if entry.4 != utc_secs {
            entry.5 = bias_at(&entry.3, utc_secs);
            entry.4 = utc_secs;
        }
        Some(entry.5)
    });
    if let Some(bias) = hit {
        return bias;
    }
    let test_drive = current_test_drive();
    let zone = load();
    let bias = bias_at(&zone, utc_secs);
    if test_drive.is_none() {
        LAST_BIAS_100NS.store(bias as i64 * 60 * 10_000_000, std::sync::atomic::Ordering::Relaxed);
    }
    BIAS_CACHE.with(|c| *c.borrow_mut() = Some((generation, utc_secs, test_drive, zone, utc_secs, bias)));
    bias
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn utc_of(y: i64, m: i64, d: i64, h: i64, min: i64) -> i64 {
        days_from_civil(y, m, d) * 86_400 + h * 3600 + min * 60
    }

    fn zone(key: &str) -> Zone {
        find(key).unwrap_or_else(|| panic!("{key} known"))
    }

    /// The UTC offset in minutes (local = UTC + offset) at a UTC time.
    fn offset(zone: &Zone, y: i64, m: i64, d: i64, h: i64, min: i64) -> i32 {
        -bias_at(zone, utc_of(y, m, d, h, min))
    }

    const fn rule_of(month: u16, weekday: u16, week: u16, hour: u16) -> SystemTime {
        SystemTime { year: 0, month, weekday, day: week, hour, minute: 0, second: 0, millis: 0 }
    }

    #[test]
    fn rules_find_the_nth_and_the_last_weekday() {
        // The second Sunday of March 2026 is the 8th; the first of November the 1st.
        assert_eq!(transition(2026, &rule_of(3, 0, 2, 2)), Some(utc_of(2026, 3, 8, 2, 0)));
        assert_eq!(transition(2026, &rule_of(11, 0, 1, 2)), Some(utc_of(2026, 11, 1, 2, 0)));
        // The last Sunday of March 2026 is the 29th, of October the 25th.
        assert_eq!(transition(2026, &rule_of(3, 0, 5, 2)), Some(utc_of(2026, 3, 29, 2, 0)));
        assert_eq!(transition(2026, &rule_of(10, 0, 5, 3)), Some(utc_of(2026, 10, 25, 3, 0)));
        // A 5th that does not exist is the last (March 2027 has four Fridays).
        assert_eq!(transition(2027, &rule_of(3, 5, 5, 0)), Some(utc_of(2027, 3, 26, 0, 0)));
        assert_eq!(transition(2026, &SystemTime::default()), None);
        // 23:59:59.999 is the midnight it means.
        let midnight = SystemTime { year: 0, month: 10, weekday: 4, day: 5, hour: 23, minute: 59, second: 59, millis: 999 };
        assert_eq!(transition(2026, &midnight), Some(utc_of(2026, 10, 30, 0, 0)));
    }

    #[test]
    fn the_table_unpacks_as_written() {
        // month | weekday << 4 | week << 7 | minutes << 10 | 23:59:59.999 << 21
        assert_eq!(unpack(3 | 0 << 4 | 2 << 7 | 120 << 10), rule_of(3, 0, 2, 2));
        let end = unpack(12 | 3 << 4 | 5 << 7 | 1 << 21);
        assert_eq!((end.month, end.weekday, end.day, end.hour, end.minute, end.second, end.millis), (12, 3, 5, 23, 59, 59, 999));
        assert_eq!(unpack(0), SystemTime::default());
        // Every rule's dates are dates, and each zone's years ascend.
        for &(_, _, standard, daylight) in data::RULES {
            for date in [unpack(standard), unpack(daylight)] {
                assert!(date.month <= 12 && date.weekday < 7 && date.day <= 5 && date.hour < 24, "{date:?}");
            }
        }
        let places = data::PLACES.iter().map(|p| (p.0, p.5));
        for (key, years) in data::ZONES.iter().map(|z| (z.0, z.4)).chain(places) {
            assert!(years.windows(2).all(|w| w[0].0 < w[1].0), "{key}");
            assert_eq!(years[0].0, data::FIRST_YEAR, "{key}");
            assert!(years.iter().all(|&(y, r)| y <= data::LAST_YEAR && (r as usize) < data::RULES.len()), "{key}");
        }
    }

    #[test]
    fn europe_changes_at_one_utc() {
        let paris = zone("Romance Standard Time");
        assert!(!is_daylight(&paris, utc_of(2026, 3, 29, 0, 59)));
        assert!(is_daylight(&paris, utc_of(2026, 3, 29, 1, 0)));
        assert!(is_daylight(&paris, utc_of(2026, 10, 25, 0, 59)));
        assert!(!is_daylight(&paris, utc_of(2026, 10, 25, 1, 0)));
        assert_eq!(bias_at(&paris, utc_of(2026, 7, 1, 12, 0)), -120);
        assert_eq!(bias_at(&paris, utc_of(2026, 12, 1, 12, 0)), -60);
        let london = zone("GMT Standard Time");
        assert!(is_daylight(&london, utc_of(2026, 3, 29, 1, 0)));
        assert!(!is_daylight(&london, utc_of(2026, 10, 25, 1, 0)));
        let athens = zone("GTB Standard Time");
        assert!(is_daylight(&athens, utc_of(2026, 3, 29, 1, 0)) && !is_daylight(&athens, utc_of(2026, 3, 29, 0, 59)));
        // Before 1996 the EU's summer time ended on the last Sunday of September.
        assert_eq!(offset(&paris, 1995, 9, 24, 0, 59), 120);
        assert_eq!(offset(&paris, 1995, 9, 24, 1, 0), 60);
        assert_eq!(offset(&paris, 1996, 9, 29, 1, 0), 120, "October from 1996");
    }

    #[test]
    fn the_us_changes_at_two_local_and_changed_its_dates_in_2007() {
        let pacific = zone("Pacific Standard Time");
        // 2026-03-08 02:00 PST is 10:00 UTC.
        assert!(!is_daylight(&pacific, utc_of(2026, 3, 8, 9, 59)));
        assert!(is_daylight(&pacific, utc_of(2026, 3, 8, 10, 0)));
        // 2026-11-01 02:00 PDT is 09:00 UTC.
        assert!(is_daylight(&pacific, utc_of(2026, 11, 1, 8, 59)));
        assert!(!is_daylight(&pacific, utc_of(2026, 11, 1, 9, 0)));
        assert_eq!(zone_id(&pacific, utc_of(2026, 7, 1, 0, 0)), 2);
        assert_eq!(zone_id(&pacific, utc_of(2026, 1, 1, 0, 0)), 1);
        assert_eq!(zone_id(&zone("US Mountain Standard Time"), 0), 0);
        // 2006: the first Sunday of April (2 April) to the last of October
        // (29 October), as Windows' Dynamic DST entry for 2006 has it.
        assert_eq!(tzi_for_year(&pacific, 2006).daylight, rule_of(4, 0, 1, 2));
        assert_eq!(tzi_for_year(&pacific, 2006).standard, rule_of(10, 0, 5, 2));
        assert_eq!(tzi_for_year(&pacific, 2007).daylight, rule_of(3, 0, 2, 2));
        assert_eq!(tzi_for_year(&pacific, 2007).standard, rule_of(11, 0, 1, 2));
        assert_eq!(offset(&pacific, 2006, 3, 12, 12, 0), -480, "no daylight time in March 2006");
        assert_eq!(offset(&pacific, 2007, 3, 12, 12, 0), -420, "but in March 2007");
        assert_eq!(offset(&pacific, 2006, 4, 2, 9, 59), -480);
        assert_eq!(offset(&pacific, 2006, 4, 2, 10, 0), -420);
        assert_eq!(offset(&pacific, 2006, 10, 29, 8, 59), -420);
        assert_eq!(offset(&pacific, 2006, 10, 29, 9, 0), -480);
        assert_eq!(offset(&pacific, 2006, 11, 2, 12, 0), -480);
        assert_eq!(offset(&pacific, 2007, 11, 2, 12, 0), -420, "until 4 November in 2007");
        // Indiana kept standard time all year until 2006.
        let indiana = zone("US Eastern Standard Time");
        assert_eq!(offset(&indiana, 2005, 7, 1, 12, 0), -300);
        assert_eq!(offset(&indiana, 2006, 7, 1, 12, 0), -240);
        assert_eq!(zone_id(&indiana, utc_of(2005, 7, 1, 12, 0)), 0, "no daylight saving that year");
    }

    #[test]
    fn mexico_stopped_daylight_saving_after_2022() {
        let mexico = zone("Central Standard Time (Mexico)");
        assert_eq!(iana_name(&mexico), Some("America/Mexico_City"));
        // 2022: 3 April 02:00 CST (08:00 UTC) to 30 October 02:00 CDT (07:00 UTC).
        assert_eq!(offset(&mexico, 2022, 4, 3, 7, 59), -360);
        assert_eq!(offset(&mexico, 2022, 4, 3, 8, 0), -300);
        assert_eq!(offset(&mexico, 2022, 10, 30, 6, 59), -300);
        assert_eq!(offset(&mexico, 2022, 10, 30, 7, 0), -360);
        assert_eq!(tzi_for_year(&mexico, 2022).daylight, rule_of(4, 0, 1, 2));
        assert_eq!(tzi_for_year(&mexico, 2022).standard, rule_of(10, 0, 5, 2));
        // 2023 on: standard time all year.
        assert_eq!(offset(&mexico, 2023, 7, 1, 12, 0), -360);
        assert!(!tzi_for_year(&mexico, 2023).has_daylight() && !mexico.observes_daylight());
        assert_eq!(zone_id(&mexico, utc_of(2022, 7, 1, 12, 0)), 2);
        assert_eq!(zone_id(&mexico, utc_of(2023, 7, 1, 12, 0)), 0);
    }

    #[test]
    fn egypt_brought_summer_time_back_in_2023() {
        let cairo = zone("Egypt Standard Time");
        assert_eq!(offset(&cairo, 2022, 7, 1, 12, 0), 120, "none in 2015-2022");
        assert_eq!(offset(&cairo, 2023, 7, 1, 12, 0), 180);
        // 2023: the last Friday of April (28th) 00:00 EET to the end of the
        // last Thursday of October (26th) 24:00 EEST.
        assert_eq!(offset(&cairo, 2023, 4, 27, 21, 59), 120);
        assert_eq!(offset(&cairo, 2023, 4, 27, 22, 0), 180);
        assert_eq!(offset(&cairo, 2023, 10, 26, 20, 59), 180);
        assert_eq!(offset(&cairo, 2023, 10, 26, 21, 0), 120);
        // 2024: 26 April to 31 October 24:00, a month later than its rule
        // in 2023 written as a weekday of a month.
        assert_eq!(offset(&cairo, 2024, 10, 31, 20, 59), 180);
        assert_eq!(offset(&cairo, 2024, 10, 31, 21, 0), 120);
        assert_ne!(tzi_for_year(&cairo, 2023), tzi_for_year(&cairo, 2024));
    }

    #[test]
    fn morocco_turns_back_for_ramadan_and_keeps_utc_from_autumn_2026() {
        let casablanca = zone("Morocco Standard Time");
        // UTC+1 with an hour back for Ramadan: 23 February to 6 April 2025.
        assert_eq!(offset(&casablanca, 2025, 1, 15, 12, 0), 60);
        assert_eq!(offset(&casablanca, 2025, 2, 23, 1, 59), 60);
        assert_eq!(offset(&casablanca, 2025, 2, 23, 2, 0), 0);
        assert_eq!(offset(&casablanca, 2025, 4, 6, 1, 59), 0);
        assert_eq!(offset(&casablanca, 2025, 4, 6, 2, 0), 60);
        // The Ramadan period is Windows' "daylight" time: its bias is +60.
        let rule = tzi_for_year(&casablanca, 2025);
        assert_eq!((rule.bias, rule.daylight_bias), (-60, 60));
        // tzdata 2026f: UTC+0 from 20 September 2026.
        assert_eq!(offset(&casablanca, 2026, 9, 20, 0, 59), 60);
        assert_eq!(offset(&casablanca, 2026, 9, 20, 1, 0), 0);
        assert_eq!(offset(&casablanca, 2026, 12, 17, 12, 0), 0);
        assert_eq!(offset(&casablanca, 2027, 7, 1, 12, 0), 0);
        assert_eq!(casablanca.display, "(UTC+00:00) Casablanca, El Aaiun");
    }

    #[test]
    fn a_changed_standard_offset_is_a_daylight_period_to_or_from_the_years_end() {
        // Qyzylorda moved from UTC+6 to UTC+5 on 21 December 2018 at 00:00.
        let qyzylorda = zone("Qyzylorda Standard Time");
        assert_eq!(offset(&qyzylorda, 2018, 7, 1, 12, 0), 360);
        assert_eq!(offset(&qyzylorda, 2018, 12, 20, 17, 59), 360);
        assert_eq!(offset(&qyzylorda, 2018, 12, 20, 18, 0), 300);
        assert_eq!(offset(&qyzylorda, 2019, 1, 1, 0, 0), 300);
        let rule = tzi_for_year(&qyzylorda, 2018);
        assert_eq!((rule.bias, rule.daylight_bias, rule.daylight.month, rule.daylight.day), (-300, -60, 1, 1), "UTC+6 from 1 January");
        // Moscow: UTC+4 all year from March 2011, UTC+3 from 26 October 2014.
        let moscow = zone("Russian Standard Time");
        assert_eq!(offset(&moscow, 2010, 1, 15, 12, 0), 180);
        assert_eq!(offset(&moscow, 2010, 7, 15, 12, 0), 240);
        assert_eq!(offset(&moscow, 2012, 1, 15, 12, 0), 240);
        assert_eq!(offset(&moscow, 2014, 10, 25, 21, 59), 240);
        assert_eq!(offset(&moscow, 2014, 10, 25, 22, 0), 180);
        assert_eq!(offset(&moscow, 2015, 7, 1, 12, 0), 180);
        // Volgograd: UTC+4 from October 2018, back to UTC+3 on 27 December
        // 2020 (02:00 UTC+4): a daylight period to the year's end.
        let volgograd = zone("Volgograd Standard Time");
        assert_eq!(offset(&volgograd, 2019, 6, 1, 12, 0), 240);
        assert_eq!(offset(&volgograd, 2020, 12, 26, 21, 59), 240);
        assert_eq!(offset(&volgograd, 2020, 12, 26, 22, 0), 180);
        assert_eq!(offset(&volgograd, 2020, 12, 31, 23, 0), 180);
        assert_eq!(offset(&volgograd, 2021, 6, 1, 12, 0), 180);
    }

    #[test]
    fn the_southern_hemisphere_has_summer_at_new_year() {
        let sydney = zone("AUS Eastern Standard Time");
        assert!(is_daylight(&sydney, utc_of(2026, 1, 15, 0, 0)));
        assert!(!is_daylight(&sydney, utc_of(2026, 7, 15, 0, 0)));
        assert!(is_daylight(&sydney, utc_of(2026, 12, 31, 23, 0)));
        // Starts 2026-10-04 02:00 AEST (16:00 UTC the day before), ends
        // 2026-04-05 03:00 AEDT (16:00 UTC the day before).
        assert!(!is_daylight(&sydney, utc_of(2026, 10, 3, 15, 59)));
        assert!(is_daylight(&sydney, utc_of(2026, 10, 3, 16, 0)));
        assert!(is_daylight(&sydney, utc_of(2026, 4, 4, 15, 59)));
        assert!(!is_daylight(&sydney, utc_of(2026, 4, 4, 16, 0)));
        assert_eq!(bias_at(&sydney, utc_of(2026, 1, 15, 0, 0)), -660);
        // Before 2008 it ended on the last Sunday of March (30 March 2007, 03:00 AEDT).
        assert_eq!(offset(&sydney, 2007, 3, 24, 15, 59), 660);
        assert_eq!(offset(&sydney, 2007, 3, 24, 16, 0), 600);
        assert_eq!(offset(&sydney, 2008, 3, 29, 16, 0), 660, "the first Sunday of April in 2008");
        // Brazil: summer time 4 November 2018 to 17 February 2019, then none.
        let brasilia = zone("E. South America Standard Time");
        assert_eq!(offset(&brasilia, 2018, 11, 4, 2, 59), -180);
        assert_eq!(offset(&brasilia, 2018, 11, 4, 3, 0), -120);
        assert_eq!(offset(&brasilia, 2019, 1, 1, 0, 0), -120);
        assert_eq!(offset(&brasilia, 2019, 2, 17, 1, 59), -120);
        assert_eq!(offset(&brasilia, 2019, 2, 17, 2, 0), -180);
        assert_eq!(offset(&brasilia, 2019, 12, 1, 12, 0), -180);
        assert_eq!(offset(&brasilia, 2026, 1, 1, 12, 0), -180);
        // Chile: from the first Sunday of September.
        let santiago = zone("Pacific SA Standard Time");
        assert_eq!(offset(&santiago, 2026, 1, 15, 12, 0), -180);
        assert_eq!(offset(&santiago, 2026, 7, 15, 12, 0), -240);
    }

    #[test]
    fn places_whose_history_is_not_their_keys_convert_past_dates_by_their_own() {
        // Almaty: under Tashkent's key (UTC+5 since 1991), but UTC+6 until
        // 1 March 2024 (midnight local, 18:00 UTC the day before), UTC+7
        // with summer time in the 1990s.
        let almaty = zone("Asia/Almaty");
        let tashkent = zone("West Asia Standard Time");
        assert_eq!((almaty.key.as_str(), almaty.display.as_str()), ("Asia/Almaty", "(UTC+05:00) Almaty"));
        assert_eq!(windows_key(&almaty), "West Asia Standard Time");
        assert_eq!((almaty.standard_name.as_str(), iana_name(&almaty), country(&almaty)), ("West Asia Standard Time", Some("Asia/Almaty"), Some("KZ")));
        assert_eq!(offset(&almaty, 2023, 7, 1, 0, 0), 360);
        assert_eq!(offset(&tashkent, 2023, 7, 1, 0, 0), 300, "the key's main city");
        assert_eq!(offset(&almaty, 2024, 2, 29, 17, 59), 360);
        assert_eq!(offset(&almaty, 2024, 2, 29, 18, 0), 300);
        assert_eq!(offset(&almaty, 2024, 7, 1, 0, 0), 300);
        assert_eq!(offset(&almaty, 1995, 7, 1, 0, 0), 420);
        assert_eq!(offset(&tashkent, 1995, 7, 1, 0, 0), 300);
        // Local times on 29 February 2024 come back, and midnight of 1 March
        // is the first hour of UTC+5.
        let local = (days_from_civil(2024, 2, 29) * 86_400 + 23 * 3600) * 1_000_000;
        assert_eq!(to_utc_us(&almaty, local), utc_of(2024, 2, 29, 17, 0) * 1_000_000);
        assert_eq!(to_utc_us(&almaty, local + 3_600_000_000), utc_of(2024, 2, 29, 19, 0) * 1_000_000);
        let kostanay = zone("asia/qostanay");
        assert_eq!((offset(&kostanay, 2023, 7, 1, 0, 0), offset(&kostanay, 2024, 7, 1, 0, 0)), (360, 300));
        // Hong Kong kept summer time in 1979, China in 1986.
        let (hong_kong, china) = (zone("Asia/Hong_Kong"), zone("China Standard Time"));
        assert_eq!((offset(&hong_kong, 1979, 7, 1, 0, 0), offset(&china, 1979, 7, 1, 0, 0)), (540, 480));
        assert_eq!((offset(&hong_kong, 1986, 7, 1, 0, 0), offset(&china, 1986, 7, 1, 0, 0)), (480, 540));
        // Lisbon was on Central European time in 1993, London on GMT.
        assert_eq!((offset(&zone("Europe/Lisbon"), 1993, 1, 15, 0, 0), offset(&zone("GMT Standard Time"), 1993, 1, 15, 0, 0)), (60, 0));
        // A key's main city is its key; a place with the key's history from
        // 1970 has no zone of its own (Jersey: London's), one without
        // has (Amsterdam began summer time in 1977, Berlin in 1980).
        assert_eq!(find("Asia/Tashkent").unwrap().key, "West Asia Standard Time");
        assert_eq!(windows_key(&tashkent), "West Asia Standard Time");
        assert_eq!(country(&tashkent), Some("UZ"));
        assert_eq!(country(&utc()), None);
        assert!(find("Europe/Jersey").is_none() && find("Europe/Amsterdam").is_some());
        // The places are OTW's own: Windows' list and the registry's
        // database have the keys alone.
        assert!(zones().iter().all(|z| !z.key.contains('/')));
        let all = places();
        assert!(all.len() > 100, "{}", all.len());
        for (i, place) in all.iter().enumerate() {
            assert!(place.key.contains('/') && place.display.starts_with("(UTC") && place.display.is_ascii(), "{}", place.key);
            assert!(find(windows_key(place)).is_some(), "{}", place.key);
            assert!(all[i + 1..].iter().all(|z| z.key != place.key), "{} twice", place.key);
            assert_eq!(find(&place.key).as_ref(), Some(place));
        }
    }

    #[test]
    fn half_and_quarter_hour_zones() {
        assert_eq!(offset(&zone("India Standard Time"), 2026, 1, 1, 0, 0), 330);
        assert_eq!(offset(&zone("Nepal Standard Time"), 2026, 1, 1, 0, 0), 345);
        assert_eq!(offset(&zone("Iran Standard Time"), 2021, 7, 1, 0, 0), 270, "summer time until 2022");
        assert_eq!(offset(&zone("Iran Standard Time"), 2023, 7, 1, 0, 0), 210);
        let newfoundland = zone("Newfoundland Standard Time");
        assert_eq!(offset(&newfoundland, 2026, 1, 1, 0, 0), -210);
        assert_eq!(offset(&newfoundland, 2026, 7, 1, 0, 0), -150);
        // Lord Howe Island moves its clocks by half an hour.
        let lord_howe = zone("Lord Howe Standard Time");
        assert_eq!(offset(&lord_howe, 2026, 1, 15, 0, 0), 660);
        assert_eq!(offset(&lord_howe, 2026, 7, 15, 0, 0), 630);
        assert_eq!(lord_howe.tzi.daylight_bias, -30);
        // The Chatham Islands: UTC+12:45, +13:45 in summer.
        let chatham = zone("Chatham Islands Standard Time");
        assert_eq!(offset(&chatham, 2026, 1, 15, 0, 0), 825);
        assert_eq!(offset(&chatham, 2026, 7, 15, 0, 0), 765);
        assert_eq!(chatham.display, "(UTC+12:45) Chatham Islands");
    }

    #[test]
    fn local_time_converts_both_ways_round_the_changes() {
        let berlin = zone("W. Europe Standard Time");
        let us = |s: i64| s * 1_000_000;
        // Summer: UTC+2.
        let noon = us(utc_of(2026, 7, 1, 10, 0));
        assert_eq!(to_local_us(&berlin, noon), us(utc_of(2026, 7, 1, 12, 0)));
        assert_eq!(to_utc_us(&berlin, us(utc_of(2026, 7, 1, 12, 0))), noon);
        // Winter: UTC+1.
        assert_eq!(to_utc_us(&berlin, us(utc_of(2026, 12, 1, 12, 0))), us(utc_of(2026, 12, 1, 11, 0)));
        // 02:30 on the spring morning never happens: taken as standard time.
        assert_eq!(to_utc_us(&berlin, us(utc_of(2026, 3, 29, 2, 30))), us(utc_of(2026, 3, 29, 1, 30)));
        // 02:30 on the autumn morning happens twice: the first (summer) one.
        assert_eq!(to_utc_us(&berlin, us(utc_of(2026, 10, 25, 2, 30))), us(utc_of(2026, 10, 25, 0, 30)));
        // Turned off, the zone keeps standard time all year.
        let mut fixed = berlin.clone();
        fixed.daylight_disabled = true;
        assert_eq!(to_local_us(&fixed, noon), us(utc_of(2026, 7, 1, 11, 0)));
        // A past year's rule: 1 April 2006 is standard time in Los Angeles,
        // 1 April 2007 daylight time.
        let pacific = zone("Pacific Standard Time");
        assert_eq!(to_utc_us(&pacific, us(utc_of(2006, 4, 1, 12, 0))), us(utc_of(2006, 4, 1, 20, 0)));
        assert_eq!(to_utc_us(&pacific, us(utc_of(2007, 4, 1, 12, 0))), us(utc_of(2007, 4, 1, 19, 0)));
        // Qyzylorda's last UTC+6 day and its first at UTC+5.
        let qyzylorda = zone("Qyzylorda Standard Time");
        assert_eq!(to_utc_us(&qyzylorda, us(utc_of(2018, 12, 20, 12, 0))), us(utc_of(2018, 12, 20, 6, 0)));
        assert_eq!(to_utc_us(&qyzylorda, us(utc_of(2018, 12, 21, 12, 0))), us(utc_of(2018, 12, 21, 7, 0)));
        // Sydney at new year, in summer time.
        let sydney = zone("AUS Eastern Standard Time");
        assert_eq!(to_utc_us(&sydney, us(utc_of(2027, 1, 1, 0, 30))), us(utc_of(2026, 12, 31, 13, 30)));
    }

    #[test]
    fn every_local_time_comes_back_from_utc_in_every_zone() {
        // Each zone, from 1971 to 2036, every 13 hours and round each of its
        // daylight changes: the local time of the UTC that a local time
        // gives is that local time (a time that happens twice may go to
        // either; one that never happens is not a local time of any UTC).
        // The places with a history of their own too. (Six million
        // conversions: the zones go to several threads, #937.)
        let all: Vec<Zone> = zones().into_iter().chain(places()).collect();
        let threads = ::std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 8);
        ::std::thread::scope(|scope| {
            for part in all.chunks(all.len().div_ceil(threads)) {
                scope.spawn(move || {
                    for zone in part {
                        let mut times: Vec<i64> = (utc_of(1971, 1, 1, 0, 0)..utc_of(2036, 12, 31, 0, 0)).step_by(13 * 3600).collect();
                        for year in 1971..=2036 {
                            if let Some((start, end)) = daylight_period(zone, year) {
                                for at in [start, end] {
                                    times.extend([at - 3601, at - 1, at, at + 1, at + 1799, at + 3600]);
                                }
                            }
                        }
                        for utc in times {
                            let local = to_local_us(zone, utc * 1_000_000);
                            let back = to_utc_us(zone, local);
                            assert_eq!(to_local_us(zone, back), local, "{} at {utc}", zone.key);
                        }
                    }
                });
            }
        });
    }

    #[test]
    fn the_table_is_whole() {
        let all = zones();
        assert!(all.len() >= 140, "{}", all.len());
        for (i, zone) in all.iter().enumerate() {
            assert!(zone.display.starts_with("(UTC"), "{}", zone.key);
            assert!(zone.display.is_ascii(), "{}", zone.display);
            assert_eq!(zone.tzi.has_daylight(), zone.tzi.standard.month != 0, "{}", zone.key);
            assert!(all[i + 1..].iter().all(|z| z.key != zone.key), "{} twice", zone.key);
            assert_eq!(Tzi::from_bytes(&zone.tzi.to_bytes()), Some(zone.tzi));
        }
        // West to east.
        assert!(all.windows(2).all(|w| w[0].tzi.bias >= w[1].tzi.bias));
        assert_eq!(utc().tzi, Tzi::default());
        assert_eq!(utc().standard_name, "Coordinated Universal Time");
        assert_eq!(find("pacific standard time").unwrap().daylight_name, "Pacific Daylight Time");
        // The zones the issue named as missing.
        for key in ["Morocco Standard Time", "Jordan Standard Time", "Syria Standard Time", "Middle East Standard Time", "Paraguay Standard Time",
            "Cuba Standard Time", "Chatham Islands Standard Time", "Lord Howe Standard Time", "Samoa Standard Time", "Greenland Standard Time",
            "Russia Time Zone 11", "Yakutsk Standard Time", "Vladivostok Standard Time", "Magadan Standard Time"]
        {
            assert!(find(key).is_some(), "{key}");
        }
        assert!(zone("China Standard Time").display.contains("Hong Kong"));
        assert_eq!(zone("Eastern Standard Time").display, "(UTC-05:00) New York, Nassau, Toronto");
    }

    #[test]
    fn the_registry_lists_the_years_with_rules_of_their_own() {
        let (first, last, rules) = dynamic_years(&zone("Pacific Standard Time"), DYNAMIC_FLOOR).unwrap();
        assert_eq!((first, last), (2006, 2007));
        assert_eq!(rules[0].daylight, rule_of(4, 0, 1, 2));
        assert_eq!(rules[1], zone("Pacific Standard Time").tzi);
        assert!(dynamic_years(&zone("Tokyo Standard Time"), DYNAMIC_FLOOR).is_none(), "no change since 2006");
        assert!(dynamic_years(&zone("Tokyo Standard Time"), 1900).is_none(), "none since 1970");
        let (_, last, rules) = dynamic_years(&zone("Central Standard Time (Mexico)"), DYNAMIC_FLOOR).unwrap();
        assert_eq!((last, rules.len()), (2023, 18));
        // A zone a program described has its one rule.
        let mut given = zone("Pacific Standard Time");
        given.dynamic = None;
        assert!(dynamic_years(&given, DYNAMIC_FLOOR).is_none());
        assert_eq!(tzi_for_year(&given, 2006), given.tzi);
        assert_eq!(given.in_year(2006).tzi, given.tzi);
        assert_eq!(zone("Pacific Standard Time").in_year(2006).tzi.daylight, rule_of(4, 0, 1, 2));
    }

    #[test]
    fn the_zone_is_kept_in_the_registry_as_windows_keeps_it() {
        let root = crate::win32::crt::TestDir::drive("tz").kept();
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        assert_eq!(current().key, "UTC", "UTC until one is chosen");
        let tokyo = zone("Tokyo Standard Time");
        save(&tokyo);
        assert_eq!(current(), tokyo);
        assert_eq!(dword(KEY, "Bias"), Some(-540i32 as u32));
        assert_eq!(text(KEY, "TimeZoneKeyName").as_deref(), Some("Tokyo Standard Time"));
        let mut pacific = zone("Pacific Standard Time");
        pacific.daylight_disabled = true;
        save(&pacific);
        let back = load();
        assert_eq!(back, pacific);
        assert_eq!(registry::query(KEY, "DaylightStart").unwrap().1, rule_of(3, 0, 2, 2).to_bytes().to_vec());
        ensure_database();
        assert_eq!(text(&format!("{DATABASE}\\Tokyo Standard Time"), "Display").as_deref(), Some("(UTC+09:00) Tokyo, Dili, Jayapura, Palau"));
        let tzi = registry::query(&format!("{DATABASE}\\Pacific Standard Time"), "TZI").unwrap().1;
        assert_eq!(Tzi::from_bytes(&tzi).unwrap().bias, 480);
        // Dynamic DST: FirstEntry, LastEntry and each year's TZI.
        let dynamic = format!("{DATABASE}\\Pacific Standard Time\\Dynamic DST");
        assert_eq!((dword(&dynamic, "FirstEntry"), dword(&dynamic, "LastEntry")), (Some(2006), Some(2007)));
        let y2006 = Tzi::from_bytes(&registry::query(&dynamic, "2006").unwrap().1).unwrap();
        assert_eq!((y2006.bias, y2006.daylight_bias, y2006.daylight, y2006.standard), (480, -60, rule_of(4, 0, 1, 2), rule_of(10, 0, 5, 2)));
        assert!(!registry::key_exists(&format!("{DATABASE}\\Tokyo Standard Time\\Dynamic DST")));
        assert!(registry::key_exists(&format!("{DATABASE}\\Morocco Standard Time\\Dynamic DST")));
        // Written once for this data.
        registry::set(&format!("{DATABASE}\\UTC"), "Display", REG_SZ, b"changed");
        ensure_database();
        assert_eq!(text(&format!("{DATABASE}\\UTC"), "Display").as_deref(), Some("changed"));
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
