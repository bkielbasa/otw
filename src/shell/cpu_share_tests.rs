#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

fn machine(busy: u64, total: u64) -> Option<MachineTimes> {
    Some(MachineTimes { busy, total })
}

#[test]
fn the_first_reading_has_no_shares() {
    let mut s = Sampler::default();
    let shares = s.sample(1_000_000, 2, machine(0, 2_000_000), BTreeMap::from([(8, 0)]));
    assert!(shares.processes.is_empty());
    assert_eq!(shares.busy, 0.0);
}

#[test]
fn shares_are_of_all_the_processors_time_in_the_interval() {
    let mut s = Sampler::default();
    s.sample(1_000_000, 2, machine(0, 2_000_000), BTreeMap::from([(8, 0)]));
    // A second later: process 8 used half a processor of two (25%); the
    // machine was busy 1 s of the 2 the processors had.
    let shares = s.sample(2_000_000, 2, machine(1_000_000, 4_000_000), BTreeMap::from([(8, 500_000), (12, 7)]));
    assert_eq!(shares.processes[&8], 25.0);
    assert_eq!(shares.processes[&12], 0.0, "new since the last reading");
    assert_eq!(shares.busy, 50.0);
    assert_eq!(shares.idle(), 50.0);
}

/// The laptop's case (#2005): the clock and the CPUs' ticks disagree on
/// how long the interval was. The process is measured against the same
/// ticks as the total, so it is never above it (before: 64% against a
/// total under 10%).
#[test]
fn a_process_is_never_above_the_total_whatever_the_clock_says() {
    let mut s = Sampler::default();
    s.sample(0, 8, machine(0, 0), BTreeMap::from([(0x1004, 0)]));
    // 8 CPUs counted 8,000 ticks (8 s of processor time); 640 ms were
    // busy, all of it Firefox's. The clock (read on another CPU) moved
    // only 125 ms: by the clock Firefox would be 64%.
    let shares = s.sample(125_000, 8, machine(640_000, 8_000_000), BTreeMap::from([(0x1004, 640_000)]));
    assert_eq!(shares.busy, 8.0);
    assert_eq!(shares.processes[&0x1004], 8.0);
    assert!(shares.processes[&0x1004] <= shares.busy);
}

#[test]
fn the_processes_system_and_idle_add_up_to_a_hundred() {
    let mut s = Sampler::default();
    let pids = |a, b, system| BTreeMap::from([(0x1004, a), (0x1008, b), (4, system)]);
    s.sample(0, 8, machine(1_000, 10_000), pids(0, 0, 0));
    // 8 CPUs over 1 s: 8,000,000 us; busy 2,400,000 = two programs and
    // the kernel's own work (System).
    let shares = s.sample(1_000_000, 8, machine(2_401_000, 8_010_000), pids(1_600_000, 400_000, 400_000));
    assert_eq!(shares.processes[&0x1004], 20.0);
    assert_eq!(shares.processes[&0x1008], 5.0);
    assert_eq!(shares.processes[&4], 5.0);
    assert_eq!(shares.busy, 30.0);
    let rows: f32 = shares.processes.values().sum::<f32>() + shares.idle();
    assert_eq!(rows, 100.0);
}

#[test]
fn a_reading_in_which_no_time_passed_keeps_the_last_figures() {
    let mut s = Sampler::default();
    s.sample(0, 4, machine(0, 0), BTreeMap::from([(8, 0)]));
    let first = s.sample(1_000_000, 4, machine(1_000_000, 4_000_000), BTreeMap::from([(8, 1_000_000)]));
    assert_eq!(first.processes[&8], 25.0);
    let again = s.sample(1_000_000, 4, machine(1_000_000, 4_000_000), BTreeMap::from([(8, 1_000_000)]));
    assert_eq!(again, first);
    // And the next interval is from the reading that counted.
    let next = s.sample(2_000_000, 4, machine(1_000_000, 8_000_000), BTreeMap::from([(8, 1_000_000)]));
    assert_eq!(next.processes[&8], 0.0);
    assert_eq!(next.busy, 0.0);
}

#[test]
fn without_counted_processor_time_the_clock_and_the_processors_count_make_the_interval() {
    let mut s = Sampler::default();
    s.sample(0, 2, None, BTreeMap::from([(8, 0), (12, 0)]));
    let shares = s.sample(1_000_000, 2, None, BTreeMap::from([(8, 500_000), (12, 1_000_000)]));
    assert_eq!(shares.processes[&8], 25.0);
    assert_eq!(shares.processes[&12], 50.0);
    assert_eq!(shares.busy, 75.0, "the processes' sum");
}
