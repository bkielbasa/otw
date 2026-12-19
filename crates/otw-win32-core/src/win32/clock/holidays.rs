//! Public holidays, for the clock's calendar: the rules of a few
//! countries (and their regions where the days differ), worked out for
//! any year from [`FIRST_YEAR`] on.
//!
//! The rules are OTW's own, written from the countries' public law (each
//! region's list names its source; see docs/holidays.md): no data set is
//! copied. A rule is a fixed date, the nth weekday of a month, a day
//! counted from Easter (Western or Orthodox), the last weekday before a
//! date, or a day of one year; some move off a weekend (the US's Friday
//! or Monday, the UK's substitute day).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::calendar::{Date, SATURDAY, SUNDAY};

/// The first year the rules are written for: none are given before it.
pub const FIRST_YEAR: i64 = 2000;

const MON: u8 = 1;
const WED: u8 = 3;
const THU: u8 = 4;

/// Which day a rule falls on in a year.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Day {
    /// Month, day.
    Fixed(i64, i64),
    /// Month, weekday (0 Sunday), the nth of the month (-1: the last).
    Nth(i64, u8, i64),
    /// Days after (Western) Easter Sunday.
    Easter(i64),
    /// Days after Orthodox Easter Sunday (on the Gregorian calendar).
    Orthodox(i64),
    /// The last `weekday` before month, day (Germany's Day of Repentance
    /// and Prayer: the Wednesday before 23 November).
    Before(i64, i64, u8),
    /// That year only: year, month, day.
    Once(i64, i64, i64),
}

/// What happens to a holiday on a weekend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Moved {
    /// Nothing.
    Stays,
    /// The US's federal rule (5 U.S.C. 6103(b), Executive Order 11582): a
    /// Saturday's is kept on the Friday before, a Sunday's on the Monday.
    Observed,
    /// The UK's: a substitute day on the next weekday that is not already
    /// a holiday (Christmas on a Saturday: Monday 27th, Boxing Day Tuesday
    /// 28th).
    Substitute,
}

struct Rule {
    name: &'static str,
    day: Day,
    /// The years it holds (both included).
    from: i64,
    to: i64,
    /// Years it does not fall on its day (a royal jubilee moved the UK's
    /// Spring bank holiday): another rule gives that year's.
    not_in: &'static [i64],
    moved: Moved,
    /// The regions of the country it holds in (empty: all).
    only: &'static [&'static str],
}

const ALWAYS: i64 = i64::MAX;

const fn rule(name: &'static str, day: Day) -> Rule {
    Rule { name, day, from: FIRST_YEAR, to: ALWAYS, not_in: &[], moved: Moved::Stays, only: &[] }
}

impl Rule {
    const fn from(self, year: i64) -> Self {
        Rule { from: year, ..self }
    }

    const fn moved(self, moved: Moved) -> Self {
        Rule { moved, ..self }
    }

    const fn only(self, only: &'static [&'static str]) -> Self {
        Rule { only, ..self }
    }

    const fn not_in(self, not_in: &'static [i64]) -> Self {
        Rule { not_in, ..self }
    }
}

/// A country's rules.
struct Country {
    code: &'static str,
    rules: &'static [Rule],
}

/// A region holidays can be shown for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    /// ISO 3166 ("PL", "DE-BY", and BS 6879's "GB-EAW" for England and
    /// Wales).
    pub code: &'static str,
    /// "Germany: Bavaria".
    pub name: &'static str,
}

/// Every region, in the order a list shows them.
pub const REGIONS: &[Region] = &[
    Region { code: "FR", name: "France" },
    Region { code: "DE", name: "Germany (national days)" },
    Region { code: "DE-BW", name: "Germany: Baden-W\u{fc}rttemberg" },
    Region { code: "DE-BY", name: "Germany: Bavaria" },
    Region { code: "DE-BE", name: "Germany: Berlin" },
    Region { code: "DE-BB", name: "Germany: Brandenburg" },
    Region { code: "DE-HB", name: "Germany: Bremen" },
    Region { code: "DE-HH", name: "Germany: Hamburg" },
    Region { code: "DE-HE", name: "Germany: Hesse" },
    Region { code: "DE-NI", name: "Germany: Lower Saxony" },
    Region { code: "DE-MV", name: "Germany: Mecklenburg-Vorpommern" },
    Region { code: "DE-NW", name: "Germany: North Rhine-Westphalia" },
    Region { code: "DE-RP", name: "Germany: Rhineland-Palatinate" },
    Region { code: "DE-SL", name: "Germany: Saarland" },
    Region { code: "DE-SN", name: "Germany: Saxony" },
    Region { code: "DE-ST", name: "Germany: Saxony-Anhalt" },
    Region { code: "DE-SH", name: "Germany: Schleswig-Holstein" },
    Region { code: "DE-TH", name: "Germany: Thuringia" },
    Region { code: "GR", name: "Greece" },
    Region { code: "PL", name: "Poland" },
    Region { code: "GB-EAW", name: "United Kingdom: England and Wales" },
    Region { code: "GB-NIR", name: "United Kingdom: Northern Ireland" },
    Region { code: "GB-SCT", name: "United Kingdom: Scotland" },
    Region { code: "US", name: "United States (federal)" },
];

const COUNTRIES: &[Country] = &[
    // Code du travail, article L3133-1.
    Country {
        code: "FR",
        rules: &[
            rule("New Year's Day", Day::Fixed(1, 1)),
            rule("Easter Monday", Day::Easter(1)),
            rule("Labour Day", Day::Fixed(5, 1)),
            rule("Victory in Europe Day", Day::Fixed(5, 8)),
            rule("Ascension Day", Day::Easter(39)),
            rule("Whit Monday", Day::Easter(50)),
            rule("Bastille Day", Day::Fixed(7, 14)),
            rule("Assumption Day", Day::Fixed(8, 15)),
            rule("All Saints' Day", Day::Fixed(11, 1)),
            rule("Armistice Day", Day::Fixed(11, 11)),
            rule("Christmas Day", Day::Fixed(12, 25)),
        ],
    },
    // The Einigungsvertrag (German Unity Day) and each state's Feiertagsgesetz.
    Country {
        code: "DE",
        rules: &[
            rule("New Year's Day", Day::Fixed(1, 1)),
            rule("Epiphany", Day::Fixed(1, 6)).only(&["BW", "BY", "ST"]),
            rule("International Women's Day", Day::Fixed(3, 8)).only(&["BE"]).from(2019),
            rule("International Women's Day", Day::Fixed(3, 8)).only(&["MV"]).from(2023),
            rule("Good Friday", Day::Easter(-2)),
            rule("Easter Sunday", Day::Easter(0)).only(&["BB"]),
            rule("Easter Monday", Day::Easter(1)),
            rule("Labour Day", Day::Fixed(5, 1)),
            rule("Day of Liberation", Day::Once(2020, 5, 8)).only(&["BE"]),
            rule("Day of Liberation", Day::Once(2025, 5, 8)).only(&["BE"]),
            rule("Ascension Day", Day::Easter(39)),
            rule("Whit Sunday", Day::Easter(49)).only(&["BB"]),
            rule("Whit Monday", Day::Easter(50)),
            rule("Corpus Christi", Day::Easter(60)).only(&["BW", "BY", "HE", "NW", "RP", "SL"]),
            rule("Assumption Day", Day::Fixed(8, 15)).only(&["SL"]),
            rule("World Children's Day", Day::Fixed(9, 20)).only(&["TH"]).from(2019),
            rule("German Unity Day", Day::Fixed(10, 3)),
            rule("Reformation Day", Day::Fixed(10, 31)).only(&["BB", "MV", "SN", "ST", "TH"]),
            rule("Reformation Day", Day::Fixed(10, 31)).only(&["HB", "HH", "NI", "SH"]).from(2018),
            // The 500th anniversary: everywhere, that year.
            rule("Reformation Day", Day::Once(2017, 10, 31)),
            rule("All Saints' Day", Day::Fixed(11, 1)).only(&["BW", "BY", "NW", "RP", "SL"]),
            rule("Day of Repentance and Prayer", Day::Before(11, 23, WED)).only(&["SN"]),
            rule("Christmas Day", Day::Fixed(12, 25)),
            rule("Second Day of Christmas", Day::Fixed(12, 26)),
        ],
    },
    // Law 1157/1981 and the public sector's list of days off.
    Country {
        code: "GR",
        rules: &[
            rule("New Year's Day", Day::Fixed(1, 1)),
            rule("Epiphany", Day::Fixed(1, 6)),
            rule("Clean Monday", Day::Orthodox(-48)),
            rule("Independence Day", Day::Fixed(3, 25)),
            rule("Good Friday", Day::Orthodox(-2)),
            rule("Easter Sunday", Day::Orthodox(0)),
            rule("Easter Monday", Day::Orthodox(1)),
            rule("Labour Day", Day::Fixed(5, 1)),
            rule("Whit Monday", Day::Orthodox(50)),
            rule("Assumption Day", Day::Fixed(8, 15)),
            rule("Ochi Day", Day::Fixed(10, 28)),
            rule("Christmas Day", Day::Fixed(12, 25)),
            rule("Synaxis of the Mother of God", Day::Fixed(12, 26)),
        ],
    },
    // Ustawa z dnia 18 stycznia 1951 r. o dniach wolnych od pracy, as
    // amended (Epiphany from 2011, Christmas Eve from 2025), and the act of
    // 2018 for 12 November 2018.
    Country {
        code: "PL",
        rules: &[
            rule("New Year's Day", Day::Fixed(1, 1)),
            rule("Epiphany", Day::Fixed(1, 6)).from(2011),
            rule("Easter Sunday", Day::Easter(0)),
            rule("Easter Monday", Day::Easter(1)),
            rule("Labour Day", Day::Fixed(5, 1)),
            rule("Constitution Day", Day::Fixed(5, 3)),
            rule("Whit Sunday", Day::Easter(49)),
            rule("Corpus Christi", Day::Easter(60)),
            rule("Assumption Day", Day::Fixed(8, 15)),
            rule("All Saints' Day", Day::Fixed(11, 1)),
            rule("Independence Day", Day::Fixed(11, 11)),
            rule("Independence Day centenary", Day::Once(2018, 11, 12)),
            rule("Christmas Eve", Day::Fixed(12, 24)).from(2025),
            rule("Christmas Day", Day::Fixed(12, 25)),
            rule("Second Day of Christmas", Day::Fixed(12, 26)),
        ],
    },
    // The Banking and Financial Dealings Act 1971, the St Andrew's Day Bank
    // Holiday (Scotland) Act 2007, and the royal proclamations that moved
    // or added days.
    Country {
        code: "GB",
        rules: &[
            rule("New Year's Day", Day::Fixed(1, 1)).moved(Moved::Substitute),
            rule("2 January", Day::Fixed(1, 2)).moved(Moved::Substitute).only(&["SCT"]),
            rule("St Patrick's Day", Day::Fixed(3, 17)).moved(Moved::Substitute).only(&["NIR"]),
            rule("Good Friday", Day::Easter(-2)),
            rule("Easter Monday", Day::Easter(1)).only(&["EAW", "NIR"]),
            rule("Royal wedding", Day::Once(2011, 4, 29)),
            rule("Early May bank holiday", Day::Nth(5, MON, 1)).not_in(&[2020]),
            rule("Early May bank holiday (VE day)", Day::Once(2020, 5, 8)),
            rule("Coronation of King Charles III", Day::Once(2023, 5, 8)),
            rule("Spring bank holiday", Day::Nth(5, MON, -1)).not_in(&[2002, 2012, 2022]),
            rule("Golden Jubilee", Day::Once(2002, 6, 3)),
            rule("Spring bank holiday", Day::Once(2002, 6, 4)),
            rule("Spring bank holiday", Day::Once(2012, 6, 4)),
            rule("Diamond Jubilee", Day::Once(2012, 6, 5)),
            rule("Spring bank holiday", Day::Once(2022, 6, 2)),
            rule("Platinum Jubilee", Day::Once(2022, 6, 3)),
            rule("Battle of the Boyne", Day::Fixed(7, 12)).moved(Moved::Substitute).only(&["NIR"]),
            rule("Summer bank holiday", Day::Nth(8, MON, 1)).only(&["SCT"]),
            rule("Summer bank holiday", Day::Nth(8, MON, -1)).only(&["EAW", "NIR"]),
            rule("State funeral of Queen Elizabeth II", Day::Once(2022, 9, 19)),
            rule("St Andrew's Day", Day::Fixed(11, 30)).moved(Moved::Substitute).only(&["SCT"]).from(2007),
            rule("Christmas Day", Day::Fixed(12, 25)).moved(Moved::Substitute),
            rule("Boxing Day", Day::Fixed(12, 26)).moved(Moved::Substitute),
        ],
    },
    // 5 U.S.C. 6103 (Juneteenth from 2021).
    Country {
        code: "US",
        rules: &[
            rule("New Year's Day", Day::Fixed(1, 1)).moved(Moved::Observed),
            rule("Birthday of Martin Luther King, Jr.", Day::Nth(1, MON, 3)),
            rule("Washington's Birthday", Day::Nth(2, MON, 3)),
            rule("Memorial Day", Day::Nth(5, MON, -1)),
            rule("Juneteenth National Independence Day", Day::Fixed(6, 19)).moved(Moved::Observed).from(2021),
            rule("Independence Day", Day::Fixed(7, 4)).moved(Moved::Observed),
            rule("Labor Day", Day::Nth(9, MON, 1)),
            rule("Columbus Day", Day::Nth(10, MON, 2)),
            rule("Veterans Day", Day::Fixed(11, 11)).moved(Moved::Observed),
            rule("Thanksgiving Day", Day::Nth(11, THU, 4)),
            rule("Christmas Day", Day::Fixed(12, 25)).moved(Moved::Observed),
        ],
    },
];

/// Western Easter Sunday of `year` (the Gregorian computus).
pub fn easter(year: i64) -> Date {
    let a = year % 19;
    let (b, c) = (year / 100, year % 100);
    let (d, e) = (b / 4, b % 4);
    let f = (b + 8) / 25;
    let g = (b - f + 1) / 3;
    let h = (19 * a + b - d - g + 15) % 30;
    let (i, k) = (c / 4, c % 4);
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let n = h + l - 7 * m + 114;
    Date::new(year, n / 31, n % 31 + 1).expect("Easter is a date")
}

/// Orthodox Easter Sunday of `year` (the Julian computus), as a Gregorian
/// date.
pub fn orthodox_easter(year: i64) -> Date {
    let (a, b, c) = (year % 4, year % 7, year % 19);
    let d = (19 * c + 15) % 30;
    let e = (2 * a + 4 * b - d + 34) % 7;
    let n = d + e + 114;
    // The Julian date's numbers, then the calendars' distance that spring.
    let julian = Date::new(year, n / 31, n % 31 + 1).expect("a date");
    julian.add_days(year / 100 - year / 400 - 2)
}

impl Day {
    fn date(self, year: i64) -> Option<Date> {
        match self {
            Day::Fixed(month, day) => Date::new(year, month, day),
            Day::Nth(month, weekday, n) => {
                let first = Date::new(year, month, 1)?;
                if n < 0 {
                    let last = first.last_of_month();
                    Some(last.add_days(-((last.weekday() as i64 - weekday as i64).rem_euclid(7))))
                } else {
                    Some(first.add_days((weekday as i64 - first.weekday() as i64).rem_euclid(7) + 7 * (n - 1)))
                }
            }
            Day::Easter(days) => Some(easter(year).add_days(days)),
            Day::Orthodox(days) => Some(orthodox_easter(year).add_days(days)),
            Day::Before(month, day, weekday) => {
                let date = Date::new(year, month, day)?.add_days(-1);
                Some(date.add_days(-((date.weekday() as i64 - weekday as i64).rem_euclid(7))))
            }
            Day::Once(y, month, day) => (y == year).then(|| Date::new(y, month, day)).flatten(),
        }
    }
}

/// A holiday.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holiday {
    pub date: Date,
    /// "Christmas Day", "Christmas Day (substitute day)".
    pub name: String,
}

/// A region by its code (any case).
pub fn region(code: &str) -> Option<&'static Region> {
    REGIONS.iter().find(|r| r.code.eq_ignore_ascii_case(code))
}

/// The region to show for a country (ISO 3166, "PL"; the user's region, or
/// their time zone's) until they choose one: the country's own list, or
/// for the UK England and Wales'. None for a country with no rules here.
pub fn region_of_country(country: &str) -> Option<&'static str> {
    if country.eq_ignore_ascii_case("GB") {
        return Some("GB-EAW");
    }
    region(country).map(|r| r.code)
}

/// The holidays of `year` as written, before any moves off a weekend.
fn kept(country: &Country, part: Option<&str>, year: i64) -> Vec<(Date, &'static Rule)> {
    let mut out: Vec<(Date, &'static Rule)> = Vec::new();
    let rules: &'static [Rule] = country.rules;
    for rule in rules {
        if year < rule.from.max(FIRST_YEAR) || year > rule.to || rule.not_in.contains(&year) {
            continue;
        }
        if !rule.only.is_empty() && !part.is_some_and(|p| rule.only.iter().any(|o| o.eq_ignore_ascii_case(p))) {
            continue;
        }
        let Some(date) = rule.day.date(year) else { continue };
        // One day named twice (Reformation Day in 2017 where it is a
        // holiday every year): once.
        if !out.iter().any(|(d, r)| *d == date && r.name == rule.name) {
            out.push((date, rule));
        }
    }
    out
}

/// The public holidays of `region` (a code of [`REGIONS`]) in `year`, by
/// date: each on its day, and the day it is kept on instead when it falls
/// on a weekend ("Christmas Day (substitute day)"), which may be in the
/// year before (the US's New Year's Day of a Saturday: Friday 31
/// December). None before [`FIRST_YEAR`], or for a region not known.
pub fn holidays(region_code: &str, year: i64) -> Vec<Holiday> {
    let Some(region) = region(region_code) else { return Vec::new() };
    let (country, part) = match region.code.split_once('-') {
        Some((country, part)) => (country, Some(part)),
        None => (region.code, None),
    };
    let Some(country) = COUNTRIES.iter().find(|c| c.code == country) else { return Vec::new() };
    let mut out = Vec::new();
    // The years either side: their moved days can fall in this one.
    for y in year - 1..=year + 1 {
        let days = kept(country, part, y);
        let mut taken: Vec<Date> = days.iter().map(|(d, _)| *d).collect();
        let weekend = |d: Date| matches!(d.weekday(), SATURDAY | SUNDAY);
        for &(date, rule) in &days {
            out.push(Holiday { date, name: rule.name.into() });
            if !weekend(date) {
                continue;
            }
            match rule.moved {
                Moved::Stays => {}
                Moved::Observed => {
                    let to = if date.weekday() == SATURDAY { date.add_days(-1) } else { date.add_days(1) };
                    out.push(Holiday { date: to, name: format!("{} (observed)", rule.name) });
                }
                Moved::Substitute => {
                    let mut to = date.add_days(1);
                    while weekend(to) || taken.contains(&to) {
                        to = to.add_days(1);
                    }
                    taken.push(to);
                    out.push(Holiday { date: to, name: format!("{} (substitute day)", rule.name) });
                }
            }
        }
    }
    out.retain(|h| h.date.year == year && year >= FIRST_YEAR);
    out.sort_by_key(|h| h.date);
    out
}

/// The holidays on `date` in `region`, their names joined ("Christmas
/// Day"), or None for a working day.
pub fn on(region: &str, date: Date) -> Option<String> {
    let names: Vec<String> = holidays(region, date.year).into_iter().filter(|h| h.date == date).map(|h| h.name).collect();
    (!names.is_empty()).then(|| names.join(", "))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn d(year: i64, month: i64, day: i64) -> Date {
        Date::new(year, month, day).unwrap()
    }

    fn list(region: &str, year: i64) -> Vec<(i64, i64, String)> {
        holidays(region, year).into_iter().map(|h| (h.date.month, h.date.day, h.name)).collect()
    }

    fn named(region: &str, year: i64, name: &str) -> Vec<Date> {
        holidays(region, year).into_iter().filter(|h| h.name == name).map(|h| h.date).collect()
    }

    #[test]
    fn easter_western_and_orthodox_2026_to_2030() {
        let western: Vec<Date> = (2026..=2030).map(easter).collect();
        assert_eq!(western, [d(2026, 4, 5), d(2027, 3, 28), d(2028, 4, 16), d(2029, 4, 1), d(2030, 4, 21)]);
        let orthodox: Vec<Date> = (2026..=2030).map(orthodox_easter).collect();
        assert_eq!(orthodox, [d(2026, 4, 12), d(2027, 5, 2), d(2028, 4, 16), d(2029, 4, 8), d(2030, 4, 28)]);
        // Earliest and latest a Western Easter can be; a century year's
        // Julian distance (13 days from 1900 to 2099, 14 in 2100).
        assert_eq!((easter(2285), easter(2038)), (d(2285, 3, 22), d(2038, 4, 25)));
        assert_eq!((orthodox_easter(2000), orthodox_easter(2100)), (d(2000, 4, 30), d(2100, 5, 2)));
        for y in 2000..2100 {
            assert_eq!(easter(y).weekday(), SUNDAY, "{y}");
            assert_eq!(orthodox_easter(y).weekday(), SUNDAY, "{y}");
            assert!(orthodox_easter(y) >= easter(y), "{y}");
        }
    }

    #[test]
    fn the_us_keeps_a_weekend_holiday_on_the_friday_or_monday() {
        let us = list("US", 2026);
        let names: Vec<&str> = us.iter().map(|h| h.2.as_str()).collect();
        assert_eq!(
            names,
            [
                "New Year's Day",
                "Birthday of Martin Luther King, Jr.",
                "Washington's Birthday",
                "Memorial Day",
                "Juneteenth National Independence Day",
                "Independence Day (observed)",
                "Independence Day",
                "Labor Day",
                "Columbus Day",
                "Veterans Day",
                "Thanksgiving Day",
                "Christmas Day"
            ]
        );
        // 2026: the nth Mondays and Thursday, and 4 July a Saturday.
        assert_eq!(named("US", 2026, "Birthday of Martin Luther King, Jr."), [d(2026, 1, 19)]);
        assert_eq!(named("US", 2026, "Washington's Birthday"), [d(2026, 2, 16)]);
        assert_eq!(named("US", 2026, "Memorial Day"), [d(2026, 5, 25)]);
        assert_eq!(named("US", 2026, "Labor Day"), [d(2026, 9, 7)]);
        assert_eq!(named("US", 2026, "Columbus Day"), [d(2026, 10, 12)]);
        assert_eq!(named("US", 2026, "Thanksgiving Day"), [d(2026, 11, 26)]);
        assert_eq!(named("US", 2026, "Independence Day (observed)"), [d(2026, 7, 3)]);
        // A Sunday's on the Monday: Christmas 2022.
        assert_eq!(named("US", 2022, "Christmas Day (observed)"), [d(2022, 12, 26)]);
        // New Year's Day 2022 was a Saturday: kept on Friday 31 December
        // 2021, in the year before.
        assert_eq!(named("US", 2021, "New Year's Day (observed)"), [d(2021, 12, 31)]);
        assert!(named("US", 2022, "New Year's Day (observed)").is_empty());
        // Juneteenth from 2021.
        assert!(named("US", 2020, "Juneteenth National Independence Day").is_empty());
        assert_eq!(named("US", 2021, "Juneteenth National Independence Day (observed)"), [d(2021, 6, 18)]);
    }

    #[test]
    fn the_uk_gives_substitute_days_and_its_nations_differ() {
        // 2027: Christmas on a Saturday, Boxing Day on a Sunday.
        assert_eq!(named("GB-EAW", 2027, "Christmas Day (substitute day)"), [d(2027, 12, 27)]);
        assert_eq!(named("GB-EAW", 2027, "Boxing Day (substitute day)"), [d(2027, 12, 28)]);
        // 2022: Christmas on a Sunday, Boxing Day on the Monday itself.
        assert_eq!(named("GB-EAW", 2022, "Christmas Day (substitute day)"), [d(2022, 12, 27)]);
        // 2026 in England and Wales.
        let eaw: Vec<(i64, i64, String)> = list("GB-EAW", 2026);
        let want = [
            (1, 1, "New Year's Day"),
            (4, 3, "Good Friday"),
            (4, 6, "Easter Monday"),
            (5, 4, "Early May bank holiday"),
            (5, 25, "Spring bank holiday"),
            (8, 31, "Summer bank holiday"),
            (12, 25, "Christmas Day"),
            (12, 26, "Boxing Day"),
            (12, 28, "Boxing Day (substitute day)"),
        ];
        assert_eq!(eaw, want.map(|(m, d, n)| (m, d, n.to_string())));
        // Scotland: 2 January, no Easter Monday, summer in early August,
        // St Andrew's Day (on a Monday in 2026; a Saturday in 2024, so
        // Monday 2 December).
        let sct = list("GB-SCT", 2026);
        assert!(sct.contains(&(1, 2, "2 January".into())) && !sct.iter().any(|h| h.2 == "Easter Monday"));
        assert_eq!(named("GB-SCT", 2026, "Summer bank holiday"), [d(2026, 8, 3)]);
        assert_eq!(named("GB-SCT", 2024, "St Andrew's Day (substitute day)"), [d(2024, 12, 2)]);
        // New Year's Day on a Saturday (2022): Monday 3rd in England, and
        // in Scotland 2 January (a Sunday) moves on to Tuesday 4th.
        assert_eq!(named("GB-EAW", 2022, "New Year's Day (substitute day)"), [d(2022, 1, 3)]);
        assert_eq!(named("GB-SCT", 2022, "2 January (substitute day)"), [d(2022, 1, 4)]);
        // Northern Ireland: St Patrick's Day and the Boyne (12 July 2026 a
        // Sunday: Monday 13th).
        assert_eq!(named("GB-NIR", 2026, "Battle of the Boyne (substitute day)"), [d(2026, 7, 13)]);
        assert_eq!(named("GB-NIR", 2026, "St Patrick's Day"), [d(2026, 3, 17)]);
        // The years the royal proclamations moved or added days.
        assert_eq!(named("GB-EAW", 2022, "Spring bank holiday"), [d(2022, 6, 2)]);
        assert_eq!(named("GB-SCT", 2022, "Platinum Jubilee"), [d(2022, 6, 3)]);
        assert_eq!(named("GB-EAW", 2020, "Early May bank holiday (VE day)"), [d(2020, 5, 8)]);
        assert!(named("GB-EAW", 2020, "Early May bank holiday").is_empty());
        assert_eq!(named("GB-NIR", 2023, "Coronation of King Charles III"), [d(2023, 5, 8)]);
    }

    #[test]
    fn germany_has_national_days_and_each_states_own() {
        let national: Vec<String> = list("DE", 2026).into_iter().map(|h| format!("{}-{} {}", h.0, h.1, h.2)).collect();
        assert_eq!(
            national,
            ["1-1 New Year's Day", "4-3 Good Friday", "4-6 Easter Monday", "5-1 Labour Day", "5-14 Ascension Day", "5-25 Whit Monday", "10-3 German Unity Day", "12-25 Christmas Day", "12-26 Second Day of Christmas"]
        );
        // No day moves off a weekend.
        assert!(!list("DE-BY", 2027).iter().any(|h| h.2.contains('(')));
        assert_eq!(named("DE-BY", 2026, "Corpus Christi"), [d(2026, 6, 4)]);
        assert_eq!(named("DE-BY", 2026, "Epiphany"), [d(2026, 1, 6)]);
        assert!(named("DE-BE", 2026, "Corpus Christi").is_empty());
        assert_eq!(named("DE-BE", 2026, "International Women's Day"), [d(2026, 3, 8)]);
        assert!(named("DE-BE", 2018, "International Women's Day").is_empty(), "from 2019");
        assert_eq!(named("DE-BE", 2025, "Day of Liberation"), [d(2025, 5, 8)]);
        assert_eq!(named("DE-BB", 2026, "Easter Sunday"), [d(2026, 4, 5)]);
        // The Wednesday before 23 November: 18 November 2026, 22 November
        // 2028 (the 23rd a Thursday), 16 November 2022 (a Wednesday).
        assert_eq!(named("DE-SN", 2026, "Day of Repentance and Prayer"), [d(2026, 11, 18)]);
        assert_eq!(named("DE-SN", 2028, "Day of Repentance and Prayer"), [d(2028, 11, 22)]);
        assert_eq!(named("DE-SN", 2022, "Day of Repentance and Prayer"), [d(2022, 11, 16)]);
        // Reformation Day: the north from 2018, everywhere in 2017, once.
        assert!(named("DE-HH", 2016, "Reformation Day").is_empty());
        assert_eq!(named("DE-BY", 2017, "Reformation Day"), [d(2017, 10, 31)]);
        assert_eq!(named("DE-SN", 2017, "Reformation Day"), [d(2017, 10, 31)]);
        assert_eq!(named("DE-HH", 2026, "Reformation Day"), [d(2026, 10, 31)]);
        assert_eq!(named("DE-TH", 2026, "World Children's Day"), [d(2026, 9, 20)]);
    }

    #[test]
    fn poland_france_and_greece() {
        let pl: Vec<String> = list("PL", 2026).into_iter().map(|h| format!("{}-{} {}", h.0, h.1, h.2)).collect();
        assert_eq!(
            pl,
            [
                "1-1 New Year's Day",
                "1-6 Epiphany",
                "4-5 Easter Sunday",
                "4-6 Easter Monday",
                "5-1 Labour Day",
                "5-3 Constitution Day",
                "5-24 Whit Sunday",
                "6-4 Corpus Christi",
                "8-15 Assumption Day",
                "11-1 All Saints' Day",
                "11-11 Independence Day",
                "12-24 Christmas Eve",
                "12-25 Christmas Day",
                "12-26 Second Day of Christmas"
            ]
        );
        assert!(named("PL", 2024, "Christmas Eve").is_empty(), "a holiday from 2025");
        assert!(named("PL", 2010, "Epiphany").is_empty(), "a holiday from 2011");
        assert_eq!(named("PL", 2018, "Independence Day centenary"), [d(2018, 11, 12)]);
        assert_eq!(named("FR", 2027, "Ascension Day"), [d(2027, 5, 6)]);
        assert_eq!(named("FR", 2027, "Whit Monday"), [d(2027, 5, 17)]);
        assert_eq!(list("FR", 2026).len(), 11);
        // Greece counts from Orthodox Easter (12 April 2026).
        assert_eq!(named("GR", 2026, "Clean Monday"), [d(2026, 2, 23)]);
        assert_eq!(named("GR", 2026, "Good Friday"), [d(2026, 4, 10)]);
        assert_eq!(named("GR", 2026, "Whit Monday"), [d(2026, 6, 1)]);
        assert_eq!(named("GR", 2027, "Easter Monday"), [d(2027, 5, 3)]);
    }

    #[test]
    fn regions_their_defaults_and_a_day_by_date() {
        assert_eq!(on("DE-BY", d(2026, 12, 25)).as_deref(), Some("Christmas Day"));
        assert_eq!(on("gb-eaw", d(2026, 12, 28)).as_deref(), Some("Boxing Day (substitute day)"));
        assert_eq!(on("PL", d(2026, 12, 23)), None);
        assert_eq!(on("Atlantis", d(2026, 12, 25)), None);
        assert!(holidays("US", 1999).is_empty(), "the rules are written from 2000");
        assert_eq!(region_of_country("GB"), Some("GB-EAW"));
        assert_eq!(region_of_country("pl"), Some("PL"));
        assert_eq!(region_of_country("DE"), Some("DE"));
        assert_eq!(region_of_country("JP"), None);
        // Every region has rules, every year: at least eight days.
        for r in REGIONS {
            assert!(region(r.code).is_some());
            for year in 2000..2040 {
                let days = holidays(r.code, year);
                assert!(days.len() >= 8, "{} {year}", r.code);
                assert!(days.iter().all(|h| h.date.year == year), "{} {year}", r.code);
            }
        }
    }
}
