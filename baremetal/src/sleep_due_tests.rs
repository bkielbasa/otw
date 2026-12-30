use super::*;

#[test]
fn the_earliest_time_of_the_sleepers_is_kept() {
    let earliest = Earliest::new();
    assert_eq!(earliest.get(), None);
    earliest.add(700);
    earliest.add(300);
    earliest.add(900);
    assert_eq!(earliest.get(), Some(300));
    // A look took the one due at 300 off the list.
    earliest.set(Some(700));
    assert_eq!(earliest.get(), Some(700));
    earliest.set(None);
    assert_eq!(earliest.get(), None);
}

#[test]
fn a_tick_claims_a_time_that_has_passed_and_only_once() {
    let earliest = Earliest::new();
    assert!(!earliest.claim(u64::MAX - 1), "no sleeper: never");
    earliest.add(500);
    assert!(!earliest.claim(499), "not due yet");
    assert_eq!(earliest.get(), Some(500), "and left for the next tick");
    assert!(earliest.claim(500), "due");
    assert!(!earliest.claim(500), "the other CPUs' ticks at the same instant go on");
    assert!(!earliest.claim(9_000));
    // The look that follows the claim writes what is left; a sleeper that
    // joins before it is seen at once.
    earliest.add(400);
    assert!(earliest.claim(9_000));
    earliest.set(Some(9_500));
    assert!(!earliest.claim(9_499));
    assert!(earliest.claim(9_500));
}

#[test]
fn a_wait_without_an_end_is_never_due() {
    let earliest = Earliest::new();
    // (`now + timeout` saturates for a wait with no time limit.)
    earliest.add(u64::MAX);
    assert!(!earliest.claim(u64::MAX - 1));
}

#[test]
fn a_tick_in_program_code_gives_way_for_a_queued_task_or_a_due_sleeper() {
    let earliest = Earliest::new();
    let no = || false;
    assert!(!tick_gives_way(false, false, no, &earliest, 100), "nothing queued, nobody asleep: the program goes on");
    assert!(tick_gives_way(true, false, no, &earliest, 100), "a task waits for the CPU");
    earliest.add(150);
    assert!(!tick_gives_way(false, false, no, &earliest, 149), "the sleeper is not due");
    assert!(tick_gives_way(false, false, no, &earliest, 150), "its time is up (#3008)");
    assert!(!tick_gives_way(false, false, no, &earliest, 150), "one CPU was enough");
    assert!(tick_gives_way(false, false, || true, &earliest, 0), "an interrupt handler made a sleeper due");
}

#[test]
fn a_queued_task_leaves_the_sleeper_to_the_look_that_follows() {
    let earliest = Earliest::new();
    earliest.add(150);
    let asked = core::cell::Cell::new(false);
    let made_due = || {
        asked.set(true);
        true
    };
    assert!(tick_gives_way(true, false, made_due, &earliest, 200));
    assert!(!asked.get(), "the mark stays for the look");
    assert_eq!(earliest.get(), Some(150), "and so does the time");
}

#[test]
fn with_a_cpu_idle_the_busy_ones_go_on() {
    let earliest = Earliest::new();
    earliest.add(150);
    let asked = core::cell::Cell::new(false);
    let made_due = || {
        asked.set(true);
        true
    };
    assert!(!tick_gives_way(false, true, made_due, &earliest, 200), "the idle CPU looks at its own tick");
    assert!(!asked.get());
    assert_eq!(earliest.get(), Some(150));
    assert!(tick_gives_way(true, true, || false, &earliest, 200), "a queued task is another matter");
}
