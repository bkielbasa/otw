//! Calls into another apartment (#1622), as measured on Windows
//! (`scripts/windows-oracle/com1622.c`, `testdata/com1622-windows.txt`):
//! a call through a proxy of an object of a single-threaded apartment runs
//! on the apartment's thread, when that thread next dispatches the message
//! COM posted for it: WM_USER to its message-only window of class
//! `OleMainThreadWndClass` ("OLEChannelWnd", the `wait` lines: the call has
//! not run when GetMessage returns the message, it has once
//! DispatchMessage has). The caller waits until then. Waiting in a
//! single-threaded apartment of its own, it carries out meanwhile what
//! other threads send to its windows and the calls made into its own
//! apartment (a call back into it runs on its thread), but not the messages
//! posted to it (the `pump` lines); in the multithreaded apartment it does
//! neither. A call into an apartment whose thread has ended fails with
//! RPC_E_SERVER_DIED_DNE.
//!
//! A call from a single-threaded apartment into the multithreaded one runs
//! on a thread of COM's own of that apartment (#1669, the `mta` lines):
//! neither the caller, nor the object's thread, nor another thread that
//! joined the MTA; the same one for the caller's next call, another for a
//! second caller's call made while the first is under way. There the
//! callee is in the MTA (CoGetApartmentType: APTTYPE_MTA, no qualifier),
//! in its context (CoGetContextToken), and CoGetCallerTID names the
//! calling STA's thread. The STA caller waits as for another STA (the
//! messages sent to it and a call back into it carried out, `mta pump`).
//! OTW's threads of the MTA are guest threads of its own
//! ([`MTA_WORKER`], made with CreateThread as the thread pool's are), one
//! more whenever a call comes and none is free. A call from the MTA (or a
//! thread in no apartment, in the implicit MTA: qualifier
//! APTTYPEQUALIFIER_IMPLICIT_MTA) into it runs on the caller's thread.
//! Once no thread of the program is in the MTA, a call into it fails with
//! RPC_E_DISCONNECTED.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use crate::win32::{ApiContext, GuestMemory};

pub const RPC_E_SERVER_DIED_DNE: u64 = 0x8001_0012;
pub const RPC_E_DISCONNECTED: u64 = 0x8001_0108;
const E_FAIL: u64 = 0x8000_4005;

/// The multithreaded apartment, as `objctx::apartment` names it.
pub const MTA: u32 = 0;

/// The channel window's class, title and message.
pub const CHANNEL_CLASS: &str = "OleMainThreadWndClass";
const CHANNEL_TITLE: &[u8] = b"OLEChannelWnd";
pub const WM_USER: u32 = 0x0400;
/// Its window procedure (an entry point of OLE32's).
pub const CHANNEL_PROC: &str = "OleChannel_WndProc";
/// The start routine of OTW's threads of the multithreaded apartment.
pub const MTA_WORKER: &str = "OTW_MtaWorker";
/// What the MTA's free threads wait on (above every user-mode address).
const WORKERS_KEY: u32 = 0xFFFC_0000;
/// How long a free thread of the MTA waits before it looks whether the
/// MTA is still there.
const WORKER_NAP: u32 = 1000;

/// A call handed to another apartment's thread.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Call {
    id: u64,
    from: u32,
    to: u32,
    function: u64,
    args: Vec<u64>,
    floats: Vec<bool>,
    /// Its thread has begun it.
    taken: bool,
    /// What it returned, once done.
    result: Option<u64>,
    /// The caller is a single-threaded apartment's thread: the one
    /// CoGetCallerTID names to the callee.
    sta_caller: bool,
}

/// The calls between the process's apartments, and each single-threaded
/// apartment's channel window.
#[derive(Debug, Default)]
pub struct Channel {
    calls: Vec<Call>,
    next: u64,
    windows: BTreeMap<u32, u32>,
    /// OTW's threads of the multithreaded apartment: whether each is free
    /// to take a call.
    workers: BTreeMap<u32, bool>,
    /// The calls each thread is carrying out for another apartment,
    /// innermost last: the caller's thread when it is a single-threaded
    /// apartment's, else 0; and whether it is another process's (#1673).
    serving: BTreeMap<u32, Vec<(u32, bool)>>,
    /// CoGetCurrentProcess's number of each thread that asked, and the
    /// last one given.
    numbers: BTreeMap<u32, u32>,
    last_number: u32,
    /// CoInitialize(Ex), OleInitialize and RoInitialize calls each thread
    /// has not undone with CoUninitialize or RoUninitialize yet.
    inits: BTreeMap<u32, u32>,
    /// OleInitialize calls each thread has not undone with
    /// OleUninitialize yet (#1738).
    ole_inits: BTreeMap<u32, u32>,
}

/// How a call into another apartment ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// It ran: what it returned.
    Done(u64),
    /// The apartment's thread is gone.
    Died,
    /// The apartment is no more, its thread (if any) alive: a
    /// single-threaded one its thread left (CoUninitialize), the
    /// multithreaded one with no thread of the program left in it.
    Disconnected,
    /// The caller came off the CPU waiting: the call is made again when it
    /// is back, and finds this one on its way.
    Again,
}

impl Ended {
    /// The HRESULT a call through a proxy answers for an apartment that is
    /// gone.
    pub fn failure(self) -> u64 {
        if self == Ended::Died {
            RPC_E_SERVER_DIED_DNE
        } else {
            RPC_E_DISCONNECTED
        }
    }
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        CHANNEL_PROC => 4,
        MTA_WORKER | "CoGetCallerTID" => 1,
        "CoGetCurrentProcess" => 0,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    match name {
        CHANNEL_PROC => {
            let (hwnd, msg, wparam, lparam) = (a[0] as u32, a[1] as u32, a[2] as u32, a[3] as u32);
            if msg == WM_USER {
                run_incoming(ctx, memory);
                return Some(0);
            }
            Some(u64::from(crate::win32::user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)))
        }
        MTA_WORKER => Some(worker(ctx, memory)),
        // (&tid): S_OK; the calling STA's thread while this thread carries
        // out a call it made through a proxy, else 0 (a call made
        // directly, or from the MTA). The caller another process's:
        // S_FALSE and its thread (com1622.c round `xp`, #1673).
        "CoGetCallerTID" => {
            let me = memory.current_thread();
            let (caller, remote) = ctx.shared.borrow().ext.find::<Channel>().and_then(|c| c.serving.get(&me).and_then(|s| s.last().copied())).unwrap_or((0, false));
            if a[0] != 0 {
                let _ = memory.write_bytes_at(a[0], &caller.to_le_bytes());
            }
            Some(u64::from(remote))
        }
        // A number of the calling thread's own: the same each time it
        // asks, another for another thread.
        "CoGetCurrentProcess" => {
            let me = memory.current_thread();
            let mut shared = ctx.shared.borrow_mut();
            let channel = shared.ext.get_mut::<Channel>();
            if let Some(&number) = channel.numbers.get(&me) {
                return Some(u64::from(number));
            }
            channel.last_number += 1;
            let number = channel.last_number;
            channel.numbers.insert(me, number);
            Some(u64::from(number))
        }
        _ => None,
    }
}

/// The wake-up key of a thread waiting for a call it made into another
/// apartment (above every user-mode address).
fn wake_key(thread: u32) -> u32 {
    0xFFFD_0000 | (thread & 0xFFFF)
}

/// The calling thread's apartment (a thread outside any counts as in the
/// multithreaded one, as it is once one exists).
pub fn here(ctx: &ApiContext, memory: &dyn GuestMemory) -> u32 {
    super::objctx::apartment(ctx, memory.current_thread()).unwrap_or(MTA)
}

/// Whether `thread` is one of OTW's threads of the multithreaded
/// apartment.
pub fn is_worker(ctx: &ApiContext, thread: u32) -> bool {
    ctx.shared.borrow().ext.find::<Channel>().is_some_and(|c| c.workers.contains_key(&thread))
}

/// Whether the multithreaded apartment is there: a thread of the program
/// joined it and has not ended (OTW's own threads of it do not count), or
/// a CoIncrementMTAUsage cookie is held (#1738, the `ini usage` lines).
pub fn mta_alive(ctx: &ApiContext) -> bool {
    if !ctx.shared.borrow().nt6.mta_usage.is_empty() {
        return true;
    }
    let joined: Vec<u32> = ctx.shared.borrow().nt.apartments.iter().filter(|(_, &kind)| kind == 1).map(|(&thread, _)| thread).collect();
    joined.into_iter().any(|thread| !crate::win32::sync::thread_ended(ctx, thread))
}

/// CoGetApartmentType's answer for `thread`: the type (APTTYPE_STA 0,
/// APTTYPE_MTA 1, APTTYPE_MAINSTA 3 on the process's first thread) and the
/// qualifier (APTTYPEQUALIFIER_IMPLICIT_MTA 1 for a thread in no apartment
/// while the MTA is there, else none); None outside any
/// (CO_E_NOTINITIALIZED).
pub fn apartment_type(ctx: &ApiContext, thread: u32) -> Option<(u32, u32)> {
    let joined = ctx.shared.borrow().nt.apartments.get(&thread).copied();
    match joined {
        Some(0) => Some((if crate::win32::sync::is_main_thread(ctx, thread) { 3 } else { 0 }, 0)),
        Some(_) => Some((1, 0)),
        None if is_worker(ctx, thread) => Some((1, 0)),
        None if mta_alive(ctx) => Some((1, 1)),
        None => None,
    }
}

/// How a call into apartment `owner` ends at once because the apartment is
/// gone, if it is.
pub fn gone(ctx: &ApiContext, owner: u32) -> Option<Ended> {
    if owner == MTA {
        return (!mta_alive(ctx)).then_some(Ended::Disconnected);
    }
    if crate::win32::sync::thread_ended(ctx, owner) {
        return Some(Ended::Died);
    }
    // Its thread left it (CoUninitialize, #1674).
    let joined = ctx.shared.borrow().nt.apartments.get(&owner).copied();
    (joined != Some(0)).then_some(Ended::Disconnected)
}

pub const S_FALSE: u64 = 1;
pub const E_INVALIDARG: u64 = 0x8007_0057;
pub const RPC_E_CHANGED_MODE: u64 = 0x8001_0106;
/// COINIT_APARTMENTTHREADED, and every flag CoInitializeEx takes
/// (with COINIT_DISABLE_OLE1DDE and COINIT_SPEED_OVER_MEMORY).
const COINIT_APARTMENTTHREADED: u64 = 2;
const COINIT_FLAGS: u64 = 0xE;

/// CoInitializeEx(reserved, flags) on `thread` (CoInitialize's with
/// COINIT_APARTMENTTHREADED), as measured on Windows (com1622.c round
/// `ini`, #1738): a reserved pointer that is not NULL, or a flag besides
/// COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE and
/// COINIT_SPEED_OVER_MEMORY (bit 0 too), E_INVALIDARG; a thread in no
/// apartment, or in the implicit MTA, joins the single-threaded one of
/// its own (COINIT_APARTMENTTHREADED) or the multithreaded one: S_OK; one
/// already in that kind again: S_FALSE; in the other kind:
/// RPC_E_CHANGED_MODE, the thread where it was. S_OK and S_FALSE are each
/// undone by one CoUninitialize, RPC_E_CHANGED_MODE by none.
pub fn co_initialize(ctx: &ApiContext, thread: u32, reserved: u64, flags: u64) -> u64 {
    if reserved != 0 || flags & !COINIT_FLAGS & 0xFFFF_FFFF != 0 {
        return E_INVALIDARG;
    }
    // (nt.apartments: 0 a single-threaded apartment, 1 the MTA.)
    let kind = u32::from(flags & COINIT_APARTMENTTHREADED == 0);
    let mut shared = ctx.shared.borrow_mut();
    let hr = match shared.nt.apartments.get(&thread) {
        Some(&joined) if joined != kind => return RPC_E_CHANGED_MODE,
        Some(_) => S_FALSE,
        None => {
            shared.nt.apartments.insert(thread, kind);
            0
        }
    };
    *shared.ext.get_mut::<Channel>().inits.entry(thread).or_insert(0) += 1;
    hr
}

/// OleInitialize(reserved) on `thread` (`ini ole` lines): CoInitializeEx
/// with COINIT_APARTMENTTHREADED (its failure the answer: a thread of the
/// MTA RPC_E_CHANGED_MODE), then S_OK for the thread's first
/// OleInitialize not undone, S_FALSE for another (whatever
/// CoInitializeEx answered). Each one that did not fail takes a
/// CoUninitialize of its own, which OleUninitialize gives.
pub fn ole_initialize(ctx: &ApiContext, thread: u32, reserved: u64) -> u64 {
    let hr = co_initialize(ctx, thread, reserved, COINIT_APARTMENTTHREADED);
    if hr & 0x8000_0000 != 0 {
        return hr;
    }
    let mut shared = ctx.shared.borrow_mut();
    let count = shared.ext.get_mut::<Channel>().ole_inits.entry(thread).or_insert(0);
    *count += 1;
    if *count > 1 {
        S_FALSE
    } else {
        0
    }
}

/// OleUninitialize on `thread`: one of its OleInitialize calls undone;
/// whether there was one, its CoUninitialize then the caller's to make.
/// None left (none made, or each failed): nothing, the thread's
/// CoInitializeEx calls untouched (`ini ole-after-mta`).
pub fn ole_uninitialized(ctx: &ApiContext, thread: u32) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    let ole = &mut shared.ext.get_mut::<Channel>().ole_inits;
    match ole.get_mut(&thread) {
        Some(count) if *count > 1 => *count -= 1,
        Some(_) => {
            ole.remove(&thread);
        }
        None => return false,
    }
    true
}

/// CoDecrementMTAUsage let go of the last cookie: the MTA ends if no
/// thread of the program is in it (`ini usage-dec`: a thread in no
/// apartment is in none after).
pub fn mta_usage_released(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    if !mta_alive(ctx) {
        end_apartment(ctx, memory, MTA);
    }
}

/// RoInitialize(initType) on `thread`, as measured on Windows
/// (roinit2721.cpp, #2721): RO_INIT_SINGLETHREADED (0) joins an STA as
/// CoInitializeEx(COINIT_APARTMENTTHREADED) does, RO_INIT_MULTITHREADED
/// (1) the MTA, sharing the thread's apartment and initialization count
/// with CoInitializeEx and CoUninitialize; any other value answers
/// E_INVALIDARG.
pub fn ro_initialize(ctx: &ApiContext, thread: u32, init_type: u32) -> u64 {
    match init_type {
        0 => co_initialize(ctx, thread, 0, COINIT_APARTMENTTHREADED),
        1 => co_initialize(ctx, thread, 0, 0),
        _ => E_INVALIDARG,
    }
}

/// CoUninitialize and RoUninitialize (OleUninitialize's too) on the
/// calling thread (#1674, #2721,
/// the `cbk` and `dead` lines): the last one for its CoInitialize(Ex) or
/// RoInitialize calls takes it out of its apartment (it is in the implicit
/// MTA after, while there is one). A single-threaded apartment ends then,
/// the multithreaded one when its last thread of the program leaves it: the
/// calls waiting for it fail with RPC_E_DISCONNECTED (a callback of its
/// context's too), the references its marshalled data, the proxies of its
/// objects and the global interface table hold are let go (its data still
/// unmarshals, to a proxy whose calls fail), its table entries revoked.
pub fn uninitialize(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let me = memory.current_thread();
    {
        let mut shared = ctx.shared.borrow_mut();
        let inits = &mut shared.ext.get_mut::<Channel>().inits;
        match inits.get_mut(&me) {
            Some(count) if *count > 1 => {
                *count -= 1;
                return;
            }
            _ => {
                inits.remove(&me);
            }
        }
    }
    let Some(kind) = ctx.shared.borrow_mut().nt.apartments.remove(&me) else { return };
    // The thread's error object goes with it (#2683).
    super::com::replace(ctx, memory, 0);
    let apartment = if kind == 0 { me } else { MTA };
    if apartment == MTA && mta_alive(ctx) {
        return;
    }
    end_apartment(ctx, memory, apartment);
}

/// Apartment `apartment` is no more (its thread, or the MTA's last, is
/// the running one).
fn end_apartment(ctx: &ApiContext, memory: &mut dyn GuestMemory, apartment: u32) {
    let callers: Vec<u32> = {
        let mut shared = ctx.shared.borrow_mut();
        let channel = shared.ext.get_mut::<Channel>();
        let callers = channel.calls.iter().filter(|c| c.to == apartment && !c.taken).map(|c| c.from).collect();
        channel.calls.retain(|c| c.to != apartment || c.taken);
        callers
    };
    for caller in callers {
        crate::win32::sync::wake(ctx, wake_key(caller), true);
    }
    super::marshal::disconnect(ctx, memory, apartment);
    super::proxy::disconnect(ctx, memory, apartment);
    super::git::disconnect(ctx, memory, apartment);
    if apartment == MTA {
        crate::win32::sync::wake(ctx, WORKERS_KEY, true);
    }
}

/// The calling thread's channel window, made the first time: what an
/// object of its single-threaded apartment is called through. (Its
/// apartment's objects are marshalled on it, so it is made then.)
pub fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let me = memory.current_thread();
    // (No procedure for it: code run without the process's image.)
    if here(ctx, memory) != me || ctx.builtin_proc(CHANNEL_PROC) == 0 {
        return;
    }
    let existing = ctx.shared.borrow_mut().ext.get_mut::<Channel>().windows.get(&me).copied();
    if existing.is_some_and(|hwnd| crate::win32::user::is_window(ctx, hwnd)) {
        return;
    }
    crate::win32::user::ensure_builtin_classes(ctx);
    {
        let mut shared = ctx.shared.borrow_mut();
        if !shared.gui.classes.iter().any(|c| c.name.eq_ignore_ascii_case(CHANNEL_CLASS)) {
            let atom = 0xC000 + shared.gui.classes.len() as u32;
            shared.gui.classes.push(crate::win32::GuestClass {
                name: CHANNEL_CLASS.to_owned(),
                wndproc: ctx.builtin_proc(CHANNEL_PROC),
                atom,
                ..crate::win32::GuestClass::default()
            });
        }
    }
    let hwnd = crate::win32::user::create_window(
        ctx,
        memory,
        crate::win32::user::CreateParams {
            class: CHANNEL_CLASS.to_owned(),
            title: CHANNEL_TITLE.to_vec(),
            style: 0x8000_0000 | 0x0400_0000, // WS_POPUP | WS_CLIPSIBLINGS
            parent: crate::win32::user::HWND_MESSAGE,
            ..Default::default()
        },
    );
    if hwnd != 0 {
        ctx.shared.borrow_mut().ext.get_mut::<Channel>().windows.insert(me, hwnd);
    }
}

/// `function(args)` called in apartment `owner`: at once when it is the
/// caller's, else on the apartment's thread (one of the multithreaded
/// apartment's), the caller waiting. `floats` marks the arguments a 64-bit
/// callee takes in XMM registers.
pub fn call_in(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32, function: u64, args: &[u64], floats: &[bool]) -> Ended {
    let me = memory.current_thread();
    let mine = here(ctx, memory);
    if owner == me || mine == owner {
        return Ended::Done(direct(memory, function, args, floats));
    }
    // The call made again after the thread came off the CPU: its call is
    // on its way.
    let found = {
        let mut shared = ctx.shared.borrow_mut();
        let channel = shared.ext.get_mut::<Channel>();
        channel.calls.iter().rev().find(|c| c.from == me && c.to == owner && c.function == function && c.args == args).map(|c| c.id)
    };
    let id = match found {
        Some(id) => id,
        None => {
            if let Some(ended) = gone(ctx, owner) {
                return ended;
            }
            let (id, window) = {
                let mut shared = ctx.shared.borrow_mut();
                let channel = shared.ext.get_mut::<Channel>();
                channel.next += 1;
                let id = channel.next;
                let sta_caller = mine == me;
                channel.calls.push(Call { id, from: me, to: owner, function, args: args.to_vec(), floats: floats.to_vec(), taken: false, result: None, sta_caller });
                (id, channel.windows.get(&owner).copied())
            };
            if owner == MTA {
                if !staff(ctx, memory) {
                    // (No thread of its own could be made: the caller's.)
                    take(ctx, id);
                    return Ended::Done(direct(memory, function, args, floats));
                }
                crate::win32::sync::wake(ctx, WORKERS_KEY, true);
            } else {
                if let Some(hwnd) = window {
                    crate::win32::user::post(ctx, hwnd, WM_USER, 0, 0);
                }
                crate::win32::sync::wake(ctx, wake_key(owner), true);
            }
            id
        }
    };
    wait(ctx, memory, id, owner)
}

/// The caller waits for its call `id`: in a single-threaded apartment
/// carrying out meanwhile the messages other threads send it and the calls
/// made into its apartment.
fn wait(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u64, owner: u32) -> Ended {
    let me = memory.current_thread();
    let pumps = here(ctx, memory) == me;
    loop {
        let state = ctx.shared.borrow().ext.find::<Channel>().and_then(|c| c.calls.iter().find(|c| c.id == id).map(|c| (c.result, c.taken)));
        match state {
            Some((Some(result), _)) => {
                take(ctx, id);
                return Ended::Done(result);
            }
            None => return gone(ctx, owner).unwrap_or(Ended::Died),
            Some((None, _)) => {}
        }
        if let Some(ended) = gone(ctx, owner) {
            take(ctx, id);
            return ended;
        }
        if memory.stopping() {
            take(ctx, id);
            return Ended::Died;
        }
        if pumps {
            run_incoming(ctx, memory);
            crate::win32::user::deliver_sent(ctx, memory);
            // (What they did may have answered it.)
            let done = ctx.shared.borrow().ext.find::<Channel>().is_some_and(|c| c.calls.iter().any(|c| c.id == id && c.result.is_some()));
            if done {
                continue;
            }
        }
        if crate::win32::sync::nap(ctx, memory, wake_key(me), 20) == crate::win32::sync::Nap::OffCpu {
            return Ended::Again;
        }
    }
}

fn take(ctx: &ApiContext, id: u64) {
    ctx.shared.borrow_mut().ext.get_mut::<Channel>().calls.retain(|c| c.id != id);
}

fn direct(memory: &mut dyn GuestMemory, function: u64, args: &[u64], floats: &[bool]) -> u64 {
    let result = if floats.iter().any(|&f| f) && !memory.is_arm64() {
        memory.call_guest_float(function, args, floats).map(|(value, _)| value)
    } else {
        memory.call_guest_at(function, args)
    };
    result.unwrap_or(E_FAIL)
}

/// One call made into apartment `to` carried out on this thread, if one
/// waits: whether one did.
fn run_one(ctx: &ApiContext, memory: &mut dyn GuestMemory, to: u32) -> bool {
    let me = memory.current_thread();
    let next = {
        let mut shared = ctx.shared.borrow_mut();
        let channel = shared.ext.get_mut::<Channel>();
        let found = channel.calls.iter_mut().find(|c| c.to == to && !c.taken).map(|c| {
            c.taken = true;
            (c.id, c.from, c.function, c.args.clone(), c.floats.clone(), c.sta_caller)
        });
        if let Some((_, from, _, _, _, sta_caller)) = &found {
            channel.serving.entry(me).or_default().push((if *sta_caller { *from } else { 0 }, false));
        }
        found
    };
    let Some((id, from, function, args, floats, _)) = next else { return false };
    let result = direct(memory, function, &args, &floats);
    served(ctx, me);
    {
        let mut shared = ctx.shared.borrow_mut();
        let channel = shared.ext.get_mut::<Channel>();
        if let Some(call) = channel.calls.iter_mut().find(|c| c.id == id) {
            call.result = Some(result);
        }
    }
    crate::win32::sync::wake(ctx, wake_key(from), true);
    true
}

/// Thread `thread` carries out a call of `caller`'s (another process's
/// thread when `remote`; 0: not an STA's), for CoGetCallerTID.
pub fn serving(ctx: &ApiContext, thread: u32, caller: u32, remote: bool) {
    ctx.shared.borrow_mut().ext.get_mut::<Channel>().serving.entry(thread).or_default().push((caller, remote));
}

/// Thread `thread` is done with the call it carried out.
pub fn served(ctx: &ApiContext, thread: u32) {
    let mut shared = ctx.shared.borrow_mut();
    let channel = shared.ext.get_mut::<Channel>();
    if let Some(stack) = channel.serving.get_mut(&thread) {
        stack.pop();
        if stack.is_empty() {
            channel.serving.remove(&thread);
        }
    }
}

/// `function(args)` called on this thread (`floats`: the arguments a
/// 64-bit callee takes in XMM registers).
pub fn call_here(memory: &mut dyn GuestMemory, function: u64, args: &[u64], floats: &[bool]) -> u64 {
    direct(memory, function, args, floats)
}

/// The calls made into the calling thread's apartment, carried out one
/// after another (the channel window's WM_USER, a wait of the thread's),
/// other processes' too (#1673). Whether any was.
pub fn run_incoming(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    let me = memory.current_thread();
    let mut any = false;
    while run_one(ctx, memory, me) || super::xcall::serve_one(ctx, memory, me) {
        any = true;
    }
    any
}

/// A thread of the MTA for each call into it that none is free to take:
/// made (CreateThread of [`MTA_WORKER`]) as needed. False when none is
/// there and none could be made.
fn staff(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    let (waiting, free, any) = {
        // (Another process's call may be the first the process has.)
        let mut shared = ctx.shared.borrow_mut();
        let channel = shared.ext.get_mut::<Channel>();
        let waiting = channel.calls.iter().filter(|c| c.to == MTA && !c.taken).count();
        (waiting, channel.workers.values().filter(|&&free| free).count(), !channel.workers.is_empty())
    };
    let waiting = waiting + super::xcall::waiting(ctx, MTA);
    if waiting <= free {
        return true;
    }
    let entry = ctx.builtin_proc(MTA_WORKER);
    let Some(out) = (entry != 0).then(|| ctx.shared.borrow_mut().heap.alloc(4)).flatten() else { return any };
    let _ = memory.write_u32(out, 0);
    let handle = super::win32(ctx, memory, "KERNEL32.dll", "CreateThread", &[0, 0, entry, 0, 0, out]);
    let thread = memory.read_u32(out).unwrap_or(0);
    ctx.shared.borrow_mut().heap.free(out);
    if handle == 0 || thread == 0 {
        return any;
    }
    super::win32(ctx, memory, "KERNEL32.dll", "CloseHandle", &[handle]);
    // (Made for the call that waits: not free until it has looked.)
    ctx.shared.borrow_mut().ext.get_mut::<Channel>().workers.insert(thread, false);
    true
}

/// Other processes' calls wait for the multithreaded apartment (#1673):
/// a thread of it for each (made as needed), woken.
pub fn staff_for_others(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    if mta_alive(ctx) && staff(ctx, memory) {
        crate::win32::sync::wake(ctx, WORKERS_KEY, true);
    }
}

/// `OTW_MtaWorker(0)`: a thread of the multithreaded apartment. It carries
/// out the calls made into the MTA from other apartments, one after
/// another, waiting for them in between; it ends once the MTA is no more.
/// (Made again after it came off the CPU waiting.)
fn worker(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u64 {
    let me = memory.current_thread();
    ctx.shared.borrow_mut().ext.get_mut::<Channel>().workers.entry(me).or_insert(true);
    loop {
        set_free(ctx, me, false);
        if run_one(ctx, memory, MTA) || super::xcall::serve_one(ctx, memory, MTA) {
            continue;
        }
        if !mta_alive(ctx) || memory.stopping() {
            ctx.shared.borrow_mut().ext.get_mut::<Channel>().workers.remove(&me);
            return 0;
        }
        set_free(ctx, me, true);
        if crate::win32::sync::nap(ctx, memory, WORKERS_KEY, WORKER_NAP) == crate::win32::sync::Nap::OffCpu {
            return 0;
        }
    }
}

fn set_free(ctx: &ApiContext, thread: u32, free: bool) {
    if let Some(flag) = ctx.shared.borrow_mut().ext.get_mut::<Channel>().workers.get_mut(&thread) {
        *flag = free;
    }
}

/// CoWaitForMultipleHandles(flags, timeout, count, handles, &index) of a
/// single-threaded apartment whose objects other apartments call: the
/// wait in short pieces, the calls made into the apartment carried out
/// between them (COWAIT_WAITALL 1, COWAIT_ALERTABLE 2; RPC_S_CALLPENDING
/// when the time is up). The handles' array and the index's out are whole
/// addresses: a 64-bit program's may be above 4 GiB (#2019).
pub fn co_wait(ctx: &ApiContext, memory: &mut dyn GuestMemory, flags: u32, timeout: u32, count: u32, handles: u64, out: u64) -> u64 {
    const RPC_S_CALLPENDING: u64 = 0x8001_0115;
    let args = [u64::from(flags), u64::from(timeout), u64::from(count), handles, out];
    crate::win32::sync::limits::limited(ctx, memory, "CoWaitForMultipleHandles", &args, |_| timeout, |memory, limit| loop {
        run_incoming(ctx, memory);
        let left = limit.left();
        if left == 0 && timeout != 0 && count == 0 {
            return RPC_S_CALLPENDING;
        }
        let piece = left.min(10);
        let alertable = u32::from(flags & 2 != 0);
        let result = if count == 0 {
            match super::win32(ctx, memory, "KERNEL32.dll", "SleepEx", &[piece, alertable]) {
                0 => 0x102,
                other => other,
            }
        } else {
            wait_for_multiple(ctx, memory, count, handles, flags & 1, piece, alertable)
        };
        if ctx.shared.borrow().sync.waits_for_thread(memory.current_thread()) {
            return 0; // (Off the CPU: the call is made again.)
        }
        match result {
            0x102 if left > piece => continue,
            0x102 => return RPC_S_CALLPENDING,
            u32::MAX => return 0x8007_0006,
            index => {
                let _ = crate::win32::GuestMemoryAt::write_u32_at(memory, out, index);
                return 0;
            }
        }
    })
}

/// WaitForMultipleObjectsEx(count, handles, all, timeout, alertable) with
/// the handles' array whole (#2019).
pub fn wait_for_multiple(ctx: &ApiContext, memory: &mut dyn GuestMemory, count: u32, handles: u64, all: u32, timeout: u32, alertable: u32) -> u32 {
    let narrow = [count, handles as u32, all, timeout, alertable];
    let wide = [u64::from(count), handles, u64::from(all), u64::from(timeout), u64::from(alertable)];
    crate::win32::x64::with_whole(ctx, &wide, || super::win32(ctx, memory, "KERNEL32.dll", "WaitForMultipleObjectsEx", &narrow))
}

/// Whether calls wait for the calling thread's apartment (a wait of its
/// that carries them out looks).
pub fn incoming(ctx: &ApiContext, thread: u32) -> bool {
    ctx.shared.borrow().ext.find::<Channel>().is_some_and(|c| c.calls.iter().any(|c| c.to == thread && !c.taken)) || super::xcall::waiting(ctx, thread) > 0
}

/// The channel window of `thread`'s apartment, if it has one.
pub fn window_of(ctx: &ApiContext, thread: u32) -> Option<u32> {
    ctx.shared.borrow().ext.find::<Channel>().and_then(|c| c.windows.get(&thread).copied())
}

/// OTW's threads of the multithreaded apartment.
pub fn workers(ctx: &ApiContext) -> Vec<u32> {
    ctx.shared.borrow().ext.find::<Channel>().map_or_else(Vec::new, |c| c.workers.keys().copied().collect())
}

#[cfg(test)]
#[path = "apartment_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "apartment_end_tests.rs"]
mod end_tests;

#[cfg(test)]
#[path = "apartment_init_tests.rs"]
mod init_tests;

#[cfg(test)]
#[path = "roinit_tests.rs"]
mod roinit_tests;
