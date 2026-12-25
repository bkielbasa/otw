//! The desktop's task woken by input and by a program's drawing, and the
//! programs waiting for input woken by the desktop (#2272); the rules are
//! `wake_rules`'. The desktop sleeps on a `sched::Waker` (an interrupt
//! handler may wake it: no lock is taken), the programs on a word the
//! desktop counts routed input in (`sched::wait_on`).

use core::sync::atomic::{AtomicBool, Ordering};

use super::wake_rules::{self, Arrivals, FALLBACK_US};

static DESKTOP: crate::sched::Waker = crate::sched::Waker::new();
static ARRIVALS: Arrivals = Arrivals::new();
/// Whether programs' changes are asked for yet (`sleep_desktop` asks).
static ASKED: AtomicBool = AtomicBool::new(false);

/// Something for the desktop came: its task is due now, and an idle CPU
/// is told to run it. `in_interrupt`: from an interrupt handler (the
/// keyboard's and mouse's); else from a task (the USB controller's, a
/// program's).
pub fn input(in_interrupt: bool) {
    DESKTOP.wake();
    #[cfg(target_arch = "x86_64")]
    let one_write = crate::apic::x2apic();
    #[cfg(not(target_arch = "x86_64"))]
    let one_write = true;
    crate::sched::wake_halted(|halted, cpu| wake_rules::cpu_to_wake(halted, cpu, in_interrupt, one_write));
}

/// A program changed what it shows, the first time since the desktop
/// looked (`otw_vm::win32::published`): on the program's thread.
fn program_changed() {
    input(false);
}

/// The end of the desktop's step: sleep until input comes or a program
/// draws, a millisecond at most (other tasks run), not holding a
/// program's subsystem lock meanwhile. Only the desktop's task calls it.
pub fn sleep_desktop() {
    if !ASKED.swap(true, Ordering::SeqCst) {
        otw_vm::win32::published::set_on_change(program_changed);
    }
    otw_vm::kernel::lock::unlocked(|| {
        DESKTOP.sleep(FALLBACK_US);
    });
}

/// The desktop's step read `bytes` inputs and took `injected` from
/// programs: those waiting for input (`sleep_program`) look now.
pub fn routed(bytes: usize, injected: usize) {
    if wake_rules::wakes_programs(bytes, injected) {
        ARRIVALS.arrived();
        crate::sched::wake(ARRIVALS.word(), true);
    }
}

/// A program waits for input (a window being moved, a menu's loop): until
/// the desktop routes some, a millisecond at most, without the program's
/// lock.
pub fn sleep_program() {
    let seen = ARRIVALS.seen();
    otw_vm::kernel::lock::unlocked(|| {
        // (Giving the lock up may have taken a while: look again.)
        if ARRIVALS.still(seen) {
            crate::sched::wait_on(ARRIVALS.word(), seen, FALLBACK_US);
        }
    });
}
