//! Who is woken when input comes (#2272), on the host: the kernel's own
//! rules (`baremetal/src/desktop/wake_rules.rs`; the kernel crate itself
//! only builds for bare metal). The tests count wakes and sleeps, never
//! time.

#[allow(dead_code)]
#[path = "../baremetal/src/desktop/wake_rules.rs"]
mod wake_rules;

use wake_rules::{cpu_to_wake, wakes_programs, Arrivals, FALLBACK_US};

#[test]
fn the_cpu_woken_for_the_desktop() {
    // (halted CPUs, this CPU, in an interrupt handler, one-write sends)
    // -> the CPU sent a wake.
    let cases: [(u64, usize, bool, bool, Option<usize>); 12] = [
        // This CPU was halted: its own idle loop runs the desktop.
        (0b0001, 0, true, true, None),
        (0b1111, 0, true, true, None),
        (0b1111, 2, false, true, None),
        // This CPU is busy: the lowest other halted one.
        (0b1110, 0, true, true, Some(1)),
        (0b1000, 0, true, true, Some(3)),
        (0b1011, 2, false, true, Some(0)),
        (0b1011, 2, false, false, Some(0)),
        (1 << 63, 0, false, true, Some(63)),
        // No CPU is halted: all are busy, the next task switch finds it.
        (0, 0, true, true, None),
        (0, 5, false, false, None),
        // From an interrupt handler with two-write sends (xAPIC): none,
        // the tick is the fallback.
        (0b1110, 0, true, false, None),
        // A CPU past the halted set's 64 bits is not in it.
        (0b0110, 70, false, true, Some(1)),
    ];
    for (halted, this_cpu, in_interrupt, one_write, expected) in cases {
        assert_eq!(cpu_to_wake(halted, this_cpu, in_interrupt, one_write), expected, "halted {halted:#b} on CPU {this_cpu}");
    }
}

#[test]
fn every_input_wakes_at_most_one_cpu_and_never_its_own() {
    // Every set of halted CPUs of an 8-CPU machine, an interrupt on each.
    let (mut sent, mut own_idle, mut none_idle) = (0u32, 0u32, 0u32);
    for halted in 0u64..256 {
        for cpu in 0..8usize {
            match cpu_to_wake(halted, cpu, true, true) {
                Some(target) => {
                    sent += 1;
                    assert_ne!(target, cpu);
                    assert!(halted & 1 << target != 0, "a CPU that is not halted woken");
                }
                None if halted & 1 << cpu != 0 => own_idle += 1,
                None => {
                    none_idle += 1;
                    assert_eq!(halted & !(1 << cpu), 0);
                }
            }
            // xAPIC: never from the handler; from a task the same CPU as
            // with one-write sends.
            assert_eq!(cpu_to_wake(halted, cpu, true, false), None);
            assert_eq!(cpu_to_wake(halted, cpu, false, false), cpu_to_wake(halted, cpu, true, true));
        }
    }
    // Of the 2048 cases: this CPU halted in half; busy with no other
    // halted in 8 (one per CPU); a wake sent in the rest.
    assert_eq!((own_idle, none_idle, sent), (1024, 8, 1016));
}

#[test]
fn a_program_sleeps_only_while_no_input_was_routed() {
    let arrivals = Arrivals::new();
    // A modal loop over 100 rounds; the desktop routes input in every
    // fourth, between the loop's look at the count and its sleep.
    let (mut sleeps, mut woken) = (0, 0);
    for round in 0..100 {
        let seen = arrivals.seen();
        if round % 4 == 0 {
            assert_eq!(arrivals.arrived(), seen.wrapping_add(1));
        }
        if arrivals.still(seen) {
            sleeps += 1;
        } else {
            woken += 1;
        }
    }
    assert_eq!((sleeps, woken), (75, 25));
    assert_eq!(arrivals.seen(), 25);
    assert_eq!(arrivals.word().load(std::sync::atomic::Ordering::SeqCst), 25);
    // Routed before the look: the loop has taken it already, and sleeps.
    arrivals.arrived();
    let seen = arrivals.seen();
    assert!(arrivals.still(seen));
}

#[test]
fn only_a_step_that_routed_input_wakes_the_programs() {
    // 1000 steps of the desktop's, a mouse packet (4 bytes) in every
    // eighth and an injected event in every hundredth.
    let wakes = (0..1000).filter(|step| wakes_programs(if step % 8 == 0 { 4 } else { 0 }, usize::from(step % 100 == 0))).count();
    // (125 with the mouse's, and the 5 injected ones that fall between.)
    assert_eq!(wakes, 130);
    assert!(!wakes_programs(0, 0) && wakes_programs(1, 0) && wakes_programs(0, 1));
    // The fallback is the timer tick.
    assert_eq!(FALLBACK_US, 1000);
}
