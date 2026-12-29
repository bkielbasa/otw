//! PulseEvent on an event processes share (#2536): what it leaves for the
//! waiters of the other processes.
//!
//! The pulsing process decides which of its own threads' waits end
//! (`sync::pulse`): it holds their lock. The threads of another process
//! look for themselves, later, when the event is long unset. So each
//! pulse has a number, a wait remembers the last number there was when it
//! began ([`made`]), and a pulse is for the waits that began before it:
//! all of them for a manual-reset event, the first that looks for an
//! auto-reset one. One made while nobody waits is thereby for nobody.
//!
//! A wait costs one look at a counter for this, and looks no further
//! while nothing was pulsed since it began.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{HashMap, Kernel, Object, KEY_HANDLE};
use std::sync::atomic::{AtomicU64, Ordering};

/// The number of the last pulse of a shared event told to other processes.
static MADE: AtomicU64 = AtomicU64::new(0);

/// The pulses made so far: a wait that begins now is for later ones.
pub fn made() -> u64 {
    MADE.load(Ordering::SeqCst)
}

/// Pulses of an auto-reset event kept at most. Any waiter that may take
/// one may take every later one, so the last ones do for as many waiters.
const SINGLES: usize = 64;

/// A pulse: its number, and the process that made it, whose own waits it
/// has settled.
#[derive(Clone, Copy)]
struct Pulse {
    number: u64,
    by: u32,
}

impl Pulse {
    /// Whether it is for a wait of process `pid` that began after the
    /// pulse numbered `since`.
    fn is_for(&self, pid: u32, since: u64) -> bool {
        self.number > since && self.by != pid
    }
}

#[derive(Default)]
struct Pulsed {
    /// The last pulse of all waiters.
    all: Option<Pulse>,
    /// Pulses of one waiter each, not yet taken, the oldest first.
    singles: Vec<Pulse>,
}

/// The pulses told to other processes, by event.
#[derive(Default)]
pub(super) struct Pulses(HashMap<u64, Pulsed>);

impl Pulses {
    /// The event is gone.
    pub(super) fn forget(&mut self, id: u64) {
        if !self.0.is_empty() {
            self.0.remove(&id);
        }
    }
}

impl Kernel {
    /// `pid`'s handles to the object its `handle` is to, that one among
    /// them.
    pub fn handles_to_same(&self, pid: u32, handle: u32) -> Vec<u32> {
        let Some(id) = self.object_id(pid, handle) else { return Vec::new() };
        self.handles.iter().filter(|(&(p, _), &o)| p == pid && o == id).map(|(&(_, h), _)| h).collect()
    }

    /// Unset `pid`'s shared event `handle`: whether it is a manual-reset
    /// one, and whether it was set. None: no event.
    pub fn unset(&mut self, pid: u32, handle: u32) -> Option<(bool, bool)> {
        match self.get_mut(pid, handle) {
            Some(Object::Event { manual, signaled }) => Some((*manual, std::mem::replace(signaled, false))),
            _ => None,
        }
    }

    /// Process `pid` pulses its shared event `handle`: the other
    /// processes' waits on it under way now end, all of them, or with
    /// `singles` that many.
    pub fn pulse_others(&mut self, pid: u32, handle: u32, singles: Option<usize>) {
        let Some(id) = self.object_id(pid, handle) else { return };
        let others: Vec<(u32, u64)> = self.handles.iter().filter(|(&(p, _), &o)| p != pid && o == id).map(|(&(p, h), _)| (p, KEY_HANDLE | u64::from(h))).collect();
        if others.is_empty() {
            return;
        }
        let pulse = Pulse { number: MADE.fetch_add(1, Ordering::SeqCst) + 1, by: pid };
        let pulsed = self.pulses.0.entry(id).or_default();
        match singles {
            None => pulsed.all = Some(pulse),
            Some(count) => {
                pulsed.singles.extend(core::iter::repeat_n(pulse, count));
                let over = pulsed.singles.len().saturating_sub(SINGLES);
                pulsed.singles.drain(..over);
            }
        }
        self.woken.extend(others);
    }

    /// Whether another process pulsed `pid`'s shared event `handle` for a
    /// wait that began after the pulse numbered `since`; `take`: the wait
    /// ends for it.
    pub fn pulsed_for(&mut self, pid: u32, handle: u32, since: u64, take: bool) -> bool {
        let Some(id) = self.object_id(pid, handle) else { return false };
        let Some(pulsed) = self.pulses.0.get_mut(&id) else { return false };
        if pulsed.all.is_some_and(|pulse| pulse.is_for(pid, since)) {
            return true;
        }
        let Some(at) = pulsed.singles.iter().position(|pulse| pulse.is_for(pid, since)) else { return false };
        if take {
            pulsed.singles.remove(at);
        }
        true
    }
}
