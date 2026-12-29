//! Who is woken when input comes (#2272), on the host: the kernel's own
//! rules (`baremetal/src/desktop/wake_rules.rs`; the kernel crate itself
//! only builds for bare metal). The tests count wakes and sleeps, never
//! time.

#[allow(dead_code)]
#[path = "../baremetal/src/desktop/wake_rules.rs"]
mod wake_rules;

use wake_rules::{wakes_another, wakes_programs, Arrivals, FALLBACK_US};

/// (Which halted CPU it is: tests/baremetal_halted_cpus.rs.)
#[test]
fn whether_another_cpu_is_woken_for_the_desktop() {
    // (In an interrupt handler, sends of one write) of a busy CPU.
    let busy = [(true, true), (false, true), (false, false), (true, false)].map(|(handler, one)| wakes_another(false, handler, one));
    // Not from the handler with two-write sends (xAPIC): the tick is the
    // fallback.
    assert_eq!(busy, [true, true, true, false]);
    // A halted CPU's own idle loop runs the desktop.
    assert!([(true, true), (false, true), (false, false), (true, false)].iter().all(|&(handler, one)| !wakes_another(true, handler, one)));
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
    // 1000 steps of the desktop's, a mouse's report in every eighth
    // and an injected event in every hundredth.
    let wakes = (0..1000).filter(|step| wakes_programs(usize::from(step % 8 == 0),usize::from(step % 100 == 0))).count();
    // (125 with the mouse's, and the 5 injected ones that fall between.)
    assert_eq!(wakes, 130);
    assert!(!wakes_programs(0, 0) && wakes_programs(1, 0) && wakes_programs(0, 1));
    // The fallback is the timer tick.
    assert_eq!(FALLBACK_US, 1000);
}
