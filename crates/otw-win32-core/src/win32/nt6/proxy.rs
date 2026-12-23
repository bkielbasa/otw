//! Proxies (#1622): what an interface marshalled in one apartment of the
//! process is when it is unmarshalled in another, as measured on Windows
//! (`scripts/windows-oracle/com1622.c`, the `x`, `dead`, `git` and `tlb`
//! lines of `testdata/com1622-windows.txt`).
//!
//! A proxy is not the object: each call through it is handed to the
//! object's apartment (`apartment::call_in`) and runs there. Its own
//! IUnknown is the proxy manager's: AddRef and Release count the proxy's
//! references (1 after the unmarshal; 2, 3 for two AddRefs, 2, 1 for two
//! Releases), and the last Release lets the object's reference go in its
//! apartment before it returns. QueryInterface answers the proxy itself
//! for its own IID, the proxy of another interface of the same object
//! (made the first time, the object asked in its apartment), one IUnknown
//! for every interface of it (not the proxy unmarshalled: `unk-is-p=0`),
//! and E_NOINTERFACE for an interface the object lacks or that has no
//! marshaller (`psreg`). Of an apartment whose thread has ended, a call and
//! a QueryInterface fail with RPC_E_SERVER_DIED_DNE and Release answers 0;
//! of the multithreaded apartment once no thread is in it, with
//! RPC_E_DISCONNECTED (#1669).
//!
//! Each proxy is one pointer of OTW's memory: its vtable's entries are the
//! subsystem's entry points `OleProxy_0`... (one per vtable slot), shared
//! by every proxy; the slot says which method of the object it hands on
//! (its arguments as `psreg::Layout` gives them). What Windows answers for
//! the proxy manager's own interfaces (IMarshal, IClientSecurity, IMultiQI,
//! IRpcOptions, ICallFactory, IProxyManager) are `proxymgr`'s (#1670). A
//! method's arguments and results are marshalled as `proxyargs` says
//! (#1671).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use super::apartment::{self, Ended, RPC_E_DISCONNECTED};
use super::proxyargs::{self, Hop};
use super::psreg::{self, IID_IUNKNOWN};
use super::typeinfo::{read_ptr, write_ptr};
use crate::win32::ApiOutcome;
use crate::win32::{ApiContext, GuestMemory};

const S_OK: u64 = 0;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_POINTER: u64 = 0x8000_4003;
const E_OUTOFMEMORY: u64 = 0x8007_000E;

/// The entry points of a proxy's vtable: `PREFIX` and the slot.
pub const PREFIX: &str = "OleProxy_";
/// The slots a proxy has (an interface of more methods is called through
/// its first ones only).
pub const SLOTS: usize = 512;
/// The arguments a proxy's method reads (`this` included): a 32-bit one
/// takes as many off the stack as the method has.
const READ: usize = 16;

/// One proxy: the object's interface it calls (holding one reference),
/// which interface, the object's apartment and identity (its IUnknown
/// there), and the proxy's own references.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Proxy {
    pub real: u64,
    pub iid: [u8; 16],
    pub owner: u32,
    pub identity: u64,
    refs: u32,
    /// Its last Release is letting the object's reference go.
    releasing: bool,
    /// Made by CoCopyProxy: not the proxy QueryInterface finds.
    pub copy: bool,
    /// One of the proxy manager's own interfaces (`proxymgr`), not the
    /// object's.
    pub face: Option<super::proxymgr::Face>,
    /// Its blanket's impersonation level (CoSetProxyBlanket).
    pub imp: u32,
    /// Of another process's object (#1673): `real` is the entry of that
    /// process's table it calls.
    pub remote: Option<Remote>,
}

/// The process a proxy of another process's object calls (its entry there
/// the proxy's own, let go when the proxy goes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Remote {
    pub pid: u32,
}

/// A call through a proxy whose thread came off the CPU waiting: its
/// arguments as the callee has them, for the call made again.
#[derive(Debug)]
struct Pending {
    thread: u32,
    this: u64,
    slot: usize,
    original: Vec<u64>,
    prepared: proxyargs::Prepared,
}

impl Proxy {
    /// A proxy of `real` (holding its reference) with one reference of its
    /// own.
    pub fn new(real: u64, iid: [u8; 16], owner: u32, identity: u64) -> Self {
        Proxy { real, iid, owner, identity, refs: 1, releasing: false, copy: false, face: None, imp: super::proxymgr::IMP_DEFAULT, remote: None }
    }
}

/// The process's proxies, by address, and their vtable.
#[derive(Debug, Default)]
pub struct Proxies {
    vtable: u64,
    proxies: BTreeMap<u64, Proxy>,
    pending: Vec<Pending>,
    /// The last QueryInterface's thread came off the CPU (it is made again).
    again: bool,
}

/// The entry points' names, for the process image.
pub fn entry_names() -> impl Iterator<Item = String> {
    (0..SLOTS).map(|slot| format!("{PREFIX}{slot}"))
}

fn slot_of(name: &str) -> Option<usize> {
    name.strip_prefix(PREFIX)?.parse::<usize>().ok().filter(|&slot| slot < SLOTS)
}

/// Whether `name` is a proxy's method (which takes its own arguments off a
/// 32-bit caller's stack: as many as the method has).
pub fn is_method(name: &str) -> bool {
    slot_of(name).is_some()
}

pub fn arg_count(name: &str) -> Option<usize> {
    slot_of(name).map(|_| READ)
}

/// The proxy at `address`, if it is one.
pub fn get(ctx: &ApiContext, address: u64) -> Option<Proxy> {
    ctx.shared.borrow().ext.find::<Proxies>()?.proxies.get(&address).copied()
}

/// Whether an interface `iid` gets a proxy in this process: it has a
/// marshaller, and (a 32-bit one) its methods' arguments are known.
pub fn can_proxy(ctx: &ApiContext, memory: &mut dyn GuestMemory, iid: &[u8; 16]) -> bool {
    psreg::has_marshaller(ctx, iid) && (memory.ptr_size() == 8 || psreg::layout(ctx, memory, iid).is_some())
}

fn vtable(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u64 {
    let existing = ctx.shared.borrow().ext.find::<Proxies>().map_or(0, |p| p.vtable);
    if existing != 0 {
        return existing;
    }
    let size = memory.ptr_size();
    let Some(table) = ctx.shared.borrow_mut().heap.alloc(size * SLOTS as u32) else { return 0 };
    for slot in 0..SLOTS {
        let entry = ctx.builtin_proc(&format!("{PREFIX}{slot}"));
        write_ptr(memory, u64::from(table) + u64::from(size) * slot as u64, u64::from(entry));
    }
    ctx.shared.borrow_mut().ext.get_mut::<Proxies>().vtable = u64::from(table);
    u64::from(table)
}

/// A proxy of `real` (an interface `iid` of the object `identity` of
/// apartment `owner`, whose reference the proxy takes): the one the object
/// has for `iid` already (with a reference more; `real`'s is let go), else
/// a new one. 0 when there is no memory for it.
pub fn make(ctx: &ApiContext, memory: &mut dyn GuestMemory, real: u64, identity: u64, owner: u32, iid: &[u8; 16]) -> u64 {
    let existing = sibling(ctx, owner, identity, iid);
    if let Some(at) = existing {
        add_ref(ctx, at);
        release_direct(memory, real);
        return at;
    }
    add(ctx, memory, Proxy::new(real, *iid, owner, identity))
}

/// A new proxy `proxy` (its reference of the object taken): its address, 0
/// when there is no memory for it.
pub fn add(ctx: &ApiContext, memory: &mut dyn GuestMemory, proxy: Proxy) -> u64 {
    let real = proxy.real;
    let table = vtable(ctx, memory);
    let size = memory.ptr_size().max(8);
    let Some(at) = ctx.shared.borrow_mut().heap.alloc(size) else {
        if proxy.remote.is_none() {
            release_direct(memory, real);
        }
        return 0;
    };
    let at = u64::from(at);
    write_ptr(memory, at, table);
    ctx.shared.borrow_mut().ext.get_mut::<Proxies>().proxies.insert(at, proxy);
    at
}

/// The proxy the object `identity` of `owner` has for `iid`.
pub fn sibling(ctx: &ApiContext, owner: u32, identity: u64, iid: &[u8; 16]) -> Option<u64> {
    let shared = ctx.shared.borrow();
    let proxies = &shared.ext.find::<Proxies>()?.proxies;
    proxies.iter().find(|(_, p)| p.owner == owner && p.identity == identity && p.iid == *iid && !p.releasing && !p.copy && p.remote.is_none()).map(|(&at, _)| at)
}

/// The proxy process `pid`'s object `identity` of apartment `owner` there
/// has for `iid` here (#1673), at no references too (kept until each of
/// the object's proxies is).
pub fn remote_sibling(ctx: &ApiContext, pid: u32, owner: u32, identity: u64, iid: &[u8; 16]) -> Option<u64> {
    let shared = ctx.shared.borrow();
    let proxies = &shared.ext.find::<Proxies>()?.proxies;
    proxies.iter().find(|(_, p)| p.owner == owner && p.identity == identity && p.iid == *iid && !p.copy && p.face.is_none() && p.remote.is_some_and(|r| r.pid == pid)).map(|(&at, _)| at)
}

/// One of the object's proxies (not a copy, not the manager's), if any.
pub fn any_of(ctx: &ApiContext, owner: u32, identity: u64) -> Option<u64> {
    let shared = ctx.shared.borrow();
    let proxies = &shared.ext.find::<Proxies>()?.proxies;
    proxies.iter().find(|(_, p)| p.owner == owner && p.identity == identity && !p.releasing && !p.copy && p.face.is_none()).map(|(&at, _)| at)
}

/// The proxy at `at` changed by `change`.
pub fn update(ctx: &ApiContext, at: u64, change: impl FnOnce(&mut Proxy)) {
    if let Some(proxy) = ctx.shared.borrow_mut().ext.get_mut::<Proxies>().proxies.get_mut(&at) {
        change(proxy);
    }
}

pub fn add_ref(ctx: &ApiContext, at: u64) -> u64 {
    let mut shared = ctx.shared.borrow_mut();
    match shared.ext.get_mut::<Proxies>().proxies.get_mut(&at) {
        Some(proxy) => {
            proxy.refs = proxy.refs.saturating_add(1);
            u64::from(proxy.refs)
        }
        None => 0,
    }
}

/// Method `slot` of an object, called on this thread.
pub fn method(memory: &mut dyn GuestMemory, object: u64, slot: u32) -> u64 {
    let size = u64::from(memory.ptr_size());
    let vtable = read_ptr(memory, object);
    read_ptr(memory, vtable + u64::from(slot) * size)
}

pub fn release_direct(memory: &mut dyn GuestMemory, object: u64) {
    if object != 0 {
        let release = method(memory, object, 2);
        let _ = memory.call_guest_at(release, &[object]);
    }
}

pub fn add_ref_direct(memory: &mut dyn GuestMemory, object: u64) {
    if object == 0 {
        return;
    }
    let add_ref = method(memory, object, 1);
    let _ = memory.call_guest_at(add_ref, &[object]);
}

/// QueryInterface of a program's object on this thread: its HRESULT and
/// the interface.
pub fn query_direct(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, iid: &[u8; 16]) -> (u64, u64) {
    let Some(scratch) = ctx.shared.borrow_mut().heap.alloc(32) else { return (E_OUTOFMEMORY, 0) };
    let at = u64::from(scratch);
    let _ = memory.write_bytes_at(at, iid);
    write_ptr(memory, at + 16, 0);
    let query = method(memory, object, 0);
    let hr = memory.call_guest_at(query, &[object, at, at + 16]).map_or(E_NOINTERFACE, |v| v & 0xFFFF_FFFF);
    let interface = read_ptr(memory, at + 16);
    ctx.shared.borrow_mut().heap.free(scratch);
    (hr, if hr == S_OK { interface } else { 0 })
}

/// The object's IUnknown pointer in its apartment (on its thread): what
/// tells its proxies apart from another object's.
pub fn identity_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) -> u64 {
    if let Some(proxy) = get(ctx, object) {
        return proxy.identity;
    }
    let (_, unknown) = query_direct(ctx, memory, object, &IID_IUNKNOWN);
    release_direct(memory, unknown);
    if unknown == 0 {
        object
    } else {
        unknown
    }
}

/// A proxy marshalled again (CoMarshalInterface, the global interface
/// table): the object's interface `iid` (with a reference), its apartment
/// and identity. None when `object` is no proxy.
pub fn remarshal(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, iid: &[u8; 16]) -> Option<Result<(u64, u32, u64), u64>> {
    let proxy = get(ctx, object)?;
    if proxy.real == 0 {
        return Some(Err(cut(ctx, &proxy)));
    }
    // (Another process's object is no object here: `xcall` names its
    // entry there.)
    if proxy.remote.is_some() {
        return Some(Err(super::xcall::E_NOTIMPL));
    }
    if !psreg::has_marshaller(ctx, iid) {
        return Some(Err(psreg::REGDB_E_IIDNOTREG));
    }
    if *iid == proxy.iid {
        add_ref_direct(memory, proxy.real);
        return Some(Ok((proxy.real, proxy.owner, proxy.identity)));
    }
    let (hr, interface) = query_direct(ctx, memory, proxy.real, iid);
    Some(if interface == 0 { Err(if hr == S_OK { E_NOINTERFACE } else { hr }) } else { Ok((interface, proxy.owner, proxy.identity)) })
}

/// An interface marshalled in apartment `owner` (`interface`, an
/// interface `marshalled` of the object `identity`) had in another
/// apartment as `target`: its HRESULT and a proxy (the reference the
/// marshal holds handed over when `holds`, else one of its own). None when
/// no proxy can be made for `target` here (a 32-bit program's interface
/// whose methods are not known): the caller gives the interface itself.
#[allow(clippy::too_many_arguments)]
pub fn unmarshalled(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    interface: u64,
    identity: u64,
    owner: u32,
    marshalled: &[u8; 16],
    target: &[u8; 16],
    holds: bool,
) -> Option<(u64, u64)> {
    if !psreg::has_marshaller(ctx, target) {
        if holds {
            release_direct(memory, interface);
        }
        return Some((E_NOINTERFACE, 0));
    }
    if !can_proxy(ctx, memory, target) {
        return None;
    }
    let real = if target == marshalled {
        if !holds {
            add_ref_direct(memory, interface);
        }
        interface
    } else {
        let (hr, found) = query_direct(ctx, memory, interface, target);
        if holds {
            release_direct(memory, interface);
        }
        if found == 0 {
            return Some((if hr == S_OK { E_NOINTERFACE } else { hr }, 0));
        }
        found
    };
    let proxy = make(ctx, memory, real, identity, owner, target);
    Some(if proxy == 0 { (E_OUTOFMEMORY, 0) } else { (S_OK, proxy) })
}

/// A call of a proxy's method: what it returns and the 32-bit stack slots
/// it takes off.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let slot = slot_of(name)?;
    // (A 64-bit caller's floating-point arguments, before any call of
    // OTW's changes them.)
    let xmm: [u64; 4] = if memory.ptr_size() == 8 && !memory.is_arm64() { [memory.xmm(0), memory.xmm(1), memory.xmm(2), memory.xmm(3)] } else { [0; 4] };
    let this = a.first().copied().unwrap_or(0);
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let Some(proxy) = get(ctx, this) else {
        return Some(ApiOutcome::wide(RPC_E_DISCONNECTED, 1));
    };
    // The proxy manager's own interfaces (#1670).
    if let Some(face) = proxy.face {
        let pops = super::proxymgr::slots(face, slot);
        let value = match slot {
            0 => query(ctx, memory, this, proxy, arg(1), arg(2)),
            1 => add_ref(ctx, this),
            2 => release(ctx, memory, this),
            _ => super::proxymgr::method(ctx, memory, face, this, slot, a),
        };
        return Some(ApiOutcome::wide(value, pops));
    }
    let layout = psreg::layout(ctx, memory, &proxy.iid);
    let shape = layout.as_ref().and_then(|l| l.shape(slot));
    let pops = usize::from(shape.map_or(1, |s| s.slots));
    let value = match slot {
        0 => query(ctx, memory, this, proxy, arg(1), arg(2)),
        1 => add_ref(ctx, this),
        2 => release(ctx, memory, this),
        // Of another process's object: the call goes there (#1673).
        _ if proxy.remote.is_some() => {
            let count = if memory.ptr_size() == 8 { READ } else { pops.min(READ) };
            let original: Vec<u64> = (0..count).map(arg).collect();
            let floats = shape.map_or([false; 4], |s| if memory.ptr_size() == 8 { s.floats } else { [false; 4] });
            let described = layout.as_ref().map_or(&[][..], |l| l.args(slot)).to_vec();
            let whole = layout.as_ref().is_some_and(|l| l.whole(slot));
            super::xcall::call(ctx, memory, this, &proxy, slot, &original, super::xcall::Described { args: &described, whole, floats, xmm })
        }
        // Of an apartment that ended (#1674).
        _ if proxy.real == 0 => {
            // (A call made before it ended, made again: its copies go.)
            let me = memory.current_thread();
            let pending = {
                let mut shared = ctx.shared.borrow_mut();
                let list = &mut shared.ext.get_mut::<Proxies>().pending;
                list.iter().position(|p| p.thread == me && p.this == this && p.slot == slot).map(|index| list.remove(index).prepared)
            };
            if let Some(prepared) = pending {
                proxyargs::discard(ctx, memory, prepared);
            }
            cut(ctx, &proxy)
        }
        _ => {
            let function = method(memory, proxy.real, slot as u32);
            let count = if memory.ptr_size() == 8 { READ } else { pops.min(READ) };
            let original: Vec<u64> = (0..count).map(arg).collect();
            let me = memory.current_thread();
            let hop = Hop { from: apartment::here(ctx, memory), to: proxy.owner };
            // The call made again after its thread came off the CPU: its
            // arguments as they were made for it.
            let pending = {
                let mut shared = ctx.shared.borrow_mut();
                let list = &mut shared.ext.get_mut::<Proxies>().pending;
                list.iter().position(|p| p.thread == me && p.this == this && p.slot == slot && p.original == original).map(|index| list.remove(index).prepared)
            };
            let prepared = pending.unwrap_or_else(|| {
                let mut given = original.clone();
                given[0] = proxy.real;
                let described = layout.as_ref().map_or(&[][..], |l| l.args(slot));
                proxyargs::prepare(ctx, memory, described, &given, hop)
            });
            let mut args = prepared.args.clone();
            let mut floats = vec![false; count];
            if let Some(shape) = shape.filter(|_| memory.ptr_size() == 8) {
                for position in 1..4 {
                    if shape.floats[position] {
                        args[position] = xmm[position];
                        floats[position] = true;
                    }
                }
            }
            match apartment::call_in(ctx, memory, proxy.owner, function, &args, &floats) {
                Ended::Done(value) => {
                    proxyargs::finish(ctx, memory, prepared, value & 0xFFFF_FFFF, hop);
                    value
                }
                ended @ (Ended::Died | Ended::Disconnected) => {
                    proxyargs::discard(ctx, memory, prepared);
                    ended.failure()
                }
                Ended::Again => {
                    ctx.shared.borrow_mut().ext.get_mut::<Proxies>().pending.push(Pending { thread: me, this, slot, original, prepared });
                    0
                }
            }
        }
    };
    Some(ApiOutcome::wide(value, pops))
}

/// QueryInterface(riid, &out) of the proxy at `this` (IMultiQI's): None
/// when the thread came off the CPU waiting for the object (the call is
/// made again).
pub fn query_interface(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, riid: u64, out: u64) -> Option<u64> {
    let Some(proxy) = get(ctx, this) else { return Some(RPC_E_DISCONNECTED) };
    ctx.shared.borrow_mut().ext.get_mut::<Proxies>().again = false;
    let hr = query(ctx, memory, this, proxy, riid, out);
    let again = std::mem::take(&mut ctx.shared.borrow_mut().ext.get_mut::<Proxies>().again);
    (!again).then_some(hr)
}

/// The proxy's QueryInterface(riid, &out).
fn query(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, proxy: Proxy, riid: u64, out: u64) -> u64 {
    if out == 0 || riid == 0 {
        return E_POINTER;
    }
    let mut iid = [0u8; 16];
    if let Some(bytes) = memory.read_bytes_at(riid, 16) {
        iid.copy_from_slice(&bytes);
    }
    // (A copy's own IID: the proxy QueryInterface finds, as on Windows.)
    let found = if iid == proxy.iid && !proxy.copy {
        Some(this)
    } else {
        match proxy.remote {
            Some(remote) => remote_sibling(ctx, remote.pid, proxy.owner, proxy.identity, &iid),
            None => sibling(ctx, proxy.owner, proxy.identity, &iid),
        }
    };
    if let Some(at) = found {
        add_ref(ctx, at);
        write_ptr(memory, out, at);
        return S_OK;
    }
    // The proxy manager's own interfaces (#1670).
    if let Some(face) = super::proxymgr::face_of(&iid) {
        let made = super::proxymgr::make_face(ctx, memory, proxy, face, &iid);
        write_ptr(memory, out, made);
        return if made == 0 { E_OUTOFMEMORY } else { S_OK };
    }
    if !psreg::has_marshaller(ctx, &iid) {
        write_ptr(memory, out, 0);
        return E_NOINTERFACE;
    }
    if proxy.real == 0 {
        write_ptr(memory, out, 0);
        return cut(ctx, &proxy);
    }
    // Another process's object: asked there (#1673).
    if let Some(remote) = proxy.remote {
        return match super::xcall::query(ctx, memory, &proxy, remote, &iid) {
            Some(Ok(made)) => {
                write_ptr(memory, out, made);
                S_OK
            }
            Some(Err(hr)) => {
                write_ptr(memory, out, 0);
                hr
            }
            None => {
                ctx.shared.borrow_mut().ext.get_mut::<Proxies>().again = true;
                0
            }
        };
    }
    // The object asked in its apartment (the caller's riid and out
    // pointer: the call made again after its thread came off the CPU finds
    // it on its way).
    let function = method(memory, proxy.real, 0);
    let hr = match apartment::call_in(ctx, memory, proxy.owner, function, &[proxy.real, riid, out], &[]) {
        Ended::Done(hr) => hr & 0xFFFF_FFFF,
        ended @ (Ended::Died | Ended::Disconnected) => {
            write_ptr(memory, out, 0);
            return ended.failure();
        }
        Ended::Again => {
            ctx.shared.borrow_mut().ext.get_mut::<Proxies>().again = true;
            return 0;
        }
    };
    let real = read_ptr(memory, out);
    if hr != S_OK || real == 0 {
        write_ptr(memory, out, 0);
        return if hr == S_OK { E_NOINTERFACE } else { hr };
    }
    // (A 32-bit program's interface whose methods are not known: the
    // object's own.)
    if !can_proxy(ctx, memory, &iid) {
        return S_OK;
    }
    let made = make(ctx, memory, real, proxy.identity, proxy.owner, &iid);
    write_ptr(memory, out, made);
    if made == 0 {
        E_OUTOFMEMORY
    } else {
        S_OK
    }
}

/// The proxy's Release: its count; at none the object's reference is let
/// go in its apartment and the proxy is gone.
pub fn release_proxy(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64) {
    release(ctx, memory, this);
}

fn release(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64) -> u64 {
    if get(ctx, this).is_some_and(|p| p.remote.is_some()) {
        return release_remote(ctx, memory, this);
    }
    let proxy = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(proxy) = shared.ext.get_mut::<Proxies>().proxies.get_mut(&this) else { return 0 };
        if !proxy.releasing {
            if proxy.refs > 1 {
                proxy.refs -= 1;
                return u64::from(proxy.refs);
            }
            proxy.releasing = true;
        }
        *proxy
    };
    // (A proxy of an apartment that ended holds no reference.)
    if proxy.real != 0 {
        let function = method(memory, proxy.real, 2);
        if apartment::call_in(ctx, memory, proxy.owner, function, &[proxy.real], &[]) == Ended::Again {
            return 0;
        }
    }
    let mut shared = ctx.shared.borrow_mut();
    shared.ext.get_mut::<Proxies>().proxies.remove(&this);
    shared.heap.free(this as u32);
    0
}

/// The Release of a proxy of another process's object, as measured on
/// Windows (com1622.c round `xp`, #1673): its count; at none it stays (a
/// QueryInterface of its IID finds it again, the other process gone too)
/// until every proxy of the object is at none; then they go, and the
/// entries they held in the other process are let go there.
fn release_remote(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64) -> u64 {
    let gone: Vec<(u64, Proxy)> = {
        let mut shared = ctx.shared.borrow_mut();
        let proxies = &mut shared.ext.get_mut::<Proxies>().proxies;
        let Some(proxy) = proxies.get_mut(&this) else { return 0 };
        if proxy.refs > 1 {
            proxy.refs -= 1;
            return u64::from(proxy.refs);
        }
        proxy.refs = 0;
        let (owner, identity, pid) = (proxy.owner, proxy.identity, proxy.remote.map(|r| r.pid));
        let same = |p: &Proxy| p.owner == owner && p.identity == identity && p.remote.map(|r| r.pid) == pid;
        if proxies.values().any(|p| same(p) && p.refs > 0) {
            return 0;
        }
        let all: Vec<u64> = proxies.iter().filter(|(_, p)| same(p)).map(|(&at, _)| at).collect();
        all.into_iter().filter_map(|at| proxies.remove(&at).map(|p| (at, p))).collect()
    };
    let mut held: Vec<u64> = Vec::new();
    let mut to = None;
    for (at, proxy) in &gone {
        ctx.shared.borrow_mut().heap.free(*at as u32);
        if let Some(remote) = proxy.remote {
            to = Some((remote.pid, proxy.owner));
            if !held.contains(&proxy.real) {
                held.push(proxy.real);
            }
        }
    }
    if let Some((pid, owner)) = to {
        super::xcall::let_go(ctx, memory, pid, owner, held, false);
    }
    0
}

/// The proxies of this process's object `identity` let their references
/// go and fail their calls from now on (CoDisconnectObject, #1673).
pub fn disconnect_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, identity: u64) {
    let held: Vec<u64> = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(proxies) = shared.ext.find_mut::<Proxies>() else { return };
        proxies.proxies.values_mut().filter(|p| p.identity == identity && p.remote.is_none() && p.real != 0).map(|p| std::mem::take(&mut p.real)).collect()
    };
    for real in held {
        release_direct(memory, real);
    }
}

/// A proxy of another process's object (`proxy`: its entry there, IID,
/// owner and identity): the one the object has for that IID already (a
/// reference more; `proxy`'s entry let go), else a new one. 0 when there
/// is no memory for it.
pub fn make_remote(ctx: &ApiContext, memory: &mut dyn GuestMemory, proxy: Proxy) -> u64 {
    let pid = proxy.remote.map_or(0, |r| r.pid);
    if let Some(at) = remote_sibling(ctx, pid, proxy.owner, proxy.identity, &proxy.iid) {
        add_ref(ctx, at);
        if let Some(remote) = proxy.remote {
            super::xcall::let_go(ctx, memory, remote.pid, proxy.owner, vec![proxy.real], false);
        }
        return at;
    }
    add(ctx, memory, proxy)
}

/// What a call through a proxy of an apartment that ended answers: as a
/// call into it does (RPC_E_SERVER_DIED_DNE once its thread is gone),
/// RPC_E_DISCONNECTED while it is not there.
fn cut(ctx: &ApiContext, proxy: &Proxy) -> u64 {
    apartment::gone(ctx, proxy.owner).unwrap_or(Ended::Disconnected).failure()
}

/// Apartment `apartment` ended (#1674): the proxies of its objects let
/// their references go (on its thread, which ends it) and fail their calls
/// from now on.
pub fn disconnect(ctx: &ApiContext, memory: &mut dyn GuestMemory, apartment: u32) {
    let held: Vec<u64> = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(proxies) = shared.ext.find_mut::<Proxies>() else { return };
        proxies.proxies.values_mut().filter(|p| p.owner == apartment && p.real != 0).map(|p| std::mem::take(&mut p.real)).collect()
    };
    for real in held {
        release_direct(memory, real);
    }
}

#[cfg(test)]
#[path = "proxy_tests.rs"]
mod tests;
