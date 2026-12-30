//! A part of a parallel job steps aside every millisecond (#2929).

use super::*;
use crate::vec::Vec;

#[test]
fn a_spell_is_over_after_a_millisecond_and_the_next_begins_then() {
    let mut spell = Spell::starting(5_000);
    assert!(!spell.over(5_000));
    assert!(!spell.over(5_999));
    assert!(spell.over(6_000));
    // From the step aside, not from the first spell's begin.
    assert!(!spell.over(6_999));
    assert!(spell.over(7_400));
    assert!(!spell.over(8_399));
    assert!(spell.over(8_400));
}

#[test]
fn a_clock_that_went_back_ends_no_spell() {
    let mut spell = Spell::starting(5_000);
    assert!(!spell.over(100));
    assert!(spell.over(6_000));
}

#[test]
fn on_a_host_nothing_steps_aside() {
    // (The host pre-empts; and no clock is read for it.)
    let mut spell = Spell::begin();
    assert!((0..1000).all(|_| !spell.step()));
}

/// The bare-metal kernel's processors while a draw's pixel stage runs on
/// all of them, as far as the thread that writes the sound goes
/// (`baremetal/src/sched.rs`: one queue of ready tasks, taken in order; a
/// task in kernel code keeps its processor until it gives way).
///
/// `cpus` workers shade parts of `part_us` each, all begun together, and
/// give way after each part or, with `spells`, every [`SPELL_US`]. The
/// sound's event is due every 10 ms. It is set by the look of a thread
/// that sleeps 3 ms at a time (the keeper), and the writer then writes
/// one period: each of the two needs a processor, which it gets when a
/// worker gives way, and the writer was woken behind the worker that gave
/// way to the keeper, so it runs at the next giving way. An event set
/// twice before the writer came is one event.
///
/// Returns the periods written in `draw_us` of drawing, out of those due.
fn written(part_us: u64, spells: bool, draw_us: u64) -> (u64, u64) {
    const PERIOD: u64 = 10_000;
    const LOOK: u64 = 3_000;
    let step = if spells { SPELL_US.min(part_us) } else { part_us };
    // The moments a processor is given up: all workers at once.
    let gives: Vec<u64> = (1..=draw_us / step).map(|i| i * step).collect();
    let (mut set, mut written) = (false, 0);
    let mut last_period = 0;
    let mut keeper_due = LOOK;
    let mut writer_ready_since: Option<u64> = None;
    for &t in &gives {
        // The writer, made ready at an earlier giving way, runs now.
        if writer_ready_since.is_some_and(|since| since < t) && set {
            set = false;
            written += 1;
            writer_ready_since = None;
        }
        // The keeper, its sleep over, looks: an event due is set.
        if keeper_due <= t {
            keeper_due = t + LOOK;
            let period = t / PERIOD;
            if period > last_period {
                last_period = period;
                if !set {
                    set = true;
                    writer_ready_since = Some(t);
                }
            }
        }
    }
    (written, draw_us / PERIOD)
}

#[test]
fn the_sound_s_writer_misses_periods_while_parts_are_long_and_none_with_spells() {
    // Parts of a millisecond or two: every period is written but the one
    // under way at the end.
    let (got, due) = written(2_000, false, 1_000_000);
    assert!(got >= due - 1, "{got} of {due}");
    // Parts of 6 ms: still every period, each up to 12 ms late.
    let (got, due) = written(6_000, false, 1_000_000);
    assert!(got >= due - 1, "{got} of {due}");
    // Parts longer than a period (a dear shader over a large view): the
    // writer comes once a part at most, and periods are lost: 82, 61, 39
    // and 24 of 100.
    for (part, most) in [(12_000, 82), (16_000, 61), (25_000, 39), (40_000, 24)] {
        let (got, due) = written(part, false, 1_000_000);
        assert_eq!((got, due), (most, 100), "parts of {part} us");
    }
    // The same parts in spells of a millisecond: none is lost.
    for part in [6_000, 12_000, 16_000, 40_000] {
        let (got, due) = written(part, true, 1_000_000);
        assert!(got >= due - 1, "parts of {part} us: {got} of {due}");
    }
}
