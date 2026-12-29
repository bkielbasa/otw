//! What the graph and its filters tell the program: IMediaEventSink takes
//! it from the filters, IMediaEvent and IMediaEventEx hand it out, by an
//! event object, a window message or a wait.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::VecDeque;

use super::control::{RUNNING, STOPPED};
use super::{E_ABORT, E_INVALIDARG, E_NOTIMPL, E_POINTER, S_OK};
use crate::win32::oleaut::abi::Mem;

pub const EC_COMPLETE: u32 = 0x01;
const EC_USERABORT: u32 = 0x02;
const EC_ERRORABORT: u32 = 0x03;
const EC_REPAINT: u32 = 0x05;
pub const EC_CLOCK_CHANGED: u32 = 0x0D;
pub const EC_PAUSED: u32 = 0x0E;

const VFW_E_WRONG_STATE: u32 = 0x8004_0227;

#[derive(Debug, Default)]
pub struct Events {
    /// Code and two parameters each.
    queue: VecDeque<(u32, u64, u64)>,
    /// GetEventHandle's: set while something is queued.
    pub handle: u32,
    /// SetNotifyWindow's window, message and lParam.
    window: (u64, u32, u64),
    /// AM_MEDIAEVENT_NONOTIFY: nothing is told.
    flags: u32,
    /// The events the graph no longer handles itself.
    cancelled: Vec<u32>,
    /// The renderers that came to the end of their stream.
    pub completed: Vec<u64>,
}

impl Events {
    pub fn new(mem: &mut Mem) -> Self {
        Events { handle: mem.new_event(true, false), ..Default::default() }
    }
}

/// An event the program gets: queued, its event object set and its
/// window sent the message.
pub(super) fn queue(mem: &mut Mem, id: u32, code: u32, a: u64, b: u64) {
    let told = mem.with_graph(id, |graph| {
        let events = &mut graph.events;
        if events.flags != 0 {
            return None;
        }
        events.queue.push_back((code, a, b));
        Some((events.handle, events.window))
    });
    let Some(Some((handle, (window, message, parameter)))) = told else { return };
    mem.set_event(handle);
    if window != 0 {
        mem.api("PostMessageW", &[window, u64::from(message), 0, parameter]);
    }
}

/// Every renderer of a connected stream is at its end.
fn all_complete(mem: &mut Mem, id: u32) -> bool {
    let done = mem.with_graph(id, |graph| graph.events.completed.clone()).unwrap_or_default();
    let filters = mem.held_filters(id);
    let mut all = true;
    for &filter in &filters {
        if all && !done.contains(&filter) && mem.is_renderer(filter) && has_input(mem, filter) {
            all = false;
        }
    }
    mem.release_all(filters);
    all
}

/// Whether something is connected to an input of the filter.
fn has_input(mem: &mut Mem, filter: u64) -> bool {
    let mut any = false;
    for pin in mem.pins(filter, false) {
        if let Some(peer) = mem.connected_to(pin) {
            any = true;
            mem.release(peer);
        }
        mem.release(pin);
    }
    any
}

/// IMediaEventSink::Notify: a filter tells the graph.
fn notify(mem: &mut Mem, id: u32, code: u32, a: u64, b: u64) -> u32 {
    let handled = mem.with_graph(id, |graph| !graph.events.cancelled.contains(&code)).unwrap_or(false);
    match code {
        // One for each renderer: the program hears once, when all are done.
        EC_COMPLETE if handled => {
            // (The filter as the graph has it: another of its interface
            // pointers may have been given.)
            let filters = mem.held_filters(id);
            let filter = filters.iter().copied().find(|&f| f == b).or_else(|| filters.iter().copied().find(|&f| b != 0 && mem.same_object(f, b))).unwrap_or(b);
            mem.release_all(filters);
            let first = mem.with_graph(id, |graph| {
                let known = graph.events.completed.contains(&filter);
                if !known {
                    graph.events.completed.push(filter);
                }
                !known
            });
            if first == Some(true) && all_complete(mem, id) {
                queue(mem, id, EC_COMPLETE, a, 0);
            }
        }
        // A renderer lost its picture: a paused or stopped graph has the
        // sample it was at sent again (on a thread of the graph's: the
        // renderer may hold a lock the seek needs).
        EC_REPAINT if handled => {
            super::worker::start(mem, super::worker::Job::Repaint(id));
        }
        _ => queue(mem, id, code, a, b),
    }
    S_OK
}

/// The next event, waited for at most `ms`.
fn next(mem: &mut Mem, id: u32, ms: u32) -> Option<(u32, u64, u64)> {
    let until = super::clock::time() + i64::from(ms) * 10_000;
    loop {
        let (event, empty, handle) = mem.with_graph(id, |graph| (graph.events.queue.pop_front(), graph.events.queue.is_empty(), graph.events.handle))?;
        if event.is_some() {
            if empty {
                mem.reset_event(handle);
            }
            return event;
        }
        let left = if ms == super::worker::INFINITE { ms } else { ((until - super::clock::time()).max(0) / 10_000) as u32 };
        if left == 0 || crate::win32::sync::ending(mem.ctx, mem.memory) || !mem.wait(handle, left) {
            return None;
        }
    }
}

/// WaitForCompletion(ms, &code): the end of the streams, or what ended
/// them; the events before it are dropped.
fn wait_for_completion(mem: &mut Mem, id: u32, ms: u32, out: u64) -> u32 {
    if out == 0 {
        return E_POINTER;
    }
    mem.put_u32(out, 0);
    let (state, over) = mem.with_graph(id, |graph| (graph.clocked.state, !graph.events.completed.is_empty() && !graph.events.queue.iter().any(|e| e.0 == EC_COMPLETE))).unwrap_or((STOPPED, true));
    if state != RUNNING || (over && all_complete(mem, id)) {
        return VFW_E_WRONG_STATE;
    }
    let until = super::clock::time() + i64::from(ms) * 10_000;
    loop {
        let left = if ms == super::worker::INFINITE { ms } else { ((until - super::clock::time()).max(0) / 10_000) as u32 };
        match next(mem, id, left) {
            Some((code @ (EC_COMPLETE | EC_USERABORT | EC_ERRORABORT), _, _)) => {
                mem.put_u32(out, code);
                return S_OK;
            }
            Some(_) => {}
            None => return E_ABORT,
        }
    }
}

pub(super) fn call(mem: &mut Mem, id: u32, method: &str, a: &[u64]) -> u32 {
    match method {
        "Notify" => notify(mem, id, a[0] as u32, a[1], a[2]),
        "GetEventHandle" => {
            if a[0] == 0 {
                return E_POINTER;
            }
            let handle = mem.with_graph(id, |graph| graph.events.handle).unwrap_or(0);
            mem.put_ptr(a[0], u64::from(handle));
            S_OK
        }
        "GetEvent" => {
            if a[..3].contains(&0) {
                return E_POINTER;
            }
            let event = next(mem, id, a[3] as u32);
            let (code, x, y) = event.unwrap_or_default();
            mem.put_u32(a[0], code);
            mem.put_ptr(a[1], x);
            mem.put_ptr(a[2], y);
            if event.is_some() { S_OK } else { E_ABORT }
        }
        "WaitForCompletion" => wait_for_completion(mem, id, a[0] as u32, a[1]),
        "CancelDefaultHandling" | "RestoreDefaultHandling" => {
            let code = a[0] as u32;
            // (The ones the graph handles itself.)
            if !matches!(code, EC_COMPLETE | EC_REPAINT) {
                return E_INVALIDARG;
            }
            mem.with_graph(id, |graph| {
                graph.events.cancelled.retain(|&c| c != code);
                if method == "CancelDefaultHandling" {
                    graph.events.cancelled.push(code);
                }
            });
            S_OK
        }
        // (No event made here has a parameter to free.)
        "FreeEventParams" => S_OK,
        "SetNotifyWindow" => {
            if a[0] != 0 && mem.api("IsWindow", &[a[0]]) as u32 == 0 {
                return E_INVALIDARG;
            }
            mem.with_graph(id, |graph| graph.events.window = (a[0], a[1] as u32, a[2]));
            S_OK
        }
        "SetNotifyFlags" => {
            let flags = a[0] as u32;
            if flags > 1 {
                return E_INVALIDARG;
            }
            let handle = mem.with_graph(id, |graph| {
                graph.events.flags = flags;
                if flags != 0 {
                    graph.events.queue.clear();
                }
                graph.events.handle
            });
            if flags != 0 {
                mem.reset_event(handle.unwrap_or(0));
            }
            S_OK
        }
        "GetNotifyFlags" => {
            if a[0] == 0 {
                return E_POINTER;
            }
            let flags = mem.with_graph(id, |graph| graph.events.flags).unwrap_or(0);
            mem.put_u32(a[0], flags);
            S_OK
        }
        _ => E_NOTIMPL,
    }
}

#[cfg(test)]
#[path = "events_tests.rs"]
mod tests;
