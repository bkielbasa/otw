//! WINMM's timers (#1884): `timeSetEvent(delay, resolution, callback,
//! user, flags)` and `timeKillEvent(id)`. After `delay` ms, and with
//! TIME_PERIODIC every `delay` ms from then until killed, a timer calls
//! `callback(id, 0, user, 0, 0)`, or with TIME_CALLBACK_EVENT_SET or
//! TIME_CALLBACK_EVENT_PULSE sets or pulses the event `callback` names.
//! As Windows answers (`api1884.c` round `tse-*`, Server 2025 and 2022,
//! x64 and x86 alike):
//!
//! - The id is nonzero and no other timer's; a delay of 0 or over the
//!   largest period (1,000,000 ms), and a flag beyond TIME_PERIODIC, the
//!   event flags, 0x40, 0x80 and TIME_KILL_SYNCHRONOUS, make no timer
//!   (0). The
//!   resolution is not looked at, nor whether the callback or event is
//!   one (a NULL callback is a timer that calls nothing).
//! - A periodic timer calls back every period, periods missed not made
//!   up for; a one-shot one once. No call comes after timeKillEvent
//!   returns (TIME_KILL_SYNCHRONOUS: it waits for one under way, unless
//!   made from the callback itself).
//! - timeKillEvent: 0 (TIMERR_NOERROR) for a timer that is set, also from
//!   its own callback, and for 0; TIMERR_NOCANDO (97) for an id killed
//!   already, a one-shot timer that has made its call, or none.
//!
//! As on Windows, one thread of the process's calls every timer back
//! (#2860): a timer thread of `workers` (`Kind::MmTimer`) made with the
//! first timer and kept, due when the earliest of the timers set is. A
//! thread, two events and a block for each timer, none of them given
//! back, were what a Qt program's start cost most: Qt 6.2 sets a timer for
//! every precise `QTimer` and kills it when the timer stops, MuseScore
//! 4.7.8 1,946 of them before its window is drawn.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const TIME_PERIODIC: u32 = 0x1;
const TIME_CALLBACK_EVENT_SET: u32 = 0x10;
const TIME_CALLBACK_EVENT_PULSE: u32 = 0x20;
const TIME_KILL_SYNCHRONOUS: u32 = 0x100;
/// The flags a timer may have: these, and 0x40 and 0x80 (no flag
/// Microsoft names; taken, `r2-tse flags=`); 0x2, 0x4, 0x8 and 0x200 make
/// no timer.
const FLAGS_KNOWN: u32 = TIME_PERIODIC | TIME_CALLBACK_EVENT_SET | TIME_CALLBACK_EVENT_PULSE | 0x40 | 0x80 | TIME_KILL_SYNCHRONOUS;
/// The largest delay (timeGetDevCaps' wPeriodMax).
pub(crate) const MAX_DELAY: u32 = 1_000_000;
const TIMERR_NOERROR: u64 = 0;
const TIMERR_NOCANDO: u64 = 97;

/// A timer set.
#[derive(Clone, Copy, Debug)]
struct Timer {
    /// The function called, or the event set or pulsed.
    callback: u64,
    user: u64,
    /// Its period (ms; 0: once).
    period: u32,
    flags: u32,
    /// When it is next due (ticks).
    due_at: u64,
}

/// A process's timeSetEvent timers and the thread that calls them back.
#[derive(Debug, Default)]
pub(super) struct Timers {
    /// The timers set, by id.
    set: HashMap<u32, Timer>,
    /// The last id given.
    last_id: u32,
    /// The block of the thread that calls them back (0: none set yet),
    /// and that thread.
    block: u32,
    thread: u32,
    /// The timer whose function the thread is in.
    calling: Option<u32>,
    /// An event that is set while the thread is in no timer's function.
    idle: u32,
    /// The timers killed with TIME_KILL_SYNCHRONOUS whose killer waits for
    /// their function to return.
    killing: HashSet<u32>,
}

impl Timers {
    /// The functions the timers set call.
    pub(super) fn callbacks(&self) -> impl Iterator<Item = u64> + '_ {
        self.set.values().map(|timer| timer.callback)
    }

    /// When the earliest of the timers set is due (IDLE: none is set).
    fn due(&self) -> u64 {
        self.set.values().map(|timer| timer.due_at).min().unwrap_or(IDLE)
    }

    /// The timer due at `now` that has been due longest (the one set
    /// first, of two due together): taken for its call, a periodic one due
    /// again a period on (periods missed are not made up for), a one-shot
    /// one gone.
    fn take_due(&mut self, now: u64) -> Option<(u32, Timer)> {
        let id = self.set.iter().filter(|(_, timer)| timer.due_at <= now).min_by_key(|(id, timer)| (timer.due_at, **id)).map(|(id, _)| *id)?;
        let timer = *self.set.get(&id)?;
        if timer.period == 0 {
            self.set.remove(&id);
        } else if let Some(kept) = self.set.get_mut(&id) {
            let next = timer.due_at + u64::from(timer.period);
            kept.due_at = if next <= now { now + u64::from(timer.period) } else { next };
        }
        Some((id, timer))
    }

    /// The thread that calls the timers back while none is set (nor
    /// called): it does not keep the process (`kept`, #3031).
    pub(super) fn idle_thread(&self) -> Option<u32> {
        (self.block != 0 && self.set.is_empty() && self.calling.is_none()).then_some(self.thread)
    }
}

/// The timers' thread is let go as the process ends: it ends.
pub(super) fn let_go(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let (block, idle) = {
        let mut shared = ctx.shared.borrow_mut();
        let timers = &mut shared.timer_queues.mm;
        timers.thread = 0;
        (std::mem::take(&mut timers.block), std::mem::take(&mut timers.idle))
    };
    if block != 0 {
        crate::win32::waits::unregister(ctx, memory, block, 0);
        win32(ctx, memory, "CloseHandle", &[idle]);
    }
}

pub(super) fn arg_count(name: &str) -> Option<usize> {
    match name {
        "timeSetEvent" => Some(5),
        "timeKillEvent" => Some(1),
        _ => None,
    }
}

/// The block of the thread that calls the timers back, made with the
/// first timer.
fn thread_block(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<u32> {
    let block = ctx.shared.borrow().timer_queues.mm.block;
    if block != 0 {
        return Some(block);
    }
    let block = create_block(ctx, memory, Block::new(Kind::MmTimer, 0, 0, IDLE))?;
    // (Manual reset, set: the thread is in no timer's function.)
    let idle = win32(ctx, memory, "CreateEventW", &[0, 1, 1, 0]);
    let handle = memory.read_u64(block + THREAD).unwrap_or(0) as u32;
    let mut shared = ctx.shared.borrow_mut();
    let thread = match shared.sync.objects.get(&handle) {
        Some(crate::win32::sync::Object::Thread { id, .. }) => *id,
        _ => 0,
    };
    let timers = &mut shared.timer_queues.mm;
    (timers.block, timers.thread, timers.idle) = (block, thread, idle);
    Some(block)
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    match name {
        // (delay, resolution, callback or event, user, flags)
        "timeSetEvent" => {
            let (delay, flags) = (p(0), p(4));
            if delay == 0 || delay > MAX_DELAY || flags & !FLAGS_KNOWN != 0 {
                return ok(0);
            }
            let Some(block) = thread_block(ctx, memory) else {
                return ok(0);
            };
            let period = if flags & TIME_PERIODIC != 0 { delay } else { 0 };
            let due_at = ctx.shared.borrow().ticks() + u64::from(delay);
            let (id, due) = {
                let mut shared = ctx.shared.borrow_mut();
                let timers = &mut shared.timer_queues.mm;
                loop {
                    timers.last_id = timers.last_id.wrapping_add(1).max(1);
                    if !timers.set.contains_key(&timers.last_id) && !timers.killing.contains(&timers.last_id) {
                        break;
                    }
                }
                timers.set.insert(timers.last_id, Timer { callback: arg(2), user: arg(3), period, flags, due_at });
                (timers.last_id, timers.due())
            };
            // The thread waits for the earliest: told when that is another.
            if memory.read_u64(block + DUE_AT) != Some(due) {
                set_due(ctx, memory, block, due, 0);
            }
            ok(u64::from(id))
        }
        // (id)
        "timeKillEvent" => {
            let id = p(0);
            if id == 0 {
                return ok(TIMERR_NOERROR);
            }
            // The thread is gone (the process ends, and a DLL told so kills
            // its timer): the function it was in never returns.
            let thread = ctx.shared.borrow().timer_queues.mm.thread;
            let gone = thread != 0 && !crate::win32::sync::thread_exists(ctx, thread);
            let idle = {
                let mut shared = ctx.shared.borrow_mut();
                let timers = &mut shared.timer_queues.mm;
                if gone {
                    timers.calling = None;
                    if timers.killing.remove(&id) {
                        return ok(TIMERR_NOERROR);
                    }
                }
                if !timers.killing.contains(&id) {
                    // (A one-shot timer that made its call is gone.)
                    let Some(timer) = timers.set.remove(&id) else {
                        return ok(TIMERR_NOCANDO);
                    };
                    // Its function under way is waited for, but not by itself.
                    let own = timers.thread == memory.current_thread();
                    if timer.flags & TIME_KILL_SYNCHRONOUS != 0 && timers.calling == Some(id) && !own {
                        timers.killing.insert(id);
                    }
                }
                timers.killing.contains(&id).then_some(timers.idle)
            };
            if let Some(idle) = idle {
                win32(ctx, memory, "WaitForSingleObject", &[idle, INFINITE]);
                let mut shared = ctx.shared.borrow_mut();
                let timers = &mut shared.timer_queues.mm;
                if timers.calling != Some(id) {
                    timers.killing.remove(&id);
                }
                // (Else off the CPU waiting for the function: made again.)
            }
            ok(TIMERR_NOERROR)
        }
        _ => None,
    }
}

/// The timers' thread found a timer due: the one whose turn it is, its
/// function (or event), user value, flags and id put in the thread's
/// `block` for the call, and the thread due when the next timer is. False
/// when none is due after all (killed meanwhile).
pub(super) fn take_due(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32) -> bool {
    let (taken, due) = {
        let mut shared = ctx.shared.borrow_mut();
        let now = shared.ticks();
        let timers = &mut shared.timer_queues.mm;
        (timers.take_due(now), timers.due())
    };
    let _ = memory.write_u64(block + DUE_AT, due);
    let Some((id, timer)) = taken else { return false };
    let _ = memory.write_u64(block + CALLBACK, timer.callback);
    let _ = memory.write_u64(block + CONTEXT, timer.user);
    let _ = memory.write_u32(block + FLAGS, timer.flags);
    let _ = memory.write_u32(block + MM_ID, id);
    true
}

/// The timers' thread goes into the function of the timer in its `block`.
pub(super) fn calls(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32) {
    let id = memory.read_u32(block + MM_ID).unwrap_or(0);
    let idle = {
        let mut shared = ctx.shared.borrow_mut();
        shared.timer_queues.mm.calling = Some(id);
        shared.timer_queues.mm.idle
    };
    win32(ctx, memory, "ResetEvent", &[idle]);
}

/// The timer's function returned: who waited for that to kill it goes on.
pub(super) fn returned(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let idle = {
        let mut shared = ctx.shared.borrow_mut();
        shared.timer_queues.mm.calling = None;
        shared.timer_queues.mm.idle
    };
    win32(ctx, memory, "SetEvent", &[idle]);
}

/// Timer `block` is due: if it is a timeSetEvent timer that sets or
/// pulses an event, or has no function, that is done here (true: no
/// callback runs).
pub(super) fn fired_without_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32, callback: u64) -> bool {
    if kind_of(memory, block) != Kind::MmTimer {
        return false;
    }
    let flags = memory.read_u32(block + FLAGS).unwrap_or(0);
    let event = callback as u32;
    // Both event flags: the event neither set nor pulsed (an auto-reset
    // one waited on stays unsignaled, `r2-tse both-events`), nothing
    // called either.
    match flags & (TIME_CALLBACK_EVENT_SET | TIME_CALLBACK_EVENT_PULSE) {
        TIME_CALLBACK_EVENT_SET => {
            win32(ctx, memory, "SetEvent", &[event]);
        }
        TIME_CALLBACK_EVENT_PULSE => {
            win32(ctx, memory, "PulseEvent", &[event]);
        }
        0 if callback != 0 => return false,
        _ => {}
    }
    true
}

#[cfg(test)]
#[path = "mmtimer_tests.rs"]
mod tests;
