//! Time zones as Windows describes them: a bias from UTC and, for zones
//! with daylight saving time, the yearly rules of when it starts and ends
//! (`TIME_ZONE_INFORMATION`, the `TZI` value of the registry's time zone
//! database).
//!
//! The machine's zone is kept where Windows keeps it,
//! `HKLM\SYSTEM\CurrentControlSet\Control\TimeZoneInformation`, and the
//! zones it can be set to under `HKLM\SOFTWARE\Microsoft\Windows NT\
//! CurrentVersion\Time Zones` (which programs such as Qt enumerate).
//!
//! A rule is a SYSTEMTIME with year 0: the `day`th (1-4, 5 the last)
//! `weekday` of `month`, at a local time of day: daylight time starts at
//! that time of standard time, and ends at that time of daylight time.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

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
    /// "(UTC-08:00) Pacific Time (US & Canada)".
    pub display: String,
    pub standard_name: String,
    pub daylight_name: String,
    pub tzi: Tzi,
    /// "Adjust for daylight saving time automatically" is off.
    pub daylight_disabled: bool,
}

impl Zone {
    /// Whether this zone, as set, moves its clocks for daylight saving.
    pub fn observes_daylight(&self) -> bool {
        self.tzi.has_daylight() && !self.daylight_disabled
    }
}

/// A rule: the `week`th (5 the last) `weekday` of `month` at `hour`:`minute`.
const fn rule(month: u16, weekday: u16, week: u16, hour: u16, minute: u16, second: u16, millis: u16) -> SystemTime {
    SystemTime { year: 0, month, weekday, day: week, hour, minute, second, millis }
}

const NONE: SystemTime = rule(0, 0, 0, 0, 0, 0, 0);
const US: (SystemTime, SystemTime) = (rule(3, 0, 2, 2, 0, 0, 0), rule(11, 0, 1, 2, 0, 0, 0));
const EU_CET: (SystemTime, SystemTime) = (rule(3, 0, 5, 2, 0, 0, 0), rule(10, 0, 5, 3, 0, 0, 0));
const EU_GMT: (SystemTime, SystemTime) = (rule(3, 0, 5, 1, 0, 0, 0), rule(10, 0, 5, 2, 0, 0, 0));
const EU_EET: (SystemTime, SystemTime) = (rule(3, 0, 5, 3, 0, 0, 0), rule(10, 0, 5, 4, 0, 0, 0));
const EU_AZORES: (SystemTime, SystemTime) = (rule(3, 0, 5, 0, 0, 0, 0), rule(10, 0, 5, 1, 0, 0, 0));
const AUSTRALIA: (SystemTime, SystemTime) = (rule(10, 0, 1, 2, 0, 0, 0), rule(4, 0, 1, 3, 0, 0, 0));
const NEW_ZEALAND: (SystemTime, SystemTime) = (rule(9, 0, 5, 2, 0, 0, 0), rule(4, 0, 1, 3, 0, 0, 0));
const ISRAEL: (SystemTime, SystemTime) = (rule(3, 5, 5, 2, 0, 0, 0), rule(10, 0, 5, 2, 0, 0, 0));
const EGYPT: (SystemTime, SystemTime) = (rule(4, 5, 5, 0, 0, 0, 0), rule(10, 4, 5, 23, 59, 59, 999));
const CHILE: (SystemTime, SystemTime) = (rule(9, 6, 1, 23, 59, 59, 999), rule(4, 6, 1, 23, 59, 59, 999));
const NO_DST: (SystemTime, SystemTime) = (NONE, NONE);

/// (key, display, standard name, bias in minutes, (daylight start, end)).
type Entry = (&'static str, &'static str, &'static str, i32, (SystemTime, SystemTime));

/// The zones OTW knows, west to east, as Windows names them.
pub const ZONES: &[Entry] = &[
    ("Dateline Standard Time", "(UTC-12:00) International Date Line West", "Dateline Standard Time", 720, NO_DST),
    ("UTC-11", "(UTC-11:00) Coordinated Universal Time-11", "UTC-11", 660, NO_DST),
    ("Hawaiian Standard Time", "(UTC-10:00) Hawaii", "Hawaiian Standard Time", 600, NO_DST),
    ("Alaskan Standard Time", "(UTC-09:00) Alaska", "Alaskan Standard Time", 540, US),
    ("Pacific Standard Time", "(UTC-08:00) Pacific Time (US & Canada)", "Pacific Standard Time", 480, US),
    ("US Mountain Standard Time", "(UTC-07:00) Arizona", "US Mountain Standard Time", 420, NO_DST),
    ("Mountain Standard Time", "(UTC-07:00) Mountain Time (US & Canada)", "Mountain Standard Time", 420, US),
    ("Central America Standard Time", "(UTC-06:00) Central America", "Central America Standard Time", 360, NO_DST),
    ("Central Standard Time", "(UTC-06:00) Central Time (US & Canada)", "Central Standard Time", 360, US),
    ("Central Standard Time (Mexico)", "(UTC-06:00) Guadalajara, Mexico City, Monterrey", "Central Standard Time (Mexico)", 360, NO_DST),
    ("Canada Central Standard Time", "(UTC-06:00) Saskatchewan", "Canada Central Standard Time", 360, NO_DST),
    ("SA Pacific Standard Time", "(UTC-05:00) Bogota, Lima, Quito, Rio Branco", "SA Pacific Standard Time", 300, NO_DST),
    ("Eastern Standard Time", "(UTC-05:00) Eastern Time (US & Canada)", "Eastern Standard Time", 300, US),
    ("Atlantic Standard Time", "(UTC-04:00) Atlantic Time (Canada)", "Atlantic Standard Time", 240, US),
    ("Venezuela Standard Time", "(UTC-04:00) Caracas", "Venezuela Standard Time", 240, NO_DST),
    ("Pacific SA Standard Time", "(UTC-04:00) Santiago", "Pacific SA Standard Time", 240, CHILE),
    ("Newfoundland Standard Time", "(UTC-03:30) Newfoundland", "Newfoundland Standard Time", 210, US),
    ("E. South America Standard Time", "(UTC-03:00) Brasilia", "E. South America Standard Time", 180, NO_DST),
    ("Argentina Standard Time", "(UTC-03:00) City of Buenos Aires", "Argentina Standard Time", 180, NO_DST),
    ("UTC-02", "(UTC-02:00) Coordinated Universal Time-02", "UTC-02", 120, NO_DST),
    ("Azores Standard Time", "(UTC-01:00) Azores", "Azores Standard Time", 60, EU_AZORES),
    ("Cape Verde Standard Time", "(UTC-01:00) Cabo Verde Is.", "Cape Verde Standard Time", 60, NO_DST),
    ("UTC", "(UTC) Coordinated Universal Time", "Coordinated Universal Time", 0, NO_DST),
    ("GMT Standard Time", "(UTC+00:00) Dublin, Edinburgh, Lisbon, London", "GMT Standard Time", 0, EU_GMT),
    ("Greenwich Standard Time", "(UTC+00:00) Monrovia, Reykjavik", "Greenwich Standard Time", 0, NO_DST),
    ("W. Europe Standard Time", "(UTC+01:00) Amsterdam, Berlin, Bern, Rome, Stockholm, Vienna", "W. Europe Standard Time", -60, EU_CET),
    ("Central Europe Standard Time", "(UTC+01:00) Belgrade, Bratislava, Budapest, Ljubljana, Prague", "Central Europe Standard Time", -60, EU_CET),
    ("Romance Standard Time", "(UTC+01:00) Brussels, Copenhagen, Madrid, Paris", "Romance Standard Time", -60, EU_CET),
    ("Central European Standard Time", "(UTC+01:00) Sarajevo, Skopje, Warsaw, Zagreb", "Central European Standard Time", -60, EU_CET),
    ("W. Central Africa Standard Time", "(UTC+01:00) West Central Africa", "W. Central Africa Standard Time", -60, NO_DST),
    ("GTB Standard Time", "(UTC+02:00) Athens, Bucharest", "GTB Standard Time", -120, EU_EET),
    ("Egypt Standard Time", "(UTC+02:00) Cairo", "Egypt Standard Time", -120, EGYPT),
    ("South Africa Standard Time", "(UTC+02:00) Harare, Pretoria", "South Africa Standard Time", -120, NO_DST),
    ("FLE Standard Time", "(UTC+02:00) Helsinki, Kyiv, Riga, Sofia, Tallinn, Vilnius", "FLE Standard Time", -120, EU_EET),
    ("Israel Standard Time", "(UTC+02:00) Jerusalem", "Jerusalem Standard Time", -120, ISRAEL),
    ("Turkey Standard Time", "(UTC+03:00) Istanbul", "Turkey Standard Time", -180, NO_DST),
    ("Arab Standard Time", "(UTC+03:00) Kuwait, Riyadh", "Arab Standard Time", -180, NO_DST),
    ("Russian Standard Time", "(UTC+03:00) Moscow, St. Petersburg", "Russia TZ 2 Standard Time", -180, NO_DST),
    ("E. Africa Standard Time", "(UTC+03:00) Nairobi", "E. Africa Standard Time", -180, NO_DST),
    ("Iran Standard Time", "(UTC+03:30) Tehran", "Iran Standard Time", -210, NO_DST),
    ("Arabian Standard Time", "(UTC+04:00) Abu Dhabi, Muscat", "Arabian Standard Time", -240, NO_DST),
    ("Afghanistan Standard Time", "(UTC+04:30) Kabul", "Afghanistan Standard Time", -270, NO_DST),
    ("Ekaterinburg Standard Time", "(UTC+05:00) Ekaterinburg", "Russia TZ 4 Standard Time", -300, NO_DST),
    ("Pakistan Standard Time", "(UTC+05:00) Islamabad, Karachi", "Pakistan Standard Time", -300, NO_DST),
    ("India Standard Time", "(UTC+05:30) Chennai, Kolkata, Mumbai, New Delhi", "India Standard Time", -330, NO_DST),
    ("Sri Lanka Standard Time", "(UTC+05:30) Sri Jayawardenepura", "Sri Lanka Standard Time", -330, NO_DST),
    ("Nepal Standard Time", "(UTC+05:45) Kathmandu", "Nepal Standard Time", -345, NO_DST),
    ("Bangladesh Standard Time", "(UTC+06:00) Dhaka", "Bangladesh Standard Time", -360, NO_DST),
    ("Myanmar Standard Time", "(UTC+06:30) Yangon (Rangoon)", "Myanmar Standard Time", -390, NO_DST),
    ("SE Asia Standard Time", "(UTC+07:00) Bangkok, Hanoi, Jakarta", "SE Asia Standard Time", -420, NO_DST),
    ("China Standard Time", "(UTC+08:00) Beijing, Chongqing, Hong Kong, Urumqi", "China Standard Time", -480, NO_DST),
    ("Singapore Standard Time", "(UTC+08:00) Kuala Lumpur, Singapore", "Malay Peninsula Standard Time", -480, NO_DST),
    ("Taipei Standard Time", "(UTC+08:00) Taipei", "Taipei Standard Time", -480, NO_DST),
    ("W. Australia Standard Time", "(UTC+08:00) Perth", "W. Australia Standard Time", -480, NO_DST),
    ("Tokyo Standard Time", "(UTC+09:00) Osaka, Sapporo, Tokyo", "Tokyo Standard Time", -540, NO_DST),
    ("Korea Standard Time", "(UTC+09:00) Seoul", "Korea Standard Time", -540, NO_DST),
    ("Cen. Australia Standard Time", "(UTC+09:30) Adelaide", "Cen. Australia Standard Time", -570, AUSTRALIA),
    ("AUS Central Standard Time", "(UTC+09:30) Darwin", "AUS Central Standard Time", -570, NO_DST),
    ("E. Australia Standard Time", "(UTC+10:00) Brisbane", "E. Australia Standard Time", -600, NO_DST),
    ("AUS Eastern Standard Time", "(UTC+10:00) Canberra, Melbourne, Sydney", "AUS Eastern Standard Time", -600, AUSTRALIA),
    ("West Pacific Standard Time", "(UTC+10:00) Guam, Port Moresby", "West Pacific Standard Time", -600, NO_DST),
    ("Central Pacific Standard Time", "(UTC+11:00) Solomon Is., New Caledonia", "Central Pacific Standard Time", -660, NO_DST),
    ("New Zealand Standard Time", "(UTC+12:00) Auckland, Wellington", "New Zealand Standard Time", -720, NEW_ZEALAND),
    ("Fiji Standard Time", "(UTC+12:00) Fiji", "Fiji Standard Time", -720, NO_DST),
    ("Tonga Standard Time", "(UTC+13:00) Nuku'alofa", "Tonga Standard Time", -780, NO_DST),
    ("Line Islands Standard Time", "(UTC+14:00) Kiritimati Island", "Line Islands Standard Time", -840, NO_DST),
];

fn of_entry(entry: &Entry) -> Zone {
    let (key, display, standard_name, bias, (daylight, standard)) = *entry;
    let has = standard.month != 0;
    let daylight_name = if key == "UTC" { standard_name.to_string() } else { standard_name.replace("Standard", "Daylight") };
    Zone {
        key: key.into(),
        display: display.into(),
        standard_name: standard_name.into(),
        daylight_name,
        tzi: Tzi { bias, standard_bias: 0, daylight_bias: if has { -60 } else { 0 }, standard, daylight },
        daylight_disabled: false,
    }
}

/// Every zone OTW knows.
pub fn zones() -> Vec<Zone> {
    ZONES.iter().map(of_entry).collect()
}

/// A zone by its key name (any case).
pub fn find(key: &str) -> Option<Zone> {
    ZONES.iter().find(|e| e.0.eq_ignore_ascii_case(key)).map(of_entry)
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

/// When daylight time starts and ends in `year` (UTC Unix seconds).
pub fn daylight_period(zone: &Zone, year: i64) -> Option<(i64, i64)> {
    if !zone.observes_daylight() {
        return None;
    }
    let tzi = &zone.tzi;
    // It starts at a time of standard time and ends at one of daylight time.
    let start = transition(year, &tzi.daylight)? + (tzi.bias + tzi.standard_bias) as i64 * 60;
    let end = transition(year, &tzi.standard)? + (tzi.bias + tzi.daylight_bias) as i64 * 60;
    Some((start, end))
}

/// Whether daylight time is in force at `utc_secs`.
pub fn is_daylight(zone: &Zone, utc_secs: i64) -> bool {
    // The year as the zone's standard time sees it.
    let local = utc_secs - zone.tzi.bias as i64 * 60;
    let (year, _, _) = civil_from_days(local.div_euclid(86_400));
    let Some((start, end)) = daylight_period(zone, year) else {
        return false;
    };
    if start < end {
        (start..end).contains(&utc_secs)
    } else {
        // The southern hemisphere: daylight time spans the new year.
        utc_secs >= start || utc_secs < end
    }
}

/// Minutes to add to local time for UTC at `utc_secs` (bias and the
/// standard or daylight bias).
pub fn bias_at(zone: &Zone, utc_secs: i64) -> i32 {
    zone.tzi.bias + if is_daylight(zone, utc_secs) { zone.tzi.daylight_bias } else { zone.tzi.standard_bias }
}

/// Local time (Unix microseconds as if local were UTC) of a UTC time.
pub fn to_local_us(zone: &Zone, utc_us: i64) -> i64 {
    utc_us - bias_at(zone, utc_us.div_euclid(1_000_000)) as i64 * 60_000_000
}

/// UTC of a local time. A time that happens twice (when the clocks go
/// back) is taken as the first; one that never happens (when they go
/// forward) as if standard time went on.
pub fn to_utc_us(zone: &Zone, local_us: i64) -> i64 {
    let daylight = local_us + (zone.tzi.bias + zone.tzi.daylight_bias) as i64 * 60_000_000;
    if zone.observes_daylight() && is_daylight(zone, daylight.div_euclid(1_000_000)) {
        return daylight;
    }
    local_us + (zone.tzi.bias + zone.tzi.standard_bias) as i64 * 60_000_000
}

/// TIME_ZONE_ID_UNKNOWN 0 (no daylight saving), _STANDARD 1, _DAYLIGHT 2.
pub fn zone_id(zone: &Zone, utc_secs: i64) -> u32 {
    if !zone.observes_daylight() {
        0
    } else if is_daylight(zone, utc_secs) {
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
    }
}

/// Make `zone` the machine's.
pub fn save(zone: &Zone) {
    let tzi = &zone.tzi;
    let dw = |name: &str, value: i32| registry::set(KEY, name, REG_DWORD, &value.to_le_bytes());
    dw("Bias", tzi.bias);
    dw("StandardBias", tzi.standard_bias);
    dw("DaylightBias", tzi.daylight_bias);
    let active = tzi.bias + if zone.observes_daylight() && is_daylight(zone, super::now_secs()) { tzi.daylight_bias } else { tzi.standard_bias };
    dw("ActiveTimeBias", active);
    dw("DynamicDaylightTimeDisabled", i32::from(zone.daylight_disabled));
    // The CMOS clock keeps UTC.
    dw("RealTimeIsUniversal", 1);
    registry::set(KEY, "StandardStart", REG_BINARY, &tzi.standard.to_bytes());
    registry::set(KEY, "DaylightStart", REG_BINARY, &tzi.daylight.to_bytes());
    registry::set(KEY, "StandardName", REG_SZ, zone.standard_name.as_bytes());
    registry::set(KEY, "DaylightName", REG_SZ, zone.daylight_name.as_bytes());
    registry::set(KEY, "TimeZoneKeyName", REG_SZ, zone.key.as_bytes());
    registry::flush();
    forget();
}

/// The database of zones in the registry, for programs that list them
/// (written once; zones already there stay).
pub fn ensure_database() {
    if registry::key_exists(&format!("{DATABASE}\\UTC")) {
        return;
    }
    for zone in zones() {
        let path = format!("{DATABASE}\\{}", zone.key);
        registry::set(&path, "Display", REG_SZ, zone.display.as_bytes());
        registry::set(&path, "Std", REG_SZ, zone.standard_name.as_bytes());
        registry::set(&path, "Dlt", REG_SZ, zone.daylight_name.as_bytes());
        registry::set(&path, "TZI", REG_BINARY, &zone.tzi.to_bytes());
    }
}

// The zone read from the registry is kept a moment: programs ask for the
// local time often.
static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

thread_local! {
    static CACHE: std::cell::RefCell<Option<(u64, i64, std::path::PathBuf, Zone)>> = const { std::cell::RefCell::new(None) };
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
    CACHE.with(|c| *c.borrow_mut() = Some((generation, now, drive, zone.clone())));
    zone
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

    #[test]
    fn rules_find_the_nth_and_the_last_weekday() {
        // The second Sunday of March 2026 is the 8th; the first of November the 1st.
        assert_eq!(transition(2026, &US.0), Some(utc_of(2026, 3, 8, 2, 0)));
        assert_eq!(transition(2026, &US.1), Some(utc_of(2026, 11, 1, 2, 0)));
        // The last Sunday of March 2026 is the 29th, of October the 25th.
        assert_eq!(transition(2026, &EU_CET.0), Some(utc_of(2026, 3, 29, 2, 0)));
        assert_eq!(transition(2026, &EU_CET.1), Some(utc_of(2026, 10, 25, 3, 0)));
        // A 5th that does not exist is the last (March 2027 has four Fridays... and five Wednesdays).
        assert_eq!(transition(2027, &rule(3, 5, 5, 0, 0, 0, 0)), Some(utc_of(2027, 3, 26, 0, 0)));
        assert_eq!(transition(2026, &NONE), None);
        // 23:59:59.999 is the midnight it means.
        assert_eq!(transition(2026, &EGYPT.1), Some(utc_of(2026, 10, 30, 0, 0)));
    }

    #[test]
    fn europe_changes_at_one_utc() {
        let paris = find("Romance Standard Time").unwrap();
        assert!(!is_daylight(&paris, utc_of(2026, 3, 29, 0, 59)));
        assert!(is_daylight(&paris, utc_of(2026, 3, 29, 1, 0)));
        assert!(is_daylight(&paris, utc_of(2026, 10, 25, 0, 59)));
        assert!(!is_daylight(&paris, utc_of(2026, 10, 25, 1, 0)));
        assert_eq!(bias_at(&paris, utc_of(2026, 7, 1, 12, 0)), -120);
        assert_eq!(bias_at(&paris, utc_of(2026, 12, 1, 12, 0)), -60);
        let london = find("GMT Standard Time").unwrap();
        assert!(is_daylight(&london, utc_of(2026, 3, 29, 1, 0)));
        assert!(!is_daylight(&london, utc_of(2026, 10, 25, 1, 0)));
        let athens = find("GTB Standard Time").unwrap();
        assert!(is_daylight(&athens, utc_of(2026, 3, 29, 1, 0)) && !is_daylight(&athens, utc_of(2026, 3, 29, 0, 59)));
    }

    #[test]
    fn the_us_changes_at_two_local() {
        let pacific = find("Pacific Standard Time").unwrap();
        // 2026-03-08 02:00 PST is 10:00 UTC.
        assert!(!is_daylight(&pacific, utc_of(2026, 3, 8, 9, 59)));
        assert!(is_daylight(&pacific, utc_of(2026, 3, 8, 10, 0)));
        // 2026-11-01 02:00 PDT is 09:00 UTC.
        assert!(is_daylight(&pacific, utc_of(2026, 11, 1, 8, 59)));
        assert!(!is_daylight(&pacific, utc_of(2026, 11, 1, 9, 0)));
        assert_eq!(zone_id(&pacific, utc_of(2026, 7, 1, 0, 0)), 2);
        assert_eq!(zone_id(&pacific, utc_of(2026, 1, 1, 0, 0)), 1);
        assert_eq!(zone_id(&find("US Mountain Standard Time").unwrap(), 0), 0);
    }

    #[test]
    fn the_southern_hemisphere_has_summer_at_new_year() {
        let sydney = find("AUS Eastern Standard Time").unwrap();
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
    }

    #[test]
    fn local_time_converts_both_ways_round_the_changes() {
        let berlin = find("W. Europe Standard Time").unwrap();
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
        // Half-hour zones.
        let india = find("India Standard Time").unwrap();
        assert_eq!(to_local_us(&india, us(utc_of(2026, 1, 1, 0, 0))), us(utc_of(2026, 1, 1, 5, 30)));
    }

    #[test]
    fn the_table_is_whole() {
        let all = zones();
        assert!(all.len() > 50);
        for (i, zone) in all.iter().enumerate() {
            assert!(zone.display.starts_with("(UTC"), "{}", zone.key);
            assert_eq!(zone.tzi.has_daylight(), zone.tzi.standard.month != 0, "{}", zone.key);
            assert!(all[i + 1..].iter().all(|z| z.key != zone.key), "{} twice", zone.key);
            assert_eq!(Tzi::from_bytes(&zone.tzi.to_bytes()), Some(zone.tzi));
        }
        assert_eq!(utc().tzi, Tzi::default());
        assert_eq!(find("pacific standard time").unwrap().daylight_name, "Pacific Daylight Time");
    }

    #[test]
    fn the_zone_is_kept_in_the_registry_as_windows_keeps_it() {
        let root = std::env::temp_dir().join(format!("otw-tz-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.clone()));
        assert_eq!(current().key, "UTC", "UTC until one is chosen");
        let tokyo = find("Tokyo Standard Time").unwrap();
        save(&tokyo);
        assert_eq!(current(), tokyo);
        assert_eq!(dword(KEY, "Bias"), Some(-540i32 as u32));
        assert_eq!(text(KEY, "TimeZoneKeyName").as_deref(), Some("Tokyo Standard Time"));
        let mut pacific = find("Pacific Standard Time").unwrap();
        pacific.daylight_disabled = true;
        save(&pacific);
        let back = load();
        assert_eq!(back, pacific);
        assert_eq!(registry::query(KEY, "DaylightStart").unwrap().1, US.0.to_bytes().to_vec());
        ensure_database();
        assert_eq!(text(&format!("{DATABASE}\\Tokyo Standard Time"), "Display").as_deref(), Some("(UTC+09:00) Osaka, Sapporo, Tokyo"));
        let tzi = registry::query(&format!("{DATABASE}\\Pacific Standard Time"), "TZI").unwrap().1;
        assert_eq!(Tzi::from_bytes(&tzi).unwrap().bias, 480);
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
