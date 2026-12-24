//! Where process and thread ids start, and the headless runner's first
//! program's id (#1931).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// KeePassXC's stale lock file named the pid it had last time; with ids
/// that started at one value every boot, its next start was given that
/// very pid and took the lock for another instance's. Each boot's ids
/// start at a value of their own: above the reserved range, a multiple
/// of 4, among a freshly booted Windows's ids, and spread over many
/// values for the seeds a boot can have.
#[test]
fn each_boot_starts_its_ids_at_a_value_of_its_own() {
    let starts: Vec<u32> = (0..2000u64).map(|seed| start_from(seed.wrapping_mul(0x1_0000_0001) ^ 1_700_000_000_000_000_000)).collect();
    for &start in &starts {
        assert_eq!(start % 4, 0);
        assert!((FIRST_ID..FIRST_ID + SPREAD * 4).contains(&start), "{start:#x}");
    }
    let mut distinct = starts.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert!(distinct.len() > 1800, "{} of 2000 seeds", distinct.len());
    // Seeds a nanosecond apart (two boots' clocks) start apart too.
    assert_ne!(start_from(1_000), start_from(1_001));
}

#[test]
fn ids_count_on_from_where_this_run_started() {
    let id = next_id();
    assert_eq!(id % 4, 0);
    assert!(id > base() && base() >= FIRST_ID);
    assert!(next_id() > id);
}

/// The first program a host process runs at the top is no longer always
/// process 1: an id from the counter, the same for every such program of
/// this run, given to nothing else.
#[test]
fn the_first_programs_id_is_one_of_the_runs_ids_and_nothing_elses() {
    let first = first_program();
    assert_eq!(first, first_program());
    assert_ne!(first, 1);
    assert_eq!(first % 4, 0);
    assert!(first > FIRST_ID);
    let ids: Vec<u32> = (0..200).map(|_| next_id()).collect();
    assert!(!ids.contains(&first));
    let thread = new_thread(first);
    assert_ne!(thread, first);
    assert_eq!(process_of(thread), Some(first));
    thread_ended(thread);
}
