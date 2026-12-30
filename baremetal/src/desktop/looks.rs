//! The desktop's looks at a program under the program's lock: how long
//! each may wait (`published::Answering`), what a busy lock says of the
//! program (#563, #2026), what is owed to a program not had, and what a
//! slow step waited for (#3037, the profiling build's `[slow step]`).

use core::sync::atomic::Ordering;

use otw_vm::kernel::lock::{Hold, Looked, LookedMut, Seen};
use otw_vm::win32::published::{Slow, SlowLook, Why};
use otw_vm::win32::SharedState;

use super::{Running, RUNNING};
use crate::log;

/// Why the desktop took a program's lock (counted for OTW_PROFILE's
/// reports: `[desktop looks]`).
#[derive(Clone, Copy)]
pub(super) enum Look {
    /// Drawing its windows into a frame (and, in the same hold, what the
    /// taskbar and the pointer need of it until the next frame, #270).
    Compose,
    /// Input for it.
    Input,
    /// The rest: the screen's mode, the foreground, its tray icons.
    Other,
    /// One act of the user's that is done to a window of it: a click on
    /// its taskbar button, the keyboard given back to it, the session's
    /// end (`published::ACT_WAIT_US`).
    Act,
}

impl Look {
    fn why(self) -> Why {
        match self {
            Look::Compose => Why::Frame,
            Look::Input | Look::Other => Why::Step,
            Look::Act => Why::Act,
        }
    }
}

pub(super) static LOOKS: [core::sync::atomic::AtomicU64; 4] = [const { core::sync::atomic::AtomicU64::new(0) }; 4];

/// What this step's looks waited (OTW_PROFILE).
static SLOW: otw_vm::platform::sync::Mutex<Option<Slow>> = otw_vm::platform::sync::Mutex::new(None);

/// How long a look at a program waits for its lock at most, as its
/// answering so far says (`published::Answering`).
fn look_limit(r: &Running, why: Look) -> core::time::Duration {
    core::time::Duration::from_micros(r.answering.wait_us(why.why(), r.lock.holds_begun()))
}

/// A look at program `r` had its lock (`got`) or found it busy: note it,
/// and say when one hold has kept it for 5 s (and when it is given up),
/// which its heartbeat hears of (#2026).
fn note_look(r: &Running, got: bool) {
    use otw_vm::win32::published::Turn;
    match r.answering.note(got, r.lock.holds_begun(), otw_vm::win32::procs::now(), || otw_vm::win32::procs::heartbeat_of(r.pid)) {
        Turn::Same => {}
        Turn::Busy => {
            if otw_vm::platform::env::var("OTW_TRACE_INPUT").is_ok() {
                log!("OTW kernel: {} (process {:#x}) is busy: the desktop draws it as it last was", r.name, r.pid);
            }
        }
        Turn::Unanswered => {
            log!("OTW kernel: {} (process {:#x}) has kept its lock from the desktop for 5 s in one hold: its threads not waiting for messages do not respond (its lock is {})", r.name, r.pid, r.lock.holder_said());
            // Which call of which thread keeps it (#1698).
            if let Some(holder) = r.lock.holder() {
                log!("{}", crate::runner::describe_task(holder.as_u64()));
            }
        }
        Turn::Answered => {
            log!("OTW kernel: {} (process {:#x}) gives its lock up again: it responds", r.name, r.pid);
        }
    }
}

/// The look at `r` that began at `started` (None: not profiling) ended.
fn timed(r: &Running, why: Look, started: Option<u64>, got: bool) {
    let Some(started) = started else { return };
    let us = crate::apic::now_us().saturating_sub(started);
    // (Had: the desktop's own by now, and who held it before is not kept.)
    let holder = || if got { alloc::string::String::from("is the desktop's now") } else { r.lock.holder_said() };
    SLOW.lock().unwrap().get_or_insert_with(Slow::default).look(us, || SlowLook { us, program: r.name.clone(), why: why.why(), got, holder: holder() });
}

/// The desktop's step ends after `work_us`, with this frame if it made
/// one: the profiling build names what a slow one waited for.
pub(super) fn step_ended(work_us: u64, frame: Option<(u64, [u64; 7])>) {
    if !crate::profile::on() {
        return;
    }
    let line = SLOW.lock().unwrap().get_or_insert_with(Slow::default).step(work_us, frame);
    if let Some(line) = line {
        log!("OTW kernel: {line}");
    }
}

/// The report's interval ended (OTW_PROFILE): the looks counted.
pub(super) fn report() {
    let [compose, input, other, act] = LOOKS.each_ref().map(|n| n.swap(0, Ordering::Relaxed));
    let unsaid = SLOW.lock().unwrap().get_or_insert_with(Slow::default).interval();
    log!("OTW kernel: [desktop looks] compose {compose}, input {input}, other {other}, acts {act}; slow steps not told of {unsaid}");
}

/// Take a program's lock to look at its Win32 state (ahead of its own
/// threads), waiting for it a while at most (#563: a program that kept
/// its lock froze the whole desktop); None if the lock stayed busy, or
/// the program was given up (a block its call needed could not be had,
/// #349: its state is no one's to look at, and it leaves the list). The
/// borrow goes back before the lock, however the result is used (#387: a
/// borrow that outlived the lock met the program's next call).
pub(super) fn look_state(r: &Running, why: Look) -> Option<Looked<'_, SharedState>> {
    LOOKS[why as usize].fetch_add(1, Ordering::Relaxed);
    let started = crate::profile::on().then(crate::apic::now_us);
    // SAFETY: the program leaves the list (which the caller holds) before
    // its state goes.
    let seen = Hold::look_at_within(&r.lock, unsafe { &*r.shared }, look_limit(r, why));
    timed(r, why, started, matches!(seen, Seen::Got(_)));
    match seen {
        Seen::Got(state) => {
            note_look(r, true);
            Some(state)
        }
        Seen::Busy => {
            note_look(r, false);
            None
        }
        Seen::Gone => None,
    }
}

/// As [`look_state`], to change it.
pub(super) fn look_state_mut(r: &Running, why: Look) -> Option<LookedMut<'_, SharedState>> {
    LOOKS[why as usize].fetch_add(1, Ordering::Relaxed);
    let started = crate::profile::on().then(crate::apic::now_us);
    // SAFETY: as in `look_state`.
    let seen = Hold::look_at_mut_within(&r.lock, unsafe { &*r.shared }, look_limit(r, why));
    timed(r, why, started, matches!(seen, Seen::Got(_)));
    match seen {
        Seen::Got(state) => {
            note_look(r, true);
            Some(state)
        }
        Seen::Busy => {
            note_look(r, false);
            None
        }
        Seen::Gone => None,
    }
}

/// Give programs what the desktop owes them from looks that could not
/// have their locks (#563): the screen's new size, their windows made
/// inactive, the window the user switched to, the input meant for them,
/// in order. (`screen`: the screen's size now.)
pub(super) fn settle_owed(screen: (i32, i32)) {
    let running = RUNNING.lock().unwrap();
    for r in running.0.iter().filter(|r| r.owed.any()) {
        let Some(mut shared) = look_state_mut(r, Look::Other) else { continue };
        if r.owed.screen.swap(false, Ordering::AcqRel) {
            otw_vm::win32::user::screen_changed(&mut shared.gui, screen.0, screen.1);
        }
        let deactivated = r.owed.deactivate.swap(false, Ordering::AcqRel) && shared.gui.active_hwnd != 0;
        if deactivated {
            shared.gui.pending_deactivate = true;
        }
        // (The user's switch to it, before the keys typed after it, #3027.)
        let switched = super::switching::settle_switch(r, &mut shared);
        let input = r.owed.take_input();
        let mut any = !input.is_empty() || deactivated || switched;
        for event in input {
            otw_vm::win32::virtualized::route(&mut shared, event, true);
        }
        if r.owed.left.swap(false, Ordering::AcqRel) {
            any |= otw_vm::win32::user::pointer_left_program(&mut shared.gui);
        }
        drop(shared);
        if any {
            otw_vm::win32::kobj::wake(r.pid, otw_vm::win32::kobj::KEY_MESSAGES);
        }
    }
}

/// Whether a frame is due for a program the last one left out (its lock
/// was busy): the lock is free now, or was given up since, as two words
/// of each say. No lock is taken.
pub(super) fn missed_due(missed: &otw_vm::win32::published::Missed) -> bool {
    if missed.is_empty() {
        return false;
    }
    let running = RUNNING.lock().unwrap();
    missed.due(|id| running.0.iter().find(|r| r.id == id && !r.lock.abandoned()).map(|r| (r.lock.taken(), r.lock.holds_begun())))
}
