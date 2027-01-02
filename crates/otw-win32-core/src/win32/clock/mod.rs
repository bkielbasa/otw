//! The machine's clock and calendar: the time (UTC) every program and the
//! shell read, setting it (the kernel keeps it, and the CMOS clock), the
//! time zone with its daylight saving rules (`zone`), and setting the
//! clock from the network (`sntp`).
//!
//! Times here are Unix microseconds (UTC) unless said otherwise; Windows'
//! own forms (FILETIME, SYSTEMTIME) convert at the API's edge.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub mod api;
pub mod calendar;
pub mod format;
pub mod holidays;
pub mod sntp;
pub mod zone;
pub mod zones_data;
pub mod zone_places;

pub use zone::Zone;

/// FILETIME ticks (100 ns) from 1601 to 1970.
pub const FILETIME_UNIX: i64 = 116_444_736_000_000_000;

/// When the machine started: the origin of the clocks that count from
/// then (GetTickCount, QueryPerformanceCounter, timeGetTime), the same
/// for every process, as on Windows. Programs compare these readings
/// across processes: Firefox stamps input events and vertical blanks in
/// one process and reads the stamps in another; with a clock per process,
/// a content process started later saw its parent's stamps tens of seconds
/// in the future (#79). Bare metal: the kernel's start. Linux: the first
/// reading, which every process of the run then shares.
pub fn boot() -> std::time::Instant {
    static BOOT: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    *BOOT.get_or_init(|| {
        let now = std::time::Instant::now();
        #[cfg(not(feature = "std"))]
        let now = now.checked_sub(std::time::Duration::from_micros(now.micros())).unwrap_or(now);
        now
    })
}

/// Milliseconds since the machine started ([`boot`]).
pub fn uptime_ms() -> u64 {
    uptime_us() / 1000
}

/// Microseconds since the machine started ([`boot`]): the performance
/// counter, at a million a second.
pub fn uptime_us() -> u64 {
    #[cfg(all(feature = "std", any(test, feature = "testing")))]
    return HELD_US.with(|h| h.get()).unwrap_or_else(|| boot().elapsed().as_micros() as u64) + PASSED_US.with(|p| p.get());
    #[cfg(not(all(feature = "std", any(test, feature = "testing"))))]
    (boot().elapsed().as_micros() as u64)
}

#[cfg(all(feature = "std", any(test, feature = "testing")))]
std::thread_local! {
    /// The time a test let pass on its own thread's clock ([`pass`]).
    static PASSED_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// A unit test lets `ms` milliseconds pass on the clocks that count from
/// the machine's start, for its own thread alone and without waiting. A
/// test of a time limit says so when the time is up, and makes the limit
/// longer than any real wait: with a limit of a few real milliseconds, a
/// test thread kept off the CPU that long (64 test threads on 20 cores)
/// was out of time before the step that was to come first (#878).
#[cfg(all(feature = "std", any(test, feature = "testing")))]
pub fn pass(ms: u64) {
    PASSED_US.with(|p| p.set(p.get() + ms * 1000));
}

#[cfg(all(feature = "std", any(test, feature = "testing")))]
std::thread_local! {
    /// Where a test held its own thread's uptime ([`hold_uptime`]).
    static HELD_US: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// A unit test holds the clocks that count from the machine's start for
/// its own thread: from now on they move only by [`pass`]. For a replay
/// whose steps are timed on that clock (a helper's script, the timers it
/// races): with the host's time going on beside it, a test thread kept off
/// the CPU (four test runs at once, 64 threads each) found several of the
/// script's steps and a timer due at once and handed them out in another
/// order than Windows did (#2108).
#[cfg(all(feature = "std", any(test, feature = "testing")))]
pub fn hold_uptime() {
    let now = uptime_us() - PASSED_US.with(|p| p.get());
    HELD_US.with(|h| h.set(Some(now)));
}

#[cfg(feature = "std")]
std::thread_local! {
    /// How far the clock was set from the host's (Linux: a program's
    /// SetSystemTime must not change the host's clock). Per thread, so
    /// tests running side by side keep their own.
    static OFFSET_US: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
}

#[cfg(all(feature = "std", any(test, feature = "testing")))]
std::thread_local! {
    /// The moment a unit test stopped its own thread's clock at ([`stop`]).
    static STOPPED_US: std::cell::Cell<Option<i64>> = const { std::cell::Cell::new(None) };
}

/// A unit test stops the clock ([`now_us`], and the local time made from
/// it) for its own thread: it stays at this moment, or where the test
/// sets it. For a test that compares two things made from the time, the
/// shell's two paints with the taskbar's clock: painted either side of
/// the minute's change, 44 pixels of the clock differed (#909).
#[cfg(all(feature = "std", any(test, feature = "testing")))]
pub fn stop() {
    let now = now_us();
    STOPPED_US.with(|s| s.set(Some(now)));
}

/// Now, in Unix microseconds (UTC).
pub fn now_us() -> i64 {
    #[cfg(all(feature = "std", any(test, feature = "testing")))]
    if let Some(at) = STOPPED_US.with(|s| s.get()) {
        return at;
    }
    let host = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_micros() as i64).unwrap_or(0);
    #[cfg(feature = "std")]
    return host + OFFSET_US.with(|o| o.get());
    #[cfg(not(feature = "std"))]
    host
}

/// Now, in Unix seconds (UTC).
pub fn now_secs() -> i64 {
    now_us().div_euclid(1_000_000)
}

/// Set the clock to `unix_us` (UTC). On bare metal the kernel keeps it
/// (and writes it to the CMOS clock); on Linux it is this thread's.
pub fn set_now_us(unix_us: i64) -> bool {
    #[cfg(feature = "std")]
    {
        // (A test's stopped clock is set where it stands.)
        #[cfg(any(test, feature = "testing"))]
        if STOPPED_US.with(|s| s.get()).is_some() {
            STOPPED_US.with(|s| s.set(Some(unix_us)));
            return true;
        }
        let host = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_micros() as i64).unwrap_or(0);
        OFFSET_US.with(|o| o.set(unix_us - host));
        true
    }
    #[cfg(not(feature = "std"))]
    {
        crate::platform::system().set_unix_time_us(unix_us.max(0) as u64)
    }
}

/// Now as a FILETIME (100 ns since 1601, UTC).
pub fn now_filetime() -> u64 {
    filetime_of_us(now_us())
}

pub fn filetime_of_us(unix_us: i64) -> u64 {
    (unix_us * 10 + FILETIME_UNIX).max(0) as u64
}

pub fn us_of_filetime(filetime: u64) -> i64 {
    (filetime as i64 - FILETIME_UNIX).div_euclid(10)
}

// ── The calendar ─────────────────────────────────────────────────────────

/// Days since 1970-01-01 of a civil date (Howard Hinnant's algorithm).
pub fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date (year, month 1-12, day 1-31) of days since 1970.
pub fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

pub fn is_leap(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

pub fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if is_leap(year) => 29,
        _ => 28,
    }
}

/// The weekday (0 Sunday) of days since 1970.
pub fn weekday(days: i64) -> i64 {
    (days + 4).rem_euclid(7)
}

/// A SYSTEMTIME: a date and time of day, in fields.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SystemTime {
    pub year: u16,
    pub month: u16,
    /// 0 Sunday.
    pub weekday: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub millis: u16,
}

impl SystemTime {
    /// The fields of Unix microseconds.
    pub fn of_us(unix_us: i64) -> Self {
        let millis_total = unix_us.div_euclid(1000);
        let secs = millis_total.div_euclid(1000);
        let days = secs.div_euclid(86_400);
        let of_day = secs.rem_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        Self {
            year: year.clamp(0, 65535) as u16,
            month: month as u16,
            weekday: weekday(days) as u16,
            day: day as u16,
            hour: (of_day / 3600) as u16,
            minute: (of_day % 3600 / 60) as u16,
            second: (of_day % 60) as u16,
            millis: millis_total.rem_euclid(1000) as u16,
        }
    }

    /// Unix microseconds of the fields (the weekday is not looked at), or
    /// None when they are no date (SystemTimeToFileTime's checks).
    pub fn to_us(&self) -> Option<i64> {
        let (year, month, day) = (self.year as i64, self.month as i64, self.day as i64);
        if !(1601..=30827).contains(&year) || !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
            return None;
        }
        if self.hour > 23 || self.minute > 59 || self.second > 59 || self.millis > 999 {
            return None;
        }
        let secs = days_from_civil(year, month, day) * 86_400 + self.hour as i64 * 3600 + self.minute as i64 * 60 + self.second as i64;
        Some(secs * 1_000_000 + self.millis as i64 * 1000)
    }

    pub fn from_bytes(bytes: &[u8]) -> Self {
        let f = |i: usize| bytes.get(i * 2..i * 2 + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
        Self { year: f(0), month: f(1), weekday: f(2), day: f(3), hour: f(4), minute: f(5), second: f(6), millis: f(7) }
    }

    pub fn to_bytes(&self) -> [u8; 16] {
        let mut out = [0u8; 16];
        for (i, v) in [self.year, self.month, self.weekday, self.day, self.hour, self.minute, self.second, self.millis].into_iter().enumerate() {
            out[i * 2..i * 2 + 2].copy_from_slice(&v.to_le_bytes());
        }
        out
    }
}

/// At start-up: the zones in the registry for programs that list them.
/// (The kernel then calls `sntp::step` every second.)
pub fn start() {
    zone::ensure_database();
    let _ = zone::current_bias_at(now_secs());
}

/// The machine's last observed `TimeZoneBias` in 100 ns units (lock-free).
pub fn cached_bias_100ns() -> i64 {
    zone::cached_bias_100ns()
}

/// Whether a unit test is running or pinned this thread's clock so
/// background wall-clock ticks leave `KUSER_SHARED_DATA` alone.
pub fn is_pinned() -> bool {
    #[cfg(all(feature = "std", any(test, feature = "testing")))]
    if STOPPED_US.with(|s| s.get().is_some()) || HELD_US.with(|h| h.get().is_some()) {
        return true;
    }
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return true;
    }
    false
}

/// The clocks `KUSER_SHARED_DATA` publishes (#2922), matching
/// `GetSystemTimeAsFileTime`, `QueryInterruptTime`, `GetTickCount64` and
/// `FileTimeToLocalFileTime`.
pub fn shared_clock() -> crate::kernel::shared_clock::SharedClockValues {
    let up_us = uptime_us();
    let unix_us = now_us();
    let system_time = filetime_of_us(unix_us);
    let bias_100ns = zone::current_bias_at(unix_us.div_euclid(1_000_000)) as i64 * 60 * 10_000_000;
    crate::kernel::shared_clock::SharedClockValues::of(up_us, system_time, bias_100ns).with_pinned(is_pinned())
}

/// The local time now, in the machine's time zone.
pub fn local_now() -> SystemTime {
    SystemTime::of_us(zone::to_local_us(&zone::current(), now_us()))
}

#[cfg(test)]
mod high_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// #909: a test's stopped clock stays where it is, however long the
    /// test takes, on its own thread only, and is set where it stands.
    #[test]
    fn a_tests_stopped_clock_stands_still_on_its_own_thread() {
        let before = now_us();
        stop();
        let at = now_us();
        assert!(at >= before);
        std::thread::sleep(std::time::Duration::from_millis(3));
        assert_eq!(now_us(), at);
        assert_eq!(local_now(), local_now());
        // Another thread's clock goes on.
        let other = std::thread::spawn(|| {
            let first = now_us();
            std::thread::sleep(std::time::Duration::from_millis(3));
            now_us() - first
        });
        assert!(other.join().unwrap() >= 3_000);
        // Set (SetSystemTime): there it stays.
        assert!(set_now_us(at + 60_000_000));
        std::thread::sleep(std::time::Duration::from_millis(3));
        assert_eq!(now_us(), at + 60_000_000);
    }

    /// #2108: a test's held uptime moves only as the test lets time pass,
    /// however long the host keeps the thread off the CPU, on its own
    /// thread only.
    #[test]
    fn a_tests_held_uptime_moves_only_as_time_is_let_pass() {
        pass(5);
        let before = uptime_us();
        hold_uptime();
        let at = uptime_us();
        assert!(at >= before);
        std::thread::sleep(std::time::Duration::from_millis(3));
        assert_eq!(uptime_us(), at);
        pass(7);
        assert_eq!(uptime_us(), at + 7_000);
        assert_eq!(uptime_ms(), (at + 7_000) / 1000);
        let other = std::thread::spawn(|| {
            let first = uptime_us();
            std::thread::sleep(std::time::Duration::from_millis(3));
            uptime_us() - first
        });
        assert!(other.join().unwrap() >= 3_000);
    }

    #[test]
    fn the_calendar_goes_both_ways() {
        for days in [-719_468i64, -1, 0, 1, 11_016, 20_000, 20_513, 2_932_896] {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days);
        }
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(days_from_civil(2024, 2, 29)), (2024, 2, 29));
        assert_eq!(weekday(0), 4, "1970-01-01 was a Thursday");
        assert_eq!(days_in_month(2100, 2), 28);
        assert_eq!(days_in_month(2000, 2), 29);
    }

    #[test]
    fn systemtime_fields_round_trip() {
        let t = SystemTime { year: 2026, month: 11, weekday: 0, day: 29, hour: 13, minute: 5, second: 7, millis: 250 };
        let us = t.to_us().unwrap();
        assert_eq!(SystemTime::of_us(us), t);
        assert_eq!(SystemTime::from_bytes(&t.to_bytes()), t);
        assert!(SystemTime { month: 2, day: 30, ..t }.to_us().is_none());
        assert!(SystemTime { hour: 24, ..t }.to_us().is_none());
        assert_eq!(us_of_filetime(filetime_of_us(us)), us);
        assert_eq!(filetime_of_us(0), FILETIME_UNIX as u64);
    }

    #[test]
    fn the_clock_can_be_set() {
        let before = now_us();
        assert!(set_now_us(before - 3_600_000_000));
        let after = now_us();
        assert!((before - 3_600_000_000..before - 3_590_000_000).contains(&after));
        set_now_us(before);
        assert!(now_us() >= before);
    }
}
