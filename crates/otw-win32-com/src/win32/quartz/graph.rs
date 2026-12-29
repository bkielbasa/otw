//! The filter graph manager's filters and connections: IFilterGraph to
//! IFilterGraph3, IGraphBuilder, IGraphConfig's cache and IEnumFilters.
//!
//! What finds a filter for a pin or a file by itself (Render,
//! RenderFile, AddSourceFilter) has the filters in the graph to choose
//! from: OTW registers none (`mapper`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::VecDeque;

use super::control::Clocked;
use super::events::Events;
use super::iface::{self, Iface};
use super::{failed, Body, State, E_FAIL, E_INVALIDARG, E_NOTIMPL, E_POINTER, S_FALSE, S_OK};
use crate::win32::oleaut::abi::Mem;

pub const VFW_E_CANNOT_CONNECT: u32 = 0x8004_0217;
const VFW_E_NOT_FOUND: u32 = 0x8004_0216;
const VFW_E_CANNOT_RENDER: u32 = 0x8004_0218;
const VFW_E_NOT_CONNECTED: u32 = 0x8004_0209;
const VFW_E_NOT_STOPPED: u32 = 0x8004_0224;
const VFW_E_UNKNOWN_FILE_TYPE: u32 = 0x8004_0240;
const VFW_E_NOT_IN_GRAPH: u32 = 0x8004_025F;
const VFW_S_DUPLICATE_NAME: u32 = 0x0004_022D;

/// AM_FILTER_MISC_FLAGS_IS_RENDERER.
const IS_RENDERER: u32 = 1;
const PINDIR_OUTPUT: u32 = 1;

/// The program's filters' and pins' methods, by vtable slot.
pub mod slot {
    pub const FILTER_STOP: u32 = 4;
    pub const FILTER_PAUSE: u32 = 5;
    pub const FILTER_RUN: u32 = 6;
    pub const FILTER_GET_STATE: u32 = 7;
    pub const FILTER_SET_SYNC_SOURCE: u32 = 8;
    pub const FILTER_ENUM_PINS: u32 = 10;
    pub const FILTER_JOIN: u32 = 13;
    pub const PIN_CONNECT: u32 = 3;
    pub const PIN_DISCONNECT: u32 = 5;
    pub const PIN_CONNECTED_TO: u32 = 6;
    pub const PIN_QUERY_INFO: u32 = 8;
    pub const PIN_QUERY_DIRECTION: u32 = 9;
    pub const ENUM_NEXT: u32 = 3;
    pub const GET_MISC_FLAGS: u32 = 3;
}

#[derive(Clone, Debug)]
pub struct Filter {
    /// Its IBaseFilter, held.
    pub filter: u64,
    pub name: Vec<u16>,
}

/// The filter graph manager.
#[derive(Debug)]
pub struct Graph {
    /// The newest first, but a filter after those it feeds ([`sort`]):
    /// the order the graph starts and stops them in.
    pub filters: Vec<Filter>,
    /// The number the last made-up name got.
    named: u32,
    /// Filters taken out and kept for later (IGraphConfig).
    cache: Vec<u64>,
    /// IGraphVersion: a change of the filters or the connections.
    version: u32,
    /// The connections under way.
    connecting: u32,
    /// The pins to connect again, each held, with a media type to use
    /// (0: any), once nothing is being connected.
    reconnects: VecDeque<(u64, u64)>,
    pub clocked: Clocked,
    pub events: Events,
}

impl Graph {
    pub fn new(mem: &mut Mem) -> Self {
        Graph {
            filters: Vec::new(),
            named: 0,
            cache: Vec::new(),
            version: 0,
            connecting: 0,
            reconnects: VecDeque::new(),
            clocked: Clocked::default(),
            events: Events::new(mem),
        }
    }
}

impl Mem<'_> {
    /// `f` on graph `id` (None: it is gone).
    pub(super) fn with_graph<T>(&mut self, id: u32, f: impl FnOnce(&mut Graph) -> T) -> Option<T> {
        self.with_body(id, |body| match body {
            Body::Graph(graph) => Some(f(graph)),
            _ => None,
        })
        .flatten()
    }

    /// The graph's filters, each held until [`Mem::release_all`].
    pub(super) fn held_filters(&mut self, id: u32) -> Vec<u64> {
        let filters: Vec<u64> = self.with_graph(id, |graph| graph.filters.iter().map(|f| f.filter).collect()).unwrap_or_default();
        for &filter in &filters {
            self.add_ref(filter);
        }
        filters
    }

    pub(super) fn release_all(&mut self, objects: Vec<u64>) {
        for object in objects {
            self.release(object);
        }
    }

    /// The filter's pins of one direction (`output`), each held.
    pub(super) fn pins(&mut self, filter: u64, output: bool) -> Vec<u64> {
        let mut pins = Vec::new();
        self.scratch(16, |mem, at| {
            if failed(mem.method(filter, slot::FILTER_ENUM_PINS, "p", &[at])) {
                return;
            }
            let list = mem.ptr_at(at);
            // (A filter whose enumerator never ends is not asked for good.)
            for _ in 0..1000 {
                mem.put_ptr(at, 0);
                if mem.method(list, slot::ENUM_NEXT, "ppp", &[1, at, at + 8]) != S_OK {
                    break;
                }
                let pin = mem.ptr_at(at);
                if pin == 0 {
                    break;
                }
                if mem.is_output(pin) == output {
                    pins.push(pin);
                } else {
                    mem.release(pin);
                }
            }
            mem.release(list);
        });
        pins
    }

    pub(super) fn is_output(&mut self, pin: u64) -> bool {
        self.scratch(8, |mem, at| {
            mem.method(pin, slot::PIN_QUERY_DIRECTION, "p", &[at]);
            mem.u32(at) == PINDIR_OUTPUT
        })
        .unwrap_or(false)
    }

    /// The pin at the other end, held.
    pub(super) fn connected_to(&mut self, pin: u64) -> Option<u64> {
        self.scratch(8, |mem, at| {
            let hr = mem.method(pin, slot::PIN_CONNECTED_TO, "p", &[at]);
            let peer = mem.ptr_at(at);
            (!failed(hr) && peer != 0).then_some(peer)
        })
        .flatten()
    }

    /// The filter a pin is on, held.
    fn filter_of(&mut self, pin: u64) -> Option<u64> {
        // PIN_INFO: the filter, the direction and the name.
        self.scratch(8 + 8 + 256, |mem, at| {
            let hr = mem.method(pin, slot::PIN_QUERY_INFO, "p", &[at]);
            let filter = mem.ptr_at(at);
            (!failed(hr) && filter != 0).then_some(filter)
        })
        .flatten()
    }

    /// Whether the filter ends a stream: it says so, or it has pins and no
    /// output among them.
    pub(super) fn is_renderer(&mut self, filter: u64) -> bool {
        if let Some(misc) = self.query(filter, iface::IID_IAM_FILTER_MISC_FLAGS) {
            let flags = self.method(misc, slot::GET_MISC_FLAGS, "", &[]);
            self.release(misc);
            return flags & IS_RENDERER != 0;
        }
        let outputs = self.pins(filter, true);
        let inputs = self.pins(filter, false);
        let ends = outputs.is_empty() && !inputs.is_empty();
        self.release_all(outputs);
        self.release_all(inputs);
        ends
    }

    fn changed(&mut self, id: u32) {
        self.with_graph(id, |graph| graph.version += 1);
    }
}

/// The filters one feeds, by their place in `filters`.
fn fed_by(mem: &mut Mem, filters: &[u64], from: u64) -> Vec<usize> {
    let mut fed = Vec::new();
    for pin in mem.pins(from, true) {
        if let Some(peer) = mem.connected_to(pin) {
            if let Some(filter) = mem.filter_of(peer) {
                fed.extend(filters.iter().position(|&f| f == filter));
                mem.release(filter);
            }
            mem.release(peer);
        }
        mem.release(pin);
    }
    fed
}

/// The order of the filters: those that feed none first, then those that
/// feed only these, and so on; the ones equally far as they are.
fn downstream_first(fed: &[Vec<usize>]) -> Vec<usize> {
    let mut far = vec![0; fed.len()];
    // (As many turns as there are filters: a ring ends too.)
    for _ in 0..fed.len() {
        for at in 0..fed.len() {
            far[at] = fed[at].iter().map(|&next: &usize| far[next] + 1).max().unwrap_or(0);
        }
    }
    let mut order: Vec<usize> = (0..fed.len()).collect();
    order.sort_by_key(|&at| far[at]);
    order
}

/// The graph's filters put in the order they are started and stopped in:
/// a renderer before what feeds it. (Asked anew each time: a program may
/// connect pins itself.)
pub(super) fn sort(mem: &mut Mem, id: u32) {
    let filters = mem.held_filters(id);
    let fed: Vec<Vec<usize>> = filters.iter().map(|&filter| fed_by(mem, &filters, filter)).collect();
    let order: Vec<u64> = downstream_first(&fed).into_iter().map(|at| filters[at]).collect();
    mem.with_graph(id, |graph| graph.filters.sort_by_key(|f| order.iter().position(|&o| o == f.filter)));
    mem.release_all(filters);
}

/// IFilterGraph::AddFilter(filter, name): a name another filter has, or
/// none, gets a number.
fn add_filter(mem: &mut Mem, id: u32, filter: u64, name: u64) -> u32 {
    if filter == 0 {
        return E_POINTER;
    }
    let wanted = mem.wide(name).unwrap_or_default();
    let named = mem.with_graph(id, |graph| {
        let taken = graph.filters.iter().any(|f| f.name == wanted);
        if !taken && !wanted.is_empty() {
            return (wanted.clone(), S_OK);
        }
        graph.named += 1;
        let mut text = wanted.clone();
        if !text.is_empty() {
            text.push(b' '.into());
        }
        text.extend(format!("{:04}", graph.named).encode_utf16());
        (text, if wanted.is_empty() { S_OK } else { VFW_S_DUPLICATE_NAME })
    });
    let Some((text, hr)) = named else { return E_FAIL };
    let graph_face = mem.face(id, Iface::Graph);
    let joined = mem.scratch(text.len() as u32 * 2 + 2, |mem, at| {
        let bytes: Vec<u8> = text.iter().flat_map(|unit| unit.to_le_bytes()).collect();
        mem.write(at, &bytes);
        mem.method(filter, slot::FILTER_JOIN, "pp", &[graph_face, at])
    });
    match joined {
        Some(joined) if failed(joined) => return joined,
        None => return super::E_OUTOFMEMORY,
        _ => {}
    }
    mem.add_ref(filter);
    let clock = mem.with_graph(id, |graph| {
        graph.filters.insert(0, Filter { filter, name: text });
        graph.clocked.clock
    });
    // (One added once the graph has its clock is timed by it too.)
    if let Some(clock) = clock.filter(|&clock| clock != 0) {
        mem.method(filter, slot::FILTER_SET_SYNC_SOURCE, "p", &[clock]);
    }
    mem.changed(id);
    hr
}

/// IFilterGraph::RemoveFilter: stopped, disconnected at both ends of each
/// pin, without a clock and a graph.
fn remove_filter(mem: &mut Mem, id: u32, filter: u64) -> u32 {
    if filter == 0 {
        return E_POINTER;
    }
    // (One that is not there is told all the same: S_OK, `RemoveFilter
    // other again`.)
    let found = mem.with_graph(id, |graph| graph.filters.iter().position(|f| f.filter == filter).map(|at| graph.filters.remove(at))).flatten().is_some();
    if mem.with_graph(id, |graph| graph.clocked.state) != Some(super::control::STOPPED) {
        mem.method(filter, slot::FILTER_STOP, "", &[]);
    }
    for output in [false, true] {
        for pin in mem.pins(filter, output) {
            if let Some(peer) = mem.connected_to(pin) {
                mem.method(pin, slot::PIN_DISCONNECT, "", &[]);
                mem.method(peer, slot::PIN_DISCONNECT, "", &[]);
                mem.release(peer);
            }
            mem.release(pin);
        }
    }
    mem.method(filter, slot::FILTER_SET_SYNC_SOURCE, "p", &[0]);
    mem.method(filter, slot::FILTER_JOIN, "pp", &[0, 0]);
    if found {
        super::control::filter_gone(mem, id, filter);
        mem.release(filter);
        mem.changed(id);
    }
    S_OK
}

/// Whether the pin's filter is in the graph.
fn has_pin(mem: &mut Mem, id: u32, pin: u64) -> bool {
    let Some(filter) = mem.filter_of(pin) else { return false };
    let known = mem.with_graph(id, |graph| graph.filters.iter().any(|f| f.filter == filter));
    mem.release(filter);
    known == Some(true)
}

/// IFilterGraph::ConnectDirect(out, in, media type or NULL): what the
/// first pin's Connect says. (An input pin given first is asked just the
/// same, `ConnectDirect in out`.)
fn connect_direct(mem: &mut Mem, id: u32, from: u64, to: u64, media_type: u64) -> u32 {
    if from == 0 || to == 0 {
        return E_POINTER;
    }
    if !has_pin(mem, id, from) || !has_pin(mem, id, to) {
        return VFW_E_NOT_IN_GRAPH;
    }
    mem.with_graph(id, |graph| graph.connecting += 1);
    let hr = mem.method(from, slot::PIN_CONNECT, "pp", &[to, media_type]);
    mem.with_graph(id, |graph| graph.connecting -= 1);
    if !failed(hr) {
        mem.changed(id);
    }
    hr
}

/// The output pin rendered with the filters in the graph: connected to
/// the first unconnected input that takes it.
fn render(mem: &mut Mem, id: u32, from: u64) -> u32 {
    if from == 0 {
        return E_POINTER;
    }
    let filters = mem.held_filters(id);
    let mut done = false;
    for &filter in &filters {
        for pin in mem.pins(filter, false) {
            if !done {
                match mem.connected_to(pin) {
                    Some(peer) => mem.release(peer),
                    None => done = !failed(connect_direct(mem, id, from, pin, 0)),
                }
            }
            mem.release(pin);
        }
    }
    mem.release_all(filters);
    if done { S_OK } else { VFW_E_CANNOT_RENDER }
}

/// IFilterGraph::Reconnect and IFilterGraph2::ReconnectEx: the pin and
/// its peer disconnected and connected again. A filter asks for it from
/// inside a connection being made, so it is done on a thread of the
/// graph's when that is over.
fn reconnect(mem: &mut Mem, id: u32, pin: u64, media_type: u64) -> u32 {
    if pin == 0 {
        return E_POINTER;
    }
    let Some(peer) = mem.connected_to(pin) else { return VFW_E_NOT_CONNECTED };
    mem.release(peer);
    if mem.with_graph(id, |graph| graph.clocked.state) != Some(super::control::STOPPED) {
        return VFW_E_NOT_STOPPED;
    }
    let own_type = if media_type == 0 { 0 } else { super::alloc::copy_media_type(mem, media_type) };
    mem.add_ref(pin);
    mem.with_graph(id, |graph| graph.reconnects.push_back((pin, own_type)));
    if super::worker::start(mem, super::worker::Job::Reconnect(id)) {
        S_OK
    } else {
        reconnect_next(mem, id);
        S_OK
    }
}

/// The next pin of [`reconnect`]'s: true while there may be more.
pub(super) fn reconnect_next(mem: &mut Mem, id: u32) -> bool {
    if mem.with_graph(id, |graph| graph.connecting != 0) == Some(true) {
        return true;
    }
    let Some((pin, media_type)) = mem.with_graph(id, |graph| graph.reconnects.pop_front()).flatten() else { return false };
    if let Some(peer) = mem.connected_to(pin) {
        let (from, to) = if mem.is_output(pin) { (pin, peer) } else { (peer, pin) };
        mem.method(from, slot::PIN_DISCONNECT, "", &[]);
        mem.method(to, slot::PIN_DISCONNECT, "", &[]);
        mem.method(from, slot::PIN_CONNECT, "pp", &[to, media_type]);
        mem.changed(id);
        mem.release(peer);
    }
    super::alloc::free_media_type(mem, media_type);
    mem.release(pin);
    true
}

/// EnumFilters: a list as the graph is now.
fn enum_filters(mem: &mut Mem, id: u32, out: u64) -> u32 {
    if out == 0 {
        return E_POINTER;
    }
    sort(mem, id);
    let items = mem.held_filters(id);
    give_list(mem, items, 0, out)
}

fn give_list(mem: &mut Mem, items: Vec<u64>, at: usize, out: u64) -> u32 {
    let list = mem.new_object(Body::Filters { items, at }, 0);
    let face = mem.face(list, Iface::EnumFilters);
    mem.put_ptr(out, face);
    if list == 0 { super::E_OUTOFMEMORY } else { S_OK }
}

pub(super) fn call(mem: &mut Mem, id: u32, method: &str, a: &[u64]) -> u32 {
    match method {
        "AddFilter" => add_filter(mem, id, a[0], a[1]),
        "RemoveFilter" => remove_filter(mem, id, a[0]),
        "EnumFilters" => enum_filters(mem, id, a[0]),
        "FindFilterByName" => {
            if a[0] == 0 || a[1] == 0 {
                return E_POINTER;
            }
            let name = mem.wide(a[0]).unwrap_or_default();
            let found = mem.with_graph(id, |graph| graph.filters.iter().find(|f| f.name == name).map(|f| f.filter)).flatten().unwrap_or(0);
            mem.add_ref(found);
            mem.put_ptr(a[1], found);
            if found == 0 { VFW_E_NOT_FOUND } else { S_OK }
        }
        "ConnectDirect" => connect_direct(mem, id, a[0], a[1], a[2]),
        "Connect" => {
            let hr = connect_direct(mem, id, a[0], a[1], 0);
            // (No filter between them is found: OTW registers none.)
            if failed(hr) && hr != E_POINTER && hr != VFW_E_NOT_IN_GRAPH { VFW_E_CANNOT_CONNECT } else { hr }
        }
        "Disconnect" => {
            if a[0] == 0 {
                return E_POINTER;
            }
            mem.changed(id);
            mem.method(a[0], slot::PIN_DISCONNECT, "", &[])
        }
        "Reconnect" => reconnect(mem, id, a[0], 0),
        "ReconnectEx" => reconnect(mem, id, a[0], a[1]),
        "Render" | "RenderEx" => render(mem, id, a[0]),
        // No filter reads a file by itself.
        "RenderFile" | "AddSourceFilter" => VFW_E_UNKNOWN_FILE_TYPE,
        "SetDefaultSyncSource" => super::control::default_clock(mem, id),
        "SetLogFile" | "Abort" | "ShouldOperationContinue" => S_OK,
        _ => E_NOTIMPL, // AddSourceFilterForMoniker, SetSyncSourceEx
    }
}

/// IGraphConfig: the cache of filters taken out of the graph. The graph
/// is not changed while it runs.
pub(super) fn config_call(mem: &mut Mem, id: u32, method: &str, a: &[u64]) -> u32 {
    match method {
        "AddFilterToCache" => {
            if a[0] == 0 {
                return E_POINTER;
            }
            mem.add_ref(a[0]);
            remove_filter(mem, id, a[0]);
            mem.with_graph(id, |graph| graph.cache.push(a[0]));
            S_OK
        }
        "RemoveFilterFromCache" => {
            let found = mem.with_graph(id, |graph| graph.cache.iter().position(|&f| f == a[0]).map(|at| graph.cache.remove(at))).flatten();
            let Some(filter) = found else { return S_FALSE };
            // (Back in the graph, as the documentation has it.)
            let hr = add_filter(mem, id, filter, 0);
            mem.release(filter);
            hr
        }
        "EnumCacheFilter" => {
            if a[0] == 0 {
                return E_POINTER;
            }
            let items = mem.with_graph(id, |graph| graph.cache.clone()).unwrap_or_default();
            for &filter in &items {
                mem.add_ref(filter);
            }
            give_list(mem, items, 0, a[0])
        }
        "GetStartTime" => {
            if a[0] == 0 {
                return E_POINTER;
            }
            let start = mem.with_graph(id, |graph| graph.clocked.start).unwrap_or(0);
            mem.put_u64(a[0], start as u64);
            S_OK
        }
        _ => E_NOTIMPL,
    }
}

pub(super) fn version(mem: &mut Mem, id: u32, out: u64) -> u32 {
    if out == 0 {
        return E_POINTER;
    }
    let version = mem.with_graph(id, |graph| graph.version).unwrap_or(0);
    mem.put_u32(out, version);
    S_OK
}

/// IEnumFilters.
pub(super) fn enum_call(mem: &mut Mem, id: u32, method: &str, a: &[u64]) -> u32 {
    let (items, at) = mem
        .with_body(id, |body| match body {
            Body::Filters { items, at } => (items.clone(), *at),
            _ => (Vec::new(), 0),
        })
        .unwrap_or_default();
    let move_to = |mem: &mut Mem, to: usize| {
        mem.with_body(id, |body| {
            if let Body::Filters { at, .. } = body {
                *at = to;
            }
        });
    };
    match method {
        "Next" => {
            let wanted = a[0] as u32 as usize;
            if a[1] == 0 || (wanted != 1 && a[2] == 0) {
                return if a[1] == 0 { E_POINTER } else { E_INVALIDARG };
            }
            let given = &items[at.min(items.len())..(at + wanted.min(items.len())).min(items.len())];
            for (index, &filter) in given.iter().enumerate() {
                mem.add_ref(filter);
                let size = u64::from(mem.ptr);
                mem.put_ptr(a[1] + index as u64 * size, filter);
            }
            if a[2] != 0 {
                mem.put_u32(a[2], given.len() as u32);
            }
            move_to(mem, at + given.len());
            if given.len() == wanted { S_OK } else { S_FALSE }
        }
        "Skip" => {
            let to = at + a[0] as u32 as usize;
            move_to(mem, to.min(items.len()));
            if to <= items.len() { S_OK } else { S_FALSE }
        }
        "Reset" => {
            move_to(mem, 0);
            S_OK
        }
        "Clone" => {
            if a[0] == 0 {
                return E_POINTER;
            }
            for &filter in &items {
                mem.add_ref(filter);
            }
            give_list(mem, items, at, a[0])
        }
        _ => E_NOTIMPL,
    }
}

/// The last reference to a graph went: stopped, its filters out of it.
pub(super) fn take_apart(mem: &mut Mem, id: u32) {
    if mem.with_graph(id, |_| ()).is_none() {
        return;
    }
    // (Not while a thread of the graph's is at its filters; the turn is
    // kept, as there is no graph after this.)
    super::control::enter(mem, id, true);
    super::control::stop(mem, id);
    sort(mem, id);
    while let Some(filter) = mem.with_graph(id, |graph| graph.filters.first().map(|f| f.filter)).flatten() {
        remove_filter(mem, id, filter);
    }
    let left = mem.with_graph(id, |graph| (core::mem::take(&mut graph.cache), core::mem::take(&mut graph.reconnects), core::mem::take(&mut graph.clocked.clock), graph.events.handle));
    let Some((cache, reconnects, clock, event)) = left else { return };
    mem.release_all(cache);
    for (pin, media_type) in reconnects {
        super::alloc::free_media_type(mem, media_type);
        mem.release(pin);
    }
    mem.release(clock);
    mem.close_handle(event);
}

/// Whether the graph `id` is still there (a thread's work for it).
pub(super) fn alive(mem: &Mem, id: u32) -> bool {
    mem.ctx.shared.borrow().ext.get::<State>().objects.contains_key(&id)
}

#[cfg(test)]
#[path = "graph_tests.rs"]
mod tests;
