//! WINMM's timers (#1884): `timeSetEvent(delay, resolution, callback,
//! user, flags)` and `timeKillEvent(id)`. Each is a timer thread of
//! `workers` (`Kind::MmTimer`): after `delay` ms, and with TIME_PERIODIC
//! every `delay` ms from then until killed, it calls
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
//! (Windows calls every timer back on one thread of its own; here each
//! timer has its own, as the timer queues' timers do.)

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

pub(super) fn arg_count(name: &str) -> Option<usize> {
    match name {
        "timeSetEvent" => Some(5),
        "timeKillEvent" => Some(1),
        _ => None,
    }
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
            let period = if flags & TIME_PERIODIC != 0 { delay } else { 0 };
            let due_at = ctx.shared.borrow().ticks() + u64::from(delay);
            let Some(block) = create_block(ctx, memory, Block { period, flags, ..Block::new(Kind::MmTimer, arg(2), arg(3), due_at) }) else {
                return ok(0);
            };
            let id = {
                let mut shared = ctx.shared.borrow_mut();
                let queues = &mut shared.timer_queues;
                loop {
                    queues.last_mm_id = queues.last_mm_id.wrapping_add(1).max(1);
                    if !queues.mm_timers.contains_key(&queues.last_mm_id) {
                        break;
                    }
                }
                queues.mm_timers.insert(queues.last_mm_id, block);
                queues.last_mm_id
            };
            let _ = memory.write_u32(block + MM_ID, id);
            ok(u64::from(id))
        }
        // (id)
        "timeKillEvent" => {
            if p(0) == 0 {
                return ok(TIMERR_NOERROR);
            }
            let Some(block) = ctx.shared.borrow().timer_queues.mm_timers.get(&p(0)).copied() else {
                return ok(TIMERR_NOCANDO);
            };
            // A one-shot timer that made its call is gone.
            if memory.read_u64(block + DUE_AT) == Some(NEVER) && !ctx.shared.borrow().waits_stopping.contains(&block) {
                ctx.shared.borrow_mut().timer_queues.mm_timers.remove(&p(0));
                return ok(TIMERR_NOCANDO);
            }
            let synchronous = memory.read_u32(block + FLAGS).unwrap_or(0) & TIME_KILL_SYNCHRONOUS != 0;
            crate::win32::waits::unregister(ctx, memory, block, if synchronous { u32::MAX } else { 0 });
            if ctx.shared.borrow().waits_stopping.contains(&block) {
                // (Off the CPU waiting for its callback: made again.)
                return ok(TIMERR_NOERROR);
            }
            ctx.shared.borrow_mut().timer_queues.mm_timers.remove(&p(0));
            ok(TIMERR_NOERROR)
        }
        _ => None,
    }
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
