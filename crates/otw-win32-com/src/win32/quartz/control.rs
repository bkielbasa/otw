//! Running, pausing and stopping the filter graph (IMediaControl,
//! IMediaFilter), and its clock.
//!
//! The filters are started and stopped in the graph's order, a renderer
//! before what feeds it. From stopped, Run pauses them first. A filter
//! that is not ready (a renderer that waits for its first sample) leaves
//! the graph in between: the call returns S_FALSE and a thread of the
//! graph's goes on once every filter is ready, asking every 10 ms.
//!
//! The filters are given the clock's time at which their stream time is
//! 0: 10 ms from now from the start of a stream, that much earlier after a
//! pause.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::events::{EC_CLOCK_CHANGED, EC_PAUSED};
use super::graph::{slot, sort};
use super::iface::{self, Iface};
use super::{failed, worker, Body, E_FAIL, E_NOTIMPL, E_POINTER, S_FALSE, S_OK};
use crate::win32::oleaut::abi::Mem;

pub const STOPPED: u32 = 0;
pub const PAUSED: u32 = 1;
pub const RUNNING: u32 = 2;

pub const VFW_S_STATE_INTERMEDIATE: u32 = 0x0004_0237;

/// The start of the streams, from the call that runs them (100 ns units).
const LEAD: i64 = 100_000;
/// How often filters that are not ready are asked again.
const POLL_MS: u64 = 10;

/// What is done once every filter is ready.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Then {
    #[default]
    Nothing,
    Run,
    Stop,
}

/// The graph's state and time.
#[derive(Debug)]
pub struct Clocked {
    pub state: u32,
    /// The clock the filters have, held (0: none).
    pub clock: u64,
    /// The program chose the clock, or that there is none.
    chosen: bool,
    /// The time the filters were last run with.
    pub start: i64,
    /// The media time the stream began at.
    pub position: i64,
    /// The stream time that had passed at the last pause.
    pub streamed: i64,
    pub rate: f64,
    /// Not every filter is ready: what follows when they are.
    settling: Option<Then>,
    /// EC_PAUSED is still to be told.
    tell_paused: bool,
    /// The settling thread is there.
    worker: bool,
    /// The thread changing the state, and how often it entered.
    owner: (u32, u32),
}

impl Default for Clocked {
    fn default() -> Self {
        Clocked { state: STOPPED, clock: 0, chosen: false, start: 0, position: 0, streamed: 0, rate: 1.0, settling: None, tell_paused: false, worker: false, owner: (0, 0) }
    }
}

/// The state is changed by one thread at a time: this one's turn, taken
/// if it is free (`wait`: when it is). False: another has it, or the
/// process or the graph ends.
pub(super) fn enter(mem: &mut Mem, id: u32, wait: bool) -> bool {
    let thread = mem.memory.current_thread();
    loop {
        let entered = mem.with_graph(id, |graph| {
            let (owner, depth) = graph.clocked.owner;
            if depth != 0 && owner != thread {
                return false;
            }
            graph.clocked.owner = (thread, depth + 1);
            true
        });
        match entered {
            Some(true) => return true,
            None => return false,
            _ if !wait || crate::win32::sync::ending(mem.ctx, mem.memory) => return false,
            _ => mem.api("Sleep", &[1]),
        };
    }
}

pub(super) fn leave(mem: &mut Mem, id: u32) {
    mem.with_graph(id, |graph| graph.clocked.owner.1 = graph.clocked.owner.1.saturating_sub(1));
}

/// The clock's time (the machine's without a clock).
fn now(mem: &mut Mem, clock: u64) -> i64 {
    if clock == 0 {
        return super::clock::time();
    }
    mem.scratch(8, |mem, at| {
        mem.method(clock, slot_clock::GET_TIME, "p", &[at]);
        mem.u64(at) as i64
    })
    .unwrap_or(0)
}

mod slot_clock {
    pub const GET_TIME: u32 = 3;
}

/// The stream time that has passed.
fn streamed(mem: &mut Mem, id: u32) -> i64 {
    let Some((state, clock, start, streamed, settling)) = mem.with_graph(id, |graph| {
        let c = &graph.clocked;
        (c.state, c.clock, c.start, c.streamed, c.settling.is_some())
    }) else {
        return 0;
    };
    if state != RUNNING || settling {
        return streamed;
    }
    (now(mem, clock) - start).max(0)
}

/// The media time the graph is at.
pub(super) fn position(mem: &mut Mem, id: u32) -> i64 {
    let passed = streamed(mem, id);
    mem.with_graph(id, |graph| graph.clocked.position + (passed as f64 * graph.clocked.rate) as i64).unwrap_or(0)
}

/// `method` (Stop, Pause) of every filter: the first failure, S_FALSE if
/// one is not ready, else S_OK.
fn every(mem: &mut Mem, id: u32, method: u32) -> u32 {
    let filters = mem.held_filters(id);
    let mut answer = S_OK;
    for &filter in &filters {
        let hr = mem.method(filter, method, "", &[]);
        if failed(hr) {
            if !failed(answer) {
                answer = hr;
            }
        } else if hr != S_OK && answer == S_OK {
            answer = S_FALSE;
        }
    }
    mem.release_all(filters);
    answer
}

/// Whether every filter has come to its state (asked without waiting).
fn ready(mem: &mut Mem, id: u32) -> bool {
    let filters = mem.held_filters(id);
    let mut all = true;
    for &filter in filters.iter().rev() {
        let hr = mem.scratch(8, |mem, at| mem.method(filter, slot::FILTER_GET_STATE, "pp", &[0, at])).unwrap_or(E_FAIL);
        all &= hr != VFW_S_STATE_INTERMEDIATE;
    }
    mem.release_all(filters);
    all
}

/// The filters run, from the stream time they were paused at.
fn run_filters(mem: &mut Mem, id: u32) -> u32 {
    let (clock, streamed) = mem.with_graph(id, |graph| (graph.clocked.clock, graph.clocked.streamed)).unwrap_or((0, 0));
    let start = now(mem, clock) + LEAD - streamed;
    mem.with_graph(id, |graph| {
        graph.clocked.start = start;
        graph.clocked.state = RUNNING;
        graph.clocked.settling = None;
    });
    let filters = mem.held_filters(id);
    let mut answer = S_OK;
    for &filter in &filters {
        let hr = mem.method(filter, slot::FILTER_RUN, "q", &[start as u64]);
        if failed(hr) && !failed(answer) {
            answer = hr;
        }
    }
    mem.release_all(filters);
    answer
}

/// The filters paused, from stopped or from running. S_FALSE: not all of
/// them are ready.
pub(super) fn pause_filters(mem: &mut Mem, id: u32) -> u32 {
    let (state, clock, chosen) = mem.with_graph(id, |graph| (graph.clocked.state, graph.clocked.clock, graph.clocked.chosen)).unwrap_or((STOPPED, 0, true));
    if state == STOPPED {
        sort(mem, id);
        if clock == 0 && !chosen {
            default_clock(mem, id);
        }
    }
    let passed = streamed(mem, id);
    let hr = every(mem, id, slot::FILTER_PAUSE);
    mem.with_graph(id, |graph| {
        graph.clocked.streamed = passed;
        graph.clocked.state = PAUSED;
        graph.clocked.settling = None;
    });
    if failed(hr) {
        // (Not measured: the graph is left stopped, not half paused.)
        every(mem, id, slot::FILTER_STOP);
        mem.with_graph(id, |graph| graph.clocked.state = STOPPED);
    }
    hr
}

/// Not every filter is ready: a thread of the graph's sees to `then`.
pub(super) fn settle(mem: &mut Mem, id: u32, then: Then) {
    let started = mem
        .with_graph(id, |graph| {
            graph.clocked.settling = Some(then);
            core::mem::replace(&mut graph.clocked.worker, true)
        })
        .unwrap_or(true);
    if !started && !worker::start(mem, worker::Job::Settle(id)) {
        mem.with_graph(id, |graph| graph.clocked.worker = false);
    }
}

/// The settling thread's look at the graph: false once it is done.
pub(super) fn settled(mem: &mut Mem, id: u32) -> bool {
    if !enter(mem, id, false) {
        return super::graph::alive(mem, id);
    }
    let waiting = mem.with_graph(id, |graph| graph.clocked.settling).flatten();
    let more = waiting.is_some() && !ready(mem, id);
    if !more {
        let told = mem.with_graph(id, |graph| {
            graph.clocked.settling = None;
            graph.clocked.worker = false;
            core::mem::take(&mut graph.clocked.tell_paused)
        });
        if waiting.is_some() && told == Some(true) {
            super::events::queue(mem, id, EC_PAUSED, 0, 0);
        }
        match waiting {
            Some(Then::Run) => {
                run_filters(mem, id);
            }
            Some(Then::Stop) => stop(mem, id),
            _ => {}
        }
    }
    leave(mem, id);
    more
}

/// Paused, then run at once or when every filter is ready.
fn run(mem: &mut Mem, id: u32) -> u32 {
    let Some((state, settling)) = mem.with_graph(id, |graph| (graph.clocked.state, graph.clocked.settling)) else { return E_FAIL };
    if state == RUNNING {
        return if settling.is_some() { S_FALSE } else { S_OK };
    }
    mem.with_graph(id, |graph| graph.events.completed.clear());
    if state == STOPPED {
        let hr = pause_filters(mem, id);
        if failed(hr) {
            return hr;
        }
        if hr == S_OK {
            return run_filters(mem, id);
        }
    }
    resume(mem, id)
}

/// From paused: running at once if every filter is ready.
pub(super) fn resume(mem: &mut Mem, id: u32) -> u32 {
    if ready(mem, id) {
        return run_filters(mem, id);
    }
    settle(mem, id, Then::Run);
    mem.with_graph(id, |graph| graph.clocked.state = RUNNING);
    S_FALSE
}

fn pause(mem: &mut Mem, id: u32) -> u32 {
    let hr = match mem.with_graph(id, |graph| (graph.clocked.state, graph.clocked.settling)) {
        None => return E_FAIL,
        // (A run not begun yet is not begun.)
        Some((RUNNING, Some(_))) => {
            mem.with_graph(id, |graph| graph.clocked.state = PAUSED);
            S_FALSE
        }
        Some((PAUSED, _)) => S_FALSE,
        Some(_) => pause_filters(mem, id),
    };
    if failed(hr) {
        return hr;
    }
    if hr == S_OK || ready(mem, id) {
        mem.with_graph(id, |graph| graph.clocked.settling = None);
        super::events::queue(mem, id, EC_PAUSED, 0, 0);
        return S_OK;
    }
    mem.with_graph(id, |graph| graph.clocked.tell_paused = true);
    settle(mem, id, Then::Nothing);
    S_FALSE
}

/// Stopped where it is: the renderers are sought there, so that it goes
/// on from there.
pub(super) fn stop(mem: &mut Mem, id: u32) {
    let Some((state, settling)) = mem.with_graph(id, |graph| (graph.clocked.state, graph.clocked.settling)) else { return };
    if state == STOPPED {
        return;
    }
    if state == RUNNING && settling.is_none() {
        pause_filters(mem, id);
    }
    let at = position(mem, id);
    every(mem, id, slot::FILTER_STOP);
    mem.with_graph(id, |graph| {
        graph.clocked.state = STOPPED;
        graph.clocked.settling = None;
        graph.clocked.tell_paused = false;
        graph.clocked.streamed = 0;
        graph.events.completed.clear();
    });
    super::seeking::seek_to(mem, id, at);
}

/// The thread that has a paused or stopped graph's picture sent again:
/// false once it was.
pub(super) fn repaint(mem: &mut Mem, id: u32) -> bool {
    if enter(mem, id, true) {
        if mem.with_graph(id, |graph| graph.clocked.state) != Some(RUNNING) {
            let at = position(mem, id);
            super::seeking::seek_to(mem, id, at);
        }
        leave(mem, id);
    }
    false
}

/// The filters' clock set:`clock` (0: none), a reference of which the
/// graph takes over.
fn set_clock(mem: &mut Mem, id: u32, clock: u64, chosen: bool) {
    let old = mem.with_graph(id, |graph| {
        graph.clocked.chosen = chosen;
        core::mem::replace(&mut graph.clocked.clock, clock)
    });
    let filters = mem.held_filters(id);
    for &filter in &filters {
        mem.method(filter, slot::FILTER_SET_SYNC_SOURCE, "p", &[clock]);
    }
    mem.release_all(filters);
    mem.release(old.unwrap_or(0));
}

/// SetDefaultSyncSource: the clock of a connected filter that has one (a
/// sound renderer's, which runs as its device does), else the system's.
pub(super) fn default_clock(mem: &mut Mem, id: u32) -> u32 {
    let filters = mem.held_filters(id);
    let mut found = 0;
    for &filter in &filters {
        if found != 0 {
            break;
        }
        let Some(clock) = mem.query(filter, iface::IID_IREFERENCE_CLOCK) else { continue };
        if is_connected(mem, filter) {
            found = clock;
        } else {
            mem.release(clock);
        }
    }
    mem.release_all(filters);
    if found == 0 {
        let own = mem.new_object(Body::Clock(super::clock::Clock::default()), 0);
        found = mem.face(own, Iface::Clock);
    }
    set_clock(mem, id, found, false);
    super::events::queue(mem, id, EC_CLOCK_CHANGED, 0, 0);
    S_OK
}

fn is_connected(mem: &mut Mem, filter: u64) -> bool {
    let mut connected = false;
    for output in [false, true] {
        for pin in mem.pins(filter, output) {
            if let Some(peer) = mem.connected_to(pin) {
                connected = true;
                mem.release(peer);
            }
            mem.release(pin);
        }
    }
    connected
}

/// A filter left the graph: if the clock was its, the graph has none.
pub(super) fn filter_gone(mem: &mut Mem, id: u32, filter: u64) {
    mem.with_graph(id, |graph| graph.events.completed.retain(|&f| f != filter));
    let clock = mem.with_graph(id, |graph| graph.clocked.clock).unwrap_or(0);
    if clock != 0 && mem.ours(clock).is_none() && mem.same_object(clock, filter) {
        set_clock(mem, id, 0, false);
    }
}

/// GetState(ms, &state): the state asked for, in between until every
/// filter has come to it.
fn get_state(mem: &mut Mem, id: u32, ms: u32, out: u64) -> u32 {
    if out == 0 {
        return E_POINTER;
    }
    let mut waited = 0;
    loop {
        let Some((state, settling)) = mem.with_graph(id, |graph| (graph.clocked.state, graph.clocked.settling.is_some())) else { return E_FAIL };
        mem.put_u32(out, state);
        let there = ready(mem, id) && !(settling && state == RUNNING);
        if there {
            return S_OK;
        }
        let over = ms != super::worker::INFINITE && waited >= u64::from(ms);
        if over || crate::win32::sync::ending(mem.ctx, mem.memory) {
            return VFW_S_STATE_INTERMEDIATE;
        }
        mem.api("Sleep", &[POLL_MS]);
        waited += POLL_MS;
    }
}

pub(super) fn call(mem: &mut Mem, id: u32, iface: Iface, method: &str, a: &[u64]) -> u32 {
    match method {
        "GetState" => get_state(mem, id, a[0] as u32, a[1]),
        "GetClassID" => {
            if a[0] == 0 {
                return E_POINTER;
            }
            mem.write(a[0], &crate::win32::winrt::guid_bytes("E436EBB3-524F-11CE-9F53-0020AF0BA770"));
            S_OK
        }
        "GetSyncSource" => {
            if a[0] == 0 {
                return E_POINTER;
            }
            let clock = mem.with_graph(id, |graph| graph.clocked.clock).unwrap_or(0);
            mem.add_ref(clock);
            mem.put_ptr(a[0], clock);
            S_OK
        }
        "SetSyncSource" => {
            mem.add_ref(a[0]);
            set_clock(mem, id, a[0], true);
            S_OK
        }
        "Run" | "Pause" | "Stop" | "StopWhenReady" => {
            if !enter(mem, id, true) {
                return E_FAIL;
            }
            let hr = match method {
                "Run" => run(mem, id),
                "Pause" => pause(mem, id),
                "Stop" => {
                    stop(mem, id);
                    S_OK
                }
                _ => stop_when_ready(mem, id),
            };
            leave(mem, id);
            hr
        }
        // IVideoFrameStep: no renderer here can be told to (a program
        // hears it and does without).
        "CanStep" => S_FALSE,
        "CancelStep" => S_OK,
        "RenderFile" | "AddSourceFilter" if iface == Iface::Control => super::graph::call(mem, id, "RenderFile", a),
        _ => E_NOTIMPL,
    }
}

/// StopWhenReady: paused, so that a stopped graph shows where it is, and
/// stopped once every filter is ready.
fn stop_when_ready(mem: &mut Mem, id: u32) -> u32 {
    if mem.with_graph(id, |graph| graph.clocked.state) != Some(PAUSED) {
        let hr = pause_filters(mem, id);
        if failed(hr) {
            return hr;
        }
    }
    if ready(mem, id) {
        stop(mem, id);
        return S_OK;
    }
    settle(mem, id, Then::Stop);
    S_FALSE
}

#[cfg(test)]
#[path = "control_tests.rs"]
mod tests;
