//! The calendar as plain functions: dates and moving between them, the
//! weeks (which day starts them, and how they are numbered: ISO 8601,
//! the US way, or the first full week), a month laid out as a grid of
//! weeks, and the distance between two dates in days, weeks, months and
//! years.
//!
//! Dates run from 1 January 1601 to 31 December 30827, the dates a
//! SYSTEMTIME (and so Windows) can hold; moving past either end stops at
//! it.
//!
//! Weekdays are numbered as SYSTEMTIME numbers them: 0 Sunday to 6
//! Saturday.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{civil_from_days, days_from_civil, days_in_month, weekday, SystemTime};

/// The first year a date can have.
pub const MIN_YEAR: i64 = 1601;
/// The last.
pub const MAX_YEAR: i64 = 30827;

pub const SUNDAY: u8 = 0;
pub const MONDAY: u8 = 1;
pub const SATURDAY: u8 = 6;

/// A day of the calendar (proleptic Gregorian).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
    pub year: i64,
    /// 1 to 12.
    pub month: i64,
    /// 1 to 31.
    pub day: i64,
}

impl Default for Date {
    fn default() -> Self {
        Self { year: 1970, month: 1, day: 1 }
    }
}

impl Date {
    /// The date, if there is such a day (and it is in the range).
    pub fn new(year: i64, month: i64, day: i64) -> Option<Self> {
        let valid = (MIN_YEAR..=MAX_YEAR).contains(&year) && (1..=12).contains(&month) && day >= 1 && day <= days_in_month(year, month);
        valid.then_some(Self { year, month, day })
    }

    /// The first day there is.
    pub const MIN: Date = Date { year: MIN_YEAR, month: 1, day: 1 };
    /// The last.
    pub const MAX: Date = Date { year: MAX_YEAR, month: 12, day: 31 };

    /// Days since 1970-01-01.
    pub fn days(self) -> i64 {
        days_from_civil(self.year, self.month, self.day)
    }

    /// The date `days` after 1970-01-01, kept in the range.
    pub fn from_days(days: i64) -> Self {
        let days = days.clamp(Self::MIN.days(), Self::MAX.days());
        let (year, month, day) = civil_from_days(days);
        Self { year, month, day }
    }

    /// The date of a SYSTEMTIME (its time of day left out).
    pub fn of_system(t: &SystemTime) -> Self {
        Self::new(t.year as i64, t.month as i64, t.day as i64).unwrap_or_default()
    }

    /// 0 Sunday to 6 Saturday.
    pub fn weekday(self) -> u8 {
        weekday(self.days()) as u8
    }

    pub fn add_days(self, n: i64) -> Self {
        Self::from_days(self.days().saturating_add(n))
    }

    /// The same day `n` months on; a day the month lacks becomes its last
    /// (31 January plus a month: 28 or 29 February).
    pub fn add_months(self, n: i64) -> Self {
        let index = (self.year * 12 + self.month - 1).saturating_add(n);
        let (year, month) = (index.div_euclid(12), index.rem_euclid(12) + 1);
        if year < MIN_YEAR {
            return Self::MIN;
        }
        if year > MAX_YEAR {
            return Self::MAX;
        }
        Self { year, month, day: self.day.min(days_in_month(year, month)) }
    }

    pub fn add_years(self, n: i64) -> Self {
        self.add_months(n.saturating_mul(12))
    }

    pub fn first_of_month(self) -> Self {
        Self { day: 1, ..self }
    }

    pub fn last_of_month(self) -> Self {
        Self { day: days_in_month(self.year, self.month), ..self }
    }

    /// Whether `other` is in the same month.
    pub fn same_month(self, other: Date) -> bool {
        (self.year, self.month) == (other.year, other.month)
    }
}

// ── Weeks ────────────────────────────────────────────────────────────────

/// Which week of a year is its first (Windows' LOCALE_IFIRSTWEEKOFYEAR).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WeekRule {
    /// The week holding 1 January (0; the US, with weeks from Sunday).
    #[default]
    FirstDay,
    /// The first week wholly in the year (1).
    FirstFullWeek,
    /// The first week with four days or more in the year (2; ISO 8601,
    /// with weeks from Monday).
    FirstFourDays,
}

impl WeekRule {
    /// Windows' number for it.
    pub fn code(self) -> u32 {
        match self {
            Self::FirstDay => 0,
            Self::FirstFullWeek => 1,
            Self::FirstFourDays => 2,
        }
    }

    pub fn of_code(code: u32) -> Option<Self> {
        match code {
            0 => Some(Self::FirstDay),
            1 => Some(Self::FirstFullWeek),
            2 => Some(Self::FirstFourDays),
            _ => None,
        }
    }
}

/// How weeks are counted: the day they start on and which is the first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Weeks {
    /// 0 Sunday to 6 Saturday.
    pub first_day: u8,
    pub rule: WeekRule,
}

impl Weeks {
    /// ISO 8601: from Monday; week 1 holds the year's first Thursday.
    pub const ISO: Weeks = Weeks { first_day: MONDAY, rule: WeekRule::FirstFourDays };
    /// The US: from Sunday; week 1 holds 1 January.
    pub const US: Weeks = Weeks { first_day: SUNDAY, rule: WeekRule::FirstDay };

    /// The first day of the week `date` is in.
    pub fn start(self, date: Date) -> Date {
        let back = (date.weekday() as i64 - self.first_day as i64).rem_euclid(7);
        Date::from_days(date.days() - back)
    }

    /// The last day of the week `date` is in.
    pub fn end(self, date: Date) -> Date {
        Date::from_days(self.start_days(date) + 6)
    }

    /// The first day of `date`'s week, in days since 1970 (not kept in the
    /// range: the week of 1 January 1601 starts before it).
    fn start_days(self, date: Date) -> i64 {
        date.days() - (date.weekday() as i64 - self.first_day as i64).rem_euclid(7)
    }

    /// The first day of week 1 of `year`, in days since 1970.
    pub fn first_week(self, year: i64) -> i64 {
        let january = days_from_civil(year, 1, 1);
        let start = january - (weekday(january) - self.first_day as i64).rem_euclid(7);
        // Days of that week in the new year.
        let inside = 7 - (january - start);
        let late = match self.rule {
            WeekRule::FirstDay => false,
            WeekRule::FirstFullWeek => inside < 7,
            WeekRule::FirstFourDays => inside < 4,
        };
        if late { start + 7 } else { start }
    }

    /// The year a week belongs to and its number in it (1 to 53).
    pub fn number(self, date: Date) -> (i64, u32) {
        let start = self.start_days(date);
        // The week belongs to the year its last day is in, or an earlier.
        let (mut year, _, _) = civil_from_days(start + 6);
        while start < self.first_week(year) {
            year -= 1;
        }
        (year, ((start - self.first_week(year)) / 7 + 1) as u32)
    }

    /// How many weeks `year` has (52 or 53).
    pub fn in_year(self, year: i64) -> u32 {
        ((self.first_week(year + 1) - self.first_week(year)) / 7) as u32
    }
}

/// Saturday and Sunday.
pub fn is_weekend(weekday: u8) -> bool {
    weekday == SATURDAY || weekday == SUNDAY
}

/// The weekdays in the order a week shows them.
pub fn weekday_order(first_day: u8) -> [u8; 7] {
    core::array::from_fn(|i| ((first_day as usize + i) % 7) as u8)
}

/// Rows a month grid always has (a month spans at most six weeks; the
/// grid keeps one height whatever the month).
pub const GRID_ROWS: usize = 6;

/// The days a month shows, six weeks from the start of its first week:
/// the end of the month before, the month, the start of the month after.
/// Days before 1601 or after 30827 are None.
pub fn month_grid(year: i64, month: i64, first_day: u8) -> [Option<Date>; GRID_ROWS * 7] {
    let weeks = Weeks { first_day, rule: WeekRule::FirstDay };
    let first = days_from_civil(year, month, 1);
    let start = weeks.start_days(Date { year, month, day: 1 });
    debug_assert!(start <= first);
    core::array::from_fn(|i| {
        let days = start + i as i64;
        (Date::MIN.days()..=Date::MAX.days()).contains(&days).then(|| Date::from_days(days))
    })
}

// ── Distances ────────────────────────────────────────────────────────────

/// Days from `a` to `b` (negative when `b` is earlier).
pub fn days_between(a: Date, b: Date) -> i64 {
    b.days() - a.days()
}

/// The time from the earlier of two dates to the later in whole years,
/// months and days, as a person counts them: from 31 January, a month on
/// is the last of February, and 31 January to 1 March is 1 month and 1
/// day (in 2026; 1 month and 1 day too in a leap year, from 29
/// February).
pub fn span(a: Date, b: Date) -> (i64, i64, i64) {
    let (from, to) = if a <= b { (a, b) } else { (b, a) };
    let mut months = (to.year - from.year) * 12 + (to.month - from.month);
    if from.add_months(months) > to {
        months -= 1;
    }
    let base = from.add_months(months);
    (months / 12, months % 12, days_between(base, to))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn d(year: i64, month: i64, day: i64) -> Date {
        Date::new(year, month, day).unwrap_or_else(|| panic!("{year}-{month}-{day}"))
    }

    #[test]
    fn dates_are_checked_and_move_by_days_months_and_years() {
        assert!(Date::new(2024, 2, 29).is_some());
        assert!(Date::new(2026, 2, 29).is_none(), "2026 is no leap year");
        assert!(Date::new(1900, 2, 29).is_none(), "a century is not a leap year");
        assert!(Date::new(2000, 2, 29).is_some(), "but every 400th year is");
        assert!(Date::new(2026, 13, 1).is_none());
        assert!(Date::new(1600, 12, 31).is_none() && Date::new(30828, 1, 1).is_none(), "outside what Windows holds");
        assert_eq!(d(2026, 12, 31).add_days(1), d(2027, 1, 1));
        assert_eq!(d(2024, 2, 28).add_days(1), d(2024, 2, 29));
        assert_eq!(d(2026, 2, 28).add_days(1), d(2026, 3, 1));
        assert_eq!(d(2026, 1, 31).add_months(1), d(2026, 2, 28));
        assert_eq!(d(2024, 1, 31).add_months(1), d(2024, 2, 29));
        assert_eq!(d(2026, 3, 31).add_months(-1), d(2026, 2, 28));
        assert_eq!(d(2026, 12, 17).add_months(1), d(2027, 1, 17));
        assert_eq!(d(2026, 1, 17).add_months(-1), d(2025, 12, 17));
        assert_eq!(d(2024, 2, 29).add_years(1), d(2025, 2, 28));
        assert_eq!(d(2024, 2, 29).add_years(4), d(2028, 2, 29));
        assert_eq!(d(2026, 12, 17).weekday(), 4, "a Thursday");
        assert_eq!(d(2026, 12, 17).first_of_month(), d(2026, 12, 1));
        assert_eq!(d(2028, 2, 3).last_of_month(), d(2028, 2, 29));
    }

    #[test]
    fn the_earliest_and_latest_dates_hold() {
        assert_eq!(Date::MIN.add_days(-1), Date::MIN);
        assert_eq!(Date::MIN.add_months(-1), Date::MIN);
        assert_eq!(Date::MAX.add_days(1), Date::MAX);
        assert_eq!(Date::MAX.add_months(1), Date::MAX);
        assert_eq!(Date::MAX.add_years(i64::MAX / 24), Date::MAX, "no overflow");
        assert_eq!(Date::MIN.weekday(), MONDAY, "1 January 1601 was a Monday");
        assert_eq!(Date::MAX.weekday(), 5, "31 December 30827 is a Friday");
        // Their weeks and grids.
        assert_eq!(Weeks::ISO.number(Date::MIN), (1601, 1));
        assert_eq!(Weeks::US.start(Date::MIN), Date::MIN, "kept in the range");
        let grid = month_grid(1601, 1, SUNDAY);
        assert_eq!(grid[0], None, "31 December 1600 is not shown");
        assert_eq!(grid[1], Some(Date::MIN));
        let grid = month_grid(MAX_YEAR, 12, MONDAY);
        let last = grid.iter().rposition(|x| x.is_some()).unwrap();
        assert_eq!(grid[last], Some(Date::MAX));
        assert!(grid[last + 1..].iter().all(|x| x.is_none()));
    }

    #[test]
    fn iso_week_numbers_go_to_the_year_of_their_thursday() {
        let iso = Weeks::ISO;
        // 1 January in week 53 of the year before (2021, a Friday) ...
        assert_eq!(iso.number(d(2021, 1, 1)), (2020, 53));
        assert_eq!(iso.number(d(2021, 1, 3)), (2020, 53));
        assert_eq!(iso.number(d(2021, 1, 4)), (2021, 1));
        // ... in week 52 (2022, a Saturday; 2023, a Sunday) ...
        assert_eq!(iso.number(d(2022, 1, 1)), (2021, 52));
        assert_eq!(iso.number(d(2023, 1, 1)), (2022, 52));
        // ... or in week 1 (2026, a Thursday), and the last days of a
        // December in week 1 of the next year.
        assert_eq!(iso.number(d(2026, 1, 1)), (2026, 1));
        assert_eq!(iso.number(d(2024, 12, 30)), (2025, 1));
        assert_eq!(iso.number(d(2026, 12, 17)), (2026, 51));
        assert_eq!(iso.number(d(2026, 12, 31)), (2026, 53));
        assert_eq!(iso.number(d(2027, 1, 4)), (2027, 1));
        // A leap year starting on a Wednesday (2020) has 53 weeks; so does
        // one starting on a Thursday (2026); most have 52.
        assert_eq!(iso.in_year(2020), 53);
        assert_eq!(iso.in_year(2026), 53);
        assert_eq!(iso.in_year(2027), 52);
        assert_eq!(iso.in_year(2032), 53, "a leap year from Thursday");
        assert_eq!(iso.in_year(2004), 53, "a leap year from Thursday");
        assert_eq!(iso.in_year(2008), 52, "a leap year from Tuesday");
        // Every day of 400 years: Monday starts weeks, numbers go up by
        // one a week, and never past the year's count.
        let mut last = iso.number(d(2000, 1, 1));
        let mut day = d(2000, 1, 2);
        while day.year < 2400 {
            let now = iso.number(day);
            if day.weekday() == MONDAY {
                let expected = if last.1 == iso.in_year(last.0) { (last.0 + 1, 1) } else { (last.0, last.1 + 1) };
                assert_eq!(now, expected, "{day:?}");
            } else {
                assert_eq!(now, last, "{day:?}");
            }
            assert!((1..=53).contains(&now.1));
            last = now;
            day = day.add_days(1);
        }
    }

    #[test]
    fn us_weeks_start_on_sunday_and_week_one_holds_the_first_of_january() {
        let us = Weeks::US;
        assert_eq!(us.number(d(2026, 1, 1)), (2026, 1));
        assert_eq!(us.number(d(2026, 1, 3)), (2026, 1), "a Saturday: still week 1");
        assert_eq!(us.number(d(2026, 1, 4)), (2026, 2), "Sunday starts week 2");
        assert_eq!(us.number(d(2025, 12, 28)), (2026, 1), "the week holding 1 January is week 1 of the new year");
        assert_eq!(us.number(d(2026, 12, 26)), (2026, 52));
        assert_eq!(us.number(d(2026, 12, 27)), (2027, 1));
        assert_eq!(us.in_year(2026), 52);
        // 2016 starts on a Friday and is a leap year: 1 January's week and
        // 53 weeks.
        assert_eq!(us.in_year(2016), 53);
        assert_eq!(us.start(d(2026, 12, 17)), d(2026, 12, 13));
        assert_eq!(us.end(d(2026, 12, 17)), d(2026, 12, 19));
        assert_eq!(Weeks::ISO.start(d(2026, 12, 17)), d(2026, 12, 14));
        assert_eq!(Weeks::ISO.end(d(2026, 12, 20)), d(2026, 12, 20), "Sunday ends an ISO week");
        // The first full week: 2026 starts on a Thursday, so from Monday its
        // week 1 starts on the 5th, and 1 January is in 2025's last.
        let full = Weeks { first_day: MONDAY, rule: WeekRule::FirstFullWeek };
        assert_eq!(full.number(d(2026, 1, 5)), (2026, 1));
        assert_eq!(full.number(d(2026, 1, 4)), (2025, 52));
        assert_eq!(full.number(d(2024, 1, 1)), (2024, 1), "2024 starts on a Monday");
        assert_eq!(WeekRule::of_code(2), Some(WeekRule::FirstFourDays));
        assert_eq!(WeekRule::of_code(7), None);
        assert_eq!(WeekRule::FirstFullWeek.code(), 1);
    }

    #[test]
    fn a_month_is_laid_out_from_the_first_weekday() {
        // December 2026 starts on a Tuesday.
        let monday = month_grid(2026, 12, MONDAY);
        assert_eq!(monday[0], Some(d(2026, 11, 30)), "Monday 30 November");
        assert_eq!(monday[1], Some(d(2026, 12, 1)));
        assert_eq!(monday[41], Some(d(2027, 1, 10)));
        let sunday = month_grid(2026, 12, SUNDAY);
        assert_eq!(sunday[0], Some(d(2026, 11, 29)));
        assert_eq!(sunday[2], Some(d(2026, 12, 1)));
        let saturday = month_grid(2026, 12, SATURDAY);
        assert_eq!(saturday[3], Some(d(2026, 12, 1)));
        // A month that starts on the week's first day starts the grid:
        // February 2026 starts on a Sunday, and its 28 days fill exactly
        // four rows from Sunday.
        let feb = month_grid(2026, 2, SUNDAY);
        assert_eq!(feb[0], Some(d(2026, 2, 1)));
        assert_eq!(feb[27], Some(d(2026, 2, 28)));
        assert_eq!(feb[28], Some(d(2026, 3, 1)));
        // A 31-day month starting on the week's last day takes six rows.
        let aug = month_grid(2026, 8, SUNDAY);
        assert_eq!(d(2026, 8, 1).weekday(), SATURDAY);
        assert_eq!(aug[6], Some(d(2026, 8, 1)));
        assert_eq!(aug[36], Some(d(2026, 8, 31)), "in the sixth row");
        // Leap February.
        let feb = month_grid(2024, 2, MONDAY);
        assert!(feb.contains(&Some(d(2024, 2, 29))));
        // Every grid of 400 years: seven days a row from the first
        // weekday, the whole month in it.
        for first_day in [SUNDAY, MONDAY, SATURDAY] {
            for index in 0..4800 {
                let (year, month) = (2000 + index / 12, index % 12 + 1);
                let grid = month_grid(year, month, first_day);
                assert_eq!(grid[0].unwrap().weekday(), first_day);
                assert!(grid.windows(2).all(|w| w[1].unwrap().days() == w[0].unwrap().days() + 1));
                let first = grid.iter().position(|x| *x == Some(d(year, month, 1))).unwrap();
                assert!(first < 7, "the 1st in the first row");
                assert!(grid.contains(&Some(Date::new(year, month, 1).unwrap().last_of_month())));
            }
        }
        assert_eq!(weekday_order(MONDAY), [1, 2, 3, 4, 5, 6, 0]);
        assert_eq!(weekday_order(SATURDAY), [6, 0, 1, 2, 3, 4, 5]);
        assert!(is_weekend(0) && is_weekend(6) && !is_weekend(5));
    }

    #[test]
    fn distances_count_days_and_calendar_spans() {
        assert_eq!(days_between(d(2026, 12, 17), d(2026, 12, 24)), 7);
        assert_eq!(days_between(d(2026, 12, 17), d(2026, 11, 26)), -21);
        assert_eq!(days_between(d(2024, 2, 1), d(2024, 3, 1)), 29, "leap February");
        assert_eq!(days_between(d(2026, 1, 1), d(2027, 1, 1)), 365);
        assert_eq!(days_between(d(2028, 1, 1), d(2029, 1, 1)), 366);
        assert_eq!(span(d(2026, 12, 17), d(2026, 12, 17)), (0, 0, 0));
        assert_eq!(span(d(2026, 12, 17), d(2027, 1, 31)), (0, 1, 14));
        assert_eq!(span(d(2026, 1, 31), d(2026, 2, 28)), (0, 1, 0), "the end of February is a month on");
        assert_eq!(span(d(2026, 1, 31), d(2026, 3, 1)), (0, 1, 1));
        assert_eq!(span(d(2024, 2, 29), d(2025, 2, 28)), (1, 0, 0));
        assert_eq!(span(d(2026, 12, 17), d(2028, 3, 20)), (1, 3, 3));
        assert_eq!(span(d(2028, 3, 20), d(2026, 12, 17)), (1, 3, 3), "either way round");
        assert_eq!(span(Date::MIN, Date::MAX), (29226, 11, 30));
    }
}
