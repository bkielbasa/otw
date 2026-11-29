//! How a user likes the time and date written: a 24- or 12-hour clock and
//! the order of the date's parts. Kept as Windows keeps the region
//! settings' changes, in the user's `Control Panel\International`
//! (`iTime`, `sShortTime`, `sTimeFormat`, `iDate`, `sShortDate`), where
//! programs' GetLocaleInfo finds them too.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::registry;

const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// The order of a date's day, month and year.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DateOrder {
    /// 30/11/2026 (iDate 1).
    #[default]
    DayMonthYear,
    /// 11/30/2026 (iDate 0).
    MonthDayYear,
    /// 2026-11-30 (iDate 2).
    YearMonthDay,
}

pub const ORDERS: [DateOrder; 3] = [DateOrder::DayMonthYear, DateOrder::MonthDayYear, DateOrder::YearMonthDay];

impl DateOrder {
    /// The short date pattern (LOCALE_SSHORTDATE).
    pub fn pattern(self) -> &'static str {
        match self {
            Self::DayMonthYear => "dd/MM/yyyy",
            Self::MonthDayYear => "M/d/yyyy",
            Self::YearMonthDay => "yyyy-MM-dd",
        }
    }

    fn code(self) -> &'static str {
        match self {
            Self::MonthDayYear => "0",
            Self::DayMonthYear => "1",
            Self::YearMonthDay => "2",
        }
    }

    /// An example, for choosing.
    pub fn example(self) -> &'static str {
        match self {
            Self::DayMonthYear => "30/11/2026",
            Self::MonthDayYear => "11/30/2026",
            Self::YearMonthDay => "2026-11-30",
        }
    }
}

static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

thread_local! {
    static CACHE: std::cell::RefCell<Option<(u64, String, std::path::PathBuf, ClockFormat)>> = const { std::cell::RefCell::new(None) };
}

/// A user's clock and date format.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClockFormat {
    pub twelve_hour: bool,
    pub order: DateOrder,
}

fn international(hkcu: &str) -> String {
    format!("{hkcu}\\Control Panel\\International")
}

fn text(path: &str, value: &str) -> Option<String> {
    registry::query(path, value).map(|(_, data)| String::from_utf8_lossy(&data).into_owned())
}

impl ClockFormat {
    /// The user's (`hkcu`: their `HKEY_USERS\<SID>`); 24 hours, day first
    /// until they choose.
    pub fn load(hkcu: &str) -> Self {
        let key = international(hkcu);
        let twelve_hour = text(&key, "iTime").is_some_and(|v| v.trim() == "0");
        let order = match text(&key, "iDate").as_deref().map(str::trim) {
            Some("0") => DateOrder::MonthDayYear,
            Some("2") => DateOrder::YearMonthDay,
            _ => DateOrder::DayMonthYear,
        };
        Self { twelve_hour, order }
    }

    /// The user's, as `load` reads it, kept while it does not change (the
    /// taskbar asks every time it paints).
    pub fn of_user(hkcu: &str) -> Self {
        let generation = GENERATION.load(std::sync::atomic::Ordering::SeqCst);
        let drive = crate::win32::crt::drive_root();
        let cached = CACHE.with(|c| c.borrow().as_ref().filter(|(g, h, d, _)| *g == generation && h == hkcu && *d == drive).map(|e| e.3));
        if let Some(format) = cached {
            return format;
        }
        let format = Self::load(hkcu);
        CACHE.with(|c| *c.borrow_mut() = Some((generation, hkcu.to_string(), drive, format)));
        format
    }

    pub fn save(&self, hkcu: &str) {
        GENERATION.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let key = international(hkcu);
        let set = |name: &str, value: &str| registry::set(&key, name, 1, value.as_bytes());
        set("iTime", if self.twelve_hour { "0" } else { "1" });
        set("sShortTime", if self.twelve_hour { "h:mm tt" } else { "HH:mm" });
        set("sTimeFormat", if self.twelve_hour { "h:mm:ss tt" } else { "HH:mm:ss" });
        set("iDate", self.order.code());
        set("sShortDate", self.order.pattern());
        registry::flush();
    }

    /// "14:05" or "2:05 PM".
    pub fn time(&self, hour: i32, minute: i32) -> String {
        if self.twelve_hour {
            let (h, half) = twelve(hour);
            format!("{h}:{minute:02} {half}")
        } else {
            format!("{hour:02}:{minute:02}")
        }
    }

    /// "14:05:09" or "2:05:09 PM".
    pub fn time_seconds(&self, hour: i32, minute: i32, second: i32) -> String {
        if self.twelve_hour {
            let (h, half) = twelve(hour);
            format!("{h}:{minute:02}:{second:02} {half}")
        } else {
            format!("{hour:02}:{minute:02}:{second:02}")
        }
    }

    /// The taskbar's short date: "Mon 30 Nov", "Mon Nov 30" or "2026-11-30".
    pub fn taskbar_date(&self, weekday: usize, day: i32, month: usize, year: i32) -> String {
        let (wd, mon) = (&DAYS[weekday % 7][..3], &MONTHS[month % 12][..3]);
        match self.order {
            DateOrder::DayMonthYear => format!("{wd} {day} {mon}"),
            DateOrder::MonthDayYear => format!("{wd} {mon} {day}"),
            DateOrder::YearMonthDay => format!("{year}-{:02}-{day:02}", month % 12 + 1),
        }
    }

    /// The date in full: "Monday, 30 November 2026".
    pub fn long_date(&self, weekday: usize, day: i32, month: usize, year: i32) -> String {
        let (wd, mon) = (DAYS[weekday % 7], MONTHS[month % 12]);
        match self.order {
            DateOrder::MonthDayYear => format!("{wd}, {mon} {day}, {year}"),
            DateOrder::DayMonthYear => format!("{wd}, {day} {mon} {year}"),
            DateOrder::YearMonthDay => format!("{wd}, {year} {mon} {day}"),
        }
    }

    /// The short date: "30/11/2026", "11/30/2026" or "2026-11-30".
    pub fn short_date(&self, day: i32, month: i32, year: i32) -> String {
        match self.order {
            DateOrder::DayMonthYear => format!("{day:02}/{month:02}/{year}"),
            DateOrder::MonthDayYear => format!("{month}/{day}/{year}"),
            DateOrder::YearMonthDay => format!("{year}-{month:02}-{day:02}"),
        }
    }
}

fn twelve(hour: i32) -> (i32, &'static str) {
    let half = if hour < 12 { "AM" } else { "PM" };
    let h = match hour % 12 {
        0 => 12,
        h => h,
    };
    (h, half)
}

/// A value the user changed in their region settings, for GetLocaleInfo:
/// LOCALE_STIMEFORMAT, LOCALE_SSHORTTIME, LOCALE_ITIME, LOCALE_SSHORTDATE,
/// LOCALE_IDATE.
pub fn user_locale_value(hkcu: &str, lctype: u32) -> Option<String> {
    let name = match lctype {
        0x1003 => "sTimeFormat",
        0x79 => "sShortTime",
        0x23 => "iTime",
        0x1F => "sShortDate",
        0x21 => "iDate",
        _ => return None,
    };
    text(&international(hkcu), name).filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn clocks_of_24_and_12_hours() {
        let h24 = ClockFormat::default();
        assert_eq!(h24.time(9, 5), "09:05");
        assert_eq!(h24.time_seconds(23, 59, 1), "23:59:01");
        let h12 = ClockFormat { twelve_hour: true, ..ClockFormat::default() };
        assert_eq!(h12.time(0, 5), "12:05 AM");
        assert_eq!(h12.time(12, 0), "12:00 PM");
        assert_eq!(h12.time(15, 30), "3:30 PM");
        assert_eq!(h12.time_seconds(11, 59, 59), "11:59:59 AM");
    }

    #[test]
    fn dates_follow_the_order_chosen() {
        let mut f = ClockFormat::default();
        assert_eq!(f.taskbar_date(1, 30, 10, 2026), "Mon 30 Nov");
        assert_eq!(f.long_date(1, 30, 10, 2026), "Monday, 30 November 2026");
        assert_eq!(f.short_date(3, 4, 2026), "03/04/2026");
        f.order = DateOrder::MonthDayYear;
        assert_eq!(f.taskbar_date(1, 30, 10, 2026), "Mon Nov 30");
        assert_eq!(f.long_date(1, 30, 10, 2026), "Monday, November 30, 2026");
        f.order = DateOrder::YearMonthDay;
        assert_eq!(f.taskbar_date(1, 30, 10, 2026), "2026-11-30");
        assert_eq!(f.short_date(3, 4, 2026), "2026-04-03");
    }

    #[test]
    fn the_format_is_kept_as_region_settings() {
        let root = std::env::temp_dir().join(format!("otw-clockfmt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.clone()));
        let hkcu = "HKEY_USERS\\S-1-5-21-1-2-3-1001";
        assert_eq!(ClockFormat::load(hkcu), ClockFormat::default());
        assert_eq!(user_locale_value(hkcu, 0x1003), None);
        let chosen = ClockFormat { twelve_hour: true, order: DateOrder::YearMonthDay };
        chosen.save(hkcu);
        assert_eq!(ClockFormat::load(hkcu), chosen);
        assert_eq!(user_locale_value(hkcu, 0x1003).as_deref(), Some("h:mm:ss tt"));
        assert_eq!(user_locale_value(hkcu, 0x1F).as_deref(), Some("yyyy-MM-dd"));
        assert_eq!(user_locale_value(hkcu, 0x23).as_deref(), Some("0"));
        // Another user's stays as it was.
        assert_eq!(ClockFormat::load("HKEY_USERS\\S-1-5-21-1-2-3-1002"), ClockFormat::default());
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
