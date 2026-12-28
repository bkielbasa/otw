//! Who is woken when input comes or a program draws (#2272), as rules
//! without the kernel around them (tested on the host). The desktop's
//! step and a program's modal loop used to sleep a millisecond and look:
//! a pointer report waited for the timer tick twice on its way to the
//! window. Now the keyboard's or mouse's interrupt, the USB task's report,
//! input a program makes (SendInput), a low-level hook's answer and a
//! program's first change since the last frame make the desktop's
//! task due at once, and the desktop wakes the programs that wait for
//! input once it has routed some. The millisecond stays as the longest
//! either sleeps: a wake lost costs what every wake cost before.

use core::sync::atomic::{AtomicU32, Ordering};

/// The longest the desktop's step and a program's wait for input sleep,
/// microseconds: the timer tick, the fallback.
pub const FALLBACK_US: u64 = 1000;

/// A sleeping task was made due on CPU `this_cpu`, from an interrupt
/// handler or not; `halted` has a bit for each CPU halted for want of
/// work. Which halted CPU, if any, is sent a wake so that it runs the
/// task now instead of at its next timer tick:
/// - none when this CPU is itself halted (the interrupt came to its idle
///   loop, which looks at the sleepers as soon as the handler returns);
/// - none from an interrupt handler where sending takes two register
///   writes (xAPIC, `one_write` false): the code interrupted may be
///   between its own two;
/// - else the lowest-numbered other halted CPU.
pub fn cpu_to_wake(halted: u64, this_cpu: usize, in_interrupt: bool, one_write: bool) -> Option<usize> {
    let this = if this_cpu < 64 { 1u64 << this_cpu } else { 0 };
    if halted & this != 0 || (in_interrupt && !one_write) {
        return None;
    }
    let others = halted & !this;
    (others != 0).then(|| others.trailing_zeros() as usize)
}

/// Input routed to programs, counted: what a program's wait for input
/// sleeps on. A program reads the count (`seen`), finds nothing to do and
/// sleeps only while the count is still that (`still`). Input is put in
/// its queue under its lock, which it holds from its look there to its
/// sleep unless it painted in between: then what came meanwhile waits for
/// the fallback. The desktop adds one (`arrived`) each step in which it
/// routed input and wakes them.
pub struct Arrivals(AtomicU32);

impl Arrivals {
    pub const fn new() -> Self {
        Arrivals(AtomicU32::new(0))
    }

    pub fn seen(&self) -> u32 {
        self.0.load(Ordering::SeqCst)
    }

    /// Input was routed: the new count.
    pub fn arrived(&self) -> u32 {
        self.0.fetch_add(1, Ordering::SeqCst).wrapping_add(1)
    }

    /// Whether nothing was routed since `seen` (the wait may sleep).
    pub fn still(&self, seen: u32) -> bool {
        self.seen() == seen
    }

    /// The word a wait sleeps on and a wake names.
    pub fn word(&self) -> &AtomicU32 {
        &self.0
    }
}

/// Whether a step of the desktop's that carried out `events` (keys, mouse
/// reports, input a hook let go) and took `injected` from programs
/// (SendInput) wakes the programs waiting for input: only one that routed
/// something. (Part of a PS/2 mouse's packet is no event.)
pub fn wakes_programs(events: usize, injected: usize) -> bool {
    events + injected > 0
}

/// How long the desktop's step sleeps at most, microseconds, when a frame
/// may be due at `due` (None: none is waited for). A sleep ends on the
/// first timer tick at or after its end: one of a whole tick's length,
/// begun a little after a tick, ends on the next but one, and a drag's
/// frame came up to two ticks after it was due. Ending when the frame is
/// due it comes on the tick after that.
pub fn step_sleep_us(now: u64, due: Option<u64>) -> u64 {
    match due {
        Some(due) if due > now => (due - now).min(FALLBACK_US),
        _ => FALLBACK_US,
    }
}
