//! Time zones as ICU names and describes them, made from the zones OTW
//! ships (`clock::zone`, IANA's data): an id such as "Europe/Warsaw",
//! "Etc/GMT-14" or "GMT+02:30", its offset without summer time, what summer
//! time adds, and its short names.
//!
//! OTW has the main place of each Windows zone and the places whose
//! history is their own. Any other IANA name (a place that keeps its main
//! city's time, "Europe/Dublin" London's, or another name of one,
//! "Asia/Kolkata" for "Asia/Calcutta") is unknown here, and answered as
//! Windows answers an unknown one. The machine's zone is never one of
//! them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::clock::{self, zone};

/// The id of a zone ICU does not know; it keeps UTC.
pub const UNKNOWN: &str = "Etc/Unknown";

const HOUR: i32 = 3_600_000;
const MINUTE: i32 = 60_000;

/// West (`+`, IANA's way round) and east of Greenwich.
const FIXED: &[(&str, i32)] = &[
    ("Etc/GMT", 0),
    ("Etc/GMT+1", -1),
    ("Etc/GMT+10", -10),
    ("Etc/GMT+11", -11),
    ("Etc/GMT+12", -12),
    ("Etc/GMT+2", -2),
    ("Etc/GMT+3", -3),
    ("Etc/GMT+4", -4),
    ("Etc/GMT+5", -5),
    ("Etc/GMT+6", -6),
    ("Etc/GMT+7", -7),
    ("Etc/GMT+8", -8),
    ("Etc/GMT+9", -9),
    ("Etc/GMT-1", 1),
    ("Etc/GMT-10", 10),
    ("Etc/GMT-11", 11),
    ("Etc/GMT-12", 12),
    ("Etc/GMT-13", 13),
    ("Etc/GMT-14", 14),
    ("Etc/GMT-2", 2),
    ("Etc/GMT-3", 3),
    ("Etc/GMT-4", 4),
    ("Etc/GMT-5", 5),
    ("Etc/GMT-6", 6),
    ("Etc/GMT-7", 7),
    ("Etc/GMT-8", 8),
    ("Etc/GMT-9", 9),
    ("Etc/UTC", 0),
    ("GMT", 0),
    ("UTC", 0),
];

/// The rules a zone's offset goes by.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Rules {
    /// A zone of OTW's table.
    Table(zone::Zone),
    /// Milliseconds east of Greenwich, always.
    Fixed(i32),
    /// "GMT+02:30" and ids ICU does not know: the same, but
    /// ucal_getDSTSavings says an hour of them.
    Custom(i32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IcuZone {
    pub id: String,
    rules: Rules,
}

/// The offset without summer time and what summer time adds, in minutes,
/// of a year's rule. ICU's standard time is the earlier of the two clocks
/// (Casablanca: UTC, and an hour of summer time but in Ramadan).
fn split(tzi: &zone::Tzi) -> (i32, i32) {
    let (standard, daylight) = (tzi.bias + tzi.standard_bias, tzi.bias + tzi.daylight_bias);
    if tzi.has_daylight() {
        (-standard.max(daylight), (standard - daylight).abs())
    } else {
        (-standard, 0)
    }
}

/// The zone of OTW's table with this very IANA name (ids are told apart
/// by case: Windows knows no "europe/warsaw").
fn table(id: &str) -> Option<zone::Zone> {
    zone::find(id).filter(|zone| zone::iana_name(zone) == Some(id))
}

/// "+2", "-5", "+02:30", "+0230" in minutes.
fn custom_minutes(text: &str) -> Option<i32> {
    let (sign, rest) = match text.as_bytes().first()? {
        b'+' => (1, &text[1..]),
        b'-' => (-1, &text[1..]),
        _ => return None,
    };
    let (hours, minutes) = match rest.split_once(':') {
        Some(parts) => parts,
        None if rest.len() > 2 && rest.is_ascii() => rest.split_at(rest.len() - 2),
        None => (rest, "0"),
    };
    let number = |text: &str| text.bytes().all(|b| b.is_ascii_digit()).then(|| text.parse::<i32>().ok()).flatten();
    let (hours, minutes) = (number(hours)?, number(minutes)?);
    (hours <= 23 && minutes <= 59).then_some(sign * (hours * 60 + minutes))
}

/// "GMT+02:30" (`short`: "GMT+2:30"), "GMT" for none.
pub fn gmt_text(offset_ms: i32, short: bool) -> String {
    let minutes = offset_ms / MINUTE;
    if minutes == 0 {
        return "GMT".into();
    }
    let sign = if minutes < 0 { '-' } else { '+' };
    let (hours, minutes) = (minutes.abs() / 60, minutes.abs() % 60);
    match (short, minutes) {
        (true, 0) => format!("GMT{sign}{hours}"),
        (true, _) => format!("GMT{sign}{hours}:{minutes:02}"),
        (false, _) => format!("GMT{sign}{hours:02}:{minutes:02}"),
    }
}

impl IcuZone {
    /// The zone ICU opens for `id`: one it does not know is
    /// "Etc/Unknown", without an error.
    pub fn of_id(id: &str) -> Self {
        if let Some(&(_, hours)) = FIXED.iter().find(|&&(name, _)| name == id) {
            return Self { id: id.into(), rules: Rules::Fixed(hours * HOUR) };
        }
        if let Some(zone) = table(id) {
            return Self { id: id.into(), rules: Rules::Table(zone) };
        }
        match id.strip_prefix("GMT").and_then(custom_minutes) {
            Some(minutes) => Self { id: gmt_text(minutes * MINUTE, false), rules: Rules::Custom(minutes * MINUTE) },
            None => Self { id: UNKNOWN.into(), rules: Rules::Custom(0) },
        }
    }

    /// The offset without summer time and summer time's share, in
    /// milliseconds, at a moment (Unix seconds).
    pub fn offsets_at(&self, secs: i64) -> (i32, i32) {
        match &self.rules {
            Rules::Fixed(offset) | Rules::Custom(offset) => (*offset, 0),
            Rules::Table(zone) => {
                let total = -zone::bias_at(zone, secs);
                let year = clock::civil_from_days((secs + i64::from(total) * 60).div_euclid(86_400)).0;
                let (raw, added) = split(&zone::tzi_for_year(zone, year));
                // (At a new year that changes the rule: the whole offset.)
                let summer = total - raw;
                if summer == 0 || summer == added { (raw * MINUTE, summer * MINUTE) } else { (total * MINUTE, 0) }
            }
        }
    }

    /// The offset without summer time, in milliseconds, by `year`'s rule.
    pub fn raw_offset(&self, year: i64) -> i32 {
        match &self.rules {
            Rules::Fixed(offset) | Rules::Custom(offset) => *offset,
            Rules::Table(zone) => split(&zone::tzi_for_year(zone, year)).0 * MINUTE,
        }
    }

    /// What summer time adds in `year`, in milliseconds.
    fn summer(&self, year: i64) -> i32 {
        match &self.rules {
            Rules::Fixed(_) | Rules::Custom(_) => 0,
            Rules::Table(zone) => split(&zone::tzi_for_year(zone, year)).1 * MINUTE,
        }
    }

    /// ucal_getDSTSavings: an hour too for a zone ICU does not know and
    /// for "GMT+02:30".
    pub fn savings(&self, year: i64) -> i32 {
        match self.rules {
            Rules::Custom(_) => HOUR,
            _ => self.summer(year),
        }
    }

    /// A name in UCalendarDisplayNameType's `style` (0 the standard
    /// time's, 1 its short one, 2 and 3 the summer time's). English as in
    /// the United States has abbreviations of its own zones and of UTC;
    /// everything else is the offset, which is what ICU gives where a
    /// language has no name (`english`: a locale with the names).
    pub fn display_name(&self, style: u32, english: bool, year: i64) -> String {
        let (summer, short) = (style & 2 != 0, style & 1 != 0);
        if english {
            if let Some(names) = NAMES.iter().find(|names| names.zones.contains(&self.id.as_str())) {
                return names.styles[(style & 3) as usize].into();
            }
        }
        let offset = self.raw_offset(year) + if summer { self.summer(year) } else { 0 };
        gmt_text(offset, short)
    }
}

/// The ICU id of the machine's zone. A Windows zone ICU knows is the IANA
/// zone of its main city; one with "adjust for daylight saving time" off
/// that has any is the fixed one of its offset ("Etc/GMT-1").
pub fn machine_id(zone: &zone::Zone) -> String {
    if zone.daylight_disabled && zone.tzi.has_daylight() {
        let minutes = -(zone.tzi.bias + zone.tzi.standard_bias);
        let hours = minutes / 60;
        return match FIXED.iter().find(|&&(name, east)| minutes % 60 == 0 && east == hours && name.starts_with("Etc/GMT")) {
            Some(&(name, _)) => name.into(),
            None => gmt_text(minutes * MINUTE, false),
        };
    }
    zone::iana_name(zone).unwrap_or(UNKNOWN).into()
}

/// Every id OTW has, sorted, with its country ("001", the world, for one of
/// none) and its offset in `year`.
pub fn all(year: i64) -> Vec<(&'static str, &'static str, i32)> {
    let mut all: Vec<_> = zone::zones()
        .into_iter()
        .chain(zone::places())
        .filter_map(|zone| {
            let (id, country) = (zone::iana_name(&zone)?, zone::country(&zone));
            Some((id, country?, split(&zone::tzi_for_year(&zone, year)).0 * MINUTE))
        })
        .chain(FIXED.iter().map(|&(id, hours)| (id, "001", hours * HOUR)))
        .collect();
    all.sort_unstable();
    all.dedup_by(|a, b| a.0 == b.0);
    all
}

/// The ids alone, in the same order (which no year changes).
pub fn ids() -> Vec<&'static str> {
    all(zone::this_year()).into_iter().map(|(id, ..)| id).collect()
}

/// Zones that share their names:UCalendarDisplayNameType's four.
struct Names {
    styles: [&'static str; 4],
    zones: &'static [&'static str],
}

/// American English's names with an abbreviation: Unicode CLDR's (Unicode
/// License v3, https://www.unicode.org/license.txt; Copyright (c)
/// 1991-2025 Unicode, Inc.), for the zones Windows answers them for
/// (`icu2877.c`, the "N" lines).
const NAMES: &[Names] = &[
    Names { styles: ["Coordinated Universal Time", "UTC", "GMT", "GMT"], zones: &["Etc/UTC", "UTC"] },
    Names { styles: ["Hawaii-Aleutian Standard Time", "HAST", "Hawaii-Aleutian Daylight Time", "HADT"], zones: &["America/Adak"] },
    Names { styles: ["Hawaii-Aleutian Standard Time", "HST", "Hawaii-Aleutian Daylight Time", "HDT"], zones: &["Pacific/Honolulu"] },
    Names {
        styles: ["Alaska Standard Time", "AKST", "Alaska Daylight Time", "AKDT"],
        zones: &["America/Anchorage", "America/Juneau", "America/Metlakatla", "America/Nome", "America/Sitka", "America/Yakutat"],
    },
    Names { styles: ["Pacific Standard Time", "PST", "Pacific Daylight Time", "PDT"], zones: &["America/Los_Angeles", "America/Tijuana", "America/Vancouver"] },
    Names {
        styles: ["Mountain Standard Time", "MST", "Mountain Daylight Time", "MDT"],
        zones: &[
            "America/Boise", "America/Cambridge_Bay", "America/Ciudad_Juarez", "America/Dawson_Creek", "America/Denver", "America/Edmonton",
            "America/Fort_Nelson", "America/Inuvik", "America/Phoenix",
        ],
    },
    Names {
        styles: ["Central Standard Time", "CST", "Central Daylight Time", "CDT"],
        zones: &[
            "America/Bahia_Banderas", "America/Belize", "America/Chicago", "America/Chihuahua", "America/Costa_Rica", "America/El_Salvador",
            "America/Guatemala", "America/Indiana/Knox", "America/Indiana/Tell_City", "America/Managua", "America/Matamoros", "America/Menominee",
            "America/Merida", "America/Mexico_City", "America/Monterrey", "America/North_Dakota/Beulah", "America/North_Dakota/Center",
            "America/North_Dakota/New_Salem", "America/Ojinaga", "America/Rankin_Inlet", "America/Regina", "America/Resolute",
            "America/Swift_Current", "America/Tegucigalpa", "America/Winnipeg",
        ],
    },
    Names {
        styles: ["Eastern Standard Time", "EST", "Eastern Daylight Time", "EDT"],
        zones: &[
            "America/Cancun", "America/Cayman", "America/Coral_Harbour", "America/Detroit", "America/Grand_Turk", "America/Indiana/Marengo",
            "America/Indiana/Petersburg", "America/Indiana/Vevay", "America/Indiana/Vincennes", "America/Indiana/Winamac", "America/Indianapolis",
            "America/Iqaluit", "America/Jamaica", "America/Kentucky/Monticello", "America/Louisville", "America/Nassau", "America/New_York",
            "America/Panama", "America/Port-au-Prince", "America/Toronto",
        ],
    },
    Names {
        styles: ["Atlantic Standard Time", "AST", "Atlantic Daylight Time", "ADT"],
        zones: &[
            "America/Barbados", "America/Glace_Bay", "America/Goose_Bay", "America/Halifax", "America/Martinique", "America/Moncton",
            "America/Santo_Domingo", "America/Thule", "Atlantic/Bermuda",
        ],
    },
];
