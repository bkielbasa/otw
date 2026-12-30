//! An event-driven client's event keeps the device's periods, however
//! late the looks that set it come (#2929). A pretend clock; no sound.

use super::{due, lateness, set_at};

/// What a program hears that writes one device period (480 frames at
/// 48 kHz) at each event, as SDL's WASAPI output does (Shotcut 26.11:
/// `GetBuffer(480)` after every event, measured in the test runner),
/// looked at every `step_us` for `seconds`, the event counted as set at
/// `at(last, now)`: the events set, and the frames of silence played for
/// want of any after the first tenth of a second.
fn heard(step_us: u64, seconds: u64, at: fn(u64, u64) -> u64) -> (u64, u64) {
    let (mut signalled, mut events, mut queued, mut silence) = (0u64, 0u64, 0u64, 0u64);
    // (The clock starts anywhere.)
    let start = 7_001;
    let mut last = start;
    let mut now = start;
    while now < start + seconds * 1_000_000 {
        // The device takes 48 frames a millisecond, written or not.
        let wanted = (now - start) * 48 / 1000 - (last - start) * 48 / 1000;
        let taken = wanted.min(queued);
        queued -= taken;
        if now - start >= 100_000 {
            silence += wanted - taken;
        }
        last = now;
        if due(signalled, now) {
            signalled = at(signalled, now);
            events += 1;
            queued += 480;
        }
        now += step_us;
    }
    (events, silence)
}

#[test]
fn a_look_every_three_milliseconds_sets_a_hundred_events_a_second_and_leaves_no_gap() {
    // (Counted from the look, as it was: every period 12 ms long, the
    // sound at five sixths of its speed and a gap in each period.)
    let (events, silence) = heard(3_000, 10, |_, now| now);
    assert_eq!(events, 834);
    assert!(silence > 70_000, "{silence}");
    assert_eq!(heard(3_000, 10, set_at), (1000, 0));
    // Whatever the looks' step below a period.
    for step in [1_000, 2_500, 3_300, 7_000, 9_999] {
        assert_eq!(heard(step, 10, set_at), (1000, 0), "a look every {step} us");
    }
}

#[test]
fn looks_further_apart_than_a_period_lose_periods_and_make_no_burst() {
    // A look every 25 ms: one event each, not two or three at once to
    // make up (an event set twice wakes once).
    let (events, _) = heard(25_000, 10, set_at);
    assert_eq!(events, 400);
}

#[test]
fn the_event_counts_as_set_at_its_periods_begin() {
    assert_eq!(set_at(0, 0), 1, "set once: never 0, which is 'not yet'");
    assert_eq!(set_at(0, 5_000), 5_000);
    assert_eq!(set_at(5_000, 15_000), 15_000);
    assert_eq!(set_at(5_000, 17_900), 15_000, "the look came 2.9 ms late: the next is due 7.1 ms later");
    assert!(!due(15_000, 24_999) && due(15_000, 25_000));
    assert_eq!(set_at(5_000, 47_000), 45_000, "three periods nobody looked in are lost");
}

#[test]
fn what_a_client_wrote_is_counted_by_its_length() {
    // A device period at 48 kHz and at 44.1 kHz: 10 ms.
    assert_eq!(super::length_us(480, 48_000), 10_000);
    assert_eq!(super::length_us(441, 44_100), 10_000);
    assert_eq!(super::length_us(48_000 * 7, 48_000), 7_000_000);
    assert_eq!(super::length_us(480, 0), 480_000_000, "no rate: not a division by zero");
}

#[test]
fn how_late_a_look_came_is_counted_for_the_profiler() {
    assert_eq!(lateness(0, 5_000), None, "its first setting");
    assert_eq!(lateness(5_000, 15_000), Some((0, 0)));
    assert_eq!(lateness(5_000, 17_900), Some((2_900, 0)));
    assert_eq!(lateness(5_000, 47_000), Some((2_000, 3)));
}
