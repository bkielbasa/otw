//! `CLSID_SystemClock`: the clock of a graph whose filters have none. It
//! is the performance counter in units of 100 ns; a thread of its own
//! signals what a filter asked to be told at a time.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::guest::INFINITE;
use super::worker::{self, Job};
use super::{Body, E_INVALIDARG, E_NOTIMPL, E_OUTOFMEMORY, E_POINTER, S_FALSE, S_OK};
use crate::win32::oleaut::abi::Mem;

/// 100 ns units in a millisecond.
const MS: i64 = 10_000;

/// The time now.
pub(super) fn time() -> i64 {
    crate::win32::clock::uptime_us() as i64 * 10
}

/// One AdviseTime or AdvisePeriodic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Advise {
    cookie: u32,
    when: i64,
    /// 0: once, the event `handle` set. Else the semaphore released each
    /// time.
    period: i64,
    handle: u64,
}

#[derive(Debug, Default)]
pub struct Clock {
    advises: Vec<Advise>,
    last_cookie: u32,
    /// The event the clock's thread waits on (0: it has none yet).
    wake: u32,
}

impl Clock {
    /// What is due at `now`, and how long to wait for the next.
    fn due(&mut self, now: i64) -> (Vec<(u64, bool)>, u32) {
        let mut signals = Vec::new();
        self.advises.retain_mut(|advise| {
            if advise.when > now {
                return true;
            }
            signals.push((advise.handle, advise.period != 0));
            if advise.period == 0 {
                return false;
            }
            // (Periods slept through are not made up for.)
            advise.when += advise.period * ((now - advise.when) / advise.period + 1);
            true
        });
        let next = self.advises.iter().map(|advise| advise.when).min();
        let wait = next.map_or(INFINITE, |when| ((when - now + MS - 1) / MS).clamp(1, 60_000) as u32);
        (signals, wait)
    }
}

fn with<T>(mem: &mut Mem, id: u32, f: impl FnOnce(&mut Clock) -> T) -> Option<T> {
    mem.with_body(id, |body| match body {
        Body::Clock(clock) => Some(f(clock)),
        _ => None,
    })
    .flatten()
}

fn signal(mem: &mut Mem, handle: u64, semaphore: bool) {
    if semaphore {
        mem.api("ReleaseSemaphore", &[handle, 1, 0]);
    } else {
        mem.api("SetEvent", &[handle]);
    }
}

/// The clock's thread: what is due signalled, then a wait for the next or
/// for a new one. False once the clock is gone, or is another's.
pub(super) fn step(mem: &mut Mem, id: u32, wake: u32) -> bool {
    let due = with(mem, id, |clock| (clock.wake == wake).then(|| clock.due(time()))).flatten();
    let Some((signals, wait)) = due else {
        mem.close_handle(wake);
        return false;
    };
    for (handle, semaphore) in signals {
        signal(mem, handle, semaphore);
    }
    mem.wait(wake, wait);
    true
}

fn advise(mem: &mut Mem, id: u32, when: i64, period: i64, handle: u64, cookie: u64) -> u32 {
    let (number, wake) = with(mem, id, |clock| {
        clock.last_cookie += 1;
        clock.advises.push(Advise { cookie: clock.last_cookie, when, period, handle });
        (clock.last_cookie, clock.wake)
    })
    .unwrap_or_default();
    mem.put_ptr(cookie, u64::from(number));
    if wake != 0 {
        mem.set_event(wake);
        return S_OK;
    }
    let wake = mem.new_event(false, false);
    with(mem, id, |clock| clock.wake = wake);
    if wake != 0 && worker::start(mem, Job::Clock(id, wake)) {
        return S_OK;
    }
    mem.close_handle(wake);
    with(mem, id, |clock| {
        clock.wake = 0;
        clock.advises.retain(|advise| advise.cookie != number);
    });
    E_OUTOFMEMORY
}

/// The last reference went: the thread is woken to see it.
pub(super) fn dropped(mem: &mut Mem, clock: Clock) {
    mem.set_event(clock.wake);
}

pub(super) fn call(mem: &mut Mem, id: u32, method: &str, a: &[u64]) -> u32 {
    match method {
        "GetTime" => {
            if a[0] == 0 {
                return E_POINTER;
            }
            mem.put_u64(a[0], time() as u64);
            S_OK
        }
        // AdviseTime(base, stream time, event, &cookie);
        // AdvisePeriodic(start, period, semaphore, &cookie).
        "AdviseTime" | "AdvisePeriodic" => {
            if a[3] == 0 {
                return E_POINTER;
            }
            let (from, more) = (a[0] as i64, a[1] as i64);
            let periodic = method == "AdvisePeriodic";
            let when = if periodic { from } else { from.saturating_add(more) };
            if when <= 0 || when == i64::MAX || (periodic && more <= 0) {
                return E_INVALIDARG;
            }
            advise(mem, id, when, if periodic { more } else { 0 }, a[2], a[3])
        }
        "Unadvise" => {
            let cookie = a[0] as u32;
            let gone = with(mem, id, |clock| {
                let before = clock.advises.len();
                clock.advises.retain(|advise| advise.cookie != cookie);
                clock.advises.len() != before
            });
            if gone == Some(true) { S_OK } else { S_FALSE }
        }
        _ => E_NOTIMPL,
    }
}

#[cfg(test)]
#[path = "clock_tests.rs"]
mod tests;
