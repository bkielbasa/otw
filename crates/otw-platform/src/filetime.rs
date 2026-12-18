//! Files' times as Windows and NTFS keep them (a FILETIME): 100 ns
//! intervals since 1601-01-01 (UTC). The bare-metal kernel's drives give
//! and take them so (`FileInfo`, `System::set_times`), so a time set to
//! the 100 ns reads back the same where the file system keeps it (#778).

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

    #[test]
    fn a_time_not_known_is_another() {
        assert_eq!(or(0, 7), 7);
        assert_eq!(or(5, 7), 5);
    }
}
