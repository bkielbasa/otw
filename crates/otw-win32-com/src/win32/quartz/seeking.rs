//! Where the graph is and how long it is (IMediaSeeking, IMediaPosition).
//!
//! The graph asks its renderers that can be sought (each hands it on to
//! what feeds it): the length is the longest one's, a seek goes to each.
//! Where it is now it reckons itself, from the clock.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::control::{self, RUNNING, STOPPED};
use super::iface::{self, Iface};
use super::{failed, E_FAIL, E_INVALIDARG, E_NOTIMPL, E_POINTER, S_FALSE, S_OK};
use crate::win32::oleaut::abi::Mem;
use crate::win32::winrt::guid_bytes;

const TIME_FORMAT_MEDIA_TIME: &str = "7B785574-8C82-11CF-BC0C-00AA00AC74F6";

/// IMediaSeeking's methods by vtable slot.
pub mod slot {
    pub const GET_CAPABILITIES: u32 = 3;
    pub const IS_FORMAT_SUPPORTED: u32 = 5;
    pub const GET_DURATION: u32 = 10;
    pub const GET_STOP_POSITION: u32 = 11;
    pub const SET_POSITIONS: u32 = 14;
    pub const GET_AVAILABLE: u32 = 16;
    pub const SET_RATE: u32 = 17;
    pub const GET_RATE: u32 = 18;
    pub const GET_PREROLL: u32 = 19;
}

/// SetPositions' flags.
const POSITIONING: u32 = 3;
const ABSOLUTE: u32 = 1;
const RELATIVE: u32 = 2;
const INCREMENTAL: u32 = 3;
const RETURN_TIME: u32 = 8;

/// 100 ns units in a second.
const SECOND: f64 = 1e7;

/// The renderers' IMediaSeeking in the graph's order, each held.
fn seekers(mem: &mut Mem, id: u32) -> Vec<u64> {
    let filters = mem.held_filters(id);
    let mut found = Vec::new();
    for &filter in &filters {
        if let Some(seeking) = mem.query(filter, iface::IID_IMEDIA_SEEKING) {
            if mem.is_renderer(filter) {
                found.push(seeking);
            } else {
                mem.release(seeking);
            }
        }
    }
    mem.release_all(filters);
    found
}

/// `method`, which writes a time, of every seekable renderer: the
/// largest. E_NOTIMPL when none answers.
fn largest(mem: &mut Mem, id: u32, method: u32) -> Result<i64, u32> {
    let list = seekers(mem, id);
    let mut answer = Err(E_NOTIMPL);
    for &seeking in &list {
        let time = mem.scratch(8, |mem, at| {
            let hr = mem.method(seeking, method, "p", &[at]);
            (hr, mem.u64(at) as i64)
        });
        answer = match (time, answer) {
            (Some((hr, time)), Ok(most)) if !failed(hr) => Ok(time.max(most)),
            (Some((hr, time)), _) if !failed(hr) => Ok(time),
            (_, Ok(most)) => Ok(most),
            (Some((hr, _)), Err(E_NOTIMPL)) => Err(hr),
            (_, answer) => answer,
        };
    }
    mem.release_all(list);
    answer
}

/// The media time now, not past the end.
fn current(mem: &mut Mem, id: u32) -> i64 {
    let at = control::position(mem, id);
    match largest(mem, id, slot::GET_STOP_POSITION) {
        Ok(stop) if stop > 0 => at.min(stop),
        _ => at,
    }
}

/// The renderers sought: S_OK, or the first failure (E_NOTIMPL when
/// there is none to seek). The program's times are written back when it
/// asks for them.
fn seek(mem: &mut Mem, id: u32, at: u64, at_flags: u32, stop: u64, stop_flags: u32) -> u32 {
    let list = seekers(mem, id);
    if list.is_empty() {
        return E_NOTIMPL;
    }
    let mut answer = S_OK;
    let old = control::position(mem, id);
    for (index, &seeking) in list.iter().enumerate() {
        let hr = mem.scratch(16, |mem, times| {
            // (Each renderer is given the program's times, not the ones
            // the one before it changed them to.)
            for (to, from) in [(times, at), (times + 8, stop)] {
                if from != 0 {
                    let time = mem.u64(from);
                    mem.put_u64(to, time);
                }
            }
            let hr = mem.method(seeking, slot::SET_POSITIONS, "pppp", &[times, u64::from(at_flags | RETURN_TIME), times + 8, u64::from(stop_flags)]);
            (hr, mem.u64(times) as i64, mem.u64(times + 8))
        });
        let Some((hr, reached, stopped)) = hr else {
            answer = super::E_OUTOFMEMORY;
            break;
        };
        if failed(hr) {
            answer = hr;
            break;
        }
        if index == 0 {
            if at_flags & POSITIONING != 0 {
                // (A renderer that does not give the time back leaves a
                // relative one as it was.)
                let wanted = mem.u64(at) as i64;
                let to = if at_flags & POSITIONING == RELATIVE && reached == wanted { old + wanted } else { reached };
                mem.with_graph(id, |graph| {
                    graph.clocked.position = to;
                    graph.clocked.streamed = 0;
                    graph.events.completed.clear();
                });
                if at_flags & RETURN_TIME != 0 {
                    mem.put_u64(at, to as u64);
                }
            }
            if stop_flags & RETURN_TIME != 0 && stop != 0 {
                mem.put_u64(stop, stopped);
            }
        }
    }
    mem.release_all(list);
    answer
}

/// The renderers sought to `at`, whatever the graph's state: the position
/// kept there when there is none.
pub(super) fn seek_to(mem: &mut Mem, id: u32, at: i64) {
    let done = mem.scratch(8, |mem, time| {
        mem.put_u64(time, at as u64);
        seek(mem, id, time, ABSOLUTE, 0, 0)
    });
    if done != Some(S_OK) {
        mem.with_graph(id, |graph| {
            graph.clocked.position = at;
            graph.clocked.streamed = 0;
        });
    }
}

/// IMediaSeeking::SetPositions: a running graph is paused for it and
/// goes on from there.
fn set_positions(mem: &mut Mem, id: u32, a: &[u64]) -> u32 {
    let (at_flags, stop_flags) = (a[1] as u32, a[3] as u32);
    if (at_flags & POSITIONING != 0 && a[0] == 0) || (stop_flags & POSITIONING != 0 && a[2] == 0) {
        return E_POINTER;
    }
    if at_flags & POSITIONING == INCREMENTAL {
        return E_INVALIDARG;
    }
    if !control::enter(mem, id, true) {
        return E_FAIL;
    }
    let running = mem.with_graph(id, |graph| graph.clocked.state) == Some(RUNNING);
    if running {
        control::pause_filters(mem, id);
    }
    let hr = seek(mem, id, a[0], at_flags, a[2], stop_flags);
    if running {
        control::resume(mem, id);
    }
    control::leave(mem, id);
    hr
}

/// The rate the first renderer has (the graph's own without one).
fn current_rate(mem: &mut Mem, id: u32) -> f64 {
    let list = seekers(mem, id);
    let theirs = list.first().and_then(|&seeking| {
        mem.scratch(8, |mem, at| {
            let hr = mem.method(seeking, slot::GET_RATE, "p", &[at]);
            (!failed(hr)).then(|| f64::from_bits(mem.u64(at)))
        })
        .flatten()
    });
    mem.release_all(list);
    theirs.filter(|&rate| rate != 0.0).or_else(|| mem.with_graph(id, |graph| graph.clocked.rate)).unwrap_or(1.0)
}

/// IMediaSeeking::SetRate: the renderers told while the graph is stopped;
/// it is paused or runs again after.
fn set_rate(mem: &mut Mem, id: u32, rate: f64) -> u32 {
    if rate == 0.0 || rate.is_nan() {
        return E_INVALIDARG;
    }
    if !control::enter(mem, id, true) {
        return E_FAIL;
    }
    let state = mem.with_graph(id, |graph| graph.clocked.state).unwrap_or(STOPPED);
    let old = current_rate(mem, id);
    let mut answer = S_OK;
    if rate == old {
        mem.with_graph(id, |graph| graph.clocked.rate = rate);
    } else {
        control::stop(mem, id);
        let list = seekers(mem, id);
        for &seeking in &list {
            let hr = mem.method(seeking, slot::SET_RATE, "d", &[rate.to_bits()]);
            if failed(hr) && !failed(answer) {
                answer = hr;
            }
        }
        // (One that refuses: the others go back with it.)
        if failed(answer) {
            for &seeking in &list {
                mem.method(seeking, slot::SET_RATE, "d", &[old.to_bits()]);
            }
        } else {
            mem.with_graph(id, |graph| graph.clocked.rate = rate);
        }
        mem.release_all(list);
        if state != STOPPED {
            let hr = control::pause_filters(mem, id);
            if state == RUNNING && !failed(hr) {
                control::resume(mem, id);
            } else if hr == S_FALSE {
                control::settle(mem, id, control::Then::Nothing);
            }
        }
    }
    control::leave(mem, id);
    answer
}

/// What all the renderers can do (0: there are none).
fn capabilities(mem: &mut Mem, id: u32) -> u32 {
    let list = seekers(mem, id);
    let mut all = if list.is_empty() { 0 } else { u32::MAX };
    for &seeking in &list {
        all &= mem
            .scratch(8, |mem, at| {
                let hr = mem.method(seeking, slot::GET_CAPABILITIES, "p", &[at]);
                if failed(hr) { 0 } else { mem.u32(at) }
            })
            .unwrap_or(0);
    }
    mem.release_all(list);
    all
}

/// Whether every renderer has the time format at `format`, which is media
/// time: the graph sets no other (`SetTimeFormat`).
fn format_supported(mem: &mut Mem, id: u32, format: u64) -> u32 {
    let own = mem.read(format, 16) == guid_bytes(TIME_FORMAT_MEDIA_TIME);
    let list = seekers(mem, id);
    let mut answer = match (list.is_empty(), own) {
        (true, _) => E_NOTIMPL,
        (_, false) => S_FALSE,
        _ => S_OK,
    };
    for &seeking in &list {
        if mem.method(seeking, slot::IS_FORMAT_SUPPORTED, "p", &[format]) != S_OK {
            answer = S_FALSE;
        }
    }
    mem.release_all(list);
    answer
}

fn put_time(mem: &mut Mem, at: u64, time: i64, position: bool) {
    if position {
        mem.put_u64(at, (time as f64 / SECOND).to_bits());
    } else {
        mem.put_u64(at, time as u64);
    }
}

pub(super) fn call(mem: &mut Mem, id: u32, iface: Iface, method: &str, a: &[u64]) -> u32 {
    // IMediaPosition is in seconds.
    let seconds = iface == Iface::Position;
    // (The one that takes a number and writes nothing; the rest are given
    // a place to write to or to read from.)
    if !matches!(method, "SetRate" | "SetPositions" | "GetPositions" | "GetAvailable") && !method.starts_with("put_") && a[0] == 0 {
        return E_POINTER;
    }
    let is_media_time = |mem: &mut Mem, at: u64| mem.read(at, 16) == guid_bytes(TIME_FORMAT_MEDIA_TIME);
    match method {
        "GetDuration" | "get_Duration" | "GetStopPosition" | "get_StopTime" | "GetPreroll" | "get_PrerollTime" => {
            let slot = match method {
                "GetDuration" | "get_Duration" => slot::GET_DURATION,
                "GetStopPosition" | "get_StopTime" => slot::GET_STOP_POSITION,
                _ => slot::GET_PREROLL,
            };
            let time = largest(mem, id, slot);
            put_time(mem, a[0], time.unwrap_or(0), seconds);
            time.map_or_else(|hr| hr, |_| S_OK)
        }
        "GetCurrentPosition" | "get_CurrentPosition" => {
            let at = current(mem, id);
            put_time(mem, a[0], at, seconds);
            S_OK
        }
        "GetPositions" => {
            let stop = largest(mem, id, slot::GET_STOP_POSITION);
            let at = control::position(mem, id);
            if a[0] != 0 {
                mem.put_u64(a[0], stop.map_or(at, |stop| at.min(stop.max(0))) as u64);
            }
            if a[1] != 0 {
                mem.put_u64(a[1], stop.unwrap_or(0) as u64);
            }
            stop.map_or_else(|hr| hr, |_| S_OK)
        }
        "GetAvailable" => available(mem, id, a[0], a[1]),
        "SetPositions" => set_positions(mem, id, a),
        "put_CurrentPosition" | "put_StopTime" => {
            let time = (f64::from_bits(a[0]) * SECOND) as i64;
            mem.scratch(8, |mem, at| {
                mem.put_u64(at, time as u64);
                let args = if method == "put_StopTime" { [0, 0, at, u64::from(ABSOLUTE)] } else { [at, u64::from(ABSOLUTE), 0, 0] };
                set_positions(mem, id, &args)
            })
            .unwrap_or(E_FAIL)
        }
        "SetRate" | "put_Rate" => set_rate(mem, id, f64::from_bits(a[0])),
        "GetRate" | "get_Rate" => {
            let rate = current_rate(mem, id);
            mem.put_u64(a[0], rate.to_bits());
            S_OK
        }
        "GetCapabilities" => {
            let all = capabilities(mem, id);
            mem.put_u32(a[0], all);
            S_OK
        }
        // (&wanted: the ones there are left in it) S_OK all, S_FALSE some,
        // E_FAIL none.
        "CheckCapabilities" => {
            let wanted = mem.u32(a[0]);
            let there = wanted & capabilities(mem, id);
            mem.put_u32(a[0], there);
            match there {
                0 => E_FAIL,
                _ if there == wanted => S_OK,
                _ => S_FALSE,
            }
        }
        "CanSeekForward" | "CanSeekBackward" => {
            // AM_SEEKING_CanSeekForwards, CanSeekBackwards; OATRUE is -1.
            let bit = if method == "CanSeekForward" { 2 } else { 4 };
            let can = capabilities(mem, id) & bit != 0;
            mem.put_u32(a[0], if can { u32::MAX } else { 0 });
            S_OK
        }
        "IsFormatSupported" => format_supported(mem, id, a[0]),
        "QueryPreferredFormat" | "GetTimeFormat" => {
            mem.write(a[0], &guid_bytes(TIME_FORMAT_MEDIA_TIME));
            S_OK
        }
        "IsUsingTimeFormat" => {
            if is_media_time(mem, a[0]) { S_OK } else { S_FALSE }
        }
        // (The graph counts in media time alone: frames are the program's
        // to reckon, which hears that they are not had.)
        "SetTimeFormat" => {
            if is_media_time(mem, a[0]) { S_OK } else { E_NOTIMPL }
        }
        _ => E_NOTIMPL, // ConvertTimeFormat, put_PrerollTime
    }
}

/// GetAvailable(&earliest, &latest): what every renderer has.
fn available(mem: &mut Mem, id: u32, earliest: u64, latest: u64) -> u32 {
    let list = seekers(mem, id);
    let mut both: Option<(i64, i64)> = None;
    let mut answer = E_NOTIMPL;
    for &seeking in &list {
        let times = mem.scratch(16, |mem, at| {
            let hr = mem.method(seeking, slot::GET_AVAILABLE, "pp", &[at, at + 8]);
            (hr, mem.u64(at) as i64, mem.u64(at + 8) as i64)
        });
        let Some((hr, from, to)) = times else { continue };
        if failed(hr) {
            answer = hr;
            continue;
        }
        both = Some(both.map_or((from, to), |(a, b)| (a.max(from), b.max(to))));
    }
    mem.release_all(list);
    let Some((from, to)) = both else { return answer };
    for (at, time) in [(earliest, from), (latest, to)] {
        if at != 0 {
            mem.put_u64(at, time as u64);
        }
    }
    S_OK
}

#[cfg(test)]
#[path = "seeking_tests.rs"]
mod tests;
