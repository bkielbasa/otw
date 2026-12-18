//! Files' times as Windows and NTFS keep them (a FILETIME): 100 ns
//! intervals since 1601-01-01 (UTC). The bare-metal kernel's drives give
//! and take them so (`FileInfo`, `System::set_times`), so a time set to
//! the 100 ns reads back the same where the file system keeps it (#778).
//!
//! [`Time`] is the bare-metal platform's `SystemTime`: a FILETIME, as
//! Rust's own `SystemTime` is on Windows, so a time from 1601 on is held
//! (#784): one before 1970 is set on a drive and read back as it was,
//! not refused or turned into 1970.

use core::time::Duration;

/// 1970-01-01 as a FILETIME.
pub const UNIX_EPOCH: u64 = 116_444_736_000_000_000;

/// FILETIME units in a second.
pub const PER_SECOND: u64 = 10_000_000;

/// The time `since` 1970 as a FILETIME (its nanoseconds to the 100 ns
/// below them).
pub fn from_unix(since: Duration) -> u64 {
    UNIX_EPOCH
        .saturating_add(since.as_secs().saturating_mul(PER_SECOND))
        .saturating_add(u64::from(since.subsec_nanos() / 100))
}

/// Unix seconds as a FILETIME.
pub fn from_unix_seconds(seconds: u64) -> u64 {
    from_unix(Duration::from_secs(seconds))
}

/// Unix milliseconds as a FILETIME.
pub fn from_unix_ms(ms: u64) -> u64 {
    from_unix(Duration::from_millis(ms))
}

/// Unix microseconds as a FILETIME.
pub fn from_unix_us(us: u64) -> u64 {
    from_unix(Duration::from_micros(us))
}

/// How long after 1970 a FILETIME is (None for one before).
pub fn since_unix(filetime: u64) -> Option<Duration> {
    let after = filetime.checked_sub(UNIX_EPOCH)?;
    Some(Duration::new(after / PER_SECOND, (after % PER_SECOND) as u32 * 100))
}

/// A FILETIME, or `otherwise` for 0 (a time not known).
pub fn or(filetime: u64, otherwise: u64) -> u64 {
    if filetime == 0 { otherwise } else { filetime }
}

/// A point in time as a FILETIME (100 ns since 1601-01-01 UTC): the
/// bare-metal platform's `SystemTime` (`time::SystemTime` without std).
/// Its interface is std's; a time before 1970 is as good as one after
/// (`checked_sub` from `UNIX_EPOCH` goes back to 1601, `duration_since`
/// says how far before a later time it is), and parts of a second below
/// 100 ns are dropped, as on Windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Time(u64);

/// How far a time is before the one it was measured from
/// (`Time::duration_since`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeError(Duration);

impl TimeError {
    pub fn duration(&self) -> Duration {
        self.0
    }
}

impl core::fmt::Display for TimeError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "second time provided was later than self")
    }
}

/// A span in FILETIME units (its nanoseconds to the 100 ns below them);
/// None past what a FILETIME holds.
fn units(span: Duration) -> Option<u64> {
    u64::try_from(span.as_nanos() / 100).ok()
}

/// FILETIME units as a span.
fn span(units: u64) -> Duration {
    Duration::new(units / PER_SECOND, (units % PER_SECOND) as u32 * 100)
}

impl Time {
    /// 1970-01-01 00:00 UTC.
    pub const UNIX_EPOCH: Time = Time(UNIX_EPOCH);

    /// The time a FILETIME names.
    pub const fn from_filetime(filetime: u64) -> Time {
        Time(filetime)
    }
    /// The time as a FILETIME (100 ns since 1601).
    pub const fn filetime(&self) -> u64 {
        self.0
    }
    /// How long after `earlier` this is; how long before it, as the
    /// error, if it is earlier.
    pub fn duration_since(&self, earlier: Time) -> Result<Duration, TimeError> {
        match self.0.checked_sub(earlier.0) {
            Some(after) => Ok(span(after)),
            None => Err(TimeError(span(earlier.0 - self.0))),
        }
    }
    /// None past 60056 (what a FILETIME holds).
    pub fn checked_add(&self, d: Duration) -> Option<Time> {
        self.0.checked_add(units(d)?).map(Time)
    }
    /// None before 1601 (what a FILETIME holds).
    pub fn checked_sub(&self, d: Duration) -> Option<Time> {
        self.0.checked_sub(units(d)?).map(Time)
    }
}

/// The system's clock.
#[cfg(not(feature = "std"))]
impl Time {
    pub fn now() -> Time {
        Time(from_unix_us(crate::bare::system().unix_time_us()))
    }
    pub fn elapsed(&self) -> Result<Duration, TimeError> {
        Time::now().duration_since(*self)
    }
}

impl core::ops::Add<Duration> for Time {
    type Output = Time;
    fn add(self, d: Duration) -> Time {
        self.checked_add(d).expect("overflow when adding duration to instant")
    }
}

impl core::ops::Sub<Duration> for Time {
    type Output = Time;
    /// (1601 at the earliest.)
    fn sub(self, d: Duration) -> Time {
        self.checked_sub(d).unwrap_or(Time(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_times_and_filetimes_turn_into_each_other_to_the_100_ns() {
        // 2012-06-15 12:34:57.5555555 UTC.
        let filetime = 0x01cd4af345131800 + PER_SECOND + 5_555_555;
        let since = since_unix(filetime).unwrap();
        assert_eq!((since.as_secs(), since.subsec_nanos()), (1_339_763_697, 555_555_500));
        assert_eq!(from_unix(since), filetime, "nothing lost");
        // Nanoseconds below the 100 ns go.
        assert_eq!(from_unix(since + Duration::from_nanos(99)), filetime);
        assert_eq!(from_unix_seconds(1_339_763_697), filetime - 5_555_555);
        assert_eq!(from_unix_ms(1_339_763_697_555), filetime - 5_555);
        assert_eq!(from_unix_us(1_339_763_697_555_555), filetime - 5);
        assert_eq!(from_unix_seconds(0), UNIX_EPOCH);
        assert_eq!(since_unix(UNIX_EPOCH), Some(Duration::ZERO));
    }

    #[test]
    fn a_filetime_before_1970_has_no_unix_time() {
        assert_eq!(since_unix(UNIX_EPOCH - 1), None);
        assert_eq!(since_unix(0), None);
        assert_eq!(from_unix(Duration::MAX), u64::MAX, "saturated, not wrapped");
    }

    /// 1965-06-15 12:00:00.1234567 UTC, the time the ATTRIB guest sets
    /// (#784).
    const Y1965: u64 = 0x0198_990b_3a63_7687;

    #[test]
    fn a_time_before_1970_is_held_to_the_100_ns() {
        // As kernel32's SetFileTime makes one from a FILETIME: back from
        // 1970.
        let before = span(UNIX_EPOCH - Y1965);
        let time = Time::UNIX_EPOCH.checked_sub(before).expect("1965 is a time");
        assert_eq!(time.filetime(), Y1965, "nothing lost");
        assert_eq!(Time::from_filetime(Y1965), time);
        // And back to a FILETIME as metadata_times reads it.
        let error = time.duration_since(Time::UNIX_EPOCH).unwrap_err();
        assert_eq!(error.duration(), before);
        assert_eq!(UNIX_EPOCH - units(error.duration()).unwrap(), Y1965);
        assert_eq!(Time::UNIX_EPOCH.duration_since(time), Ok(before));
        assert!(time < Time::UNIX_EPOCH);
        assert_eq!(time + before, Time::UNIX_EPOCH);
    }

    #[test]
    fn a_time_goes_back_to_1601_and_no_further() {
        let first = Time::UNIX_EPOCH.checked_sub(span(UNIX_EPOCH - 1)).unwrap();
        assert_eq!(first.filetime(), 1, "1601-01-01 00:00:00.0000001");
        assert_eq!(Time::UNIX_EPOCH.checked_sub(span(UNIX_EPOCH)), Some(Time::from_filetime(0)));
        assert_eq!(Time::UNIX_EPOCH.checked_sub(span(UNIX_EPOCH + 1)), None, "before 1601");
        assert_eq!(first - Duration::from_secs(1), Time::from_filetime(0), "saturated at 1601");
        assert_eq!(Time::from_filetime(u64::MAX).checked_add(Duration::from_nanos(100)), None);
        assert_eq!(Time::UNIX_EPOCH.checked_add(Duration::MAX), None);
    }

    #[test]
    fn times_after_1970_are_as_before() {
        // 2012-06-15 12:34:57.5555555 UTC.
        let filetime = 0x01cd4af345131800 + PER_SECOND + 5_555_555;
        let time = Time::UNIX_EPOCH + since_unix(filetime).unwrap();
        assert_eq!(time.filetime(), filetime);
        assert_eq!(time.duration_since(Time::UNIX_EPOCH), Ok(since_unix(filetime).unwrap()));
        // Below 100 ns: dropped, as on Windows.
        assert_eq!(time.checked_add(Duration::from_nanos(99)), Some(time));
        assert_eq!(time.checked_add(Duration::from_nanos(100)).unwrap().filetime(), filetime + 1);
        assert_eq!(time.checked_sub(Duration::from_secs(1)).unwrap().filetime(), filetime - PER_SECOND);
    }

    #[test]
    fn a_time_not_known_is_another() {
        assert_eq!(or(0, 7), 7);
        assert_eq!(or(5, 7), 5);
    }
}
