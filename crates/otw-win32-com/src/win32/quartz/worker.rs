//! The threads the DirectShow objects have: one that waits for a graph's
//! filters to be ready, one that connects pins again, one that has a
//! picture sent again, and a clock's, which signals what is due.
//!
//! A thread holds nothing of its object: once that is gone it ends.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub use super::guest::INFINITE;
use super::{clock, control, graph, State};
use crate::win32::oleaut::abi::Mem;

/// The threads' start, a built-in function of one parameter: the job.
pub const ENTRY: &str = "OTW_QuartzWorker";

/// How long a thread waits before it looks at its graph again.
const PAUSE_MS: u64 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    /// The graph's filters are not ready yet (`control::settle`).
    Settle(u32),
    /// The graph has pins to connect again.
    Reconnect(u32),
    /// The graph's renderers are to get the sample they are at again.
    Repaint(u32),
    /// The clock's advises, and the event that wakes it for a new one,
    /// which is the thread's to close.
    Clock(u32, u32),
}

/// A thread for `job` (false: there is none to be had).
pub(super) fn start(mem: &mut Mem, job: Job) -> bool {
    let entry = mem.ctx.builtin_proc(ENTRY);
    if entry == 0 {
        return false;
    }
    let token = {
        let mut shared = mem.ctx.shared.borrow_mut();
        let state = shared.ext.get_mut::<State>();
        state.next_job += 1;
        let token = state.next_job;
        state.jobs.insert(token, job);
        token
    };
    let started = crate::win32::callback_stacks::thread(mem.ctx, mem.memory, entry, token).is_some();
    if !started {
        mem.ctx.shared.borrow_mut().ext.get_mut::<State>().jobs.remove(&token);
    }
    started
}

/// The thread's whole life.
pub(super) fn run(mem: &mut Mem, token: u32) {
    let job = mem.ctx.shared.borrow_mut().ext.get_mut::<State>().jobs.remove(&token);
    let Some(job) = job else { return };
    while step(mem, job) {
        if crate::win32::sync::ending(mem.ctx, mem.memory) {
            return;
        }
    }
}

/// One look at the job: false once it is done. It waits by itself.
fn step(mem: &mut Mem, job: Job) -> bool {
    let more = match job {
        Job::Settle(id) => control::settled(mem, id),
        Job::Reconnect(id) => {
            // (The call that asked for it returns first.)
            mem.api("Sleep", &[1]);
            graph::reconnect_next(mem, id)
        }
        Job::Repaint(id) => return control::repaint(mem, id),
        Job::Clock(id, wake) => return clock::step(mem, id, wake),
    };
    if more {
        mem.api("Sleep", &[PAUSE_MS]);
    }
    more
}
