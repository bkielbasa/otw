//! COM calls between processes (#1673), as measured on Windows
//! (`scripts/windows-oracle/com1622.c`, the `xp` lines of
//! `testdata/com1622-windows.txt`): data a process marshalled
//! (MSHCTX_LOCAL, and MSHCTX_INPROC data too) unmarshals in another to a
//! proxy whose calls run in the object's apartment there: on the thread of
//! a single-threaded one, when it next dispatches its channel window's
//! message (WM_USER posted to it from the calling process), on a thread of
//! COM's own of the multithreaded one. The callee's CoGetCallerTID answers
//! S_FALSE and the caller's thread. The caller waits, in a single-threaded
//! apartment carrying out meanwhile what other threads send it and the
//! calls made into its own apartment (not what is posted to it), as for a
//! call into another apartment of its own process.
//!
//! The proxy counts its own references (AddRef and Release do not reach
//! the object); the interfaces QueryInterface finds for it are asked of the
//! object once and kept (a proxy at no references is found again) until
//! every proxy of the object is let go: then the references they hold in
//! the other process go there too. CoDisconnectObject there lets them go
//! at once: a call then fails with RPC_E_DISCONNECTED and a QueryInterface
//! with RPC_E_INVALID_OBJECT. Once that process is gone, a call and an
//! unmarshal of its data fail with RPC_S_SERVER_UNAVAILABLE (0x800706BA).
//!
//! A call carries its arguments by its method's description
//! (`psreg::Layout`: the system interfaces', a type library's, a proxy
//! DLL's): values as they are, the memory a pointer argument points at,
//! interfaces as OBJREFs (each process has the other's as proxies), BSTRs,
//! VARIANTs of plain values, BSTRs and interfaces, and IDispatch::Invoke's
//! DISPPARAMS. A method whose arguments are not all described (or one
//! described as an array, a SAFEARRAY or a VT_BYREF VARIANT) is not
//! carried: E_NOTIMPL.
//!
//! Out-of-process activation (#1793, `localsrv`) asks the server's class
//! object to make its object there ([`create`]: IClassFactory::
//! CreateInstance run in the class object's apartment, the object
//! exported) and gives the client a proxy of it.
//!
//! The wire between the processes is the kernel's: a table every process
//! sees ([`Wire`]), the calls in it addressed by process and apartment.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

use super::apartment::{self, MTA, WM_USER};
use super::marshal::{self, Named};
use super::proxy::{self, Proxy, Remote};
use super::psreg::{Arg, Iid, IID_IDISPATCH, IID_IUNKNOWN};
use super::typeinfo::{read_ptr, write_ptr};
use crate::win32::{kobj, ApiContext, GuestMemory};

pub const E_NOTIMPL: u64 = 0x8000_4001;
pub const RPC_S_SERVER_UNAVAILABLE: u64 = 0x8007_06BA;
const RPC_E_DISCONNECTED: u64 = 0x8001_0108;
pub const RPC_E_INVALID_OBJECT: u64 = 0x8001_0114;
const S_OK: u64 = 0;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_OUTOFMEMORY: u64 = 0x8007_000E;
const CO_E_OBJNOTCONNECTED: u64 = 0x8004_01FD;
const IID_ICLASSFACTORY: [u8; 16] = [1, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

const VT_BSTR: u16 = 8;
const VT_DISPATCH: u16 = 9;
const VT_UNKNOWN: u16 = 13;

/// What a process asks of another.
#[derive(Debug, Clone, PartialEq, Eq)]
enum What {
    /// Method `slot` of the interface entry `entry` holds, its arguments
    /// `request` (`floats`: those a 64-bit callee takes in XMM registers).
    Method { entry: u64, slot: u16, request: Vec<u8>, floats: [bool; 4] },
    /// QueryInterface of the interface entry `entry` holds: a new entry.
    Query { entry: u64, iid: [u8; 16] },
    /// The entries let go (their proxies gone; `data`: CoReleaseMarshalData
    /// of a table marshal's too). Not answered.
    LetGo { entries: Vec<u64>, data: bool },
    /// An object of the class whose class object `entry` holds, as `iid`
    /// (its IClassFactory::CreateInstance there, #1793): a new entry.
    Create { entry: u64, iid: [u8; 16] },
}

/// One call on the wire.
#[derive(Debug, Clone)]
struct Wired {
    id: u64,
    /// The calling process and thread, and whether that thread is a
    /// single-threaded apartment's.
    from: u32,
    thread: u32,
    sta_caller: bool,
    /// The process and apartment called.
    to: u32,
    apartment: u32,
    what: What,
    /// The caller's call (its proxy, method and arguments as made): the
    /// call made again after its thread came off the CPU finds it.
    key: Key,
    taken: bool,
    /// The HRESULT and what came back.
    reply: Option<(u64, Vec<u8>)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Key {
    this: u64,
    slot: usize,
    args: Vec<u64>,
}

/// The calls between processes, and each single-threaded apartment's
/// channel window (by process and thread) that other processes post to.
#[derive(Debug, Default)]
pub struct Wire {
    next: u64,
    calls: Vec<Wired>,
    windows: BTreeMap<(u32, u32), u32>,
}

/// Calls on the wire not yet taken (a cheap look before the lock).
static UNTAKEN: AtomicUsize = AtomicUsize::new(0);

fn wire() -> MutexGuard<'static, Wire> {
    static WIRE: OnceLock<Mutex<Wire>> = OnceLock::new();
    WIRE.get_or_init(|| Mutex::new(Wire::default())).lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn pid(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().pid
}

fn running(pid: u32) -> bool {
    kobj::with(|k| k.running(pid))
}

/// The wake-up key of a thread waiting for its call into another process.
fn wake_key(thread: u32) -> u32 {
    0xFFFB_0000 | (thread & 0xFFFF)
}

/// An entry of apartment `apartment` was made for another process:
/// where that process posts its calls into a single-threaded one.
pub fn exported(ctx: &ApiContext, apartment: u32) {
    if apartment == MTA {
        return;
    }
    if let Some(hwnd) = apartment::window_of(ctx, apartment) {
        wire().windows.insert((pid(ctx), apartment), hwnd);
    }
}

/// How many calls of other processes wait for this process's apartment
/// `apartment`.
pub fn waiting(ctx: &ApiContext, apartment: u32) -> usize {
    if UNTAKEN.load(Ordering::Relaxed) == 0 {
        return 0;
    }
    let me = pid(ctx);
    wire().calls.iter().filter(|c| c.to == me && c.apartment == apartment && !c.taken).count()
}

/// A look whether other processes' calls wait for this process's
/// multithreaded apartment: its threads made for them.
pub fn look(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    if waiting(ctx, MTA) > 0 {
        apartment::staff_for_others(ctx, memory);
    }
}

/// The call `wired` put on the wire and its apartment told: WM_USER posted
/// to a single-threaded one's channel window, the process's threads woken.
fn send(ctx: &ApiContext, memory: &dyn GuestMemory, wired: Wired) -> u64 {
    let (to, apartment, id) = (wired.to, wired.apartment, wired.id);
    let window = {
        let mut wire = wire();
        wire.calls.push(wired);
        UNTAKEN.fetch_add(1, Ordering::Relaxed);
        wire.windows.get(&(to, apartment)).copied()
    };
    if let Some(hwnd) = window.filter(|_| apartment != MTA) {
        let message = crate::win32::xmsg::Message {
            id: 0,
            from: pid(ctx),
            thread: memory.current_thread(),
            hwnd,
            message: WM_USER,
            wparam: 0,
            lparam: 0,
            high: (0, 0),
            wide: false,
            kind: crate::win32::xmsg::Kind::Posted,
            data: None,
        };
        crate::win32::xmsg::deliver_to(to, message);
    }
    kobj::wake_process(to);
    id
}

fn new_call(ctx: &ApiContext, memory: &dyn GuestMemory, to: u32, apartment: u32, what: What, key: Key) -> Wired {
    let thread = memory.current_thread();
    let id = {
        let mut wire = wire();
        wire.next += 1;
        wire.next
    };
    Wired { id, from: pid(ctx), thread, sta_caller: apartment::here(ctx, memory) == thread, to, apartment, what, key, taken: false, reply: None }
}

/// The calling thread's call `key` already on the wire (made again after
/// its thread came off the CPU).
fn pending(ctx: &ApiContext, memory: &dyn GuestMemory, key: &Key) -> Option<u64> {
    let (me, thread) = (pid(ctx), memory.current_thread());
    wire().calls.iter().find(|c| c.from == me && c.thread == thread && c.key == *key).map(|c| c.id)
}

fn take(id: u64) -> Option<Wired> {
    let mut wire = wire();
    let at = wire.calls.iter().position(|c| c.id == id)?;
    let call = wire.calls.remove(at);
    if !call.taken {
        UNTAKEN.fetch_sub(1, Ordering::Relaxed);
    }
    Some(call)
}

/// The caller waits for its call `id` into process `to`: its reply, an
/// RPC failure (the process gone), or None: the thread came off the CPU
/// (the call is made again, and finds this one on its way).
fn wait(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u64, to: u32) -> Option<Result<(u64, Vec<u8>), u64>> {
    let me = memory.current_thread();
    let pumps = apartment::here(ctx, memory) == me;
    loop {
        let state = wire().calls.iter().find(|c| c.id == id).map(|c| c.reply.clone());
        match state {
            Some(Some(_)) => return take(id).and_then(|c| c.reply).map(Ok),
            None => return Some(Err(RPC_S_SERVER_UNAVAILABLE)),
            Some(None) => {}
        }
        if !running(to) || memory.stopping() {
            take(id);
            return Some(Err(RPC_S_SERVER_UNAVAILABLE));
        }
        if pumps {
            apartment::run_incoming(ctx, memory);
            crate::win32::user::deliver_sent(ctx, memory);
            if wire().calls.iter().any(|c| c.id == id && c.reply.is_some()) {
                continue;
            }
        }
        if crate::win32::sync::nap(ctx, memory, wake_key(me), 20) == crate::win32::sync::Nap::OffCpu {
            return None;
        }
    }
}

/// `what` asked of process `to`'s apartment `apartment` and waited for.
fn ask(ctx: &ApiContext, memory: &mut dyn GuestMemory, to: u32, apartment: u32, what: What, key: Key) -> Option<Result<(u64, Vec<u8>), u64>> {
    let id = match pending(ctx, memory, &key) {
        Some(id) => id,
        None => {
            if !running(to) {
                return Some(Err(RPC_S_SERVER_UNAVAILABLE));
            }
            let call = new_call(ctx, memory, to, apartment, what, key);
            send(ctx, memory, call)
        }
    };
    wait(ctx, memory, id, to)
}

/// Process `pid`'s entries `entries` of apartment `apartment` let go
/// there (not waited for).
pub fn let_go(ctx: &ApiContext, memory: &mut dyn GuestMemory, pid: u32, apartment: u32, entries: Vec<u64>, data: bool) {
    if entries.is_empty() || !running(pid) {
        return;
    }
    let call = new_call(ctx, memory, pid, apartment, What::LetGo { entries, data }, Key { slot: usize::MAX - 1, ..Key::default() });
    send(ctx, memory, call);
}

/// CoReleaseMarshalData of data another process marshalled.
pub fn release_data(ctx: &ApiContext, memory: &mut dyn GuestMemory, named: &Named) {
    if let (Some(pid), false) = (named.pid, named.borrowed) {
        let_go(ctx, memory, pid, named.apartment, vec![named.id], true);
    }
}

/// The OBJREF that hands on `object`'s interface `iid`, when `object` is a
/// proxy of another process's object: its entry there.
pub fn remote_objref(ctx: &ApiContext, _memory: &mut dyn GuestMemory, object: u64, iid: &[u8; 16]) -> Option<Result<Vec<u8>, u64>> {
    let proxy = proxy::get(ctx, object)?;
    let remote = proxy.remote?;
    let named = Named { pid: Some(remote.pid), id: proxy.real, identity: proxy.identity, apartment: proxy.owner, normal: false, borrowed: true };
    Some(Ok(marshal::objref(iid, &named, false)))
}

/// `interface`'s Release: a proxy's done here, another's called.
fn release(ctx: &ApiContext, memory: &mut dyn GuestMemory, interface: u64) {
    if interface == 0 {
        return;
    }
    if proxy::get(ctx, interface).is_some() {
        proxy::release_proxy(ctx, memory, interface);
    } else {
        marshal::release_any(ctx, memory, interface);
    }
}

fn named_bytes(named: &Named) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(20);
    bytes.extend_from_slice(&named.id.to_le_bytes());
    bytes.extend_from_slice(&named.identity.to_le_bytes());
    bytes.extend_from_slice(&named.apartment.to_le_bytes());
    bytes
}

/// Data another process marshalled (`named`, an interface `iid`) had here
/// as `target`: its HRESULT and a proxy. None when the thread came off the
/// CPU asking that process (the call is made again).
pub fn unmarshal(ctx: &ApiContext, memory: &mut dyn GuestMemory, named: &Named, iid: &[u8; 16], target: &[u8; 16]) -> Option<(u64, u64)> {
    let pid = named.pid?;
    if !running(pid) {
        // (A process there never was: an OBJREF naming nothing.)
        let known = kobj::with(|k| k.processes.contains_key(&pid));
        return Some((if known { RPC_S_SERVER_UNAVAILABLE } else { CO_E_OBJNOTCONNECTED }, 0));
    }
    if !super::psreg::has_marshaller(ctx, target) {
        if named.normal {
            let_go(ctx, memory, pid, named.apartment, vec![named.id], false);
        }
        return Some((E_NOINTERFACE, 0));
    }
    let entry = if named.normal && target == iid {
        named.id
    } else {
        // A table marshal's (or a proxy's marshalled on, or another
        // interface): an entry of the proxy's own, asked for.
        let key = Key { this: named.id, slot: usize::MAX, args: target.chunks(8).map(|c| u64::from_le_bytes(c.try_into().unwrap_or_default())).collect() };
        let reply = ask(ctx, memory, pid, named.apartment, What::Query { entry: named.id, iid: *target }, key)?;
        if named.normal {
            let_go(ctx, memory, pid, named.apartment, vec![named.id], false);
        }
        match reply {
            Ok((S_OK, data)) if data.len() >= 8 => u64::from_le_bytes(data[0..8].try_into().unwrap_or_default()),
            Ok((S_OK, _)) => return Some((E_NOINTERFACE, 0)),
            Ok((hr, _)) | Err(hr) => return Some((hr, 0)),
        }
    };
    let mut made = Proxy::new(entry, *target, named.apartment, named.identity);
    made.remote = Some(Remote { pid });
    let proxy = proxy::make_remote(ctx, memory, made);
    Some(if proxy == 0 { (E_OUTOFMEMORY, 0) } else { (S_OK, proxy) })
}

/// QueryInterface of `proxy` (another process's object, the proxy found
/// no sibling for `iid`): a new proxy, an error, or None: the thread came
/// off the CPU waiting.
pub fn query(ctx: &ApiContext, memory: &mut dyn GuestMemory, proxy: &Proxy, remote: Remote, iid: &[u8; 16]) -> Option<Result<u64, u64>> {
    let key = Key { this: proxy.real, slot: usize::MAX, args: iid.chunks(8).map(|c| u64::from_le_bytes(c.try_into().unwrap_or_default())).collect() };
    let reply = ask(ctx, memory, remote.pid, proxy.owner, What::Query { entry: proxy.real, iid: *iid }, key)?;
    Some(match reply {
        Ok((S_OK, data)) if data.len() >= 8 => {
            let entry = u64::from_le_bytes(data[0..8].try_into().unwrap_or_default());
            let mut made = Proxy::new(entry, *iid, proxy.owner, proxy.identity);
            made.remote = Some(remote);
            match proxy::make_remote(ctx, memory, made) {
                0 => Err(E_OUTOFMEMORY),
                at => Ok(at),
            }
        }
        Ok((S_OK, _)) => Err(E_NOINTERFACE),
        Ok((hr, _)) | Err(hr) => Err(hr),
    })
}

/// What a proxy knows of a method it calls in another process.
pub struct Described<'a> {
    pub args: &'a [(u8, Arg)],
    /// Its every argument is a value or among `args`.
    pub whole: bool,
    pub floats: [bool; 4],
    /// The caller's XMM registers (a 64-bit caller's floating-point
    /// arguments).
    pub xmm: [u64; 4],
}

/// A call through `proxy` (at `this`, of another process's object) of
/// method `slot` with `original` (`this` first): its HRESULT (0 when the
/// thread came off the CPU waiting: the call is made again).
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, proxy: &Proxy, slot: usize, original: &[u64], described: Described) -> u64 {
    let Some(remote) = proxy.remote else { return E_NOTIMPL };
    let key = Key { this, slot, args: original.to_vec() };
    let id = match pending(ctx, memory, &key) {
        Some(id) => id,
        None => {
            if !running(remote.pid) {
                return RPC_S_SERVER_UNAVAILABLE;
            }
            if !described.whole {
                return E_NOTIMPL;
            }
            let mut values = original.to_vec();
            for (position, &float) in described.floats.iter().enumerate().skip(1) {
                if float && position < values.len() {
                    values[position] = described.xmm[position];
                }
            }
            let request = match encode_request(ctx, memory, described.args, &values) {
                Ok(request) => request,
                Err(hr) => return hr,
            };
            let what = What::Method { entry: proxy.real, slot: slot as u16, request, floats: described.floats };
            let wired = new_call(ctx, memory, remote.pid, proxy.owner, what, key);
            send(ctx, memory, wired)
        }
    };
    match wait(ctx, memory, id, remote.pid) {
        None => 0,
        Some(Err(hr)) => hr,
        Some(Ok((hr, data))) => {
            decode_reply(ctx, memory, described.args, original, &data);
            hr
        }
    }
}

/// One call of another process's waiting for apartment `apartment` of this
/// one carried out on this thread: whether one was.
pub fn serve_one(ctx: &ApiContext, memory: &mut dyn GuestMemory, apartment: u32) -> bool {
    if UNTAKEN.load(Ordering::Relaxed) == 0 {
        return false;
    }
    let me = pid(ctx);
    let next = {
        let mut wire = wire();
        let found = wire.calls.iter_mut().find(|c| c.to == me && c.apartment == apartment && !c.taken).map(|c| {
            c.taken = true;
            c.clone()
        });
        if found.is_some() {
            UNTAKEN.fetch_sub(1, Ordering::Relaxed);
        }
        found
    };
    let Some(call) = next else { return false };
    let thread = memory.current_thread();
    let reply = match &call.what {
        What::LetGo { entries, data } => {
            for &entry in entries {
                marshal::let_go(ctx, memory, entry, *data);
            }
            take(call.id);
            return true;
        }
        What::Query { entry, iid } => run_query(ctx, memory, *entry, iid),
        What::Create { entry, iid } => {
            apartment::serving(ctx, thread, if call.sta_caller { call.thread } else { 0 }, true);
            let reply = run_create(ctx, memory, *entry, iid);
            apartment::served(ctx, thread);
            reply
        }
        What::Method { entry, slot, request, floats } => {
            apartment::serving(ctx, thread, if call.sta_caller { call.thread } else { 0 }, true);
            let reply = run_method(ctx, memory, *entry, usize::from(*slot), request, floats);
            apartment::served(ctx, thread);
            reply
        }
    };
    if let Some(wired) = wire().calls.iter_mut().find(|c| c.id == call.id) {
        wired.reply = Some(reply);
    }
    kobj::wake_process(call.from);
    true
}

fn run_query(ctx: &ApiContext, memory: &mut dyn GuestMemory, entry: u64, iid: &[u8; 16]) -> (u64, Vec<u8>) {
    let Some((interface, _, apartment, identity)) = marshal::entry_of(ctx, entry).filter(|e| e.0 != 0) else {
        return (RPC_E_INVALID_OBJECT, Vec::new());
    };
    let (hr, found) = marshal::query_any(ctx, memory, interface, iid);
    if hr != S_OK || found == 0 {
        return (if hr == S_OK { E_NOINTERFACE } else { hr }, Vec::new());
    }
    let named = marshal::export(ctx, iid, found, apartment, identity);
    (S_OK, named_bytes(&named))
}

/// IClassFactory::CreateInstance(NULL, iid, &object) of the class object
/// entry `entry` holds, run here for another process's activation: the new
/// object's entry.
fn run_create(ctx: &ApiContext, memory: &mut dyn GuestMemory, entry: u64, iid: &[u8; 16]) -> (u64, Vec<u8>) {
    let Some((interface, _, apartment, _)) = marshal::entry_of(ctx, entry).filter(|e| e.0 != 0) else {
        return (RPC_E_DISCONNECTED, Vec::new());
    };
    let (hr, factory) = marshal::query_any(ctx, memory, interface, &IID_ICLASSFACTORY);
    if hr != S_OK || factory == 0 {
        return (if hr == S_OK { E_NOINTERFACE } else { hr }, Vec::new());
    }
    let Some(scratch) = ctx.shared.borrow_mut().heap.alloc(24) else {
        release(ctx, memory, factory);
        return (E_OUTOFMEMORY, Vec::new());
    };
    let (iid_at, out) = (u64::from(scratch), u64::from(scratch) + 16);
    let _ = memory.write_bytes_at(iid_at, iid);
    write_ptr(memory, out, 0);
    let function = proxy::method(memory, factory, 3);
    let hr = apartment::call_here(memory, function, &[factory, 0, iid_at, out], &[false; 4]) & 0xFFFF_FFFF;
    let object = read_ptr(memory, out);
    ctx.shared.borrow_mut().heap.free(scratch);
    release(ctx, memory, factory);
    if hr != S_OK || object == 0 {
        return (if hr == S_OK { E_NOINTERFACE } else { hr }, Vec::new());
    }
    // (The object's reference the factory gave is the entry's.)
    let identity = proxy::identity_of(ctx, memory, object);
    let named = marshal::export(ctx, iid, object, apartment, identity);
    (S_OK, named_bytes(&named))
}

/// An object of the class whose class object another process registered
/// (`named`: its table entry there), as `iid`, made there (#1793): its
/// HRESULT and a proxy of it. None when the thread came off the CPU asking
/// that process (the call is made again).
pub fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, named: &Named, iid: &[u8; 16]) -> Option<(u64, u64)> {
    let pid = named.pid?;
    if !super::psreg::has_marshaller(ctx, iid) {
        return Some((E_NOINTERFACE, 0));
    }
    let key = Key { this: named.id, slot: usize::MAX - 2, args: iid.chunks(8).map(|c| u64::from_le_bytes(c.try_into().unwrap_or_default())).collect() };
    let reply = ask(ctx, memory, pid, named.apartment, What::Create { entry: named.id, iid: *iid }, key)?;
    Some(match reply {
        Ok((S_OK, data)) if data.len() >= 20 => {
            let entry = u64::from_le_bytes(data[0..8].try_into().unwrap_or_default());
            let identity = u64::from_le_bytes(data[8..16].try_into().unwrap_or_default());
            let apartment = u32::from_le_bytes(data[16..20].try_into().unwrap_or_default());
            let mut made = Proxy::new(entry, *iid, apartment, identity);
            made.remote = Some(Remote { pid });
            match proxy::make_remote(ctx, memory, made) {
                0 => (E_OUTOFMEMORY, 0),
                at => (S_OK, at),
            }
        }
        Ok((S_OK, _)) => (E_NOINTERFACE, 0),
        Ok((hr, _)) | Err(hr) => (hr, 0),
    })
}

fn run_method(ctx: &ApiContext, memory: &mut dyn GuestMemory, entry: u64, slot: usize, request: &[u8], floats: &[bool; 4]) -> (u64, Vec<u8>) {
    let Some((interface, ..)) = marshal::entry_of(ctx, entry).filter(|e| e.0 != 0) else {
        return (RPC_E_DISCONNECTED, Vec::new());
    };
    let mut made = Made::default();
    let args = match decode_request(ctx, memory, interface, request, &mut made) {
        Ok(args) => args,
        Err(hr) => {
            made.free(ctx, memory);
            return (hr, Vec::new());
        }
    };
    let function = proxy::method(memory, interface, slot as u32);
    let mut wide = vec![false; args.len()];
    if memory.ptr_size() == 8 {
        for (position, &float) in floats.iter().enumerate().skip(1) {
            if float && position < wide.len() {
                wide[position] = true;
            }
        }
    }
    let hr = apartment::call_here(memory, function, &args, &wide) & 0xFFFF_FFFF;
    let data = encode_outs(ctx, memory, &made);
    made.free(ctx, memory);
    (hr, data)
}

// ── The bytes of a call ──

/// Tags of an argument's bytes.
const T_VALUE: u8 = 0;
const T_NULL: u8 = 1;
const T_DATA: u8 = 2;
const T_IFACE: u8 = 3;
const T_IFACE_OUT: u8 = 4;
const T_BSTR: u8 = 5;
const T_BSTR_OUT: u8 = 6;
const T_VARIANT: u8 = 7;
const T_VARIANT_OUT: u8 = 8;
const T_DISPPARAMS: u8 = 9;

#[derive(Default)]
struct Writer(Vec<u8>);

impl Writer {
    fn u8(&mut self, value: u8) {
        self.0.push(value);
    }
    fn u16(&mut self, value: u16) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }
    fn u32(&mut self, value: u32) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }
    fn u64(&mut self, value: u64) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }
    fn bytes(&mut self, bytes: &[u8]) {
        self.u32(bytes.len() as u32);
        self.0.extend_from_slice(bytes);
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let slice = self.bytes.get(self.at..self.at + n)?;
        self.at += n;
        Some(slice)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn u64(&mut self) -> Option<u64> {
        self.take(8).map(|b| u64::from_le_bytes(b.try_into().unwrap_or_default()))
    }
    fn bytes(&mut self) -> Option<&'a [u8]> {
        let n = self.u32()? as usize;
        self.take(n)
    }
}

fn guid_at(memory: &mut dyn GuestMemory, at: u64) -> [u8; 16] {
    let mut guid = [0u8; 16];
    if let Some(bytes) = memory.read_bytes_at(at, 16) {
        guid.copy_from_slice(&bytes);
    }
    guid
}

fn u32_at(memory: &mut dyn GuestMemory, at: u64) -> u32 {
    memory.read_bytes_at(at, 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn variant_size(memory: &dyn GuestMemory) -> u32 {
    if memory.ptr_size() == 8 {
        24
    } else {
        16
    }
}

/// The IID `which` names for a call with `values`.
fn iid_of(memory: &mut dyn GuestMemory, which: &Iid, values: &[u64]) -> [u8; 16] {
    match which {
        Iid::Of(iid) => *iid,
        Iid::At(position) => match values.get(usize::from(*position)).copied().unwrap_or(0) {
            0 => IID_IUNKNOWN,
            at => guid_at(memory, at),
        },
    }
}

/// The caller's arguments `values` (`this` first) as bytes.
fn encode_request(ctx: &ApiContext, memory: &mut dyn GuestMemory, described: &[(u8, Arg)], values: &[u64]) -> Result<Vec<u8>, u64> {
    let mut w = Writer::default();
    w.u8(memory.ptr_size() as u8);
    w.u32(values.len() as u32);
    for (position, &value) in values.iter().enumerate().skip(1) {
        let Some(arg) = described.iter().find(|(at, _)| usize::from(*at) == position).map(|(_, arg)| *arg) else {
            w.u8(T_VALUE);
            w.u64(value);
            continue;
        };
        match arg {
            Arg::Null => w.u8(T_NULL),
            _ if value == 0 => w.u8(T_NULL),
            Arg::Data { size, input, output } => {
                w.u8(T_DATA);
                let bytes = if input { memory.read_bytes_at(value, usize::from(size)).unwrap_or_else(|| vec![0; usize::from(size)]) } else { vec![0; usize::from(size)] };
                w.bytes(&bytes);
                w.u8(u8::from(output));
            }
            Arg::In(which) => {
                w.u8(T_IFACE);
                let iid = iid_of(memory, &which, values);
                w.bytes(&marshal::objref_of(ctx, memory, value, &iid)?);
            }
            Arg::Out(which, inout) => {
                w.u8(T_IFACE_OUT);
                let iid = iid_of(memory, &which, values);
                w.0.extend_from_slice(&iid);
                let given = if inout { read_ptr(memory, value) } else { 0 };
                w.bytes(&marshal::objref_of(ctx, memory, given, &iid)?);
            }
            Arg::Bstr => {
                w.u8(T_BSTR);
                w.bytes(&super::proxyargs::bstr_bytes(memory, value));
            }
            Arg::BstrOut(inout) => {
                w.u8(T_BSTR_OUT);
                let given = if inout { read_ptr(memory, value) } else { 0 };
                w.u8(u8::from(given != 0));
                w.bytes(&super::proxyargs::bstr_bytes(memory, given));
            }
            Arg::Variant => {
                w.u8(T_VARIANT);
                variant_get(ctx, memory, value, &mut w)?;
            }
            Arg::VariantOut(inout) => {
                w.u8(T_VARIANT_OUT);
                w.u8(u8::from(inout));
                if inout {
                    variant_get(ctx, memory, value, &mut w)?;
                }
            }
            Arg::DispParams => {
                w.u8(T_DISPPARAMS);
                let p = u64::from(memory.ptr_size());
                let (args, named) = (read_ptr(memory, value), read_ptr(memory, value + p));
                let (count, named_count) = (u32_at(memory, value + 2 * p), u32_at(memory, value + 2 * p + 4));
                if count > 64 || named_count > count {
                    return Err(E_NOTIMPL);
                }
                w.u32(count);
                let size = variant_size(memory);
                for index in 0..count {
                    variant_get(ctx, memory, args + u64::from(index * size), &mut w)?;
                }
                w.u32(named_count);
                for index in 0..named_count {
                    w.u32(u32_at(memory, named + u64::from(index) * 4));
                }
            }
            // (Arrays, SAFEARRAYs, VARIANTs by value on a 32-bit stack.)
            _ => return Err(E_NOTIMPL),
        }
    }
    Ok(w.0)
}

/// The VARIANT at `at` as bytes: its type and value (plain, a BSTR, an
/// interface); E_NOTIMPL for another.
fn variant_get(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64, w: &mut Writer) -> Result<(), u64> {
    let vt = memory.read_bytes_at(at, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
    w.u16(vt);
    match vt {
        0 | 1 => {}
        2..=7 | 10 | 11 | 16..=23 => w.0.extend_from_slice(&memory.read_bytes_at(at + 8, 8).unwrap_or_else(|| vec![0; 8])),
        VT_BSTR => {
            let b = read_ptr(memory, at + 8);
            w.u8(u8::from(b != 0));
            w.bytes(&super::proxyargs::bstr_bytes(memory, b));
        }
        VT_UNKNOWN | VT_DISPATCH => {
            let iid = if vt == VT_UNKNOWN { IID_IUNKNOWN } else { IID_IDISPATCH };
            let interface = read_ptr(memory, at + 8);
            w.bytes(&marshal::objref_of(ctx, memory, interface, &iid)?);
        }
        _ => return Err(E_NOTIMPL),
    }
    Ok(())
}

/// The VARIANT read from `r` written at `at` (its BSTR made, its
/// interface had here).
fn variant_put(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64, r: &mut Reader) -> Option<()> {
    let size = variant_size(memory) as usize;
    let _ = memory.write_bytes_at(at, &vec![0; size]);
    let vt = r.u16()?;
    let _ = memory.write_bytes_at(at, &vt.to_le_bytes());
    match vt {
        0 | 1 => {}
        2..=7 | 10 | 11 | 16..=23 => {
            let value = r.take(8)?;
            let _ = memory.write_bytes_at(at + 8, value);
        }
        VT_BSTR => {
            let present = r.u8()? != 0;
            let bytes = r.bytes()?;
            let b = if present { super::proxyargs::bstr_new(ctx, memory, bytes) } else { 0 };
            write_ptr(memory, at + 8, b);
        }
        VT_UNKNOWN | VT_DISPATCH => {
            let objref = r.bytes()?;
            let interface = marshal::import(ctx, memory, objref).unwrap_or(0);
            write_ptr(memory, at + 8, interface);
        }
        _ => return None,
    }
    Some(())
}

/// The VARIANT at `at` cleared (its BSTR freed, its interface let go).
fn variant_clear(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64) {
    let vt = memory.read_bytes_at(at, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
    let value = read_ptr(memory, at + 8);
    match vt {
        VT_BSTR => super::proxyargs::bstr_free(ctx, memory, value),
        VT_UNKNOWN | VT_DISPATCH => release(ctx, memory, value),
        _ => {}
    }
    let _ = memory.write_bytes_at(at, &[0; 8]);
}

/// What the callee's process made for a call, and what comes back.
#[derive(Default)]
struct Made {
    scratch: Vec<u32>,
    /// Interfaces had for the call, let go after it.
    interfaces: Vec<u64>,
    bstrs: Vec<u64>,
    variants: Vec<u64>,
    /// What goes back, in order.
    outs: Vec<Out>,
}

enum Out {
    Data { at: u64, size: usize },
    Iface { at: u64, iid: [u8; 16] },
    Bstr { at: u64 },
    Variant { at: u64 },
}

impl Made {
    fn alloc(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, size: u32) -> Option<u64> {
        let at = ctx.shared.borrow_mut().heap.alloc(size.max(8))?;
        let _ = memory.write_bytes_at(u64::from(at), &vec![0; size.max(8) as usize]);
        self.scratch.push(at);
        Some(u64::from(at))
    }

    fn free(self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        for at in self.variants {
            variant_clear(ctx, memory, at);
        }
        for b in self.bstrs {
            super::proxyargs::bstr_free(ctx, memory, b);
        }
        for interface in self.interfaces {
            release(ctx, memory, interface);
        }
        for at in self.scratch {
            ctx.shared.borrow_mut().heap.free(at);
        }
    }
}

/// The request's arguments as the callee gets them (`this` the entry's
/// interface).
fn decode_request(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, request: &[u8], made: &mut Made) -> Result<Vec<u64>, u64> {
    const BAD: u64 = 0x8001_0105; // RPC_E_SERVERFAULT
    let mut r = Reader::new(request);
    let _caller_ptr = r.u8().ok_or(BAD)?;
    let count = r.u32().ok_or(BAD)? as usize;
    let mut args = vec![0u64; count.max(1)];
    args[0] = this;
    let p = u64::from(memory.ptr_size());
    for slot in args.iter_mut().skip(1) {
        let tag = r.u8().ok_or(BAD)?;
        *slot = match tag {
            T_VALUE => r.u64().ok_or(BAD)?,
            T_NULL => 0,
            T_DATA => {
                let bytes = r.bytes().ok_or(BAD)?.to_vec();
                let output = r.u8().ok_or(BAD)? != 0;
                let at = made.alloc(ctx, memory, bytes.len() as u32).ok_or(E_OUTOFMEMORY)?;
                let _ = memory.write_bytes_at(at, &bytes);
                if output {
                    made.outs.push(Out::Data { at, size: bytes.len() });
                }
                at
            }
            T_IFACE => {
                let interface = marshal::import(ctx, memory, r.bytes().ok_or(BAD)?)?;
                made.interfaces.push(interface);
                interface
            }
            T_IFACE_OUT => {
                let iid: [u8; 16] = r.take(16).ok_or(BAD)?.try_into().unwrap_or_default();
                let given = marshal::import(ctx, memory, r.bytes().ok_or(BAD)?)?;
                let at = made.alloc(ctx, memory, p as u32).ok_or(E_OUTOFMEMORY)?;
                write_ptr(memory, at, given);
                made.outs.push(Out::Iface { at, iid });
                at
            }
            T_BSTR => {
                let b = super::proxyargs::bstr_new(ctx, memory, r.bytes().ok_or(BAD)?);
                made.bstrs.push(b);
                b
            }
            T_BSTR_OUT => {
                let present = r.u8().ok_or(BAD)? != 0;
                let bytes = r.bytes().ok_or(BAD)?;
                let at = made.alloc(ctx, memory, p as u32).ok_or(E_OUTOFMEMORY)?;
                let given = if present { super::proxyargs::bstr_new(ctx, memory, bytes) } else { 0 };
                write_ptr(memory, at, given);
                made.outs.push(Out::Bstr { at });
                at
            }
            T_VARIANT => {
                let size = variant_size(memory);
                let at = made.alloc(ctx, memory, size).ok_or(E_OUTOFMEMORY)?;
                variant_put(ctx, memory, at, &mut r).ok_or(BAD)?;
                made.variants.push(at);
                at
            }
            T_VARIANT_OUT => {
                let inout = r.u8().ok_or(BAD)? != 0;
                let size = variant_size(memory);
                let at = made.alloc(ctx, memory, size).ok_or(E_OUTOFMEMORY)?;
                if inout {
                    variant_put(ctx, memory, at, &mut r).ok_or(BAD)?;
                }
                made.outs.push(Out::Variant { at });
                at
            }
            T_DISPPARAMS => {
                let count = r.u32().ok_or(BAD)?;
                let size = variant_size(memory);
                let array = made.alloc(ctx, memory, count * size).ok_or(E_OUTOFMEMORY)?;
                for index in 0..count {
                    let at = array + u64::from(index * size);
                    variant_put(ctx, memory, at, &mut r).ok_or(BAD)?;
                    made.variants.push(at);
                }
                let named_count = r.u32().ok_or(BAD)?;
                let named = made.alloc(ctx, memory, named_count * 4).ok_or(E_OUTOFMEMORY)?;
                for index in 0..named_count {
                    let id = r.u32().ok_or(BAD)?;
                    let _ = memory.write_bytes_at(named + u64::from(index) * 4, &id.to_le_bytes());
                }
                let params = made.alloc(ctx, memory, (2 * p + 8) as u32).ok_or(E_OUTOFMEMORY)?;
                write_ptr(memory, params, if count == 0 { 0 } else { array });
                write_ptr(memory, params + p, if named_count == 0 { 0 } else { named });
                let _ = memory.write_bytes_at(params + 2 * p, &count.to_le_bytes());
                let _ = memory.write_bytes_at(params + 2 * p + 4, &named_count.to_le_bytes());
                params
            }
            _ => return Err(BAD),
        };
    }
    Ok(args)
}

/// What the callee gave back, as bytes (its interfaces as OBJREFs, its
/// BSTRs and VARIANTs freed with the call's memory).
fn encode_outs(ctx: &ApiContext, memory: &mut dyn GuestMemory, made: &Made) -> Vec<u8> {
    let mut w = Writer::default();
    let mut given_back: Vec<u64> = Vec::new();
    for out in &made.outs {
        match *out {
            Out::Data { at, size } => w.bytes(&memory.read_bytes_at(at, size).unwrap_or_else(|| vec![0; size])),
            Out::Iface { at, iid } => {
                let interface = read_ptr(memory, at);
                w.bytes(&marshal::objref_of(ctx, memory, interface, &iid).unwrap_or_default());
                given_back.push(interface);
            }
            Out::Bstr { at } => {
                let b = read_ptr(memory, at);
                w.u8(u8::from(b != 0));
                w.bytes(&super::proxyargs::bstr_bytes(memory, b));
                super::proxyargs::bstr_free(ctx, memory, b);
            }
            Out::Variant { at } => {
                if variant_get(ctx, memory, at, &mut w).is_err() {
                    // (What cannot be carried comes back empty.)
                    w.0.truncate(w.0.len() - 2);
                    w.u16(0);
                }
                variant_clear(ctx, memory, at);
            }
        }
    }
    // (The callee's references to what it gave out: the OBJREFs hold
    // their own.)
    for interface in given_back {
        release(ctx, memory, interface);
    }
    w.0
}

/// What came back written where the caller's arguments `original` point.
fn decode_reply(ctx: &ApiContext, memory: &mut dyn GuestMemory, described: &[(u8, Arg)], original: &[u64], data: &[u8]) {
    let mut r = Reader::new(data);
    let mut sorted: Vec<(u8, Arg)> = described.to_vec();
    sorted.sort_by_key(|(at, _)| *at);
    for (position, arg) in sorted {
        let Some(&to) = original.get(usize::from(position)) else { continue };
        if to == 0 {
            continue;
        }
        let ok = (|| -> Option<()> {
            match arg {
                Arg::Data { output: true, .. } => {
                    let bytes = r.bytes()?;
                    let _ = memory.write_bytes_at(to, bytes);
                }
                Arg::Out(_, inout) => {
                    let objref = r.bytes()?;
                    let had = marshal::import(ctx, memory, objref).unwrap_or(0);
                    if inout {
                        let given = read_ptr(memory, to);
                        if given != 0 {
                            release(ctx, memory, given);
                        }
                    }
                    write_ptr(memory, to, had);
                }
                Arg::BstrOut(inout) => {
                    let present = r.u8()? != 0;
                    let bytes = r.bytes()?;
                    if inout {
                        let given = read_ptr(memory, to);
                        super::proxyargs::bstr_free(ctx, memory, given);
                    }
                    let b = if present { super::proxyargs::bstr_new(ctx, memory, bytes) } else { 0 };
                    write_ptr(memory, to, b);
                }
                Arg::VariantOut(inout) => {
                    if inout {
                        variant_clear(ctx, memory, to);
                    }
                    variant_put(ctx, memory, to, &mut r)?;
                }
                _ => {}
            }
            Some(())
        })();
        if ok.is_none() {
            return;
        }
    }
}

#[cfg(test)]
#[path = "xcall_tests.rs"]
mod tests;
