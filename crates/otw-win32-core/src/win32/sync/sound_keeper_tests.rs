//! One thread keeps the sound's time (#2929): counted on a pretend clock.

use super::*;

/// Forty threads asleep while sound plays for a second, each coming back
/// for its next sleep when the last ran out: how many sleeps were short
/// ones (looks under the process's lock), and the longest time without a
/// look.
fn a_second_of(threads: u32, parallel: bool) -> (u32, u64) {
    let mut state = SyncState::default();
    // (When each thread's sleep runs out; all go to sleep at 0.)
    let mut wakes: Vec<u64> = vec![0; threads as usize];
    let (mut looks, mut last_look, mut longest) = (0, 0, 0);
    for now in 0..1000u64 {
        for thread in 0..threads {
            if wakes[thread as usize] != now {
                continue;
            }
            if now > 0 {
                looks += 1;
                longest = longest.max(now - last_look);
                last_look = now;
            }
            // (The others' own waits end no sooner than the second.)
            wakes[thread as usize] = now + if keeps(&mut state, thread + 1, now, parallel) { LOOK_MS } else { 1000 };
        }
    }
    (looks, longest)
}

#[test]
fn with_a_cpu_each_one_thread_looks_every_three_milliseconds_and_the_others_sleep_on() {
    // (Each of the forty looked 333 times: 13,320 times under the lock.)
    assert_eq!(a_second_of(40, true), (333, LOOK_MS));
    assert_eq!(a_second_of(1, true), (333, LOOK_MS));
}

#[test]
fn threads_that_take_turns_all_sleep_the_short_sleep_as_before() {
    assert_eq!(a_second_of(40, false), (40 * 333, LOOK_MS));
    let mut state = SyncState::default();
    assert!(keeps(&mut state, 1, 0, false) && keeps(&mut state, 2, 0, false));
    assert_eq!(state.sound_keeper, None, "nobody is named: whoever is on the CPU sleeps for all");
}

#[test]
fn the_first_to_sleep_is_the_keeper_until_its_wait_ends() {
    let mut state = SyncState::default();
    assert!(keeps(&mut state, 7, 100, true));
    assert!(kept_by(&state, 7) && !kept_by(&state, 8));
    assert!(!keeps(&mut state, 8, 101, true), "another sleeps until it is woken");
    // It comes back sleep after sleep: its time is renewed.
    assert!(keeps(&mut state, 7, 103, true));
    assert!(!keeps(&mut state, 8, 100 + LEASE_MS + 1, true), "renewed at 103");
    // Another's wait ending changes nothing; its own leaves no keeper,
    // and says that another thread is to be woken.
    assert!(!leaves(&mut state, 8));
    assert!(kept_by(&state, 7));
    assert!(leaves(&mut state, 7));
    assert!(!leaves(&mut state, 7), "once");
    // The thread woken looks and, going back to sleep, keeps it.
    assert!(keeps(&mut state, 8, 104, true));
    assert!(kept_by(&state, 8));
    assert!(!keeps(&mut state, 7, 105, true));
}

#[test]
fn a_keeper_that_does_not_come_back_is_replaced_once_its_time_is_up() {
    let mut state = SyncState::default();
    assert!(keeps(&mut state, 7, 100, true));
    // (Ended in its wait: it never says that it left.)
    assert!(!keeps(&mut state, 8, 100 + LEASE_MS - 1, true));
    assert!(keeps(&mut state, 8, 100 + LEASE_MS, true));
    assert!(kept_by(&state, 8));
    assert!(!keeps(&mut state, 9, 100 + LEASE_MS + 1, true));
}
