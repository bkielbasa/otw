//! Dates and time zones as typed in the launcher: "days until 24 dec",
//! "days since 1 jan 2026", "date in 90 days", "in 2 weeks", "3 days
//! ago", "next friday", "today", and "time in Tokyo".
//!
//! Pure: today's date comes in, and zones come in as Windows' (key,
//! display name) pairs; the shell puts the clock in.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::clock::calendar::Date;

const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
const WEEKDAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

/// A date answer: what is shown big ("7 days"), the line under it
/// ("until Thursday, 24 December 2026") and what Enter copies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub title: String,
    pub detail: String,
    pub copy: String,
}

fn month_of(word: &str) -> Option<i64> {
    if word.len() < 3 {
        return None;
    }
    let full = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
    (0..12).find(|&i| full[i].starts_with(word) && word.starts_with(MONTHS[i]) || word == "sept" && i == 8).map(|i| i as i64 + 1)
}

fn weekday_of(word: &str) -> Option<u8> {
    let full = ["sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday"];
    (0..7).find(|&i| word.len() >= 3 && full[i].starts_with(word) && word.starts_with(WEEKDAYS[i])).map(|i| i as u8)
}

fn number(word: &str) -> Option<i64> {
    // "24", "24th", "1st": the digits.
    let digits: String = word.chars().take_while(|c| c.is_ascii_digit()).collect();
    if !digits.is_empty() {
        return matches!(&word[digits.len()..], "" | "st" | "nd" | "rd" | "th").then(|| digits.parse().ok()).flatten();
    }
    Some(match word {
        "a" | "an" | "one" => 1,
        "two" => 2,
        "three" => 3,
        "four" => 4,
        "five" => 5,
        "six" => 6,
        "seven" => 7,
        "ten" => 10,
        _ => return None,
    })
}

/// Which way a date without a year goes: the next one (until), the last
/// one (since).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Toward {
    Future,
    Past,
}

/// A date as written: "24 dec", "dec 24", "24 december 2027",
/// "2027-01-01", "christmas", "new year", "tomorrow", "friday".
fn parse_date(text: &str, today: Date, toward: Toward) -> Option<Date> {
    let text = text.trim().trim_end_matches('?').trim();
    match text {
        "today" | "now" => return Some(today),
        "tomorrow" => return Some(today.add_days(1)),
        "yesterday" => return Some(today.add_days(-1)),
        _ => {}
    }
    if let Some((y, rest)) = text.split_once('-') {
        let mut parts = rest.split('-');
        if let (Ok(y), Some(Ok(m)), Some(Ok(d)), None) = (y.parse::<i64>(), parts.next().map(str::parse::<i64>), parts.next().map(str::parse::<i64>), parts.next()) {
            return Date::new(y, m, d);
        }
    }
    let words: Vec<&str> = text.split(|c: char| c.is_whitespace() || c == ',').filter(|w| !w.is_empty() && *w != "of" && *w != "the").collect();
    let (month, day, year) = match words.as_slice() {
        ["christmas"] | ["xmas"] | ["christmas", "day"] => (12, 25, None),
        ["christmas", "eve"] => (12, 24, None),
        ["new", "year"] | ["new", "years"] | ["new", "year's"] | ["new", "year's", "day"] => (1, 1, None),
        ["halloween"] => (10, 31, None),
        [one] => {
            // A weekday: the next (or last) one.
            let wanted = weekday_of(one)?;
            let now = today.weekday() as i64;
            let step = match toward {
                Toward::Future => (wanted as i64 - now).rem_euclid(7).max(if wanted as i64 == now { 7 } else { 0 }),
                Toward::Past => -((now - wanted as i64).rem_euclid(7).max(if wanted as i64 == now { 7 } else { 0 })),
            };
            return Some(today.add_days(step));
        }
        [a, b] | [a, b, _] => {
            let year = match words.as_slice() {
                [_, _, y] => Some(y.parse::<i64>().ok()?),
                _ => None,
            };
            match (number(a), month_of(b), month_of(a), number(b)) {
                (Some(d), Some(m), _, _) => (m, d, year),
                (_, _, Some(m), Some(d)) => (m, d, year),
                _ => return None,
            }
        }
        _ => return None,
    };
    if let Some(year) = year {
        return Date::new(year, month, day);
    }
    // No year: the next such day (today counts), or the last.
    let this = Date::new(today.year, month, day)?;
    Some(match toward {
        Toward::Future if this < today => Date::new(today.year + 1, month, day)?,
        Toward::Past if this > today => Date::new(today.year - 1, month, day)?,
        _ => this,
    })
}

fn days(n: i64) -> String {
    if n.abs() == 1 { format!("{n} day") } else { format!("{n} days") }
}

fn shift(today: Date, n: i64, unit: &str) -> Option<Date> {
    let unit = unit.trim_end_matches('s');
    Some(match unit {
        "day" | "d" => today.add_days(n),
        "week" | "wk" | "w" => today.add_days(7 * n),
        "month" | "mo" => today.add_months(n),
        "year" | "yr" | "y" => today.add_years(n),
        "fortnight" => today.add_days(14 * n),
        _ => return None,
    })
}

/// `text` as a question about dates, answered for `today`; `long`
/// writes a date in full as the user likes it.
pub fn answer(text: &str, today: Date, long: &dyn Fn(Date) -> String) -> Option<Answer> {
    let text = text.trim().to_lowercase();
    let text = text.trim_end_matches('?').trim();
    let text = text.strip_prefix("how many ").unwrap_or(text);
    for (prefix, toward) in [("days until ", Toward::Future), ("days till ", Toward::Future), ("days to ", Toward::Future), ("days left until ", Toward::Future), ("days since ", Toward::Past), ("days ago was ", Toward::Past)] {
        if let Some(rest) = text.strip_prefix(prefix) {
            let date = parse_date(rest, today, toward)?;
            let n = date.days() - today.days();
            let (title, detail) = match toward {
                Toward::Future => (days(n), format!("until {}", long(date))),
                Toward::Past => (days(-n), format!("since {}", long(date))),
            };
            let copy = match toward {
                Toward::Future => n,
                Toward::Past => -n,
            };
            return Some(Answer { title, detail, copy: copy.to_string() });
        }
    }
    // "date in 90 days", "in 2 weeks", "90 days from now", "3 days ago",
    // "today + 10 days".
    let text = text.strip_prefix("date ").unwrap_or(text);
    let text = text.strip_prefix("today ").map(str::trim).unwrap_or(text);
    let words: Vec<&str> = text.split_whitespace().collect();
    let date = match words.as_slice() {
        ["in", n, unit] | ["+", n, unit] | ["plus", n, unit] | [n, unit, "from", "now" | "today"] | [n, unit, "later"] => {
            shift(today, number(n)?, unit)?
        }
        [n, unit, "ago"] | ["-", n, unit] | ["minus", n, unit] | [n, unit, "before", "today"] => shift(today, -number(n)?, unit)?,
        ["next", day] => {
            let wanted = weekday_of(day)?;
            parse_date(&WEEKDAYS[wanted as usize].to_string(), today, Toward::Future)?
        }
        ["last", day] => {
            let wanted = weekday_of(day)?;
            parse_date(&WEEKDAYS[wanted as usize].to_string(), today, Toward::Past)?
        }
        ["today"] | ["date"] | [] => today,
        ["tomorrow"] => today.add_days(1),
        ["yesterday"] => today.add_days(-1),
        _ => return None,
    };
    let n = date.days() - today.days();
    let detail = match n {
        0 => String::from("Today"),
        1 => String::from("Tomorrow"),
        -1 => String::from("Yesterday"),
        n if n > 0 => format!("In {}", days(n)),
        n => format!("{} ago", days(-n)),
    };
    let full = long(date);
    Some(Answer { title: full.clone(), detail, copy: full })
}

// ── Time zones ───────────────────────────────────────────────────────────

/// The place asked about in "time in Tokyo", "tokyo time", "what time is
/// it in New York".
pub fn time_question(text: &str) -> Option<String> {
    let text = text.trim().to_lowercase();
    let text = text.trim_end_matches('?').trim();
    let place = text
        .strip_prefix("what time is it in ")
        .or_else(|| text.strip_prefix("what's the time in "))
        .or_else(|| text.strip_prefix("current time in "))
        .or_else(|| text.strip_prefix("time in "))
        .or_else(|| text.strip_suffix(" time"))
        .or_else(|| text.strip_prefix("time "))?
        .trim();
    (place.len() >= 2 && place != "zone" && place != "in").then(|| place.to_string())
}

/// Cities people ask about that Windows' zone names leave out.
const ALIASES: &[(&str, &str)] = &[
    ("new york", "Eastern Standard Time"),
    ("nyc", "Eastern Standard Time"),
    ("boston", "Eastern Standard Time"),
    ("washington", "Eastern Standard Time"),
    ("miami", "Eastern Standard Time"),
    ("toronto", "Eastern Standard Time"),
    ("montreal", "Eastern Standard Time"),
    ("chicago", "Central Standard Time"),
    ("dallas", "Central Standard Time"),
    ("houston", "Central Standard Time"),
    ("denver", "Mountain Standard Time"),
    ("phoenix", "US Mountain Standard Time"),
    ("los angeles", "Pacific Standard Time"),
    ("la", "Pacific Standard Time"),
    ("san francisco", "Pacific Standard Time"),
    ("sf", "Pacific Standard Time"),
    ("seattle", "Pacific Standard Time"),
    ("vancouver", "Pacific Standard Time"),
    ("honolulu", "Hawaiian Standard Time"),
    ("sao paulo", "E. South America Standard Time"),
    ("rio de janeiro", "E. South America Standard Time"),
    ("buenos aires", "Argentina Standard Time"),
    ("manchester", "GMT Standard Time"),
    ("uk", "GMT Standard Time"),
    ("zurich", "W. Europe Standard Time"),
    ("munich", "W. Europe Standard Time"),
    ("frankfurt", "W. Europe Standard Time"),
    ("hamburg", "W. Europe Standard Time"),
    ("milan", "W. Europe Standard Time"),
    ("oslo", "W. Europe Standard Time"),
    ("krakow", "Central European Standard Time"),
    ("poland", "Central European Standard Time"),
    ("barcelona", "Romance Standard Time"),
    ("lyon", "Romance Standard Time"),
    ("kiev", "FLE Standard Time"),
    ("tel aviv", "Israel Standard Time"),
    ("dubai", "Arabian Standard Time"),
    ("delhi", "India Standard Time"),
    ("bangalore", "India Standard Time"),
    ("bengaluru", "India Standard Time"),
    ("shanghai", "China Standard Time"),
    ("shenzhen", "China Standard Time"),
    ("japan", "Tokyo Standard Time"),
    ("kyoto", "Tokyo Standard Time"),
    ("korea", "Korea Standard Time"),
    ("manila", "Singapore Standard Time"),
    ("hong kong", "China Standard Time"),
    ("utc", "UTC"),
    ("gmt", "Greenwich Standard Time"),
];

/// The zone for `place`: a city in a zone's display name
/// ("(UTC+09:00) Osaka, Sapporo, Tokyo"), a well-known city, or a zone's
/// key. Returns the zone's key and the place's name as written there.
pub fn find_zone(place: &str, zones: &[(String, String)]) -> Option<(String, String)> {
    let place = place.trim().to_lowercase();
    if place.is_empty() {
        return None;
    }
    let title = |s: &str| {
        s.split(' ')
            .map(|w| {
                let mut c = w.chars();
                c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()).unwrap_or_default()
            })
            .collect::<Vec<_>>()
            .join(" ")
    };
    // A city named in a zone's display name.
    for (key, display) in zones {
        let cities = display.split_once(')').map(|(_, c)| c).unwrap_or(display);
        for city in cities.split(',') {
            let city = city.trim();
            if city.to_lowercase() == place {
                return Some((key.clone(), city.to_string()));
            }
        }
    }
    if let Some((_, key)) = ALIASES.iter().find(|(name, _)| *name == place) {
        if zones.iter().any(|(k, _)| k == key) {
            let name = if place.len() <= 3 { place.to_uppercase() } else { title(&place) };
            return Some((key.to_string(), name));
        }
    }
    // A city's start ("tok"), at least four letters.
    if place.len() >= 4 {
        for (key, display) in zones {
            let cities = display.split_once(')').map(|(_, c)| c).unwrap_or(display);
            if let Some(city) = cities.split(',').map(str::trim).find(|c| c.to_lowercase().starts_with(&place)) {
                return Some((key.clone(), city.to_string()));
            }
        }
    }
    zones.iter().find(|(k, _)| k.to_lowercase() == place).map(|(k, _)| (k.clone(), k.clone()))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// Thursday, 17 December 2026.
    fn today() -> Date {
        Date::new(2026, 12, 17).unwrap()
    }

    fn long(d: Date) -> String {
        format!("{}-{:02}-{:02}", d.year, d.month, d.day)
    }

    fn ask(text: &str) -> Answer {
        answer(text, today(), &long).unwrap_or_else(|| panic!("{text} is answered"))
    }

    #[test]
    fn days_until_and_since() {
        let a = ask("days until 24 dec");
        assert_eq!((a.title.as_str(), a.detail.as_str(), a.copy.as_str()), ("7 days", "until 2026-12-24", "7"));
        assert_eq!(ask("days until dec 24").copy, "7");
        assert_eq!(ask("how many days until christmas?").copy, "8");
        // A day already past this year: next year's.
        assert_eq!(ask("days until 1 jan").detail, "until 2027-01-01");
        assert_eq!(ask("days until 17 december").title, "0 days");
        assert_eq!(ask("days till 2027-03-01").copy, "74");
        assert_eq!(ask("days until 18th dec").title, "1 day");
        assert_eq!(ask("days since 1 jan").copy, "350");
        assert_eq!(ask("days since 25 december").detail, "since 2025-12-25");
        assert_eq!(ask("days since 1 jan 2000").copy, "9847");
        assert_eq!(ask("days until friday").copy, "1");
        assert_eq!(ask("days until thursday").copy, "7");
    }

    #[test]
    fn dates_from_today() {
        let a = ask("date in 90 days");
        assert_eq!((a.title.as_str(), a.detail.as_str()), ("2027-03-17", "In 90 days"));
        assert_eq!(ask("in 2 weeks").title, "2026-12-31");
        assert_eq!(ask("3 days ago").detail, "3 days ago");
        assert_eq!(ask("3 days ago").title, "2026-12-14");
        assert_eq!(ask("in a month").title, "2027-01-17");
        assert_eq!(ask("today + 10 days").title, "2026-12-27");
        assert_eq!(ask("1 year from now").title, "2027-12-17");
        assert_eq!(ask("next friday").title, "2026-12-18");
        assert_eq!(ask("last monday").title, "2026-12-14");
        assert_eq!(ask("today").detail, "Today");
        assert_eq!(ask("tomorrow").detail, "Tomorrow");
    }

    #[test]
    fn what_is_not_about_dates() {
        for text in ["notepad", "days until", "days until blah", "in 2 apples", "date in", "5 km in miles", "days until 31 feb", "dec"] {
            assert!(answer(text, today(), &long).is_none(), "{text}");
        }
    }

    fn zones() -> Vec<(String, String)> {
        crate::win32::clock::zone::zones().into_iter().map(|z| (z.key, z.display)).collect()
    }

    #[test]
    fn time_questions_name_a_place() {
        assert_eq!(time_question("time in Tokyo").as_deref(), Some("tokyo"));
        assert_eq!(time_question("tokyo time").as_deref(), Some("tokyo"));
        assert_eq!(time_question("What time is it in New York?").as_deref(), Some("new york"));
        assert_eq!(time_question("time zone"), None);
        assert_eq!(time_question("notepad"), None);
    }

    #[test]
    fn places_find_their_zone() {
        let zones = zones();
        assert_eq!(find_zone("tokyo", &zones), Some(("Tokyo Standard Time".into(), "Tokyo".into())));
        assert_eq!(find_zone("Warsaw", &zones).unwrap().0, "Central European Standard Time");
        assert_eq!(find_zone("new york", &zones), Some(("Eastern Standard Time".into(), "New York".into())));
        assert_eq!(find_zone("sf", &zones).unwrap(), ("Pacific Standard Time".into(), "SF".into()));
        assert_eq!(find_zone("sydn", &zones).unwrap().1, "Sydney");
        assert_eq!(find_zone("atlantis", &zones), None);
        // Every alias names a zone Windows has.
        for (name, key) in ALIASES {
            assert!(zones.iter().any(|(k, _)| k == key), "{name}: {key}");
        }
    }
}
