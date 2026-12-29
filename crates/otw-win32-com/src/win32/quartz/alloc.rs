//! `CLSID_MemoryAllocator`: a fixed number of buffers of one size, handed
//! from filter to filter as media samples. One whose last reference goes
//! is free again, and wakes who waits for one.
//!
//! A sample out of the allocator holds it. The buffers lie in one block,
//! made by Commit and freed once Decommit was called and every sample is
//! back.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::guest::INFINITE;
use super::iface::Iface;
use super::{failed, Body, State, E_INVALIDARG, E_NOTIMPL, E_OUTOFMEMORY, E_POINTER, S_FALSE, S_OK};
use crate::win32::oleaut::abi::Mem;

const VFW_E_BUFFER_OVERFLOW: u32 = 0x8004_020D;
const VFW_E_BADALIGN: u32 = 0x8004_020E;
const VFW_E_ALREADY_COMMITTED: u32 = 0x8004_020F;
const VFW_E_BUFFERS_OUTSTANDING: u32 = 0x8004_0210;
const VFW_E_NOT_COMMITTED: u32 = 0x8004_0211;
const VFW_E_SIZENOTSET: u32 = 0x8004_0212;
const VFW_E_TIMEOUT: u32 = 0x8004_022E;
const VFW_E_SAMPLE_TIME_NOT_SET: u32 = 0x8004_0249;
const VFW_E_MEDIA_TIME_NOT_SET: u32 = 0x8004_0251;
const VFW_S_NO_STOP_TIME: u32 = 0x0004_0270;

/// GetBuffer's AM_GBF_NOWAIT.
const NO_WAIT: u32 = 4;
/// The buffers' block starts at a page, whatever alignment is asked for.
const PAGE: u64 = 4096;

/// AM_SAMPLE2_PROPERTIES' dwSampleFlags.
mod flag {
    pub const SYNC_POINT: u32 = 1;
    pub const PREROLL: u32 = 2;
    pub const DISCONTINUITY: u32 = 4;
    pub const TYPE_CHANGED: u32 = 8;
    pub const TIME: u32 = 0x10;
    pub const STOP: u32 = 0x100;
}

/// ALLOCATOR_PROPERTIES: the count, the size, the alignment and the bytes
/// before each buffer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Properties {
    count: i32,
    size: i32,
    align: i32,
    prefix: i32,
}

#[derive(Debug)]
pub struct Allocator {
    properties: Properties,
    committed: bool,
    /// The block the buffers are in, as the heap gave it (0: none).
    block: u64,
    /// The samples not handed out; the last one back goes out first.
    free: Vec<u32>,
    /// How many are out.
    out: usize,
    /// Set when a sample comes back or none will.
    changed: u32,
    /// IMemAllocatorNotifyCallbackTemp, held.
    notify: u64,
}

impl Allocator {
    pub fn new(mem: &mut Mem) -> Self {
        Allocator { properties: Properties::default(), committed: false, block: 0, free: Vec::new(), out: 0, changed: mem.new_event(false, false), notify: 0 }
    }
}

#[derive(Debug, Default)]
pub struct Sample {
    allocator: u32,
    data: u64,
    size: u32,
    actual: u32,
    flags: u32,
    specific: u32,
    stream: u32,
    start: i64,
    stop: i64,
    media_time: Option<(i64, i64)>,
    /// An AM_MEDIA_TYPE of the sample's own (0: none).
    media_type: u64,
}

fn with<T>(mem: &mut Mem, id: u32, f: impl FnOnce(&mut Allocator) -> T) -> Option<T> {
    mem.with_body(id, |body| match body {
        Body::Allocator(allocator) => Some(f(allocator)),
        _ => None,
    })
    .flatten()
}

fn with_sample<T>(mem: &mut Mem, id: u32, f: impl FnOnce(&mut Sample) -> T) -> Option<T> {
    mem.with_body(id, |body| match body {
        Body::Sample(sample) => Some(f(sample)),
        _ => None,
    })
    .flatten()
}

/// Where AM_MEDIA_TYPE has its pUnk, cbFormat and pbFormat, and its size.
fn type_layout(mem: &Mem) -> (u64, u64, u64, u32) {
    if mem.ptr == 8 { (64, 72, 80, 88) } else { (60, 64, 68, 72) }
}

/// A copy of the media type at `from`, as CreateMediaType makes one (0: no
/// memory).
pub(super) fn copy_media_type(mem: &mut Mem, from: u64) -> u64 {
    let (unknown, length, format, size) = type_layout(mem);
    let to = mem.alloc(size);
    if to == 0 {
        return 0;
    }
    let bytes = mem.read(from, size as usize);
    mem.write(to, &bytes);
    let (bytes, held) = (mem.u32(from + length), mem.ptr_at(from + unknown));
    let old = mem.ptr_at(from + format);
    let copy = if bytes == 0 || old == 0 { 0 } else { mem.alloc(bytes) };
    if copy == 0 {
        mem.put_u32(to + length, 0);
    } else {
        let data = mem.read(old, bytes as usize);
        mem.write(copy, &data);
    }
    mem.put_ptr(to + format, copy);
    mem.add_ref(held);
    to
}

/// DeleteMediaType.
pub(super) fn free_media_type(mem: &mut Mem, at: u64) {
    if at == 0 {
        return;
    }
    let (unknown, _, format, _) = type_layout(mem);
    let (held, block) = (mem.ptr_at(at + unknown), mem.ptr_at(at + format));
    mem.release(held);
    mem.free(block);
    mem.free(at);
}

fn put_properties(mem: &mut Mem, at: u64, p: Properties) {
    let bytes: Vec<u8> = [p.count, p.size, p.align, p.prefix].iter().flat_map(|n| n.to_le_bytes()).collect();
    mem.write(at, &bytes);
}

/// SetProperties(&wanted, &actual): the size grows until buffer and prefix
/// are a multiple of the alignment.
fn set_properties(mem: &mut Mem, id: u32, wanted: u64, actual: u64) -> u32 {
    if wanted == 0 || actual == 0 {
        return E_POINTER;
    }
    put_properties(mem, actual, Properties::default());
    let mut number = |at: u64| mem.u32(wanted + at) as i32;
    let mut p = Properties { count: number(0), size: number(4), align: number(8), prefix: number(12) };
    // (A power of two is not asked for: 3 is taken.)
    if p.align <= 0 {
        return VFW_E_BADALIGN;
    }
    let (whole, align) = (i64::from(p.size) + i64::from(p.prefix), i64::from(p.align));
    let Ok(size) = i32::try_from((whole + align - 1).div_euclid(align) * align - i64::from(p.prefix)) else { return E_INVALIDARG };
    p.size = size;
    let hr = with(mem, id, |allocator| {
        if allocator.committed {
            return VFW_E_ALREADY_COMMITTED;
        }
        if allocator.out != 0 {
            return VFW_E_BUFFERS_OUTSTANDING;
        }
        allocator.properties = p;
        S_OK
    })
    .unwrap_or(E_INVALIDARG);
    if hr == S_OK {
        put_properties(mem, actual, p);
    }
    hr
}

fn commit(mem: &mut Mem, id: u32) -> u32 {
    let Some((p, committed, kept)) = with(mem, id, |a| (a.properties, a.committed, a.block != 0)) else { return E_INVALIDARG };
    if committed {
        return S_OK;
    }
    if p.count <= 0 || p.size <= 0 || p.align <= 0 || p.prefix < 0 {
        return VFW_E_SIZENOTSET;
    }
    // (Decommitted with samples out: the buffers are still there.)
    if !kept {
        let each = u64::from(p.size as u32) + u64::from(p.prefix as u32);
        let align = u64::from(p.align as u32).max(PAGE).next_multiple_of(u64::from(p.align as u32));
        let Ok(whole) = u32::try_from(each * u64::from(p.count as u32) + align) else { return E_OUTOFMEMORY };
        let block = mem.alloc(whole);
        if block == 0 {
            return E_OUTOFMEMORY;
        }
        let first = block.next_multiple_of(align);
        let mut free = Vec::new();
        for index in (0..u64::from(p.count as u32)).rev() {
            let data = first + index * each + u64::from(p.prefix as u32);
            let sample = Sample { allocator: id, data, size: p.size as u32, ..Default::default() };
            let object = mem.new_object(Body::Sample(sample), 0);
            if object == 0 {
                drop_samples(mem, free, block);
                return E_OUTOFMEMORY;
            }
            free.push(object);
        }
        with(mem, id, |a| {
            a.block = block;
            a.free = free;
        });
    }
    with(mem, id, |a| a.committed = true);
    S_OK
}

/// The samples that are in, and their buffers, freed.
fn drop_samples(mem: &mut Mem, samples: Vec<u32>, block: u64) {
    for sample in samples {
        mem.forget(sample);
    }
    mem.free(block);
}

/// The buffers go once the allocator is decommitted and all are back.
fn free_buffers(mem: &mut Mem, id: u32) {
    let gone = with(mem, id, |a| (!a.committed && a.out == 0).then(|| (core::mem::take(&mut a.free), core::mem::take(&mut a.block)))).flatten();
    if let Some((samples, block)) = gone {
        drop_samples(mem, samples, block);
    }
}

pub(super) fn dropped(mem: &mut Mem, allocator: Allocator) {
    drop_samples(mem, allocator.free, allocator.block);
    mem.release(allocator.notify);
    mem.close_handle(allocator.changed);
}

/// GetBuffer(&sample, start, stop, flags): a free sample, waited for
/// unless the caller will not.
fn get_buffer(mem: &mut Mem, id: u32, out: u64, flags: u32) -> u32 {
    if out == 0 {
        return E_POINTER;
    }
    mem.put_ptr(out, 0);
    loop {
        let look = with(mem, id, |a| {
            let taken = if a.committed { a.free.pop() } else { None };
            a.out += usize::from(taken.is_some());
            (a.committed, taken, !a.free.is_empty(), a.changed)
        });
        let Some((committed, taken, more, changed)) = look else { return VFW_E_NOT_COMMITTED };
        if let Some(sample) = taken {
            // (One wait is woken by one signal: the next is woken too.)
            if more {
                mem.set_event(changed);
            }
            with_sample(mem, sample, |s| {
                *s = Sample { allocator: s.allocator, data: s.data, size: s.size, actual: s.size, ..Default::default() };
            });
            mem.ctx.shared.borrow_mut().ext.get_mut::<State>().objects.entry(sample).and_modify(|object| object.refs = 1);
            mem.hold(id);
            let face = mem.face(sample, Iface::Sample);
            mem.put_ptr(out, face);
            return S_OK;
        }
        if !committed {
            mem.set_event(changed);
            return VFW_E_NOT_COMMITTED;
        }
        if flags & NO_WAIT != 0 {
            return VFW_E_TIMEOUT;
        }
        if crate::win32::sync::ending(mem.ctx, mem.memory) || !mem.wait(changed, INFINITE) {
            return VFW_E_NOT_COMMITTED;
        }
    }
}

/// The last reference to the object `id` went: if it is a sample it goes
/// back to its allocator (false: it is none).
pub(super) fn sample_released(mem: &mut Mem, id: u32) -> bool {
    let Some((allocator, media_type)) = with_sample(mem, id, |s| (s.allocator, core::mem::take(&mut s.media_type))) else { return false };
    free_media_type(mem, media_type);
    let (changed, notify) = with(mem, allocator, |a| {
        a.free.push(id);
        a.out -= 1;
        (a.changed, a.notify)
    })
    .unwrap_or_default();
    mem.set_event(changed);
    if notify != 0 {
        mem.method(notify, 3, "", &[]); // NotifyRelease
    }
    free_buffers(mem, allocator);
    mem.let_go(allocator);
    true
}

pub(super) fn call(mem: &mut Mem, id: u32, method: &str, a: &[u64]) -> u32 {
    match method {
        "SetProperties" => set_properties(mem, id, a[0], a[1]),
        "GetProperties" => {
            if a[0] == 0 {
                return E_POINTER;
            }
            let p = with(mem, id, |allocator| allocator.properties).unwrap_or_default();
            put_properties(mem, a[0], p);
            S_OK
        }
        "Commit" => commit(mem, id),
        "Decommit" => {
            let changed = with(mem, id, |allocator| {
                allocator.committed = false;
                allocator.changed
            });
            mem.set_event(changed.unwrap_or(0));
            free_buffers(mem, id);
            S_OK
        }
        "GetBuffer" => get_buffer(mem, id, a[0], a[3] as u32),
        // (A sample comes back by its own Release.)
        "ReleaseBuffer" => S_OK,
        "SetNotify" => {
            mem.add_ref(a[0]);
            let old = with(mem, id, |allocator| core::mem::replace(&mut allocator.notify, a[0]));
            mem.release(old.unwrap_or(0));
            S_OK
        }
        "GetFreeCount" => {
            if a[0] == 0 {
                return E_POINTER;
            }
            let count = with(mem, id, |allocator| allocator.properties.count.max(0) as usize - allocator.out.min(allocator.properties.count.max(0) as usize)).unwrap_or(0);
            mem.put_u32(a[0], count as u32);
            S_OK
        }
        _ => E_NOTIMPL,
    }
}

/// Whether the sample has the flag, as its Is... methods say it.
fn has(mem: &mut Mem, id: u32, flag: u32) -> u32 {
    if with_sample(mem, id, |s| s.flags & flag != 0) == Some(true) { S_OK } else { S_FALSE }
}

fn set_flag(mem: &mut Mem, id: u32, flag: u32, on: bool) -> u32 {
    with_sample(mem, id, |s| s.flags = if on { s.flags | flag } else { s.flags & !flag });
    S_OK
}

/// A time given by address (None: NULL).
fn time_at(mem: &mut Mem, at: u64) -> Option<i64> {
    (at != 0).then(|| mem.u64(at) as i64)
}

fn set_media_type(mem: &mut Mem, id: u32, from: u64) -> u32 {
    let new = if from == 0 { 0 } else { copy_media_type(mem, from) };
    if from != 0 && new == 0 {
        return E_OUTOFMEMORY;
    }
    let old = with_sample(mem, id, |s| core::mem::replace(&mut s.media_type, new));
    free_media_type(mem, old.unwrap_or(0));
    set_flag(mem, id, flag::TYPE_CHANGED, new != 0)
}

/// Where AM_SAMPLE2_PROPERTIES has its pMediaType, pbBuffer and cbBuffer,
/// and its size.
fn sample_layout(mem: &Mem) -> (usize, usize, usize, usize) {
    if mem.ptr == 8 { (40, 48, 56, 64) } else { (36, 40, 44, 48) }
}

/// GetProperties(size, properties): as much of them as there is room for.
fn sample_properties(mem: &mut Mem, id: u32, size: u32, out: u64) -> u32 {
    if size == 0 {
        return S_OK;
    }
    if out == 0 {
        return E_POINTER;
    }
    let (kind, buffer, length, whole) = sample_layout(mem);
    let size = (size as usize).min(whole);
    let pointer = mem.ptr as usize;
    let bytes = with_sample(mem, id, |s| {
        let mut bytes = vec![0; whole];
        let mut put = |at: usize, value: &[u8]| bytes[at..at + value.len()].copy_from_slice(value);
        put(0, &(size as u32).to_le_bytes());
        put(4, &s.specific.to_le_bytes());
        put(8, &s.flags.to_le_bytes());
        put(12, &s.actual.to_le_bytes());
        put(16, &s.start.to_le_bytes());
        put(24, &s.stop.to_le_bytes());
        put(32, &s.stream.to_le_bytes());
        put(kind, &s.media_type.to_le_bytes()[..pointer]);
        put(buffer, &s.data.to_le_bytes()[..pointer]);
        put(length, &s.size.to_le_bytes());
        bytes
    });
    mem.write(out, &bytes.unwrap_or_default()[..size]);
    S_OK
}

/// SetProperties(size, properties): the members `size` reaches. The buffer
/// is the allocator's and cannot be changed.
fn set_sample_properties(mem: &mut Mem, id: u32, size: u32, from: u64) -> u32 {
    if from == 0 {
        return E_POINTER;
    }
    let (kind, buffer, length, whole) = sample_layout(mem);
    let size = (size as usize).min(whole);
    let pointer = mem.ptr as usize;
    let bytes = mem.read(from, size);
    let member = |at: usize, len: usize| -> Option<u64> {
        let part = bytes.get(at..at + len)?;
        Some(part.iter().rev().fold(0, |all, &byte| all << 8 | u64::from(byte)))
    };
    let (own, own_size) = with_sample(mem, id, |s| (s.data, s.size)).unwrap_or_default();
    let other_buffer = member(buffer, pointer).is_some_and(|at| at != 0 && at != own);
    let other_size = member(length, 4).is_some_and(|n| n != 0 && n as u32 != own_size);
    if other_buffer || other_size || member(12, 4).is_some_and(|n| n as u32 > own_size) {
        return E_INVALIDARG;
    }
    if let Some(media_type) = member(kind, pointer) {
        // (The one it already has, handed back, stays.)
        if media_type == 0 || with_sample(mem, id, |s| s.media_type) != Some(media_type) {
            let hr = set_media_type(mem, id, media_type);
            if failed(hr) {
                return hr;
            }
        }
    }
    with_sample(mem, id, |s| {
        if let Some(value) = member(4, 4) {
            s.specific = value as u32;
        }
        if let Some(value) = member(8, 4) {
            let changed = if s.media_type != 0 { flag::TYPE_CHANGED } else { 0 };
            s.flags = value as u32 & !flag::TYPE_CHANGED | changed;
        }
        if let Some(value) = member(12, 4) {
            s.actual = value as u32;
        }
        if let Some(value) = member(16, 8) {
            s.start = value as i64;
        }
        if let Some(value) = member(24, 8) {
            s.stop = value as i64;
        }
        if let Some(value) = member(32, 4) {
            s.stream = value as u32;
        }
    });
    S_OK
}

/// IMediaSample2. (GetSize and GetActualDataLength return the length.)
pub(super) fn sample_call(mem: &mut Mem, id: u32, method: &str, a: &[u64]) -> u32 {
    match method {
        "GetPointer" => {
            if a[0] == 0 {
                return E_POINTER;
            }
            let data = with_sample(mem, id, |s| s.data).unwrap_or(0);
            mem.put_ptr(a[0], data);
            S_OK
        }
        "GetSize" => with_sample(mem, id, |s| s.size).unwrap_or(0),
        "GetActualDataLength" => with_sample(mem, id, |s| s.actual).unwrap_or(0),
        "SetActualDataLength" => {
            let length = a[0] as u32;
            let fits = with_sample(mem, id, |s| {
                let fits = length <= s.size;
                if fits {
                    s.actual = length;
                }
                fits
            });
            if fits == Some(true) { S_OK } else { VFW_E_BUFFER_OVERFLOW }
        }
        "GetTime" => {
            if a[0] == 0 || a[1] == 0 {
                return E_POINTER;
            }
            let (flags, start, stop) = with_sample(mem, id, |s| (s.flags, s.start, s.stop)).unwrap_or_default();
            if flags & flag::TIME == 0 {
                return VFW_E_SAMPLE_TIME_NOT_SET;
            }
            let ends = flags & flag::STOP != 0;
            mem.put_u64(a[0], start as u64);
            mem.put_u64(a[1], if ends { stop } else { start.wrapping_add(1) } as u64);
            if ends { S_OK } else { VFW_S_NO_STOP_TIME }
        }
        "SetTime" => {
            let (start, stop) = (time_at(mem, a[0]), time_at(mem, a[1]));
            with_sample(mem, id, |s| {
                s.flags &= !(flag::TIME | flag::STOP);
                if let Some(start) = start {
                    s.start = start;
                    s.flags |= flag::TIME;
                    if let Some(stop) = stop {
                        s.stop = stop;
                        s.flags |= flag::STOP;
                    }
                }
            });
            S_OK
        }
        "GetMediaTime" => {
            if a[0] == 0 || a[1] == 0 {
                return E_POINTER;
            }
            let Some((start, stop)) = with_sample(mem, id, |s| s.media_time).flatten() else { return VFW_E_MEDIA_TIME_NOT_SET };
            mem.put_u64(a[0], start as u64);
            mem.put_u64(a[1], stop as u64);
            S_OK
        }
        "SetMediaTime" => {
            let times = time_at(mem, a[0]).zip(time_at(mem, a[1]));
            with_sample(mem, id, |s| s.media_time = times);
            S_OK
        }
        "IsSyncPoint" => has(mem, id, flag::SYNC_POINT),
        "IsPreroll" => has(mem, id, flag::PREROLL),
        "IsDiscontinuity" => has(mem, id, flag::DISCONTINUITY),
        "SetSyncPoint" => set_flag(mem, id, flag::SYNC_POINT, a[0] as u32 != 0),
        "SetPreroll" => set_flag(mem, id, flag::PREROLL, a[0] as u32 != 0),
        "SetDiscontinuity" => set_flag(mem, id, flag::DISCONTINUITY, a[0] as u32 != 0),
        "GetMediaType" => {
            if a[0] == 0 {
                return E_POINTER;
            }
            let own = with_sample(mem, id, |s| s.media_type).unwrap_or(0);
            let copy = if own == 0 { 0 } else { copy_media_type(mem, own) };
            mem.put_ptr(a[0], copy);
            match (own, copy) {
                (0, _) => S_FALSE,
                (_, 0) => E_OUTOFMEMORY,
                _ => S_OK,
            }
        }
        "SetMediaType" => set_media_type(mem, id, a[0]),
        "GetProperties" => sample_properties(mem, id, a[0] as u32, a[1]),
        "SetProperties" => set_sample_properties(mem, id, a[0] as u32, a[1]),
        _ => E_NOTIMPL,
    }
}

#[cfg(test)]
#[path = "alloc_tests.rs"]
mod tests;
